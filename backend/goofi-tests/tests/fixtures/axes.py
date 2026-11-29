"""Axes — one meta rule per pass over a labelled, rated frame, so the rules the pymod owns can be
read off the wire."""

import numpy as np
import goofi


class Axes(goofi.SignalNode):
    """Apply one of the meta rules to a `[2, 3]` labelled frame."""

    TAGS = ["transform"]
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PRODUCER = True
    PARAMS = {
        "axes": {
            "rule": goofi.StringParam(
                "drop_last",
                options=["drop_last", "drop_first"],
                doc="Which meta rule to apply to the frame.",
            )
        }
    }

    def process(self):
        arr = np.arange(6, dtype=np.float32).reshape(2, 3)
        src = goofi.Data(
            arr,
            {"sfreq": 250.0, "channels": {"dim0": ["a", "b"], "dim1": [1.0, 2.0, 3.0]}},
        )
        rule = self.params.axes.rule
        if rule == "drop_last":
            return arr.mean(axis=-1), src.drop_axis(-1)
        return arr.mean(axis=0), src.drop_axis(0)
