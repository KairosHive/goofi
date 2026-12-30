"""WebrtcOut — streams a texture as video and an array as sound to browsers, over WebRTC.

The node hosts its own signaling and needs no other server: a page POSTs an SDP offer to
`http://host:port/` and reads the answer, the exchange of WHEP. The video is H.264 or VP8, as the
page's offer orders them, and the sound is Opus, each encoded for low delay. `audio` is `[T]` or
`[channels, T]` in -1..1 with `sfreq`, and its first two channels are sent.

The media goes straight to the page over UDP. On one machine or one network that needs nothing;
a page behind another router needs a STUN server named in `stun`.
"""

import asyncio
import threading
import time
from fractions import Fraction

import numpy as np
from aiortc import MediaStreamTrack, RTCConfiguration, RTCIceServer, RTCPeerConnection, RTCSessionDescription
from aiortc.contrib.media import MediaRelay
from aiortc.mediastreams import MediaStreamError
from av import AudioFrame, AudioResampler, VideoFrame
import goofi

VIDEO_CLOCK = Fraction(1, 90000)
# One Opus packet: 20 ms at the rate Opus runs at.
RATE, PACKET = 48000, 960
# The frames a track holds for its encoder: the newest picture, and a second of sound.
HELD = {"video": 1, "audio": 50}


class Feed(MediaStreamTrack):
    """A track the node feeds: `recv` waits for what `offer` leaves, and `None` ends the track."""

    def __init__(self, kind):
        super().__init__()
        self.kind = kind
        self.frames = asyncio.Queue(HELD[kind])

    def offer(self, frame):
        if self.frames.full():
            self.frames.get_nowait()
        self.frames.put_nowait(frame)

    async def recv(self):
        frame = await self.frames.get()
        if frame is None:
            self.stop()
            raise MediaStreamError
        return frame


class WebrtcOut(goofi.SignalNode):
    """Stream a texture as video and an array as sound to browsers, over WebRTC."""

    TAGS = ["output", "image"]
    INPUTS = {
        "video": goofi.InputSlot(goofi.DataType.TEXTURE),
        "audio": goofi.InputSlot(goofi.DataType.ARRAY),
    }
    PARAMS = {
        "webrtc": {
            "host": goofi.StringParam("127.0.0.1", doc="The address to listen on; `0.0.0.0` takes other machines."),
            "port": goofi.NumParam(8767, 1, 65535, int=True, doc="The port a page sends its offer to."),
            "stun": goofi.StringParam("", doc="STUN servers for a page behind another router, as `stun:host:port`, separated by commas; empty uses none."),
            "origins": goofi.StringParam("", doc="The sites whose pages may connect, separated by commas; `*` takes any. A page on this machine always may."),
        }
    }

    def setup(self):
        self.loop = None
        self.server = None
        self.bound = None
        self.peers = set()
        self.sent = {}
        self.packets = None
        self.samples = 0
        self.started = time.monotonic()

    def process(self, video, audio):
        self.config = p = self.params.webrtc
        if (p.host, p.port) != self.bound:
            self.stop()
            self.loop = asyncio.new_event_loop()
            threading.Thread(target=self.loop.run_forever, daemon=True).start()
            self.feeds = {kind: Feed(kind) for kind in HELD}
            self.relay = MediaRelay()
            self.server = goofi.net.answer_offers(p.host, p.port, lambda: self.config.origins, self.answer)
            self.bound = (p.host, p.port)
        if not self.peers:
            return None
        for kind, frame, made in (("video", video, self.picture), ("audio", audio, self.sound)):
            if frame is None:
                continue
            stamp = (frame.meta.get("node"), frame.meta.get("index"), frame.meta.get("procend"))
            if self.sent.get(kind) != stamp:
                self.sent[kind] = stamp
                for ready in made(frame):
                    self.loop.call_soon_threadsafe(self.feeds[kind].offer, ready)
        return None

    def picture(self, texture):
        x = texture.data.numpy()
        if x.ndim != 3 or x.shape[2] not in (3, 4):
            raise ValueError(f"WebrtcOut sends a picture of [H, W, 3] or [H, W, 4], not {list(x.shape)}")
        if np.issubdtype(x.dtype, np.floating):
            x = np.rint(np.clip(x, 0.0, 1.0) * 255.0)
        # The codecs take a picture of even sides.
        x = np.ascontiguousarray(x[: x.shape[0] // 2 * 2, : x.shape[1] // 2 * 2, :3], dtype=np.uint8)
        frame = VideoFrame.from_ndarray(x, format="rgb24")
        frame.pts = int((time.monotonic() - self.started) / VIDEO_CLOCK)
        frame.time_base = VIDEO_CLOCK
        return [frame]

    def sound(self, array):
        rate = int(array.meta.get("sfreq") or 0)
        x = np.asarray(array.data, dtype=np.float32)
        x = x[None] if x.ndim == 1 else x
        if x.ndim != 2 or rate <= 0:
            raise ValueError(f"WebrtcOut sends a sound of [T] or [channels, T] with `sfreq`, not {list(x.shape)} at {rate} Hz")
        x = x[:2]
        words = np.rint(np.clip(x, -1.0, 1.0) * 32767.0).astype(np.int16)
        frame = AudioFrame.from_ndarray(np.ascontiguousarray(words.T).reshape(1, -1), format="s16", layout="mono" if len(x) == 1 else "stereo")
        frame.sample_rate = rate
        # The sender takes one packet's samples a frame: cut the chunks to that, at the Opus rate.
        if self.packets is None or self.packets[0] != (rate, len(x)):
            self.packets = ((rate, len(x)), AudioResampler(format="s16", layout="stereo", rate=RATE, frame_size=PACKET))
        ready = self.packets[1].resample(frame)
        for packet in ready:
            packet.pts, packet.time_base = self.samples, Fraction(1, RATE)
            self.samples += packet.samples
        return ready

    def answer(self, offer):
        return asyncio.run_coroutine_threadsafe(self.connect(offer), self.loop).result(30)

    async def connect(self, offer):
        """A connection for one page: every kind it asks for gets the node's track of that kind."""
        p = self.config
        pc = RTCPeerConnection(RTCConfiguration(iceServers=[RTCIceServer(urls=u.strip()) for u in p.stun.split(",") if u.strip()]))

        @pc.on("connectionstatechange")
        async def changed():
            if pc.connectionState in ("failed", "closed"):
                self.peers.discard(pc)
                await pc.close()

        await pc.setRemoteDescription(RTCSessionDescription(offer, "offer"))
        for transceiver in pc.getTransceivers():
            pc.addTrack(self.relay.subscribe(self.feeds[transceiver.kind], buffered=transceiver.kind == "audio"))
        await pc.setLocalDescription(await pc.createAnswer())
        self.peers.add(pc)
        return pc.localDescription.sdp

    def stop(self):
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
            self.server = None
            self.bound = None
        if self.loop is not None:
            peers, self.peers = self.peers, set()
            asyncio.run_coroutine_threadsafe(hang_up(peers, self.feeds.values()), self.loop).result(10)
            self.loop.call_soon_threadsafe(self.loop.stop)
            self.loop = None


async def hang_up(peers, feeds):
    await asyncio.gather(*(pc.close() for pc in peers))
    for feed in feeds:
        feed.offer(None)
    # One turn of the loop, in which each track's reader takes its end.
    await asyncio.sleep(0.1)
