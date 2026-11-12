//! `@skate.compression`: `compress` and `decompress`, over the
//! `skate-compression` crate.
//!
//! Both take whole `bytes`. Each asks for the room it's about to take
//! before taking it (libzstd's working memory isn't counted by the
//! run's allocator, so it's asked for as an estimate) and passes the
//! deadline down, since a native isn't interrupted.

use skate_compression::{Failure, Format, Level, Limits, Stopped};
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.compression.compress", compress),
    ("@skate.compression.decompress", decompress),
];

fn data_arg(vm: &Vm<'_>, args: Args) -> Result<Vec<u8>, Trap> {
    match vm.arg(args, 0) {
        Value::Bytes(data) => Ok(data.to_vec()),
        _ => Err(wrong("compression without bytes")),
    }
}

fn format_arg(vm: &Vm<'_>, args: Args) -> Result<Format, Trap> {
    let name = vm.arg(args, 1).as_str();
    Format::from_name(name).ok_or_else(|| wrong("an unknown `CompressionFormat`"))
}

fn limits(vm: &Vm<'_>) -> Limits {
    Limits {
        room: vm.room_left(),
        deadline: vm.deadline(),
    }
}

/// `compress(data, format, level)`.
fn compress(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data_arg(vm, args)?;
    let format = format_arg(vm, args)?;
    let level = Level::from_name(vm.arg(args, 2).as_str())
        .ok_or_else(|| wrong("an unknown `CompressionLevel`"))?;
    vm.room_for(skate_compression::compress_room(data.len(), format, level))?;
    match skate_compression::compress(&data, format, level, limits(vm)) {
        Ok(packed) => Ok(Value::bytes(packed)),
        Err(Stopped::OutOfTime) => {
            vm.check_limits()?;
            Err(wrong("time ran out and then didn't"))
        }
    }
}

/// `decompress(data, format, maxBytes)`.
fn decompress(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data_arg(vm, args)?;
    let format = format_arg(vm, args)?;
    let max_bytes = vm.arg(args, 2).as_int();
    let Ok(max_bytes) = usize::try_from(max_bytes) else {
        return Err(panic(format!(
            "`maxBytes` is {max_bytes}: it has to be 0 or more"
        )));
    };
    vm.room_for(skate_compression::decompress_room(
        data.len(),
        format,
        max_bytes,
    ))?;
    match skate_compression::decompress(&data, format, max_bytes, limits(vm)) {
        Ok(plain) => Ok(Value::ok(Value::bytes(plain))),
        Err(Failure::Damaged(reason)) => Ok(failed(vm, "damaged", reason)),
        Err(Failure::TooLarge(reason)) => Ok(failed(vm, "tooLarge", reason)),
        Err(Failure::NoRoom(bytes)) => {
            vm.room_for(bytes)?;
            Err(wrong("room was refused and then found"))
        }
        Err(Failure::OutOfTime) => {
            vm.check_limits()?;
            Err(wrong("time ran out and then didn't"))
        }
    }
}

fn failed(vm: &Vm<'_>, problem: &str, reason: String) -> Value {
    let error = vm.std_record(
        "DecompressError",
        &[
            ("problem", Value::str(problem)),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(error, Vec::new())
}
