//! `@skate.sql`'s databases: SQLite through `rusqlite`, and Postgres
//! through [`crate::postgres`].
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
use skate_vm::{Args, Query, Resource, SqlPiece, Trap, TrapKind, Value, Vm};

use crate::files::{self, Access};
use crate::json::{Issues, issues_failure, substitute};
use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.sql.Database.configure", configure),
    ("@skate.sql.Database.connect", connect),
    ("@skate.sql.Database.disconnect", disconnect),
    ("@skate.sql.Database.connected", connected),
    ("@skate.sql.Database.preview", preview),
    ("@skate.sql.Database.execute", execute),
    ("@skate.sql.Database.fetchAll", fetch_all),
    ("@skate.sql.Database.fetchOne", fetch_one),
    ("@skate.sql.Database.fetchOneOrNull", fetch_one_or_null),
    ("@skate.sql.Database.beginTransaction", begin_transaction),
    ("@skate.sql.Database.commit", commit),
    ("@skate.sql.Database.rollback", rollback),
    ("@skate.sql.QueryError.message", query_error_message),
    ("@skate.sql.RowCountError.message", row_count_error_message),
];

/// The drivers there are, for the error that names an unknown one.
const DRIVERS: &str = "sqlite, postgres";

/// Idle connections kept per database file.
const POOLED: usize = 16;

static NEXT: AtomicU64 = AtomicU64::new(1);

static POOL: Mutex<Vec<(String, Connection)>> = Mutex::new(Vec::new());

/// Each file database's path as the program wrote it, by resource: what
/// the `[files]` check looks again against the disk when a connection is opened,
/// and the resource's settings, for [`kept`].
static WRITTEN: Mutex<Vec<(u64, String, String)>> = Mutex::new(Vec::new());

thread_local! {
    /// The current request's (or test's) connections, by resource.
    static OPEN: RefCell<HashMap<u64, Open>> = RefCell::new(HashMap::new());

    /// Why the authorizer last refused a statement, for its `QueryError`:
    /// SQLite itself only says "not authorized".
    static REFUSED: RefCell<Option<Refusal>> = const { RefCell::new(None) };

    /// What to say when the connection running now refuses a write: it
    /// was opened for reading only, because of where `[files]` lists it.
    static READ_ONLY: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// What the authorizer refused.
#[derive(Clone, Copy)]
enum Refusal {
    /// Attaching a file: `ATTACH` or `VACUUM INTO`, told apart by the
    /// statement.
    File,
    /// A `PRAGMA` that points SQLite at a folder.
    Folder(&'static str),
}

struct Open {
    connection: Connection,
    /// The file it's for, to pool it again; `None` in memory.
    path: Option<String>,
    /// Said when a write is refused: `Some` for a database opened for
    /// reading only.
    read_only: Option<String>,
}

/// Ends the thread's current request or test: its connections are
/// released (pooled, or dropped for in-memory databases).
pub fn release() {
    crate::postgres::release();
    crate::redis::release();
    let open: Vec<Open> = OPEN.with(|open| open.borrow_mut().drain().map(|(_, o)| o).collect());
    open.into_iter().for_each(give_back);
}

/// Sets how many idle connections the pool keeps for each Postgres
/// database: the server's `workers.maximum`, set once as it starts,
/// before any worker runs. A worker runs one request at a time and holds
/// at most one connection to each database, so more could never be in
/// use at once. Without it (`skate run`, `skate test`) a few are kept.
/// A SQLite file's pool keeps its own fixed number.
pub fn set_pooled(maximum: usize) {
    crate::postgres::set_pooled(maximum);
}

/// Pools a released connection, or drops it if it's in memory (or the
/// pool is full).
fn give_back(
    Open {
        connection, path, ..
    }: Open,
) {
    let Some(path) = path else { return };
    let _ = connection.execute_batch("ROLLBACK");
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if pool.iter().filter(|(p, _)| *p == path).count() < POOLED {
        pool.push((path, connection));
    }
}

/// Closes the pooled connections to databases in `folder`: a test's
/// own, which no later test will open again.
pub(crate) fn close_pooled_in(folder: &std::path::Path) {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    pool.retain(|(pooled, _)| {
        let path = pooled.get(2..).unwrap_or_default();
        !std::path::Path::new(path).starts_with(folder)
    });
}

/// Forgets the paths the `Database` handles `ids` were written with
/// (see [`crate::end_run`]). Their files' pooled connections stay, for
/// the next handle configured with the same path.
pub(crate) fn forget(ids: &[u64]) {
    WRITTEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(id, _, _)| !ids.contains(id));
}

/// Closes the idle pooled connections to the SQLite files these handles
/// name, for reading or for writing, and forgets the paths they were
/// written with (see [`crate::retire`]).
pub(crate) fn retire(resources: &[Resource]) {
    let databases: Vec<&Resource> = resources.iter().filter(|r| r.kind == "Database").collect();
    let ids: Vec<u64> = databases.iter().map(|r| r.id).collect();
    let paths: Vec<&str> = databases
        .iter()
        .filter_map(|r| r.settings.strip_prefix("sqlite:"))
        .filter(|path| *path != ":memory:")
        .collect();
    forget(&ids);
    let closed: Vec<(String, Connection)> = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let (closed, kept) = std::mem::take(&mut *pool)
            .into_iter()
            .partition(|(key, _)| {
                // A pooled connection's key is the path after `r:` or `w:`.
                paths.iter().any(|path| key.get(2..) == Some(*path))
            });
        *pool = kept;
        closed
    };
    // Closed outside the lock: closing checkpoints a WAL file.
    drop(closed);
}

/// The file database handles configured with `settings`, and the idle
/// connections pooled for its path (see [`crate::kept`]).
pub(crate) fn kept_for(settings: &str) -> crate::Kept {
    let handles = WRITTEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, _, kept)| kept == settings)
        .count();
    let idle = settings.strip_prefix("sqlite:").map_or(0, |path| {
        POOL.lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(key, _)| key.get(2..) == Some(path))
            .count()
    });
    crate::Kept { handles, idle }
}

/// Where a database is: the path after `sqlite:`, or `:memory:`.
fn location(resource: &Resource) -> &str {
    resource.settings.strip_prefix("sqlite:").unwrap_or("")
}

/// Why a Postgres URL may not be used here, from `skate.toml`: a host
/// that isn't in `[network] destinations`, a socket or a certificate
/// that isn't in `[files]`. No disk access and no connection.
pub(crate) fn postgres_refusal(url: &str) -> Option<String> {
    use crate::postgres::Endpoint;
    if let Some(root) = crate::postgres::root_certificate(url)
        && let Err(files::Refused(reason)) = files::check(&root, Access::Read)
    {
        return Some(format!("`sslrootcert`'s file {reason}"));
    }
    for endpoint in crate::postgres::endpoints(url) {
        match endpoint {
            Endpoint::Tcp { host, port } => {
                if !crate::client::allowed("postgres", &host, port) {
                    let shown = if port == skate_config::default_port("postgres") {
                        format!("postgres://{host}")
                    } else {
                        format!("postgres://{host}:{port}")
                    };
                    if let Some(reason) = files::refuse_unclaimed_destination(
                        &format!("connect to `{shown}`"),
                        &shown,
                    ) {
                        return Some(reason);
                    }
                    return Some(format!(
                        "`{shown}` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'{shown}'` there"
                    ));
                }
            }
            Endpoint::Socket(socket) => {
                let shown = socket.display().to_string();
                if let Err(files::Refused(reason)) = files::check(&shown, Access::Write) {
                    if files::is_unclaimed() {
                        return Some(reason);
                    }
                    return Some(format!(
                        "the socket `{shown}` isn't in `skate.toml`'s `[files] write`, so the program may not connect to it: add `'{shown}'` there"
                    ));
                }
            }
        }
    }
    None
}

fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = vm.arg(args, 0).as_str().to_string();
    if crate::postgres::is_postgres(&url) {
        if let Some(reason) = postgres_refusal(&url) {
            let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
            return Ok(Value::failure(error, Vec::new()));
        }
        // A relative `sslrootcert` is found in the working directory, as
        // a relative SQLite path is below: the `[files]` check reads it from there.
        if let Some(description) = crate::postgres::check(&url) {
            let error = vm.std_record("ConfigurationError", &[("reason", Value::str(description))]);
            return Ok(Value::failure(error, Vec::new()));
        }
        return Ok(Value::Resource(Rc::new(Resource {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            kind: "Database".to_string(),
            settings: url,
            ty: None,
        })));
    }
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
        let error = vm.std_record("ConfigurationError", &[("reason", Value::str(description))]);
        return Ok(Value::failure(error, Vec::new()));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let written = url.strip_prefix("sqlite:").unwrap_or_default();
    if written == ":memory:" {
        return Ok(Value::Resource(Rc::new(Resource {
            id,
            kind: "Database".to_string(),
            settings: url,
            ty: None,
        })));
    }
    // The file must be in `skate.toml`'s `[files]`. A relative path is
    // relative to the working directory, which the `[files]` check holds: `skate
    // serve` and `skate test` set it to the profile's, so it doesn't
    // depend on where the server was started. No disk access here.
    let (path, _) = match files::check(written, Access::Write) {
        Ok(checked) => checked,
        Err(files::Refused(reason)) => {
            let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
            return Ok(Value::failure(error, Vec::new()));
        }
    };
    let settings = format!("sqlite:{}", path.display());
    WRITTEN.lock().unwrap_or_else(|e| e.into_inner()).push((
        id,
        written.to_string(),
        settings.clone(),
    ));
    crate::configured("Database", id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: "Database".to_string(),
        settings,
        ty: None,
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
    let failed = |reason: String| {
        let error = vm.std_record(
            "ConnectError",
            &[
                (
                    "target",
                    Value::str(skate_vm::redact_url(&resource.settings)),
                ),
                ("reason", Value::str(reason)),
            ],
        );
        Value::failure(error, Vec::new())
    };
    let opened = OPEN.with(|open| open.borrow().contains_key(&resource.id));
    if !opened {
        let open = checkout(resource).map_err(failed)?;
        OPEN.with(|all| all.borrow_mut().insert(resource.id, open));
    }
    let deadline = vm.deadline();
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let open = open.get_mut(&resource.id).expect("opened above");
        limit(&mut open.connection, deadline).map_err(|e| e.to_string())
    })
    .map_err(failed)?;
    Ok(OPEN.with(|open| {
        let open = open.borrow();
        let open = &open[&resource.id];
        READ_ONLY.with(|note| note.borrow_mut().clone_from(&open.read_only));
        REFUSED.with(|refused| *refused.borrow_mut() = None);
        f(&open.connection)
    }))
}

fn checkout(resource: &Resource) -> Result<Open, String> {
    if location(resource) == ":memory:" {
        let mut connection = Connection::open_in_memory().map_err(|e| e.to_string())?;
        guard(&mut connection).map_err(|e| e.to_string())?;
        return Ok(Open {
            connection,
            path: None,
            read_only: None,
        });
    }
    let written = WRITTEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(id, _, _)| *id == resource.id)
        .map(|(_, written, _)| written.clone())
        .ok_or("the database was configured without its path")?;
    // Checked against the grants on every checkout, which needs no disk:
    // the pool is keyed by the path as listed and what it may be opened
    // for, so a path the grants refuse never reaches a pooled connection.
    let (asked, access) = files::check(&written, Access::Write).map_err(|r| r.0)?;
    let read_only = (access == Access::Read).then(|| {
        format!(
            "`{written}` is listed under `[files] read` in `skate.toml`, so it was opened for reading only: move it to `[files] write` if the program should change it"
        )
    });
    let pooled = format!(
        "{}{}",
        if read_only.is_some() { "r:" } else { "w:" },
        asked.display()
    );
    {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = pool.iter().position(|(p, _)| *p == pooled) {
            let (_, connection) = pool.swap_remove(at);
            return Ok(Open {
                connection,
                path: Some(pooled),
                read_only,
            });
        }
    }
    // Checked again against the disk when a connection is opened: a
    // symbolic link out of the grant, or capitals that differ from the
    // file's, are refused here. An open connection holds its file, so a
    // link swapped in later can't redirect one taken from the pool.
    let (resolved, _) = files::path(&written, Access::Write).map_err(|r| r.0)?;
    // `NOFOLLOW` refuses a symbolic link in any part of the path, so one
    // swapped in after the check fails the open rather than redirecting
    // it; the path is already free of links. A file listed only for
    // reading is opened read-only, and never created.
    let flags = OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | if read_only.is_some() {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
        };
    let writable = read_only.is_none();
    let mut connection = files::open_database(&resolved, flags)
        .map_err(|e| connect_reason(&resolved, writable, e))?;
    guard(&mut connection).map_err(|e| connect_reason(&resolved, writable, e))?;
    // Opening is lazy in SQLite: read the schema so a bad file fails here.
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(|e| connect_reason(&resolved, writable, e))?;
    Ok(Open {
        connection,
        path: Some(pooled),
        read_only,
    })
}

/// Keeps a connection's statements to the database it opened: no
/// `ATTACH` of a file and no `VACUUM INTO` one (SQLite asks both as an
/// attach; plain `VACUUM` attaches a scratch database with no name), no
/// `PRAGMA` pointing SQLite at a folder, and its temporary files in
/// memory, so a query can reach no file the program didn't open itself.
/// A connection this fails on isn't guarded, so it mustn't be used.
fn guard(connection: &mut Connection) -> rusqlite::Result<()> {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let _ = connection.pragma_update(None, "temp_store", "MEMORY");
    connection.authorizer(Some(|context: AuthContext<'_>| {
        let refused = match context.action {
            AuthAction::Attach { filename } if !filename.is_empty() && filename != ":memory:" => {
                Some(Refusal::File)
            }
            AuthAction::Pragma { pragma_name, .. } => {
                match pragma_name.to_ascii_lowercase().as_str() {
                    "temp_store_directory" => Some(Refusal::Folder("temp_store_directory")),
                    "data_store_directory" => Some(Refusal::Folder("data_store_directory")),
                    _ => None,
                }
            }
            _ => None,
        };
        match refused {
            Some(refusal) => {
                REFUSED.with(|r| *r.borrow_mut() = Some(refusal));
                Authorization::Deny
            }
            None => Authorization::Allow,
        }
    }))
}

/// Why connecting failed, without the path SQLite adds (the error
/// names the target already). SQLite's words for the two commonest
/// causes say nothing of what to do, so those are said here: a folder
/// that isn't there ("unable to open database file") and a file that
/// holds something else ("file is not a database").
fn connect_reason(resolved: &std::path::Path, writable: bool, error: rusqlite::Error) -> String {
    use rusqlite::ErrorCode;
    match error.sqlite_error_code() {
        Some(ErrorCode::CannotOpen) => {
            if let Some(folder) = resolved.parent()
                && !files::is_folder(folder)
            {
                return format!(
                    "its folder `{}` doesn't exist: create it, since SQLite makes the file but not the folder it goes in",
                    folder.display()
                );
            }
        }
        Some(ErrorCode::NotADatabase) if writable => {
            return "the file isn't a SQLite database: point the URL at the database you meant, or move this file aside and the first query makes a new, empty one".to_string();
        }
        Some(ErrorCode::NotADatabase) => {
            return "the file isn't a SQLite database: point the URL at the database you meant"
                .to_string();
        }
        _ => {}
    }
    let reason = error.to_string();
    reason
        .strip_suffix(&format!(": {}", resolved.display()))
        .map_or(reason.clone(), str::to_string)
}

/// Makes the connection wait no longer than the request may run: a
/// locked database is waited for until then, and a query still running
/// then is interrupted.
fn limit(connection: &mut Connection, deadline: Option<Instant>) -> rusqlite::Result<()> {
    match deadline {
        Some(deadline) => {
            let left = deadline.saturating_duration_since(Instant::now());
            let _ = connection.busy_timeout(left);
            connection.progress_handler(10_000, Some(move || Instant::now() >= deadline))
        }
        None => {
            let _ = connection.busy_timeout(std::time::Duration::from_secs(5));
            connection.progress_handler(10_000, None::<fn() -> bool>)
        }
    }
}

fn connect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    if is_postgres(&resource) {
        return Ok(
            match crate::postgres::connect(resource.id, &resource.settings, vm.deadline()) {
                Ok(()) => Value::Null,
                Err(failed) => pg_failure(vm, &resource, failed, "")?,
            },
        );
    }
    Ok(match with_connection(vm, &resource, |_| ()) {
        Ok(()) => Value::Null,
        Err(failure) => failure,
    })
}

fn disconnect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    crate::postgres::disconnect(resource.id);
    if let Some(open) = OPEN.with(|open| open.borrow_mut().remove(&resource.id)) {
        give_back(open);
    }
    Ok(Value::Null)
}

/// `BEGIN`: a transaction on this request's connection. One at a time:
/// a second while one is open is a `QueryError` rather than a nested
/// transaction SQLite would refuse anyway.
fn begin_transaction(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    if is_postgres(&resource) {
        return match crate::postgres::begin(resource.id, &resource.settings, vm.deadline()) {
            Ok(true) => Ok(Value::ok(Value::Null)),
            Ok(false) => Ok(query_error(
                vm,
                "a transaction is already open; commit it before beginning another",
                "BEGIN",
            )),
            Err(failed) => pg_failure(vm, &resource, failed, "BEGIN"),
        };
    }
    let ran = with_connection(vm, &resource, |connection| {
        if !connection.is_autocommit() {
            return Ok(false);
        }
        connection.execute_batch("BEGIN").map(|()| true)
    });
    match ran {
        Err(failure) => Ok(failure),
        Ok(Err(error)) => sqlite_failure(vm, error, "BEGIN"),
        Ok(Ok(false)) => Ok(query_error(
            vm,
            "a transaction is already open; commit it before beginning another",
            "BEGIN",
        )),
        Ok(Ok(true)) => Ok(Value::ok(Value::Null)),
    }
}

/// `COMMIT`: the open transaction's changes kept. With none open, a
/// `QueryError`: a commit that keeps nothing is a mistake to hear about.
fn commit(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    if is_postgres(&resource) {
        return match crate::postgres::commit(resource.id, &resource.settings, vm.deadline()) {
            Ok(true) => {
                crate::channel::deliver_committed(vm, resource.id, &resource.settings)?;
                Ok(Value::ok(Value::Null))
            }
            Ok(false) => Ok(query_error(
                vm,
                "no transaction is open; begin one with `beginTransaction()`",
                "COMMIT",
            )),
            Err(failed) => pg_failure(vm, &resource, failed, "COMMIT"),
        };
    }
    let ran = with_connection(vm, &resource, |connection| {
        if connection.is_autocommit() {
            return Ok(false);
        }
        connection.execute_batch("COMMIT").map(|()| true)
    });
    match ran {
        Err(failure) => Ok(failure),
        Ok(Err(error)) => sqlite_failure(vm, error, "COMMIT"),
        Ok(Ok(false)) => Ok(query_error(
            vm,
            "no transaction is open; begin one with `beginTransaction()`",
            "COMMIT",
        )),
        Ok(Ok(true)) => Ok(Value::ok(Value::Null)),
    }
}

/// `ROLLBACK`: the open transaction's changes undone. Nothing when none is
/// open, so `defer db.rollback();` after `beginTransaction()` undoes every
/// early exit and does nothing once committed. It never fails: its own
/// error has nowhere to go from a `defer`, and a connection left in a
/// transaction is rolled back when the request releases it.
fn rollback(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    crate::postgres::rollback(resource.id);
    OPEN.with(|open| {
        if let Some(open) = open.borrow().get(&resource.id)
            && !open.connection.is_autocommit()
        {
            let _ = open.connection.execute_batch("ROLLBACK");
        }
    });
    Ok(Value::Null)
}

fn connected(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    let open = OPEN.with(|open| open.borrow().contains_key(&resource.id))
        || crate::postgres::connected(resource.id);
    Ok(Value::Bool(open))
}

/// Which database a query is bound for. One driver ships and the
/// dispatch is here anyway: a form assumed in one place is a form
/// nobody finds again, and the next driver would have to unpick every
/// one of them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialect {
    Sqlite,
    Postgres,
}

/// A configured database's dialect. `configure` refuses every scheme
/// but `sqlite:`, so there is one answer today; it is a function of the
/// *connection* because that is the rule the next driver must not have
/// to discover -- a query carries values, never a form.
fn dialect(resource: &Resource) -> Dialect {
    if is_postgres(resource) {
        Dialect::Postgres
    } else {
        Dialect::Sqlite
    }
}

fn is_postgres(resource: &Resource) -> bool {
    crate::postgres::is_postgres(&resource.settings)
}

/// A Postgres call's failure as a value, or the request's timeout.
fn pg_failure(
    vm: &Vm<'_>,
    resource: &Resource,
    failed: crate::postgres::Failed,
    query: &str,
) -> Result<Value, Trap> {
    use crate::postgres::Failed;
    Ok(match failed {
        Failed::Query { reason, code } => {
            let error = vm.std_record(
                "QueryError",
                &[
                    ("reason", Value::str(reason)),
                    ("query", Value::str(query)),
                    ("code", code.map_or(Value::Null, Value::str)),
                ],
            );
            Value::failure(error, Vec::new())
        }
        Failed::Timeout => return Err(crate::postgres::timeout(vm)),
        Failed::Stopped(trap) => return Err(trap),
        Failed::Connect(reason) => {
            let error = vm.std_record(
                "ConnectError",
                &[
                    (
                        "target",
                        Value::str(skate_vm::redact_url(&resource.settings)),
                    ),
                    ("reason", Value::str(reason)),
                ],
            );
            Value::failure(error, Vec::new())
        }
    })
}

/// A query that opens or ends a transaction itself. Transactions are
/// `db.beginTransaction()`, `commit()` and `rollback()`, on both drivers:
/// a hand-written `BEGIN` on Postgres could hand a connection back to the
/// pool mid-transaction, and one rule for both is one rule to learn.
fn transaction_control(text: &str) -> Option<String> {
    let (first, second) = first_words(text)?;
    let controls = match first.as_str() {
        "BEGIN" | "COMMIT" | "END" | "ABORT" => true,
        "START" => second.as_deref() == Some("TRANSACTION"),
        "ROLLBACK" => second.as_deref() != Some("TO"),
        _ => false,
    };
    controls.then_some(first)
}

/// A query's first two words, in capitals, after any comments.
fn first_words(text: &str) -> Option<(String, Option<String>)> {
    let mut rest = text.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            break;
        }
    }
    let mut words = rest
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase);
    let first = words.next()?;
    Some((first, words.next()))
}

/// A Postgres query that listens for notifications itself. It would
/// leave a pooled connection listening, which nothing reads between
/// runs, so Postgres's notification queue would fill behind it; a
/// channel's own connection is the runtime's.
fn listening(text: &str) -> Option<String> {
    let (first, _) = first_words(text)?;
    matches!(first.as_str(), "LISTEN" | "UNLISTEN").then_some(first)
}

/// A Postgres query's text, `$1` for each value, and the values with
/// their types: the driver encodes each for the type the server infers.
fn pg_statement(vm: &Vm<'_>, query: &Value) -> Result<(String, Vec<(Value, TypeDesc)>), Value> {
    let Value::Sql(query) = query else {
        return Err(query_error(vm, "not a query", ""));
    };
    let (text, values) = query
        .statement_with(|n| format!("${n}"))
        .map_err(|reason| query_error(vm, &reason, ""))?;
    if let Some(word) = transaction_control(&text) {
        return Err(control_refused(vm, &word, &text));
    }
    if let Some(word) = listening(&text) {
        return Err(query_error(
            vm,
            &format!(
                "a query can't `{word}`: the run's connection goes back to the pool when it ends, and nothing reads its notifications there; subscribe to the channel instead, with `Channel.configure(db, 'jobs')` and `channel.subscribe(…)` from `@skate.channel`"
            ),
            &text,
        ));
    }
    // A `Json` value goes to the driver as its JSON text, which only the
    // VM can write.
    let values = values
        .into_iter()
        .map(|(value, ty)| match &value {
            Value::Json(_) => {
                let mut out = String::new();
                crate::json::encode(vm, None, &value, &mut out)?;
                Ok((Value::str(&out), TypeDesc::Json))
            }
            _ => Ok((value, ty)),
        })
        .collect::<Result<_, Trap>>()
        .map_err(|trap| query_error(vm, &trap.message, &text))?;
    Ok((text, values))
}

fn control_refused(vm: &Vm<'_>, word: &str, text: &str) -> Value {
    query_error(
        vm,
        &format!(
            "a query can't `{word}` a transaction itself; use `db.beginTransaction()`, `db.commit()`, and `db.rollback()`"
        ),
        text,
    )
}

/// The query's text and bound values, or a failed `QueryError`.
fn statement(
    vm: &Vm<'_>,
    query: &Value,
    dialect: Dialect,
) -> Result<(String, Vec<SqlValue>), Value> {
    let Value::Sql(query) = query else {
        return Err(query_error(vm, "not a query", ""));
    };
    let (text, values) = match dialect {
        Dialect::Sqlite => Query::statement(query),
        Dialect::Postgres => query.statement_with(|n| format!("${n}")),
    }
    .map_err(|reason| query_error(vm, &reason, ""))?;
    if let Some(word) = transaction_control(&text) {
        return Err(control_refused(vm, &word, &text));
    }
    let values = values
        .iter()
        .map(|(value, ty)| bind(vm, dialect, value, ty))
        .collect::<Result<_, Trap>>()
        .map_err(|trap| query_error(vm, &trap.message, &text))?;
    Ok((text, values))
}

/// A value as a parameter of this dialect. The type is here because the
/// value can't say what it is: a `Timestamp` is an `s64` at runtime, so
/// without it an instant and a count of seconds are the same parameter.
fn bind(vm: &Vm<'_>, dialect: Dialect, value: &Value, ty: &TypeDesc) -> Result<SqlValue, Trap> {
    // A secret is bound as what it holds: a parameter goes to the
    // database, never into the query's text.
    if let (Value::Secret(inner), TypeDesc::Secret(inner_ty)) = (value, ty) {
        return bind(vm, dialect, &inner.0, inner_ty);
    }
    // `Timestamp | null` is a union, and which member a value is can
    // only be told from the value: the same rule the JSON codec uses.
    let ty = crate::json::member_of(ty, value).unwrap_or(ty);
    if let (TypeDesc::Timestamp, Value::Int(micros)) = (ty, value) {
        // Never an offset and never an integer: eight libraries write
        // the space form, and the two that write `T` each have a report
        // of silently wrong results filed against that choice.
        return match dialect {
            Dialect::Sqlite => Ok(SqlValue::Text(crate::timestamp::sqlite(*micros)?)),
            // For a preview only: Postgres binds an instant in binary.
            Dialect::Postgres => Ok(SqlValue::Text(format!(
                "{}+00",
                crate::timestamp::sqlite(*micros)?
            ))),
        };
    }
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Int(i) => SqlValue::Integer(*i),
        Value::Float(f) => SqlValue::Real(*f),
        Value::Decimal(d) => SqlValue::Text(d.decimal().to_string()),
        Value::Str(text) => SqlValue::Text(text.to_string()),
        // `bytes`: a BLOB, byte for byte.
        Value::Bytes(data) => SqlValue::Blob(data.to_vec()),
        // `Json`: its JSON text, which SQLite's `json` functions read.
        Value::Json(_) => {
            let mut out = String::new();
            crate::json::encode(vm, None, value, &mut out)?;
            SqlValue::Text(out)
        }
        // Nothing else is bindable (`bindable` in the checker decides,
        // E0662), so a value here means a type was admitted without
        // anyone deciding what a database should do with it. Writing it
        // out as whatever text it renders as is how a `bytes` column
        // would quietly get the debug form of a value.
        _ => return Err(wrong("a value bound that no driver encodes")),
    })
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
    if let rusqlite::Error::SqliteFailure(code, _) = &error {
        if code.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
            && let Some(refusal) = REFUSED.with(|r| r.borrow_mut().take())
        {
            let reason = match refusal {
                Refusal::File if query.to_ascii_uppercase().contains("VACUUM") => {
                    "`VACUUM INTO` isn't available: a query can't write another database file. A plain `VACUUM` works".to_string()
                }
                Refusal::File => "`ATTACH` isn't available: a query can't open another database file. Open it with `Database.configure('sqlite:…')` and list it in `skate.toml`'s `[files]`".to_string(),
                Refusal::Folder(pragma) => format!(
                    "`PRAGMA {pragma}` isn't available: a query can't point SQLite at a folder"
                ),
            };
            return Ok(query_error(vm, &reason, query));
        }
        if code.code == rusqlite::ErrorCode::ReadOnly
            && let Some(note) = READ_ONLY.with(|note| note.borrow().clone())
        {
            return Ok(query_error(vm, &note, query));
        }
    }
    Ok(query_error(vm, &error.to_string(), query))
}

/// A bound value as this dialect writes it in SQL text: what `bind`
/// makes of it, written out. Reading it from `bind` is what keeps a
/// preview honest -- a form invented here could differ from the one the
/// query really runs with, which is the one thing a preview must not
/// do.
fn literal(value: &SqlValue) -> String {
    match value {
        SqlValue::Null => "NULL".to_string(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) => f.to_string(),
        SqlValue::Text(text) => format!("'{}'", text.replace('\'', "''")),
        SqlValue::Blob(bytes) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            format!("x'{hex}'")
        }
    }
}

/// `db.preview(query)`: the query as this database would run it, values
/// written in. Total: a piece that can't be SQL prints why, and an
/// unfilled placeholder prints as it was written.
fn preview(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    let dialect = dialect(&resource);
    let Value::Sql(query) = vm.arg(args, 1) else {
        return Err(wrong("a preview of something that isn't a query"));
    };
    let mut out = String::new();
    for piece in &query.pieces {
        match piece {
            SqlPiece::Text(text) => out.push_str(text),
            // Bound for real, and shown as nothing: a preview is for
            // reading, and lands in logs.
            SqlPiece::Bind(Value::Secret(_), _) => out.push_str("[redacted]"),
            SqlPiece::Bind(value, ty) => match bind(vm, dialect, value, ty) {
                Ok(bound) => out.push_str(&literal(&bound)),
                // A value the driver can't encode is a compiler bug
                // everywhere else; here it is something to read.
                Err(trap) => out.push_str(&format!("{{{}}}", trap.message)),
            },
            SqlPiece::Placeholder(name) => out.push_str(&format!("{{${name}}}")),
            SqlPiece::Invalid(message) => out.push_str(&format!("{{{message}}}")),
        }
    }
    Ok(Value::str(out))
}

fn execute(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let resource = resource(vm, args)?;
    if is_postgres(&resource) {
        let (text, values) = match pg_statement(vm, vm.arg(args, 1)) {
            Ok(statement) => statement,
            Err(failure) => return Ok(failure),
        };
        return match crate::postgres::execute(
            resource.id,
            &resource.settings,
            vm.deadline(),
            &text,
            &values,
        ) {
            Ok(affected) => {
                Ok(vm.std_record("Executed", &[("affectedRows", Value::Int(affected as i64))]))
            }
            Err(failed) => pg_failure(vm, &resource, failed, &text),
        };
    }
    let (text, values) = match statement(vm, vm.arg(args, 1), dialect(&resource)) {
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

/// One column of a result row: a value, or the items of a Postgres
/// array (one dimension: a field reads one as `T[]`).
pub(crate) enum Column {
    One(SqlValue),
    Array(Vec<SqlValue>),
}

/// A result row's columns.
type Row = Vec<Column>;

/// What a column read takes: itself and its text or bytes. The value
/// decoded from it takes about as much, once the column is dropped.
pub(crate) fn measure_column(column: &SqlValue) -> usize {
    let held = match column {
        SqlValue::Text(text) => text.len(),
        SqlValue::Blob(bytes) => bytes.len(),
        _ => 0,
    };
    size_of::<Column>() + skate_vm::heap::estimate_text(held)
}

/// A query's column names, its rows, and its text (for errors).
type Rows = (Vec<String>, Vec<Row>, String);

/// Runs a query and reads every row; a failed `Result` value when the
/// database fails.
fn rows(vm: &Vm<'_>, args: Args) -> Result<Result<Rows, Value>, Trap> {
    let resource = resource(vm, args)?;
    if is_postgres(&resource) {
        let (text, values) = match pg_statement(vm, vm.arg(args, 2)) {
            Ok(statement) => statement,
            Err(failure) => return Ok(Err(failure)),
        };
        return match crate::postgres::query(
            resource.id,
            &resource.settings,
            vm.deadline(),
            &text,
            &values,
            &|bytes| vm.room_for(bytes),
        ) {
            Ok((names, all)) => Ok(Ok((names, all, text))),
            Err(failed) => pg_failure(vm, &resource, failed, &text).map(Err),
        };
    }
    let (text, values) = match statement(vm, vm.arg(args, 2), dialect(&resource)) {
        Ok(statement) => statement,
        Err(failure) => return Ok(Err(failure)),
    };
    // The rows are outside the run's count until they're decoded, which
    // makes values about their size: room for them is asked for as each
    // is read, so a query returning more than the run's memory holds
    // stops there rather than once every row is read.
    let mut stopped = None;
    // The column whose text isn't UTF-8, which SQLite stores unchecked.
    let mut not_text = None;
    let ran = with_connection(vm, &resource, |connection| {
        let mut statement = connection.prepare(&text)?;
        let names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let count = names.len();
        let mut rows = statement.query(rusqlite::params_from_iter(values.iter()))?;
        let mut all = Vec::new();
        let mut held = 0usize;
        while let Some(row) = rows.next()? {
            let mut columns = Vec::with_capacity(count);
            for i in 0..count {
                let Ok(column) = SqlValue::try_from(row.get_ref(i)?) else {
                    not_text = Some(names[i].clone());
                    return Ok((names, all));
                };
                held = held.saturating_add(measure_column(&column));
                columns.push(Column::One(column));
            }
            all.push(columns);
            if let Err(trap) = vm.room_for(held) {
                stopped = Some(trap);
                break;
            }
        }
        Ok::<_, rusqlite::Error>((names, all))
    });
    if let Some(trap) = stopped {
        return Err(trap);
    }
    if let Some(name) = not_text {
        let reason = format!(
            "the column `{name}` holds text that isn't UTF-8: to read its bytes, select it with `CAST(… AS BLOB)` into a `bytes` field"
        );
        return Ok(Err(query_error(vm, &reason, &text)));
    }
    match ran {
        Err(failure) => Ok(Err(failure)),
        Ok(Err(error)) => sqlite_failure(vm, error, &text).map(Err),
        Ok(Ok((names, all))) => Ok(Ok((names, all, text))),
    }
}

fn fetch_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (names, found, _) = match rows(vm, args)? {
        Ok(rows) => rows,
        Err(failure) => return Ok(failure),
    };
    let ty = row_type(vm, args)?;
    let mut decoded = Vec::with_capacity(found.len());
    // Each row read is dropped once its value is made, so the two
    // together take about what the rows did when they were read.
    for row in found {
        vm.check_limits()?;
        match decode_row(vm, &ty, &names, &row)? {
            Ok(value) => decoded.push(crate::json::run_setters(vm, &ty, value)?),
            Err(failure) => return Ok(failure),
        }
    }
    Ok(Value::array(decoded))
}

fn fetch_one(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    single(vm, args, false)
}

fn fetch_one_or_null(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    single(vm, args, true)
}

/// The query's only row; none is `null` if `none_is_null`, otherwise a
/// failed `RowCountError`, as is more than one.
fn single(vm: &mut Vm<'_>, args: Args, none_is_null: bool) -> Result<Value, Trap> {
    let (names, found, text) = match rows(vm, args)? {
        Ok(rows) => rows,
        Err(failure) => return Ok(failure),
    };
    let ty = row_type(vm, args)?;
    match found.as_slice() {
        [] if none_is_null => Ok(Value::Null),
        [row] => match decode_row(vm, &ty, &names, row)? {
            Ok(value) => crate::json::run_setters(vm, &ty, value),
            Err(failure) => Ok(failure),
        },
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
/// A mismatch is a failed `DecodeError` naming every column that
/// doesn't fit (a row has only so many, so there's no cap); nothing is
/// half-filled. `Err` is the run reaching a limit, as a JSON column is
/// parsed.
fn decode_row(
    vm: &Vm<'_>,
    ty: &TypeDesc,
    names: &[String],
    row: &Row,
) -> Result<Result<Value, Value>, Trap> {
    let code = vm.code();
    let mut issues = Issues::new(None);
    let mut wanted = |path: &str, expected: &TypeDesc, found: &str| {
        let expected = skate_bytecode::type_text(code, expected);
        issues.push(path, format!("should be `{expected}`, but it's {found}"));
    };
    if let TypeDesc::Record {
        tag,
        args,
        defaults,
    } = ty
    {
        let layout = &code.layouts[usize::from(tag.0)];
        let mut fields = Vec::with_capacity(layout.fields.len());
        for (at, (field, field_ty)) in layout.fields.iter().zip(&layout.field_types).enumerate() {
            let name = &code.fields[usize::from(field.0)];
            let field_ty = substitute(field_ty, args);
            let Some(index) = names.iter().position(|n| n == name) else {
                // A column the query doesn't return takes the field's
                // default, filled in by `run_setters`.
                if crate::json::default_of(layout, defaults, at).is_some() {
                    fields.push(crate::json::absent());
                } else {
                    wanted(name, &field_ty, "no such column");
                }
                continue;
            };
            match decode_column(vm, &field_ty, &row[index])? {
                Some(value) => fields.push(value),
                None => wanted(name, &field_ty, &shown_column(vm, &field_ty, &row[index])),
            }
        }
        if !issues.is_empty() {
            return Ok(Err(issues_failure(vm, "DecodeError", issues)));
        }
        return Ok(Ok(Value::record(tag.0, fields)));
    }
    let [column] = row.as_slice() else {
        let path = names.first().map_or("the row", String::as_str);
        wanted(
            path,
            ty,
            &format!("{} columns, for a type that takes one", row.len()),
        );
        return Ok(Err(issues_failure(vm, "DecodeError", issues)));
    };
    match decode_column(vm, ty, column)? {
        Some(value) => Ok(Ok(value)),
        None => {
            wanted(&names[0], ty, &shown_column(vm, ty, column));
            Ok(Err(issues_failure(vm, "DecodeError", issues)))
        }
    }
}

/// One column as a value of `ty`: an array only into an array type, and
/// all of it or none.
fn decode_column(vm: &Vm<'_>, ty: &TypeDesc, column: &Column) -> Result<Option<Value>, Trap> {
    if let TypeDesc::Secret(inner) = ty {
        return Ok(decode_column(vm, inner, column)?.map(Value::secret));
    }
    match column {
        Column::One(value) => decode(vm, ty, value),
        Column::Array(items) => match ty {
            TypeDesc::Union(members) => {
                for member in members {
                    if let Some(value) = decode_column(vm, member, column)? {
                        return Ok(Some(value));
                    }
                }
                Ok(None)
            }
            TypeDesc::Array(item) => {
                let mut values = Vec::with_capacity(items.len());
                for value in items {
                    let Some(decoded) = decode(vm, item, value)? else {
                        return Ok(None);
                    };
                    values.push(decoded);
                }
                Ok(Some(Value::array(values)))
            }
            _ => Ok(None),
        },
    }
}

/// The item type an array of `ty` holds, if `ty` takes one.
fn array_item(ty: &TypeDesc) -> Option<&TypeDesc> {
    match ty {
        TypeDesc::Array(item) => Some(item),
        TypeDesc::Union(members) => members.iter().find_map(array_item),
        _ => None,
    }
}

/// A column as the error shows it; for an array, the first item that
/// doesn't fit, since the array itself was what was asked for.
fn shown_column(vm: &Vm<'_>, expected: &TypeDesc, column: &Column) -> String {
    // What a secret's column held is as secret as the value would be.
    if let TypeDesc::Secret(_) = expected {
        return "a value of another type (not shown: the field is a `Secret`)".to_string();
    }
    match column {
        Column::One(value) => shown(expected, value),
        Column::Array(items) => {
            let misfit = array_item(expected).and_then(|item| {
                items
                    .iter()
                    .enumerate()
                    .find(|(_, value)| !matches!(decode(vm, item, value), Ok(Some(_))))
                    .map(|(at, value)| (at, shown(item, value)))
            });
            match misfit {
                Some((at, value)) => format!("an array whose item {at} is {value}"),
                None => format!("an array of {} items", items.len()),
            }
        }
    }
}

/// Whether an instant was wanted, so a number can be refused with the
/// reason rather than just a type name.
fn wants_instant(ty: &TypeDesc) -> bool {
    match ty {
        TypeDesc::Timestamp => true,
        TypeDesc::Union(members) => members.iter().any(wants_instant),
        _ => false,
    }
}

/// A column's value as the error shows it, with what a number is
/// missing when an instant was wanted: a number says nothing about its
/// unit, and guessing between seconds and milliseconds by magnitude is
/// how other libraries read 1970 for a date in 2026.
fn shown(expected: &TypeDesc, value: &SqlValue) -> String {
    match value {
        SqlValue::Integer(i) if wants_instant(expected) => format!(
            "the integer {i}, which doesn't say whether it counts seconds, milliseconds, or days (read it with `datetime(column, 'unixepoch')`)"
        ),
        SqlValue::Real(f) if wants_instant(expected) => format!(
            "the real number {f}: a Julian day can't hold an exact microsecond, since near today its values are 40µs apart"
        ),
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

/// One column as a value of `ty`; `None` if it isn't one. A JSON
/// column's tree is many times the size of its text (a node for each
/// `1,`), so it's parsed checking the run's limits as it grows, as a
/// request's body is, and a huge one stops the run near its memory
/// limit rather than once it's parsed whole.
fn decode(vm: &Vm<'_>, ty: &TypeDesc, column: &SqlValue) -> Result<Option<Value>, Trap> {
    match (ty, column) {
        (TypeDesc::Union(members), _) => {
            for member in members {
                if let Some(value) = decode(vm, member, column)? {
                    return Ok(Some(value));
                }
            }
            Ok(None)
        }
        // JSON text only. SQLite's `json_extract` gives a JSON number as
        // an INTEGER, which says nothing about whether it was JSON.
        (TypeDesc::Json, SqlValue::Text(text)) => Ok(crate::json::parse_within(vm, text)?.ok()),
        _ => Ok(decode_plain(ty, column)),
    }
}

/// [`decode`] for every type but a union and `Json`, whose values are
/// the column's size.
fn decode_plain(ty: &TypeDesc, column: &SqlValue) -> Option<Value> {
    use skate_bytecode::Width;
    match (ty, column) {
        (TypeDesc::Null, SqlValue::Null) => Some(Value::Null),
        // A BLOB only: text in a `bytes` field would need an encoding
        // chosen for it, which is the app's to write out.
        (TypeDesc::Bytes, SqlValue::Blob(data)) => Some(Value::bytes(data.clone())),
        // Text only: an INTEGER or a REAL is refused with the reason,
        // because neither says which unit or epoch it counts.
        (TypeDesc::Timestamp, SqlValue::Text(text)) => {
            crate::timestamp::from_wire(text).map(Value::Int)
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use skate_config::{FileEntry, FileGrants};

    /// A program no project claims may connect nowhere: a Postgres host
    /// it would need listed is refused with how to give it a project,
    /// naming the nearest `skate.toml`, or `skate init` with none.
    // describes: "tools/run"
    #[test]
    fn a_program_in_no_project_is_told_how_to_reach_a_database() {
        let dir = tempfile::tempdir().expect("a folder");
        crate::client::set_destinations(Vec::new(), true);
        for (nearest, says) in [
            (
                Some(("../skate.toml".to_string(), "../src/".to_string())),
                "`./report.sk8` is outside `../src/`, the source folder of `../skate.toml`, so it's in no project and may connect nowhere: to let it connect to `postgres://db.example.com`, move it under `../src/` and add `'postgres://db.example.com'` to `[network] destinations` in `../skate.toml`",
            ),
            (
                None,
                "`./report.sk8` is in no project (there's no `skate.toml` in its folder or one above it), so it may connect nowhere: to let it connect to `postgres://db.example.com`, put it in a project's source folder and add `'postgres://db.example.com'` to that project's `[network] destinations`; `skate init` starts a project, whose source folder is `src/`",
            ),
        ] {
            let mut files = files::Files::new(&FileGrants::default(), dir.path());
            files.set_unclaimed(files::Unclaimed {
                file: "./report.sk8".to_string(),
                nearest,
            });
            files::set_files(files, true);
            assert_eq!(
                postgres_refusal("postgres://app@db.example.com/app").as_deref(),
                Some(says)
            );
        }
        files::set_files(files::Files::new(&FileGrants::default(), dir.path()), true);
        assert_eq!(
            postgres_refusal("postgres://app@db.example.com/app").as_deref(),
            Some(
                "`postgres://db.example.com` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'postgres://db.example.com'` there"
            )
        );
    }

    /// A temporary working directory where `write` is granted, set for
    /// this thread.
    fn granted(write: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        grant(dir.path(), write);
        dir
    }

    fn grant(dir: &std::path::Path, write: &[&str]) {
        let entry = |text: &&str| FileEntry {
            path: text.trim_end_matches('/').to_string(),
            folder: text.ends_with('/'),
            at: 0..0,
        };
        let grants = FileGrants {
            read: Vec::new(),
            write: write.iter().map(entry).collect(),
        };
        files::set_files(files::Files::new(&grants, dir), true);
    }

    /// A database resource for `written`, recorded as `configure` records
    /// one but without its check: the checkout must refuse on its own.
    fn database(written: &str) -> Resource {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let settings = format!("sqlite:{written}");
        WRITTEN.lock().unwrap_or_else(|e| e.into_inner()).push((
            id,
            written.to_string(),
            settings.clone(),
        ));
        Resource {
            id,
            kind: "Database".to_string(),
            settings,
            ty: None,
        }
    }

    fn refusal(resource: &Resource) -> String {
        match checkout(resource) {
            Ok(_) => "opened".to_string(),
            Err(why) => why,
        }
    }

    /// The grants are checked on every checkout, not only on an open: a
    /// path that isn't listed is refused on the first request and on
    /// one after a listed database's connection was pooled.
    #[test]
    fn a_path_not_listed_is_refused_with_a_connection_pooled() {
        let _dir = granted(&["allowed.sqlite"]);
        let allowed = database("allowed.sqlite");
        let denied = database("denied.sqlite");
        let not_listed = "`denied.sqlite` isn't in `skate.toml`'s `[files] write`, so the program may not open it: add `'denied.sqlite'` there";
        assert_eq!(refusal(&denied), not_listed);
        give_back(checkout(&allowed).expect("the listed database opens"));
        give_back(checkout(&allowed).expect("and comes back from the pool"));
        assert_eq!(refusal(&denied), not_listed);
    }

    /// A database listed only under `[files] read` answers a query and is
    /// opened for reading only, with the note a refused write gives; a
    /// file there that isn't a database can't be moved aside for a new
    /// one, so the message doesn't offer it. (A `skate test` can't show
    /// this: each test runs in an empty folder, where it can't make a
    /// file it may only read.)
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_database_listed_under_read_is_opened_for_reading_only() {
        let dir = tempfile::tempdir().expect("a folder");
        let made = Connection::open(dir.path().join("reports.sqlite")).expect("made");
        made.execute_batch(
            "CREATE TABLE reports (title TEXT); INSERT INTO reports VALUES ('first'), ('second');",
        )
        .expect("filled");
        drop(made);
        std::fs::write(dir.path().join("text.db"), "A line of text.\n").expect("written");
        let entry = |text: &str| FileEntry {
            path: text.to_string(),
            folder: false,
            at: 0..0,
        };
        let grants = FileGrants {
            read: vec![entry("reports.sqlite"), entry("text.db")],
            write: Vec::new(),
        };
        files::set_files(files::Files::new(&grants, dir.path()), true);
        let open = checkout(&database("reports.sqlite")).expect("the listed database opens");
        let count: i64 = open
            .connection
            .query_row("SELECT count(*) FROM reports", [], |row| row.get(0))
            .expect("a count");
        assert_eq!(count, 2);
        assert_eq!(
            open.read_only.as_deref(),
            Some(
                "`reports.sqlite` is listed under `[files] read` in `skate.toml`, so it was opened for reading only: move it to `[files] write` if the program should change it"
            )
        );
        assert!(
            open.connection
                .execute_batch("INSERT INTO reports VALUES ('third')")
                .is_err()
        );
        assert_eq!(
            refusal(&database("text.db")),
            "the file isn't a SQLite database: point the URL at the database you meant"
        );
    }

    /// A pooled connection isn't handed out once the grants no longer
    /// list its file, though the pool still holds one for that path.
    #[test]
    fn a_pooled_connection_is_refused_once_its_grant_is_gone() {
        let dir = granted(&["kept.sqlite"]);
        let kept = database("kept.sqlite");
        give_back(checkout(&kept).expect("the listed database opens"));
        assert_eq!(refusal(&kept), "opened");
        grant(dir.path(), &[]);
        assert!(
            refusal(&kept).starts_with("`kept.sqlite` isn't in `skate.toml`'s `[files] write`"),
            "{}",
            refusal(&kept)
        );
    }

    /// [`database`], with the settings `configure` gives it: the path
    /// the grants resolve it to.
    fn configured(written: &str) -> Resource {
        let mut resource = database(written);
        let (path, _) = files::check(written, Access::Write).expect("granted");
        resource.settings = format!("sqlite:{}", path.display());
        resource
    }

    /// A server's replaced version, retired, leaves no connection open
    /// to its database: the WAL file SQLite removes as the last one to a
    /// database closes is gone, while another database's pooled
    /// connection, which the new version may be using, keeps its own.
    /// The retired handle's path is forgotten.
    #[test]
    fn retiring_a_database_closes_its_pooled_connections() {
        let dir = granted(&["old.sqlite", "kept.sqlite"]);
        let old = configured("old.sqlite");
        let kept = configured("kept.sqlite");
        for database in [&old, &kept] {
            let open = checkout(database).expect("the listed database opens");
            open.connection
                .execute_batch(
                    "PRAGMA journal_mode = WAL; CREATE TABLE t (x); INSERT INTO t VALUES (1);",
                )
                .expect("written");
            give_back(open);
        }
        let wal = |name: &str| dir.path().join(format!("{name}.sqlite-wal")).exists();
        assert!(wal("old") && wal("kept"));
        retire(std::slice::from_ref(&old));
        assert!(!wal("old"));
        assert!(wal("kept"));
        assert_eq!(
            refusal(&old),
            "the database was configured without its path"
        );
    }

    /// The disk is still checked when a connection is opened: a link out
    /// of the grant is refused, and nothing is made where it leads.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own folder
    fn a_link_out_of_the_grant_is_refused_at_open() {
        let dir = granted(&["data/"]);
        let outside = tempfile::tempdir().expect("another folder");
        std::fs::create_dir(dir.path().join("data")).expect("data/");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("data/out")).expect("a link");
        let linked = database("data/out/a.sqlite");
        assert!(
            refusal(&linked).contains("but a symbolic link leads out of it"),
            "{}",
            refusal(&linked)
        );
        assert!(!outside.path().join("a.sqlite").exists());
    }
}
