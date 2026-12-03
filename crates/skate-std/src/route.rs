//! `@skate.http`'s routes: a pattern in URL Pattern syntax, matched
//! against a request's raw path, its values read into a type; the table
//! they're added to, which `finish` checks for conflicts; and the
//! finished table that picks the most specific route for a request.
//!
//! A `Route` is a resource holding its pattern and its parameters' type,
//! so it can be a top-level constant and match without being told the
//! type again. `add` is native for the same reason: it is called with the
//! handler's concrete parameters' type, where a generic Skate function
//! would only see its type variable.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use regex::Regex;
use skate_bytecode::{TypeDesc, Width};
use skate_route::{Pattern, Relation};
use skate_vm::heap::Counted;
use skate_vm::{Args, Json, Location, Record, Resource, Trap, Value, Vm};

use crate::recent::Recent;
use crate::{Natives, panic, wrong};

mod tree;

use tree::{Found, Tree};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Route.create", create),
    ("@skate.http.Route.match", match_route),
    ("@skate.http.Route.fill", fill),
    ("@skate.http.Routes.addRoute", add_route),
    ("@skate.http.Routes.joinRoutes", join_routes),
    ("@skate.http.findConflicts", find_conflicts),
    ("@skate.http.checkFileRoute", check_file_route),
    ("@skate.http.findContentType", find_content_type),
    ("@skate.http.findPrefixProblem", find_prefix_problem),
    ("@skate.http.findFolderProblem", find_folder_problem),
    ("@skate.http.findUnusableCharacter", find_unusable_character),
    ("@skate.http.readFunctionName", read_function_name),
    ("@skate.http.readMatched", read_matched),
    ("@skate.http.routeRequest", dispatch),
    ("@skate.http.readTrustedOrigins", read_trusted_origins),
];

const KIND: &str = "Route";

thread_local! {
    /// Patterns parsed and compiled, by their text, while they're among
    /// the most recently used ([`crate::recent`]).
    static COMPILED: RefCell<Recent<Rc<(Pattern, Regex)>>> = RefCell::new(Recent::new());
}

/// The pattern and its regex, parsed once per thread.
fn compiled(source: &str) -> Result<Rc<(Pattern, Regex)>, Trap> {
    if let Some(found) = COMPILED.with(|c| c.borrow_mut().find(source)) {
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

/// Where a request's fields are, found by name once per program on each
/// thread rather than on every request: the `Request` and `Url` records'
/// tags, and the fields routing reads and writes.
#[derive(Clone, Copy)]
struct Positions {
    code: *const skate_bytecode::Code,
    /// Where `Request` and `Url` are in the program's `std_types`.
    entries: (usize, usize),
    request: u16,
    method: usize,
    url: usize,
    params: usize,
    url_record: u16,
    raw_path: usize,
    path: usize,
}

thread_local! {
    static POSITIONS: std::cell::Cell<Option<Positions>> = const { std::cell::Cell::new(None) };
}

impl Positions {
    /// The positions in the program `vm` runs.
    fn of(vm: &Vm<'_>) -> Result<Positions, Trap> {
        let code = vm.code();
        if let Some(found) = POSITIONS.with(std::cell::Cell::get)
            && std::ptr::eq(found.code, code)
            && found.still_holds(code)
        {
            return Ok(found);
        }
        let tag = |name: &str| {
            code.std_types
                .iter()
                .position(|(type_name, _)| type_name == name)
                .map(|entry| (entry, code.std_types[entry].1.0))
                .ok_or_else(|| wrong("a program routing without the `Request` type"))
        };
        let at = |tag: u16, name: &str| {
            code.layouts[usize::from(tag)]
                .fields
                .iter()
                .position(|f| code.fields[usize::from(f.0)] == name)
                .ok_or_else(|| wrong("a `Request` without the fields routing reads"))
        };
        let (request_entry, request) = tag("Request")?;
        let (url_entry, url_record) = tag("Url")?;
        let found = Positions {
            code,
            entries: (request_entry, url_entry),
            request,
            method: at(request, "method")?,
            url: at(request, "url")?,
            params: at(request, "params")?,
            url_record,
            raw_path: at(url_record, "rawPath")?,
            path: at(url_record, "path")?,
        };
        POSITIONS.with(|p| p.set(Some(found)));
        Ok(found)
    }

    /// Whether `code` has these fields where they were found: a program
    /// loaded where an earlier one was may lay its records out
    /// differently.
    fn still_holds(&self, code: &skate_bytecode::Code) -> bool {
        let named = |tag: u16, at: usize, name: &str| {
            code.layouts
                .get(usize::from(tag))
                .and_then(|layout| layout.fields.get(at))
                .is_some_and(|f| code.fields[usize::from(f.0)] == name)
        };
        let entry = |at: usize, name: &str, tag: u16| {
            code.std_types
                .get(at)
                .is_some_and(|(type_name, found)| type_name == name && found.0 == tag)
        };
        entry(self.entries.0, "Request", self.request)
            && entry(self.entries.1, "Url", self.url_record)
            && named(self.request, self.method, "method")
            && named(self.request, self.url, "url")
            && named(self.request, self.params, "params")
            && named(self.url_record, self.raw_path, "rawPath")
            && named(self.url_record, self.path, "path")
    }

    /// The request's record, checked to be one.
    fn request<'a>(&self, request: &'a Value) -> Result<&'a Record, Trap> {
        match request {
            Value::Record(record) if record.tag == self.request => Ok(record),
            _ => Err(wrong("a `Request` that isn't one")),
        }
    }

    /// The request's URL's record.
    fn url<'a>(&self, request: &'a Record) -> Result<&'a Record, Trap> {
        match &request.fields[self.url] {
            Value::Record(record) if record.tag == self.url_record => Ok(record),
            _ => Err(wrong("a `Request` without its `Url`")),
        }
    }

    /// The request's method and raw path, as it holds them.
    fn method_and_raw_path<'a>(&self, request: &'a Value) -> Result<(&'a str, &'a str), Trap> {
        let record = self.request(request)?;
        let url = self.url(record)?;
        Ok((
            record.fields[self.method].as_str(),
            url.fields[self.raw_path].as_str(),
        ))
    }

    /// `request` with `params`, a route's values.
    fn with_params(&self, request: &Value, params: Value) -> Result<Value, Trap> {
        let record = self.request(request)?;
        let mut fields = record.fields.clone();
        fields[self.params] = params;
        Ok(Value::record(self.request, fields))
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
    let Ok(params) = crate::json::decode_path(vm, ty, values)? else {
        return Ok(None);
    };
    Ok(Some(crate::json::gated(vm, ty, params)?))
}

/// The request with the route's values in `params`, if the route takes
/// it: its raw path matches, and every value fits its type
/// (`/entries/abc` and `/entries/042` don't, for an `integer`). The
/// values pass through their fields' setters, as every decoder's do.
fn matched(vm: &mut Vm<'_>, route: &Value, request: &Value) -> Result<Option<Value>, Trap> {
    let (source, ty) = route_of(route)?;
    let positions = Positions::of(vm)?;
    let (_, raw_path) = positions.method_and_raw_path(request)?;
    let Some(values) = captures(&source, raw_path)? else {
        return Ok(None);
    };
    let Some(params) = decoded(vm, &ty, &values)? else {
        return Ok(None);
    };
    Ok(Some(positions.with_params(request, params)?))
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
        .map_err(|why| panic(format!("can't fill `{source}`: {why}")))
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Where the app added a route, or the group holding it: a
/// `RouteSite`, for `finish` to point at.
fn site(vm: &Vm<'_>, at: &Location, prefix: &str) -> Value {
    let location = source_location(vm, at);
    vm.std_record(
        "RouteSite",
        &[("location", location), ("prefix", Value::str(prefix))],
    )
}

/// `at` as a `SourceLocation`.
fn source_location(vm: &Vm<'_>, at: &Location) -> Value {
    vm.std_record(
        "SourceLocation",
        &[
            ("file", Value::str(at.file.clone())),
            ("line", Value::Int(i64::from(at.line))),
            ("column", Value::Int(i64::from(at.column))),
        ],
    )
}

/// A table's routes, one entry per route in each.
struct Columns {
    methods: Vec<Value>,
    patterns: Vec<Value>,
    handlers: Vec<Value>,
    origins: Vec<Value>,
    sites: Vec<Value>,
    entries: Vec<Value>,
}

impl Columns {
    fn of(vm: &Vm<'_>, routes: &Value) -> Columns {
        Columns {
            methods: items(&vm.field(routes, "methods")),
            patterns: items(&vm.field(routes, "patterns")),
            handlers: items(&vm.field(routes, "handlers")),
            origins: items(&vm.field(routes, "origins")),
            sites: items(&vm.field(routes, "sites")),
            entries: items(&vm.field(routes, "entries")),
        }
    }
}

/// A route as `router.routes` lists it: a `RouteEntry`.
fn entry(
    vm: &Vm<'_>,
    method: Value,
    pattern: &str,
    handler: Value,
    steps: Vec<Value>,
    location: Value,
) -> Value {
    vm.std_record(
        "RouteEntry",
        &[
            ("method", method),
            ("pattern", Value::str(pattern)),
            ("handler", handler),
            ("steps", Value::array(steps)),
            ("location", location),
        ],
    )
}

/// `readFunctionName(value)`: the name a function was defined with, as
/// a stack trace shows it, or `null` for a lambda, whose compiled name
/// is the enclosing function's and a number (`main#1`).
fn read_function_name(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Closure(closure) = vm.arg(args, 0) else {
        return Ok(Value::Null);
    };
    let name = vm
        .code()
        .functions
        .get(closure.function as usize)
        .map(|f| f.name.as_str())
        .unwrap_or_default();
    Ok(if name.is_empty() || name.contains('#') {
        Value::Null
    } else {
        Value::str(name)
    })
}

/// A copy of `routes` with its routes replaced by `columns`, the rest
/// kept.
fn with_routes(vm: &Vm<'_>, routes: &Value, columns: Columns) -> Value {
    vm.std_record(
        "RouteList",
        &[
            ("checkOrigin", vm.field(routes, "checkOrigin")),
            ("methods", Value::array(columns.methods)),
            ("patterns", Value::array(columns.patterns)),
            ("handlers", Value::array(columns.handlers)),
            ("origins", Value::array(columns.origins)),
            ("sites", Value::array(columns.sites)),
            ("entries", Value::array(columns.entries)),
            ("steps", vm.field(routes, "steps")),
            ("wrap", vm.field(routes, "wrap")),
        ],
    )
}

/// `add`'s `addRoute(method, route, handler, handlerName)`: a copy with
/// one more route, its handler already inside the table's steps, the
/// app's line that added it, and its entry, inside the table's steps so
/// far. Conflicts are `finish`'s to find, once the table is whole.
fn add_route(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let routes = vm.arg(args, 0).clone();
    let method = vm.arg(args, 1).clone();
    let route = vm.arg(args, 2).clone();
    let handler = vm.arg(args, 3).clone();
    let handler_name = vm.arg(args, 4).clone();
    let (source, _) = route_of(&route)?;
    let at = vm.app_caller();
    let added = site(vm, &at, "");
    let location = source_location(vm, &at);
    let steps = items(&vm.field(&routes, "steps"));
    let listed = entry(vm, method.clone(), &source, handler_name, steps, location);
    let mut columns = Columns::of(vm, &routes);
    columns.entries.push(listed);
    columns.methods.push(method);
    columns.patterns.push(route);
    columns.handlers.push(handler);
    columns.origins.push(vm.field(&routes, "checkOrigin"));
    columns.sites.push(Value::array(vec![added]));
    Ok(with_routes(vm, &routes, columns))
}

/// `addRoutes`'s `joinRoutes(group, prefix, handlers)`: a copy with
/// each of the group's routes at its pattern under `prefix`, its
/// handler from `handlers` (the group's, inside this table's steps), its
/// origin setting the group's, and its sites the group's and then the
/// app's `addRoutes`, and its entry's steps this table's so far and then
/// the group's. A prefix the checker couldn't read is checked
/// here, as a panic: at load, for a top-level table, so the program
/// doesn't start.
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
    let joined_here = site(vm, &vm.app_caller(), &prefix);
    let mut columns = Columns::of(vm, &routes);
    let group_columns = Columns::of(vm, &group);
    let outer_steps = items(&vm.field(&routes, "steps"));
    let members = group_columns
        .methods
        .into_iter()
        .zip(group_columns.patterns);
    for (i, (method, route)) in members.enumerate() {
        let (source, ty) = route_of(&route)?;
        let joined = skate_route::join_prefix(&prefix, &source);
        let listed = group_columns
            .entries
            .get(i)
            .ok_or_else(|| wrong("a group without the entry of each route"))?;
        let mut steps = outer_steps.clone();
        steps.extend(items(&vm.field(listed, "steps")));
        let listed = entry(
            vm,
            method.clone(),
            &joined,
            vm.field(listed, "handler"),
            steps,
            vm.field(listed, "location"),
        );
        columns.entries.push(listed);
        let route = if joined == source {
            route
        } else {
            new_route(vm, joined, ty)?
        };
        let handler = grouped
            .get(i)
            .cloned()
            .ok_or_else(|| wrong("a group without a handler for each route"))?;
        let mut sites = group_columns
            .sites
            .get(i)
            .map(items)
            .ok_or_else(|| wrong("a group without the sites of each route"))?;
        sites.push(joined_here.clone());
        let origin = group_columns.origins.get(i).cloned();
        columns.methods.push(method);
        columns.patterns.push(route);
        columns.handlers.push(handler);
        columns.origins.push(origin.unwrap_or(Value::Bool(true)));
        columns.sites.push(Value::array(sites));
    }
    Ok(with_routes(vm, &routes, columns))
}

/// `finish`'s `findConflicts(methods, routes)`: every pair of routes
/// for a method compared, and a `RouteConflict` for each pair that
/// conflicts, by their places in the table, so a table with two mistakes
/// says both at once. `finish` says them as E0692.
fn find_conflicts(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let methods = items(vm.arg(args, 0));
    let routes = items(vm.arg(args, 1));
    let mut patterns = Vec::with_capacity(routes.len());
    for route in &routes {
        let (source, _) = route_of(route)?;
        patterns.push(compiled(&source)?);
    }
    let place = |i: usize| Value::Int(i64::try_from(i).unwrap_or(i64::MAX));
    let mut found = Vec::new();
    for (later, earlier) in conflicting(&methods, &patterns) {
        found.push(vm.std_record(
            "RouteConflict",
            &[("earlier", place(earlier)), ("later", place(later))],
        ));
    }
    Ok(Value::array(found))
}

/// Every pair of routes for one method that conflict, as `(later,
/// earlier)` by their places, in the order of the later and then the
/// earlier: only the pairs some path could match both of are compared.
fn conflicting(methods: &[Value], patterns: &[Rc<(Pattern, Regex)>]) -> Vec<(usize, usize)> {
    let mut by_method: IndexMap<&str, Vec<usize>> = IndexMap::new();
    for (i, method) in methods.iter().enumerate() {
        by_method.entry(method.as_str()).or_default().push(i);
    }
    let mut found = Vec::new();
    for places in by_method.values() {
        let shown: Vec<&Pattern> = places.iter().map(|&i| &patterns[i].0).collect();
        for (a, b) in skate_route::find_overlapping(&shown) {
            let (earlier, later) = (places[a], places[b]);
            if patterns[later].0.relation(&patterns[earlier].0) == Relation::Conflict {
                found.push((later, earlier));
            }
        }
    }
    found.sort_unstable();
    found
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
            "a route's handler ran outside `dispatch`, so nothing matched its values: call a step's `next` only while the step runs",
        ));
    };
    Positions::of(vm)?.with_params(&request, params)
}

/// `checkFileRoute(path, filePath, contentType)`: `addFile`'s checks
/// when the table is built, for what `skate check` couldn't see: the
/// route's path must be fixed, and with no `contentType`, the file's
/// extension must be in the table. A failure is a panic, at load for a
/// top-level table, so the program doesn't start.
fn check_file_route(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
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
    if !matches!(vm.arg(args, 2), Value::Null)
        || skate_route::content_type::content_type(&file).is_some()
    {
        return Ok(Value::Null);
    }
    let shown = skate_route::content_type::extension(&file)
        .map_or("no extension".to_string(), |e| format!("`.{e}`"));
    Err(panic(format!(
        "`addFile` can't tell the content type of `{file}` from {shown}: pass one as the third argument, such as `'application/octet-stream'`"
    )))
}

/// `findContentType(filePath)`: the content type for the file's
/// extension, from the table, or `null` for one not in it.
fn find_content_type(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let file = vm.arg(args, 0).as_str();
    Ok(skate_route::content_type::content_type(file).map_or(Value::Null, Value::str))
}

/// `findPrefixProblem(prefix)`: why `addFiles`' prefix isn't `/` or a
/// group's prefix, and what to write, as a `PathProblem`; `null` when
/// it is one. `skate check` says the same of a literal.
fn find_prefix_problem(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let prefix = vm.arg(args, 0).as_str().to_string();
    Ok(match skate_route::files::check_files_prefix(&prefix) {
        Ok(()) => Value::Null,
        Err(problem) => {
            let (reason, help) = skate_route::files::describe_prefix_problem(&prefix, &problem);
            build_path_problem(vm, reason, help)
        }
    })
}

/// `findFolderProblem(folder)`: why `addFiles`' folder isn't written as
/// a file's path is, and what to write, as a `PathProblem`; `null` when
/// it is. `skate check` says the same of a literal.
fn find_folder_problem(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let folder = vm.arg(args, 0).as_str().to_string();
    Ok(match skate_route::files::check_folder(&folder) {
        Ok(()) => Value::Null,
        Err(problem) => {
            let (reason, help) = problem.describe(&folder);
            build_path_problem(vm, reason, help)
        }
    })
}

/// A `PathProblem`: why, and what to write instead.
fn build_path_problem(vm: &Vm<'_>, reason: String, help: String) -> Value {
    vm.std_record(
        "PathProblem",
        &[("reason", Value::str(reason)), ("help", Value::str(help))],
    )
}

/// `findUnusableCharacter(path)`: the first character of `path` a route
/// can't hold as it's written, as text, or `null` when there's none.
fn find_unusable_character(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let path = vm.arg(args, 0).as_str();
    Ok(skate_route::files::find_unusable_character(path)
        .map_or(Value::Null, |c| Value::str(c.to_string())))
}

/// A finished table's tree, and each route's parameters' type.
struct Index {
    tree: Tree,
    types: Vec<TypeDesc>,
    /// Where the `Router`'s `origins` and `handlers` are.
    origins: usize,
    handlers: usize,
}

thread_local! {
    /// Each finished table's index, built the first time the table is
    /// dispatched on this thread and kept while the table lives: for a
    /// top-level table, which each thread keeps once thawed, as long as
    /// the program is loaded. (`finish` has checked the table already;
    /// the tree is built per thread because its compiled patterns can't
    /// be shared between threads.) Keyed by the table's record, held weakly,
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
        return Err(wrong("a `Router` that isn't one"));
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
    for (method, route) in methods.iter().zip(items(&vm.field(routes, "patterns"))) {
        let (source, ty) = route_of(&route)?;
        entries.push(tree::Route {
            method: method.as_str().to_string(),
            compiled: compiled(&source)?,
        });
        types.push(ty);
    }
    let code = vm.code();
    let at = |name: &str| {
        code.layouts[usize::from(record.tag)]
            .fields
            .iter()
            .position(|f| code.fields[usize::from(f.0)] == name)
            .ok_or_else(|| wrong("a `Router` without its routes"))
    };
    let index = Rc::new(Index {
        tree: Tree::new(entries),
        types,
        origins: at("origins")?,
        handlers: at("handlers")?,
    });
    INDEXES.with(|indexes| {
        let mut indexes = indexes.borrow_mut();
        indexes.retain(|(key, _)| key.strong_count() > 0);
        indexes.push((Rc::downgrade(record), index.clone()));
    });
    Ok(index)
}

/// `router.dispatch(request, response, context)` (`routeRequest`): the
/// handler of the most specific route that takes the request, found in
/// the table's tree, which `finish` made sure has no two routes it
/// can't order; one whose values don't fit is passed over, so a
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
    let positions = Positions::of(vm)?;
    let (asked, raw_path) = positions.method_and_raw_path(&request)?;

    let found = index.tree.find(raw_path, asked, &mut |i| {
        let (pattern, regex) = &*index.tree.route(i).compiled;
        match values(pattern, regex, raw_path) {
            Some(values) => decoded(vm, &index.types[i], &values),
            None => Ok(None),
        }
    })?;
    let Value::Record(table) = &routes else {
        return Err(wrong("a `Router` that isn't one"));
    };
    let allowed = match found {
        Found::Route(i, params) => {
            let checks = match &table.fields[index.origins] {
                Value::Array(origins) => matches!(origins.get(i), Some(Value::Bool(true))),
                _ => return Err(wrong("a `Router` without its origin settings")),
            };
            if checks {
                let checked = vm.call_value(&check, vec![request.clone()])?;
                if let Value::Failure(_) = checked {
                    return Ok(checked);
                }
            }
            let handler = match &table.fields[index.handlers] {
                Value::Array(handlers) => handlers.get(i).cloned(),
                _ => None,
            }
            .ok_or_else(|| wrong("a `Router` without a handler for each route"))?;
            let _running = Running::start(params);
            return vm.call_value(&handler, vec![request, response, context]);
        }
        Found::Allowed(allowed) => allowed,
    };
    let error = if allowed.is_empty() {
        let record = positions.request(&request)?;
        let path = positions.url(record)?.fields[positions.path].clone();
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

/// `readTrustedOrigins()`: each as a browser writes it in `Origin`.
fn read_trusted_origins(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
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
