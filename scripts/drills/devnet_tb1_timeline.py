"""Read-only, one election. Never infer a signature or a retry permit from missing data."""
import argparse
import json
import re
from pathlib import Path

from devnet_tb1_handover import departures, identity, snapshot
from devnet_verification import require, unique


KEY = re.compile(r"\[palw-tb1-holder\] KEY assignment=([0-9a-f]{128}) seat=([0-3]) state=(\w+)(.*)")
ORIGINAL = re.compile(r" tip=([0-9a-f]{128}) restored=(true|false)")
SUBMIT = re.compile(r" tx=([0-9a-f]{128}) tip=([0-9a-f]{128}) relay=(true|false) offline=(true|false)")


def local_events(lines, assignment):
    """Whitelist only the public fields emitted by the holder, never copy raw log text."""
    for line in lines:
        row = KEY.search(line.rstrip())
        if row is None or row[1] != assignment:
            continue
        state, suffix = row[3], row[4]
        event = dict(seat=int(row[2]), state=state)
        if state == "LocalSubmissionAccepted":
            fields = SUBMIT.fullmatch(suffix)
            require(fields and identity(fields[1]) and identity(fields[2]), "invalid local submission")
            event.update(transactionId=fields[1], tip=fields[2], relay=fields[3] == "true", offline=fields[4] == "true")
        elif state == "SignedOriginal":
            fields = ORIGINAL.fullmatch(suffix)
            require(fields and identity(fields[1]), "invalid saved original")
            event.update(tip=fields[1], restored=fields[2] == "true")
        else:
            require(not suffix and state in ("OwnerUnsigned", "SigningStarted"), "unknown local observation")
        yield event


def timeline(views, lines=()):
    """Views in observer order, even on DAA rollback. Logs have no global clock."""
    previous = None
    seats = [dict(seat=i, selected=[], departedAt=[], local=[]) for i in range(4)]
    observations = []
    for view in views:
        row = snapshot(view)
        tip = view["selectedTip"]
        if previous is not None:
            for i in departures(previous, view):
                seats[i]["departedAt"].append(tip)
        for i, (block, commitment, blue) in row["accepted"].items():
            seats[i]["selected"].append(dict(tip=tip, block=block, blueScore=blue, commitment=commitment))
        observations.append(dict(tip=tip, daa=view["nowDaa"], stage=view["currentGeneration"]["stage"],
                                 missingSeats=sorted(set(range(4)) - row["accepted"].keys()),
                                 insufficientForPending=row["insufficient"]))
        previous = view
    require(previous is not None, "missing committee observations")
    assignment = row["lineage"][3]
    for event in local_events(lines, assignment):
        seats[event["seat"]]["local"].append(event)
    for seat in seats:
        i = seat["seat"]
        seat["operator"], seat["bond"] = row["seats"][i]
        seat["selectedNow"] = i in row["accepted"]
        # Detached signers can retain records even if this host saw no completion.
        states = {e["state"] for e in seat["local"]}
        seat["originalObserved"] = "SignedOriginal" in states
        seat["submissionObserved"] = "LocalSubmissionAccepted" in states
    # KEY logs lack a signed election block. They cannot prove which branch
    # accepted a transaction even if assignment and seat match.
    return dict(assignment=assignment, resultBlock=row["lineage"][4], localScope="assignmentAndSeatOnly",
                certificateDeadlineExclusiveDaa=row["end"], observations=observations,
                seats=seats, diagnosticOnly=True, signingAuthorized=False, resendAuthorized=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("views", type=Path, nargs="+", help="palwTb1Committee JSON in observation order")
    parser.add_argument("--holder-log", type=Path, action="append", default=[], help="optional plain holder log")
    args = parser.parse_args()

    def lines():
        for path in args.holder_log:
            with path.open(encoding="utf-8") as source:
                yield from source

    try:
        result = timeline((json.loads(p.read_bytes(), object_pairs_hook=unique) for p in args.views), lines())
    except (KeyError, TypeError, ValueError, OSError, RuntimeError) as exc:
        parser.exit(1, f"unusable TB1 observation ({type(exc).__name__})\n")
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
