"""SpeechToText — audio transcribed in segments, by OpenAI, ElevenLabs or an OpenAI-compatible server.

Audio frames (`[C, T]` with `sfreq`, as `signal:AudioIn` streams them) are gathered until
`segment` seconds are held, which go out as one request and come back as one text frame; a
segment quieter than `gate` is silence and is not sent. The requests run on a thread of their
own, so the node reads every frame while the server answers, and a text leaves on the first frame
after its answer. The key is `OPENAI_API_KEY` or `ELEVENLABS_API_KEY`; `base_url` points the
OpenAI provider at a local server that speaks its API (Speaches, faster-whisper-server, LocalAI).
"""

import collections
import io
import os
import threading
import wave

import numpy as np
from elevenlabs.client import ElevenLabs
from openai import OpenAI
import goofi

RATE = 16000
BACKLOG = 8  # segments that may wait for the server; one more drops the oldest


class SpeechToText(goofi.SignalNode):
    """Audio transcribed in segments, by OpenAI, ElevenLabs or an OpenAI-compatible server."""

    TAGS = ["text", "analysis"]
    INPUTS = {"audio": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"text": goofi.DataType.STRING}
    PARAMS = {
        "transcription": {
            "provider": goofi.StringParam("openai", options=["openai", "elevenlabs"]),
            "model": goofi.StringParam("", doc="The provider's transcription model; empty takes its default (gpt-4o-mini-transcribe, or scribe_v1)."),
            "base_url": goofi.StringParam("", doc="An OpenAI-compatible server instead of OpenAI."),
            "segment": goofi.NumParam(5.0, 0.5, 60.0, doc="Seconds of audio sent as one request."),
            "gate": goofi.NumParam(0.01, 0.0, 1.0, doc="A segment whose RMS is below this is silence and is not sent."),
        }
    }

    def setup(self):
        self.held = []
        self.held_samples = 0
        self.requests = Requests()

    def process(self, audio):
        p = self.params.transcription
        self.clear_input("audio")
        sfreq = audio.meta.get("sfreq")
        if not sfreq:
            raise ValueError("audio needs `sfreq` in its meta")
        frame = np.asarray(audio.data, dtype=np.float32)
        mono = frame.reshape(-1, frame.shape[-1]).mean(axis=0) if frame.ndim > 1 else frame
        self.held.append(resample(mono, sfreq, RATE))
        self.held_samples += len(self.held[-1])
        if self.held_samples >= p.segment * RATE:
            segment = np.concatenate(self.held)
            self.held, self.held_samples = [], 0
            if np.sqrt(np.mean(segment * segment)) >= p.gate:
                self.requests.send(p.provider, p.base_url, p.model, segment)
        text = self.requests.take()
        return None if text is None else {"text": text}

    def stop(self):
        self.requests.close()


class Requests:
    """The transcription requests, on a thread that owns the client: a segment waits here and not
    in `process`, the answers come back in the order the segments were cut, and a failure is
    raised on the tick that takes it."""

    def __init__(self):
        self.changed = threading.Condition()
        self.waiting = collections.deque()
        self.answers = collections.deque()
        self.closed = False
        self.thread = threading.Thread(target=self.run, name="goofi-speech-to-text", daemon=True)
        self.thread.start()

    def send(self, provider, base_url, model, segment):
        with self.changed:
            if len(self.waiting) == BACKLOG:
                self.waiting.popleft()
                self.answers.append(RuntimeError(f"the server answers slower than the audio arrives: a segment was "
                                                 f"dropped with {BACKLOG} more waiting"))
            self.waiting.append((provider, base_url, model, segment))
            self.changed.notify()

    def take(self):
        """The next text, or None when no answer is in; an answer that is a failure is raised."""
        with self.changed:
            answer = self.answers.popleft() if self.answers else None
        if isinstance(answer, Exception):
            raise answer
        return answer

    def run(self):
        client, built_from = None, None
        while True:
            with self.changed:
                self.changed.wait_for(lambda: self.waiting or self.closed)
                if self.closed:
                    return
                provider, base_url, model, segment = self.waiting.popleft()
            try:
                if (provider, base_url) != built_from:
                    client, built_from = connect(provider, base_url), (provider, base_url)
                answer = transcribe(client, provider, model, encode_wav(segment))
            except Exception as e:  # noqa: BLE001 — the tick that takes it raises it as the node's error
                answer = e
            with self.changed:
                self.answers.append(answer)

    def close(self):
        with self.changed:
            self.closed = True
            self.changed.notify()
        self.thread.join(timeout=5)


def resample(mono, sfreq, rate):
    if sfreq == rate:
        return mono
    n = int(round(len(mono) * rate / sfreq))
    return np.interp(np.arange(n) * (sfreq / rate), np.arange(len(mono)), mono).astype(np.float32)


def encode_wav(mono):
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes((np.clip(mono, -1, 1) * 32767).astype("<i2").tobytes())
    return out.getvalue()


def connect(provider, base_url):
    if provider == "elevenlabs":
        return ElevenLabs()
    return OpenAI(base_url=base_url or None, api_key=os.environ.get("OPENAI_API_KEY", "none") if base_url else None)


def transcribe(client, provider, model, wav):
    if provider == "elevenlabs":
        return client.speech_to_text.convert(model_id=model or "scribe_v1", file=("segment.wav", wav)).text
    return client.audio.transcriptions.create(model=model or "gpt-4o-mini-transcribe", file=("segment.wav", wav)).text
