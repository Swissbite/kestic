// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A slow stand-in for the daemon: it owns its own bus name, forwards every method call it
//! receives to the real daemon and passes the reply (or the error) on only after a delay. The
//! real daemon's signals reach a GUI directly, since the GUI matches them by interface and path.

use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use zbus::Structure;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::message::Type;

/// Handle of a running stand-in; it serves until the test process ends.
pub struct DelayedDaemon {
    pub name: String,
}

impl DelayedDaemon {
    /// Takes `front` on the bus at `address` and forwards each call to `back` after `delay`.
    pub fn start(address: &str, front: &str, back: &str, delay: Duration) -> Self {
        Self::start_with(address, front, back, move |_, _| delay)
    }

    /// Like [`Self::start`], with the delay of each call chosen by its method name and its first
    /// text argument (empty when it has none).
    pub fn start_with(
        address: &str,
        front: &str,
        back: &str,
        delay_of: impl Fn(&str, &str) -> Duration + Send + Sync + 'static,
    ) -> Self {
        Self::start_gated(address, front, back, move |member, text| {
            let delay = delay_of(member, text);
            if !delay.is_zero() {
                thread::sleep(delay);
            }
        })
    }

    /// Like [`Self::start_with`], running `wait_of(member, first_text)` inside each call's own
    /// worker thread before forwarding it, so one held call never blocks unrelated calls.
    pub fn start_gated(
        address: &str,
        front: &str,
        back: &str,
        wait_of: impl Fn(&str, &str) + Send + Sync + 'static,
    ) -> Self {
        let wait_of = Arc::new(wait_of);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (address, front_name, back) =
            (address.to_string(), front.to_string(), back.to_string());
        thread::spawn(move || {
            zbus::block_on(async move {
                let conn = zbus::connection::Builder::address(address.as_str())
                    .name(front_name.as_str())
                    .build()
                    .await
                    .expect("front connection");
                let back_conn = zbus::connection::Builder::address(address.as_str())
                    .build()
                    .await
                    .expect("back connection");
                let mut calls = zbus::MessageStream::from(&conn);
                ready_tx.send(()).expect("report ready");
                while let Some(Ok(call)) = calls.next().await {
                    if call.message_type() != Type::MethodCall {
                        continue;
                    }
                    let (conn, back_conn, back, wait_of) = (
                        conn.clone(),
                        back_conn.clone(),
                        back.clone(),
                        Arc::clone(&wait_of),
                    );
                    let member = call
                        .header()
                        .member()
                        .map_or_else(String::new, ToString::to_string);
                    let first = first_text(&call);
                    thread::spawn(move || {
                        wait_of(&member, &first);
                        zbus::block_on(forward(&conn, &back_conn, &back, &call));
                    });
                }
            });
        });
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("delayed daemon ready");
        Self {
            name: front.to_string(),
        }
    }

    /// Blocks while `hold_file` exists on disk, up to `max_wait`, polling every 20 ms.
    pub fn hold_until_removed(hold_file: &Path, max_wait: Duration) {
        let deadline = Instant::now() + max_wait;
        while hold_file.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The first argument of `call` when it is a text, else empty.
fn first_text(call: &zbus::Message) -> String {
    let body = call.body();
    if !body.signature().to_string().starts_with('s') {
        return String::new();
    }
    body.deserialize::<Structure<'_>>()
        .ok()
        .and_then(|args| {
            args.fields().first().and_then(|first| match first {
                zbus::Variant::Str(text) => Some(text.to_string()),
                _ => None,
            })
        })
        .unwrap_or_default()
}

/// Sends `call` on to `back` and answers it with what `back` replied.
async fn forward(
    conn: &zbus::Connection,
    back_conn: &zbus::Connection,
    back: &str,
    call: &zbus::Message,
) {
    let header = call.header();
    let (Some(path), Some(member)) = (header.path(), header.member()) else {
        return;
    };
    let body = call.body();
    let reply = if body.signature().to_string().is_empty() {
        back_conn
            .call_method(Some(back), path, header.interface(), member, &())
            .await
    } else {
        let args: Structure<'_> = body.deserialize().expect("call body");
        back_conn
            .call_method(Some(back), path, header.interface(), member, &args)
            .await
    };
    let sent = match reply {
        Ok(reply) => {
            let reply_body = reply.body();
            if reply_body.signature().to_string().is_empty() {
                conn.reply(&header, &()).await
            } else {
                let values: Structure<'_> = reply_body.deserialize().expect("reply body");
                conn.reply(&header, &values).await
            }
        }
        Err(zbus::Error::MethodError(name, text, _)) => {
            conn.reply_error(&header, name, &text.unwrap_or_default())
                .await
        }
        Err(err) => {
            conn.reply_error(
                &header,
                "org.freedesktop.DBus.Error.Failed",
                &err.to_string(),
            )
            .await
        }
    };
    sent.expect("answer the forwarded call");
}
