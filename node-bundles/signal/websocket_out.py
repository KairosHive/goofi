"""WebsocketOut — sends every frame it is given to the programs connected to its port.

The node is the server: a page opens `ws://host:port` and reads one message per frame. A frame
goes whole, as the GOOF bytes goofi itself carries, or as JSON for a page with no decoder:
`{"kind": "ARRAY", "shape": [...], "data": [...], "meta": {...}}`, a string under `text` and a
table's entries, each of the same form, under `table`. JSON has no NaN: such a sample is `null`.

A client that reads too slowly loses the oldest frames it has not been sent, and never holds the
node back. A page of another machine's site connects only when `origins` names it.
"""

import json
import queue
import threading
from ipaddress import ip_address
from urllib.parse import urlsplit

import numpy as np
from websockets.exceptions import ConnectionClosed
from websockets.sync.server import serve
import goofi

# The frames one client may fall behind before it loses the oldest.
BEHIND = 256


class WebsocketOut(goofi.SignalNode):
    """Send frames to every program connected to the node's WebSocket port."""

    TAGS = ["output"]
    INPUTS = {
        "array": goofi.InputSlot(goofi.DataType.ARRAY),
        "string": goofi.InputSlot(goofi.DataType.STRING),
        "table": goofi.InputSlot(goofi.DataType.TABLE),
    }
    PARAMS = {
        "websocket": {
            "host": goofi.StringParam("127.0.0.1", doc="The address to listen on; `0.0.0.0` takes other machines."),
            "port": goofi.NumParam(8765, 1, 65535, int=True, doc="The port to listen on."),
            "format": goofi.StringParam("goof", options=["goof", "json"], doc="`goof` sends binary frames; `json` sends text a page reads with no decoder."),
            "origins": goofi.StringParam("", doc="The sites whose pages may connect, separated by commas; `*` takes any. A page on this machine always may."),
        }
    }

    def setup(self):
        self.server = None
        self.bound = None
        self.origins = ""
        self.clients = set()
        self.lock = threading.Lock()
        self.sent = {}

    def process(self, array, string, table):
        p = self.params.websocket
        self.origins = p.origins
        if (p.host, p.port) != self.bound:
            self.stop()
            self.server = serve(self.client, p.host, p.port, process_request=self.admit, max_size=None)
            threading.Thread(target=self.server.serve_forever, daemon=True).start()
            self.bound = (p.host, p.port)

        for slot, frame in (("array", array), ("string", string), ("table", table)):
            if frame is None:
                continue
            stamp = (frame.meta.get("node"), frame.meta.get("index"), frame.meta.get("procend"))
            if self.sent.get(slot) == stamp:
                continue
            self.sent[slot] = stamp
            with self.lock:
                clients = list(self.clients)
            if not clients:
                continue
            message = frame.encode() if p.format == "goof" else as_json(frame)
            for held in clients:
                if held.full():
                    try:
                        held.get_nowait()
                    except queue.Empty:
                        pass
                held.put_nowait(message)
        return None

    def admit(self, connection, request):
        """Refuse the page of a site `origins` does not name."""
        if not allowed(request.headers.get("Origin"), self.origins):
            return connection.respond(403, "this node's `origins` param does not name the page's site\n")
        return None

    def client(self, ws):
        held = queue.Queue(BEHIND)
        with self.lock:
            self.clients.add(held)
        try:
            while True:
                try:
                    ws.send(held.get(timeout=1.0))
                except queue.Empty:
                    # An idle client that left says so only when it is read.
                    try:
                        ws.recv(timeout=0)
                    except TimeoutError:
                        pass
        except ConnectionClosed:
            pass
        finally:
            with self.lock:
                self.clients.discard(held)

    def stop(self):
        if self.server is not None:
            self.server.shutdown()
            self.server = None
            self.bound = None


def allowed(origin, named):
    """Whether a page of `origin` may connect: none (not a browser), this machine, or a named site."""
    names = [n.strip().rstrip("/") for n in named.split(",") if n.strip()]
    if origin is None or "*" in names or origin in names:
        return True
    host = urlsplit(origin).hostname or ""
    try:
        return host == "localhost" or ip_address(host).is_loopback
    except ValueError:
        return False


def as_json(frame):
    plain = as_plain(frame)
    try:
        return json.dumps(plain, allow_nan=False, default=str)
    except ValueError:
        return json.dumps(without_nan(plain), allow_nan=False, default=str)


def as_plain(frame):
    """One frame as what JSON holds: its kind, its value and its meta."""
    if frame.kind == "STRING":
        return {"kind": "STRING", "text": frame.text, "meta": frame.meta}
    if frame.kind == "TABLE":
        return {"kind": "TABLE", "table": {k: as_plain(v) for k, v in frame.table.items()}, "meta": frame.meta}
    data = np.asarray(frame.data, dtype=np.float32)
    return {"kind": "ARRAY", "shape": list(data.shape), "data": data.tolist(), "meta": frame.meta}


def without_nan(value):
    if isinstance(value, dict):
        return {k: without_nan(v) for k, v in value.items()}
    if isinstance(value, list):
        return [without_nan(v) for v in value]
    if isinstance(value, float) and not np.isfinite(value):
        return None
    return value
