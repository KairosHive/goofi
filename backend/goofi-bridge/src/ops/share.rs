//! The guest door's ops: open it, invite through it, see who came, send one away, close it. Each
//! is the host's alone, and an effect: what it changes is who can reach the patch, not the patch.

use std::time::Duration;

use serde_json::Value;

use super::{op, EffectOp, NoArgs};
use crate::share::{self, Role};
use crate::{AppState, Caller};

/// How long an invite waits to be redeemed when the host names no time: fifteen minutes.
pub const INVITE_TTL_S: u64 = 900;

op!(Start, "share start", 0, StartArgs {
    /// The loopback port the guest door listens on; any free one when absent.
    pub port: Option<u16>,
    /// Put the door on the internet through a Cloudflare quick tunnel (`cloudflared`), and make
    /// its links on the tunnel's address. Without it the door is this machine's alone.
    pub tunnel: Option<bool>,
},
    "Open the guest door: a second listener, on loopback, serving the patch to guests who hold an invite. A guest reaches the patch, never this machine: no terminal, no files, no agents, and only the ops the guest policy allows. Starting a share publishes the patch to whoever is invited, so ask the human first. With `tunnel`, the door is put on the internet at a fresh `trycloudflare.com` address through `cloudflared`, which runs as long as the share and no longer than goofi; a tunnel that ends cuts every guest. The patch is first copied to a checkpoint `session load` brings back. `share invite` makes a link; `share stop` closes the door.",
    "{url, port, checkpoint, tunnel}");

op!(Stop, "share stop", 0, NoArgs,
    "Close the guest door: every guest's session revoked and every socket closed at once.",
    "{stopped, guests?}");

op!(Status, "share status", 0, NoArgs,
    "Whether the guest door is open, where, the invites still good and the guests holding a session.",
    "{open, url?, port?, checkpoint?, tunnel?: {url, running, connected} | null, invites: [{invite, role, uses, expires_in_s}], guests: [{guest, role, since}]}");

op!(Invite, "share invite", 0, InviteArgs {
    /// `viewer` watches; `editor` changes the patch within the guest policy.
    #[schemars(with = "Option<String>")]
    pub role: Option<Role>,
    /// How many browsers the link lets in; one when absent.
    pub uses: Option<u32>,
    /// Seconds the link waits to be used.
    pub expires: Option<u64>,
},
    "Make an invite link to the open share: `viewer` (the default) watches, `editor` changes the patch within the guest policy (never code, never this machine). The link is good `uses` times (one by default) for `expires` seconds (900 by default); the browser that opens it and presses Join keeps a session for a day, until `share kick` or `share stop`. Kicking a guest also spends the link it came by.",
    "{invite, link, role, uses, expires_in_s}");

op!(Kick, "share kick", 1, KickArgs {
    /// The guest's id, as `share status` lists it.
    pub guest: u64,
},
    "Send one guest away: its session revoked, its sockets closed, its cookie refused from now on.",
    "{kicked}");

impl EffectOp for Start {
    fn run(state: &AppState, a: StartArgs, _: &Caller) -> Result<Value, String> {
        share::changed(state, share::start(state, a.port.unwrap_or(0), None, a.tunnel.unwrap_or(false)))
    }
}

impl EffectOp for Stop {
    fn run(state: &AppState, _: NoArgs, _: &Caller) -> Result<Value, String> {
        share::changed(state, share::stop(state))
    }
}

impl EffectOp for Status {
    fn run(state: &AppState, _: NoArgs, _: &Caller) -> Result<Value, String> {
        Ok(share::status(state))
    }
}

impl EffectOp for Invite {
    fn run(state: &AppState, a: InviteArgs, _: &Caller) -> Result<Value, String> {
        share::changed(state, share::invite(state, a.role.unwrap_or(Role::Viewer), a.uses.unwrap_or(1), Duration::from_secs(a.expires.unwrap_or(INVITE_TTL_S))))
    }
}

impl EffectOp for Kick {
    fn run(state: &AppState, a: KickArgs, _: &Caller) -> Result<Value, String> {
        share::changed(state, share::kick(state, a.guest))
    }
}
