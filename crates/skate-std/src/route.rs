//! `@skate.http`'s routes: a pattern in URL Pattern syntax, matched
//! against a request's raw path, its values read into a type; the index
//! they're added to, which `finish` checks for conflicts; and the
//! finished matcher that finds the most specific route for a request.
//! `Routes`, the router, is written in Skate over the index.
//!
//! A `Route` is a resource holding its pattern and its parameters' type,
//! so it can be a top-level constant and match without being told the
//! type again. The index's `add` is native for the same reason: it is
//! called with the route's concrete parameters' type, which it keeps,
//! where a generic Skate function would only see its type variable.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use regex::Regex;
use skate_bytecode::{TypeDesc, Width};
use skate_route::{Pattern, Relation};
use skate_vm::heap::Counted;
use skate_vm::{Args, Json, Record, Resource, Trap, Value, Vm};

use crate::recent::Recent;
use crate::{Natives, panic, wrong};

mod tree;

use tree::{Found, Tree};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Route.create", create),
    ("@skate.http.Route.match", match_route),
    ("@skate.http.Route.fill", fill),
    ("@skate.http.RouteIndex.add", index_add),
    ("@skate.http.RouteMatcher.find", find),
    ("@skate.http.findConflicts", find_conflicts),
    ("@skate.http.checkPrefix", check_prefix),
    ("@skate.http.checkFileRoute", check_file_route),
    ("@skate.http.findContentType", find_content_type),
    ("@skate.http.findPrefixProblem", find_prefix_problem),
    ("@skate.http.findFolderProblem", find_folder_problem),
    ("@skate.http.findUnusableCharacter", find_unusable_character),
    ("@skate.http.readFunctionName", read_function_name),
    ("@skate.http.readTrustedOrigins", read_trusted_origins),
];

const KIND: &str = "Route";

thread_local! {
    /// Patterns parsed, by their text, while they're among the most
    /// recently used ([`crate::recent`]).
    static COMPILED: RefCell<Recent<Rc<Compiled>>> = RefCell::new(Recent::new());
}

/// A parsed pattern, and its regex once something has needed it: most
/// routes a tree finds never do, since their values are read straight
/// from the path, so a worker's first dispatch compiles only the regexes
/// of routes that need one.
pub(crate) struct Compiled(pub Pattern, std::cell::OnceCell<Regex>);

impl Compiled {
    pub(crate) fn new(pattern: Pattern) -> Compiled {
        Compiled(pattern, std::cell::OnceCell::new())
    }

    /// The pattern's regex, compiled the first time it's asked for.
    fn regex(&self) -> Result<&Regex, Trap> {
        if let Some(regex) = self.1.get() {
            return Ok(regex);
        }
        let source = &self.0.source;
        let regex = Regex::new(&self.0.regex())
            .map_err(|error| panic(format!("`{source}` couldn't be compiled: {error}")))?;
        Ok(self.1.get_or_init(|| regex))
    }
}

/// The pattern, parsed once per thread.
fn compiled(source: &str) -> Result<Rc<Compiled>, Trap> {
    if let Some(found) = COMPILED.with(|c| c.borrow_mut().find(source)) {
        return Ok(found);
    }
    let pattern = skate_route::parse(source).map_err(|error| {
        panic(format!(
            "`{source}` isn't a route pattern: {}",
            error.message
        ))
    })?;
    let parsed = Rc::new(Compiled::new(pattern));
    COMPILED.with(|c| c.borrow_mut().insert(source.to_string(), parsed.clone()));
    Ok(parsed)
}

/// A route: its pattern is its `settings`, its parameters' type its
/// `ty`.
fn route_of(value: &Value) -> Result<&Resource, Trap> {
    match value {
        Value::Resource(resource) if resource.kind == KIND => Ok(resource),
        _ => Err(wrong("a `Route` that isn't one")),
    }
}

/// Whether two values are the same route: the same pattern read into
/// the same type.
fn same_route(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Resource(a), Value::Resource(b)) => {
            Rc::ptr_eq(a, b)
                || (a.kind == KIND
                    && b.kind == KIND
                    && a.id == b.id
                    && a.settings == b.settings
                    && a.ty == b.ty)
        }
        _ => false,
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

    /// Whether `code` is a program these were found in: one loaded
    /// where an earlier one was may number its types differently. Where
    /// the fields are within `Request` and `Url` is the standard
    /// library's, the same for every program this Skate runs.
    fn still_holds(&self, code: &skate_bytecode::Code) -> bool {
        let entry = |at: usize, name: &str, tag: u16| {
            code.std_types
                .get(at)
                .is_some_and(|(type_name, found)| type_name == name && found.0 == tag)
        };
        entry(self.entries.0, "Request", self.request)
            && entry(self.entries.1, "Url", self.url_record)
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

/// Whether a pattern's parts hold a regex of the author's: `:id(\d+)`.
fn has_constraint(parts: &[skate_route::Part]) -> bool {
    parts.iter().any(|part| match part {
        skate_route::Part::Capture { regex, .. } => regex.is_some(),
        skate_route::Part::Group { parts, .. } => has_constraint(parts),
        skate_route::Part::Text(_) => false,
    })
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
    // A constraint is the only part whose regex may be too large to
    // compile, so a route with one compiles it now, where it's made,
    // rather than when a request first needs it.
    if has_constraint(&pair.0.parts) {
        pair.regex()?;
    }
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
    let pattern = compiled(source)?;
    Ok(values(&pattern.0, pattern.regex()?, raw_path))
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
    Ok(Some(crate::json::run_setters(vm, ty, params)?))
}

/// The request with the route's values in `params`, if the route takes
/// it: its raw path matches, and every value fits its type
/// (`/entries/abc` and `/entries/042` don't, for an `integer`). The
/// values pass through their fields' setters, as every decoder's do.
/// When a matcher's `find` has just taken this path with this route,
/// the values it decoded are reused rather than matched again.
fn matched(vm: &mut Vm<'_>, route: &Value, request: &Value) -> Result<Option<Value>, Trap> {
    let found = route_of(route)?;
    let positions = Positions::of(vm)?;
    let (_, raw_path) = positions.method_and_raw_path(request)?;
    if let Some(params) =
        vm.find_matched(|kept, path| path.as_str() == raw_path && same_route(kept, route))
    {
        return Ok(Some(positions.with_params(request, params)?));
    }
    let Some(values) = captures(&found.settings, raw_path)? else {
        return Ok(None);
    };
    let ty = found.ty.clone().unwrap_or(TypeDesc::Null);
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
    let source = route_of(vm.arg(args, 0))?.settings.clone();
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

/// `index.add(method, route, value, location, related)`: a copy with one
/// more route, the place of each of the index's columns found by name.
/// The index is changed in place when nothing else holds it, as when a
/// router adds its routes one after another, so building one is linear.
/// Conflicts are `finish`'s to find, once the index is whole.
fn index_add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let route = vm.arg(args, 2).clone();
    route_of(&route)?;
    let added = [
        ("methods", vm.take_arg(args, 1)),
        ("routes", route),
        ("values", vm.take_arg(args, 3)),
        ("locations", vm.take_arg(args, 4)),
        ("related", vm.take_arg(args, 5)),
    ];
    let code = vm.code();
    let mut index = vm.take_arg(args, 0);
    let Value::Record(record) = &mut index else {
        return Err(wrong("a `RouteIndex` that isn't one"));
    };
    let layout = &code.layouts[usize::from(record.tag)];
    let mut edited = skate_vm::heap::edit(record);
    for (name, value) in added {
        let at = layout
            .fields
            .iter()
            .position(|f| code.fields[usize::from(f.0)] == name)
            .ok_or_else(|| wrong("a `RouteIndex` without its columns"))?;
        let Value::Array(column) = &mut edited.fields[at] else {
            return Err(wrong("a `RouteIndex` whose columns aren't arrays"));
        };
        skate_vm::heap::edit(column).push(value);
    }
    drop(edited);
    Ok(index)
}

/// `finish`'s `findConflicts(methods, routes)`: the pairs of routes for
/// a method that some path could match both of compared, and a
/// `RouteConflict` for each pair that conflicts, by their places in the
/// index and with their patterns, so an index with two mistakes says
/// both at once. `finish` says them as E0692.
fn find_conflicts(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let methods = items(vm.arg(args, 0));
    let routes = items(vm.arg(args, 1));
    let mut patterns = Vec::with_capacity(routes.len());
    for route in &routes {
        patterns.push(compiled(&route_of(route)?.settings)?);
    }
    let place = |i: usize| Value::Int(i64::try_from(i).unwrap_or(i64::MAX));
    let mut found = Vec::new();
    for (later, earlier) in conflicting(&methods, &patterns) {
        found.push(vm.std_record(
            "RouteConflict",
            &[
                ("earlier", place(earlier)),
                ("later", place(later)),
                (
                    "earlierPattern",
                    Value::str(patterns[earlier].0.source.clone()),
                ),
                ("laterPattern", Value::str(patterns[later].0.source.clone())),
            ],
        ));
    }
    Ok(Value::array(found))
}

/// Every pair of routes for one method that conflict, as `(later,
/// earlier)` by their places, in the order of the later and then the
/// earlier: only the pairs some path could match both of are compared.
fn conflicting(methods: &[Value], patterns: &[Rc<Compiled>]) -> Vec<(usize, usize)> {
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

/// `checkPrefix(prefix)`: `addRoutes`' prefix checked, for one `skate
/// check` couldn't read: a panic when it isn't fixed segments starting
/// with `/` and not ending with one, at load for a top-level table, so
/// the program doesn't start. No prefix, `''`, is none.
fn check_prefix(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let prefix = vm.arg(args, 0).as_str();
    match skate_route::check_prefix(prefix) {
        Err(problem) if problem != skate_route::PrefixProblem::Empty => {
            Err(panic(prefix_refusal(prefix, &problem)))
        }
        _ => Ok(Value::Null),
    }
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

/// How a route's values are read from a path the tree has walked to it.
enum Reading {
    /// Straight from the path's segments into the parameters' record,
    /// with no regex and no tree of text for the decoder: for a route
    /// whose every segment is a literal or a whole-segment parameter of
    /// a `string` or an `integer`, into a record with no defaults or
    /// setters. Each field in the record's order, from the segment at
    /// its place in the path.
    Direct {
        tag: u16,
        fields: Vec<(usize, Scalar)>,
    },
    /// By the route's regex, and its values decoded as text.
    Matched,
}

/// A field [`Reading::Direct`] reads.
#[derive(Clone, Copy)]
enum Scalar {
    Text,
    Integer,
}

impl Reading {
    /// How the route with `pattern` reads its values into `ty`.
    fn plan(code: &skate_bytecode::Code, pattern: &Pattern, ty: &TypeDesc) -> Reading {
        Reading::plan_direct(code, pattern, ty).unwrap_or(Reading::Matched)
    }

    fn plan_direct(
        code: &skate_bytecode::Code,
        pattern: &Pattern,
        ty: &TypeDesc,
    ) -> Option<Reading> {
        let TypeDesc::Record {
            tag,
            args,
            defaults,
        } = ty
        else {
            return None;
        };
        let layout = code.layouts.get(usize::from(tag.0))?;
        if !defaults.is_empty() || !layout.field_setters.is_empty() || !layout.defaults.is_empty() {
            return None;
        }
        // One shape: no optional part, so the path's segments are the
        // shape's, one for one.
        let shapes = pattern.shapes()?;
        let [shape] = shapes.as_slice() else {
            return None;
        };
        let mut places = Vec::new();
        for (at, segment) in shape.iter().enumerate() {
            match segment {
                // The tree matched the literal exactly, as a browser
                // sends it (`caf%C3%A9`), which is what the regex does.
                skate_route::Segment::Literal(text) if text.is_ascii() => {}
                skate_route::Segment::Param(None) => places.push(at),
                _ => return None,
            }
        }
        let params = pattern.params();
        if params.len() != places.len() || layout.fields.len() != params.len() {
            return None;
        }
        let mut fields = vec![None; params.len()];
        for (param, &place) in params.iter().zip(&places) {
            let at = layout
                .fields
                .iter()
                .position(|f| code.fields[usize::from(f.0)] == param.name)?;
            // A shape's fields are its parameters, given by `args`.
            let field = match layout.field_types.get(at)? {
                TypeDesc::Param(k) => args.get(usize::from(*k))?,
                field => field,
            };
            let scalar = match field {
                TypeDesc::String => Scalar::Text,
                TypeDesc::Int(Width::S64) => Scalar::Integer,
                _ => return None,
            };
            fields[at] = Some((place, scalar));
        }
        Some(Reading::Direct {
            tag: tag.0,
            fields: fields.into_iter().collect::<Option<_>>()?,
        })
    }
}

/// A [`Reading::Direct`] route's values, read from the path's raw
/// segments as the decoder reads a regex's captures: each percent-decoded,
/// an `integer` only in its one spelling and in range. `None` when one
/// doesn't fit.
fn read_directly(tag: u16, fields: &[(usize, Scalar)], segments: &[&str]) -> Option<Value> {
    let mut values = Vec::with_capacity(fields.len());
    for &(place, scalar) in fields {
        let text = crate::http::path_decode(segments.get(place)?);
        values.push(match scalar {
            Scalar::Text => Value::str(text),
            Scalar::Integer if crate::json::canonical_integer(&text) => {
                Value::Int(text.parse().ok()?)
            }
            Scalar::Integer => return None,
        });
    }
    Some(Value::record(tag, values))
}

/// A route's values for a raw path, read both ways: directly from its
/// segments, `None` for a route that isn't read so, and by its regex and
/// the decoder. For the test that holds the two to the same values.
#[doc(hidden)]
pub fn read_both_ways(
    vm: &mut Vm<'_>,
    route: &Value,
    raw_path: &str,
) -> Result<(Option<Option<Value>>, Option<Value>), Trap> {
    let found = route_of(route)?;
    let pattern = compiled(&found.settings)?;
    let ty = found.ty.clone().unwrap_or(TypeDesc::Null);
    let direct = match Reading::plan(vm.code(), &pattern.0, &ty) {
        Reading::Direct { tag, fields } => Some(
            raw_path
                .strip_prefix('/')
                .map(|rest| rest.split('/').collect::<Vec<_>>())
                .filter(|segments| fits_shape(&pattern.0, segments))
                .and_then(|segments| read_directly(tag, &fields, &segments)),
        ),
        Reading::Matched => None,
    };
    let matched = match captures(&found.settings, raw_path)? {
        Some(values) => decoded(vm, &ty, &values)?,
        None => None,
    };
    Ok((direct, matched))
}

/// Whether a path's segments follow a one-shape pattern's, as the tree
/// walks them: each literal exactly, a parameter any segment but an
/// empty one.
fn fits_shape(pattern: &Pattern, segments: &[&str]) -> bool {
    let Some(shapes) = pattern.shapes() else {
        return false;
    };
    let [shape] = shapes.as_slice() else {
        return false;
    };
    shape.len() == segments.len()
        && shape
            .iter()
            .zip(segments)
            .all(|(part, segment)| match part {
                skate_route::Segment::Literal(text) => text == segment,
                _ => !segment.is_empty(),
            })
}

/// A finished index's tree, and each route's parameters' type and how
/// its values are read.
struct Index {
    tree: Tree,
    types: Vec<TypeDesc>,
    readings: Vec<Reading>,
    /// Where the `RouteMatcher`'s `routes` and `values` are.
    routes: usize,
    values: usize,
}

thread_local! {
    /// Each finished index's tree, built the first time the matcher
    /// finds a route on this thread and kept while the matcher lives:
    /// for a top-level one, which each thread keeps once thawed, as long
    /// as the program is loaded. (`finish` has checked the routes
    /// already; the tree is built per thread because its compiled
    /// patterns can't be shared between threads.) Keyed by the matcher's
    /// record, held weakly, so its address can't be reused while the
    /// entry is here; a record changed in place moves out of that
    /// allocation, so its entry no longer matches.
    static INDEXES: RefCell<Vec<Cached>> = const { RefCell::new(Vec::new()) };
}

/// A matcher's record, held weakly, and its index.
type Cached = (Weak<Counted<Record>>, Rc<Index>);

/// The position of the field `name` in `record`.
fn position_of(vm: &Vm<'_>, record: &Record, name: &str) -> Result<usize, Trap> {
    let code = vm.code();
    code.layouts[usize::from(record.tag)]
        .fields
        .iter()
        .position(|f| code.fields[usize::from(f.0)] == name)
        .ok_or_else(|| wrong("a `RouteMatcher` without its routes"))
}

/// `matcher`'s index, from this thread's cache or built now.
fn index_of(vm: &Vm<'_>, matcher: &Value) -> Result<Rc<Index>, Trap> {
    let Value::Record(record) = matcher else {
        return Err(wrong("a `RouteMatcher` that isn't one"));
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
    let routes_at = position_of(vm, record, "routes")?;
    let methods = items(&record.fields[position_of(vm, record, "methods")?]);
    let mut entries = Vec::new();
    let mut types = Vec::new();
    let mut readings = Vec::new();
    for (method, route) in methods.iter().zip(items(&record.fields[routes_at])) {
        let found = route_of(&route)?;
        let pattern = compiled(&found.settings)?;
        let ty = found.ty.clone().unwrap_or(TypeDesc::Null);
        readings.push(Reading::plan(vm.code(), &pattern.0, &ty));
        entries.push(tree::Route {
            method: method.as_str().to_string(),
            compiled: pattern,
        });
        types.push(ty);
    }
    let index = Rc::new(Index {
        tree: Tree::new(entries),
        types,
        readings,
        routes: routes_at,
        values: position_of(vm, record, "values")?,
    });
    INDEXES.with(|indexes| {
        let mut indexes = indexes.borrow_mut();
        indexes.retain(|(key, _)| key.strong_count() > 0);
        indexes.push((Rc::downgrade(record), index.clone()));
    });
    Ok(index)
}

/// `matcher.find(request)`: the value of the most specific route that
/// takes the request, found in the index's tree, which `finish` made
/// sure has no two routes it can't order; one whose values don't fit is
/// passed over, so a less specific route may take the path. Otherwise a
/// failed `MethodNotAllowed` when a route has the path for other
/// methods, or a failed `NotFound`.
///
/// The values the route decoded are kept for the run
/// ([`Vm::keep_matched`]), so its `match` of the same path, which the
/// router's code calls to give a handler its typed request, reuses them.
fn find(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let matcher = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let index = index_of(vm, &matcher)?;
    let positions = Positions::of(vm)?;
    let (asked, raw_path) = positions.method_and_raw_path(&request)?;

    let found = index.tree.find(raw_path, asked, &mut |i, segments| {
        if let Reading::Direct { tag, fields } = &index.readings[i] {
            return Ok(read_directly(*tag, fields, segments));
        }
        let pattern = &index.tree.route(i).compiled;
        match values(&pattern.0, pattern.regex()?, raw_path) {
            Some(values) => decoded(vm, &index.types[i], &values),
            None => Ok(None),
        }
    })?;
    let Value::Record(table) = &matcher else {
        return Err(wrong("a `RouteMatcher` that isn't one"));
    };
    let allowed = match found {
        Found::Route(i, params) => {
            let (Value::Array(routes), Value::Array(values)) =
                (&table.fields[index.routes], &table.fields[index.values])
            else {
                return Err(wrong("a `RouteMatcher` without its routes"));
            };
            let (Some(route), Some(value)) = (routes.get(i), values.get(i)) else {
                return Err(wrong("a `RouteMatcher` without a value for each route"));
            };
            let record = positions.request(&request)?;
            let path = positions.url(record)?.fields[positions.raw_path].clone();
            vm.keep_matched(route.clone(), path, params);
            return Ok(value.clone());
        }
        Found::Allowed(allowed) => allowed,
    };
    let refusals = Refusals::of(vm)?;
    let error = if allowed.is_empty() {
        let record = positions.request(&request)?;
        let path = positions.url(record)?.fields[positions.path].as_str();
        refusals
            .not_found
            .build(Value::str(format!("no page at {path}")))
    } else {
        let allowed = Value::array(allowed.into_iter().map(Value::str).collect());
        refusals.method_not_allowed.build(allowed)
    };
    Ok(Value::failure(error, Vec::new()))
}

/// A record type of one field `find` fails with: its entry in the
/// program's `std_types`, its tag, how many fields its layout has and
/// where the one `find` fills is.
#[derive(Clone, Copy)]
struct Refusal {
    entry: usize,
    tag: u16,
    fields: usize,
    at: usize,
}

impl Refusal {
    fn find(code: &skate_bytecode::Code, name: &str, field: &str) -> Result<Refusal, Trap> {
        let missing = || wrong("a program routing without the types `find` fails with");
        let entry = code
            .std_types
            .iter()
            .position(|(type_name, _)| type_name == name)
            .ok_or_else(missing)?;
        let tag = code.std_types[entry].1.0;
        let layout = &code.layouts[usize::from(tag)];
        let at = layout
            .fields
            .iter()
            .position(|f| code.fields[usize::from(f.0)] == field)
            .ok_or_else(missing)?;
        Ok(Refusal {
            entry,
            tag,
            fields: layout.fields.len(),
            at,
        })
    }

    /// Whether `code` has this type where it was found.
    fn still_holds(&self, code: &skate_bytecode::Code, name: &str) -> bool {
        code.std_types
            .get(self.entry)
            .is_some_and(|(type_name, tag)| type_name == name && tag.0 == self.tag)
    }

    /// The record, holding `value` and `null` in any other field.
    fn build(&self, value: Value) -> Value {
        let mut fields = vec![Value::Null; self.fields];
        fields[self.at] = value;
        Value::record(self.tag, fields)
    }
}

/// The types `find` fails with, found by name once per program on each
/// thread, as [`Positions`] are, so a miss costs no search.
#[derive(Clone, Copy)]
struct Refusals {
    code: *const skate_bytecode::Code,
    not_found: Refusal,
    method_not_allowed: Refusal,
}

thread_local! {
    static REFUSALS: std::cell::Cell<Option<Refusals>> = const { std::cell::Cell::new(None) };
}

impl Refusals {
    fn of(vm: &Vm<'_>) -> Result<Refusals, Trap> {
        let code = vm.code();
        if let Some(found) = REFUSALS.with(std::cell::Cell::get)
            && std::ptr::eq(found.code, code)
            && found.not_found.still_holds(code, "NotFound")
            && found
                .method_not_allowed
                .still_holds(code, "MethodNotAllowed")
        {
            return Ok(found);
        }
        let found = Refusals {
            code,
            not_found: Refusal::find(code, "NotFound", "reason")?,
            method_not_allowed: Refusal::find(code, "MethodNotAllowed", "allowed")?,
        };
        REFUSALS.with(|r| r.set(Some(found)));
        Ok(found)
    }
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
