"""Offline shape and capacity checks for unsigned T12 PQ recovery inputs.

Public references are commitments supplied by the operator. This module
checks the declared bytes and layout. Enrollment, possession, operator
independence and selected-state reservations need independent verification.
"""
import hashlib
import re

from testnet12_public_fence_preflight import IDENTITY

HASH_BYTES = 64
ML_PUBLIC_KEY_BYTES = 2_592
SLH_PUBLIC_KEY_BYTES = 64
ML_SIGNATURE_BYTES = 4_627
SLH_SIGNATURE_BYTES = 29_792
RECOVERY_KEY_PAIR_BYTES = ML_PUBLIC_KEY_BYTES + SLH_PUBLIC_KEY_BYTES
FRAME_HEADER_BYTES = len(b"PQVOTE/V1") + 1 + 2 * HASH_BYTES + 2
BALLOT_PAYLOAD_BYTES = len(b"PQVOTE-TX/V1") + 1 + 3 * HASH_BYTES + 2
FRAME_SEAT_BYTES = 1 + SLH_SIGNATURE_BYTES
MAX_FRAME_BYTES = 100_000
MAX_FRAMES = 16
BLOCK_MASS = 500_000
TX_MASS = 480_000
TRANSIENT_PER_BYTE = 4
ORDINARY_WITNESS_BYTES = len(b"LMCUTXO1") + RECOVERY_KEY_PAIR_BYTES + ML_SIGNATURE_BYTES
ACTIVATION_WITNESS_BYTES = (
    len(b"RECOVERY_FEE/V1") + 1 + 3 * 8 + RECOVERY_KEY_PAIR_BYTES + SLH_SIGNATURE_BYTES
)
MAX_U64 = (1 << 64) - 1
T12_GENESIS = IDENTITY["genesis"]

INTENT = {
    "normal_governance": "ML-DSA-87 AND SLH-DSA-SHAKE-256s",
    "freeze": "CRYPTO_FREEZE",
    "activate": "CRYPTO_RECOVERY_ACTIVATE",
    "owner_recovery": "AUTH_RECOVER",
    "recovery_signature_suite": "SLH-DSA-SHAKE-256s",
    "transport": "isolated_same_block_v1",
}

SEAT_FIELDS = ("seat", "operator", "slh_public_key", "possession_evidence", "independence_evidence")
PLAN_DIGEST_FIELDS = ("restrictions", "frozen_policy", "successor_policy", "successor_descriptor")
PHASE_FIELDS = ("carrier_transient_mass", "reserved_transient_mass")


def template() -> dict:
    """Return a blank preparation form with four ordered recovery seats."""
    return {
        "version": 1,
        "intent": INTENT.copy(),
        "network": None,
        "genesis": None,
        "prior_policy": None,
        "crypto_generation": None,
        "roster_generation": None,
        "roster_commitment": None,
        "seats": [dict.fromkeys(SEAT_FIELDS) for _ in range(4)],
        "plan": {
            **dict.fromkeys(PLAN_DIGEST_FIELDS),
            "minimum_notice": None,
            "commitment": None,
        },
        "capacity": {
            "max_frame_bytes": None,
            "freeze": {**dict.fromkeys(PHASE_FIELDS), "payer_policy": None},
            "activation": dict.fromkeys(PHASE_FIELDS),
        },
    }


def _object(value, expected, field):
    if type(value) is not dict or value.keys() != set(expected):
        raise ValueError(f"{field}: expected the exact documented object fields")
    return value


def _number(value, low, high, field):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{field}: invalid integer or range")
    return value


def _hex(value, width, field):
    if type(value) is not str or len(value) != 2 * width or re.fullmatch(r"[0-9a-f]+", value) is None:
        raise ValueError(f"{field}: expected canonical lowercase hex of fixed width")
    raw = bytes.fromhex(value)
    if not any(raw):
        raise ValueError(f"{field}: zero values are invalid")
    return raw


def _seat_bytes(seats):
    if type(seats) is not list or not 4 <= len(seats) <= 64 or (len(seats) - 1) % 3 != 0:
        raise ValueError("seats: expected an ordered recovery roster of size 3f+1")
    unique = {field: set() for field in SEAT_FIELDS}
    keys = []
    rows = []
    for row in seats:
        _object(row, SEAT_FIELDS, "seat")
        values = {}
        for field in SEAT_FIELDS:
            width = SLH_PUBLIC_KEY_BYTES if field == "slh_public_key" else HASH_BYTES
            value = _hex(row[field], width, field)
            if value in unique[field]:
                raise ValueError(f"{field}: duplicate recovery roster entry")
            unique[field].add(value)
            values[field] = value
        if values["independence_evidence"] == values["possession_evidence"]:
            raise ValueError("seat: possession and independent custody require distinct evidence")
        key = values["slh_public_key"]
        keys.append(key)
        rows.append(values["seat"] + values["operator"] + key)
    if unique["independence_evidence"] & unique["possession_evidence"]:
        raise ValueError("seats: independent custody and possession references overlap")
    return keys, rows


def _capacity(raw, quorum):
    _object(raw, ("max_frame_bytes", "freeze", "activation"), "capacity")
    width = _number(raw["max_frame_bytes"], FRAME_HEADER_BYTES + FRAME_SEAT_BYTES, MAX_FRAME_BYTES, "max_frame_bytes")
    seats_per_frame = (width - FRAME_HEADER_BYTES) // FRAME_SEAT_BYTES
    frames = (quorum + seats_per_frame - 1) // seats_per_frame
    if frames > MAX_FRAMES or TRANSIENT_PER_BYTE * (FRAME_HEADER_BYTES + min(quorum, seats_per_frame) * FRAME_SEAT_BYTES) > TX_MASS:
        raise ValueError("capacity: framed votes exceed existing fragment limits")
    fragment_bytes = frames * FRAME_HEADER_BYTES + quorum * FRAME_SEAT_BYTES
    fragment_mass = TRANSIENT_PER_BYTE * fragment_bytes

    freeze = _object(raw["freeze"], (*PHASE_FIELDS, "payer_policy"), "freeze")
    activation = _object(raw["activation"], PHASE_FIELDS, "activation")
    freeze_witness = ORDINARY_WITNESS_BYTES
    if freeze["payer_policy"] == "ML-DSA-87 AND SLH-DSA-SHAKE-256s":
        freeze_witness += SLH_SIGNATURE_BYTES
    elif freeze["payer_policy"] != "ML-DSA-87":
        raise ValueError("freeze: unknown ordinary payer policy")

    remaining = {}
    for phase, row, witness in (("freeze", freeze, freeze_witness), ("activation", activation, ACTIVATION_WITNESS_BYTES)):
        # Witness and payload are fixed-width and exclude the rest of the
        # carrier. The caller supplies the transient cost of its full layout.
        floor = TRANSIENT_PER_BYTE * (BALLOT_PAYLOAD_BYTES + witness)
        carrier = _number(row["carrier_transient_mass"], floor, TX_MASS, f"{phase}.carrier_transient_mass")
        reserved = _number(row["reserved_transient_mass"], 0, BLOCK_MASS, f"{phase}.reserved_transient_mass")
        remaining[phase] = BLOCK_MASS - carrier - reserved - fragment_mass
        if remaining[phase] < 0:
            raise ValueError(f"{phase}: V1 signed quorum cannot fit in one block")
    return frames, fragment_bytes, remaining


def network_id(genesis):
    name = b"testnet-12"
    return hashlib.blake2b(
        len(name).to_bytes(8, "little") + name + genesis,
        key=b"misaka-palw/attempt-v2/network-domain/v1",
        digest_size=64,
    ).digest()


def _commitments(data):
    _object(data, template(), "recovery")
    _number(data["version"], 1, 1, "version")
    if _object(data["intent"], INTENT, "intent") != INTENT:
        raise ValueError("intent: unexpected suite, operation or transport")

    network, genesis, prior = (_hex(data[field], HASH_BYTES, field) for field in ("network", "genesis", "prior_policy"))
    if genesis.hex() != T12_GENESIS or network != network_id(genesis):
        raise ValueError("network: expected the Testnet12 genesis and its canonical PALW domain")
    # Both freeze and successor transcripts require a next crypto generation.
    crypto = _number(data["crypto_generation"], 0, MAX_U64 - 2, "crypto_generation")
    generation = _number(data["roster_generation"], 0, MAX_U64 - 1, "roster_generation")
    keys, rows = _seat_bytes(data["seats"])
    n = len(rows)
    quorum = 2 * ((n - 1) // 3) + 1

    roster = hashlib.sha3_512(b"MISAKA/testnet-12/pq-recovery-roster/v1")
    roster.update(generation.to_bytes(8, "little") + n.to_bytes(8, "little") + b"".join(keys))

    plan = _object(data["plan"], (*PLAN_DIGEST_FIELDS, "minimum_notice", "commitment"), "plan")
    restrictions, frozen, successor, descriptor = (_hex(plan[field], HASH_BYTES, field) for field in PLAN_DIGEST_FIELDS)
    if len({prior, frozen, successor}) != 3:
        raise ValueError("plan: previous, stopped and successor policies must differ")
    notice = _number(plan["minimum_notice"], 1, MAX_U64 - 1, "minimum_notice")
    preimage = (
        network + genesis + prior + restrictions + frozen + successor + descriptor
        + b"".join(value.to_bytes(8, "big") for value in (crypto, generation, notice, n))
        + b"".join(rows)
    )
    plan_id = hashlib.blake2b(preimage, key=b"MISAKA/draft/crypto/recovery-plan", digest_size=64).digest()
    return n, quorum, roster.digest(), plan_id


def commitments(data) -> dict:
    """Compute public, unsigned references for preparation and independent comparison."""
    _, _, roster, plan = _commitments(data)
    return {"roster_commitment": roster.hex(), "plan_commitment": plan.hex()}


def check(data) -> dict:
    """Check public inputs and return unsigned preparation counts and estimates."""
    n, quorum, roster, plan = _commitments(data)
    if _hex(data["roster_commitment"], HASH_BYTES, "roster_commitment") != roster:
        raise ValueError("roster_commitment: does not match the ordered keys and generation")
    if _hex(data["plan"]["commitment"], HASH_BYTES, "plan.commitment") != plan:
        raise ValueError("plan.commitment: does not match the recovery plan and ordered roster")

    frames, fragment_bytes, remaining = _capacity(data["capacity"], quorum)
    return {
        "status": "unsigned_preparation_only",
        "authorization_verified": False,
        "roster_seats": n,
        "quorum": quorum,
        "frames": frames,
        "framed_vote_bytes": fragment_bytes,
        "slh_signature_bytes": quorum * SLH_SIGNATURE_BYTES,
        "declared_remaining_transient_mass": remaining,
    }
