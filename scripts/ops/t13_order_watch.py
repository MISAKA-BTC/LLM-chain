"""Compare reversible order and wallet observations on pinned, local paid Devnet peers."""
import argparse
from concurrent.futures import ThreadPoolExecutor, wait
from contextlib import closing
import json
from pathlib import Path
import re
import sys
import time

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import identity
from protected_claim_observation import hash64, require, unsigned

VIEW = "moe3-continuous-order-v1"
OPEN = {"resting", "partial"}
TERMINAL = {"filled", "cancelled", "expired", "self-match-prevented"}


def unique(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate JSON field")
    return obj


def amount(text, bits=64):
    require(isinstance(text, str) and len(text) <= 39 and re.fullmatch("0|[1-9][0-9]*", text)
            and int(text) < 1 << bits, "invalid unsigned decimal")
    return int(text)


def check_state(row, order, elapsed):
    require(row["orderId"] == order and row["settlement"] == "provisional"
            and type(row["buy"]) is bool, "wrong order or settlement")
    hash64(row["owner"])
    hash64(row["model"])
    status = row["status"]
    require(status in OPEN | TERMINAL, "unknown order status")
    tick = amount(row["tick"], 32)
    lot = amount(row["lotAtoms"], 128)
    lots, filled, left = (amount(row[k]) for k in ("lots", "filledLots", "remainingLots"))
    require(tick and lot and 0 <= filled <= lots and lots > 0 and
            (status == "filled") == (filled == lots), "invalid filled quantity")
    if status in OPEN:
        require(left == lots - filled and (status == "partial") == (filled > 0), "invalid open order")
        amount(row["expiresMs"])
        amount(row["deadlineDaa"])
    else:
        require(not left and row["expiresMs"] is None and row["deadlineDaa"] is None, "terminal order still open")
    cash, tokens = amount(row["heldSompi"]), amount(row["heldAtoms"], 128)
    refund, released = amount(row["releasedSompi"]), amount(row["releasedAtoms"], 128)
    gross = amount(row["grossSompi"])
    require(amount(row["burnSompi"]) + amount(row["creatorSompi"]) <= gross, "invalid cumulative fees")
    if row["buy"]:
        require(cash == left * tick * 100 and not tokens and not released
                and gross + refund + cash == lots * tick * 100, "buy reservation mismatch")
    else:
        require(tokens == left * lot and not cash and not refund
                and released == (lots - filled - left) * lot, "sell reservation mismatch")
    amount(row["walletAtoms"], 128)  # already debited; never subtract the hold again
    require(amount(row["marketMaxStepMs"]) > 0 and
            sum(amount(row[k]) for k in ("marketOriginElapsedMs", "marketElapsedMs", "marketLagMs")) == elapsed,
            "market and carrier clocks differ")


def decode(reply, pin, tip, order):
    require(reply["available"] is True and type(reply["found"]) is bool, "unavailable order view")
    text = reply["viewJson"]
    require(isinstance(text, str) and len(text.encode()) <= 524288, "response too large")
    doc = json.loads(text, object_pairs_hook=unique)
    require(type(doc["version"]) is int and doc["version"] == 1 and doc["kind"] == VIEW
            and doc["readOnly"] is True and doc["found"] is reply["found"]
            and doc["genesis"] == pin["genesis"] and doc["consensusParamsId"] == pin["params"]
            and doc["consensusScheduleId"] == pin["schedule"] and doc["selectedBlock"] == tip
            and doc["orderId"] == order and amount(doc["selectedDaa"]) == unsigned(reply["nowDaa"])
            and amount(doc["importEpoch"]) == unsigned(pin["importEpoch"]), "unbound observation")
    hash64(doc["nativePostStateRoot"])
    amount(doc["selectedBlue"])
    elapsed = amount(doc["rateClockElapsedMs"])
    require(amount(doc["rateClockAbsoluteMs"]) >= elapsed, "carrier clock before origin")
    if doc["found"]:
        check_state(doc["state"], order, elapsed)
    else:
        require(doc["state"] is None, "absent observation leaked data")
    # Import generations belong to each node, never to a cross-peer vote.
    return {k: doc[k] for k in ("genesis", "consensusParamsId", "consensusScheduleId", "selectedBlock",
            "selectedDaa", "selectedBlue", "nativePostStateRoot", "rateClockElapsedMs", "rateClockAbsoluteMs",
            "orderId", "found", "state")}


def read(peer, genesis, order):
    dag = peer.call("getBlockDagInfo")
    require(re.fullmatch("devnet(-[0-9]+)?", dag["network"]), "requires Devnet")
    tip = hash64(dag["sink"])
    pin = identity(peer)
    require(pin["genesis"] == genesis, "unexpected Devnet genesis")
    reply = peer.call("getPalwFenceSchedule", dict(view=VIEW, key=f"{tip}/{order}"))
    doc = decode(reply, pin, tip, order)
    require(identity(peer) == pin, "peer or import changed")
    after = peer.call("getBlockDagInfo")
    require(after["network"] == dag["network"] and after["sink"] == tip, "tip changed")
    return pin["peer"], dag["network"], doc


def observe(port, genesis, order, timeout):
    with closing(WsRpc(port=port, timeout=timeout)) as peer:
        return read(peer, genesis, order)


def compare(rows):
    require(len(rows) >= 2 and len({peer for peer, _, _ in rows}) == len(rows), "distinct peers required")
    _, network, first = rows[0]
    require(all(net == network and doc == first for _, net, doc in rows), "different observations")
    return first


def watch(ports, genesis, order, samples, period_ms, emit, reader=observe):
    hash64(genesis)
    hash64(order)
    require(2 <= len(ports) <= 8 and len(set(ports)) == len(ports)
            and all(0 < p <= 65535 for p in ports), "need 2 to 8 distinct local ports")
    require(1 <= samples <= 86400 and 100 <= period_ms <= 60000, "invalid sampling window")
    # One generation in flight. Any result replaces the WHOLE earlier display,
    # including on a lower-DAA branch. Never carry a balance across a failed read.
    with ThreadPoolExecutor(max_workers=len(ports)) as pool:
        for seq in range(1, samples + 1):
            started = time.monotonic_ns()
            jobs = [pool.submit(reader, p, genesis, order, period_ms / 1000) for p in ports]
            event = dict(sequence=seq, action="withdraw", orderId=order, observation=None, reason="deadline")
            try:
                _, pending = wait(jobs, timeout=max(0, period_ms / 1000 - (time.monotonic_ns() - started) / 1e9))
                if not pending:
                    doc = compare([job.result() for job in jobs])
                    event.update(action="replace" if doc["found"] else "not-observed", observation=doc, reason=None)
            except (OSError, RuntimeError):
                event["reason"] = "rpc-unavailable"
            except (ValueError, TypeError, KeyError, OverflowError, IndexError, AttributeError):
                event["reason"] = "inconsistent-or-invalid"
            elapsed = (time.monotonic_ns() - started) // 1000
            if elapsed >= period_ms * 1000:
                event.update(action="withdraw", observation=None, reason="deadline")
            emit(dict(event, readUs=elapsed, validForUs=period_ms * 1000 - elapsed if event["action"] == "replace" else 0))
            if seq < samples:
                # Drain late work before issuing another generation on the same ports.
                for job in jobs:
                    job.exception()
                time.sleep(max(0, (period_ms * 1_000_000 - (time.monotonic_ns() - started)) / 1e9))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--genesis", required=True)
    parser.add_argument("--order", required=True)
    parser.add_argument("--samples", type=int, default=1)
    parser.add_argument("--period-ms", type=int, default=1000)
    parser.add_argument("ports", type=int, nargs="+")
    args = parser.parse_args()
    watch(args.ports, args.genesis, args.order, args.samples, args.period_ms,
          lambda row: print(json.dumps(row, separators=(",", ":")), flush=True))
