"""Prepare a short isolated paid Final observation, without starting a worker.

init BASE OUT --reader FIXTURE [--session NAME] creates OUT/launch.json and
OUT/ledger.json. interrupt LEDGER --reason TEXT --resume TEXT [--manual]
writes a separate closed snapshot in the same evidence directory. Neither
operation performs or replaces the native deployment and authority checks.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import sys
from tempfile import NamedTemporaryFile

from devnet_verification import require, text, unique
from devnet_network_parity import digest
from protected_claim_observation import hash64, unsigned
from tb1_paid_limits import durations
from tb1_recovery_request import GENESIS
import tb1_session

# Observer or implementation entry points, not claims that a driver for every
# scenario is available. Preserve each exact criterion from verification-46.
ENTRY = {
    "A01": "paid_autonomous_four.py", "A02": "tb1_ready_peers.py", "A03": "mine-paid-series",
    "A04": "t12_paid_final.py / t12_paid_replay.py", "A05": "paid_devnet_checkpoint_four.py / 8台の原本",
    "A06": "testnet12_lifecycle_preflight.py", "A07": "devnet_tb1_timeline.py",
    "A08": "paid_cycle_capacity.py", "A09": "devnet_tb1_handover.py", "A10": "tb1_role_inventory.py",
    "A11": "tb1_role_release_observation.py", "A12": "tb1_independent_lease.py",
    "A13": "paid_devnet_archival_readback.py / paid_devnet_resume.py",
    "B01": "paid_model_admission_fleet.py / t12_paid_final.py", "B02": "paid_fleet_slots.py",
    "B03": "paid_model_admission_fleet.py / paid_submission/capital.rs", "B04": "paid_autonomous_four.py",
    "B05": "mine-paid-series / paid_submission/follow_on.rs", "B06": "tb1_outage_final.py",
    "B07": "common_role/handover/restart/ledger.rs", "B08": "paid_submission/registration_resume.rs",
    "B09": "follow-paid-claim / paid_submission/selected_replay.rs", "B10": "palw_devnet_court_readback.py",
    "B11": "palw_gc2 / palw_devnet_court_readback.py", "B12": "tb1_resume_claim.py",
    "B13": "paid_devnet_archival_readback.py", "B14": "devnet_resource_report.py",
    "B15": "paid_inference_timing.py / devnet_heartbeat_report.py",
    "C01": "paid_submission/selected_award.rs", "C02": "review-continuous-awards",
    "C03": "paid_mature_checkpoint.py / paid_model_settlement.py", "C04": "paid_moe3_service.py",
    "C05": "paid_session_rewards.py / mine-paid-series", "C06": "paid_model_settlement.py",
    "C07": "paid_session_rewards.py / palw_devnet_court_readback.py",
    "D01": "auction_stage.py", "D02": "auction_round.py", "D03": "auction_payments.py",
    "D04": "compare_market_load.py", "D05": "auction_mdc.py / RateClock",
    "D06": "palw_model_market_v1/moe3/trade.rs", "D07": "paid_native_pq_account.py / paid_falcon_wallet.py",
    "D08": "palw_devnet_court_readback.py", "D09": "auction_visibility.py / Wallet / Explorer",
    "D10": "palw_devnet_studio.py / CLI / Wallet / WASM", "D11": "devnet_network_parity.py",
    "intent": "common_role/intent/succession.rs", "promotion": "common_role/promotion.rs",
    "handover": "common_role/handover/conditional.rs", "recovery": "common_role/handover/restart/succession.rs",
    "halt": "common_role/handover/restart/ledger.rs", "restore": "qf1_terminal_court/succession.rs",
}

SHORT_GAPS = {
    "B01": ("短時間枠の有償対象はSmolLM2のみ", "BASEを除く認可済み6モデルの独立原資・署名・予約を揃えた会期"),
    "C05": ("全体7,200秒では無人12時間に未達", "同一固定候補で43,200秒を連続観測できる長期会期"),
    "D05": ("短時間枠では12合意時間を未確認", "RateClockの12合意時間・360周期を同一会期で観測"),
}


def _encode(row):
    return (json.dumps(row, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode()


def _pinned(entry):
    from paid_autonomous_four import checked_file
    return json.loads(checked_file(entry).read_bytes(), object_pairs_hook=unique)


def _scope(plan):
    from paid_autonomous_four import checked_file, sha256_file
    require(not any(k in plan for k in ("firstPaidFinal", "longRunLimits", "fleetRegistry", "selectedInputsSha256"))
            and plan["clock"] == {"mode": "wall"}, "expected unconfigured short wall-clock manifest")
    require(plan.get("network", "devnet-1") == "devnet-1" and hash64(plan["genesis"]) != GENESIS,
            "isolated paid Devnet only")
    topology = _pinned(plan["topology"])
    network, wire, sha, economics = topology["profile"]
    require(network == "devnet-1" and isinstance(topology["node"], list) and len(topology["node"]) == 8
            and sha == plan["manifestSha256"] == sha256_file(wire)
            and plan["releaseProfileSha256"] == sha256_file(economics), "different eight-node Devnet profile")
    for key in ("tb1Generation", "roleReleaseV2", "paidFalcon"):
        require(plan.get(key) == topology.get(key), "different profile pins")
    require(plan.get("paidFalcon") is None, "unsupported short Final reader profile")
    for key in ("nodeBinary", "workerBinary"):
        checked_file(plan[key])
    require(all(digest(plan[k]) for k in ("consensusParamsId", "consensusScheduleId")), "invalid consensus pins")
    limits = set()
    for worker in plan["workers"]:
        if worker["command"] == "mine-paid-series":
            continue
        require(worker["command"] == "follow-paid-claim", "unexpected worker")
        grant = _pinned(worker["request"])["operation"]
        if grant["stage"] == "award":
            authority = grant["source_authority"]
            total = unsigned(authority["session_max_requests"])
            require(0 < unsigned(authority["max_requests"]) <= total <= 3, "wrong award request cap")
            limits.add(total)
    require(len(limits) == 1, "expected shared award cap")
    return limits.pop()


def _publish(path, raw, review):
    # Keep relative evidence paths intact while validating. Link only once,
    # refusing an existing record, a symlink or a concurrent creator.
    with NamedTemporaryFile(dir=path.parent) as stream:
        stream.write(raw)
        stream.flush()
        os.fsync(stream.fileno())
        temporary = Path(stream.name)
        result = review(temporary)
        os.link(temporary, path)
    return result


def init(base, out, reader, *, session=None):
    original = base.read_bytes()
    plan = json.loads(original, object_pairs_hook=unique)
    require(type(plan) is dict and (session is None or plan.get("session", session) == session),
            "different launch session")
    if session is not None:
        plan["session"] = session
    require(text(plan.get("session")), "provide --session for an unnamed manifest")
    limit = _scope(plan)
    ledger = tb1_session.create(plan["session"], plan["sourceCommit"], plan["nodeBinary"]["sha256"])
    reader = reader.resolve(strict=True)
    require(reader.is_file() and reader.stat().st_size > 0, "missing Final reader")
    from paid_autonomous_four import sha256_file
    plan["firstPaidFinal"] = dict(selectedSeries=True, preparationSeconds=3000, sessionSeconds=7200,
                                  dedicatedEstimateSompi=5_554_025, reader=dict(path=str(reader), sha256=sha256_file(reader)))
    durations(plan)
    from tb1_selected_series import targets, target_digest
    plan["selectedInputsSha256"] = target_digest(targets(plan, fresh=True, planning=True))
    launch = _encode(plan)
    ledger["launchSha256"] = sha256(launch).hexdigest()
    ledger["sourceManifestSha256"] = sha256(original).hexdigest()
    ledger["profile"] = (f'{plan["sourceCommit"]} devnet-1 genesis={plan["genesis"]} '
                         f'params={plan["consensusParamsId"]} schedule={plan["consensusScheduleId"]} '
                         f'launch={ledger["launchSha256"]} wall 1x 8台 SmolLM2-1.7B 2 Job 報酬要求合計最大{limit}件 '
                         '専用手数料見積5,554,025 sompi 準備最大3,000秒を含む全体7,200秒以内')
    owner = {case: spec["file"] for spec in ledger["suites"].values() for case in spec["cases"]}
    for row in ledger["cases"] + ledger["tb1"]:
        case = row["id"]
        criterion = row.get("criterion") or "、".join(f"{key}={value}" for key, value in row["expected"].items())
        row["plan"] = (f"{ENTRY[case]} で受付時契約・発効点と原期限を固定し、選択親と実測原本を照合。"
                       f"{criterion}。証跡は {owner[case]} から原本を参照し、不一致・未発効・資料不足を合格に含めない。")
        if case in SHORT_GAPS:
            row["result"], row["next"] = SHORT_GAPS[case]
    require(base.read_bytes() == original, "base manifest changed")
    out.mkdir(mode=0o700)
    _publish(out / "launch.json", launch, lambda _: None)
    def review(path):
        require((out / "launch.json").read_bytes() == launch, "changed short launch")
        return tb1_session.ready_for_launch(path, plan, launch_digest=ledger["launchSha256"])
    return _publish(out / "ledger.json", _encode(ledger), review)


def interrupt(path, *, reason, resume, manual=False):
    require(text(reason) and text(resume) and type(manual) is bool, "reason and resumption condition required")
    raw = path.read_bytes()
    data = json.loads(raw, object_pairs_hook=unique)
    launch = (path.parent / "launch.json").read_bytes()
    plan = json.loads(launch, object_pairs_hook=unique)
    require("interruption" not in data and sha256(launch).hexdigest() == data["launchSha256"]
            and (data["session"], data["commit"], data["binarySha256"]) ==
                (plan["session"], plan["sourceCommit"], plan["nodeBinary"]["sha256"])
            and plan["firstPaidFinal"].get("selectedSeries") is True and "longRunLimits" not in plan,
            "different launch or already closed")
    tb1_session.audit(path, ready=True)
    # A snapshot with all NOT_RUN rows must never qualify as a fresh plan.
    data["interruption"] = dict(reason=reason, resume=resume, manualIntervention=manual,
                                launchSha256=data.pop("launchSha256"),
                                sourceLedgerSha256=sha256(raw).hexdigest())
    for row in data["cases"] + data["tb1"]:
        if row["status"] == "PASS":
            if not manual:
                continue
            row["previousStatus"], row["status"] = "PASS", "BLOCKED"
        note = ("手動介入のため診断記録のみ。 " if manual else "中断。 ") + reason
        row["result"] = " ".join(filter(text, (row["result"], note)))
        row["next"] = " ".join(filter(text, (row["next"], resume)))
    require(path.read_bytes() == raw and (path.parent / "launch.json").read_bytes() == launch,
            "session changed during closure")
    return _publish(path.with_name("interrupted.json"), _encode(data), lambda p: tb1_session.audit(p, close=True))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    cmd = parser.add_subparsers(dest="action", required=True)
    start = cmd.add_parser("init")
    start.add_argument("base", type=Path)
    start.add_argument("out", type=Path)
    start.add_argument("--reader", type=Path, required=True)
    start.add_argument("--session")
    stop = cmd.add_parser("interrupt")
    stop.add_argument("ledger", type=Path)
    stop.add_argument("--reason", required=True)
    stop.add_argument("--resume", required=True)
    stop.add_argument("--manual", action="store_true")
    args = parser.parse_args(argv)
    if args.action == "init":
        report = init(args.base, args.out, args.reader, session=args.session)
    else:
        report = interrupt(args.ledger, reason=args.reason, resume=args.resume, manual=args.manual)
    print(json.dumps(dict(report, planningOnly=True, signingAuthorized=False, launchAuthorized=False), ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, OSError, TypeError, RuntimeError) as exc:
        print(f"invalid short session plan: {exc}", file=sys.stderr)
        sys.exit(2)
