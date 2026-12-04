//! `@skate.process`: what the operating system handed this process.
//!
//! [`environment_read`] is a snapshot of the environment variables and
//! [`environment_decode`] reads a record type out of one -- out of any
//! `Map<string, string>`, so a test decodes a map it built by hand and a
//! `.env` reader could later decode the same type.
//!
//! [`parameters_read`] is the profile's `parameters` table, which the host
//! hands the VM, and [`parameters_decode`] reads a record type out of it
//! -- out of any `Json`, so a test decodes one it wrote.
//!
//! [`set_limits`] is `setLimits`, held to the profile's `[limits]` that
//! the host gives with [`allow_limits`].

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::RwLock;
use std::time::Duration;

use indexmap::IndexMap;
use skate_config::{Limit, show_bytes_up, show_duration, show_size};
use skate_vm::{Args, Json, Key, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.process.Environment.read", environment_read),
    ("@skate.process.Environment.decode", environment_decode),
    ("@skate.process.ProfileParameters.read", parameters_read),
    ("@skate.process.ProfileParameters.decode", parameters_decode),
    ("@skate.process.readProfileName", read_profile_name),
    ("@skate.process.setLimits", set_limits),
];

static PROFILE: RwLock<Option<String>> = RwLock::new(None);

/// The profile's `[limits] time` and `memory`: what `setLimits` is held
/// to, and what its message suggests writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedLimits {
    pub time: Limit<Duration>,
    pub memory: Limit<u64>,
}

impl AllowedLimits {
    /// A profile's.
    pub fn of(limits: &skate_config::LimitSettings) -> AllowedLimits {
        AllowedLimits {
            time: limits.time,
            memory: limits.memory,
        }
    }
}

static ALLOWED: RwLock<Option<AllowedLimits>> = RwLock::new(None);

thread_local! {
    static THREAD_PROFILE: RefCell<Option<String>> = const { RefCell::new(None) };
    static THREAD_ALLOWED: RefCell<Option<AllowedLimits>> = const { RefCell::new(None) };
}

/// What `setLimits` may ask for under the profile the program runs
/// under: for the process, or (`thread`) for this thread only. A host
/// that sets none lets a run lower its limits but never raise them.
pub fn allow_limits(allowed: AllowedLimits, thread: bool) {
    if thread {
        THREAD_ALLOWED.with(|a| *a.borrow_mut() = Some(allowed));
    } else {
        *ALLOWED.write().unwrap_or_else(|e| e.into_inner()) = Some(allowed);
    }
}

fn allowed() -> Option<AllowedLimits> {
    THREAD_ALLOWED
        .with(|a| *a.borrow())
        .or_else(|| *ALLOWED.read().unwrap_or_else(|e| e.into_inner()))
}

/// `setLimits(time, memory)`: the running request's (or timer's, test's,
/// script's) own limits, each held to the profile's `maximum`. The
/// clock isn't restarted: `time` counts from when the run started, so a
/// run that has had that long already stops here.
fn set_limits(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let time = match vm.arg(args, 0) {
        Value::Null => None,
        value => Some(value.as_int()),
    };
    let memory = match vm.arg(args, 1) {
        Value::Null => None,
        value => Some(value.as_int()),
    };
    let profile = profile();
    // With no profile's limits given, what the run started with is the
    // most it may have: nothing can be raised.
    let (started_time, started_memory) = (vm.limits().time, vm.limits().memory);
    let allowed = allowed();
    if let Some(micros) = time {
        if micros <= 0 {
            return Err(panic(format!(
                "`setLimits` was given a time of {}: a run needs more than no time at all, so give it a span of more than 0, such as `time = Duration.fromSeconds(30)`",
                show_span(micros)
            )));
        }
        let asked = Duration::from_micros(micros.unsigned_abs());
        let limit = match allowed {
            Some(allowed) => Some(allowed.time),
            None => started_time.map(Limit::fixed),
        };
        if let Some(limit) = limit
            && asked > limit.maximum
        {
            return Err(over_time(&profile, asked, limit));
        }
        // A run with no deadline has no lease to outlive.
        let later = vm
            .deadline()
            .is_some_and(|deadline| vm.started_at() + asked > deadline);
        if later && let Some(key) = crate::lock::held_key() {
            return Err(panic(format!(
                "`setLimits` can't give this run more time while it holds the lock on `{key}`: the lock's lease was set from the time the run had when it took it. Call `setLimits` before `Lock.acquire`"
            )));
        }
    }
    if let Some(bytes) = memory {
        if bytes <= 0 {
            return Err(panic(format!(
                "`setLimits` was given a memory of {bytes} bytes: a run needs at least 1, so give it a number of bytes, such as `memory = 256_000_000`"
            )));
        }
        let asked = bytes.unsigned_abs();
        let limit = match allowed {
            Some(allowed) => Some(allowed.memory),
            None => started_memory.map(|bytes| Limit::fixed(bytes as u64)),
        };
        if let Some(limit) = limit
            && asked > limit.maximum
        {
            return Err(over_memory(&profile, asked, limit));
        }
    }
    if let Some(micros) = time {
        vm.limit_time(Duration::from_micros(micros.unsigned_abs()));
    }
    if let Some(bytes) = memory {
        vm.limit_memory(usize::try_from(bytes).unwrap_or(usize::MAX));
    }
    // A limit lowered below what the run has had or taken stops it here.
    vm.check_limits()?;
    Ok(Value::Null)
}

/// A `setLimits` asking for more time than the profile's `maximum`.
fn over_time(profile: &str, asked: Duration, limit: Limit<Duration>) -> Trap {
    // Whole milliseconds, rounded up, so the line allows what was asked.
    let needed =
        Duration::from_millis(u64::try_from(asked.as_micros().div_ceil(1000)).unwrap_or(u64::MAX));
    let (default, maximum) = (show_duration(limit.default), show_duration(needed));
    panic(format!(
        "`setLimits` asked for {} of time, but the `{profile}` profile allows at most {}: to allow it, write `time = {{ default = '{default}', maximum = '{maximum}' }}` under `[profiles.{profile}.limits]` in `skate.toml`. Each request still starts with {default}, and only one that calls `setLimits` gets more",
        show_duration(needed),
        show_duration(limit.maximum),
    ))
}

/// A `setLimits` asking for more memory than the profile's `maximum`.
fn over_memory(profile: &str, asked: u64, limit: Limit<u64>) -> Trap {
    // In the unit a person would write, rounded up, so the line allows
    // what was asked.
    let needed = if asked < 1 << 20 {
        format!("{}KB", asked.div_ceil(1 << 10))
    } else {
        format!("{}MB", asked.div_ceil(1 << 20))
    };
    let default = show_size(limit.default);
    panic(format!(
        "`setLimits` asked for {asked} bytes of memory ({}), but the `{profile}` profile allows at most {}: to allow it, write `memory = {{ default = '{default}', maximum = '{needed}' }}` under `[profiles.{profile}.limits]` in `skate.toml`. Each request still starts with {default}, and only one that calls `setLimits` gets more",
        show_bytes_up(asked),
        show_size(limit.maximum),
    ))
}

/// A span as a message shows it, negative ones too.
fn show_span(micros: i64) -> String {
    let shown = show_duration(Duration::from_micros(micros.unsigned_abs()));
    if micros < 0 {
        format!("-{shown}")
    } else {
        shown
    }
}

/// Names the profile the program runs under, for `readProfileName()`: for
/// the process, or (`thread`) for this thread only, as a test harness
/// running several projects at once does.
pub fn set_profile(name: &str, thread: bool) {
    if thread {
        THREAD_PROFILE.with(|p| *p.borrow_mut() = Some(name.to_string()));
    } else {
        *PROFILE.write().unwrap_or_else(|e| e.into_inner()) = Some(name.to_string());
    }
}

fn read_profile_name(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    Ok(Value::str(profile()))
}

/// The name of the profile the program runs under, for `readProfileName()`
/// and for the settings a message names.
pub(crate) fn profile() -> String {
    THREAD_PROFILE
        .with(|p| p.borrow().clone())
        .or_else(|| PROFILE.read().unwrap_or_else(|e| e.into_inner()).clone())
        // A host that names none runs as production, the strict default.
        .unwrap_or_else(|| "production".to_string())
}

fn environment_read(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    Ok(Value::map(snapshot(std::env::vars_os())))
}

/// Every environment variable, by name. Three rules, each with a reason
/// and a test below.
///
/// **Sorted by name.** `envp`'s order varies with the platform and with
/// whatever started the process, and a `Map`'s order is a language
/// guarantee rather than an implementation detail -- so "the order the
/// operating system gave" is a promise Skate can't keep. Sorting is
/// deterministic everywhere, and is the same reasoning that orders
/// `Map(record)` by field name.
///
/// **The first of a repeated name wins**, as `getenv` does: POSIX
/// permits `FOO=1` and `FOO=2` in one environment block.
///
/// **A name or value that isn't UTF-8 is left out.** It can't be a Skate
/// `string`, and refusing the whole snapshot would stop a server booting
/// over a variable it never reads. The one a program asks for is then
/// missing, which its own `DecodeError` reports by name.
fn snapshot(variables: impl Iterator<Item = (OsString, OsString)>) -> IndexMap<Key, Value> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut text: Vec<(String, String)> = Vec::new();
    for (name, value) in variables {
        let (Ok(name), Ok(value)) = (name.into_string(), value.into_string()) else {
            continue;
        };
        if seen.insert(name.clone()) {
            text.push((name, value));
        }
    }
    text.sort_by(|(left, _), (right, _)| left.cmp(right));
    text.into_iter()
        .map(|(name, value)| (Key(Value::str(name)), Value::str(value)))
        .collect()
}

/// `Environment.decode(Settings, variables)`: the variables read into a
/// record type, each value into its field's type as a form's values are.
/// The map is turned into the same shape a form builds, so one decoder
/// serves both -- see `json::decode_environment` for the one way they
/// differ.
fn environment_decode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`Environment.decode` without a type"));
    };
    let Value::Map(variables) = vm.arg(args, 1).clone() else {
        return Err(wrong("`Environment.decode` from a value that isn't a map"));
    };
    let shape: IndexMap<String, Value> = variables
        .iter()
        .map(|(name, value)| {
            (
                name.0.as_str().to_string(),
                Value::json(Json::String(value.as_str().to_string())),
            )
        })
        .collect();
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    match crate::json::decode_environment(vm, &ty, &Value::json(Json::Object(shape)), max)? {
        Err(issues) => Ok(crate::json::issues_failure(vm, "DecodeError", issues)),
        Ok(value) => {
            let value = crate::json::gated(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "DecodeError")
        }
    }
}

fn parameters_read(vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    // Every host that runs a program names a profile, so a VM without
    // parameters is a host's bug rather than an empty table.
    vm.parameters()
        .map(|parameters| parameters.thaw())
        .ok_or_else(|| wrong("`ProfileParameters.read` in a VM its host gave no profile"))
}

/// `ProfileParameters.decode(Parameters, parameters)`: the tree read into
/// a record type as JSON is, since TOML's values say what they are.
fn parameters_decode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 0).clone() else {
        return Err(wrong("`ProfileParameters.decode` without a type"));
    };
    let parameters = vm.arg(args, 1).clone();
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    match crate::json::decode_parameters(vm, &ty, &parameters, max)? {
        Err(issues) => Ok(crate::json::issues_failure(vm, "DecodeError", issues)),
        Ok(value) => {
            let value = crate::json::gated(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "DecodeError")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        snapshot(
            pairs
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        )
        .into_iter()
        .map(|(name, value)| (name.0.as_str().to_string(), value.as_str().to_string()))
        .collect()
    }

    /// Not alphabetical as given, and not reverse either, so the result
    /// tells sorting from "as it arrived" and from a sort by value.
    #[test]
    fn sorted_by_name() {
        assert_eq!(
            read(&[("MODE", "dev"), ("ALPHA", "zzz"), ("ZULU", "aaa")]),
            vec![
                ("ALPHA".to_string(), "zzz".to_string()),
                ("MODE".to_string(), "dev".to_string()),
                ("ZULU".to_string(), "aaa".to_string()),
            ]
        );
    }

    /// `getenv` answers with the first, so this must not be the last and
    /// must not be both.
    #[test]
    fn the_first_of_a_repeated_name_wins() {
        assert_eq!(
            read(&[("FOO", "first"), ("FOO", "second")]),
            vec![("FOO".to_string(), "first".to_string())]
        );
    }

    /// A value that isn't UTF-8 is left out, and the variables around it
    /// are kept -- so the test tells "skipped it" from "gave up".
    #[test]
    fn a_name_or_value_that_isnt_utf8_is_left_out() {
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![0xff, 0xfe])
        };
        #[cfg(not(unix))]
        let bad = OsString::from("fine on this platform");
        let kept = snapshot(
            [
                (OsString::from("A"), OsString::from("1")),
                (OsString::from("B"), bad),
                (OsString::from("C"), OsString::from("3")),
            ]
            .into_iter(),
        );
        let names: Vec<String> = kept.keys().map(|k| k.0.as_str().to_string()).collect();
        #[cfg(unix)]
        assert_eq!(names, vec!["A".to_string(), "C".to_string()]);
        #[cfg(not(unix))]
        assert_eq!(
            names,
            vec!["A".to_string(), "B".to_string(), "C".to_string()]
        );
    }

    /// An empty value is a variable that is *set*: POSIX distinguishes
    /// `FOO=` from an absent `FOO`, so a required `string` field is
    /// satisfied by it.
    #[test]
    fn set_and_empty_is_not_absent() {
        assert_eq!(
            read(&[("FOO", "")]),
            vec![("FOO".to_string(), String::new())]
        );
    }
}
