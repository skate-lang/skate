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
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use regex::Regex;
use skate_bytecode::{TypeDesc, Width};
use skate_route::{Pattern, Relation};
use skate_vm::heap::Counted;
use skate_vm::{Args, Json, Record, Resource, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

mod tree;

use tree::{Found, Tree};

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
    Ok(values(&pair.0, &pair.1, raw_path))
}

/// [`captures`] for a pattern already compiled.
fn values(pattern: &Pattern, regex: &Regex, raw_path: &str) -> Option<Value> {
    let found = regex.captures(raw_path)?;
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
    Some(Value::json(Json::Object(object)))
}

/// The values read into the route's type, if they fit it.
fn decoded(vm: &mut Vm<'_>, ty: &TypeDesc, values: &Value) -> Result<Option<Value>, Trap> {
    let Ok(params) = crate::json::decode_path(vm, ty, values) else {
        return Ok(None);
    };
    Ok(Some(crate::json::gated(vm, ty, params)?))
}

/// `request` with `params`, a route's values.
fn with_params(vm: &Vm<'_>, request: &Value, url: Value, params: Value) -> Value {
    vm.std_record(
        "Request",
        &[
            ("method", vm.field(request, "method")),
            ("url", url),
            ("headers", vm.field(request, "headers")),
            ("body", vm.field(request, "body")),
            ("params", params),
        ],
    )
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
    let Some(params) = decoded(vm, &ty, &values)? else {
        return Ok(None);
    };
    Ok(Some(with_params(vm, request, url, params)))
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

/// A route table's tree, and each route's parameters' type.
struct Index {
    tree: Tree,
    types: Vec<TypeDesc>,
}

thread_local! {
    /// Each route table's index, built the first time the table is
    /// dispatched on this thread and kept while the table lives: for a
    /// top-level table, which each thread keeps once thawed, as long as
    /// the program is loaded. Keyed by the table's record, held weakly,
    /// so its address can't be reused while the entry is here; a record
    /// changed in place moves out of that allocation, so its entry no
    /// longer matches.
    static INDEXES: RefCell<Vec<Cached>> = const { RefCell::new(Vec::new()) };
}

/// A table's record, held weakly, and its index.
type Cached = (Weak<Counted<Record>>, Rc<Index>);

/// `routes`'s index, from this thread's cache or built now.
fn index_of(vm: &Vm<'_>, routes: &Value) -> Result<Rc<Index>, Trap> {
    let Value::Record(record) = routes else {
        return Err(wrong("a `Routes` that isn't one"));
    };
    let cached = INDEXES.with(|indexes| {
        indexes
            .borrow()
            .iter()
            .find(|(key, _)| key.strong_count() > 0 && key.as_ptr() == Rc::as_ptr(record))
            .map(|(_, index)| index.clone())
    });
    if let Some(index) = cached {
        return Ok(index);
    }
    let methods = items(&vm.field(routes, "methods"));
    let mut entries = Vec::new();
    let mut types = Vec::new();
    for (method, route) in methods.iter().zip(items(&vm.field(routes, "routes"))) {
        let (source, ty) = route_of(&route)?;
        entries.push(tree::Route {
            method: method.as_str().to_string(),
            compiled: compiled(&source)?,
        });
        types.push(ty);
    }
    let index = Rc::new(Index {
        tree: Tree::new(entries),
        types,
    });
    INDEXES.with(|indexes| {
        let mut indexes = indexes.borrow_mut();
        indexes.retain(|(key, _)| key.strong_count() > 0);
        indexes.push((Rc::downgrade(record), index.clone()));
    });
    Ok(index)
}

/// `routes.dispatch(context, request, response)` (`routeRequest`): the
/// handler of the most specific route that takes the request, found in
/// the table's tree; one whose values don't fit is passed over, so a
/// less specific route may take the path. Once a route has, the
/// request's origin is checked with `check` (`request.checkOrigin()`),
/// if the table checks it: after the match, so that a setting that
/// travels with a route can decide for its route. Otherwise a failed
/// `MethodNotAllowed` when a route has the path for other methods, or a
/// failed `NotFound`.
///
/// The matched values stay in this function between the match and the
/// handler, never in a closure: when a route's handler is a chain of
/// steps composed at load, they go in a slot of the run's, set around
/// the chain's call and restored after it (a handler may dispatch
/// another table), for the innermost step to give the handler.
fn dispatch(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let context = vm.arg(args, 1).clone();
    let request = vm.arg(args, 2).clone();
    let response = vm.arg(args, 3).clone();
    let check = vm.arg(args, 4).clone();
    let index = index_of(vm, &routes)?;
    let asked = vm.field(&request, "method").as_str().to_string();
    let url = vm.field(&request, "url");
    let raw_path = vm.field(&url, "rawPath").as_str().to_string();

    let found = index.tree.find(&raw_path, &asked, &mut |i| {
        let (pattern, regex) = &*index.tree.route(i).compiled;
        match values(pattern, regex, &raw_path) {
            Some(values) => decoded(vm, &index.types[i], &values),
            None => Ok(None),
        }
    })?;
    let allowed = match found {
        Found::Route(i, params) => {
            if matches!(vm.field(&routes, "checkOrigin"), Value::Bool(true)) {
                let checked = vm.call_value(&check, vec![request.clone()])?;
                if let Value::Failure(_) = checked {
                    return Ok(checked);
                }
            }
            let handler = match vm.field(&routes, "handlers") {
                Value::Array(handlers) => handlers[i].clone(),
                _ => return Err(wrong("a `Routes` without its handlers")),
            };
            let matched = with_params(vm, &request, url, params);
            return vm.call_value(&handler, vec![context, matched, response]);
        }
        Found::Allowed(allowed) => allowed,
    };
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
