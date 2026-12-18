"""Audit the original committee's public evidence without signing or contacting owners."""
from hashlib import blake2b
import struct

from review_smol_committee_terms import consent_messages, SEAT_PRINCIPAL
from testnet12_bmr1_observe import SavedReplies, inspect_rows, wire_bytes
from testnet12_reopen_claims import _parent_rows
from testnet12_public_fence_preflight import require
from testnet12_registrant_observation import digest

# Ordered owner-key hashes AND operator IDs extracted from the ordinary genesis
# by testnet12_mad2_consent_fixture.rs. The genesis permits separate keys.
GENESIS_BINDINGS = "e3f7c00c10dc326606bf6e69f23593ec4c25c685ec1cfe29c01e851b6d1e3866"
CONTEXT = b"MISAKA/model-service-bond/consent/v1"


def outpoint(seat):
    bond = seat["bond"]
    return bytes.fromhex(bond["transactionId"]) + struct.pack("<I", bond["index"])


def read_owners(peer, receipt, manifest):
    # The registration header commits its selected parent. Reuse the exact
    # reply authenticated against that header, never a second live read.
    reply = peer.call("getPalwStateProof", dict(blockHash=receipt["block"], collection="bonds"))
    root, _ = _parent_rows(SavedReplies(None, reply), receipt, "bonds")
    bonds = {wire_bytes(r["key"]): wire_bytes(r["value"]) for r in reply["rows"]}
    keys, bindings = [], []
    terms = bytes.fromhex(manifest["mad2TermsHex"])
    roles = {terms[i:i+2592] for i in range(84, len(terms), 2592)}
    for seat in manifest["serviceSeats"]:
        raw = bonds.get(outpoint(seat), b"")
        require(len(raw) >= 2660 and int.from_bytes(raw[:4], "little") == 2592, "missing original owner")
        key = raw[4:2596]
        keys.append(key)
        owner = blake2b(struct.pack("<Q", len(key))+key, key=b"misaka-palw/state-v2/operator-id/v1").hexdigest()
        bindings.append(dict(ownerKeyId=owner, operator=raw[2596:2660].hex()))
        roles.update(bytes.fromhex(seat[k]) for k in ("stopKeyHex", "resumeKeyHex"))
    require(len(roles) == 12 and len(set(keys)) == 4 and roles.isdisjoint(keys), "reused committee key")
    require(digest(bindings) == GENESIS_BINDINGS, "different genesis owner or operator")
    return root, keys, [b["operator"] for b in bindings]


def check_signatures(keys, messages, consent):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PublicKey

    stride = 68 + 2*2592 + 4627
    require(len(keys) == len(messages) == 4 and len(consent) == 4*stride, "wrong consent count")
    for i, (key, row) in enumerate(zip(keys, messages, strict=True)):
        require(row["slot"] == i and consent[i*stride:i*stride+68] == outpoint(row), "wrong consent slot")
        signature = consent[(i+1)*stride-4627:(i+1)*stride]
        try:
            MLDSA87PublicKey.from_public_bytes(key).verify(signature, bytes.fromhex(row["message"]), CONTEXT)
        except InvalidSignature as exc:
            raise ValueError(f"wrong owner signature at slot {i}") from exc


def check_lots(committed, block, seats, operators):
    # Only the state immediately after enrollment has these initial amounts.
    # Other obligations of the same owner may share the source or balance.
    inspect_rows(committed, {outpoint(s): bytes.fromhex(op) for s, op in zip(seats, operators, strict=True)})
    indexes = []
    for seat, operator in zip(seats, operators, strict=True):
        bond = outpoint(seat)
        suffix = bond[:64] + bond[64:][::-1]
        pointer = committed.get(b"K\x07" + block + suffix, b"")
        require(len(pointer) == 76 and pointer[:68] == bond, "wrong service duty")
        index = pointer[68:]
        lot = committed.get(b"L" + suffix + index[::-1], b"")
        expected = bond + bytes.fromhex(operator) + index + block + struct.pack("<BQBBQ", 5, SEAT_PRINCIPAL, 0, 1, 0)
        require(lot == expected, "wrong original service lot")
        held = committed.get(b"TB1/held/" + suffix, b"")
        require(len(held) == 8 and int.from_bytes(held, "little") >= SEAT_PRINCIPAL, "missing service balance")
        indexes.append(int.from_bytes(index, "little"))
    return indexes


def audit(peer, receipt, stage, manifest_bytes, manifest, opening, operators, committed):
    root, keys, original = read_owners(peer, receipt, manifest)
    require(operators == original, "owner operator changed at enrollment")
    messages = consent_messages(stage["activation_daa"], manifest_bytes)
    # registration_pair has already compared the terms, bonds and all role keys.
    check_signatures(keys, messages, opening[4+len(bytes.fromhex(manifest["mad2TermsHex"])):])
    indexes = check_lots(committed, bytes.fromhex(receipt["block"]), manifest["serviceSeats"], operators)
    return dict(originalBondRoot=root, ownerSignaturesIndependentlyVerified=True, originalServiceLotIndexes=indexes,
                historicalFundingReplayProven=False)


def compare_fixture(native, captures):
    """Offline replay. Artificial historical stage IDs do not identify any approved deployment."""
    from hashlib import sha3_512
    from review_smol_committee_terms import read_manifest, verify_review
    from testnet12_bmr1_observe import snapshot
    from testnet12_mad2_follow import DOMAIN, SERVICE_SEATS, encoded, gate, read_committed_court_rows

    require(all(native[k] == v for k,v in gate.IDENTITY.items()), "wrong native predecessor")
    raw = SERVICE_SEATS.read_bytes()
    manifest = read_manifest(gate.OLD_CUT, raw)
    cases = native["cases"]
    require(len(cases) == 3 and len({c["stageId"] for c in cases}) == 3, "missing distinct stage cases")
    for c in cases:
        stage = c["stage"]
        require(c["stageId"] == sha3_512(DOMAIN + encoded(stage)).hexdigest()
                and digest(c["bindings"]) == GENESIS_BINDINGS, "different genesis or stage encoding")
        verify_review(stage["activation_daa"], raw, c["review"])
    a, b, c = cases
    require(a["stage"]["adoption_anchor"] == b["stage"]["adoption_anchor"]
            and a["stage"]["activation_daa"]+1 == b["stage"]["activation_daa"]
            and all(x["message"] != y["message"] for x, y in zip(a["review"]["seats"], b["review"]["seats"]))
            and a["stage"]["adoption_anchor"] != c["stage"]["adoption_anchor"]
            and a["review"] == c["review"], "unexpected consent scope")
    require(len(captures) in (3,4) and len({r["who"]["peer"] for r in captures}) == len(captures)
            and all(all(r["who"][k] == v for k,v in gate.IDENTITY.items()) for r in captures),
            "different peer or profile")
    results = []
    for r in captures:
        parent, header = r["parent"], r["child"]
        require(header["parent"] == parent["block"] and header["blue"] > parent["blue"]
                and header["daa"] >= parent["daa"] and r["bonds"]["header"] == r["aux"]["header"]
                and r["bonds"]["statePreimage"] == r["aux"]["statePreimage"], "different parent selection")
        peer = SavedReplies(r["aux"], r["bonds"])
        root, _, operators = read_owners(peer, header, manifest)
        require(operators == [i["operator"] for i in a["bindings"]], "different native operators")
        cp = dict(header, parentStateRoot=header["palwCommitment"])
        tables = snapshot(peer, cp)
        court = read_committed_court_rows(peer, cp)
        history = gate.history_counts(court)
        require(not any(history.values()), "expected unregistered state")
        results.append(dict(parent=parent, child=header, bondRoot=root, bonds=len(r["bonds"]["rows"]),
                            courtRows=len(court), bmr1=tables, mad2History=history))
    require(len({digest(r) for r in results}) == 1, "peer state mismatch")
    return dict(results[0], peers=len(captures), nativeBindingDigest=GENESIS_BINDINGS, ownerOperatorMatches=4,
                nativeSyntheticDescriptors=3, matchingSyntheticConsentMessages=12,
                publicOwnerConsentObserved=False, activationAuthorized=False)


if __name__ == "__main__":
    import gzip
    import json
    from pathlib import Path
    import sys

    with gzip.open(sys.argv[2]) as stream:
        print(json.dumps(compare_fixture(json.loads(Path(sys.argv[1]).read_bytes()), json.load(stream)), indent=2))
