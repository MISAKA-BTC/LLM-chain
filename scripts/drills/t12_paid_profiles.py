"""Open the ordinary Devnet HEX64 worker profiles against four peers' MAD2 decisions.

The registration request supplies the decoder preimages, never a vote. The
caller authenticates the historical EXEC registration in the Final reader.
"""
from hashlib import blake2b, sha256
import json
import os
from pathlib import Path
import stat
import struct

from paid_model_admission_fleet import BASE, expected_ids, selected_reference
from protected_claim_observation import hash64, require, unsigned


def _unique(pairs):
    row = dict(pairs)
    require(len(row) == len(pairs), "duplicate paid profile field")
    return row


def _file(path, limit):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW), "rb") as stream:
        before = os.fstat(stream.fileno())
        require(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= limit, "invalid paid profile file")
        raw = stream.read(before.st_size + 1)
        after = os.stat(path, follow_symlinks=False)
        require(os.path.samestat(before, after) and len(raw) == before.st_size == after.st_size
                and before.st_ctime_ns == after.st_ctime_ns, "paid profile changed")
    return raw


def pinned_json(pin):
    raw = _file(pin["path"], 4 << 20)
    require(sha256(raw).hexdigest() == pin["sha256"], "different paid profile digest")
    return json.loads(raw, object_pairs_hook=_unique)


def _decoder(request, root):
    # palw_qf1::decoder_spec::DecoderSpec and the four Borsh frame segments.
    opening = request["hex64"]
    base = _file(opening["base"], 1 << 16)
    frame = _file(opening["frame"], 1 << 17)
    tokenizer = _file(request["tokenizer"], 32 << 20)
    token_id = blake2b(struct.pack("<Q", len(tokenizer)) + tokenizer,
                       key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").hexdigest()
    return _decoder_bytes(base, frame, root, token_id, unsigned(request["decode_limit"], 32))


def _decoder_bytes(base, frame, root, token_id, expected_limit):
    require(len(base) in (214, 218) and base[200] in (0, 1) and len(base) == 214 + 4 * base[200]
            and base[64:128].hex() == root and int.from_bytes(base[128:132], "little") > 0,
            "different HEX64 inventory or decoder encoding")
    limit = int.from_bytes(base[196:200], "little")
    width = int.from_bytes(base[-4:], "little")
    require(token_id == base[132:196].hex() and 0 < limit == expected_limit
            and width > 0, "different tokenizer, decode limit or readout")
    require(frame[:64] == blake2b(base, key=b"MISAKA/PALW/TIR/local-decoder-final-carry/v1").digest(),
            "HEX64 frame does not open the decoder")
    offset, parts = 64, []
    for _ in range(4):
        require(offset + 4 <= len(frame), "truncated HEX64 frame")
        count, = struct.unpack_from("<I", frame, offset)
        offset += 4
        require(count <= (len(frame)-offset)//4, "truncated HEX64 tokens")
        parts.append(list(struct.unpack_from(f"<{count}I", frame, offset)))
        offset += count * 4
    require(offset == len(frame) and len(parts[1]) == len(set(parts[1])) == 16,
            "invalid HEX64 frame or digit map")
    return dict(descriptor=blake2b(frame, key=b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hexdigest(),
                inventoryRoot=root, tokenizerId=token_id, frame=parts, decodeLimit=limit,
                eos=int.from_bytes(base[201:205], "little") if base[200] else None, width=width)


def _profiles(plan):
    from tb1_recovery_request import GENESIS
    genesis = hash64(plan["genesis"])
    require(genesis != GENESIS, "paid fleet requires an isolated genesis")
    rows = pinned_json(plan["fleetRegistry"])["classes"]
    initial = plan.get("genesisModels")
    ids = set(expected_ids([row["classId"] for row in rows], initial=initial)) - {BASE}
    roots = {row["classId"]: hash64(row["artifactRoot"]) for row in rows}
    profiles = {}
    slots = {}
    decoders = {}
    for worker in plan["workers"]:
        if worker["command"] != "mine-paid-series":
            continue
        series = pinned_json(worker["manifest"])
        directory = Path(worker["manifest"]["path"]).resolve(strict=True).parent
        require(series["genesis"] == genesis, "different paid series genesis")
        for model, entry in zip(worker["modelIds"], series["assignments"], strict=True):
            require(model in ids, "unregistered or BASE paid model")
            raw = _file(directory / entry["request"], 64 << 10)
            request = json.loads(raw, object_pairs_hook=_unique)
            # Many Jobs can use the same 32 MiB tokenizer. Cache the small
            # decoded identity only for this pass, never across fleet checks.
            opening = request["hex64"]
            key = (model, opening["base"], opening["frame"], request["tokenizer"],
                   unsigned(request["decode_limit"], 32))
            if key not in decoders:
                decoders[key] = _decoder(request, roots[model])
            profile = dict(decoders[key], classId=model, genesis=genesis, accepted=hash64(request["accepted"]))
            require(profiles.setdefault(model, profile) == profile, "different profiles for one paid class")
            slots.setdefault(model, set()).add(unsigned(request["slot"]))
    if initial is not None:
        catalog = {r["model"]: r for r in initial}
        if "directService" in plan:
            from t12_paid_replay import CANDIDATE, CANDIDATE_SHA
            primary = pinned_json(dict(path=CANDIDATE, sha256=CANDIDATE_SHA))
            model = primary["classId"]
            require(initial[0]["model"] == model and model not in profiles and set(profiles) == ids - {model},
                    "expected one resident and four distinct external workers")
            base = bytes.fromhex(primary["baseHex"])
            decoder = _decoder_bytes(base, bytes.fromhex(primary["frameHex"]), roots[model],
                                     primary["tokenizerId"], int.from_bytes(base[196:200], "little"))
            profiles[model] = dict(decoder, classId=model, genesis=genesis, accepted=catalog[model]["acceptedModel"])
            # The resident EXEC slot comes from the selected cycle and is
            # verified by tb1_selected_series. Never invent a CLI slot.
            slots[model] = set()
        for model, profile in profiles.items():
            row = catalog[model]
            require(row["acceptedModel"] == profile["accepted"] and row["artifact"] == profile["inventoryRoot"]
                    and row["descriptor"] == profile["descriptor"], "different Genesis decoder or reference")
            profile["sourceModel"] = row["sourceModel"]
    require(set(profiles) == ids and len({v["accepted"] for v in profiles.values()}) == len(ids),
            "expected separately admitted paid classes")
    for model, profile in profiles.items():
        profile["slots"] = sorted(slots[model])
    return profiles


def _digest(profiles):
    return sha256(json.dumps(profiles, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def fleet_pin(plan):
    profiles = _profiles(plan)
    return dict(profileSha256=_digest(profiles), network="devnet-1", genesis=plan["genesis"], consensusParamsId=plan["consensusParamsId"],
                consensusScheduleId=plan["consensusScheduleId"],
                modelDecisions={m:p["accepted"] for m,p in profiles.items()},
                fleetRoots={m:p["inventoryRoot"] for m,p in profiles.items()},
                **({"genesisModels":plan["genesisModels"]} if "genesisModels" in plan else {}))


def isolated_fleet(plan, admission, *, expected_digest=None):
    """Bind each opening to a common selected tip checked by confirm_decisions."""
    profiles = _profiles(plan)
    require(expected_digest is None or _digest(profiles) == expected_digest, "changed paid decoder profiles")
    require(set(profiles) == set(admission["models"]), "different admitted model set")
    point = admission["point"]
    for model, profile in profiles.items():
        reg, view = admission["models"][model]
        row = view["model"]
        initial = row.get("genesisMarket") is True
        if "genesisModels" in plan:
            require(initial, "expected selected Genesis market")
        if initial:
            require(reg.get("registeredDaa") == 0 and row.get("effectiveAdmissionOpening") is None
                    and isinstance(row.get("genesisOpening"), dict), "missing selected Genesis opening")
        opening = row["genesisOpening" if initial else "effectiveAdmissionOpening"]
        require(reg["status"] == view["status"] == "observed" and reg["classStatus"] == "Active"
                and reg["isBaseClass"] is False and row["model"] == model and row["stopped"] is False
                and row["authorized"] is True and row["miningAuthorized"] is True
                and selected_reference(row) == profile["accepted"]
                and reg["artifactRoot"] == row["registeredTirInventoryRoot"] == opening["artifactRoot"] == profile["inventoryRoot"]
                and opening["descriptor"] == profile["descriptor"]
                and unsigned(row["containerBinding"]["boundDaa"]) <= unsigned(point["daa"]),
                "HEX64 profile differs from selected model admission")
        profile.update(admissionTip=hash64(point["block"]), registrationRef=hash64(opening["registrationRef"]),
                       containerRoot=hash64(row["containerBinding"]["containerRoot"]))
    return profiles


def check_frame(profile, header, attempt, ids, width):
    prefix, digits, middle, suffix = profile["frame"]
    front = prefix + [digits[int(c, 16)] for c in attempt.hex()] + middle
    require(len(attempt) == 32 and len(ids) > len(front) + len(suffix)
            and ids[:len(front)] == front and ids[len(ids)-len(suffix):] == suffix
            and header["gc2"] is None and header["decodeLimit"] == profile["decodeLimit"]
            and header["eos"] == profile["eos"] and width == profile["width"],
            "worker input frame or readout differs from admitted decoder")
