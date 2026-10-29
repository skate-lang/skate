//! `@skate.sql`'s databases: SQLite through `rusqlite`.
//!
//! `Database.configure(url)` makes a [`Resource`]: where to connect, made
//! once and shared by every request. Connections belong to the thread's
//! current request or test: the first query (or `.connect()`) opens one,
//! and the host calls [`release`] when the request or test ends (or
//! `.disconnect()` releases one sooner). A file database's connection
//! then goes back to a pool; an in-memory one is dropped, so each request
//! or test starts with an empty one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags};
use skate_bytecode::TypeDesc;
use skate_vm::{Args, Query, Resource, Trap, TrapKind, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.sql.Database.configure", configure),
    ("@skate.sql.Database.connect", connect),
    ("@skate.sql.Database.disconnect", disconnect),
    ("@skate.sql.Database.connected", connected),
    ("@skate.sql.Database.execute", execute),
    ("@skate.sql.Database.all", all),
    ("@skate.sql.Database.one", one),
    ("@skate.sql.Database.oneOrNull", one_or_null),
    ("@skate.sql.QueryError.message", query_error_message),
    ("@skate.sql.RowCountError.message", row_count_error_message),
];

/// The drivers there are, for the error that names an unknown one.
const DRIVERS: &str = "sqlite";

/// Idle connections kept per database file.
const POOLED: usize = 16;

static NEXT: AtomicU64 = AtomicU64::new(1);

static POOL: Mutex<Vec<(String, Connection)>> = Mutex::new(Vec::new());

thread_local! {
    /// The current request's (or test's) connections, by resource.
    static OPEN: RefCell<HashMap<u64, Open>> = RefCell::new(HashMap::new());
}

struct Open {
    connection: Connection,
    /// The file it's for, to pool it again; `None` in memory.
    path: Option<String>,
}

/// Ends the thread's current request or test: its connections are
/// released (pooled, or dropped for in-memory databases).
pub fn release() {
    let open: Vec<Open> = OPEN.with(|open| open.borrow_mut().drain().map(|(_, o)| o).collect());
    open.into_iter().for_each(give_back);
}

/// Pools a released connection, or drops it if it's in memory (or the
/// pool is full).
fn give_back(Open { connection, path }: Open) {
    let Some(path) = path else { return };
    let _ = connection.execute_batch("ROLLBACK");
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if pool.iter().filter(|(p, _)| *p == path).count() < POOLED {
        pool.push((path, connection));
    }
}

/// Where a database is: the path after `sqlite:`, or `:memory:`.
fn location(resource: &Resource) -> &str {
    resource.settings.strip_prefix("sqlite:").unwrap_or("")
}

fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = vm.arg(args, 0).as_str().to_string();
    let problem = match url.split_once(':') {
        None => Some(format!(
            "`{url}` isn't a database URL: it starts with the driver, such as `sqlite:./data.db`"
        )),
        Some((scheme, _)) if scheme != "sqlite" => Some(format!(
            "unknown database driver '{scheme}'; supported: {DRIVERS}"
        )),
        Some((_, "")) => Some(
            "a SQLite URL needs a path, such as `sqlite:./data.db`, or `sqlite::memory:`"
                .to_string(),
        ),
        Some(_) => None,
    };
    if let Some(description) = problem {
        let error = vm.std_record(
            "ConfigurationError",
            &[("description", Value::str(description))],
        );
        return Ok(Value::failure(error, Vec::new()));
    }
    Ok(Value::Resource(Rc::new(Resource {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        kind: "Database".to_string(),
        settings: url,
    })))
}

fn resource(vm: &Vm<'_>, args: Args) -> Result<Rc<Resource>, Trap> {
    match vm.arg(args, 0) {
        Value::Resource(resource) => Ok(Rc::clone(resource)),
        _ => Err(wrong("a database that isn't a `Database`")),
    }
}

/// Runs `f` on the request's connection to the database, opening one
/// first if need be; an `Err` is a failed `ConnectError` value.
fn with_connection<T>(
    vm: &Vm<'_>,
    resource: &Resource,
    f: impl FnOnce(&Connection) -> T,
) -> Result<T, Value> {
    let opened = OPEN.with(|open| open.borrow().contains_key(&resource.id));
    if !opened {
        let open = checkout(resource).map_err(|reason| {
            let error = vm.std_record(
                "ConnectError",
                &[
                    ("target", Value::str(resource.settings.as_str())),
                    ("reason", Value::str(reason)),
                ],
            );
            Value::failure(error, Vec::new())
        })?;
        OPEN.with(|all| all.borrow_mut().insert(resource.id, open));
    }
    let deadline = vm.deadline();
    Ok(OPEN.with(|open| {
        let open = open.borrow();
        let connection = &open[&resource.id].connection;
        limit(connection, deadline);
        f(connection)
    }))
}

fn checkout(resource: &Resource) -> Result<Open, String> {
    let path = location(resource);
    if path == ":memory:" {
        let connection = Connection::open_in_memory().map_err(|e| e.to_string())?;
        return Ok(Open {
            connection,
            path: None,
        });
    }
    {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = pool.iter().position(|(p, _)| p == path) {
            let (_, connection) = pool.swap_remove(at);
            return Ok(Open {
                connection,
                path: Some(path.to_string()),
            });
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    let connection =
        Connection::open_with_flags(path, flags).map_err(|e| connect_reason(path, e))?;
    // Opening is lazy in SQLite: read the schema so a bad file fails here.
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(|e| connect_reason(path, e))?;
    Ok(Open {
        connection,
        path: Some(path.to_string()),
    })
}

/// Why connecting failed, without the path SQLite adds (the error
/// names the target already).
fn connect_reason(path: &str, error: rusqlite::Error) -> String {
    let reason = error.to_string();
    reason
        .strip_suffix(&format!(": {path}"))
        .map_or(reason.clone(), str::to_string)
}

/// Makes the connection wait no longer than the request may run: a
/// locked database is waited for until then, and a query still running
/// then is interrupted.
fn limit(connection: &Connection, deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => {
            let left = deadline.saturating_duration_since(Instant::now());
            let _ = connection.busy_timeout(left);
            connection.progress_handler(10_000, Some(move || Instant::now() >= deadline));
        }
        None => {
            let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
            connection.progress_handler(10_000, None::<fn() -> bool>);
        }
    }
}

fn connect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    Ok(match with_connection(vm, &resource, |_| ()) {
        Ok(()) => Value::Null,
        Err(failure) => failure,
    })
}

fn disconnect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    if let Some(open) = OPEN.with(|open| open.borrow_mut().remove(&resource.id)) {
        give_back(open);
    }
    Ok(Value::Null)
}

fn connected(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    let open = OPEN.with(|open| open.borrow().contains_key(&resource.id));
    Ok(Value::Bool(open))
}

/// The query's text and bound values, or a failed `QueryError`.
fn statement(vm: &Vm<'_>, query: &Value) -> Result<(String, Vec<SqlValue>), Value> {
    let Value::Sql(query) = query else {
        return Err(query_error(vm, "not a query", ""));
    };
    let (text, values) = Query::statement(query).map_err(|reason| query_error(vm, &reason, ""))?;
    let values = values.iter().map(bind).collect();
    Ok((text, values))
}

fn bind(value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Int(i) => SqlValue::Integer(*i),
        Value::Float(f) => SqlValue::Real(*f),
        Value::Decimal(d) => SqlValue::Text(d.decimal().to_string()),
        Value::Wide(w) => SqlValue::Text(w.to_string()),
        other => SqlValue::Text(other.as_str().to_string()),
    }
}

fn query_error(vm: &Vm<'_>, reason: &str, query: &str) -> Value {
    let error = vm.std_record(
        "QueryError",
        &[("reason", Value::str(reason)), ("query", Value::str(query))],
    );
    Value::failure(error, Vec::new())
}

/// A failure from SQLite: a timeout if the request ran out of time.
fn sqlite_failure(vm: &Vm<'_>, error: rusqlite::Error, query: &str) -> Result<Value, Trap> {
    if let rusqlite::Error::SqliteFailure(code, _) = &error
        && code.code == rusqlite::ErrorCode::OperationInterrupted
        && vm
            .deadline()
            .is_some_and(|deadline| Instant::now() >= deadline)
    {
        return Err(Trap::new(
            TrapKind::Timeout,
            "the request ran out of time during a database query",
        ));
    }
    Ok(query_error(vm, &error.to_string(), query))
}

fn execute(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    let (text, values) = match statement(vm, vm.arg(args, 1)) {
        Ok(statement) => statement,
        Err(failure) => return Ok(failure),
    };
    let ran = with_connection(vm, &resource, |connection| {
        connection.execute(&text, rusqlite::params_from_iter(values.iter()))
    });
    match ran {
        Err(failure) => Ok(failure),
        Ok(Err(error)) => sqlite_failure(vm, error, &text),
        Ok(Ok(affected)) => {
            Ok(vm.std_record("Executed", &[("affectedRows", Value::Int(affected as i64))]))
        }
    }
}

/// A result row's columns, read out of SQLite.
type Row = Vec<SqlValue>;

/// A query's column names, its rows, and its text (for errors).
type Rows = (Vec<String>, Vec<Row>, String);

/// Runs a query and reads every row; a failed `Result` value when the
/// database fails.
fn rows(vm: &Vm<'_>, args: Args) -> Result<Result<Rows, Value>, Trap> {
    let resource = resource(vm, args)?;
    let (text, values) = match statement(vm, vm.arg(args, 2)) {
        Ok(statement) => statement,
        Err(failure) => return Ok(Err(failure)),
    };
    let ran = with_connection(vm, &resource, |connection| {
        let mut statement = connection.prepare(&text)?;
        let names: Vec<String> = statement
            .column_names()
            .iter()
            .map(|n| n.to_string())
            .collect();
        let count = names.len();
        let mut rows = statement.query(rusqlite::params_from_iter(values.iter()))?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let mut columns = Vec::with_capacity(count);
            for i in 0..count {
                columns.push(SqlValue::from(row.get_ref(i)?));
            }
            all.push(columns);
        }
        Ok::<_, rusqlite::Error>((names, all))
    });
    match ran {
        Err(failure) => Ok(Err(failure)),
        Ok(Err(error)) => sqlite_failure(vm, error, &text).map(Err),
        Ok(Ok((names, all))) => Ok(Ok((names, all, text))),
    }
}

fn all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (names, found, _) = match rows(vm, args)? {
        Ok(rows) => rows,
        Err(failure) => return Ok(failure),
    };
    let ty = row_type(vm, args)?;
    let mut decoded = Vec::with_capacity(found.len());
    for row in &found {
        match decode_row(vm, &ty, &names, row) {
            Ok(value) => decoded.push(value),
            Err(failure) => return Ok(failure),
        }
    }
    Ok(Value::array(decoded))
}

fn one(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    single(vm, args, false)
}

fn one_or_null(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    single(vm, args, true)
}

/// The query's only row; none is `null` if `none_is_null`, otherwise a
/// failed `RowCountError`, as is more than one.
fn single(vm: &Vm<'_>, args: Args, none_is_null: bool) -> Result<Value, Trap> {
    let (names, found, text) = match rows(vm, args)? {
        Ok(rows) => rows,
        Err(failure) => return Ok(failure),
    };
    let ty = row_type(vm, args)?;
    match found.as_slice() {
        [] if none_is_null => Ok(Value::Null),
        [row] => Ok(decode_row(vm, &ty, &names, row).unwrap_or_else(|failure| failure)),
        rows => {
            let expected = if none_is_null {
                "at most one"
            } else {
                "exactly one"
            };
            let error = vm.std_record(
                "RowCountError",
                &[
                    ("expected", Value::str(expected)),
                    ("actual", Value::Int(rows.len() as i64)),
                    ("query", Value::str(text)),
                ],
            );
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

fn row_type(vm: &Vm<'_>, args: Args) -> Result<Rc<TypeDesc>, Trap> {
    match vm.arg(args, 1) {
        Value::Type(ty) => Ok(Rc::clone(ty)),
        _ => Err(wrong("a row type that isn't a type")),
    }
}

/// A row as a value of `ty`: a record's fields from the columns of the
/// same names (others are ignored), or the only column for a plain type.
/// A mismatch is a failed `DecodeError`; nothing is half-filled.
fn decode_row(vm: &Vm<'_>, ty: &TypeDesc, names: &[String], row: &Row) -> Result<Value, Value> {
    let code = vm.code();
    if let TypeDesc::Record { tag, args } = ty {
        let layout = &code.layouts[usize::from(tag.0)];
        let mut fields = Vec::with_capacity(layout.fields.len());
        for (field, field_ty) in layout.fields.iter().zip(&layout.field_types) {
            let name = &code.fields[usize::from(field.0)];
            let field_ty = substitute(field_ty, args);
            let Some(index) = names.iter().position(|n| n == name) else {
                return Err(decode_error(vm, name, &field_ty, "no such column"));
            };
            let value = decode(&field_ty, &row[index])
                .ok_or_else(|| decode_error(vm, name, &field_ty, &shown(&row[index])))?;
            fields.push(value);
        }
        return Ok(Value::record(tag.0, fields));
    }
    let [column] = row.as_slice() else {
        let path = names.first().map_or("the row", String::as_str);
        return Err(decode_error(
            vm,
            path,
            ty,
            &format!("{} columns, for a type that takes one", row.len()),
        ));
    };
    decode(ty, column).ok_or_else(|| decode_error(vm, &names[0], ty, &shown(column)))
}

fn decode_error(vm: &Vm<'_>, path: &str, expected: &TypeDesc, found: &str) -> Value {
    let error = vm.std_record(
        "DecodeError",
        &[
            ("path", Value::str(path)),
            (
                "expected",
                Value::str(skate_bytecode::type_text(vm.code(), expected)),
            ),
            ("found", Value::str(found)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// A column's value as the error shows it.
fn shown(value: &SqlValue) -> String {
    match value {
        SqlValue::Null => "NULL".to_string(),
        SqlValue::Integer(i) => format!("the integer {i}"),
        SqlValue::Real(f) => format!("the real number {f}"),
        SqlValue::Text(text) => {
            let start: String = text.chars().take(40).collect();
            format!("the text {start:?}")
        }
        SqlValue::Blob(bytes) => format!("a blob of {} bytes", bytes.len()),
    }
}

/// A field's type with the record type's arguments put in.
fn substitute(ty: &TypeDesc, args: &[TypeDesc]) -> TypeDesc {
    match ty {
        TypeDesc::Param(index) => args
            .get(usize::from(*index))
            .cloned()
            .unwrap_or(TypeDesc::Null),
        TypeDesc::Union(members) => {
            TypeDesc::Union(members.iter().map(|m| substitute(m, args)).collect())
        }
        other => other.clone(),
    }
}

/// One column as a value of `ty`; `None` if it isn't one.
fn decode(ty: &TypeDesc, column: &SqlValue) -> Option<Value> {
    use skate_bytecode::Width;
    match (ty, column) {
        (TypeDesc::Union(members), _) => members.iter().find_map(|m| decode(m, column)),
        (TypeDesc::Null, SqlValue::Null) => Some(Value::Null),
        (TypeDesc::Bool, SqlValue::Integer(i @ (0 | 1))) => Some(Value::Bool(*i == 1)),
        (TypeDesc::BoolLiteral(b), SqlValue::Integer(i)) if *i == i64::from(*b) => {
            Some(Value::Bool(*b))
        }
        (TypeDesc::Int(width), SqlValue::Integer(i)) => {
            let fits = match width {
                Width::S8 => i8::try_from(*i).is_ok(),
                Width::S16 => i16::try_from(*i).is_ok(),
                Width::S32 => i32::try_from(*i).is_ok(),
                Width::U8 => u8::try_from(*i).is_ok(),
                Width::U16 => u16::try_from(*i).is_ok(),
                Width::U32 => u32::try_from(*i).is_ok(),
                Width::U64 => *i >= 0,
                _ => true,
            };
            fits.then_some(Value::Int(*i))
        }
        (TypeDesc::IntLiteral(n), SqlValue::Integer(i)) if *n == i128::from(*i) => {
            Some(Value::Int(*i))
        }
        (TypeDesc::Float(_), SqlValue::Real(f)) => Some(Value::Float(*f)),
        (TypeDesc::Float(_), SqlValue::Integer(i)) => Some(Value::Float(*i as f64)),
        (TypeDesc::Decimal, SqlValue::Text(text)) => rust_decimal::Decimal::from_str(text)
            .ok()
            .map(Value::decimal),
        (TypeDesc::Decimal, SqlValue::Integer(i)) => {
            Some(Value::decimal(rust_decimal::Decimal::from(*i)))
        }
        (TypeDesc::String, SqlValue::Text(text)) => Some(Value::str(text.as_str())),
        (TypeDesc::StrLiteral(literal), SqlValue::Text(text)) if literal == text => {
            Some(Value::str(text.as_str()))
        }
        _ => None,
    }
}

fn query_error_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    Ok(Value::str(vm.field(error, "reason").as_str()))
}

fn row_count_error_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let expected = vm.field(error, "expected").as_str().to_string();
    let actual = vm.field(error, "actual").as_int();
    let rows = if actual == 1 { "row" } else { "rows" };
    Ok(Value::str(format!(
        "expected {expected} row; the query returned {actual} {rows}"
    )))
}
