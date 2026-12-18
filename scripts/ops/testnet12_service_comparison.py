"""Compare historical committee bond rows with later operator and UTXO observations.
This is a comparison at two points. Neither can approve a future enrollment.
"""
import gzip
import json
from pathlib import Path
import struct
import sys

from review_smol_committee_terms import read_manifest
from testnet12_mad2_funding import review, service_points
from testnet12_public_fence_preflight import OLD_CUT, IDENTITY, require
from testnet12_registration_routes import replay
from testnet12_registrant_observation import digest

MANIFEST = Path(__file__).resolve().parents[2]/"docs/evidence/palw/testnet12-mad2-service-seats-public.json"


def compare(views, samples, current):
    origin = replay(views, samples)
    require(len(current) == len(views) and all(x["who"] == v["who"] and all(x["who"][k] == t for k, t in IDENTITY.items())
            for x, v in zip(current, views)), "different peers or generation")
    first = current[0]
    require(all(all(digest(x[k]) == digest(first[k]) for k in ("inputs", "cp", "entry")) for x in current),
            "inconsistent service observations")
    inputs, cp = first["inputs"], first["cp"]
    reasons = []
    report = review(inputs, first["entry"], cp, inputs["reads"]["virtualDaa"], OLD_CUT, reasons)
    require(cp["daa"] > origin["parent"]["daa"] and not reasons, "unexpected order or service observations")
    manifest = read_manifest(OLD_CUT, MANIFEST.read_bytes())
    terms = bytes.fromhex(manifest["mad2TermsHex"])
    require(len(terms) == 84+2592*4 and int.from_bytes(terms[80:84], "big") == 1, "wrong ballot roster")
    roles = [terms[i:i+2592] for i in range(84, len(terms), 2592)]
    roles.extend(bytes.fromhex(s[k]) for s in manifest["serviceSeats"] for k in ("stopKeyHex", "resumeKeyHex"))
    require(len(set(roles)) == len(roles) == 12 and all(len(k) == 2592 for k in roles), "repeated role key")
    rows = {bytes(x["key"]): bytes(x["value"]) for x in samples[0]["proofs"]["bonds"]["rows"]}
    owners, details = set(), []
    for seat, out in zip(report["seats"], service_points(OLD_CUT), strict=True):
        tx, idx = out.split(":")
        value = rows[bytes.fromhex(tx)+int(idx).to_bytes(4, "little")]
        require(len(value) == 2945 and value[:4] == struct.pack("<I", 2592) and value[2596:2660].hex() == seat["operator"],
                "different bond operator")
        owners.add(value[4:2596])
        collateral, slashed, status, registered = struct.unpack_from("<QQBQ", value, 2660)
        require(status == 0 and registered == seat["registeredDaa"] == 0 and collateral == seat["collateralSompi"]
                and collateral + slashed == seat["amountSompi"], "different historical collateral or unmatched difference")
        details.append(dict(slot=seat["slot"], activeAtBothPoints=True, operatorMatched=True, coversCollateral=True,
                            previousSlashedSompi=slashed, utxoMinusCollateralSompi=seat["amountSompi"]-collateral))
    require(len(owners) == 4 and not owners.intersection(roles), "reused owner or role key")
    return dict(historical=origin["parent"], observation=cp, peers=len(views), observationSha256=digest(current),
                manifestSha256=report["manifestSha256"], roleKeys=len(roles), distinctOwnerKeys=len(owners),
                seats=details, consentAmountScriptPriorDaaMatch=report["consentFeeAmountScriptAndPriorDaaMatch"],
                headroomProven=False, ownerConsentConfirmed=False, ownerIndependenceProven=False,
                spendabilityProven=False, enrollmentEligibilityProven=False, reservationMadeByProbe=False)


if __name__ == "__main__":
    with gzip.open(sys.argv[2]) as stream:
        print(json.dumps(compare(json.loads(Path(sys.argv[1]).read_bytes()), json.load(stream),
                                 json.loads(Path(sys.argv[3]).read_bytes())), indent=2))
