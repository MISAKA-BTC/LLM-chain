"""Offline comparison of four MAD2 launcher previews bracketed by ordinary service reads."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

from testnet12_mad2_handoff import check_inputs, check_tip, check_views, first, launch, require, same
from testnet12_ordinary_service import PORTS, match_services


def compare(before, previews, after, *, pins, original, profile, native, tip):
    """Check the saved observations. This neither authenticates the files nor establishes freshness."""
    require(set(pins) == {"node", "seeder", "profile", "native", "tip"}
            and all(re.fullmatch("[0-9a-f]{64}", x) and int(x, 16) for x in pins.values()), "invalid_pins")
    identity, stage = check_inputs(original, native, pins["native"], profile, pins["profile"])
    require(sha256(tip).hexdigest() == pins["tip"], "wrong_tip_receipt")
    report = first.document(tip)
    check_tip(report, stage)
    check_views(report)
    matched = match_services(before, after, report, source=launch.CANDIDATE, binary=pins["node"])
    common = dict(sourceCommit=launch.CANDIDATE, binarySha256=pins["node"], seederSha256=pins["seeder"],
                  profileSha256=pins["profile"], nativeSha256=pins["native"], tipSha256=pins["tip"],
                  activationDaa=stage["activation_daa"], **identity, diagnosticOnly=True,
                  deploymentAuthorized=False, activationAllowed=False, crossingVerified=False)
    require(len(previews) == len(PORTS) and {p["unit"] for p in previews} == set(PORTS), "wrong_unit_set")
    require(len({p["launcherPreviewSha256"] for p in previews}) == len(PORTS)
            and len({p["localSample"]["generationSha256"] for p in previews}) == len(PORTS),
            "duplicate_preview_or_generation")
    for row in previews:
        unit = row["unit"]
        service = before[unit]["service"]
        sample = dict(peerSha256=sha256(service["peer"].encode()).hexdigest(),
                      generationSha256=service["generationSha256"], importEpoch=service["importEpoch"])
        digest = row["launcherPreviewSha256"]
        require(re.fullmatch("[0-9a-f]{64}", digest) and int(digest, 16), "invalid_preview_digest")
        expected = dict(common, unit=unit, localSample=sample, launcherPreviewSha256=digest)
        require(same(row, expected), "inconsistent_unit_review")
    return dict(common, matchedUnits=matched["matchedUnits"], signingAuthorized=False,
                selectedBlock=stage["adoption_anchor"]["block"], atomicSnapshot=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("node", "seeder", "profile", "native", "tip"):
        parser.add_argument(f"--{key}-sha256", required=True)
    for key in ("original", "profile", "native", "tip", "before", "after"):
        parser.add_argument(f"--{key}", type=Path, required=True)
    parser.add_argument("--previews", nargs=4, type=Path, required=True)
    args = parser.parse_args()
    try:
        pins = {k: getattr(args, k + "_sha256") for k in ("node", "seeder", "profile", "native", "tip")}
        inputs = {k: getattr(args, k).read_bytes() for k in ("original", "profile", "native", "tip")}
        result = compare(first.document(args.before.read_bytes()), [first.document(p.read_bytes()) for p in args.previews],
                         first.document(args.after.read_bytes()), pins=pins, **inputs)
        print(json.dumps(result, sort_keys=True))
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, IndexError, AttributeError) as exc:
        print("MAD2 fleet review refused:", type(exc).__name__, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
