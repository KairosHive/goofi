import time

import goofi
import numpy as np


class TextureTick(goofi.GraphicsNode):
    """The picture on its input, times a gain; the graphics tick calls it."""

    INPUTS = {'image': goofi.InputSlot(goofi.DataType.TEXTURE)}
    OUTPUTS = {'out': goofi.DataType.TEXTURE}
    PARAMS = {'look': {'gain': goofi.NumParam(1.0, 0.0, 4.0), 'fail': goofi.BoolParam(False), 'unready': goofi.BoolParam(False)}}

    def setup(self):
        if self.params.look.unready:
            raise RuntimeError('not ready')

    def process(self, image):
        if self.params.look.fail:
            raise RuntimeError(f'asked to fail at {time.monotonic_ns()}')
        if image is None:
            return None
        gain = self.params.look.gain
        return goofi.Texture(image.data.numpy() * np.array([gain, gain, gain, 1.0], dtype=np.float32))
