//! The listening connection: one per Postgres database (per URL) per
//! process, on a thread of its own, never a pooled connection (a pooled
//! one is driven only while a run waits on it, and what Postgres sends
//! unasked is dropped). Opened as any connection from that `Database` is
//! (its URL, its TLS rules, `skate.toml`'s grants), it runs `LISTEN
//! "name"` for each channel wanted, the name quoted so it's taken as
//! written, and takes each notification as Postgres sends it.
//!
//! The thread is always reading, since a listener that stops holds back
//! Postgres's notification queue for the whole server. It never opens a
//! transaction, inside which a session hears nothing. Between reads
//! (every [`TICK`]) it makes what Postgres listens to match what the
//! program wants, so a channel two versions want is listened to once,
//! and after a reconnect everything wanted is listened to again in one
//! round trip.
//!
//! A lost connection is a warning, and reconnecting starts after 100 ms,
//! doubling to 5 s; once Postgres has each channel again, its
//! subscriptions' `onMissed` runs. A connection that goes quiet is
//! asked a `SELECT 1`, and one that doesn't answer is taken to be lost.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Poll;
use std::time::Instant;

use skate_log::Level;
use tokio_postgres::{AsyncMessage, Client, Notification};

use super::ChannelKey;
use super::ServerKey;
use super::serve::{dispatch, message_arrived, server};
use super::subscriber::{FIRST_BACKOFF, Link, MOST_BACKOFF, QUIET, TICK, pause};
use crate::postgres::{self, Messages, Opened};

/// The connection's thread, until the server stops.
pub(super) fn run(link: &Link) {
    let Some(server) = server() else { return };
    let ServerKey::Postgres { url } = &link.server else {
        return;
    };
    let shown = link.server.shown();
    let mut backoff = FIRST_BACKOFF;
    // Something went wrong since the connection last worked, so its
    // return is worth a line.
    let mut troubled = false;
    loop {
        let (stopped, wanted) = {
            let state = server.state();
            (state.stopped, state.wanted_on(&link.server).len())
        };
        if stopped {
            return;
        }
        if wanted == 0 {
            link.dirty.store(false, Ordering::SeqCst);
            pause(link, TICK * 10, true);
            continue;
        }
        match postgres::listener(url) {
            Ok(opened) => {
                link.unreachable.store(false, Ordering::SeqCst);
                if troubled {
                    server.log.line(
                        Level::Info,
                        &format!(
                            "the listening connection to {shown} is back: listening again to {wanted} {}, and each one's `onMissed` runs once Postgres has it",
                            if wanted == 1 { "channel" } else { "channels" }
                        ),
                    );
                }
                backoff = FIRST_BACKOFF;
                link.touch();
                let Some(reason) = listen(link, opened) else {
                    return;
                };
                let channels = server.state().lost(&link.server);
                server.log.line(
                    Level::Warning,
                    &format!(
                        "the listening connection to {shown} was lost: {reason}; reconnecting, and the `onMissed` of each of its {channels} {} runs once it's back",
                        if channels == 1 { "channel" } else { "channels" }
                    ),
                );
            }
            Err(reason) => {
                if !troubled {
                    server.log.line(
                        Level::Warning,
                        &format!(
                            "the listening connection to {shown} couldn't be opened: {reason}; trying again, and each channel's `onMissed` runs once it's open"
                        ),
                    );
                }
                link.unreachable.store(true, Ordering::SeqCst);
                // A `subscribe` waiting for it needn't wait longer.
                drop(server.state());
                server.changed.notify_all();
            }
        }
        troubled = true;
        pause(link, backoff, false);
        backoff = (backoff * 2).min(MOST_BACKOFF);
    }
}

/// `name` as a quoted identifier: taken as written, capitals and all.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Listens on the open connection until it's lost (why) or the server
/// stops (`None`).
fn listen(link: &Link, opened: Opened) -> Option<String> {
    let server = server()?;
    let Opened {
        runtime,
        client,
        mut messages,
        ..
    } = opened;
    let mut listened: HashSet<Arc<ChannelKey>> = HashSet::new();
    let mut heard_at = Instant::now();
    runtime.block_on(async {
        loop {
            if server.state().stopped {
                return None;
            }
            // Read after the flag is cleared, so a change made meanwhile
            // sets it again rather than being missed.
            if link.dirty.swap(false, Ordering::SeqCst) {
                let wanted: HashSet<Arc<ChannelKey>> =
                    server.state().wanted_on(&link.server).into_iter().collect();
                if let Err(reason) =
                    change(link, &client, &mut *messages, &mut listened, wanted).await
                {
                    return Some(reason);
                }
            }
            let mut heard = Vec::new();
            if let Err(reason) =
                drive(&mut *messages, tokio::time::sleep(TICK), &mut heard, true).await
            {
                return Some(reason);
            }
            if !heard.is_empty() {
                heard_at = Instant::now();
                arrived(link, heard);
            } else if heard_at.elapsed() > QUIET {
                let mut heard = Vec::new();
                let answered = drive(
                    &mut *messages,
                    tokio::time::timeout(QUIET, client.batch_execute("SELECT 1")),
                    &mut heard,
                    false,
                )
                .await;
                arrived(link, heard);
                match answered {
                    Err(reason) => return Some(reason),
                    Ok(Some(Ok(Ok(())))) => heard_at = Instant::now(),
                    Ok(Some(Ok(Err(error)))) => return Some(postgres::said(&error)),
                    Ok(_) => {
                        return Some(format!(
                            "it didn't answer a `SELECT 1` within {}",
                            skate_config::show_duration(QUIET)
                        ));
                    }
                }
            }
        }
    })
}

/// Makes what the connection listens to `wanted`: `UNLISTEN` what's no
/// longer wanted and `LISTEN` what's new, in one round trip. Once
/// Postgres has answered, the new channels are live.
async fn change(
    link: &Link,
    client: &Client,
    messages: &mut dyn Messages,
    listened: &mut HashSet<Arc<ChannelKey>>,
    wanted: HashSet<Arc<ChannelKey>>,
) -> Result<(), String> {
    let mut text = String::new();
    for key in listened.difference(&wanted) {
        text.push_str(&format!("UNLISTEN {};", quoted(&key.name)));
    }
    let more: Vec<Arc<ChannelKey>> = wanted.difference(listened).cloned().collect();
    for key in &more {
        text.push_str(&format!("LISTEN {};", quoted(&key.name)));
    }
    *listened = wanted;
    if text.is_empty() {
        return Ok(());
    }
    let mut heard = Vec::new();
    let answered = drive(
        messages,
        tokio::time::timeout(QUIET, client.batch_execute(&text)),
        &mut heard,
        false,
    )
    .await?;
    match answered {
        Some(Ok(Ok(()))) => {}
        Some(Ok(Err(error))) => {
            return Err(format!(
                "Postgres refused `LISTEN`: {}",
                postgres::said(&error)
            ));
        }
        _ => {
            return Err(format!(
                "it didn't answer `LISTEN` within {}",
                skate_config::show_duration(QUIET)
            ));
        }
    }
    // What came while `LISTEN` was on its way was on channels already
    // live, so it goes first; then each new channel is live, and one
    // that has missed some has its `onMissed` put in its lane.
    arrived(link, heard);
    if let Some(server) = server() {
        let ready: Vec<_> = {
            let mut state = server.state();
            more.iter().flat_map(|key| state.became_live(key)).collect()
        };
        server.changed.notify_all();
        for delivery in ready {
            dispatch(delivery);
        }
    }
    Ok(())
}

/// Each notification heard, into the lanes of its channel on this
/// database: the channel is named as Postgres sends it, which is as it
/// was listened to.
fn arrived(link: &Link, heard: Vec<Notification>) {
    for notification in heard {
        let key = Arc::new(ChannelKey {
            server: link.server.clone(),
            name: notification.channel().to_string(),
            pattern: false,
        });
        message_arrived(
            &key,
            notification.channel().to_string(),
            notification.payload().as_bytes().to_vec(),
        );
    }
}

/// Drives the connection until `until` finishes, putting each
/// notification heard meanwhile in `heard`; with `early`, until the
/// first is heard instead, if that's sooner (`None`). Fails when the
/// connection ends, saying why.
async fn drive<F: Future>(
    messages: &mut dyn Messages,
    until: F,
    heard: &mut Vec<Notification>,
    early: bool,
) -> Result<Option<F::Output>, String> {
    let mut until = std::pin::pin!(until);
    std::future::poll_fn(|cx| {
        loop {
            match messages.poll_message(cx) {
                Poll::Ready(Some(Ok(AsyncMessage::Notification(notification)))) => {
                    heard.push(notification);
                }
                Poll::Ready(Some(Ok(_))) => {}
                Poll::Ready(Some(Err(error))) => {
                    return Poll::Ready(Err(postgres::said(&error)));
                }
                Poll::Ready(None) => {
                    return Poll::Ready(Err("Postgres closed it".to_string()));
                }
                Poll::Pending => break,
            }
        }
        if let Poll::Ready(output) = until.as_mut().poll(cx) {
            return Poll::Ready(Ok(Some(output)));
        }
        if early && !heard.is_empty() {
            return Poll::Ready(Ok(None));
        }
        Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name is quoted whole, so Postgres takes it as written: capitals
    /// kept, and a `"` inside doubled rather than ending the identifier
    /// (where the rest would begin a statement of its own).
    #[test]
    fn a_name_is_quoted_as_written() {
        assert_eq!(quoted("Jobs"), "\"Jobs\"");
        assert_eq!(quoted("a b.c"), "\"a b.c\"");
        assert_eq!(quoted("a\"; UNLISTEN *; --"), "\"a\"\"; UNLISTEN *; --\"");
    }
}
