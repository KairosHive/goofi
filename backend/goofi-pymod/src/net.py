"""What every node that serves another program on a port of its own agrees on."""
from ipaddress import ip_address
from urllib.parse import urlsplit


def allowed(origin, named):
    """Whether a page of `origin` may reach a node whose `origins` param holds `named`.

    A request with no origin is not a browser's and may. A page served from this machine may.
    Any other page may only where `named`, a list separated by commas, holds its site or `*`.
    """
    names = [n.strip().rstrip("/") for n in named.split(",") if n.strip()]
    if origin is None or "*" in names or origin in names:
        return True
    host = urlsplit(origin).hostname or ""
    try:
        return host == "localhost" or ip_address(host).is_loopback
    except ValueError:
        return False


def answer_offers(host, port, named, answer):
    """Serve WebRTC signaling on `host:port`: a POST of an SDP offer is answered with `answer(sdp)`.

    This is the exchange of WHIP and WHEP. `named()` gives the node's `origins` as they are now.
    The server runs on a thread of its own; `shutdown()` then `server_close()` ends it.
    """
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Offers(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def reply(self, status, body=b"", kind="text/plain"):
            origin = self.headers.get("Origin")
            self.send_response(status)
            if origin:
                self.send_header("Access-Control-Allow-Origin", origin)
                self.send_header("Access-Control-Allow-Methods", "POST, OPTIONS")
                self.send_header("Access-Control-Allow-Headers", "Content-Type")
                self.send_header("Access-Control-Allow-Private-Network", "true")
                self.send_header("Access-Control-Expose-Headers", "Location")
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def admitted(self):
            if allowed(self.headers.get("Origin"), named()):
                return True
            self.reply(403, b"this node's `origins` param does not name the page's site\n")
            return False

        def do_OPTIONS(self):
            if self.admitted():
                self.reply(204)

        def do_POST(self):
            if not self.admitted():
                return
            offer = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode()
            try:
                sdp = answer(offer)
            except Exception as why:
                return self.reply(400, f"{why}\n".encode())
            self.send_response(201)
            self.send_header("Location", "/")
            for name, value in (("Content-Type", "application/sdp"), ("Content-Length", str(len(sdp.encode())))):
                self.send_header(name, value)
            origin = self.headers.get("Origin")
            if origin:
                self.send_header("Access-Control-Allow-Origin", origin)
                self.send_header("Access-Control-Expose-Headers", "Location")
            self.end_headers()
            self.wfile.write(sdp.encode())

    server = ThreadingHTTPServer((host, port), Offers)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server
