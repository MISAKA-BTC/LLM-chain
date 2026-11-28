#!/usr/bin/env python3
"""Compare QF1 native answers with a streamed FP32 Qwen3 and a residual-clamped control."""
import argparse
import hashlib
import io
import json
import struct
import sys
from pathlib import Path

import numpy as np
import torch
import transformers
from tokenizers import Tokenizer
from transformers import DynamicCache, Qwen3Config
from transformers.models.qwen3.modeling_qwen3 import Qwen3DecoderLayer, Qwen3RMSNorm, Qwen3RotaryEmbedding

from measure_decoder_quality import normalized

ROOT = Path(__file__).resolve().parents[5]
EVIDENCE = ROOT / "docs/evidence/palw"
CLASS = EVIDENCE / "mas1-qf1-native-2026-11-21"
QUALITY = EVIDENCE / "pgm1-common-runtime"
sys.path.insert(0, str(CLASS))
from check_class import check, exact, field, integer, program_declarations

MAXIMUM = 32767 / 32768
MINIMUM = -MAXIMUM
RATIOS = {"model.embed_tokens.weight": 32768, "lm_head.weight": 4,
          "self_attn.q_proj.weight": 1, "self_attn.k_proj.weight": 1, "self_attn.v_proj.weight": 1,
          "self_attn.o_proj.weight": 32, "mlp.down_proj.weight": 32, "mlp.up_proj.weight": 1,
          "mlp.gate_proj.weight": 16384}


class Weights:
    def __init__(self, path, device):
        self.device = device
        self.mapping = np.memmap(path, mode="c", dtype="u1")
        self.arrays = {}
        with path.open("rb") as stream:
            exact(stream, 10)
            header = io.BytesIO(field(stream))
        integer(header, 2)
        params = program_declarations(field(header))
        field(header)
        exact(header, 64)
        for _ in range(integer(header, 4)):
            name, width, shape, _ = params[integer(header, 2)]
            layer = integer(header, 2) if integer(header, 1) else None
            offset, _ = struct.unpack("<QQ", exact(header, 16))
            self.arrays[layer, name.decode()] = np.ndarray(shape, f"<i{width}", self.mapping, offset)

    def tensor(self, layer, name, rows=slice(None)):
        array = self.arrays[layer, name][rows]
        value = torch.from_numpy(array).to(device=self.device, dtype=torch.float32)
        if name not in RATIOS:
            if not name.endswith("norm.weight"):
                raise ValueError(name)
            return value * (2 ** -20)
        multiplier = self.arrays[layer, name + ".multiplier"][rows]
        shift = self.arrays[layer, name + ".shift"][rows].astype(np.int32)
        scale = np.ldexp(multiplier.astype(np.float64), -shift) / RATIOS[name]
        return value * torch.as_tensor(scale.astype(np.float32), device=self.device).unsqueeze(-1)


@torch.inference_mode()
def run(model, tokenizer, device):
    def file_stamp():
        stat = model.stat()
        return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns
    stamp = file_stamp()
    identity = json.loads((CLASS / "class-check.json").read_bytes())
    if check(model) != identity:
        raise ValueError("QF1 artifact identity mismatch")
    raw = tokenizer.read_bytes()
    digest = hashlib.blake2b(struct.pack("<Q", len(raw)) + raw, key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").hexdigest()
    if digest != identity["tokenizer"]:
        raise ValueError("tokenizer mismatch")
    tok = Tokenizer.from_str(raw.decode())
    suite_raw = (QUALITY / "quality-suite.json").read_bytes()
    suite = json.loads(suite_raw)
    allowed = {c["id"]: set(map(normalized, c["accepted"])) for c in suite["models"][0]["cases"]}
    cases = []
    input_reports = {}
    for filename in ("quality-qf1.json", "quality-qf1-control.json"):
        report_bytes = (QUALITY / filename).read_bytes()
        input_reports[filename] = hashlib.sha256(report_bytes).hexdigest()
        data = json.loads(report_bytes)
        if (any(data[k] != identity[k] for k in ("class_id", "tokenizer", "artifact_root")) or
                data["suite_sha256"] != hashlib.sha256(suite_raw).hexdigest() or
                data["generation_limit"] != suite["max_new_tokens"]):
            raise ValueError("quality evidence mismatch")
        cases.extend(dict(c, digits=data["challenge_digits"]) for c in data["cases"])
    weights = Weights(model, device)
    cfg = Qwen3Config(hidden_size=4096, intermediate_size=12288, num_hidden_layers=36,
                      num_attention_heads=32, num_key_value_heads=8, head_dim=128, vocab_size=151936,
                      rope_theta=1e6, rms_norm_eps=1e-6, attention_bias=False, tie_word_embeddings=False)
    cfg._attn_implementation = "eager"
    rope = Qwen3RotaryEmbedding(cfg, device=device)
    norm = Qwen3RMSNorm(4096, eps=cfg.rms_norm_eps)
    norm.load_state_dict({"weight": weights.tensor(None, "model.norm.weight")}, assign=True)
    cache = DynamicCache(config=cfg)
    count = len(cases)
    prompts = [c["input_ids"] for c in cases] * 2
    width = max(map(len, prompts))
    ids = np.array([[0] * (width - len(p)) + p for p in prompts])
    positions = torch.arange(width, device=device)[None, :] - torch.tensor([width-len(p) for p in prompts], device=device)[:, None]
    valid = positions >= 0
    positions = positions.clamp_min(0)
    answers = [[] for _ in prompts]
    peaks = []
    for step in range(suite["max_new_tokens"]):
        hidden = weights.tensor(None, "model.embed_tokens.weight", ids)
        angles = rope(hidden, positions)
        n, k = ids.shape[1], valid.shape[1]
        causal = torch.arange(k, device=device)[None, :] <= torch.arange(k-n, k, device=device)[:, None]
        mask = torch.zeros((len(prompts), 1, n, k), device=device).masked_fill_(
            ~(valid[:, None, None, :] & causal), torch.finfo(torch.float32).min)
        for index in range(cfg.num_hidden_layers):
            with torch.device("meta"):
                layer = Qwen3DecoderLayer(cfg, index)
            layer.load_state_dict({name: weights.tensor(index, name) for name in layer.state_dict()}, assign=True)
            hidden = layer.eval()(hidden, attention_mask=mask, past_key_values=cache,
                                  use_cache=True, position_embeddings=angles)
            del layer
            if step == 0:
                active = hidden[:count][valid[:count]]
                peaks.append({"layer": index, "peak_abs": active.abs().max().item(),
                              "outside_i16_q15": ((active < MINIMUM) | (active > MAXIMUM)).sum().item(),
                              "elements": active.numel()})
                del active
            hidden[count:].clamp_(MINIMUM, MAXIMUM)
        last = norm(hidden[:, -1])
        logits = torch.cat([last @ weights.tensor(None, "lm_head.weight", slice(i, i+1024)).T
                            for i in range(0, cfg.vocab_size, 1024)], dim=-1)
        if not torch.isfinite(logits).all().item():
            raise ValueError("nonfinite output")
        ids = logits.argmax(-1).cpu().numpy()[:, None]
        for output, token in zip(answers, ids[:, 0]):
            if not output or output[-1] not in (151643, 151645):
                output.append(int(token))
        if all(a[-1] in (151643, 151645) for a in answers):
            break
        positions = positions[:, -1:] + 1
        valid = torch.cat((valid, torch.ones_like(valid[:, :1])), dim=1)
        print(f"decision {step+1} complete", file=sys.stderr, flush=True)
    rows = []
    for i, case in enumerate(cases):
        row = {key: case[key] for key in ("case", "variant", "digits", "attempt")}
        for key, output in (("native", case["output_ids"]), ("fp32", answers[i]), ("block_clamp", answers[i+count])):
            answer = tok.decode(output)
            row[key] = dict(ids=output, text=answer, accepted=normalized(answer) in allowed[case["case"]])
        rows.append(row)
    if stamp != file_stamp():
        raise ValueError("model file changed during comparison")
    return dict(scope="Greedy HF eager Qwen3 with reconstructed PALWTIR row scales, FP32 activations, and an arm clamping only completed block outputs to QF1 symmetric Q15 rails. Native results from the recorded integer producer.",
                class_id=identity["class_id"], artifact_root=identity["artifact_root"], tokenizer=digest,
                suite_sha256=hashlib.sha256(suite_raw).hexdigest(), torch=torch.__version__,
                transformers=transformers.__version__, device=device, input_reports=input_reports, block_clamp_bounds=[MINIMUM, MAXIMUM], prefill_unclamped=peaks, cases=rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", type=Path)
    parser.add_argument("tokenizer", type=Path)
    parser.add_argument("--device", choices=("cpu", "mps"), default="cpu")
    args = parser.parse_args()
    torch.set_num_threads(3)
    print(json.dumps(run(args.model, args.tokenizer, args.device), ensure_ascii=False, indent=2))
