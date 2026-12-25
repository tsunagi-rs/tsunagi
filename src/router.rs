use std::{collections::HashMap, sync::Arc};

use http::Method;

use crate::{Error, context::decode_param};

/// Finds routes by method and path.
///
/// Every method has its own tree, so that `GET /a/:id` still matches `/a/new`
/// when only `POST /a/new` exists. Wildcards are kept apart and tried last, as
/// they may overlap with anything.
pub(crate) struct Router<T> {
    exact: Trees<T>,
    wildcard: Trees<T>,
}

/// `None` is the tree for any method.
type Trees<T> = HashMap<Option<Method>, matchit::Router<Entry<T>>>;

struct Entry<T> {
    names: Vec<Arc<str>>,
    value: Arc<T>,
}

pub(crate) struct Match<T> {
    pub value: Arc<T>,
    pub params: Vec<(Arc<str>, String)>,
}

impl<T> Router<T> {
    pub(crate) fn new() -> Self {
        Self { exact: HashMap::new(), wildcard: HashMap::new() }
    }

    /// `method: None` matches every method.
    pub(crate) fn insert(
        &mut self,
        method: Option<Method>,
        path: &Pattern,
        value: Arc<T>,
    ) -> Result<(), String> {
        let is_wildcard = matches!(path.0.last(), Some(Segment::Wildcard(_)));
        let trees = if is_wildcard { &mut self.wildcard } else { &mut self.exact };
        let tree = trees.entry(method).or_default();
        let names = path.names().map(Into::into).collect();
        tree.insert(path.to_matchit(), Entry { names, value }).map_err(|err| err.to_string())
    }

    pub(crate) fn find(&self, method: &Method, path: &str) -> Result<Match<T>, Error> {
        let canonical = canonical(path);
        let path = canonical.as_deref().unwrap_or(path);
        // A trailing slash is optional.
        let trimmed = match path.trim_end_matches('/') {
            "" => "/",
            trimmed => trimmed,
        };
        let get = (method == Method::HEAD).then_some(Some(Method::GET));
        let methods = [Some(Some(method.clone())), get, Some(None)];
        // Only a wildcard may care about the slash.
        for (trees, path) in
            [(&self.exact, trimmed), (&self.wildcard, path), (&self.wildcard, trimmed)]
        {
            for tree in methods.iter().flatten().filter_map(|method| trees.get(method)) {
                if let Ok(found) = tree.at(path) {
                    let values = found.params.iter().map(|(_, value)| decode_param(value));
                    let names = found.value.names.iter().cloned();
                    return Ok(Match {
                        params: names
                            .zip(values)
                            .map(|(name, value)| Ok((name, value?)))
                            .collect::<Result<_, Error>>()?,
                        value: found.value.value.clone(),
                    });
                }
            }
        }
        Err(Error::not_found())
    }
}

/// Decodes a path except for `/` and `%`, so that every spelling of a character
/// matches the same route. `None` if the result is not UTF-8.
fn canonical(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let hex = |i: usize| char::from(*bytes.get(i)?).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = if bytes[i] == b'%' { hex(i + 1).zip(hex(i + 2)) } else { None };
        match escaped {
            Some((high, low)) => {
                match (high * 16 + low) as u8 {
                    b'/' => out.extend(b"%2F"),
                    b'%' => out.extend(b"%25"),
                    byte => out.push(byte),
                }
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// A parsed route path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pattern(Vec<Segment>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Static(String),
    Param(String),
    Wildcard(String),
}

impl Pattern {
    /// Parses `/users/:id`, `/files/*` and `/posts/:page?`. An optional
    /// parameter yields one pattern without and one with it; of several in a row,
    /// later ones need the earlier ones.
    pub(crate) fn parse(path: &str) -> Result<Vec<Self>, String> {
        let mut out = vec![Self::default()];
        // How many patterns at the end of `out` include the last optional.
        let mut complete = 1;
        let segments: Vec<_> = path.split('/').filter(|s| !s.is_empty()).collect();
        for (i, raw) in segments.iter().enumerate() {
            let segment = if let Some(name) = raw.strip_prefix(':') {
                let optional = name.ends_with('?');
                let name = name.trim_end_matches('?');
                let valid = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
                if name.is_empty() || !name.chars().all(valid) {
                    return Err(format!("`{raw}` is not a valid parameter"));
                }
                if optional {
                    let mut with = out[out.len() - complete..].to_vec();
                    with.iter_mut().for_each(|p| p.0.push(Segment::Param(name.to_owned())));
                    out.extend(with);
                    continue;
                }
                Segment::Param(name.to_owned())
            } else if let Some(name) = raw.strip_prefix('*') {
                if i + 1 != segments.len() {
                    return Err(format!("the wildcard `{raw}` must come last"));
                }
                Segment::Wildcard(if name.is_empty() { "wildcard" } else { name }.to_owned())
            } else {
                Segment::Static((*raw).to_owned())
            };
            out.iter_mut().for_each(|p| p.0.push(segment.clone()));
            complete = out.len();
        }
        for pattern in &out {
            let mut names: Vec<_> = pattern.names().collect();
            names.sort_unstable();
            if names.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err("a parameter name is used twice".to_owned());
            }
        }
        Ok(out)
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|segment| match segment {
            Segment::Static(_) => None,
            Segment::Param(name) | Segment::Wildcard(name) => Some(name.as_str()),
        })
    }

    fn render(&self, mut write: impl FnMut(&Segment, usize) -> String) -> String {
        if self.0.is_empty() {
            return "/".to_owned();
        }
        self.0.iter().enumerate().map(|(i, s)| format!("/{}", write(s, i))).collect()
    }

    /// Names are positional here, so that routes may name the same position
    /// differently.
    fn to_matchit(&self) -> String {
        self.render(|segment, i| match segment {
            Segment::Static(text) => {
                let text = canonical(text).unwrap_or_else(|| text.clone());
                text.replace('{', "{{").replace('}', "}}")
            }
            Segment::Param(_) => format!("{{p{i}}}"),
            Segment::Wildcard(_) => format!("{{*p{i}}}"),
        })
    }

    /// Equal for patterns that differ only in the names of parameters.
    pub(crate) fn shape(&self) -> String {
        self.to_matchit()
    }

    pub(crate) fn to_openapi(&self) -> String {
        self.render(|segment, _| match segment {
            Segment::Static(text) => text.clone(),
            Segment::Param(name) | Segment::Wildcard(name) => format!("{{{name}}}"),
        })
    }
}

impl std::fmt::Display for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.render(|segment, _| match segment {
            Segment::Static(text) => text.clone(),
            Segment::Param(name) => format!(":{name}"),
            Segment::Wildcard(name) => format!("*{name}"),
        }))
    }
}
