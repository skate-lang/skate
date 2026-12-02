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

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::RwLock;

use indexmap::IndexMap;
use skate_vm::{Args, Json, Key, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.process.Environment.read", environment_read),
    ("@skate.process.Environment.decode", environment_decode),
    ("@skate.process.ProfileParameters.read", parameters_read),
    ("@skate.process.ProfileParameters.decode", parameters_decode),
    ("@skate.process.readProfileName", read_profile_name),
];

static PROFILE: RwLock<Option<String>> = RwLock::new(None);

thread_local! {
    static THREAD_PROFILE: RefCell<Option<String>> = const { RefCell::new(None) };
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
