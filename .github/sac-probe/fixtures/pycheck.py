"""The Python tier in small: the interpreter's own native modules, and packages with native code."""
import ctypes

import numpy

print("ctypes", ctypes.sizeof(ctypes.c_void_p), "numpy", numpy.__version__, float(numpy.linalg.det(numpy.eye(3))))
try:
    import scipy
except ModuleNotFoundError:
    print("scipy is not installed")
else:
    import scipy.linalg

    print("scipy", scipy.__version__, float(scipy.linalg.det(numpy.eye(3))))
