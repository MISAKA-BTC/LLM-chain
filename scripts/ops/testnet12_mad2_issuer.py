"""One-shot handlers for authenticated local execution on controlled T12 hosts.

Only model-dispatch may stage a verified successor. No listener, direct broadcast or fee database. The operator
supplies deployment pins separately from requests, via the existing authenticated
session. Use owners.collect and reservation.reserve on the controller.
"""
from contextlib import closing
import os
from pathlib import Path
import stat
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace

from review_smol_committee_terms import verify_review
import smol_admission_carriers as carriers
import testnet12_mad2_bundle as bundle
from testnet12_mad2_service_reader import inspect_service
from testnet12_mad2_payments import canonical, document, gate, private_directory, require, PAYER, sync_directory, virtual_parents, FIRST_HOLD
from testnet12_mad2_reservation import issue
from testnet12_mad2_fee_probe import check_tip_fees
from testnet12_mad2_seats import BONDS, CUSTODY, HOSTS
from testnet12_ordinary_service import PORTS
from palw_devnet_spent import pinned_carriage

UNITS = dict(zip(HOSTS, (bundle.launch.IBM, "misaka-t12-seat5.service", "misaka-t12-seat7.service",
                         bundle.launch.RELAY), strict=True))
MANIFEST = bundle.launch.NEW / f"mad2-seats-{carriers.SERVICE_MANIFEST}.json"
CANDIDATE = bundle.PACKET.parents[2] / f"smol-{carriers.CANDIDATE}.json"


def stage_public_inputs(raw, binary, digest, source):
    """Offline candidate and roster inspection. Never overwrite or install a transaction."""
    private_directory(CANDIDATE.parent)
    bundle.launch.check_file(MANIFEST, carriers.SERVICE_MANIFEST)
    bundle.launch.check_file(binary, digest, source)
    with TemporaryDirectory(dir=CANDIDATE.parent) as temp:
        root = Path(temp)
        candidate, plan = root / "candidate", root / "inspection"
        with candidate.open("xb") as stream:
            stream.write(raw)
            stream.flush()
            os.fsync(stream.fileno())
        data = carriers.pinned_candidate(candidate)
        require(data["network"] == "testnet-12" and data["classId"] == carriers.CLASS
                and data["inventoryRoot"] == carriers.INVENTORY, "wrong model candidate")
        rows = [dict(kind=kind, label=kind, path=str(path)) for kind, path in
                (("model_candidate", candidate), ("ballot_manifest", MANIFEST))]
        network = dict(network="testnet-12", genesis=carriers.TESTNET12_GENESIS)
        plan.write_bytes(canonical(dict(network, inputs=rows)))
        result = document(subprocess.check_output(
            [str(binary), "--network", "testnet-12", "mining", "inspect-paid-inputs", "--manifest", str(plan)],
            cwd=root, env={"HOME": str(root), "PATH": "/usr/bin:/bin"}, stdin=subprocess.DEVNULL, timeout=30))
        require(bundle.same(result, dict(network, scope="offline_paid_inputs", signaturesCreated=0,
                transactionsSubmitted=0, ok=True, inputs=[dict(label=r["label"], path=r["path"], ok=True,
                                                               error=None) for r in rows])), "wrong CLI inspection")
        bundle.launch.check_file(binary, digest, source)
        bundle.launch.check_file(MANIFEST, carriers.SERVICE_MANIFEST)
        bundle.launch.check_file(candidate, carriers.CANDIDATE)
        candidate.chmod(0o600)
        try:
            os.link(candidate, CANDIDATE)
        except FileExistsError:
            pass
    bundle.launch.check_file(CANDIDATE, carriers.CANDIDATE)
    sync_directory(CANDIDATE.parent)
    return dict(candidate=carriers.CANDIDATE, roster=carriers.SERVICE_MANIFEST, source=source,
                signaturesCreated=0, transactionsSubmitted=0)


def owner_path(host, slot):
    require(type(slot) is int and 0 <= slot < len(BONDS) and host == HOSTS[CUSTODY[slot]], "wrong owner host")
    return Path(f"/etc/misaka/t12/t12-bond-{BONDS[slot]}.key")


def custody(path):
    meta = path.lstat()
    require(path.resolve(strict=True) == path and stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1
            and meta.st_uid == 0 and not meta.st_mode & 0o077 and meta.st_size in (32, 64, 65, 66), "unexpected key metadata")


def execute(host, pins, expected, action, raw, *, prepared=None):
    """expected is the host's observation from the four-service signing point."""
    req = document(raw)
    unit = UNITS[host]
    tip = req["tip"]
    require(gate.digest64(tip) and expected["unit"] == unit, "wrong endpoint or tip")
    if action == "owner":
        require(set(req) == {"slot", "tip", "message"} and gate.digest64(req["message"]), "wrong owner request")
        owner = owner_path(host, req["slot"])
    elif action == "ballot":
        require(type(req["slot"]) is int and HOSTS.index(host) == req["slot"], "wrong model ballot seat")
    elif action in ("issue", "model-prior", "model-fees", "model-dispatch", "assignment", "assignment-submit"):
        require(unit == bundle.launch.IBM, "wrong fee host")
    else:
        require(action == "review" and set(req) == {"tip"}, "unknown committee operation")

    def verify():
        current = inspect_service(unit, pins, expected, prepared)
        require(bundle.same(current, expected), "changed service or release")
        bundle.launch.check_file(MANIFEST, carriers.SERVICE_MANIFEST)

    verify()
    port = PORTS[unit]
    profile = bundle.launch.NEW / f"mad2-{expected['profileSha256']}.json"
    with closing(carriers.WsRpc(port=port, timeout=60)) as rpc, TemporaryDirectory() as temp:
        directory = Path(temp).resolve(strict=True)
        release = directory / "release.json"
        release.write_bytes(canonical(pins["release"]))
        args = SimpleNamespace(stage="enrollment", db=None, cli=bundle.ROOT / "misaka", borsh_port=port-1,
                               override_params_file=profile, mad2_release=release, manifest=MANIFEST,
                               bond_consent_transaction=None)
        dag = carriers.synced_dag_info(rpc)
        require(dag["sink"] == tip and dag["network"] == "testnet-12", "stale committee request")

        parents = virtual_parents(dag)
        args.enrollment_parents = parents

        def check_current_tip():
            current = carriers.synced_dag_info(rpc)
            require(current["network"] == "testnet-12" and current["sink"] == tip
                    and gate.uint(current["virtualDaaScore"]) and current["virtualDaaScore"] == dag["virtualDaaScore"]
                    and virtual_parents(current) == parents,
                    "tip moved; retain native records")

        if action in ("owner", "issue"):
            require(not os.path.lexists(bundle.PACKET.parent.parent / FIRST_HOLD), "retained first enrollment hold")
        if action == "issue":
            require(not os.path.lexists(bundle.PACKET.parent.parent / "first-signed-pair.json"),
                    "completed first pair, recover the original reservation")
        if action in ("review", "owner", "issue"):
            check_tip_fees(rpc, tip, dag["virtualDaaScore"])
        if action == "model-prior":
            from testnet12_mad2_model_dispatch import prior_check
            require(dag["virtualDaaScore"] < req["deadline"], "model predecessor term expired")
            reply = prior_check(expected, rpc, req)
        elif action == "ballot":
            from testnet12_mad2_ballots import sign_local
            cli = carriers.EnrollmentCli(args, directory)
            require(cli.first and cli.first["activation_daa"] == expected["activationDaa"], "wrong voting profile")
            manifest, candidate = directory / "seats.json", directory / "candidate.json"
            carriers.freeze_file(MANIFEST, (carriers.SERVICE_MANIFEST,), manifest)
            carriers.freeze_file(CANDIDATE, (carriers.CANDIDATE,), candidate)
            reply = sign_local(host, rpc, cli, req, manifest, candidate)
        elif action in ("issue", "model-fees", "model-dispatch", "assignment", "assignment-submit"):
            if action not in ("model-dispatch", "assignment-submit"):
                custody(Path(PAYER))
            args.carriage = directory / "carriage"
            with args.carriage.open("xb") as stream:
                page = pinned_carriage(rpc, tip, stream)
            args.parent, args.state_root = page["parent"], page["root"]
            args.header = carriers.block(rpc, tip)["header"]["palwStateRoot"]
            require(args.header == args.state_root, "wrong committed parent")
            args.candidate = CANDIDATE
            bundle.launch.check_file(args.candidate, carriers.CANDIDATE)
            if action == "model-dispatch":
                from testnet12_mad2_model_dispatch import install
                return install(host, expected, args, rpc, req, directory, verify=verify)
            if action == "assignment-submit":
                from testnet12_mad2_assignment import issue as issue_assignment
                require(set(req) == {"tip", "original", "submission"} and req["original"]["tip"] == tip
                        and req["original"]["reopenOnly"] is True and isinstance(req["submission"], dict),
                        "invalid first assignment submission")
                reply = issue_assignment(args, rpc, req["original"], directory, expected, verify, submission=req["submission"])
            elif action == "assignment":
                from testnet12_mad2_assignment import issue as issue_assignment
                reply = issue_assignment(args, rpc, req, directory, expected, verify)
            elif action == "model-fees":
                from testnet12_mad2_model_fees import issue as issue_model
                from testnet12_mad2_model_dispatch import verify_fee_predecessor

                prior_sha256 = req.pop("priorSha256", None)

                def before_fee():
                    verify()
                    verify_fee_predecessor(expected, req, rpc, prior_sha256)

                reply = issue_model(args, rpc, req, directory, expected=expected, verify=before_fee)
            else:
                verify()
                check_current_tip()
                reply = issue(args, rpc, raw)
        else:
            cli = carriers.EnrollmentCli(args, directory)
            require(cli.first and cli.first["activation_daa"] == expected["activationDaa"], "wrong committee term")
            manifest = directory / "seats.json"
            carriers.freeze_file(MANIFEST, (carriers.SERVICE_MANIFEST,), manifest)
            common = ["--manifest", str(manifest)]
            review = document(subprocess.check_output(cli.pinned_command("review-mad2-service-bonds", tip) + common))
            verify_review(expected["activationDaa"], manifest.read_bytes(), review)
            if action == "owner":
                slot = req["slot"]
                require(review["seats"][slot]["message"] == req["message"], "wrong approved message")
                custody(owner)
                command = cli.pinned_command("sign-mad2-service-bond", tip) + common + [
                    "--slot", str(slot), "--approved-message", req["message"], "--owner-seed", str(owner)]
                verify()
                check_current_tip()
                signed = document(subprocess.check_output(command, stdin=subprocess.DEVNULL))
                require(signed["slot"] == slot and signed["message"] == req["message"], "wrong signed response")
                reply = canonical(signed)
            else:
                reply = canonical(review)
        check_current_tip()
    verify()
    return reply
