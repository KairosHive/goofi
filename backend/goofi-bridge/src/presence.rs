//! `/presence`: who is in the patch, and where each pointer is. A socket is a peer for exactly
//! as long as it is open, so the roster is the set of open sockets and nothing expires.
use std::collections::BTreeMap;
use goofi_supervisor::sync::Mutex;

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::broadcast;

/// The largest frame a guest's presence socket takes: a pointer is a few dozen bytes.
pub const FRAME: usize = 4 << 10;

/// The most pointer moves a guest's socket relays per second, and the burst it may save up.
pub const GUEST_MOVES: f64 = 60.0;

/// The longest tab id a pointer may name.
const TAB: usize = 64;

/// The peers now present, by id, each with the hue it was dealt on joining and, for a guest, the
/// guest it is.
pub struct Presence {
    next: u64,
    peers: BTreeMap<u64, (u16, Option<u64>)>,
    fanout: broadcast::Sender<String>,
}

impl Default for Presence {
    fn default() -> Presence {
        Presence { next: 1, peers: BTreeMap::new(), fanout: broadcast::channel(256).0 }
    }
}

impl Presence {
    /// Deal the next peer its id and hue. Hues step by the golden angle, so neighbours differ.
    fn join(&mut self, guest: Option<u64>) -> (u64, u16) {
        let id = self.next;
        self.next += 1;
        let hue = ((id * 137) % 360) as u16;
        self.peers.insert(id, (hue, guest));
        (id, hue)
    }

    fn roster(&self) -> String {
        let peers: Vec<Value> =
            self.peers.iter().map(|(id, (hue, guest))| json!({ "id": id, "hue": hue, "guest": guest })).collect();
        json!({ "peers": peers }).to_string()
    }
}

/// One `/presence` socket: `{you, hue}` on arrival, the roster on every join and leave, and each
/// peer's pointer as it moves. A pointer is `{tab, x, y}` in fractions of the window, or `{leave}`.
/// A guest's pointer is bounded in rate, and its tab id in length and alphabet.
pub async fn handle(socket: WebSocket, presence: &Mutex<Presence>, guest: Option<crate::share::Guest>, mut ending: crate::share::Ending, mut beat: crate::share::Beat) {
    let (mut tx, mut rx) = socket.split();
    let mut budget = guest.map(|_| crate::share::Budget::new(GUEST_MOVES));
    let (id, hue, mut fanout) = {
        let mut p = presence.lock();
        // Subscribed BEFORE the roster is sent, so this peer's own join is the first frame it reads.
        let fanout = p.fanout.subscribe();
        let (id, hue) = p.join(guest.map(|g| g.id));
        let _ = p.fanout.send(p.roster());
        (id, hue, fanout)
    };
    if tx.send(Message::Text(json!({ "you": id, "hue": hue }).to_string().into())).await.is_err() {
        leave(presence, id);
        return;
    }
    loop {
        tokio::select! {
            _ = ending.wait() => break,
            _ = beat.tick() => {
                if tx.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            },
            shared = fanout.recv() => match shared {
                Ok(text) => {
                    if tx.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Text(t))) => {
                    if budget.as_mut().is_some_and(|b| !b.take()) {
                        continue;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                    let out = match (v.get("tab").and_then(Value::as_str), v.get("x").and_then(Value::as_f64), v.get("y").and_then(Value::as_f64)) {
                        (Some(tab), Some(x), Some(y)) if tab_id(tab) && x.is_finite() && y.is_finite() => {
                            json!({ "cursor": { "id": id, "hue": hue, "tab": tab, "x": x.clamp(-1.0, 2.0), "y": y.clamp(-1.0, 2.0) } })
                        }
                        _ => json!({ "gone": id }),
                    };
                    let _ = presence.lock().fanout.send(out.to_string());
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    leave(presence, id);
    let _ = tx.close().await;
}

/// Whether `tab` can be a tab id: short, and nothing a page could render as markup.
fn tab_id(tab: &str) -> bool {
    tab.len() <= TAB && tab.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

fn leave(presence: &Mutex<Presence>, id: u64) {
    let mut p = presence.lock();
    p.peers.remove(&id);
    let _ = p.fanout.send(json!({ "gone": id }).to_string());
    let _ = p.fanout.send(p.roster());
}
