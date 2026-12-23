"""Silero VAD v6'nın (MIT, github.com/snakers4/silero-vad) 16 kHz ağırlıklarını arayüzün okuduğu dosyaya çevirir.

    python -I scripts/konusma_modeli.py <silero_vad_16k.safetensors> ui/vendor/silero-vad.bin

Girdi, PyPI'daki silero-vad 6.3 paketinin içindedir (silero_vad/data). Çıktı: ağırlıklar art arda, 16 bit kayan nokta. Sırası
ui/js/vad.js içindeki `parts` ile aynıdır. Evrişim ağırlıkları [çıkış][zaman][giriş] sırasına çevrilir. Fourier tabanı
dosyaya yazılmaz (hesaplanır); burada yalnızca beklenen formülle aynı olduğu denetlenir.
"""
import hashlib
import json
import struct
import sys

import numpy as np

SHA256 = "64cf7fecff23d5f1c4053940a94290b21959efae78b32b6e535f69758591797d"
ORDER = [
    "conv1.weight", "conv1.bias", "conv2.weight", "conv2.bias", "conv3.weight", "conv3.bias", "conv4.weight", "conv4.bias",
    "lstm_cell.weight_ih", "lstm_cell.weight_hh", "lstm_cell.bias_ih", "final_conv.weight", "final_conv.bias",
]


def main(src, dst):
    raw = open(src, "rb").read()
    got = hashlib.sha256(raw).hexdigest()
    if got != SHA256:
        sys.exit(f"Beklenmeyen dosya: {got}")
    n = struct.unpack("<Q", raw[:8])[0]
    head = json.loads(raw[8 : 8 + n])
    t = {}
    for name, h in head.items():
        if name != "__metadata__":
            a, b = h["data_offsets"]
            t[name] = np.frombuffer(raw[8 + n + a : 8 + n + b], "<f4").reshape(h["shape"])
    k = np.arange(256)
    window = 0.5 - 0.5 * np.cos(2 * np.pi * k / 256)
    angle = 2 * np.pi * np.arange(129)[:, None] * k / 256
    basis = np.concatenate([np.cos(angle), -np.sin(angle)]) * window
    assert np.abs(basis - t["stft_conv.weight"][:, 0]).max() < 1e-4, "Fourier tabanı farklı"
    t["lstm_cell.bias_ih"] = t["lstm_cell.bias_ih"] + t["lstm_cell.bias_hh"]  # ikisi hep birlikte toplanır
    out = b""
    for name in ORDER:
        w = t[name]
        if w.ndim == 3:
            w = w.transpose(0, 2, 1)
        assert np.abs(w).max() < 65504
        out += w.astype("<f2").tobytes()
    open(dst, "wb").write(out)
    print(f"{dst}: {len(out)} bayt, {hashlib.sha256(out).hexdigest()}")


if __name__ == "__main__":
    main(*sys.argv[1:])
