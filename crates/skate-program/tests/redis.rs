//! What a `redis` template sends, byte for byte. The text form, which is
//! all a program can see of a command, is pinned by
//! `corpus/features/redis_commands`; this reads the arguments behind it
//! from that same case, since only Rust can.

use skate_semantics::Project;
use skate_vm::{Limits, Value};

/// The arguments of the command `binary` in the case builds, in order.
fn arguments() -> Vec<Vec<u8>> {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/redis_commands");
    let project = Project::load_case(&config).unwrap();
    let parameters = skate_program::development_parameters(&project).unwrap();
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &parameters,
        skate_program::Tests::LeaveOut,
    )
    .unwrap();
    let binary = loaded.entry_function("binary").expect("a `binary`");
    let mut run = loaded.run(Limits::default().enable_checks());
    let command = run.call(binary, Vec::new()).expect("it runs");
    let Value::Record(record) = &command else {
        panic!("a command is a record: {command:?}");
    };
    let arguments = record
        .fields
        .iter()
        .find_map(|field| match field {
            Value::Array(items) => Some(items.clone()),
            _ => None,
        })
        .expect("its arguments");
    arguments
        .iter()
        .map(|argument| match argument {
            // Every argument is kept secret, so nothing can show one.
            Value::Secret(hidden) => match &hidden.0 {
                Value::Bytes(data) => data.to_vec(),
                other => panic!("an argument that isn't bytes: {other:?}"),
            },
            other => panic!("an argument that isn't kept secret: {other:?}"),
        })
        .collect()
}

/// A key with a space and a line break is one argument, bytes go as they
/// are (a NUL, `\r\n` and bytes no UTF-8 text holds among them), a
/// `u64` past `s64`'s range is written unsigned, and an inserted command's
/// words follow as arguments of their own.
#[test]
fn a_command_sends_each_argument_as_written() {
    assert_eq!(
        arguments(),
        vec![
            b"SET".to_vec(),
            b"a key\nhere".to_vec(),
            vec![0x00, 0xff, 0x7f, 0x80, 0x0a, 0x0d, 0x20],
            b"id:18446744073709551615".to_vec(),
            b"EX".to_vec(),
            b"300".to_vec(),
        ]
    );
}
