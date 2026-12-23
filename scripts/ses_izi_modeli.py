"""Ses izi ağının ağırlık dosyasını üretir (geliştirici aracı; FerIDE çalışırken kullanılmaz).

  python -I scripts/ses_izi_modeli.py b3-vb2+vox2+cnc2_v0-lm.pt crates/feride-voiceprint/model/ses-izi.bin
      Palabra.ai'nin ReDimNet2 ağırlıklarını (MIT; github.com/PalabraAI/redimnet2, v1.0.0) FerIDE'nin biçimine çevirir:
      toplu normalleştirmeler komşu katmanlara katılır, sayılar 16 bite indirilir.
  python -I scripts/ses_izi_modeli.py --deneme <redimnet2 kaynak klasörü> crates/feride-voiceprint/model
      Küçük, rastgele bir ağı ve PyTorch'un onunla verdiği sonucu yazar (net.rs denemesi).

Biçim: "FSP1", başlık uzunluğu (u32), JSON başlık, 16 bit kayan noktalı sayılar. Diziler satır satır; adları net.rs okur.
"""
import json
import math
import struct
import sys

import numpy as np
import torch

EXPECTED = {
    "block_1d_type": "conv+att", "block_2d_type": "basic_resnet", "compress_tconvs": True, "return_2d_output": True, "agg_gnorm": True,
    "global_context_att": True, "pooling_func": "ASTP", "fm_weigthing_type": "NC", "group_divisor": 1, "hop_length": 160, "spec_in_channels": 1,
}
STAGES = [((1, 1), 2, 4, [(3, 3)], 24), ((2, 1), 3, 3, [(3, 3)], 24), ((1, 2), 4, 2, [(3, 3)], 24), ((2, 1), 5, 1, [(3, 3)], 24),
          ((1, 2), 4, 1, [(3, 3)], 24), ((2, 1), 3, 1, [(3, 3)], 24)]
KERNELS = [7, 19, 31, 59]


def convert(cfg, sd):
    """PyTorch ağırlıklarından (başlık, {ad: dizi})."""
    for k, v in EXPECTED.items():
        assert cfg.get(k, v) == v, f"desteklenmeyen ayar: {k}={cfg[k]!r}"
    assert cfg.get("causal", "none") in ("none", False) and not cfg.get("emb_bn") and not cfg.get("dual_agg") and not cfg.get("use_freq_pos_enc")
    assert cfg.get("feat_type") in ("tf", "tf_mel") and cfg.get("spec_params", {}).get("norm_signal") and cfg["spec_params"].get("do_preemph", True)
    assert cfg.get("pad_right_samples") is None and cfg.get("before_pool_offset") is None
    sd = {k: v.double().numpy() for k, v in sd.items() if not k.startswith("spec.")}
    used, out = set(), {}

    def get(name):
        used.add(name)
        return sd[name]

    def norm(name, eps=1e-5):
        """Toplu normalleştirme: çarpan ve toplanan."""
        used.add(name + ".num_batches_tracked")
        scale = get(name + ".weight") / np.sqrt(get(name + ".running_var") + eps)
        return scale, get(name + ".bias") - get(name + ".running_mean") * scale

    def put(name, src, after=None):
        """Katmanın ağırlıkları; `after`: ardından gelen toplu normalleştirme."""
        w, b = get(src + ".weight"), get(src + ".bias")
        if after:
            s, m = after
            w, b = w * s.reshape(-1, *[1] * (w.ndim - 1)), b * s + m
        out[name + ".w"], out[name + ".b"] = w, b

    def mix(name, src):
        w = get(src)[0, :, :, 0]
        e = np.exp(w - w.max(0))
        out[name] = e / e.sum(0)

    c, f = cfg.get("C", 24), cfg.get("F", 72)
    put("stem", "backbone.stem.0")
    put("stem.ln", "backbone.stem.1")
    put("stem.gn", "backbone.stem_gnorm")
    stages = []
    for i, ((sf, st), blocks, exp, kernels, _) in enumerate(cfg.get("stages_setup") or STAGES):
        assert [tuple(k) for k in kernels] == [(3, 3)] and exp == int(exp)
        stages.append({"sf": sf, "st": st, "blocks": blocks, "exp": int(exp)})
        s, src = f"s{i}", f"backbone.stage{i}"
        mix(s + ".mix", src + ".0.w")
        put(s + ".down", src + ".2")
        at = 3
        for b in range(blocks):
            r, q = f"{s}.r{b}", f"{src}.{at}.conv_block"
            out[r + ".dw1"], out[r + ".dw2"] = get(q + ".conv1.weight"), get(q + ".conv2.weight")
            put(r + ".pw1", q + ".conv1pw")
            out[r + ".norm.w"], out[r + ".norm.b"] = norm(q + ".bn1")
            put(r + ".pw2", q + ".conv2pw", norm(q + ".bn2"))
            at += 1
        if exp != 1:
            put(s + ".project", f"{src}.{at}.0", norm(f"{src}.{at}.1", 1e-6))
            at += 1
        q = f"{src}.{at + 1}"  # to1d'den sonraki
        put(s + ".reduce", q + ".red_dim_conv.0")
        put(s + ".ln", q + ".red_dim_conv.1")
        for k in range(len(KERNELS)):
            put(f"{s}.c{k}.dw", f"{q}.tcm.{k}.dwconvs.0", norm(f"{q}.tcm.{k}.norm"))
            put(f"{s}.c{k}.pw", f"{q}.tcm.{k}.pwconv1")
        a = f"{q}.tcm.{len(KERNELS)}"
        for x, y in [("q", "attention.q_proj"), ("k", "attention.k_proj"), ("v", "attention.v_proj"), ("o", "attention.out_proj"), ("ln1", "layer_norm"),
                     ("ff1", "feed_forward.intermediate_dense"), ("ff2", "feed_forward.output_dense"), ("ln2", "final_layer_norm")]:
            put(f"{s}.{x}", f"{a}.{y}")
        put(s + ".expand", q + ".exp_dim_conv")
        put(s + ".gn", f"{src}.{at + 3}")  # büyütmeden sonraki
    mix("mix", "backbone.fin_wght1d.w")
    put("head", "backbone.head")
    w = get("pool.linear1.weight")
    d = w.shape[1] // 3
    out["att1.w"], out["att_all.w"], out["att1.b"] = w[:, :d], w[:, d:], get("pool.linear1.bias")
    put("att2", "pool.linear2")
    s, m = norm("bn")
    w = get("linear.weight")
    out["out.w"], out["out.b"] = w * s, w @ m + get("linear.bias")
    left = set(sd) - used
    assert not left, f"kullanılmayan ağırlıklar: {sorted(left)[:5]}"
    return {"c": c, "f": f, "kernels": KERNELS, "heads": 4, "stages": stages}, out


def write(path, head, tensors):
    at, index, data = 0, {}, []
    for name, x in tensors.items():
        h = np.ascontiguousarray(x).astype("<f2")
        assert np.isfinite(h).all(), f"{name} 16 bite sığmıyor"
        index[name] = [at, h.size]
        at += h.size
        data.append(h.tobytes())
    head = json.dumps({**head, "tensors": index}, separators=(",", ":")).encode()
    with open(path, "wb") as f:
        f.write(b"FSP1" + struct.pack("<I", len(head)) + head + b"".join(data))
    print(f"{path}: {at} sayı, {(at * 2 + len(head)) / 1e6:.2f} MB")


def test_audio(n=20000):
    """net.rs'deki denemeyle aynı yapay ses."""
    seed, noise = 1, np.empty(n)
    for i in range(n):
        seed = (seed * 1664525 + 1013904223) % 2**32
        noise[i] = (seed >> 16) / 32768 - 1
    t = np.arange(n) / 16000
    return 0.3 * np.sin(2 * math.pi * 180 * t) * (1 + np.sin(9 * t)) + 0.1 * np.sin(2 * math.pi * 1330 * t) + 0.02 * noise


def fixture(source, folder):
    sys.path.insert(0, source)
    from redimnet2.redimnet2 import ReDimNet2Wrap

    cfg = {**{k: v for k, v in EXPECTED.items()}, "C": 4, "F": 8, "causal": "none", "out_channels": 5, "feat_type": "tf", "embed_dim": 16, "emb_bn": False,
           "spec_params": {"do_preemph": True, "do_spec_aug": False, "norm_signal": True},
           "stages_setup": [((1, 1), 1, 2, [(3, 3)], 2), ((2, 1), 1, 1, [(3, 3)], 2), ((1, 2), 1, 3, [(3, 3)], 2), ((2, 2), 1, 1, [(3, 3)], 2)]}
    torch.manual_seed(7)
    net = ReDimNet2Wrap(**cfg).eval()
    with torch.no_grad():
        for name, p in net.state_dict().items():
            if name.endswith("running_mean"):
                p.normal_(0, 0.3)
            elif name.endswith("running_var"):
                p.uniform_(0.5, 2)
            elif name.endswith(".w"):
                p.normal_()
            elif not name.startswith("spec.") and p.ndim == 1 and p.is_floating_point():
                p.add_(torch.randn_like(p) * 0.2)
        x = net(torch.tensor(test_audio(), dtype=torch.float32)[None])[0].double()
    head, tensors = convert(cfg, net.state_dict())
    write(f"{folder}/deneme.bin", head, tensors)
    with open(f"{folder}/deneme.json", "w") as f:
        json.dump([round(v, 6) for v in (x / x.norm()).tolist()], f)


if __name__ == "__main__":
    if sys.argv[1] == "--deneme":
        fixture(*sys.argv[2:4])
    else:
        ckpt = torch.load(sys.argv[1], map_location="cpu", weights_only=True)
        write(sys.argv[2], *convert(ckpt["model_config"], ckpt["state_dict"]))
