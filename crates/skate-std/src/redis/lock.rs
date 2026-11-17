//! `cache.lock(key, wait)`: a lock among every process that uses one
//! Redis server, by the pattern Redis's documentation gives for one
//! server. `SET key token NX PX lease` takes it, and a script deletes
//! the key only while it still holds this holder's token, so a holder
//! whose lease ran out can't delete the next one's.
//!
//! - **The run takes the same key in this process's table first**
//!   (`lock.rs`), so a process has at most one run per key asking Redis,
//!   and runs here keep their fair order and their `queue`.
//! - **The lease is the run's remaining time plus the grace** the
//!   in-process lock uses: a run can't outlive its deadline, so its
//!   lease can't lapse while it still runs.
//! - **Waiting is asking again**, 10 ms apart at first and up to 50 ms,
//!   each pause lengthened by a random part so that processes don't ask
//!   in step. Redis keeps no queue, so between processes there's no
//!   order.
//! - **Given back by `release` or when the run ends**, by `lock.rs`, on
//!   the run's connection, before the connections go back. Giving back
//!   uses the script on every server (one path to test), by its SHA-1,
//!   sent whole only when the server answers `NOSCRIPT`.
//!
//! It holds while that one server stays up and keeps its clock: after a
//! failover to a replica that hadn't received the key, two runs can each
//! hold it.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use skate_log::Level;
use skate_resp::Frame;
use skate_vm::{Args, Trap, Value, Vm};

use super::connection::{self, Broke, Deadline, Failed, Unreached};
use super::{Settings, command_error, exchange_failed, handle, server_error};
use crate::lock as local;

/// Deletes `KEYS[1]` if it holds `ARGV[1]`: 1 if it did, 0 if not.
const SCRIPT: &str =
    "if redis.call('GET', KEYS[1]) == ARGV[1] then return redis.call('DEL', KEYS[1]) end return 0";

/// The name Redis knows [`SCRIPT`] by once it has run.
static SCRIPT_SHA: LazyLock<String> = LazyLock::new(|| crate::crypto::sha1_hex(SCRIPT.as_bytes()));

/// The holder's token: random, so no other holder has it.
const TOKEN_BYTES: usize = 20;
/// The first pause between asks, and the longest.
const FIRST_PAUSE: Duration = Duration::from_millis(10);
const LONGEST_PAUSE: Duration = Duration::from_millis(50);
/// The lease for a run with no time limit. `skate serve` and `skate
/// test` always set one; only a program embedding the VM runs without,
/// and a key Redis never frees would outlive a crashed process.
const UNBOUNDED_LEASE: Duration = Duration::from_secs(60);

/// How the taking command shows in a log line or an error: never the
/// key or the token.
const SHOWN: &str = "SET ? ? NX PX ?";

/// What asking Redis came to.
enum Asked {
    /// Taken, with this token.
    Taken(Vec<u8>),
    /// Someone else held it until the wait ended.
    Busy,
    /// A `RedisError` for the program.
    Failed(Value),
}

/// `cache.lock(key, wait, queue)`.
pub(super) fn lock(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (resource, settings) = handle(vm, args)?;
    let key = vm.arg(args, 1).as_str().to_string();
    let wait = local::span(vm, args, 2);
    let queue = local::queue(vm, args, 3)?;
    // Keyed by the server and database too: two servers' `jobs` are two
    // locks.
    let table_key = format!("{} {key}", settings.url.shown());
    let started = Instant::now();
    if local::held_already(&table_key, &key, wait)? {
        return Ok(local::busy(vm, started));
    }
    let until = local::wait_until(vm, started, wait);
    let lease_end = vm.deadline().map_or(started + UNBOUNDED_LEASE, |deadline| {
        deadline + local::GRACE
    });
    let Some(held) = local::take(&table_key, until, queue, Some(lease_end)) else {
        return Ok(local::busy(vm, started));
    };
    let asked = match ask(vm, resource.id, &settings, &key, until, lease_end) {
        Ok(asked) => asked,
        Err(trap) => {
            local::put_back(&table_key, held);
            return Err(trap);
        }
    };
    let destination = settings.url.shown();
    let elapsed = started.elapsed().as_millis();
    match asked {
        Asked::Taken(token) => {
            vm.log(Level::Debug, &format!("lock {destination} {elapsed}ms"));
            let id = resource.id;
            let key = key.into_bytes();
            let remote: local::Remote =
                Box::new(move |run| unlock(id, &settings, &key, &token, run));
            local::hold(&table_key, held, Some(remote));
            Ok(local::lock_value(table_key, held))
        }
        Asked::Busy => {
            local::put_back(&table_key, held);
            vm.log(
                Level::Debug,
                &format!("lock {destination} busy {elapsed}ms"),
            );
            Ok(local::busy(vm, started))
        }
        Asked::Failed(error) => {
            local::put_back(&table_key, held);
            Ok(error)
        }
    }
}

/// Asks Redis for `key` until it's given or `until` passes.
fn ask(
    vm: &mut Vm<'_>,
    id: u64,
    settings: &Arc<Settings>,
    key: &str,
    until: Instant,
    lease_end: Instant,
) -> Result<Asked, Trap> {
    let token = crate::crypto::random(TOKEN_BYTES)?;
    let mut pause = FIRST_PAUSE;
    loop {
        let lease = lease_end
            .saturating_duration_since(Instant::now())
            .as_millis()
            .max(1)
            .to_string();
        let mut out = Vec::new();
        skate_resp::encode(
            &[
                b"SET".as_slice(),
                key.as_bytes(),
                &token,
                b"NX",
                b"PX",
                lease.as_bytes(),
            ],
            &mut out,
        );
        let started = Instant::now();
        let deadline = Deadline::new(settings.timeout, vm.deadline());
        let exchanged = {
            let vm_ref: &Vm<'_> = vm;
            let mut room = |bytes| vm_ref.room_for(bytes);
            exchange(id, settings, deadline, &mut room, &out)
        };
        let reply = match exchanged {
            Ok(reply) => reply,
            Err(failed) => {
                let logged = ("SET", started.elapsed().as_millis());
                let error = exchange_failed(vm, settings, failed, deadline, logged, SHOWN, false)?;
                return Ok(Asked::Failed(error));
            }
        };
        match reply {
            Frame::Simple(text) if text == b"OK" => return Ok(Asked::Taken(token)),
            Frame::Null => {}
            Frame::Error(text) => {
                let (code, reason) = server_error(&text);
                vm.log(
                    Level::Warning,
                    &format!(
                        "SET {} {code} {}ms",
                        settings.url.shown(),
                        started.elapsed().as_millis()
                    ),
                );
                return Ok(Asked::Failed(command_error(vm, Some(code), reason, SHOWN)));
            }
            _ => {
                let reason = "the server answered with neither `OK` nor null, as `SET … NX` does: check that it's Redis, or a server that speaks its protocol";
                return Ok(Asked::Failed(command_error(
                    vm,
                    None,
                    reason.to_string(),
                    SHOWN,
                )));
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Asked::Busy);
        }
        std::thread::sleep(jittered(pause)?.min(left));
        pause = (pause * 3 / 2).min(LONGEST_PAUSE);
    }
}

/// `pause` and a random part of up to half of it more, but never more
/// than [`LONGEST_PAUSE`].
fn jittered(pause: Duration) -> Result<Duration, Trap> {
    let random = crate::crypto::random(2)?;
    let fraction = f64::from(u16::from_le_bytes([random[0], random[1]])) / f64::from(u16::MAX);
    Ok(pause.mul_f64(1.0 + fraction / 2.0).min(LONGEST_PAUSE))
}

/// One command sent on the run's connection, and its reply.
fn exchange(
    id: u64,
    settings: &Arc<Settings>,
    deadline: Deadline,
    room: connection::Room<'_>,
    out: &[u8],
) -> Result<Frame, Failed> {
    connection::with(
        id,
        settings,
        deadline,
        room,
        |connection, deadline, room| connection.exchange(out, 1, deadline, room),
    )
    .map(|mut replies| replies.pop().unwrap_or(Frame::Null))
}

/// Deletes `key` on the server if it still holds `token`, by the
/// deadline `run` (or the `timeout` alone once the run has ended); why
/// it couldn't, for the log, which never shows the key.
fn unlock(
    id: u64,
    settings: &Arc<Settings>,
    key: &[u8],
    token: &[u8],
    run: Option<Instant>,
) -> Result<(), String> {
    let deadline = Deadline::new(settings.timeout, run);
    // The reply is one integer; anything longer is still bounded by
    // `maxReplyBytes`.
    let mut room = |_| Ok(());
    let send = |command: &[&[u8]], room: connection::Room<'_>| {
        let mut out = Vec::new();
        skate_resp::encode(command, &mut out);
        exchange(id, settings, deadline, room, &out)
    };
    let sha = SCRIPT_SHA.as_bytes();
    let mut reply = send(&[b"EVALSHA", sha, b"1", key, token], &mut room);
    if matches!(&reply, Ok(Frame::Error(text)) if text.starts_with(b"NOSCRIPT")) {
        reply = send(&[b"EVAL", SCRIPT.as_bytes(), b"1", key, token], &mut room);
    }
    let destination = settings.url.shown();
    let why = match reply {
        Ok(Frame::Integer(_)) => return Ok(()),
        Ok(Frame::Error(text)) => {
            let (code, reason) = server_error(&text);
            format!("{code} {reason}")
        }
        Ok(_) => "the server answered the script with something other than a number".to_string(),
        Err(Failed::Unreached(Unreached::Refused(reason))) => reason,
        Err(
            Failed::Unreached(Unreached::Late | Unreached::LateTls) | Failed::Broke(Broke::Late),
        ) => "there was no reply in time".to_string(),
        Err(Failed::Unreached(Unreached::Room(trap))) => trap.message,
        Err(Failed::Broke(broke)) => connection::describe(&broke),
    };
    Err(format!(
        "couldn't give back a lock on {destination}: {why}; Redis frees it by itself when its lease ends, {}s after the request's deadline",
        local::GRACE.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name Redis gives the script is its SHA-1, in lowercase hex:
    /// `corpus/redis/client`'s `lock.test.sk8` has the server's own
    /// `SCRIPT LOAD` give the same name.
    #[test]
    fn the_script_is_named_by_its_sha1() {
        assert_eq!(*SCRIPT_SHA, "6fbe84d1140fd2047394924af9d845b83c070bec");
    }

    /// A pause is lengthened by at most half, never shortened, and
    /// never past the longest: the first is 10 to 15 ms, and one of
    /// 40 ms is 40 to 50.
    #[test]
    fn a_pause_is_jittered_within_its_half() {
        let mut lengthened = false;
        for _ in 0..200 {
            let first = jittered(FIRST_PAUSE).unwrap();
            assert!(first >= Duration::from_millis(10), "{first:?}");
            assert!(first <= Duration::from_millis(15), "{first:?}");
            let late = jittered(Duration::from_millis(40)).unwrap();
            assert!(late >= Duration::from_millis(40), "{late:?}");
            assert!(late <= LONGEST_PAUSE, "{late:?}");
            lengthened |= first > Duration::from_millis(11);
        }
        assert!(lengthened, "two hundred pauses, none lengthened");
    }
}
