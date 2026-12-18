"""Prepare one standalone T12 MAD2 override from an explicit DAA and pinned four-node tip.

The receipt describes the sample only. Recheck the native profile and live
parent on each node before handoff. A missed parent invalidates this output.
"""
import argparse
from hashlib import sha256, sha3_512
import json
import os
from pathlib import Path
import tempfile

from review_smol_committee_terms import EVIDENCE_WINDOW, SEAT_PRINCIPAL, SERVICE_DURATION, consent_messages, read_manifest
from testnet12_mad2_follow import DOMAIN, SERVICE_SEATS, encoded
from testnet12_mad2_handoff import check_tip, check_views, first, gate, require


def prepare(original, tip, tip_digest, activation, *, manifest=None):
    require(sha256(original).hexdigest() == gate.PROFILE_SHA256, "wrong_original_profile")
    require(sha256(tip).hexdigest() == tip_digest, "wrong_tip_receipt")
    prior, report = first.document(original), first.document(tip)
    cp = report["before"]["checkpoint"]
    anchor = dict(block=cp["block"], daa_score=cp["daa"], blue_score=cp["blue"],
                  palw_state=report["nativePostStateRoot"])
    stage = dict(version=1, genesis=cp["genesis"], network=first.network_domain(cp["genesis"]),
                 prior_identity_id=first.PRIOR_IDENTITY, prior_params_id=cp["params"],
                 prior_schedule_id=cp["schedule"], adoption_anchor=anchor, activation_daa=activation,
                 admission_plan=prior["palw_common_duty"]["model_governance"]["admission_plan"])
    candidate = dict(prior, **{first.STAGE: stage})
    first.validate_overlay(prior, candidate)
    check_tip(report, stage)
    check_views(report)
    # Do not issue any signature request until the actual boundary has been observed.
    if manifest is None:
        manifest = SERVICE_SEATS.read_bytes()
    require(read_manifest(activation, manifest)["planId"] == stage["admission_plan"], "different_service_plan")
    seats = consent_messages(activation, manifest)
    require([s["slot"] for s in seats] == list(range(4)) and len({s["message"] for s in seats}) == 4,
            "wrong_first_consent_scope")
    raw = (json.dumps(candidate, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()
    receipt = dict(profileSha256=sha256(raw).hexdigest(), tipSha256=tip_digest,
                   stageId=sha3_512(DOMAIN + encoded(stage)).hexdigest(), activationDaa=activation,
                   adoptionAnchor=anchor, candidate=report["candidate"], serviceBondSompi=SEAT_PRINCIPAL,
                   serviceUntilExclusive=activation + SERVICE_DURATION,
                   ordinaryReleaseDaa=activation + SERVICE_DURATION + EVIDENCE_WINDOW,
                   consentMessagesSha256=sha256(json.dumps(seats, sort_keys=True).encode()).hexdigest(),
                   nativeChecked=False, crossingVerified=False, ownerConsentVerified=False, diagnosticOnly=True)
    return raw, receipt


def save(directory, raw):
    """Publish complete bytes only, under their digest. Never replace an existing profile."""
    path = directory / f"mad2-{sha256(raw).hexdigest()}.json"
    with tempfile.NamedTemporaryFile(dir=directory) as stream:
        stream.write(raw)
        stream.flush()
        os.fsync(stream.fileno())
        os.link(stream.name, path)
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", required=True, type=Path)
    parser.add_argument("--tip", required=True, type=Path)
    parser.add_argument("--tip-sha256", required=True)
    parser.add_argument("--activation-daa", required=True, type=int)
    parser.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args()
    raw, report = prepare(args.original.read_bytes(), args.tip.read_bytes(), args.tip_sha256, args.activation_daa)
    save(args.output_dir, raw)
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
