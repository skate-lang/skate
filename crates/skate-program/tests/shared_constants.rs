//! A top-level constant is made into a value once per worker thread, on
//! the first request there that reads it, and every later request on the
//! thread shares that value rather than making its own. Sharing must not
//! show: a request that changes its copy of a constant changes only its
//! own, and the memory limit charges a request for the copies it makes,
//! not for the constants it reads. (A constant's bytes, which every
//! thread shares too, are `shared_bytes.rs`.)

use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::{Limits, TrapKind, heap};

/// About 3 MiB of values (`Value` is 16 bytes or more): three times
/// the memory a request is given below.
const ITEMS: usize = 200_000;

const PROGRAM: &str = "type Row = { id: integer, tags: string[] };

constant rows: Row[] = [{ id: 1, tags: ['a'] }, { id: 2, tags: ['b'] }, { id: 3, tags: ['c'] }];

constant big = (): integer[] => {
    mutable all: integer[] = [];
    while (all.length < 200_000) {
        all.push(all.length);
    }
    return all;
};

constant numbers = big();

constant show = (all: Row[]): string => all.map((row) => `{row.id}:{row.tags.join('')}`).join(',');

// The rows as they are.
export constant read = (): string => show(rows);

// A copy of the rows, changed at every level: one more row, a row
// replaced, and a row's own array grown.
export constant changed = (): string => {
    mutable copy = rows;
    copy.push({ id: 4, tags: ['d'] });
    copy[1] = { id: 20, tags: [] };
    mutable first = copy[0] ?? panic('a first row');
    first.tags.push('z');
    copy[0] = first;
    return show(copy);
};

// Reads the large constant.
export constant counted = (): string => `{numbers.length} {numbers[199_999] ?? -1}`;

// Makes a copy of it, which is the request's own.
export constant copied = (): integer => {
    mutable copy = numbers;
    copy.push(-1);
    return copy.length;
};
";

/// The same names, other values: a second program on the same thread.
const OTHER: &str = "type Row = { id: integer, tags: string[] };

constant rows: Row[] = [{ id: 7, tags: ['x', 'y'] }];

export constant read = (): string => rows.map((row) => `{row.id}:{row.tags.join('')}`).join(',');
";

fn load(source: &str) -> (tempfile::TempDir, Loaded) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    (dir, loaded)
}

/// Runs `name` (which takes no arguments) in a fresh request.
fn request(loaded: &Loaded, name: &str, limits: Limits) -> Result<String, TrapKind> {
    let function = loaded.entry_function(name).expect(name);
    let mut run = loaded.run(limits);
    let value = run.call(function, Vec::new()).map_err(|trap| trap.kind)?;
    Ok(run.render(&value))
}

const ROWS: &str = "'1:a,2:b,3:c'";

/// A request that changes its copy of a constant, at any depth, leaves
/// the constant as it was for the requests after it on the thread, and
/// for itself. (`language/values`, "A file's top level": shared
/// read-only by all requests.)
#[test]
fn a_change_to_a_constant_stays_in_its_request() {
    let (_dir, loaded) = load(PROGRAM);
    let limits = Limits::default().enable_checks();
    assert_eq!(request(&loaded, "read", limits), Ok(ROWS.to_string()));
    assert_eq!(
        request(&loaded, "changed", limits),
        Ok("'1:az,20:,3:c,4:d'".to_string())
    );
    assert_eq!(request(&loaded, "read", limits), Ok(ROWS.to_string()));
    // The first request on the thread to read them changes them too.
    let (_dir, fresh) = load(PROGRAM);
    assert_eq!(
        request(&fresh, "changed", limits),
        Ok("'1:az,20:,3:c,4:d'".to_string())
    );
    assert_eq!(request(&fresh, "read", limits), Ok(ROWS.to_string()));
    assert_eq!(
        request(&fresh, "changed", limits),
        Ok("'1:az,20:,3:c,4:d'".to_string())
    );
}

/// Reading a constant three times the memory limit costs a request
/// nothing, whether it is the first on the thread to read it or a later
/// one, and leaves nothing behind it in the count; a copy of it is
/// charged, and stops the request, and with memory enough it is made:
/// the limit, not something else, stopped it. (`tools/request-lifecycle`,
/// "Workers": what the memory limit counts.)
#[test]
fn a_request_is_charged_for_copies_of_a_constant_not_for_reading_it() {
    let small = Limits {
        memory: Some(1024 * 1024),
        ..Limits::default().enable_checks()
    };
    let (_dir, loaded) = load(PROGRAM);
    let counted = "'200000 199999'";
    let start = heap::used();
    assert_eq!(request(&loaded, "counted", small), Ok(counted.to_string()));
    assert_eq!(heap::used(), start);
    assert_eq!(request(&loaded, "counted", small), Ok(counted.to_string()));
    assert_eq!(heap::used(), start);
    assert_eq!(
        request(&loaded, "copied", small),
        Err(TrapKind::MemoryLimit)
    );
    assert_eq!(heap::used(), start);
    assert_eq!(request(&loaded, "counted", small), Ok(counted.to_string()));
    assert_eq!(
        request(&loaded, "copied", Limits::default().enable_checks()),
        Ok((ITEMS + 1).to_string())
    );
    assert_eq!(heap::used(), start);
}

/// Two programs served by one thread each read their own constants, in
/// turn and while a request of the other is still open.
#[test]
fn each_program_reads_its_own_constants() {
    let limits = Limits::default().enable_checks();
    let (_a, first) = load(PROGRAM);
    let (_b, second) = load(OTHER);
    assert_eq!(request(&first, "read", limits), Ok(ROWS.to_string()));
    assert_eq!(request(&second, "read", limits), Ok("'7:xy'".to_string()));
    assert_eq!(request(&first, "read", limits), Ok(ROWS.to_string()));

    let read = first.entry_function("read").unwrap();
    let mut open = first.run(limits);
    assert_eq!(request(&second, "read", limits), Ok("'7:xy'".to_string()));
    let value = open.call(read, Vec::new()).unwrap();
    assert_eq!(open.render(&value), ROWS);
}

/// Once a server's reload has replaced a program, a worker thread lets
/// go of its copies of the old program's constants as soon as it's told
/// of the new one (`enter`), not only when it next runs a request: a
/// worker that stays idle would otherwise hold them for good. (decisions:
/// *Serving: startup & reload*, the old version's resources released;
/// `tools/reloading`.)
#[test]
fn entering_the_new_program_drops_the_old_one_s_copies() {
    let (_a, old) = load(PROGRAM);
    let (_b, new) = load(OTHER);
    assert_eq!(heap::kept(), 0);
    assert_eq!(
        request(&old, "counted", Limits::default().enable_checks()),
        Ok("'200000 199999'".to_string())
    );
    // The old program's large constant, thawed and kept by this thread.
    assert!(heap::kept() > ITEMS * 8, "{}", heap::kept());
    new.globals.enter();
    assert_eq!(heap::kept(), 0);
    // And the new program's are made when a request reads them.
    assert_eq!(
        request(&new, "read", Limits::default().enable_checks()),
        Ok("'7:xy'".to_string())
    );
    assert!(heap::kept() > 0);
}
