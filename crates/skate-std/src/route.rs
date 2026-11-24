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
    ("@skate.http.Routes.addRoute", add_route),
    ("@skate.http.Routes.joinRoutes", join_routes),
    ("@skate.http.fileContentType", file_content_type),
    ("@skate.http.readMatched", read_matched),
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

/// Whether the field at `at` of a record type has a default.
fn has_default(vm: &Vm<'_>, ty: &TypeDesc, at: usize) -> bool {
    let TypeDesc::Record { tag, defaults, .. } = ty else {
        return false;
    };
    vm.code()
        .layouts
        .get(usize::from(tag.0))
        .is_some_and(|layout| crate::json::default_of(layout, defaults, at).is_some())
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
    // An optional parameter that matches nothing is left out of the
    // values, so its field needs a default to take.
    for param in pair.0.params().into_iter().filter(|p| p.optional) {
        let at = fields.iter().position(|f| *f == param.name);
        if !at.is_some_and(|at| has_default(vm, &ty, at)) {
            let name = param.name;
            return Err(panic(format!(
                "`{source}`'s `:{name}` may match nothing, so the parameters' type needs a default for `{name}`, such as `{name}: string | null = null`"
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
/// parameter as an array, an absent optional one left out. `None` when the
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
        // A parameter that matched nothing is left out, so its field
        // takes its default.
        let Some(text) = found.name(&skate_route::group_name(&param.name)) else {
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
            ("clientAddress", vm.field(request, "clientAddress")),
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

/// A conflict between a route already in a table and one being added,
/// for the method: a panic naming both patterns in full.
fn refuse_conflict(
    methods: &[Value],
    existing: &[Value],
    method: &str,
    source: &str,
) -> Result<(), Trap> {
    let new = compiled(source)?;
    for (other_method, other) in methods.iter().zip(existing) {
        if other_method.as_str() != method {
            continue;
        }
        let (other_source, _) = route_of(other)?;
        if new.0.relation(&compiled(&other_source)?.0) == Relation::Conflict {
            return Err(panic(format!(
                "the routes `{method} {other_source}` and `{method} {source}` conflict: a path can match both, and neither is more specific"
            )));
        }
    }
    Ok(())
}

/// A copy of `routes` with `methods`, `routes`, `handlers` and
/// `origins` replaced, the rest kept.
fn with_routes(
    vm: &Vm<'_>,
    routes: &Value,
    methods: Vec<Value>,
    existing: Vec<Value>,
    handlers: Vec<Value>,
    origins: Vec<Value>,
) -> Value {
    vm.std_record(
        "Routes",
        &[
            ("checkOrigin", vm.field(routes, "checkOrigin")),
            ("methods", Value::array(methods)),
            ("routes", Value::array(existing)),
            ("handlers", Value::array(handlers)),
            ("origins", Value::array(origins)),
            ("wrap", vm.field(routes, "wrap")),
        ],
    )
}

/// `add`'s `addRoute(method, route, handler)`: a copy with one more
/// route, its handler already inside the table's steps, refused if it
/// conflicts with one already there for the method.
fn add_route(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let method = vm.arg(args, 1).clone();
    let route = vm.arg(args, 2).clone();
    let handler = vm.arg(args, 3).clone();
    let (source, _) = route_of(&route)?;
    let mut methods = items(&vm.field(&routes, "methods"));
    let mut existing = items(&vm.field(&routes, "routes"));
    let mut handlers = items(&vm.field(&routes, "handlers"));
    let mut origins = items(&vm.field(&routes, "origins"));
    refuse_conflict(&methods, &existing, method.as_str(), &source)?;
    methods.push(method);
    existing.push(route);
    handlers.push(handler);
    origins.push(vm.field(&routes, "checkOrigin"));
    Ok(with_routes(
        vm, &routes, methods, existing, handlers, origins,
    ))
}

/// `addRoutes`'s `joinRoutes(group, prefix, handlers)`: a copy with
/// each of the group's routes at its pattern under `prefix`, its
/// handler from `handlers` (the group's, inside this table's steps), and
/// its origin setting the group's. A prefix the checker couldn't read is
/// checked here, and a conflict refused, both as a panic: at load, for a
/// top-level table, so the program doesn't start.
fn join_routes(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let group = vm.arg(args, 1).clone();
    let prefix = vm.arg(args, 2).as_str().to_string();
    let grouped = items(vm.arg(args, 3));
    if let Err(problem) = skate_route::check_prefix(&prefix)
        && problem != skate_route::PrefixProblem::Empty
    {
        return Err(panic(prefix_refusal(&prefix, &problem)));
    }
    let mut methods = items(&vm.field(&routes, "methods"));
    let mut existing = items(&vm.field(&routes, "routes"));
    let mut handlers = items(&vm.field(&routes, "handlers"));
    let mut origins = items(&vm.field(&routes, "origins"));
    let group_origins = items(&vm.field(&group, "origins"));
    let group_methods = items(&vm.field(&group, "methods"));
    let group_routes = items(&vm.field(&group, "routes"));
    for (i, (method, route)) in group_methods.into_iter().zip(group_routes).enumerate() {
        let (source, ty) = route_of(&route)?;
        let joined = skate_route::join_prefix(&prefix, &source);
        refuse_conflict(&methods, &existing, method.as_str(), &joined)?;
        let route = if joined == source {
            route
        } else {
            new_route(vm, joined, ty)?
        };
        let handler = grouped
            .get(i)
            .cloned()
            .ok_or_else(|| wrong("a group without a handler for each route"))?;
        methods.push(method);
        existing.push(route);
        handlers.push(handler);
        origins.push(group_origins.get(i).cloned().unwrap_or(Value::Bool(true)));
    }
    Ok(with_routes(
        vm, &routes, methods, existing, handlers, origins,
    ))
}

/// Why a prefix isn't one, for the panic of a prefix built while the
/// program runs.
fn prefix_refusal(prefix: &str, problem: &skate_route::PrefixProblem) -> String {
    use skate_route::PrefixProblem;
    match problem {
        PrefixProblem::Empty => {
            "`addRoutes` was given an empty prefix: leave `prefix` out to add the routes at their own paths".to_string()
        }
        PrefixProblem::NoLeadingSlash => {
            format!("`{prefix}` can't be a prefix: it must start with `/`, as `/{prefix}`")
        }
        PrefixProblem::TrailingSlash => format!(
            "`{prefix}` can't be a prefix: it must not end with `/`, as `{}`",
            prefix.trim_end_matches('/')
        ),
        PrefixProblem::Varying(at) => format!(
            "`{prefix}` can't be a prefix: it has `{}`, which matches more than one segment, and a prefix is fixed segments",
            &prefix[at.clone()]
        ),
        PrefixProblem::Invalid(error) => {
            format!("`{prefix}` can't be a prefix: {}", error.message)
        }
    }
}

thread_local! {
    /// The values matched by each route `dispatch` is running on this
    /// thread, innermost last: set around a route's chain of steps, for
    /// its innermost step (`readMatched`) to give the handler, so no
    /// closure is made per request to carry them. A run doesn't pause,
    /// so a thread runs one chain at a time, and a handler that
    /// dispatches another table nests.
    static MATCHED: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

/// A route's matched values, there while its chain runs, and taken off
/// again however the chain ends.
struct Running;

impl Running {
    fn start(params: Value) -> Running {
        MATCHED.with(|matched| matched.borrow_mut().push(params));
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        MATCHED.with(|matched| matched.borrow_mut().pop());
    }
}

/// `readMatched(request, Params)`: the request a route's last step
/// handed on, with the values its route matched in `params`.
fn read_matched(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let request = vm.arg(args, 0).clone();
    let Some(params) = MATCHED.with(|matched| matched.borrow().last().cloned()) else {
        return Err(panic(
            "a route's handler ran outside `dispatch`, so nothing matched its values: dispatch the table rather than calling its `handlers`, and call a step's `next` only while the step runs",
        ));
    };
    let url = vm.field(&request, "url");
    Ok(with_params(vm, &request, url, params))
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

/// `routes.dispatch(request, response, context)` (`routeRequest`): the
/// handler of the most specific route that takes the request, found in
/// the table's tree; one whose values don't fit is passed over, so a
/// less specific route may take the path. Once a route has, the
/// request's origin is checked with `check` (`request.checkOrigin()`),
/// if the route's table checked it (`origins`, which a group's routes
/// keep): after the match, so the route decides. Otherwise a failed
/// `MethodNotAllowed` when a route has the path for other methods, or a
/// failed `NotFound`, with no step run.
///
/// A route's handler is its chain of steps, composed at load, and is
/// given the request as it came. The matched values never go in a
/// closure: they're in [`MATCHED`] while the chain runs, for its
/// innermost step (`readMatched`) to give the handler.
fn dispatch(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let response = vm.arg(args, 2).clone();
    let context = vm.arg(args, 3).clone();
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
            let checks = match vm.field(&routes, "origins") {
                Value::Array(origins) => matches!(origins.get(i), Some(Value::Bool(true))),
                _ => return Err(wrong("a `Routes` without its origin settings")),
            };
            if checks {
                let checked = vm.call_value(&check, vec![request.clone()])?;
                if let Value::Failure(_) = checked {
                    return Ok(checked);
                }
            }
            let handler = match vm.field(&routes, "handlers") {
                Value::Array(handlers) => handlers[i].clone(),
                _ => return Err(wrong("a `Routes` without its handlers")),
            };
            let _running = Running::start(params);
            return vm.call_value(&handler, vec![request, response, context]);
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
