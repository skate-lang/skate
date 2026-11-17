//! The subscriber connection: one per Redis server per process, on a
//! thread of its own, never a pooled command connection (its messages
//! would interleave with a run's replies). Opened from the `Redis`'s own
//! settings (URL, TLS, password, allowlist), it speaks RESP3, so
//! messages arrive as push frames among the acknowledgements.
//!
//! The thread is always reading, so Redis never sees a slow reader: it
//! hands each message to its lanes ([`super::serve`]) and goes back to
//! the socket. Between reads (every [`TICK`]) it makes what Redis is
//! subscribed to match what the program wants, so a channel two
//! versions want is subscribed once and kept between them, and after a
//! reconnect everything wanted is subscribed again in one write.
//!
//! A lost connection is a warning, and reconnecting starts after 100 ms,
//! doubling to 5 s; once each channel is acknowledged again, its
//! subscriptions' `onMissed` runs. A connection that goes quiet is
//! pinged, and one that doesn't answer is taken to be lost.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use skate_log::Level;
use skate_resp::Frame;

use super::serve::{Event, say_overflowed, server};
use super::{ChannelKey, ServerKey};
use crate::redis::Settings;
use crate::redis::connection::{self, Connection, Deadline, Unreached};

/// How long a read waits before the thread looks at what's wanted.
const TICK: Duration = Duration::from_millis(10);
/// The first pause before reconnecting, doubled each failure...
const FIRST_BACKOFF: Duration = Duration::from_millis(100);
/// ...up to this.
const MOST_BACKOFF: Duration = Duration::from_secs(5);
/// Quiet this long, the connection is pinged; quiet as long again after
/// the ping, it's taken to be lost.
const QUIET: Duration = Duration::from_secs(30);
/// What a frame may hold beyond the message's text: the kind, the
/// channel's name, the pattern.
const FRAME_SLACK: usize = 64 << 10;

/// One server's subscriber connection, as the rest of the process sees
/// it.
pub(crate) struct Link {
    server: ServerKey,
    /// What's wanted may have changed since the thread last looked.
    dirty: AtomicBool,
    /// The last attempt to connect failed, and none has worked since: a
    /// `subscribe` doesn't wait for it.
    unreachable: AtomicBool,
}

impl Link {
    /// The link to `server`, its thread started.
    pub(crate) fn start(server: ServerKey) -> std::io::Result<Arc<Link>> {
        let link = Arc::new(Link {
            server,
            dirty: AtomicBool::new(true),
            unreachable: AtomicBool::new(false),
        });
        let running = Arc::clone(&link);
        std::thread::Builder::new()
            .name("skate-subscriber".into())
            .spawn(move || run(&running))?;
        Ok(link)
    }

    /// Tells the thread that what's wanted changed.
    pub(crate) fn touch(&self) {
        self.dirty.store(true, Ordering::SeqCst);
    }

    pub(crate) fn unreachable(&self) -> bool {
        self.unreachable.load(Ordering::SeqCst)
    }
}

/// What the thread knows of the connection it has open.
struct Open {
    connection: Connection,
    /// What it has asked Redis to subscribe to.
    sent: HashSet<Arc<ChannelKey>>,
    /// Acknowledgements still to come, per channel: live at none.
    acks: HashMap<Arc<ChannelKey>, usize>,
    heard: Instant,
    pinged: Option<Instant>,
}

/// The connection's thread, until the server stops.
fn run(link: &Link) {
    let Some(server) = server() else { return };
    let shown = link.server.shown();
    let mut open: Option<Open> = None;
    let mut backoff = FIRST_BACKOFF;
    // Something went wrong since the connection last worked, so its
    // return is worth a line.
    let mut troubled = false;
    loop {
        let (stopped, wanted) = {
            let state = server.state();
            (state.stopped, state.wanted_on(&link.server))
        };
        if stopped {
            return;
        }
        let Some(current) = open.as_mut() else {
            if wanted.is_empty() {
                link.dirty.store(false, Ordering::SeqCst);
                pause(link, TICK * 10, true);
                continue;
            }
            // The settings of a channel wanted now: those it was
            // configured with, its message limit for the reply's.
            let settings = {
                let state = server.state();
                wanted
                    .first()
                    .and_then(|key| state.wanted.get(key))
                    .map(|w| Arc::clone(&w.settings))
            };
            let Some(settings) = settings else { continue };
            match connect(&settings, server.limits.message.max(server.limits.buffer)) {
                Ok(connection) => {
                    link.unreachable.store(false, Ordering::SeqCst);
                    if troubled {
                        server.log.line(
                            Level::Info,
                            &format!(
                                "the subscriber connection to {shown} is back: subscribing again to {} {}, and each one's `onMissed` runs once Redis has it",
                                wanted.len(),
                                if wanted.len() == 1 { "channel" } else { "channels" }
                            ),
                        );
                    }
                    troubled = false;
                    backoff = FIRST_BACKOFF;
                    link.touch();
                    open = Some(Open {
                        connection,
                        sent: HashSet::new(),
                        acks: HashMap::new(),
                        heard: Instant::now(),
                        pinged: None,
                    });
                }
                Err(reason) => {
                    if !troubled {
                        server.log.line(
                            Level::Warning,
                            &format!(
                                "the subscriber connection to {shown} couldn't be opened: {reason}; trying again, and each channel's `onMissed` runs once it's open"
                            ),
                        );
                    }
                    troubled = true;
                    link.unreachable.store(true, Ordering::SeqCst);
                    // A `subscribe` waiting for it needn't wait longer.
                    drop(server.state());
                    server.changed.notify_all();
                    pause(link, backoff, false);
                    backoff = (backoff * 2).min(MOST_BACKOFF);
                }
            }
            continue;
        };
        let result = step(link, current);
        if let Err(reason) = result {
            open = None;
            let channels = server.state().lost(&link.server);
            server.log.line(
                Level::Warning,
                &format!(
                    "the subscriber connection to {shown} was lost: {reason}; reconnecting, and the `onMissed` of each of its {channels} {} runs once it's back",
                    if channels == 1 { "channel" } else { "channels" }
                ),
            );
            troubled = true;
            pause(link, backoff, false);
            backoff = (backoff * 2).min(MOST_BACKOFF);
        }
    }
}

/// Waits `wait`, or until the server stops, or (`touched`) until what's
/// wanted changes: an idle thread wakes for a new subscription, while
/// one backing off from a server that's down doesn't.
fn pause(link: &Link, wait: Duration, touched: bool) {
    let Some(server) = server() else { return };
    let state = server.state();
    let _ = server
        .changed
        .wait_timeout_while(state, wait, |state| {
            !state.stopped && !(touched && link.dirty.load(Ordering::SeqCst))
        })
        .unwrap_or_else(|e| e.into_inner());
}

/// A subscriber connection to the server `settings` describes, whose
/// frames may be as long as a message of `limit` bytes and its name.
fn connect(settings: &Settings, limit: usize) -> Result<Connection, String> {
    let subscriber = Settings {
        url: settings.url.clone(),
        root_certificate: settings.root_certificate.clone(),
        timeout: settings.timeout,
        max_reply_bytes: u64::try_from(limit.saturating_add(FRAME_SLACK)).unwrap_or(u64::MAX),
    };
    let deadline = Deadline::new(settings.timeout, None);
    connection::open(&subscriber, deadline, &mut |_| Ok(())).map_err(|why| match why {
        Unreached::Refused(reason) => reason,
        Unreached::Late => format!(
            "the server didn't answer within the `timeout` of {}",
            skate_config::show_duration(settings.timeout)
        ),
        Unreached::LateTls => format!(
            "the server didn't answer the TLS handshake within the `timeout` of {}: check that the port is one where it speaks TLS",
            skate_config::show_duration(settings.timeout)
        ),
        Unreached::Room(trap) => trap.message,
    })
}

/// One look at the open connection: what's wanted sent, then one read.
fn step(link: &Link, open: &mut Open) -> Result<(), String> {
    let timeout = Duration::from_secs(5);
    // Read after the flag is cleared, so a change made meanwhile sets it
    // again rather than being missed.
    if link.dirty.swap(false, Ordering::SeqCst)
        && let Some(server) = server()
    {
        let wanted: HashSet<Arc<ChannelKey>> =
            server.state().wanted_on(&link.server).into_iter().collect();
        let mut out = Vec::new();
        for (pattern, verb) in [(false, &b"SUBSCRIBE"[..]), (true, &b"PSUBSCRIBE"[..])] {
            let more: Vec<&Arc<ChannelKey>> = wanted
                .iter()
                .filter(|key| key.pattern == pattern && !open.sent.contains(*key))
                .collect();
            if !more.is_empty() {
                let mut command: Vec<&[u8]> = vec![verb];
                command.extend(more.iter().map(|key| key.name.as_bytes()));
                skate_resp::encode(&command, &mut out);
                for key in more {
                    *open.acks.entry(Arc::clone(key)).or_default() += 1;
                }
            }
        }
        for (pattern, verb) in [(false, &b"UNSUBSCRIBE"[..]), (true, &b"PUNSUBSCRIBE"[..])] {
            let fewer: Vec<Arc<ChannelKey>> = open
                .sent
                .iter()
                .filter(|key| key.pattern == pattern && !wanted.contains(*key))
                .cloned()
                .collect();
            if !fewer.is_empty() {
                let mut command: Vec<&[u8]> = vec![verb];
                command.extend(fewer.iter().map(|key| key.name.as_bytes()));
                skate_resp::encode(&command, &mut out);
                for key in &fewer {
                    open.sent.remove(key);
                }
            }
        }
        open.sent = wanted;
        if !out.is_empty() {
            open.connection
                .write(&out, timeout)
                .map_err(|broke| connection::describe(&broke))?;
        }
    }
    match open.connection.poll(TICK) {
        Ok(Some(frame)) => {
            open.heard = Instant::now();
            open.pinged = None;
            heard(link, open, frame);
            Ok(())
        }
        Ok(None) => {
            let quiet = open.heard.elapsed();
            match open.pinged {
                None if quiet > QUIET => {
                    let mut ping = Vec::new();
                    skate_resp::encode::<&[u8]>(&[b"PING"], &mut ping);
                    open.connection
                        .write(&ping, timeout)
                        .map_err(|broke| connection::describe(&broke))?;
                    open.pinged = Some(Instant::now());
                    Ok(())
                }
                Some(at) if at.elapsed() > QUIET => Err(format!(
                    "it didn't answer a ping within {}",
                    skate_config::show_duration(QUIET)
                )),
                _ => Ok(()),
            }
        }
        Err(broke) => Err(connection::describe(&broke)),
    }
}

/// A frame from the server: an acknowledgement, or a message.
fn heard(link: &Link, open: &mut Open, frame: Frame) {
    let Some(server) = server() else { return };
    let Frame::Push(parts) = frame else {
        if let Frame::Error(text) = frame {
            server.log.line(
                Level::Warning,
                &format!(
                    "the subscriber connection to {} was refused a command: {}",
                    link.server.shown(),
                    String::from_utf8_lossy(&text)
                ),
            );
        }
        return;
    };
    let bulk = |frame: Option<&Frame>| match frame {
        Some(Frame::Bulk(bytes)) | Some(Frame::Simple(bytes)) => Some(bytes.clone()),
        _ => None,
    };
    let Some(kind) = bulk(parts.first()) else {
        return;
    };
    let key = |name: &[u8], pattern: bool| {
        Arc::new(ChannelKey {
            server: link.server.clone(),
            name: String::from_utf8_lossy(name).into_owned(),
            pattern,
        })
    };
    match kind.as_slice() {
        b"subscribe" | b"psubscribe" => {
            let Some(name) = bulk(parts.get(1)) else {
                return;
            };
            let key = key(&name, kind.as_slice() == b"psubscribe");
            let acks = open.acks.entry(Arc::clone(&key)).or_default();
            *acks = acks.saturating_sub(1);
            if *acks > 0 || !open.sent.contains(&key) {
                return;
            }
            open.acks.remove(&key);
            let ready = server.state().became_live(&key);
            server.changed.notify_all();
            for delivery in ready {
                super::serve::dispatch(delivery);
            }
        }
        b"message" | b"pmessage" => {
            let pattern = kind.as_slice() == b"pmessage";
            let offset = usize::from(pattern);
            let (Some(name), Some(channel), Some(payload)) = (
                bulk(parts.get(1)),
                bulk(parts.get(1 + offset)),
                bulk(parts.get(2 + offset)),
            ) else {
                return;
            };
            let key = key(&name, pattern);
            let channel = String::from_utf8_lossy(&channel).into_owned();
            let limits = server.limits;
            let text = if payload.len() > limits.message {
                server.log.line(
                    Level::Warning,
                    &format!(
                        "a message on the channel `{}` wasn't delivered: it's {}, over `subscriptions.message` ({}), so its `onMissed` runs",
                        key.name,
                        skate_config::show_size(payload.len() as u64),
                        skate_config::show_size(limits.message as u64)
                    ),
                );
                None
            } else {
                match String::from_utf8(payload) {
                    Ok(text) => Some(text),
                    Err(_) => {
                        server.log.line(
                            Level::Warning,
                            &format!(
                                "a message on the channel `{}` wasn't delivered: it isn't UTF-8 text, so its `onMissed` runs",
                                key.name
                            ),
                        );
                        None
                    }
                }
            };
            let mut overflowed = Vec::new();
            let ready = {
                let mut state = server.state();
                match &text {
                    Some(text) => state.arrived(
                        &key,
                        || Event::Message {
                            channel: channel.clone(),
                            text: text.clone(),
                        },
                        limits,
                        &mut overflowed,
                    ),
                    None => state.arrived(&key, || Event::Missed, limits, &mut overflowed),
                }
            };
            say_overflowed(server, overflowed);
            for delivery in ready {
                super::serve::dispatch(delivery);
            }
        }
        _ => {}
    }
}
