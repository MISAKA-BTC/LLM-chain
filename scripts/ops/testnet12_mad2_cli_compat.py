"""Compare the ordinary CLI and the pinned successor before changing any T12 service.

The expired term must still be refused on the original schedule. An eligible
SmolLM2 binding is not evidence that a committee exists or a vote was accepted.
"""
from contextlib import closing
from hashlib import sha256
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace

import smol_admission_carriers as carriers
import testnet12_mad2_bundle as bundle
import testnet12_mad2_balances as balances
from palw_fleet_pin import selected
from testnet12_mad2_ballots import roster
from testnet12_mad2_fee_probe import MATURITY_DAA, check_inputs
from testnet12_mad2_issuer import MANIFEST, PORTS
from testnet12_mad2_payments import canonical, document, gate, require

launch = bundle.launch
DENIAL = dict(error="committee already enrolled or service term expired", exitCode=1, ok=False)


def validate(review, refusal, cp, manifest):
    authority, _, _ = roster(manifest)
    carriers.check_review_clock(review, cp["daa"])
    carriers.validate_admission(review, SimpleNamespace(parent=cp["parent"]), "enrollment")
    require(review["daa"] == cp["parentDaa"] and review["plan"] == document(manifest)["planId"]
            and bundle.same({k: review[k] for k in authority}, authority)
            and review["bindingReview"]["activeRegistrant"] == dict(outpoint=carriers.REGISTRANT_BOND,
                                                                    address=carriers.ADDRESS),
            "wrong parent, roster or registrant")
    end = review["serviceUntilExclusive"]
    require(gate.uint(end) and end == gate.ORIGINAL_SERVICE_END <= cp["parentDaa"]
            and review["authorityEnrolled"] is False and review["committeeConsentTransactionPresent"] is False
            and review["marketAndAuthorityPreflightPassed"] is False
            and gate.uint(review["coinbaseSpendMaturityDaa"]) and review["coinbaseSpendMaturityDaa"] == MATURITY_DAA
            and refusal.returncode == 1 and not refusal.stdout and bundle.same(document(refusal.stderr), DENIAL),
            "expected an expired ordinary committee term")
    return sha256(canonical(review)).hexdigest()


def _read(binary, port, cp, rpc):
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()

        def run(action, *extra):
            cmd = [str(binary), "--network", "testnet-12", "--rpc", f"127.0.0.1:{port-1}", "--output", "json",
                   "--override-params-file", str(launch.OLD / "profile.json"), "mining", action,
                   "--pinned-block", cp["block"], "--manifest", str(MANIFEST), *extra]
            return subprocess.run(cmd, cwd=root, env={"HOME": str(root)}, timeout=60,
                                  stdin=subprocess.DEVNULL, capture_output=True)

        proc = run("review-mad2-enrollment", "--class", carriers.CLASS)
        require(proc.returncode == 0 and not proc.stderr, "ordinary enrollment review failed")
        review = document(proc.stdout)
        carriers.check_live_profile(review, rpc)
        denied = run("review-mad2-service-bonds")
        require(not any(root.iterdir()), "unexpected CLI writes")
        return validate(review, denied, cp, MANIFEST.read_bytes())


def compare(unit, node_sha, *, release, tracked=None):
    """Pass release=None for an ordinary baseline only. Never downgrade a failed comparison."""
    require(unit in PORTS, "unknown T12 unit")
    ordinary = launch.NEW / "misaka"
    port = PORTS[unit]

    def verify():
        launch.check_file(ordinary, carriers.ENROLLMENT_CLI_SHA256, launch.CANDIDATE)
        launch.check_file(MANIFEST, carriers.SERVICE_MANIFEST)
        if release is not None:
            bundle.check_release(release)
        return (bundle.service_unit.observe(unit, integrated=False),
                launch.inspect_running(unit, launch.CANDIDATE, node_sha))

    state = verify()
    with closing(carriers.WsRpc(port=port, timeout=45)) as rpc:
        def point():
            dag = carriers.synced_dag_info(rpc)
            require(dag["network"] == "testnet-12", "wrong network")
            cp = selected(rpc, dag["sink"])
            cp["parentDaa"] = selected(rpc, cp["parent"])["daa"]
            return cp, dag["virtualDaaScore"]

        cp, virtual = point()
        extra = {}
        if tracked is not None:
            service = state[1]["service"]
            extra["reader"] = dict(peerSha256=sha256(service["peer"].encode()).hexdigest(),
                                   importEpoch=service["importEpoch"])
            extra["tracked"] = balances.read(rpc, tracked, cp, virtual, service)
        fees = check_inputs(rpc, cp, virtual, MATURITY_DAA)
        digest = _read(ordinary, port, cp, rpc)
        if release is not None:
            require(_read(bundle.ROOT / "misaka", port, cp, rpc) == digest, "successor review differs")
        if tracked is not None and balances.read(rpc, tracked, cp, virtual, service) != extra["tracked"]:
            raise balances.Rejected("virtual_parents_moved")
        require(bundle.same(point(), (cp, virtual)), "ordinary checkpoint changed")
    require(bundle.same(state, verify()), "ordinary service changed")
    return dict(unit=unit, checkpoint=cp, virtualDaa=virtual, reviewSha256=digest,
                ordinaryCliSha256=carriers.ENROLLMENT_CLI_SHA256, expiredAt=gate.ORIGINAL_SERVICE_END,
                feeInputsSha256=sha256(canonical(fees)).hexdigest(), issuerRefusalExit=1,
                successorCompared=release is not None, successorRelease=release,
                successorCommit=bundle.SOURCE if release is not None else None,
                activationAllowed=False, signingAuthorized=False, **extra)
