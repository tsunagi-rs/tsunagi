use std::{collections::HashMap, sync::Arc};

use http::Method;

use crate::{Error, context::decode_param};

/// Finds routes by method and path.
///
/// Every method has its own tree, so that `GET /a/:id` still matches `/a/new`
/// when only `POST /a/new` exists.
pub(crate) struct Router<T> {
    methods: HashMap<Method, matchit::Router<Entry<T>>>,
    any: matchit::Router<Entry<T>>,
}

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
        Self { methods: HashMap::new(), any: matchit::Router::new() }
    }

    /// `method: None` matches every method.
    pub(crate) fn insert(
        &mut self,
        method: Option<Method>,
        path: &Pattern,
        value: Arc<T>,
    ) -> Result<(), String> {
        let tree = match method {
            Some(method) => self.methods.entry(method).or_default(),
            None => &mut self.any,
        };
        let names = path.names().map(Into::into).collect();
        tree.insert(path.to_matchit(), Entry { names, value }).map_err(|err| err.to_string())
    }

    pub(crate) fn find(&self, method: &Method, path: &str) -> Result<Match<T>, Error> {
        // A trailing slash is optional.
        let trimmed = match path.trim_end_matches('/') {
            "" => "/",
            trimmed => trimmed,
        };
        let get = (method == Method::HEAD).then_some(&Method::GET);
        let trees = [Some(method), get]
            .into_iter()
            .flatten()
            .filter_map(|method| self.methods.get(method))
            .chain([&self.any]);
        for tree in trees {
            for path in [path, trimmed] {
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
    /// parameter yields one pattern without and one with it.
    pub(crate) fn parse(path: &str) -> Result<Vec<Self>, String> {
        let mut out = vec![Self::default()];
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
                    let mut with = out.clone();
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
            Segment::Static(text) => text.replace('{', "{{").replace('}', "}}"),
            Segment::Param(_) => format!("{{p{i}}}"),
            Segment::Wildcard(_) => format!("{{*p{i}}}"),
        })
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
