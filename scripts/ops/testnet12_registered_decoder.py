"""Offline check of the recorded 31711 TIR rows and local 135M HEX64 replay.

The two collection decoders target only this recorded state layout. The checks
are for model identity and reproducibility, and cannot issue a BFT decision.
"""
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path
import struct
import sys

from testnet12_parent46 import keyed, sized
from testnet12_registration_routes import replay
from testnet12_registrant_observation import REFERENCE, digest, require


def collection(state, tag, entries):
    label = tag+b"/v1"
    keys = [k for k, _ in entries]
    require(keys == sorted(set(keys)) and state.count(label) == 1, "unordered or ambiguous collection")
    raw = sized(tag) + len(keys).to_bytes(8, "little") + b"".join(sized(k)+sized(v) for k, v in entries)
    root = keyed(b"misaka-palw/state-v2/collection/v1", raw)
    require(root == state.partition(label)[2][:64], "different collection root")
    return root.hex()


def tir(data, state, ids):
    marker = struct.pack("<I", 3)+ids[0]+b"\x01\x00"+ids[0]
    require(len(ids) == 3 and data.count(marker) == 1, "unexpected TIR inventory")
    offset = data.index(marker)+4
    entries, models = [], {}
    for key in ids:
        require(data[offset:offset+64] == key, "unexpected class")
        at = offset+64
        require(data[at:at+66] == b"\x01\x00"+key, "different TIR job facts")
        size, cuts = struct.unpack_from("<II", data, at+336)
        end = at+344+3*cuts
        require(0 < size <= 88000 and end+4+size <= len(data)
                and struct.unpack_from("<I", data, end)[0] == size, "invalid program extent")
        offset = end+4+size
        program = data[end+4:offset]
        require(keyed(b"misaka-palw/tir/graph-ir-root/v1", program) == data[at+76:at+140], "program changed")
        entries.append((key, data[at:end]+bytes(4)))
        models[key] = (data[at:end], program)
    return models, collection(state, b"tir_classes", entries)


def staged(data, state, model, binding, leaves):
    # Tail F8. This sample has 83 rendering contracts without prefix custody
    # and one TirContainer. Any change requires a new inspection of the layout.
    marker = b"\xf8"+struct.pack("<I", 84)
    prefix = marker + bytes.fromhex("0000332af4")
    require(data.count(prefix) == 1, "unexpected staged court framing")
    offset, entries = data.index(prefix)+len(marker), []
    for _ in range(83):
        seats, = struct.unpack_from("<I", data, offset+278)
        end = offset+283+68*seats
        require(seats <= 2 and end <= len(data) and data[offset] == data[offset+65] == data[end-1] == 0,
                "unexpected staged claim")
        entries.append((data[offset:offset+65], data[offset+65:end]))
        offset = end
    key, value = data[offset:offset+65], data[offset+65:offset+212]
    require(key == b"\x0b"+model and value[0] == 17 and value[1:65].hex() == binding["containerRoot"]
            and struct.unpack_from("<HQQ", value, 129) == (0, leaves, binding["boundDaa"]), "different binding")
    entries.append((key, value))
    return collection(state, b"staged_public_courts", entries)


def decoder(spec, model, record, program, inventory):
    wire = bytes.fromhex(spec["hex64_program_disclosure_hex"])
    a, b = struct.unpack_from("<II", wire)
    layout, base, frame = wire[8:8+a], wire[8+a:8+a+b], wire[8+a+b:]
    require((a, b, len(frame)) == (98, 214, 144), "unexpected disclosure shape")
    require(record[140:204] == keyed(b"misaka-palw/tir/layout/v1", layout) and
            keyed(b"misaka-palw/tir/class-id/v1", record[:2]+record[76:204]+inventory+record[204:268]) == model,
            "different class")
    require(blake2b(program).digest() == base[:64] and inventory == base[64:128]
            and record[204:268] == base[132:196] and struct.unpack_from("<II", record, 66) == (8192, 49152)
            and struct.unpack_from("<IBBHHII", base, 196) == (1, 0, 1, 29, 265, 7987, 576),
            "wrong decoder inputs or readout")
    leaves, = struct.unpack_from("<I", base, 128)
    digits = [*range(32, 42), *range(81, 87)]
    require(leaves == spec["inventory_leaves"] == 363591 and frame[64:] == struct.pack("<20I", 0, 16, *digits, 0, 0)
            and frame[:64] == keyed(b"MISAKA/PALW/TIR/local-decoder-final-carry/v1", base)
            and keyed(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1", frame).hex() == spec["digest"], "wrong frame")
    return digits, leaves, sha256(wire).hexdigest()


def verify(folder, views):
    def read(name):
        return json.loads((folder/name).read_bytes())
    with gzip.open(folder/"route.json.gz") as stream:
        samples = json.load(stream)
    route = replay(views, samples)
    state = bytes(samples[0]["proofs"]["classes"]["statePreimage"])
    data = (folder/"car0.bin").read_bytes()
    tag = sha256(data).hexdigest()
    for i in (0, 1, 3):
        r = read(f"car{i}.json")
        require((folder/f"car{i}.bin").read_bytes() == data and len(data) == r["bytes"] and r["sha256"] == tag
                and r["parent"] == route["parent"]["block"] and r["root"] == route["child"]["palwCommitment"],
                "unmatched selected carriage")
    snap = views[0]["result"]
    payer = snap["registrant"]
    key = bytes.fromhex(payer["model"])
    ids = [bytes.fromhex(r["model"]) for r in snap["models"] if r["hasTir"]]
    inv, = [bytes.fromhex(c["artifactRoot"]) for c in json.loads(REFERENCE.read_bytes())["classes"]
            if c["classId"] == payer["model"]]
    records, root = tir(data, state, ids)
    description = read("description.json")
    digits, leaves, wire = decoder(description, key, *records[key], inv)
    bound = staged(data, state, key, payer["binding"], leaves)
    runs = [read(f"{name}.json") for name in ("first", "retry")]
    row, = runs[0]["records"]
    trace = row["trace_positions"]
    require(row["attempt"] == "0123456789abcdef"*4 and row["job_input_ids"] == [33]
            and row["input_ids"] == digits*4+[33] and row["generated"] == [34]
            and [x["position"] for x in trace] == list(range(65))
            and all(len(bytes.fromhex(x["root"])) == 64 for x in trace)
            and all(r["decoder_spec"]["digest"] == description["digest"] for r in runs)
            and all(runs[0][k] == runs[1][k] for k in ("records", "readout", "decoder_spec")), "replay mismatch")
    readout = (folder/"first.i32").read_bytes()
    require(len(readout) == 576*4, "truncated readout")
    return dict(parent=route["parent"]["block"], child=route["child"]["block"], peers=3, model=key.hex(),
                carriageBytes=len(data), carriageSha256=tag, tirClassesRoot=root, stagedCourtsRoot=bound,
                container=payer["binding"], inventoryRoot=inv.hex(), inventoryLeaves=leaves,
                descriptor=description["digest"], disclosureSha256=wire, recordsSha256=digest([row]),
                positions=len(trace), readoutSha256=sha256(readout).hexdigest(), readoutBytes=len(readout),
                localReplayMatched=True, publicJob=False, bftApproval=False, enrollmentEligibilityProven=False)


if __name__ == "__main__":
    print(json.dumps(verify(Path(sys.argv[1]), json.loads(Path(sys.argv[2]).read_bytes())), indent=2))
