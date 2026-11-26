//! A `ScriptExit` from `@skate.errors`: the ending a script chose, with
//! its own exit status and words, which `skate run` gives without the
//! report a failure gets.

use skate_vm::{Value, Vm};

/// The ending a script's `main` chose by failing with a `ScriptExit`.
pub(crate) struct Chosen {
    pub status: i64,
    pub reason: String,
}

impl Chosen {
    /// The `ScriptExit` `value` failed with, if it's one: read before
    /// the run ends, while its record can still be read.
    pub fn of(vm: &Vm<'_>, value: &Value) -> Option<Chosen> {
        let Value::Failure(failure) = value else {
            return None;
        };
        if !vm.is_std_record(&failure.error, "ScriptExit") {
            return None;
        }
        Some(Chosen {
            status: vm.field(&failure.error, "status").as_int(),
            reason: vm.field(&failure.error, "reason").as_str().to_string(),
        })
    }

    /// The status to exit with, when it's one a script may choose: 1,
    /// or 3 to 125. 0 is success, 2 a wrong command line, and 126 and
    /// up are the shell's and the signals'.
    pub fn allowed(&self) -> Option<u8> {
        match self.status {
            1 | 3..=125 => u8::try_from(self.status).ok(),
            _ => None,
        }
    }

    /// The help line of the report for a status a script may not
    /// choose.
    pub fn refusal(&self) -> String {
        let why = match self.status {
            0 => "0 says the script succeeded, which a failure can't: return from `main` instead",
            2 => "2 says the command line was wrong and nothing ran",
            status if status < 0 => "an exit status is never below 0",
            _ => "126 and up are the shell's and the signals'",
        };
        format!(
            "help: a `ScriptExit`'s status must be 1, or 3 to 125, and this one is {}; {why}",
            self.status
        )
    }
}
