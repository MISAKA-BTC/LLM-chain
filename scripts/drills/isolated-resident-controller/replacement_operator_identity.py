"""Canonical public identities for the normal self-operated ML-DSA87 replacement profile."""
import hashlib


def replacement_ids(public_key):
    if len(public_key) != 2592:
        raise ValueError("expected an ML-DSA87 public key")
    validator = hashlib.blake2b(public_key).hexdigest()
    operator = hashlib.blake2b(
        len(public_key).to_bytes(8, "little") + public_key,
        key=b"misaka-palw/state-v2/operator-id/v1",
    ).hexdigest()
    return {"validatorId": validator, "operatorId": operator}


def replacement_identity(row, schema):
    ids = replacement_ids(bytes.fromhex(row["publicKeyHex"]))
    if schema == "same-claim-four-replacement-keys-v1":
        if row["operatorId"] != ids["validatorId"] or "validatorId" in row:
            raise ValueError("historical CLI validator identity differs")
    elif schema == "same-claim-four-replacement-keys-v2":
        if any(row[name] != value for name, value in ids.items()):
            raise ValueError("replacement validator or PALW operator identity differs")
    else:
        raise ValueError("unknown replacement key receipt version")
    return dict(row, **ids)


def self_operated_registration(payload, public_key):
    # Borsh object vector with one BondRegistered (tag 0), spend-derived
    # outpoint, owner key and operator key. The envelope has a 2-byte prefix.
    if payload[:7] != bytes.fromhex("01000000000000"):
        raise ValueError("unexpected registration carrier prefix")
    offset = 71
    for field in ("owner", "operator"):
        size = int.from_bytes(payload[offset:offset + 4], "little")
        offset += 4
        if size != 2592 or payload[offset:offset + size] != public_key:
            raise ValueError(f"signed registration {field} key differs")
        offset += size
    return replacement_ids(public_key)
