"""Observe a live isolated service payment and subsequent worker Job, without controlling either.

Start before maturity. No reconstruction of a missed unspent checkpoint.
A successful observation is not a verdict about worker autonomy or profit.
"""
import argparse
from contextlib import ExitStack, closing
import hashlib
import json
import os
from pathlib import Path
import sys
import time

import devnet_verification
from misaka_wrpc_json import PaidPeerRpc, WsRpcError
from paid_model_admission_fleet import TipMoved
import t13_payment_reuse as reuse
import t13_reinvestment as audit
from t13_market_rewards import hash64, local_fleet, pin, require, resident


def remaining(stop):
    left = stop - time.monotonic_ns()
    if left <= 0:
        raise TimeoutError("observation deadline reached")
    return left / 1_000_000_000


def pending_payment(error, tip):
    """Only retry explicit unavailability of the current read, never a corrupt response."""
    if error.method != "getPalwFenceSchedule" or not isinstance(error.error, dict):
        return False
    text = error.error.get("message")
    if not isinstance(text, str) or len(text) > 8192:
        return False
    try:
        detail = resident.strict_json(text)["misakaRpcErrorV1"]
        return (detail["parent"] == tip and detail["code"] == "NativeUnavailable"
                and detail["retry"] == "AfterStateChange" and detail["message"] in (
                    "expected one authenticated service income event",
                    "payment still immature or reserved",
                    "payment lacks a selected coinbase acceptance",
                    "service income has no maturity point"))
    except (TypeError, KeyError, ValueError, resident.Refusal):
        return False


class TimedPeer:
    def __init__(self, peer, stop):
        self.peer, self.stop = peer, stop

    def call(self, method, params=None):
        remaining(self.stop)
        try:
            response = self.peer.call(method, params)
        except WsRpcError as exc:
            if (params and params.get("view") == reuse.SERVICE and "/job/" not in params["key"]
                    and pending_payment(exc, params["key"].split("/")[0])):
                raise reuse.AwaitingIncome("payment not yet available") from exc
            raise
        remaining(self.stop)
        return response


def publish(path, data, stop):
    """Link complete bytes without replacing an earlier observation."""
    raw = resident.canonical(data) + b"\n"
    require(len(raw) <= 4 << 20, "oversized observation")
    temporary = path.with_suffix(".writing")
    with temporary.open("xb") as out:
        out.write(raw)
        out.flush()
        os.fsync(out.fileno())
        identity = os.fstat(out.fileno())
    remaining(stop)
    os.link(temporary, path, follow_symlinks=False)
    temporary.unlink()
    saved = resident.read_file(path, len(raw), hashlib.sha256(raw).hexdigest())
    require((saved["device"], saved["inode"]) == (identity.st_dev, identity.st_ino),
            "published observation changed")
    return saved


def watch(peers, manifest, args, ledger):
    stop = args.stop_ns
    peers = [TimedPeer(peer, stop) for peer in peers]
    folder = args.output.absolute()
    require(not folder.resolve().is_relative_to(args.service_custody.resolve()), "keep evidence outside worker custody")
    require(len(peers) == (8 if args.eight else 4), "incomplete fleet")
    require(1 <= args.attempts <= 10000 and 1 <= args.interval <= 600, "invalid observation bounds")
    for value in (args.model, args.claim, args.activation, args.service_recipient, args.worker_policy):
        hash64(value)
    require(args.model != reuse.BASE and args.follow_worker, "expected a paid model and worker peer")
    remaining(stop)
    folder.mkdir(mode=0o700)
    prior_path = folder / "unspent.json"
    previous = saved = ids = None
    inputs = (peers, manifest, args.model, args.claim, args.activation)
    worker = args.worker_policy
    recipient = args.service_recipient
    with (folder / "attempts.jsonl").open("xb", buffering=0) as log:
        def emit(status, **fields):
            log.write(resident.canonical(dict(at=time.monotonic_ns(), attempt=attempt, status=status, **fields)) + b"\n")

        for attempt in range(1, args.attempts+1):
            remaining(stop)
            try:
                if ids is None:
                    opening = pin(peers, hash64(peers[0].call("getBlockDagInfo")["sink"]), manifest)
                    ids = [dict(peer=n["peer"], importEpoch=n["importEpoch"]) for n in opening["nodes"]]
                    require(any(n["peer"] == args.follow_worker for n in ids), "worker peer missing at start")
                    emit("opening", nodes=ids, plan=ledger, manifest=manifest["manifestSha256"],
                         stopNs=stop, attempts=args.attempts, intervalSeconds=args.interval)
                if previous is None:
                    result = reuse.collect(*inputs, recipient=recipient, custody=args.service_custody,
                                           worker=worker, expected_nodes=ids)
                    saved = publish(prior_path, dict(result, previousSha256=None), stop)
                    previous = result
                    emit("unspent", sha256=saved["sha256"], block=previous["checkpoint"]["block"])
                else:
                    def check_prior():
                        require(resident.read_file(prior_path, saved["bytes"], saved["sha256"]) == saved,
                                "unspent checkpoint replaced")
                    check_prior()
                    result = audit.follow(*inputs, previous=previous, digest=saved["sha256"],
                                          directory=args.service_custody, worker=worker,
                                          peer_id=args.follow_worker, recipient=recipient)
                    check_prior()
                    current = publish(folder / "follow.json", result, stop)
                    remaining(stop)
                    emit("observed", sha256=current["sha256"], previousSha256=saved["sha256"])
                    return dict(phase=result["phase"], offer=result["workerVerification"]["offer"],
                                previousSha256=saved["sha256"], sha256=current["sha256"], plan=ledger,
                                unattended="not_checked", profitReinvestment="not_checked")
            except (reuse.AwaitingIncome, audit.AwaitingWorker, TipMoved) as exc:
                emit("pending", reason=type(exc).__name__, phase="unspent" if previous is None else "follow")
            except Exception as exc:
                emit("failed", reason=type(exc).__name__)
                raise
            if attempt < args.attempts:
                time.sleep(min(args.interval, remaining(stop)))
    raise TimeoutError("observation attempt limit reached")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("directory", "model", "claim", "activation", "output"):
        parser.add_argument(name, type=Path if name in ("directory", "output") else str)
    for name in ("service-recipient", "worker-policy", "follow-worker", "session"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--service-custody", required=True, type=Path)
    parser.add_argument("--ledger", required=True, type=Path, help="the session's original 46-row preflight plan")
    parser.add_argument("--stop-ns", required=True, type=int, help="existing session cutoff on this host's monotonic clock")
    parser.add_argument("--attempts", required=True, type=int)
    parser.add_argument("--interval", type=int, default=2)
    parser.add_argument("--eight", action="store_true")
    args = parser.parse_args()
    plan = resident.read_file(args.ledger.absolute(), 4 << 20)
    report = devnet_verification.audit(args.ledger, ready=True)
    require(report["session"] == args.session and len(report["groups"]["NOT_RUN"]) == 46
            and resident.read_file(args.ledger.absolute(), plan["bytes"]) == plan,
            "different session or changed initial verification plan")
    manifest, _, ports = local_fleet(args.directory, eight=args.eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1", port, timeout=min(3, remaining(args.stop_ns)))))
                 for port in ports]
        receipt = watch(peers, manifest, args, dict(session=args.session, sha256=plan["sha256"]))
    print(json.dumps(receipt))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ImportError, ValueError, RuntimeError, KeyError, TypeError, AttributeError, IndexError) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
