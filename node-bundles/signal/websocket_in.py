"""WebsocketIn — receives frames from the programs connected to its port.

The node is the server: a page opens `ws://host:port` and sends one message per frame. A binary
message is a GOOF frame. A text message is JSON: the form `WebsocketOut` sends, or a bare value,
where a string is a string, an object a table and a number or a list an array.

Latest wins: of two frames of one kind that arrive between two reads, the node sends the last.
A message it cannot read closes that connection with the reason. A page of another machine's
site connects only when `origins` names it.
"""

import json
import threading
from ipaddress import ip_address
from urllib.parse import urlsplit

import numpy as np
from websockets.exceptions import ConnectionClosed
from websockets.sync.server import serve
import goofi

SLOTS = {"ARRAY": "array", "STRING": "string", "TABLE": "table"}
# What the engine writes on every frame it sends; a frame that arrives brings none of them.
STAMPS = ("ufreq", "procstart", "procend", "index", "node", "slot", "source", "reduced", "drift")


class WebsocketIn(goofi.SignalNode):
    """Receive frames from the programs connected to the node's WebSocket port."""

    TAGS = ["input"]
    OUTPUTS = {
        "array": goofi.DataType.ARRAY,
        "string": goofi.DataType.STRING,
        "table": goofi.DataType.TABLE,
    }
    PRODUCER = True
    PARAMS = {
        "websocket": {
            "host": goofi.StringParam("127.0.0.1", doc="The address to listen on; `0.0.0.0` takes other machines."),
            "port": goofi.NumParam(8766, 1, 65535, int=True, doc="The port to listen on."),
            "origins": goofi.StringParam("", doc="The sites whose pages may connect, separated by commas; `*` takes any. A page on this machine always may."),
        }
    }

    def setup(self):
        self.server = None
        self.bound = None
        self.origins = ""
        self.lock = threading.Lock()
        self.latest = {}

    def process(self):
        p = self.params.websocket
        self.origins = p.origins
        if (p.host, p.port) != self.bound:
            self.stop()
            self.server = serve(self.client, p.host, p.port, process_request=self.admit, max_size=None)
            threading.Thread(target=self.server.serve_forever, daemon=True).start()
            self.bound = (p.host, p.port)
        with self.lock:
            arrived, self.latest = self.latest, {}
        return arrived or None

    def admit(self, connection, request):
        """Refuse the page of a site `origins` does not name."""
        if not allowed(request.headers.get("Origin"), self.origins):
            return connection.respond(403, "this node's `origins` param does not name the page's site\n")
        return None

    def client(self, ws):
        try:
            for message in ws:
                try:
                    frame = goofi.Data.decode(message) if isinstance(message, bytes) else as_frame(json.loads(message))
                    slot = SLOTS[frame.kind]
                except (ValueError, TypeError, KeyError) as why:
                    ws.close(1007, f"not a frame: {why}"[:120])
                    return
                with self.lock:
                    self.latest[slot] = frame
        except ConnectionClosed:
            pass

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


def as_frame(value):
    """One JSON value as a frame: the form `WebsocketOut` sends, or a bare value."""
    if isinstance(value, dict) and value.get("kind") in SLOTS:
        meta = {k: v for k, v in (value.get("meta") or {}).items() if k not in STAMPS and v is not None}
        if value["kind"] == "STRING":
            return goofi.Data(str(value["text"]), meta)
        if value["kind"] == "TABLE":
            return goofi.Data({k: as_frame(v) for k, v in value["table"].items()}, meta)
        data = np.asarray(value["data"], dtype=np.float32)
        return goofi.Data(data.reshape(value["shape"]) if "shape" in value else data, meta)
    if isinstance(value, str):
        return goofi.Data(value)
    if isinstance(value, dict):
        return goofi.Data({k: as_frame(v) for k, v in value.items()})
    return goofi.Data(np.asarray(value, dtype=np.float32))
