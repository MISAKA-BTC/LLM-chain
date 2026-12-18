"""Compare T12 public key digests from four separate custody hosts to the first committee.

Offline only. No secrets or signatures enter this check. It does not prove control
of any key, a person's consent, independence of operators or an actual vote.
"""
from hashlib import sha256
import json
from pathlib import Path

from review_smol_committee_terms import read_manifest
from testnet12_mad2_follow import SERVICE_SEATS
from testnet12_public_fence_preflight import IDENTITY, require, unique_object

OWNERS = SERVICE_SEATS.parent / "testnet12-tb1-successor-public/bond-owner-review.json"
# The service seat is not the TB1 successor position. The owner for :6
# remains on seat7, while seat 3 keeps the fourth ballot and safety keys.
HOSTS = ("IBM", "seat5", "seat7", "Host95")
BONDS = (0, 5, 7, 6)
CUSTODY = (0, 1, 2, 2)


def fingerprint(key):
    require(len(key) == 2592, "invalid ML-DSA-87 public key")
    return sha256(key).hexdigest()


def expected(cut, chain_owners):
    manifest = read_manifest(cut, SERVICE_SEATS.read_bytes())
    review = json.loads(OWNERS.read_bytes(), object_pairs_hook=unique_object)
    require(review["network"] == manifest["network"] == "testnet-12"
            and review["genesis"] == IDENTITY["genesis"], "unexpected owner network")
    terms = bytes.fromhex(manifest["mad2TermsHex"])
    require(len(terms) == 84 + 4*2592 and len(manifest["serviceSeats"]) == 4
            and len(chain_owners) == len(review["candidates"]) == 4, "invalid committee size")
    seats = []
    for slot, seat in enumerate(manifest["serviceSeats"]):
        seats.append(dict(slot=slot, ballot=fingerprint(terms[84+slot*2592:84+(slot+1)*2592]),
                          stop=fingerprint(bytes.fromhex(seat["stopKeyHex"])),
                          resume=fingerprint(bytes.fromhex(seat["resumeKeyHex"])), owners={}))
    for slot, seat in enumerate(manifest["serviceSeats"]):
        n = BONDS[slot]
        bond = seat["bond"]
        candidates = [r for r in review["candidates"] if r["bondIndex"] == n
                      and r["bondTransactionId"] == bond["transactionId"]]
        owner = fingerprint(chain_owners[slot])
        require(bond["index"] == n and len(candidates) == 1
                and candidates[0]["ownerCustodian"] == HOSTS[CUSTODY[slot]]
                and candidates[0]["ownerKeySha256"] == owner, "owner or bond differs")
        seats[CUSTODY[slot]]["owners"][str(n)] = owner
    keys = [row[k] for row in seats for k in ("ballot", "stop", "resume")]
    keys.extend(k for row in seats for k in row["owners"].values())
    require(len(set(keys)) == 16, "overlapping role or owner keys")
    return seats


def compare(cut, chain_owners, observations):
    """Caller binds each observation to its authenticated host, not its self-reported slot."""
    seats = expected(cut, chain_owners)
    require(set(observations) == set(HOSTS), "missing or unexpected committee host")
    for host, want in zip(HOSTS, seats):
        got = observations[host]
        require(isinstance(got, dict) and type(got.get("slot")) is int and got == want,
                "wrong host, service slot, key or owner")
    return dict(checkedSeats=4, distinctPublicKeys=16, ownerHosts=3,
                manifestSha256=sha256(SERVICE_SEATS.read_bytes()).hexdigest(),
                consentVerified=False, votesVerified=False, enrollmentVerified=False)
