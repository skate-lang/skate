//! `@skate.html`'s resource URLs: what `ResourceUrl.fromString` accepts,
//! a path on this site or an `https` URL on an origin the profile lists
//! in `[html] resourceOrigins`.

use std::cell::RefCell;
use std::sync::RwLock;

use skate_vm::{Args, Trap, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[("@skate.html.findResourceRefusal", find_resource_refusal)];

/// An origin a resource may load from: an `https` host and its port.
type Origin = (String, u16);

static RESOURCE_ORIGINS: RwLock<Vec<Origin>> = RwLock::new(Vec::new());

thread_local! {
    static THREAD_RESOURCE_ORIGINS: RefCell<Option<Vec<Origin>>> = const { RefCell::new(None) };
}

/// The profile's `[html] resourceOrigins`, set as
/// [`crate::set_trusted_origins`] sets the trusted ones: once for a
/// server, or for this thread only with `thread`. `skate.toml` lists
/// only `https` origins.
pub fn set_resource_origins(list: &[skate_config::Destination], thread: bool) {
    let list: Vec<Origin> = list
        .iter()
        .filter(|origin| origin.scheme == "https")
        .map(|origin| (origin.host.clone(), origin.port))
        .collect();
    if thread {
        THREAD_RESOURCE_ORIGINS.with(|t| *t.borrow_mut() = Some(list));
    } else {
        *RESOURCE_ORIGINS.write().unwrap_or_else(|e| e.into_inner()) = list;
    }
}

fn read_resource_origins() -> Vec<Origin> {
    THREAD_RESOURCE_ORIGINS
        .with(|t| t.borrow().clone())
        .unwrap_or_else(|| {
            RESOURCE_ORIGINS
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        })
}

/// `findResourceRefusal(url)`: why `url` can't be a `ResourceUrl`, or
/// `null` when it can.
fn find_resource_refusal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = vm.arg(args, 0).as_str();
    Ok(find_refusal(url, &read_resource_origins()).map_or(Value::Null, Value::str))
}

/// Why `url` can't be a resource URL given `origins`, or `None`.
fn find_refusal(url: &str, origins: &[Origin]) -> Option<String> {
    if url.is_empty() {
        return Some(
            "it's empty: write a path on this site, such as `/js/app.js`, or an `https` URL"
                .to_string(),
        );
    }
    // A browser drops some of these and trims others, so the URL it
    // reads could differ from the one checked here: `/\t/evil.example`
    // is `//evil.example` to it.
    if let Some(c) = url.chars().find(|c| c.is_control() || c.is_whitespace()) {
        return Some(format!(
            "it holds {}, which a browser drops or reads differently: percent-encode it (`%20` for a space)",
            skate_hub::headers::describe_char(c)
        ));
    }
    if url.starts_with('/') {
        return skate_html::names_other_site(url).then(|| {
            "it starts with two slashes, which a browser reads as another site's address, not a path on this one".to_string()
        });
    }
    let scheme = match skate_html::url_scheme(url) {
        None => {
            return Some(
                "a relative path depends on the page it's on: start it with `/`, as `/js/app.js`"
                    .to_string(),
            );
        }
        Some(scheme) if scheme != "https" => {
            return Some(format!(
                "only a path on this site, such as `/js/app.js`, or an `https` URL can be one, and this is `{scheme}:`"
            ));
        }
        Some(scheme) => scheme,
    };
    let Some(after) = url[scheme.len() + 1..].strip_prefix("//") else {
        return Some("an `https` URL starts with `https://` and a host".to_string());
    };
    let authority = &after[..after.find(['/', '?', '#', '\\']).unwrap_or(after.len())];
    let (host, port) = match skate_config::destination(&format!("https://{authority}")) {
        Ok((_, host, port)) if !host.contains('*') => (host, port),
        _ => return Some(format!("`{authority}` isn't a host and an optional port")),
    };
    if origins.iter().any(|(h, p)| *h == host && *p == port) {
        return None;
    }
    let origin = if port == 443 {
        format!("https://{host}")
    } else {
        format!("https://{host}:{port}")
    };
    Some(format!(
        "`{origin}` isn't listed in `skate.toml`'s `[html] resourceOrigins`: add `'{origin}'` there to load from it"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_on_this_site_or_a_listed_origin() {
        let origins = vec![
            ("cdn.example".to_string(), 443),
            ("assets.example".to_string(), 8443),
        ];
        for accepted in [
            "/js/app.js",
            "/",
            "/a//b?x=//y#z",
            "https://cdn.example/x.js",
            "HTTPS://CDN.EXAMPLE/x.js",
            "https://cdn.example:443/x.js",
            "https://cdn.example",
            "https://assets.example:8443/x.css",
        ] {
            assert_eq!(find_refusal(accepted, &origins), None, "{accepted}");
        }
        for (refused, why) in [
            ("", "it's empty"),
            ("//evil.example/x.js", "two slashes"),
            ("/\\evil.example/x.js", "two slashes"),
            ("/\t/evil.example", "a tab"),
            (" /x.js", "a space"),
            ("js/app.js", "relative path"),
            ("http://cdn.example/x.js", "this is `http:`"),
            ("javascript:alert(1)", "this is `javascript:`"),
            ("data:text/javascript,1", "this is `data:`"),
            ("https:cdn.example/x.js", "starts with `https://`"),
            (
                "https://evil.example/x.js",
                "`https://evil.example` isn't listed",
            ),
            // The listed host on another port, and a host that only
            // starts like a listed one, are other origins.
            (
                "https://cdn.example:8443/x.js",
                "`https://cdn.example:8443` isn't listed",
            ),
            (
                "https://assets.example/x.css",
                "`https://assets.example` isn't listed",
            ),
            ("https://cdn.example.evil.example/x.js", "isn't listed"),
            ("https://cdn.example@evil.example/x.js", "isn't a host"),
        ] {
            let found = find_refusal(refused, &origins).unwrap_or_default();
            assert!(found.contains(why), "{refused:?}: {found}");
        }
    }
}
