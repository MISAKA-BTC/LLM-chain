#!/usr/bin/env python3
"""Compare retained CPU replay KV tiles against a worker Original and a resealed, altered fixture."""
import argparse
import hashlib
import json
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

import qf1_reference as ref


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runtime", type=Path)
    parser.add_argument("worker_result", type=Path)
    parser.add_argument("cpu_result", type=Path)
    args = parser.parse_args()
    worker, cpu = (json.loads(p.read_text()) for p in (args.worker_result, args.cpu_result))
    trace = worker["trace"]
    if (worker["input_positions"], worker["decode_limit"], len(worker["output_ids"])) != (4, 2, 2):
        raise ValueError("this regression requires four input tokens and two decisions")
    if cpu["committed_gpu_kernels"] != 0 or cpu["trace"]["roots"] != trace["roots"] or cpu["trace"]["ticket"] != trace["ticket"]:
        raise ValueError("independent CPU replay differs from Original")
    source = Path(cpu["trace"]["retained_generation"])
    target = Path(trace["retained_generation"])
    if source.samefile(target):
        raise ValueError("expected separate CPU and worker generations")
    # Check the complete canonical record stream before sampling the local inspection API.
    checksums = []
    for generation in (source, target):
        with (generation / "records").open("rb") as records:
            checksums.append(hashlib.file_digest(records, "sha256").hexdigest())
    if checksums[0] != checksums[1]:
        raise ValueError("independent CPU TRACE record stream differs")
    coords = [(0, 0, "key", 0), (0, 0, "value", 15), (2, 17, "key", 7),
              (3, 35, "value", 0), (4, 0, "value", 7), (4, 35, "key", 15)]
    opposite = [(p, l, "value" if k == "key" else "key", t) for p, l, k, t in coords]
    wanted = set(coords + opposite)
    values = {}
    kv_records = 0
    with (source / "records").open("rb") as f:
        for index in range(trace["trace_count"]):
            kind, size = struct.unpack("<BI", f.read(5))
            data = f.read(size)
            if kind == 0:
                context = data[:64].hex()
            if kind != 1:
                continue
            pos, stage, layer, node, first, lanes, dtype = struct.unpack("<IBHIIHB", data[:18])
            # Fixed-scale graph: clipped V projection and flattened rotary K.
            if stage != 1 or node not in (50, 136):
                continue
            kv_records += 1
            coord = (pos, layer, "key" if node == 136 else "value", first // 64)
            if coord in wanted:
                assert coord not in values and (lanes, dtype, first % 64) == (64, 1, 0)
                values[coord] = index, data[18:]
    assert kv_records == 5 * 36 * 2 * 16
    count = trace["trace_count"]
    roots = list(map(bytes.fromhex, trace["roots"]))
    attempt = bytes.fromhex(trace["attempt"])
    key = [target, attempt.hex(), count, roots[3].hex(), bytes(trace["ticket"]).hex()]
    with tempfile.TemporaryDirectory() as temp:
        tile = Path(temp) / "tile"

        def check(identity, coord, data):
            tile.write_bytes(data)
            cmd = [args.runtime, "check-kv-tile", *identity, context, 2, *coord, tile]
            return json.loads(subprocess.check_output(list(map(str, cmd))))["tile_matches"]

        for coord, other in zip(coords, opposite):
            _, data = values[coord]
            assert check(key, coord, data)
            assert not check(key, coord, data[:-1] + bytes([data[-1] ^ 1]))
            assert not check(key, coord, values[other][1])

        coord = coords[-1]
        leaf, data = values[coord]
        copy = Path(temp) / "altered"
        shutil.copytree(target, copy)
        with (copy / "offsets").open("rb") as f:
            f.seek(leaf * 8)
            offset, = struct.unpack("<Q", f.read(8))
        with (copy / "records").open("r+b") as f:
            f.seek(offset)
            record = bytearray(f.read(151))
            assert record[23:] == data
            record[-1] ^= 1
            f.seek(offset)
            f.write(record)
        idx = leaf
        digest = ref.real_leaf(attempt, 4, count, leaf, bytes(record))
        depth = (count - 1).bit_length()
        for h in range(depth + 1):
            with (copy / f"level-{h}").open("r+b") as f:
                f.seek(idx * 64)
                f.write(digest)
                if h < depth:
                    f.seek((idx ^ 1) * 64)
                    sibling = f.read(64)
                    children = (sibling, digest) if idx % 2 else (digest, sibling)
                    idx //= 2
                    digest = ref.parent(attempt, 4, count, h + 1, idx, *children)
        ticket = ref.ticket(attempt, [4, 2, 1, count], roots[:3] + [digest])
        with (copy / "manifest").open("r+b") as f:
            f.seek(264)
            f.write(digest + ticket)
        altered = [copy, attempt.hex(), count, digest.hex(), ticket.hex()]
        assert check(altered, coord, record[23:])
        assert not check(altered, coord, data)
    print(json.dumps(dict(cpu_root=roots[3].hex(), records_sha256=checksums[0],
                          identical_kv_records=kv_records, coordinates=coords, resealed_root=digest.hex(),
                          altered_leaf=leaf, altered_coordinate=coord, cpu_matches_resealed=False,
                          changed_bit_rejections=len(coords), swapped_history_rejections=len(coords)), indent=2))


if __name__ == "__main__":
    main()
