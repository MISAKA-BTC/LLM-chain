"""Audit a four-node private-clock startup segment from its original JSONL file.

Count selected children, never clock commands, relay retries or assumed DAA
seconds. The result is diagnostic only and cannot mark a Devnet case PASS.
"""
import argparse
import collections
import hashlib
import json
from pathlib import Path
import re
import sys

from devnet_verification import unique, require
from protected_claim_observation import hash64


def number(value):
    require(type(value) is int and 0 <= value < 2**64, "invalid unsigned value")
    return value


def check_point(row):
    hash64(row["sink"])
    for name in ("blue", "timestamp", "daa", "virtual"):
        number(row[name])
    require(row["virtual"] >= row["daa"], "invalid virtual DAA")


def audit(after, rows, *, live=False, opening=None):
    header, start, *rest = rows
    build = after["build"]
    require(after["network"] == "devnet-1" and build["privateIntegrationClock"] is True
            and header["privateClock"] is True and header["publicMeasurement"] is False
            and re.fullmatch("[0-9a-f]{40}", header["commit"]) and header["commit"] == build["sourceCommit"]
            and hash64(header["genesis"]) == after["genesis"] and header["rulesId"] == after["tb1Generation"]["id"],
            "private clock, source, Genesis or generation differs")
    peers = header["peers"]
    epochs = start["importEpochs"]
    require(isinstance(peers, list) and all(isinstance(v, str) and v.strip() for v in peers)
            and len(set(peers)) == len(peers) == 4 and isinstance(epochs, list) and len(epochs) == 4,
            "four peer identities and import epochs required")
    for epoch in epochs:
        number(epoch)
    first = before = start["initial"]
    check_point(first)
    if first["blue"] == 0:
        require(first["sink"] == header["genesis"], "unexpected genesis parent")
    seen = {first["sink"]}
    deltas = collections.Counter()
    blue = collections.Counter()
    approvals = retries = carried = 0
    clock_moved = False
    without_command = 0
    stamp = number(start["requestedMs"])
    premine = None
    start_ns = previous_ns = number(start["whenNs"])
    last_ns = first_child_ms = first_child_ns = None
    for record in rest:
        ns = number(record["whenNs"])
        require(ns >= previous_ns, "backwards wall clock")
        previous_ns = ns
        kinds = set(record) & {"permittedParent", "startupAttempt", "child", "final"}
        require(len(kinds) == 1, "ambiguous or unknown startup event")
        if "permittedParent" in record:
            require(number(record["clockAcknowledged"]) == 4 and record["permittedParent"] == before["sink"]
                    and number(record["virtualDaa"]) == before["virtual"], "wrong parent or missing clock acknowledgement")
            approvals += 1
            require(number(record["requestedMs"]) > stamp, "clock command did not advance")
            stamp = record["requestedMs"]
            clock_moved = True
        elif "startupAttempt" in record:
            require(record["startupAttempt"]["genesis"] == header["genesis"], "foreign startup attempt")
            retries += 1
        elif "child" in record:
            child = record["child"]
            check_point(child)
            # Startup.beat checks the fleet before advancing the clock. A
            # selected child can arrive under its grant without a new command.
            require(number(record["requestedMs"]) == stamp, "unacknowledged clock change")
            without_command += int(not clock_moved)
            require(child["parent"] == before["sink"] and child["parents"] == [before["sink"]]
                    and child["sink"] not in seen and child["blue"] > before["blue"]
                    and child["daa"] == before["virtual"] and number(child["algo"]) == 8
                    and child["timestamp"] > before["timestamp"] and number(child["transactions"]) >= 1,
                    "detached, repeated or non-heartbeat transition")
            if first_child_ms is None:
                first_child_ms, first_child_ns = child["timestamp"], ns
            seen.add(child["sink"])
            deltas[child["daa"] - before["daa"]] += 1
            blue[child["blue"] - before["blue"]] += 1
            carried += child["transactions"] - 1
            before, last_ns, clock_moved = child, ns, False
        else:
            final = record["final"]
            require(premine is None and not clock_moved and final["privateClock"] is True and final["publicMeasurement"] is False
                    and number(final["matchingSyncedPeers"]) == 4 and number(final["blocks"]) == len(seen)-1
                    and final["selected"] == before and before["daa"] == number(header["targetDaa"])
                    and len(seen)-1 <= number(header["maxBlocks"]),
                    "incomplete or mismatched terminal checkpoint")
            premine = before
    count = len(seen)-1
    # Startup.advance() emits its final at the premine cut. The reviewed
    # driver continues using the same stream up to the separate funding cut.
    if opening is not None:
        cut = opening["observations"]["cut"]
        require(premine is not None and not clock_moved and opening["point"] == before
                and number(cut["matchingPeers"]) == 4 and cut["selected"] == before["sink"]
                and cut["virtualParents"] == [before["sink"]] and number(cut["virtualDaa"]) == before["virtual"]
                and number(cut["blue"]) == before["blue"] and number(cut["daa"]) == before["daa"],
                "funding cut does not match final selected child")
    else:
        require(live and (premine is not None or count <= number(header["maxBlocks"])), "no terminal funding checkpoint")
    require(count > 0, "no confirmed children")
    return dict(genesis=header["genesis"], commit=header["commit"], peers=peers, importEpochs=epochs,
                privateClock=True, publicMeasurement=False, closed=opening is not None, premine=premine, initial=first, last=before,
                heartbeats=count, withoutClockCommand=without_command, extraTransactions=carried, clockCommands=approvals, startupAttempts=retries,
                stationaryDaa=deltas[0], daaAdvance=before["daa"]-first["daa"], daaSteps=dict(deltas), blueSteps=dict(blue),
                childIntervals=count-1, firstToLastChildHeaderMs=before["timestamp"]-first_child_ms,
                firstToLastChildDriverNs=last_ns-first_child_ns,
                headerElapsedMs=before["timestamp"]-first["timestamp"], driverElapsedNs=last_ns-start_ns)


def read_segment(directory, file, *, live=False):
    require(file.resolve().parent == (directory / "run").resolve() and not file.is_symlink()
            and re.fullmatch(r"progress-[0-9]+\.jsonl", file.name), "expected original startup journal")
    profile = (directory / "after.json").read_bytes()
    raw = file.read_bytes()
    require(raw.endswith(b"\n"), "incomplete event, retry observation")
    opening = None if live else (directory / "opening.json").read_bytes()
    data = audit(json.loads(profile, object_pairs_hook=unique),
                 [json.loads(line, object_pairs_hook=unique) for line in raw.splitlines()], live=live,
                 opening=None if live else json.loads(opening, object_pairs_hook=unique))
    return dict(data, openingSha256=hashlib.sha256(opening).hexdigest() if opening is not None else None,
                journalSha256=hashlib.sha256(raw).hexdigest(), journalBytes=len(raw),
                profileSha256=hashlib.sha256(profile).hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("file", type=Path)
    parser.add_argument("--live", action="store_true", help="allow an incomplete segment with explicitly marked partial results")
    args = parser.parse_args()
    print(json.dumps(read_segment(args.directory, args.file, live=args.live), sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, IndexError) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
