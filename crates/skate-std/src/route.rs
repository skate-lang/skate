//! `@skate.http`'s routes: a pattern in URL Pattern syntax, matched
//! against a request's raw path, its values read into a type; and the
//! table that picks the most specific route for a request.
//!
//! A `Route` is a resource holding its pattern and its parameters' type,
//! so it can be a top-level constant and match without being told the
//! type again. `add` is native for the same reason: it is called with the
//! handler's concrete parameters' type, where a generic Skate function
//! would only see its type variable.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use indexmap::IndexMap;
use regex::Regex;
use skate_bytecode::{TypeDesc, Width};
use skate_route::{Pattern, Relation};
use skate_vm::{Args, Json, Resource, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Route.create", create),
    ("@skate.http.Route.match", match_route),
    ("@skate.http.Route.fill", fill),
    ("@skate.http.Routes.add", add),
    ("@skate.http.fileContentType", file_content_type),
    ("@skate.http.routeRequest", dispatch),
    ("@skate.http.trustedOrigins", trusted_origins),
];

const KIND: &str = "Route";

thread_local! {
    /// Patterns parsed and compiled, by their text.
    static COMPILED: RefCell<HashMap<String, Rc<(Pattern, Regex)>>> = RefCell::new(HashMap::new());
}

/// The pattern and its regex, parsed once per thread.
fn compiled(source: &str) -> Result<Rc<(Pattern, Regex)>, Trap> {
    if let Some(found) = COMPILED.with(|c| c.borrow().get(source).cloned()) {
        return Ok(found);
    }
    let pattern = skate_route::parse(source).map_err(|error| {
        panic(format!(
            "`{source}` isn't a route pattern: {}",
            error.message
        ))
    })?;
    let regex = Regex::new(&pattern.regex())
        .map_err(|error| panic(format!("`{source}` couldn't be compiled: {error}")))?;
    let pair = Rc::new((pattern, regex));
    COMPILED.with(|c| c.borrow_mut().insert(source.to_string(), pair.clone()));
    Ok(pair)
}

/// A route's pattern and parameters' type.
fn route_of(value: &Value) -> Result<(String, TypeDesc), Trap> {
    match value {
        Value::Resource(resource) if resource.kind == KIND => Ok((
            resource.settings.clone(),
            resource.ty.clone().unwrap_or(TypeDesc::Null),
        )),
        _ => Err(wrong("a `Route` that isn't one")),
    }
}

/// The field names of a record type, in its layout's order.
fn field_names(vm: &Vm<'_>, ty: &TypeDesc) -> Vec<String> {
    let TypeDesc::Record { tag, .. } = ty else {
        return Vec::new();
    };
    let code = vm.code();
    let Some(layout) = code.layouts.get(usize::from(tag.0)) else {
        return Vec::new();
    };
    layout
        .fields
        .iter()
        .map(|f| code.fields[usize::from(f.0)].clone())
        .collect()
}

/// A route value for `source`, its names checked against `ty`'s fields.
/// A literal pattern was checked when the program was; this catches one
/// built at run time.
fn new_route(vm: &Vm<'_>, source: String, ty: TypeDesc) -> Result<Value, Trap> {
    let pair = compiled(&source)?;
    let names: Vec<String> = pair.0.params().into_iter().map(|p| p.name).collect();
    let fields = field_names(vm, &ty);
    for name in &names {
        if !fields.contains(name) {
            return Err(panic(format!(
                "`{source}` has `:{name}`, and the parameters' type has no field `{name}`"
            )));
        }
    }
    for field in &fields {
        if !names.contains(field) {
            return Err(panic(format!(
                "the parameters' type has a field `{field}`, and `{source}` has no `:{field}`"
            )));
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    ty.hash(&mut hasher);
    Ok(Value::Resource(Rc::new(Resource {
        id: hasher.finish(),
        kind: KIND.to_string(),
        settings: source,
        ty: Some(ty),
    })))
}

/// `Route.create(pattern, Params)`.
fn create(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let source = vm.arg(args, 0).as_str().to_string();
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a route without its parameters' type"));
    };
    new_route(vm, source, (*ty).clone())
}

/// The route's values for a raw path, as a JSON object of text for the
/// decoder: each segment percent-decoded after splitting, a repeated
/// parameter as an array, an absent optional one `null`. `None` when the
/// path doesn't match.
fn captures(source: &str, raw_path: &str) -> Result<Option<Value>, Trap> {
    let pair = compiled(source)?;
    let (pattern, regex) = (&pair.0, &pair.1);
    let Some(found) = regex.captures(raw_path) else {
        return Ok(None);
    };
    let mut object: IndexMap<String, Value> = IndexMap::new();
    for param in pattern.params() {
        let Some(text) = found.name(&param.name) else {
            object.insert(param.name, Value::json(Json::Null));
            continue;
        };
        let value = if param.repeated {
            Value::json(Json::Array(
                text.as_str()
                    .split('/')
                    .map(|segment| Value::json(Json::String(crate::http::path_decode(segment))))
                    .collect(),
            ))
        } else {
            Value::json(Json::String(crate::http::path_decode(text.as_str())))
        };
        object.insert(param.name, value);
    }
    Ok(Some(Value::json(Json::Object(object))))
}

/// The request with the route's values in `params`, if the route takes
/// it: its raw path matches, and every value fits its type
/// (`/entries/abc` and `/entries/042` don't, for an `integer`). The
/// values pass through their fields' setters, as every decoder's do.
fn matched(vm: &mut Vm<'_>, route: &Value, request: &Value) -> Result<Option<Value>, Trap> {
    let (source, ty) = route_of(route)?;
    let url = vm.field(request, "url");
    let raw_path = vm.field(&url, "rawPath");
    let Some(values) = captures(&source, raw_path.as_str())? else {
        return Ok(None);
    };
    let Ok(params) = crate::json::decode_path(vm, &ty, &values) else {
        return Ok(None);
    };
    let params = crate::json::gated(vm, &ty, params)?;
    Ok(Some(vm.std_record(
        "Request",
        &[
            ("method", vm.field(request, "method")),
            ("url", url),
            ("headers", vm.field(request, "headers")),
            ("body", vm.field(request, "body")),
            ("params", params),
        ],
    )))
}

/// `route.match(request)`.
fn match_route(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let route = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    Ok(matched(vm, &route, &request)?.unwrap_or(Value::Null))
}

/// `route.fill(values)`: the path, each value percent-encoded.
fn fill(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (source, _) = route_of(vm.arg(args, 0))?;
    let values = vm.arg(args, 1).clone();
    Ok(Value::str(fill_pattern(vm, &source, &values)?))
}

/// A URL Pattern path filled from a record of values, each escaped for
/// its segment: `route.fill` and `Request.create`'s `params`.
pub(crate) fn fill_pattern(vm: &Vm<'_>, source: &str, values: &Value) -> Result<String, Trap> {
    let pair = compiled(source)?;
    let text_of = |value: &Value| -> Vec<String> {
        match value {
            Value::Null => Vec::new(),
            Value::Array(items) => items
                .iter()
                .map(|item| skate_vm::text(item, Width::S64))
                .collect(),
            other => vec![skate_vm::text(other, Width::S64)],
        }
    };
    pair.0
        .fill(&|name| text_of(&vm.field(values, name)))
        .map_err(|why| panic(format!("`{source}` can't be filled: {why}")))
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `routes.add(method, pattern, handler)`: a copy with one more route,
/// refused if it conflicts with one already there for the method. The
/// last argument is the handler's parameters' type, put in by the
/// checker.
fn add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let method = vm.arg(args, 1).clone();
    let source = vm.arg(args, 2).as_str().to_string();
    let handler = vm.arg(args, 3).clone();
    let Value::Type(ty) = vm.arg(args, 4).clone() else {
        return Err(wrong("a route added without its parameters' type"));
    };
    let route = new_route(vm, source.clone(), (*ty).clone())?;
    let mut methods = items(&vm.field(&routes, "methods"));
    let mut existing = items(&vm.field(&routes, "routes"));
    let mut handlers = items(&vm.field(&routes, "handlers"));
    let new = compiled(&source)?;
    for (other_method, other) in methods.iter().zip(&existing) {
        if other_method.as_str() != method.as_str() {
            continue;
        }
        let (other_source, _) = route_of(other)?;
        if new.0.relation(&compiled(&other_source)?.0) == Relation::Conflict {
            return Err(panic(format!(
                "the routes `{m} {other_source}` and `{m} {source}` conflict: a path can match both, and neither is more specific",
                m = method.as_str()
            )));
        }
    }
    methods.push(method);
    existing.push(route);
    handlers.push(handler);
    Ok(vm.std_record(
        "Routes",
        &[
            ("checkOrigin", vm.field(&routes, "checkOrigin")),
            ("methods", Value::array(methods)),
            ("routes", Value::array(existing)),
            ("handlers", Value::array(handlers)),
        ],
    ))
}

/// `addFile`'s checks when the table is built, for what `skate check`
/// couldn't see: the route's path must be fixed, and the content type is
/// the one given, or the file's extension's. A failure is a panic, at
/// load for a top-level table, so the program doesn't start.
fn file_content_type(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str().to_string();
    let file = vm.arg(args, 1).as_str().to_string();
    // A pattern that doesn't parse is `add`'s to report.
    if let Ok(pattern) = skate_route::parse(&path)
        && let Some(at) = pattern.first_varying()
    {
        return Err(panic(format!(
            "`addFile` serves one file at one path, and `{path}` has `{}`, which matches more than one: write the whole path, or use `add` with a handler",
            &path[at]
        )));
    }
    match vm.arg(args, 2) {
        Value::Null => {}
        given => return Ok(given.clone()),
    }
    match skate_route::content_type::content_type(&file) {
        Some(found) => Ok(Value::str(found)),
        None => {
            let shown = skate_route::content_type::extension(&file)
                .map_or("no extension".to_string(), |e| format!("`.{e}`"));
            Err(panic(format!(
                "`addFile` can't tell the content type of `{file}` from {shown}: pass one as the third argument, such as `'application/octet-stream'`"
            )))
        }
    }
}

/// Whether a route added for `route` answers a request with `asked`: a
/// `GET` route answers `HEAD` too (RFC 9110), and the server sends
/// `HEAD` its headers without the body.
fn answers(route: &str, asked: &str) -> bool {
    route == asked || (route == "GET" && asked == "HEAD")
}

/// `routes.dispatch(context, request, response)` once the origin is
/// checked (`routeRequest`): the handler of the most
/// specific route that takes the request; one whose values don't fit is
/// passed over, so a less specific route may take the path. Otherwise a
/// failed `MethodNotAllowed` when a route has the path for other
/// methods, or a failed `NotFound`.
fn dispatch(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let context = vm.arg(args, 1).clone();
    let request = vm.arg(args, 2).clone();
    let response = vm.arg(args, 3).clone();
    let methods = items(&vm.field(&routes, "methods"));
    let all = items(&vm.field(&routes, "routes"));
    let handlers = items(&vm.field(&routes, "handlers"));
    let asked = vm.field(&request, "method").as_str().to_string();
    let url = vm.field(&request, "url");
    let raw_path = vm.field(&url, "rawPath").as_str().to_string();

    // The routes that take the path (its values fitting their types), by
    // method: `/entries/abc` is no page at all for `/entries/:id`.
    let mut candidates: Vec<usize> = Vec::new();
    let mut allowed: Vec<String> = Vec::new();
    for (i, route) in all.iter().enumerate() {
        let (source, _) = route_of(route)?;
        if captures(&source, &raw_path)?.is_none() || matched(vm, route, &request)?.is_none() {
            continue;
        }
        let method = methods[i].as_str();
        for name in [method, "HEAD"] {
            let added = name == method || method == "GET";
            if added && !allowed.iter().any(|a| a == name) {
                allowed.push(name.to_string());
            }
        }
        if answers(method, &asked) {
            candidates.push(i);
        }
    }
    // Most specific first: the table refused conflicts, so any two that
    // share a path are ordered.
    let mut ordered: Vec<(usize, Rc<(Pattern, Regex)>)> = Vec::new();
    for i in candidates {
        ordered.push((i, compiled(&route_of(&all[i])?.0)?));
    }
    ordered.sort_by(|(_, a), (_, b)| match a.0.relation(&b.0) {
        Relation::MoreSpecific => std::cmp::Ordering::Less,
        Relation::LessSpecific => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    });
    for (i, _) in ordered {
        if let Some(matched) = matched(vm, &all[i], &request)? {
            let handler = handlers[i].clone();
            return vm.call_value(&handler, vec![context, matched, response]);
        }
    }
    let error = if allowed.is_empty() {
        let path = vm.field(&url, "path");
        vm.std_record(
            "NotFound",
            &[(
                "reason",
                Value::str(format!("no page at {}", path.as_str())),
            )],
        )
    } else {
        vm.std_record(
            "MethodNotAllowed",
            &[(
                "allowed",
                Value::array(allowed.into_iter().map(Value::str).collect()),
            )],
        )
    };
    Ok(Value::failure(error, Vec::new()))
}

static TRUSTED_ORIGINS: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

thread_local! {
    static THREAD_TRUSTED_ORIGINS: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// The profile's `[http] trustedOrigins`, which `request.checkOrigin()`
/// lets through, set as [`crate::set_destinations`] sets destinations:
/// once for a server, or for this thread only with `thread`.
pub fn set_trusted_origins(list: &[skate_config::Destination], thread: bool) {
    let list: Vec<String> = list.iter().map(skate_config::Destination::text).collect();
    if thread {
        THREAD_TRUSTED_ORIGINS.with(|t| *t.borrow_mut() = Some(list));
    } else {
        *TRUSTED_ORIGINS.write().unwrap_or_else(|e| e.into_inner()) = list;
    }
}

/// `trustedOrigins()`: each as a browser writes it in `Origin`.
fn trusted_origins(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    let list = THREAD_TRUSTED_ORIGINS
        .with(|t| t.borrow().clone())
        .unwrap_or_else(|| {
            TRUSTED_ORIGINS
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        });
    Ok(Value::array(list.into_iter().map(Value::str).collect()))
}
