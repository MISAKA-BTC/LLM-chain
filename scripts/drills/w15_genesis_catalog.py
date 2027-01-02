"""Build the unsigned genesisModels array from four additional pinned disclosures.

Input is a JSON array of {sourceModel, decoder, binding, [verification], [fundingSompi]}.
decoder is the pinned --describe-decoder output with --attempt-frame, binding the
unsigned tir-container-binding, verification the strict A16 --genesis-opening receipt.
Each file pin is {path, sha256}. Output is never authority to launch or spend.
"""
import argparse
from hashlib import blake2b, sha256
import json
from pathlib import Path
import struct
import sys

from devnet_verification import unique
import mac_paid_devnet_genesis as base
import paid_genesis_models as models
from protected_claim_observation import hash64, require


def opening(decoder, binding):
    """Agree with the native frame and class identities before writing any files."""
    wire = bytes.fromhex(decoder["hex64_program_disclosure_hex"])
    root = bytes.fromhex(hash64(decoder["inventory_root"]))
    tokenizer = bytes.fromhex(hash64(decoder["tokenizer_id"]))
    descriptor = bytes.fromhex(hash64(decoder["digest"]))
    require(len(binding) > 202 and binding[:2] == b"\x01\x00" and len(wire) >= 8, "missing unsigned binding or HEX64")
    model, container = binding[2:66], binding[66:130]
    layout_len, base_len = struct.unpack_from("<II", wire)
    layout = wire[8:8+layout_len]
    spec = wire[8+layout_len:8+layout_len+base_len]
    frame = wire[8+layout_len+base_len:]
    require(len(spec) == base_len and len(frame) > 64 and frame.hex() == decoder["canonical_hex"]
            and blake2b(frame, key=b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").digest() == descriptor
            and blake2b(spec, key=b"MISAKA/PALW/TIR/local-decoder-final-carry/v1").digest() == frame[:64],
            "decoder frame or base digest differs")
    pair = base.class_opening(binding, wire, root, tokenizer)
    program = pair[70:-64-layout_len]
    require(blake2b(program).digest() == spec[:64] and spec[64:128] == root and spec[132:196] == tokenizer,
            "decoder program, inventory or tokenizer differs")
    graph = blake2b(program, key=b"misaka-palw/tir/graph-ir-root/v1").digest()
    shape = blake2b(layout, key=b"misaka-palw/tir/layout/v1").digest()
    require(blake2b(b"\x01\x00" + graph + shape + root + tokenizer,
                    key=b"misaka-palw/tir/class-id/v1").digest() == model, "different bound class")
    return model + descriptor + container + models._field(wire) + models._field(pair)


def assemble(rows, directory):
    require(type(rows) is list and len(rows) == 4, "expected four additional W15 models")
    sources = models._sources()
    primary = models._first()[:64].hex()
    require(all(type(row) is dict for row in rows) and
            {hash64(row["sourceModel"]) for row in rows} == set(sources) - {primary}, "wrong source roster")
    pending = []
    for row in rows:
        source = sources[row["sourceModel"]]
        expected = {"sourceModel", "decoder", "binding"} | ({"verification"} if source["convert"] else set())
        require(set(row) - {"fundingSompi"} == expected, "wrong catalog fields")
        item = dict(row)
        decoder = json.loads(models._pinned(item.pop("decoder")), object_pairs_hook=unique)
        raw = opening(decoder, models._pinned(item["binding"]))
        pending.append((raw, item))
    # The source order is not the class order after the A16 conversions.
    directory = directory.resolve()
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    result = []
    for raw, item in sorted(pending, key=lambda pair: pair[0][:64]):
        digest = sha256(raw).hexdigest()
        path = directory / (digest + ".borsh")
        require(not path.is_symlink() and base.install(path, raw) == raw, "different saved opening")
        result.append(dict(item, opening=dict(path=str(path), sha256=digest)))
    first = base.smollm2_opening()
    base.check_smollm2_opening(first)
    models.encode(result, first)  # exact same constraints and pins as the Genesis builder
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inventory", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    try:
        with args.inventory.open("rb") as stream:
            data = stream.read(models.LIMIT + 1)
        require(len(data) <= models.LIMIT, "oversized catalog")
        print(json.dumps(assemble(json.loads(data, object_pairs_hook=unique), args.directory), indent=2))
    except (OSError, TypeError, KeyError, ValueError, struct.error) as error:
        sys.exit(f"W15 catalog rejected: {error}")
