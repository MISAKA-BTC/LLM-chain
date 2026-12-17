"""Verify public PAV2 witnesses. No keys for signing or live RPCs are used."""
import argparse
from hashlib import blake2b
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import digest
from testnet12_pq_recovery_inputs import ML_PUBLIC_KEY_BYTES, ML_SIGNATURE_BYTES, T12_GENESIS, network_id
from testnet12_resume_observations import PEERS

CONTEXT = b"misaka-palw/attempt-v2/mldsa87/v1"
DOMAIN = network_id(bytes.fromhex(T12_GENESIS))


def attempt_id(unsigned):
    return blake2b(len(unsigned).to_bytes(8, "little") + unsigned, key=b"misaka-palw/attempt-v2/attempt-id/v1").digest()


def verify_witness(raw, registered, claim, model, bond):
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PublicKey
    from cryptography.exceptions import InvalidSignature

    # Capture is the fixed PAV2 v6 layout. See palw_attempt_v2.rs.
    require(len(raw) == 3270 + ML_SIGNATURE_BYTES and raw[:6] == b"PAV2\x06\0" and raw[6:70] == DOMAIN,
            "wrong version or network")
    require(raw[134:198].hex() == model and f"{raw[198:262].hex()}:{int.from_bytes(raw[262:266], 'little')}" == bond,
            "wrong model or bond")
    require(int.from_bytes(raw[266:270], "little") == ML_PUBLIC_KEY_BYTES
            and int.from_bytes(raw[3266:3270], "little") == ML_SIGNATURE_BYTES
            and raw[270:2862].hex() == registered, "invalid witness framing or registered key")
    msg = attempt_id(raw[4:3266])
    require(msg.hex() == claim, "attempt ID mismatch")
    try:
        MLDSA87PublicKey.from_public_bytes(raw[270:2862]).verify(raw[3270:], msg, CONTEXT)
    except InvalidSignature as exc:
        raise ValueError("invalid attempt signature") from exc


def verify(data):
    fleet, recorded = data["bond.json"], data["signatures.json"]
    rows, keys = fleet["b"]["rows"], fleet["b"]["bond"]
    require(fleet.keys() == PEERS.keys() and len(rows) == len(recorded["items"]) == 21 and len(keys) == 2
            and len(set(keys.values())) == 2, "wrong peer, key or submission count")
    for peer, unit in PEERS.items():
        node = fleet[peer]
        require(node["unit"] == unit and node["bond"] == keys and node["rows"] == rows, "peer mismatch")
    controls, seen = set(), set()
    for (block, kind, parent, checksum), item in zip(rows, recorded["items"]):
        name, claim, daa, model, bond, _, _, recorded_kind = item
        tx = data[f"tx-{block}.gz"]
        header, info = tx["header"], tx["verboseData"]
        require(block == name == header["hash"] and block not in seen and daa == header["daaScore"]
                and kind == recorded_kind == info["blockKind"] and parent == info["selectedParentHash"]
                and checksum == digest([header, tx["transactions"]]), "block capture mismatch")
        verify_witness(bytes(header["palwCommitment"]), keys[bond], claim, model, bond)
        seen.add(block)
        controls.add((bond, model))
    require(sorted(map(list, controls)) == recorded["controls"] and {b for b, _ in controls} == keys.keys(),
            "wrong bond coverage")
    return dict(peers=len(fleet), bonds=len(keys), verified_attempts=len(seen), context=CONTEXT.decode(),
                authorization_at_inference_start=None, independent_operators=None, selected_claims_verified=False)


if __name__ == "__main__":
    from testnet12_parent46 import load
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(load(parser.parse_args().root)[1]), sort_keys=True))
