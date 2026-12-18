"""T12 first enrollment and 1.7B model packet preflight against IBM's ordinary template.

Match LocalMad2::combined_selection and fits_mass. No transaction trimming,
submission or claim of availability at a later tip. Inputs are the checked
ordinary template plus either the pinned unsigned cost or the actual packet.
"""
from hashlib import sha256

from smol_admission_carriers import ENROLLMENT_INPUT, CONSENT_FEE_INPUT, point
from testnet12_selected_carrier import BODY, raw, root, transaction_hash
from testnet12_public_fence_preflight import require, uint

COINBASE = "01" + "00"*19
NATIVE = "00"*20
LIFECYCLE = "4b" + "00"*19
LIMIT = 500_000
FIRST = (ENROLLMENT_INPUT, CONSENT_FEE_INPUT)
# Verified T12 native quotes in mad2-handoff-322 and mad2-model-fees-325.
# (compute, transient, storage) for one-input, single-change ML-DSA-87 carriers.
QUOTES = {"enrollment": (96906, 301944, 0), "proposal": (39921, 74004, 0), "vote": (42547, 127348, 0)}


def mass(tx):
    """consensus/core/src/mass, including the two-byte output script version."""
    require(tx["inputs"] and tx["outputs"] and uint(tx["mass"]), "invalid template transaction")
    size = 94 + len(raw(tx["payload"]))
    ops = 0
    for i in tx["inputs"]:
        size += 84 + len(raw(i["signatureScript"]))
        require(uint(i["sigOpCount"]) and i["sigOpCount"] <= 255, "invalid signature cost")
        ops += i["sigOpCount"]
    scripts = 0
    for o in tx["outputs"]:
        width = len(raw(o["scriptPublicKey"]))
        require(width >= 2, "missing output version")
        scripts += width
        size += 16 + width
    return size + scripts*10 + ops*10000, size*4, tx["mass"]


def check(block, stage="enrollment", sources=FIRST, signed=None):
    """Stop on any existing specialized carrier. Reconcile any previously sent packet separately."""
    rows = block["transactions"]
    require(isinstance(rows, list) and rows and rows[0]["subnetworkId"] == COINBASE
            and not rows[0]["inputs"] and uint(rows[0]["mass"]), "missing template coinbase")
    require(stage in QUOTES and len(set(sources)) == len(sources) == (1 if stage == "vote" else 2)
            and (stage != "enrollment" or tuple(sources) == FIRST), "wrong heartbeat funding")
    hashes = [bytes.fromhex(transaction_hash(tx)) for tx in rows]
    require(root(hashes, BODY).hex() == block["header"]["hashMerkleRoot"], "different template body root")
    spent = set(sources)
    required = QUOTES[stage]
    if signed is not None:
        require(len(signed) == len(sources) and all(
            tx["subnetworkId"] == LIFECYCLE and len(tx["inputs"]) == 1
            and point(tx["inputs"][0]["previousOutpoint"]) == source
            for tx, source in zip(signed, sources, strict=True)), "different signed heartbeat inputs")
        required = tuple(map(sum, zip(*(mass(tx) for tx in signed), strict=True)))
    totals = list(required)
    totals[2] += rows[0]["mass"]
    for tx in rows[1:]:
        require(tx["subnetworkId"] == NATIVE, "competing specialized transaction in heartbeat template")
        for entry in tx["inputs"]:
            key = point(entry["previousOutpoint"])
            require(key not in spent, "heartbeat fee input conflict or double spend")
            spent.add(key)
        totals = [a+b for a, b in zip(totals, mass(tx), strict=True)]
    require(max(totals) <= LIMIT, "insufficient heartbeat template Mass")
    # Miner-specific coinbase contents may vary. Bind all ordinary signed rows in order.
    return dict(ordinary=len(rows)-1, ordinarySha256=sha256(b"".join(hashes[1:])).hexdigest(),
                combinedMass=totals)


def checked_projection(summary):
    """Only for replay of the pre-signing enrollment channel. Confirm directly before use."""
    require(isinstance(summary, dict) and set(summary) == {"ordinary", "ordinarySha256", "combinedMass"}
            and uint(summary["ordinary"]) and isinstance(summary["ordinarySha256"], str)
            and len(summary["ordinarySha256"]) == 64, "invalid heartbeat template summary")
    raw(summary["ordinarySha256"], 32)
    totals = summary["combinedMass"]
    require(isinstance(totals, list) and len(totals) == 3 and all(
        uint(n) and floor <= n <= LIMIT for floor, n in zip(QUOTES["enrollment"], totals, strict=True)),
        "invalid projected heartbeat Mass")
    return summary
