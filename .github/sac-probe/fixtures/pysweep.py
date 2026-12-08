"""The native files of this interpreter's packages under the policy: each one loaded by the
Windows loader, then each package of goofi's bundles used once. The answer is the same text on
every run of one tree: counts, each refusal by its Windows error, each use that failed."""
import ctypes
import importlib.util
import os
import subprocess
import sys
import sysconfig

SITE = sysconfig.get_paths()["purelib"]
BLOCKED = 4551  # ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION
DONT_RESOLVE = 0x1  # an EXE is mapped as an image and not run

# One line of Python for each package the bundles name: its native code runs once.
USES = [
    ("numpy", "import numpy as n; assert n.linalg.inv(n.eye(3)).trace() == 3"),
    ("scipy", "import scipy.signal, scipy.linalg, scipy.fft, scipy.special, scipy.optimize, scipy.sparse.linalg, scipy.spatial, scipy.interpolate, scipy.stats, scipy.ndimage; assert scipy.signal.butter(2, 0.5)[0].size == 3"),
    ("mne", "import mne, numpy as n; assert mne.filter.filter_data(n.zeros((1, 2000)), 250.0, 1.0, 40.0, verbose=False).shape == (1, 2000)"),
    ("networkx", "import networkx; assert networkx.path_graph(3).number_of_edges() == 2"),
    ("pywt", "import pywt; assert len(pywt.dwt([1.0, 2.0, 3.0, 4.0], 'db1')) == 2"),
    ("antropy", "import antropy, numpy as n; assert antropy.perm_entropy(n.arange(100.0)) >= 0"),
    ("sklearn", "import numpy as n; from sklearn.decomposition import PCA; assert PCA(1).fit_transform(n.eye(3)).shape == (3, 1)"),
    ("PIL", "from PIL import Image; assert Image.new('RGB', (2, 2)).resize((4, 4)).size == (4, 4)"),
    ("torch", "import torch; assert torch.ones(2, 2).sum().item() == 4"),
    ("torchvision", "import torch, torchvision; assert torchvision.ops.nms(torch.tensor([[0.0, 0.0, 1.0, 1.0]]), torch.tensor([1.0]), 0.5).tolist() == [0]"),
    ("timm", "import timm; assert timm.create_model('resnet10t', pretrained=False) is not None"),
    ("tokenizers", "import tokenizers; assert tokenizers.Tokenizer(tokenizers.models.BPE()) is not None"),
    ("safetensors", "import torch, safetensors.torch; assert len(safetensors.torch.save({'a': torch.zeros(2)})) > 0"),
    ("transformers", "from transformers import BertConfig, BertModel; assert BertModel(BertConfig(hidden_size=8, num_hidden_layers=1, num_attention_heads=1, intermediate_size=8)) is not None"),
    ("diffusers", "from diffusers import DDPMScheduler; assert DDPMScheduler().config.num_train_timesteps == 1000"),
    ("peft", "import peft; assert peft.LoraConfig(r=2).r == 2"),
    ("onnxruntime", "import onnxruntime; assert 'CPUExecutionProvider' in onnxruntime.get_available_providers()"),
    ("cv2", "import cv2, numpy as n; assert cv2.DISOpticalFlow_create(0) is not None; assert cv2.GaussianBlur(n.zeros((8, 8), n.uint8), (3, 3), 0).shape == (8, 8); cv2.VideoCapture('none.mp4', cv2.CAP_FFMPEG)"),
    ("mediapipe", "import mediapipe; assert mediapipe.__version__"),
    ("av", "import av; assert len(av.codecs_available) > 0"),
    ("aiortc", "import aiortc; assert aiortc.RTCPeerConnection is not None"),
    ("cyndilib", "from cyndilib.finder import Finder; assert Finder() is not None"),
    ("pylsl", "import pylsl; assert pylsl.library_version() > 0"),
    ("rtmidi", "import rtmidi; assert len(rtmidi.get_compiled_api()) > 0"),
    ("mido", "import mido; assert mido.Message('note_on').type == 'note_on'"),
    ("pythonosc", "from pythonosc import osc_message_builder; assert osc_message_builder.OscMessageBuilder('/a').build().address == '/a'"),
    ("websockets", "import websockets; assert websockets.__version__"),
    ("pydantic_core", "import pydantic_core; assert pydantic_core.to_json({'a': 1}) == b'{\"a\":1}'"),
    ("pydantic_ai", "import pydantic_ai; assert pydantic_ai.Agent is not None"),
    ("elevenlabs", "import elevenlabs; assert elevenlabs.ElevenLabs is not None"),
    ("huggingface_hub", "import huggingface_hub; assert huggingface_hub.__version__"),
    ("hf_xet", "import hf_xet; assert hf_xet is not None"),
    ("grpc", "import grpc; assert grpc.insecure_channel('localhost:1') is not None"),
    ("cryptography", "from cryptography.hazmat.primitives import hashes; d = hashes.Hash(hashes.SHA256()); d.update(b'a'); assert len(d.finalize()) == 32"),
    ("sounddevice", "import sounddevice; assert sounddevice.get_portaudio_version()[0] > 0"),
    ("psutil", "import psutil; assert psutil.cpu_count() > 0"),
]


def native_files():
    found = []
    for root, _, files in os.walk(SITE):
        for name in files:
            if name.lower().endswith((".pyd", ".dll", ".exe")):
                found.append(os.path.join(root, name))
    return sorted(found)


def group_of(path):
    return os.path.relpath(path, SITE).split(os.sep)[0]


def mapped(path):
    """One file mapped as an image, alone and not run: 0, or the Windows error."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.LoadLibraryExW.restype = ctypes.c_void_p
    kernel.LoadLibraryExW.argtypes = [ctypes.c_wchar_p, ctypes.c_void_p, ctypes.c_uint32]
    return 0 if kernel.LoadLibraryExW(path, None, DONT_RESOLVE) else ctypes.get_last_error()


def load(path):
    """One file through the Windows loader: 0, or the Windows error."""
    if path.lower().endswith(".exe"):
        return mapped(path)
    try:
        ctypes.WinDLL(path)
    except OSError as error:
        return error.winerror or -1
    return 0


def load_group():
    """Child: the files named on standard input, after the directories their libraries are in."""
    for line in sys.stdin.read().splitlines():
        kind, _, path = line.partition("\t")
        if kind == "D":
            os.add_dll_directory(path)
        else:
            print(f"{load(path)}\t{os.path.relpath(path, SITE)}", flush=True)
    # A module loaded raw, with no interpreter behind it, can fault when the process unloads it:
    # end without the unload.
    kernel = ctypes.WinDLL("kernel32")
    kernel.GetCurrentProcess.restype = ctypes.c_void_p
    kernel.TerminateProcess.argtypes = [ctypes.c_void_p, ctypes.c_uint]
    kernel.TerminateProcess(kernel.GetCurrentProcess(), 0)


def use_all():
    """Child: each package used once; one line for each."""
    for name, code in USES:
        if importlib.util.find_spec(name) is None:
            print(f"use {name}: not installed", flush=True)
            continue
        try:
            exec(code, {})
            print(f"use {name}: ok", flush=True)
        except BaseException as error:  # a refused library is an ImportError; report any end
            text = " ".join(str(error).split())[:160]
            print(f"use {name}: {type(error).__name__}: {text}", flush=True)


def child(argument, limit, text=""):
    try:
        done = subprocess.run([sys.executable, __file__, argument], input=text, capture_output=True, text=True, timeout=limit)
        return done.returncode, done.stdout
    except subprocess.TimeoutExpired as late:
        return "no end", late.stdout.decode(errors="replace") if isinstance(late.stdout, bytes) else (late.stdout or "")


def main(controls):
    # Files that the policy must refuse, loaded the same way: the proof that a refusal shows.
    for path in controls:
        print(f"control {os.path.basename(path)}: error {load(path)}")
    files = native_files()
    groups = sorted({group_of(f) for f in files})
    folders = sorted({os.path.dirname(f) for f in files if not f.lower().endswith(".exe")})
    loaded, refused, ended = 0, [], []
    for group in groups:
        asked = [f"D\t{d}" for d in folders] + [f"F\t{f}" for f in files if group_of(f) == group]
        code, text = child("--load", 300, "\n".join(asked))
        if code != 0:
            ended.append(f"{group} (exit {code})")
        for line in text.splitlines():
            number, _, path = line.partition("\t")
            if number == "0":
                loaded += 1
            elif path:
                refused.append((int(number), path))
    answered = loaded + len(refused)
    by_code = {}
    for number, _ in refused:
        by_code[number] = by_code.get(number, 0) + 1
    print(f"native files: {len(files)} in {len(groups)} packages; loaded {loaded}; refused {len(refused)} {dict(sorted(by_code.items()))}; no answer {len(files) - answered}")
    blocked = [path for number, path in refused if number == BLOCKED]
    print(f"refused by the policy (error {BLOCKED}): {len(blocked)}")
    for number, path in refused:
        if number != BLOCKED:
            print(f"  not loaded, error {number}: {path}")
    for path in blocked[:12]:
        print(f"  policy: {path}")
    for group in ended:
        print(f"  loader child ended early: {group}")
    code, text = child("--use", 900)
    lines = text.splitlines()
    good = [line for line in lines if line.endswith(": ok")]
    print(f"packages used: {len(good)} ok of {len(lines)} (child exit {code})")
    for line in lines:
        if not line.endswith(": ok"):
            print(f"  {line}")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--load"]:
        load_group()
    elif sys.argv[1:2] == ["--raw"]:
        # Each named file by itself: what the policy says of that file, whatever it needs.
        for path in sys.argv[2:]:
            print(f"mapped alone, error {mapped(path)}: {os.path.basename(path)}")
    elif sys.argv[1:2] == ["--use"]:
        use_all()
    else:
        main(sys.argv[2:] if sys.argv[1:2] == ["--control"] else [])
