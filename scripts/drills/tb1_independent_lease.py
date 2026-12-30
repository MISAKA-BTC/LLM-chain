"""Exercise the production CLI on synthetic unsigned lease previews, without a DB or keys."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from protected_claim_observation import require


# Fixed vectors for the existing synthetic profile. Changes require a new
# review of the typed FastFinalProfileV1 and the resulting native lease.
FIXTURE_SHA = "fe1e7a651fb95abb9bb36f82ee60850d815c5f47c55c38877f8e27d039c8030d"
PROFILE_ID = (
    "f26d25abaacdeacf967aa61019c8816b6cbce909760b4e1f4a1cdb1300d9ed89"
    "c9ef1fe98841716f08ffac8f664abbba2fd35e63f27a160b79d02b7f78a3acc4"
)


def identity(i):
    return bytes([i] * 64).hex()


def exercise(cli, folder):
    raw = (Path(__file__).parent / "tests/auction_capacity_synthetic.json").read_bytes()
    require(sha256(raw).hexdigest() == FIXTURE_SHA, "unreviewed fixture change")
    minimal = json.loads(raw)["release"]["minimal"]
    profile = minimal["profile"]
    policy = dict(
        version=2, genesis=minimal["genesis"], consensus_params=minimal["prior_params_id"],
        consensus_schedule=minimal["prior_schedule_id"], profile=PROFILE_ID,
        initial_assignment=identity(33), initial_authority=identity(34), initial_source_anchor=identity(35),
        maximum_successor_generations=1, not_before_daa=100, expires_daa=500, drain_until_daa=600,
        first_sequence=102, end_sequence_exclusive=104, cycles_per_lease=2, maximum_leases=1,
        maximum_exchange_attempts_per_peer=2, maximum_exchange_bytes=1_000_000,
        per_seat_exposure_sompi=100, maximum_total_exposure_sompi=100,
        resources=[100_000] * 5 + [4_000_000],
        phases=dict(lead_ms=1_200_000, exchange_end_ms=180_000, complaints_end_ms=360_000,
                    reveals_end_ms=540_000, consistent_end_ms=720_000, ready_end_ms=900_000),
        coverage_until_ms=profile["origin_ms"] + 200_000_000,
        maximum_service_until_daa=500, maximum_evidence_until_daa=600,
    )
    source = dict(
        source_anchor=identity(35), source_daa_score=120, source_cycle_sequence=98,
        role_assignment=identity(33), role_epoch=1, operational_keys=[identity(i+10) for i in range(4)],
        original_service_until_exclusive_daa=500, original_evidence_until_exclusive_daa=600,
    )
    checks = {}

    def run(name, body, refusal=None, kind="native-lease"):
        src, dst = folder / (name + ".json"), folder / (name + ".prepared")
        src.write_text(json.dumps(body))
        result = subprocess.run(
            [cli, "palw", "resident-authority", "prepare", "--kind", kind, "--terms", src,
             "--out", dst, "--json"],
            cwd=folder, env=dict(HOME=str(folder), PATH=os.defpath), capture_output=True, timeout=35,
        )
        if refusal:
            require(result.returncode != 0 and refusal in result.stderr.decode()
                    and not dst.exists(), "expected refusal for " + name)
            checks[name] = dict(refusal=refusal)
            return
        require(result.returncode == 0 and dst.is_file(), "preview failed for " + name)
        receipt = json.loads(result.stdout)
        for key in ("nativeAdmissionConfirmed", "runtimeConfigurationInstalled", "signaturesVerified"):
            require(receipt[key] is False, "preview claimed authority for " + name)
        checks[name] = receipt["authorityId"]
        if kind == "native-lease":
            require(json.loads(dst.read_bytes()) == receipt["terms"], "preview file differs")
            return receipt["terms"]["derived_lease"]

    leases = []
    for i in range(4):
        seat = dict(policy, owner=identity(40+i), worker=identity(50+i))
        run(f"policy-{i}", seat, kind="cycle-lease")
        leases.append(run(f"seat-{i}", dict(profile=profile, policy=seat, source=source)))
    require(len({checks[f"policy-{i}"] for i in range(4)}) == 4, "seat policies alias")
    require(len({checks[f"seat-{i}"] for i in range(4)}) == 1, "lease IDs differ")
    lease = leases[0]
    require(all(item == lease for item in leases), "lease bodies differ")
    require((lease["version"], lease["first_sequence"], lease["end_sequence_exclusive"]) == (2, 102, 104),
            "unexpected lease window")
    preview = dict(profile=profile, policy=seat, source=source)
    legacy = run("legacy", dict(preview, policy=dict(seat, version=1)))
    require(legacy["version"] == 1 and checks["legacy"] != checks["seat-0"], "lease versions alias")
    for field in ("funding_intent", "capacity_reservation"):
        require(legacy[field] != lease[field], "shared reservation " + field)
    # G1 uses exactly the same selected preparation clock as the resident
    # holder. Changing only the observed DAA must not move the cycle window.
    initial = []
    for i in range(4):
        terms = dict(policy, version=3, owner=identity(40+i), worker=identity(50+i))
        run(f"initial-policy-{i}", terms, kind="cycle-lease")
        candidate = dict(profile=profile, policy=terms, source=source)
        initial.append(run(f"initial-{i}", candidate))
    require(len({checks[f"initial-policy-{i}"] for i in range(4)}) == 4, "G1 seat policies alias")
    require(len({checks[f"initial-{i}"] for i in range(4)}) == 1 and all(row == initial[0] for row in initial),
            "G1 seats derive different terms")
    first = initial[0]
    require((first["version"], first["role_epoch"], first["first_sequence"], first["end_sequence_exclusive"])
            == (3, 1, 102, 104), "wrong initial resident calendar")
    for field in ("funding_intent", "capacity_reservation"):
        require(first[field] not in (legacy[field], lease[field]), "G1 aliases prior " + field)
    same = run("initial-daa", dict(candidate, source=dict(source, source_daa_score=150)))
    require(same == first, "DAA alone moved selected cycle")
    later = run("initial-clock", dict(candidate, source=dict(source, source_cycle_sequence=99)))
    require((later["first_sequence"], later["end_sequence_exclusive"]) == (103, 104), "missed first eligible sequence")
    run("initial-late", dict(candidate, source=dict(source, source_cycle_sequence=100)),
        "leaves its finite sequence allowance")
    run("initial-v2", dict(candidate, derived_lease=lease), "changes its deterministically derived native body")
    run("wrong-source", dict(preview, source=dict(source, source_anchor=identity(9))),
        "changes the explicitly signed initial source")
    run("swapped-version", dict(preview, derived_lease=legacy), "changes its deterministically derived native body")
    run("late", dict(preview, source=dict(source, source_cycle_sequence=100)), "leaves its finite sequence allowance")
    run("duplicate", dict(preview, source=dict(source, operational_keys=[identity(10)]*4)),
        "invalid signed repeated-cycle duty")
    run("wrong-profile", dict(preview, policy=dict(seat, profile=identity(19))), "lease source differs")
    run("short-coverage", dict(preview, policy=dict(seat, coverage_until_ms=profile["origin_ms"])),
        "invalid signed repeated-cycle duty")
    run("drain-before-expiry", dict(preview, policy=dict(seat, drain_until_daa=499)), "no exact finite lineage")
    run("service-overrun", dict(preview, source=dict(source, original_service_until_exclusive_daa=501)),
        "lease source differs")
    with cli.open("rb") as binary:
        digest = sha256()
        for block in iter(lambda: binary.read(1 << 20), b""):
            digest.update(block)
    return dict(scope="synthetic unsigned CLI preview only", fixtureSha256=FIXTURE_SHA,
                cliSha256=digest.hexdigest(), cases=checks)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as temp:
        print(json.dumps(exercise(args.cli.resolve(strict=True), Path(temp)), indent=2))
