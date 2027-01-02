"""W15 model openings. The native reader verifies the class ID and opens the decoder."""
from hashlib import sha256, sha3_512
import json
from pathlib import Path
import struct

from devnet_verification import unique
from protected_claim_observation import require, hash64

LEGACY_MAGIC = b"MSKPDW15"
MAGIC = b"MSKPDW16"
# Distinct manifest pin and Genesis for a five-model catalog with no paid binding.
BOUND_FLEET = 0x85
LIMIT = 1 << 20


def _field(data):
    require(0 < len(data) <= LIMIT, "empty or oversized genesis model field")
    return struct.pack("<I", len(data)) + data


def _first():
    evidence = Path(__file__).resolve().parents[2] / "docs/evidence/palw"
    item = json.loads((evidence / "testnet12-smollm2-1.7b-hex64-candidate.json").read_bytes())
    binding = (evidence / "testnet12-smollm2-initial-binding.borsh").read_bytes()
    require(sha256(binding).hexdigest() == "7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d"
            and binding[2:66].hex() == item["classId"], "different initial container")
    return bytes.fromhex(item["classId"] + item["descriptor"]) + binding[66:130] + _field(bytes.fromhex(item["programDisclosureHex"]))


def _sources():
    path = Path(__file__).resolve().parents[2]/"consensus/core/src/config/paid_devnet/w15-sources.json"
    rows = json.loads(path.read_bytes())
    result = {hash64(row["model"]): row for row in rows}
    require(len(result) == len(rows) == 5, "different W15 source catalog")
    return result


def _migration(source, receipt, new_id, root, tokenizer):
    expected = f'Qwen/Qwen2.5-1.5B/graph-v7@{source["context"]}'
    reg = receipt["a16_registration"]
    require(source["convert"] and receipt["network"] == "testnet-12" and receipt["row"] == expected
            and receipt["class_id"] == reg["class_id"] == source["model"] and receipt["verdict"] == "EQUAL"
            and receipt["artifact_root"] == reg["artifact_root"] == source["artifact"]
            and reg["tir_file_checked"] is True and reg.get("tokenizer_file_checked") is True
            and reg["tokenizer_commitment"] == tokenizer == source["tokenizer"]
            and receipt["genesisOpening"] == dict(model=new_id, artifact=root,tokenizer=tokenizer,maxContext=source["context"])
            and receipt["positions"] > 0 and receipt["first_mismatches"] == []
            and receipt["node_rows"] == receipt["node_rows_equal"] > 0
            and receipt["logit_rows"] == receipt["logit_rows_equal"] > 0,
            "different legacy model, context, tokenizer or conversion")
    file = receipt.get("tirSha256")
    require(type(file) is str and len(file) == 64 and file != "0"*64
            and all(c in "0123456789abcdef" for c in file), "missing verified TIR file identity")
    digest = hash64(reg["artifact_digest"])
    require(source.get("digest") == digest, "different original A16 artifact version")
    return digest


def _pinned(pin):
    require(type(pin) is dict and set(pin)=={"path","sha256"}, "expected immutable file pin")
    with Path(pin["path"]).open("rb") as f:
        raw = f.read(LIMIT+1)
    require(0<len(raw)<=LIMIT and sha256(raw).hexdigest()==pin["sha256"], "different model material")
    return raw


def encode(extras, opening):
    sources = _sources()
    require(type(extras) is list and len(extras) in (0, len(sources)-1), "expected one short model or the entire W15 catalog")
    data = bytearray([BOUND_FLEET if extras else 1])
    data.extend(_first())
    for pin in extras:
        require(type(pin) is dict and pin.get("sourceModel") in sources, "unknown original model")
        source = sources[hash64(pin["sourceModel"])]
        require(set(pin)-{"fundingSompi"}=={"sourceModel","opening","binding"} | ({"verification"} if source["convert"] else set()),
                "expected one original source per model")
        raw = _pinned(pin["opening"])
        require(len(raw)>=204 and len(raw)+len(data)<=LIMIT, "model opening outside inventory bound")
        cursor = 196 + int.from_bytes(raw[192:196],"little")
        require(cursor+4+int.from_bytes(raw[cursor:cursor+4],"little")==len(raw), "different opening extent")
        digest = source["artifact"]
        if source["convert"]:
            receipt = json.loads(_pinned(pin["verification"]), object_pairs_hook=unique)
            digest = _migration(source,receipt,raw[:64].hex(),
                                raw[cursor+4:cursor+68].hex(),raw[-64:].hex())
        raw += bytes.fromhex(source["model"]+digest) + _field(_pinned(pin["binding"]))
        if source["convert"]:
            raw += bytes.fromhex(receipt["tirSha256"])
        amounts = pin.get("fundingSompi", [])
        require(type(amounts) is list and len(amounts) <= 1024
                and all(type(v) is int and 0 < v <= 41_222_000_000 for v in amounts), "invalid optional treasury outputs")
        data.extend(raw)
        data.extend(struct.pack(f"<H{len(amounts)}Q", len(amounts), *amounts))
    decode(data, opening)
    return bytes(data)


def decode(data, first, genesis=None):
    sources = _sources()
    require(0 < len(data) <= LIMIT and data[0] in (1, len(sources), BOUND_FLEET), "invalid genesis model count")
    pos = 1
    def take(n):
        nonlocal pos
        require(0 < n <= len(data)-pos, "truncated genesis model")
        pos += n
        return bytes(data[pos-n:pos])
    def field():
        return take(int.from_bytes(take(4), "little"))
    rows = []
    index, total = 53, 0
    used = set()
    for i in range(5 if data[0] == BOUND_FLEET else data[0]):
        model, descriptor, container = (hash64(take(64).hex()) for _ in range(3))
        program = field()
        opening = field() if i else first
        if not i:
            require(data[1:pos] == _first(), "changed first model")
        root = hash64(opening[:64].hex())
        layout, base = struct.unpack_from("<II", program)
        offset = 70 + int.from_bytes(opening[66:70], "little")
        require(opening[64:66] == b"\x01\x00" and 70 < offset and layout > 0 and base > 0
                and len(opening) == offset+layout+64 and opening[offset:-64] == program[8:8+layout]
                and len(program) > 8+layout+base and (i < 2 or rows[-1]["model"] < model),
                "invalid model layout or order")
        registration = sha3_512(b"MISAKA/MAD2/registered-hex64/v1" + bytes.fromhex(model+root+container) + program).hexdigest()
        row = dict(model=model, artifact=root, descriptor=descriptor, container=container, registrationRef=registration)
        if genesis is not None:
            row["acceptedModel"] = sha3_512(b"MISAKA/paid-devnet-1/genesis-model/v1"
                                            + bytes.fromhex(hash64(genesis)+registration+descriptor)).hexdigest()
        source_id, digest = (take(64).hex(), take(64).hex()) if i else (model,root)
        require(source_id in sources and source_id not in used and layout>=6, "unlisted source or duplicate conversion")
        prior = sources[source_id]
        used.add(source_id)
        context = int.from_bytes(program[10:14],"little")
        require(context == prior["context"] and digest!="0"*128 and (not prior["convert"] or prior.get("digest")==digest)
                and (model not in sources if prior["convert"] else (model==source_id and root==prior["artifact"]==digest)),
                "class, inventory or context changed")
        if prior["convert"]:
            require(opening[-64:].hex() == prior["tokenizer"], "different TIR tokenizer")
        row.update(sourceModel=source_id, sourceDigest=digest, maxContext=context)
        if i == 0 and data[0] == BOUND_FLEET:
            row["boundAtGenesis"] = True
        row["funding"] = []
        if i:
            binding = field()
            require(len(binding) > 130 and binding[:130] == b"\x01\x00"+bytes.fromhex(model+container),
                    "different Genesis model container binding")
            if prior["convert"]:
                row["tirSha256"] = take(32).hex()
                require(row["tirSha256"] != "0"*64, "missing TIR digest")
            n = int.from_bytes(take(2), "little")
            require(n <= 1024, "invalid funding count")
            for _ in range(n):
                value = int.from_bytes(take(8), "little")
                total += value
                require(value > 0 and total <= 41_222_000_000, "external model budget exceeded")
                row["funding"].append(dict(index=index, amountSompi=value))
                index += 1
        rows.append(row)
    require(pos == len(data) and all(len({m[k] for m in rows}) == len(rows) for k in ("model","artifact","container")),
            "duplicate or trailing genesis model")
    return rows


def job_catalog(rows, *, fleet):
    """W15 authenticates the full catalog. Only committed Jobs need a worker grant."""
    from paid_model_admission_fleet import BASE, expected_ids
    primary = _first()[:64].hex()
    require(isinstance(rows, list) and len(rows) == 5 and rows[0]["model"] == primary,
            "W15 requires the five approved Genesis identities")
    expected_ids([BASE, *(m["model"] for m in rows)], initial=rows)
    return {m["model"]: hash64(m["acceptedModel"]) for m in (rows if fleet else rows[:1])}
