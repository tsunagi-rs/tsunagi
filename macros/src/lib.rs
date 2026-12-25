//! Procedural macros for `tsunagi`. Use them through the main crate.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
    Attribute, Data, DeriveInput, Error, Expr, ExprLit, ExprUnary, Field, Fields, Lit, LitInt,
    LitStr, Result, Token, UnOp, parse_macro_input, spanned::Spanned,
};

/// Turns a type into a model: it can be read from a request, is validated,
/// shows up in the OpenAPI document and can be returned as JSON.
///
/// Shorthand for deriving serde's `Serialize` and `Deserialize` plus `Schema`.
#[proc_macro_attribute]
pub fn model(
    args: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    if !args.is_empty() {
        let args = TokenStream::from(args);
        return Error::new(args.span(), "#[model] takes no arguments").to_compile_error().into();
    }
    let input = parse_macro_input!(item as DeriveInput);
    let name = &input.ident;
    let generics = with_schema_bounds(&input);
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let mut predicates =
        quote!(Self: ::tsunagi::__private::serde::Serialize + ::std::marker::Send + 'static,);
    if let Some(clause) = where_clause {
        let existing = clause.predicates.iter();
        predicates.extend(quote!(#(#existing,)*));
    }
    quote! {
        #[derive(
            ::tsunagi::__private::serde::Serialize,
            ::tsunagi::__private::serde::Deserialize,
            ::tsunagi::Schema,
        )]
        #[serde(crate = "::tsunagi::__private::serde")]
        #input

        impl #impl_generics ::tsunagi::IntoResponse for #name #ty_generics where #predicates {
            fn into_response(self) -> ::std::result::Result<::tsunagi::Response, ::tsunagi::Error> {
                ::tsunagi::IntoResponse::into_response(::tsunagi::Json(self))
            }
            fn describe(op: &mut ::tsunagi::Operation) {
                <::tsunagi::Json<Self> as ::tsunagi::IntoResponse>::describe(op)
            }
        }

        impl #impl_generics ::tsunagi::SocketMessage for #name #ty_generics
        where
            Self: ::tsunagi::__private::serde::de::DeserializeOwned + ::std::marker::Sync,
            #predicates
        {
            fn decode(frame: ::tsunagi::Frame) -> ::std::result::Result<Self, ::tsunagi::Error> {
                ::tsunagi::__private::decode_json(frame)
            }
            fn encode(&self) -> ::std::result::Result<::tsunagi::Frame, ::tsunagi::Error> {
                ::tsunagi::__private::encode_json(self)
            }
            fn schema(
                registry: &mut ::tsunagi::schema::Registry,
            ) -> ::tsunagi::__private::Value {
                <Self as ::tsunagi::Schema>::schema(registry)
            }
        }
    }
    .into()
}

/// Derives `tsunagi::Schema`. Constraints go into `#[t(...)]` on fields.
#[proc_macro_derive(Schema, attributes(t, serde))]
pub fn derive_schema(item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(item as DeriveInput);
    expand(&input).unwrap_or_else(Error::into_compile_error).into()
}

fn with_schema_bounds(input: &DeriveInput) -> syn::Generics {
    let mut generics = input.generics.clone();
    for param in generics.type_params_mut() {
        param.bounds.push(syn::parse_quote!(::tsunagi::Schema));
    }
    generics
}

fn expand(input: &DeriveInput) -> Result<TokenStream> {
    let name = &input.ident;
    let container = Serde::parse(&input.attrs)?;
    let docs = doc_comment(&input.attrs);

    if let (Some(_), Data::Struct(_)) = (&container.tag, &input.data) {
        return Err(Error::new(name.span(), "#[serde(tag)] is only supported on enums"));
    }

    let (schema, validate) = match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => {
                let fields = parse_fields(&fields.named, container.rename_all, container.optional)?;
                let schema = object_schema(&fields);
                let checks = fields.iter().map(|f| {
                    let ident = f.ident;
                    f.checks(quote!(&self.#ident))
                });
                (schema, quote!(#(#checks)*))
            }
            Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                let field = &fields.unnamed[0];
                let ty = &field.ty;
                let rules = Rules::parse(&field.attrs)?;
                let extra = rules.schema();
                let checks = rules.checks(&quote!(&self.0));
                (
                    quote! {{
                        let mut schema = <#ty as ::tsunagi::Schema>::schema(registry);
                        #extra
                        schema
                    }},
                    quote! {
                        #checks
                        ::tsunagi::Schema::validate(&self.0, path, issues);
                    },
                )
            }
            other => {
                return Err(Error::new(
                    other.span(),
                    "models must have named fields or wrap exactly one value",
                ));
            }
        },
        Data::Enum(data) => expand_enum(name, data, &container)?,
        Data::Union(_) => return Err(Error::new(name.span(), "unions cannot be models")),
    };

    let docs = docs.map(|d| quote!(::tsunagi::__private::put(&mut schema, "description", #d);));
    let title = unraw(name);
    let generics = with_schema_bounds(input);
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::tsunagi::Schema for #name #ty_generics #where_clause {
            fn schema(registry: &mut ::tsunagi::schema::Registry) -> ::tsunagi::__private::Value {
                registry.component::<Self>(#title, |registry| {
                    #[allow(unused_mut)]
                    let mut schema = #schema;
                    #docs
                    schema
                })
            }
            #[allow(unused_variables)]
            fn validate(
                &self,
                path: &mut ::tsunagi::schema::Path,
                issues: &mut ::std::vec::Vec<::tsunagi::schema::Issue>,
            ) {
                #validate
            }
        }
    })
}

fn expand_enum(
    name: &syn::Ident,
    data: &syn::DataEnum,
    container: &Serde,
) -> Result<(TokenStream, TokenStream)> {
    let mut units = Vec::new();
    let mut schemas = Vec::new();
    let mut arms = Vec::new();
    for variant in &data.variants {
        let serde = Serde::parse(&variant.attrs)?;
        if serde.skip {
            continue;
        }
        let ident = &variant.ident;
        let wire = serde.name(&unraw(ident), container.rename_all, true);
        let tag = container.tag.as_ref();
        match &variant.fields {
            Fields::Unit => match tag {
                None => units.push(wire),
                Some(tag) => schemas.push(quote!(::tsunagi::__private::tagged(None, #tag, #wire))),
            },
            Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                let ty = &fields.unnamed[0].ty;
                let rules = Rules::parse(&fields.unnamed[0].attrs)?;
                let extra = rules.schema();
                let checks = rules.checks(&quote!(value));
                let inner = quote! {{
                    let mut schema = <#ty as ::tsunagi::Schema>::schema(registry);
                    #extra
                    schema
                }};
                schemas.push(wrap_variant(inner, tag, &wire));
                let enter = tag.is_none().then(|| quote!(path.push(#wire);));
                let leave = tag.is_none().then(|| quote!(path.pop();));
                arms.push(quote! {
                    #name::#ident(value) => {
                        #enter
                        #checks
                        ::tsunagi::Schema::validate(value, path, issues);
                        #leave
                    }
                });
            }
            Fields::Named(fields) => {
                let fields = parse_fields(&fields.named, serde.rename_all, false)?;
                schemas.push(wrap_variant(object_schema(&fields), tag, &wire));
                let bindings: Vec<_> =
                    fields.iter().map(|f| format_ident!("field_{}", unraw(f.ident))).collect();
                let idents = fields.iter().map(|f| f.ident);
                let checks = fields.iter().zip(&bindings).map(|(f, b)| f.checks(quote!(#b)));
                let enter = tag.is_none().then(|| quote!(path.push(#wire);));
                let leave = tag.is_none().then(|| quote!(path.pop();));
                arms.push(quote! {
                    #name::#ident { #(#idents: #bindings,)* .. } => {
                        #enter
                        #(#checks)*
                        #leave
                    }
                });
            }
            other => {
                return Err(Error::new(
                    other.span(),
                    "tuple variants with several values are not supported; name the fields",
                ));
            }
        }
    }
    if !units.is_empty() {
        schemas.insert(
            0,
            quote!(::tsunagi::__private::json!({ "type": "string", "enum": [#(#units),*] })),
        );
    }
    let schema = if schemas.len() == 1 {
        schemas.remove(0)
    } else {
        quote!(::tsunagi::__private::one_of(::std::vec![#(#schemas),*]))
    };
    let validate = quote! {
        #[allow(unreachable_patterns)]
        match self {
            #(#arms)*
            _ => {}
        }
    };
    Ok((schema, validate))
}

fn wrap_variant(inner: TokenStream, tag: Option<&String>, wire: &str) -> TokenStream {
    match tag {
        Some(tag) => quote!({
            let inner = #inner;
            ::tsunagi::__private::tagged(Some(inner), #tag, #wire)
        }),
        None => quote!({
            let inner = #inner;
            ::tsunagi::__private::keyed(#wire, inner)
        }),
    }
}

/// The name without the `r#` of raw identifiers.
fn unraw(ident: &syn::Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").map(ToOwned::to_owned).unwrap_or(name)
}

struct Property<'a> {
    ident: &'a syn::Ident,
    ty: &'a syn::Type,
    wire: String,
    default: bool,
    docs: Option<String>,
    rules: Rules,
}

impl Property<'_> {
    fn checks(&self, value: TokenStream) -> TokenStream {
        let wire = &self.wire;
        let checks = self.rules.checks(&value);
        quote! {
            path.push(#wire);
            #checks
            ::tsunagi::Schema::validate(#value, path, issues);
            path.pop();
        }
    }
}

fn parse_fields<'a>(
    fields: impl IntoIterator<Item = &'a Field>,
    rename_all: Option<Case>,
    all_default: bool,
) -> Result<Vec<Property<'a>>> {
    let mut out = Vec::new();
    for field in fields {
        let serde = Serde::parse(&field.attrs)?;
        if serde.skip {
            continue;
        }
        let ident = field.ident.as_ref().expect("named field");
        out.push(Property {
            ident,
            ty: &field.ty,
            wire: serde.name(&unraw(ident), rename_all, false),
            default: all_default || serde.optional,
            docs: doc_comment(&field.attrs),
            rules: Rules::parse(&field.attrs)?,
        });
    }
    Ok(out)
}

fn object_schema(fields: &[Property]) -> TokenStream {
    let props = fields.iter().map(|f| {
        let (ty, wire) = (f.ty, &f.wire);
        let extra = f.rules.schema();
        let docs = f
            .docs
            .as_ref()
            .map(|d| quote!(::tsunagi::__private::put(&mut schema, "description", #d);));
        let required = !f.default;
        quote! {
            {
                #[allow(unused_mut)]
                let mut schema = <#ty as ::tsunagi::Schema>::schema(registry);
                #docs
                #extra
                object.property(#wire, schema, #required && !<#ty as ::tsunagi::Schema>::OPTIONAL);
            }
        }
    });
    quote! {{
        #[allow(unused_mut)]
        let mut object = ::tsunagi::__private::Object::default();
        #(#props)*
        object.finish()
    }}
}

/// The part of serde's attributes that changes what goes over the wire.
#[derive(Default)]
struct Serde {
    rename: Option<String>,
    rename_all: Option<Case>,
    tag: Option<String>,
    optional: bool,
    skip: bool,
}

impl Serde {
    fn parse(attrs: &[Attribute]) -> Result<Self> {
        let mut out = Self::default();
        for attr in attrs.iter().filter(|a| a.path().is_ident("serde")) {
            attr.parse_nested_meta(|meta| {
                let key = meta.path.get_ident().map(ToString::to_string);
                match key.as_deref().unwrap_or_default() {
                    "rename" if meta.input.peek(Token![=]) => {
                        out.rename = Some(meta.value()?.parse::<LitStr>()?.value());
                    }
                    "rename_all" if meta.input.peek(Token![=]) => {
                        let value: LitStr = meta.value()?.parse()?;
                        out.rename_all = Some(Case::parse(&value)?);
                    }
                    "tag" => out.tag = Some(meta.value()?.parse::<LitStr>()?.value()),
                    "skip" => out.skip = true,
                    // The schema describes both directions, so a field that is missing
                    // in one of them cannot be required.
                    "default" | "skip_serializing" | "skip_serializing_if"
                    | "skip_deserializing" => {
                        out.optional = true;
                        if meta.input.peek(Token![=]) {
                            meta.value()?.parse::<Expr>()?;
                        }
                    }
                    // These change the wire format in ways the schema would get wrong.
                    key @ ("flatten" | "untagged" | "content" | "rename" | "rename_all"
                    | "rename_all_fields" | "from" | "try_from" | "into" | "transparent" | "with" | "serialize_with" | "deserialize_with") => {
                        return Err(meta.error(format!(
                            "this form of #[serde({key})] is not supported by Schema; implement Schema by hand"
                        )));
                    }
                    _ => {
                        if meta.input.peek(Token![=]) {
                            meta.value()?.parse::<Expr>()?;
                        } else if meta.input.peek(syn::token::Paren) {
                            meta.input.parse::<proc_macro2::TokenTree>()?;
                        }
                    }
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn name(&self, raw: &str, rename_all: Option<Case>, variant: bool) -> String {
        match (&self.rename, rename_all) {
            (Some(name), _) => name.clone(),
            (None, Some(case)) => case.apply(raw, variant),
            (None, None) => raw.to_owned(),
        }
    }
}

#[derive(Clone, Copy)]
enum Case {
    Lower,
    Upper,
    Pascal,
    Camel,
    Snake,
    ScreamingSnake,
    Kebab,
    ScreamingKebab,
}

impl Case {
    fn parse(value: &LitStr) -> Result<Self> {
        Ok(match value.value().as_str() {
            "lowercase" => Self::Lower,
            "UPPERCASE" => Self::Upper,
            "PascalCase" => Self::Pascal,
            "camelCase" => Self::Camel,
            "snake_case" => Self::Snake,
            "SCREAMING_SNAKE_CASE" => Self::ScreamingSnake,
            "kebab-case" => Self::Kebab,
            "SCREAMING-KEBAB-CASE" => Self::ScreamingKebab,
            _ => return Err(Error::new(value.span(), "unknown rename rule")),
        })
    }

    /// Mirrors serde: variants start as PascalCase, fields as snake_case.
    fn apply(self, raw: &str, variant: bool) -> String {
        let snake = if variant {
            let mut out = String::new();
            for (i, ch) in raw.char_indices() {
                if i > 0 && ch.is_uppercase() {
                    out.push('_');
                }
                out.extend(ch.to_lowercase());
            }
            out
        } else {
            raw.to_owned()
        };
        let pascal = || {
            if variant {
                return raw.to_owned();
            }
            snake
                .split('_')
                .map(|word| {
                    let mut chars = word.chars();
                    chars
                        .next()
                        .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
                        .unwrap_or_default()
                })
                .collect::<String>()
        };
        match self {
            Self::Lower if variant => raw.to_ascii_lowercase(),
            Self::Lower | Self::Snake => snake,
            Self::Upper if variant => raw.to_ascii_uppercase(),
            Self::Upper | Self::ScreamingSnake => snake.to_ascii_uppercase(),
            Self::Pascal => pascal(),
            Self::Camel => {
                let pascal = pascal();
                pascal[..1].to_ascii_lowercase() + &pascal[1..]
            }
            Self::Kebab => snake.replace('_', "-"),
            Self::ScreamingKebab => snake.to_ascii_uppercase().replace('_', "-"),
        }
    }
}

const FORMATS: [&str; 7] = ["email", "uuid", "uri", "date", "date-time", "ipv4", "ipv6"];

/// Constraints from `#[t(...)]`.
#[derive(Default)]
struct Rules {
    limits: Vec<(&'static str, &'static str, LitInt)>,
    /// `minimum` and `maximum`, which have the same name in JSON Schema.
    bounds: Vec<(&'static str, Number)>,
    pattern: Option<LitStr>,
    format: Option<LitStr>,
    content_type: Option<LitStr>,
    docs: Vec<(&'static str, Expr)>,
}

impl Rules {
    fn parse(attrs: &[Attribute]) -> Result<Self> {
        let mut out = Self::default();
        for attr in attrs.iter().filter(|a| a.path().is_ident("t")) {
            attr.parse_nested_meta(|meta| {
                let key = meta.path.get_ident().map(ToString::to_string);
                let key = key.as_deref().unwrap_or_default();
                match key {
                    "min_length" => {
                        out.limits.push(("min_length", "minLength", meta.value()?.parse()?))
                    }
                    "max_length" => {
                        out.limits.push(("max_length", "maxLength", meta.value()?.parse()?))
                    }
                    "min_items" => {
                        out.limits.push(("min_items", "minItems", meta.value()?.parse()?))
                    }
                    "max_items" => {
                        out.limits.push(("max_items", "maxItems", meta.value()?.parse()?))
                    }
                    "max_size" => {
                        out.limits.push(("max_size", "maxLength", meta.value()?.parse()?));
                    }
                    "content_type" => out.content_type = Some(meta.value()?.parse()?),
                    "minimum" => out.bounds.push(("minimum", number(meta.value()?.parse()?)?)),
                    "maximum" => out.bounds.push(("maximum", number(meta.value()?.parse()?)?)),
                    "pattern" => {
                        let pattern: LitStr = meta.value()?.parse()?;
                        if let Err(err) = regex::Regex::new(&pattern.value()) {
                            return Err(Error::new(
                                pattern.span(),
                                format!("invalid pattern: {err}"),
                            ));
                        }
                        out.pattern = Some(pattern);
                    }
                    "format" => {
                        let format: LitStr = meta.value()?.parse()?;
                        if !FORMATS.contains(&format.value().as_str()) {
                            return Err(Error::new(
                                format.span(),
                                format!("unknown format, expected one of: {}", FORMATS.join(", ")),
                            ));
                        }
                        out.format = Some(format);
                    }
                    "description" => out.docs.push(("description", meta.value()?.parse()?)),
                    "example" => out.docs.push(("example", meta.value()?.parse()?)),
                    _ => return Err(meta.error(
                        "unknown constraint, expected one of: min_length, max_length, min_items, \
                         max_items, minimum, maximum, max_size, content_type, pattern, format, description, example",
                    )),
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn schema(&self) -> TokenStream {
        let limits = self.limits.iter().map(|(_, key, value)| quote!((#key, #value)));
        let bounds = self.bounds.iter().map(|(key, Number { json, .. })| quote!((#key, #json)));
        let pattern = self.pattern.iter().map(|value| quote!(("pattern", #value)));
        let format = self.format.iter().map(|value| quote!(("format", #value)));
        let content_type =
            self.content_type.iter().map(|value| quote!(("contentMediaType", #value)));
        let docs = self.docs.iter().map(|(key, value)| quote!((#key, #value)));
        let all = limits.chain(bounds).chain(pattern).chain(format).chain(content_type).chain(docs);
        let puts = all.map(|pair| {
            quote! {{
                let (key, value) = #pair;
                ::tsunagi::__private::put(&mut schema, key, value);
            }}
        });
        quote!(#(#puts)*)
    }

    fn checks(&self, value: &TokenStream) -> TokenStream {
        let limits = self.limits.iter().map(|(name, _, limit)| {
            let check = format_ident!("{name}");
            quote!(::tsunagi::schema::check::#check(#value, #limit, path, issues);)
        });
        let bounds = self.bounds.iter().map(|(name, Number { bound, .. })| {
            let check = format_ident!("{name}");
            quote!(::tsunagi::schema::check::#check(#value, #bound, path, issues);)
        });
        let pattern = self.pattern.iter().map(|pattern| {
            quote! {{
                static PATTERN: ::std::sync::LazyLock<::tsunagi::__private::Regex> =
                    ::std::sync::LazyLock::new(|| {
                        ::tsunagi::__private::Regex::new(#pattern).expect("checked at compile time")
                    });
                ::tsunagi::schema::check::pattern(#value, &PATTERN, path, issues);
            }}
        });
        let format = self
            .format
            .iter()
            .map(|format| quote!(::tsunagi::schema::check::format(#value, #format, path, issues);));
        let content_type = self.content_type.iter().map(
            |wanted| quote!(::tsunagi::schema::check::content_type(#value, #wanted, path, issues);),
        );
        quote!(#(#limits)* #(#bounds)* #(#pattern)* #(#format)* #(#content_type)*)
    }
}

/// A number as a JSON value and as a bound for the check.
struct Number {
    json: TokenStream,
    bound: TokenStream,
}

/// Accepts a number literal with an optional minus sign.
fn number(expr: Expr) -> Result<Number> {
    let (literal, negative) = match &expr {
        Expr::Unary(ExprUnary { op: UnOp::Neg(_), expr, .. }) => (&**expr, true),
        other => (other, false),
    };
    let num = quote!(::tsunagi::schema::check::Num);
    match literal {
        Expr::Lit(ExprLit { lit: Lit::Int(int), .. }) => {
            let value = int.base10_parse::<i128>()? * if negative { -1 } else { 1 };
            let json = match (i64::try_from(value), u64::try_from(value)) {
                (Ok(value), _) => quote!(#value),
                (_, Ok(value)) => quote!(#value),
                _ => return Err(Error::new(expr.span(), "this number does not fit into 64 bits")),
            };
            Ok(Number { json, bound: quote!(#num::Int(#value)) })
        }
        Expr::Lit(ExprLit { lit: Lit::Float(float), .. }) => {
            let value = float.base10_parse::<f64>()? * if negative { -1.0 } else { 1.0 };
            Ok(Number { json: quote!(#value), bound: quote!(#num::Float(#value)) })
        }
        _ => Err(Error::new(expr.span(), "expected a number")),
    }
}

fn doc_comment(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<_> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta.require_name_value().ok()?.value {
            Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) => Some(text.value().trim().to_owned()),
            _ => None,
        })
        .collect();
    let text = lines.join("\n").trim().to_owned();
    (!text.is_empty()).then_some(text)
}
