"""LslIn — receives a Lab Streaming Layer stream, as `[channels, samples]` per tick.

The stream is resolved in the background and connected the moment it appears, so the node may
be added before the device is on: it stays silent until then, and it reconnects on its own if
the stream drops. Channel labels and the sample rate come from the stream's own description.
Each sample's LSL timestamp, synchronized to this machine's LSL clock, is its coordinate on the
time axis (`channels.dim1`).
"""

import numpy as np
import pylsl
import goofi


class LslIn(goofi.SignalNode):
    """Receive an LSL stream: [channels, samples] per tick, with its labels and rate."""

    TAGS = ["input"]
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PRODUCER = True
    PARAMS = {
        "lsl": {
            "match": goofi.StringParam(
                "exact", options=["exact", "pattern"], doc="`exact` takes one full name; `pattern` takes a name by its start and end."
            ),
            "name": goofi.StringParam(
                "", options=[""], refresh=True, show=("match", ["exact"]), doc="The stream's name; empty takes any stream of `type`."
            ),
            "prefix": goofi.StringParam("", show=("match", ["pattern"]), doc="The start of the stream's name; empty takes any start."),
            "suffix": goofi.StringParam("", show=("match", ["pattern"]), doc="The end of the stream's name; empty takes any end."),
            "type": goofi.StringParam("", doc="The stream's type, such as `EEG`; empty takes any type."),
            "source": goofi.StringParam(
                "", options=[""], refresh=True, doc="The stream's source id, which names its device; empty takes any source."
            ),
        }
    }

    def setup(self):
        self.wanted = None
        self.resolver = None
        self.inlet = None

    def process(self):
        p = self.params.lsl
        if p.match == "exact":
            conds = [p.name and f"name='{p.name}'"]
        else:
            # XPath 1.0 has no ends-with: compare the name's last len(suffix) characters.
            ends = f"substring(name,string-length(name)-{len(p.suffix) - 1})='{p.suffix}'"
            conds = [p.prefix and f"starts-with(name,'{p.prefix}')", p.suffix and ends]
        conds += [p.type and f"type='{p.type}'", p.source and f"source_id='{p.source}'"]
        pred = " and ".join(c for c in conds if c)
        if pred != self.wanted:
            self.wanted = pred
            self.inlet = None
            self.resolver = pylsl.ContinuousResolver(pred=pred or None)
        if self.inlet is None:
            found = self.resolver.results()
            if not found:
                return None
            self.inlet = pylsl.StreamInlet(found[0], recover=True, processing_flags=pylsl.proc_clocksync)
            info = self.inlet.info()
            self.sfreq = info.nominal_srate() or None
            self.channels = labels(info)
        samples, stamps = self.inlet.pull_chunk(timeout=0.0, max_samples=32768)
        if not samples:
            return None
        channels = {"dim0": self.channels, "dim1": stamps}
        return np.asarray(samples, dtype=np.float32).T, {"sfreq": self.sfreq, "channels": channels}

    def refresh_lsl_name(self):
        return listed(pylsl.StreamInfo.name)

    def refresh_lsl_source(self):
        return listed(pylsl.StreamInfo.source_id)


def listed(field):
    """One field of every stream on the network, sorted, after the empty entry that takes any."""
    return [""] + sorted({field(s) for s in pylsl.resolve_streams(wait_time=1.0)} - {""})


def labels(info):
    ch = info.desc().child("channels").child("channel")
    out = []
    for k in range(info.channel_count()):
        out.append(ch.child_value("label") or f"{info.type()} {k + 1}")
        ch = ch.next_sibling()
    return out
