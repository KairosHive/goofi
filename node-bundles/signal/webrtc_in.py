"""WebrtcIn — receives a browser's video as a texture and its sound as an array, over WebRTC.

The node hosts its own signaling and needs no other server: a page POSTs an SDP offer with the
tracks it sends to `http://host:port/` and reads the answer, the exchange of WHIP. The video is
H.264 or VP8 and the sound is Opus. `video` is the newest picture; `audio` is every sample that
arrived since the last read, as `[channels, T]` in -1..1 with `sfreq`.

The media comes straight from the page over UDP. On one machine or one network that needs
nothing; a page behind another router needs a STUN server named in `stun`.
"""

import asyncio
import threading

import numpy as np
from aiortc import RTCConfiguration, RTCIceServer, RTCPeerConnection, RTCSessionDescription
from aiortc.mediastreams import MediaStreamError
import goofi


class WebrtcIn(goofi.SignalNode):
    """Receive a browser's camera, screen or microphone over WebRTC."""

    TAGS = ["input", "image"]
    OUTPUTS = {
        "video": goofi.DataType.TEXTURE,
        "audio": goofi.DataType.ARRAY,
    }
    PRODUCER = True
    PARAMS = {
        "webrtc": {
            "host": goofi.StringParam("127.0.0.1", doc="The address to listen on; `0.0.0.0` takes other machines."),
            "port": goofi.NumParam(8768, 1, 65535, int=True, doc="The port a page sends its offer to."),
            "stun": goofi.StringParam("", doc="STUN servers for a page behind another router, as `stun:host:port`, separated by commas; empty uses none."),
            "origins": goofi.StringParam("", doc="The sites whose pages may connect, separated by commas; `*` takes any. A page on this machine always may."),
        }
    }

    def setup(self):
        self.loop = None
        self.server = None
        self.bound = None
        self.peers = set()
        self.lock = threading.Lock()
        self.picture = None
        self.sound = []

    def process(self):
        self.config = p = self.params.webrtc
        if (p.host, p.port) != self.bound:
            self.stop()
            self.loop = asyncio.new_event_loop()
            threading.Thread(target=self.loop.run_forever, daemon=True).start()
            self.server = goofi.net.answer_offers(p.host, p.port, lambda: self.config.origins, self.answer)
            self.bound = (p.host, p.port)
        with self.lock:
            picture, self.picture = self.picture, None
            sound, self.sound = self.sound, []
        out = {}
        if picture is not None:
            out["video"] = goofi.Texture(picture)
        # A rate that changed between two reads: the samples at the newest rate are the frame.
        chunks = [x for rate, x in sound if rate == sound[-1][0] and x.shape[0] == sound[-1][1].shape[0]]
        if chunks:
            out["audio"] = goofi.Data(np.concatenate(chunks, axis=1), {"sfreq": float(sound[-1][0])})
        return out or None

    def answer(self, offer):
        return asyncio.run_coroutine_threadsafe(self.connect(offer), self.loop).result(30)

    async def connect(self, offer):
        """A connection for one page: every track it sends is read until it ends."""
        pc = RTCPeerConnection(RTCConfiguration(iceServers=[RTCIceServer(urls=u.strip()) for u in self.config.stun.split(",") if u.strip()]))
        pc.on("track", lambda track: asyncio.ensure_future(self.read(track)))

        @pc.on("connectionstatechange")
        async def changed():
            if pc.connectionState in ("failed", "closed"):
                self.peers.discard(pc)
                await pc.close()

        await pc.setRemoteDescription(RTCSessionDescription(offer, "offer"))
        await pc.setLocalDescription(await pc.createAnswer())
        self.peers.add(pc)
        return pc.localDescription.sdp

    async def read(self, track):
        while True:
            try:
                frame = await track.recv()
            except MediaStreamError:
                return
            if track.kind == "video":
                rows = frame.to_ndarray(format="rgba")
                with self.lock:
                    self.picture = rows
            else:
                channels = len(frame.layout.channels)
                x = frame.to_ndarray().reshape(-1, channels).T.astype(np.float32) / 32768.0
                with self.lock:
                    self.sound.append((frame.sample_rate, x))

    def stop(self):
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
            self.server = None
            self.bound = None
        if self.loop is not None:
            peers, self.peers = self.peers, set()
            asyncio.run_coroutine_threadsafe(hang_up(peers), self.loop).result(10)
            self.loop.call_soon_threadsafe(self.loop.stop)
            self.loop = None


async def hang_up(peers):
    await asyncio.gather(*(pc.close() for pc in peers))
