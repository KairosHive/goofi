# Sharing a patch

`share start` opens a guest door: a second listener on loopback that serves the patch to guests
holding an invite. The host's own door is unchanged. `share start --tunnel` puts the guest door
on the internet through a Cloudflare quick tunnel. The code is in `goofi-bridge/src/share.rs`
(door, invites, sessions, tunnel), `guest.rs` (what a guest's write may change) and `reach.rs`
(the reach of every node type). The situations are in `goofi-tests/tests/all/sharing.rs`.

## Tunnel facts

Measured on 2026-12-19 with `cloudflared 2026.12.2`, Linux, from Montréal (edge `YUL`/`EWR`).
The measurements went through a quick tunnel to a header-echo server
(`cloudflared tunnel --no-autoupdate --url http://127.0.0.1:18777`), never to the host's door.

- **Every request reaches the local server from `127.0.0.1`.** That is why a door that trusts
  loopback cannot be tunnelled, and why the guest door is a separate listener whose only
  credential is the session cookie.
- **Headers as received.**
  - `Host` and `Origin` carry the tunnel's own `https://<name>.trycloudflare.com`.
  - Cloudflare adds `cf-connecting-ip`, `x-forwarded-for` (the visitor's address),
    `x-forwarded-proto: https`, `cf-visitor: {"scheme":"https"}`, `cf-ray`, `cf-ipcountry`,
    `cf-warp-tag-id`, `cf-worker: trycloudflare.com` and `cdn-loop`.
  - `Cookie` and `Sec-Fetch-*` pass through unchanged.
  - Command: `curl -H "Origin: $URL" "$URL/probe"` against the echo.
- **WebSockets.**
  - The upgrade succeeds in 150–270 ms, with `Connection: Upgrade` and the same headers as above.
  - Round trip on an open socket: 36 ms minimum, 40 ms median, 76 ms p90, over 50 pings.
  - Echoed throughput: 4 MiB in 1.9 s, about 2 MiB/s each way. An HTTP download of 16 MiB ran at
    about 20 MB/s.
  - Command: `node wsprobe.mjs $URL rtt|throughput`.
- **Idle timeout.**
  - A WebSocket that carries nothing closes after 125 s, with code 1006.
  - Goofi's `/data` socket pings every 10 s. The guest's `/control`, `/presence` and
    `/params/{node}` sockets ping every 20 s (`share::GUEST_BEAT`).
  - Command: `node wsprobe.mjs $URL idle`.
- **Startup.**
  - `cloudflared` prints the address on stderr within a few seconds, and later prints
    `Registered tunnel connection`; `share status` reports that second step as `connected`.
  - A resolver that asks for the fresh name too early can cache NXDOMAIN for a few seconds.
- **No tunnel outlives goofi.**
  - The tunnel runs under `child::guarded`, so it stops on `share stop`, on goofi exit and on a
    `kill -9` of goofi.
  - Measured: `cloudflared` was gone 24 ms after goofi was hard-killed, and the address answered
    502.
  - The first version read the liveness pipe with `<&31`, which dash refuses (it redirects at
    most fd 9). That left the tunnel running after a crash.
    `children::a_hard_killed_parent_stops_a_guarded_program` holds the pipe past fd 9 to catch
    that bug.
- **The guest door through the tunnel.**
  - Without a session it answers 401 on `/`, `/exec`, `/control`, `/mcp` and `/patch.gfi`.
  - A bad invite answers 410, and a used invite answers 410 on the second redeem.
  - The cookie is set `HttpOnly; SameSite=Strict; Path=/; Secure`.
  - Over the tunnel, an editor's `dir list` and `session save` are refused as the host's alone.

## Remaining work

- The host's Share UI: start, invite, roster, kick, stop.
- Hidden nodes, which a guest receives as an opaque box.
- A CSP on the host's door, and the XSS suite run in a browser.
- A field test with guests on separate networks.
- Rooms: a persistent address through a Worker, and a patch that outlives the host's computer.
