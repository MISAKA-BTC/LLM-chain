#!/usr/bin/env python3
"""Locate the first conflicting token and check a bounded greedy-decision witness for a pinned Ticket."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import zipfile

from check_decoder_work import require
from export_ticket_tile import export, export_end, export_interior_token, export_logit_program, export_position_token, opening_for_claim, select_opening


MATERIAL = {"program.bin": 1 << 20, "selected.bin": 6519, "challenger.bin": 6519, "answer.path": 32 * 64}


def court_command(args, position, selected, challenger):
    return ["check-decision", *MATERIAL, args.spec, args.attempt, args.ticket, str(position), str(selected), str(challenger)]


def verify_bundle(args, work):
    with args.bundle.open("rb") as stream:
        terminal = {b"PALWEND1": "check-end", b"PALWEOS1": "check-interior-eos"}.get(stream.read(8))
    if terminal:
        return subprocess.run([args.checker, terminal, args.bundle, args.spec, args.attempt, args.ticket]).returncode
    limits = {**MATERIAL, "decision.json": 4096}
    require(args.bundle.stat().st_size <= sum(limits.values()) + 4096, "oversized decision bundle")
    with zipfile.ZipFile(args.bundle) as bundle:
        readout = "readout.json" in bundle.namelist()
        if readout:
            limits = {"tile.bin": 6519, "row.bin": 1 << 20, "readout.json": 4096}
        require(sorted(bundle.namelist()) == sorted(limits), "unexpected decision bundle contents")
        for name, limit in limits.items():
            entry = bundle.getinfo(name)
            require(entry.flag_bits & 1 == 0 and entry.compress_type == zipfile.ZIP_STORED and entry.file_size <= limit, "invalid decision material size or encoding")
            data = bundle.read(entry)
            if name.endswith(".json"):
                description = json.loads(data)
            else:
                (work / name).write_bytes(data)
    fields = ("position", "first_lane") if readout else ("position", "selected", "challenger")
    values = [description[k] for k in fields]
    require(all(type(v) is int and 0 <= v < 2**32 for v in values), "invalid decision coordinate or token")
    # Only the pinned identities provided by the verifier enter the native Court command.
    command = (["check-readout", "tile.bin", "row.bin", args.spec, args.attempt, args.ticket, *map(str, values)]
               if readout else court_command(args, *values))
    checked = subprocess.run([args.checker.resolve(strict=True), *command], cwd=work)
    return checked.returncode


def inspect(args, work):
    claim = json.loads(args.claim.read_bytes())
    panel = json.loads(args.panel.read_bytes())
    require(claim["decoder_spec"] == panel["decoder_spec"] and claim["decoder_spec"]["digest"] == args.spec,
            "decoder differs from pinned specification")
    require(0 <= args.record < min(len(panel["records"]), len(claim["records"])), "unknown record")
    local, original = panel["records"][args.record], claim["records"][args.record]
    require(local["attempt"] == original["attempt"] == args.attempt and original["work"]["ticket"] == args.ticket,
            "record differs from pinned attempt or Ticket")
    require(local["input_ids"] == original["input_ids"] and original["input_ids"], "different or empty input")
    pair = next(((i, a, b) for i, (a, b) in enumerate(zip(original["generated"], local["generated"])) if a != b), None)
    tokens = original["generated"]
    eos = claim["decoder_spec"]["eos"]
    interior = next((i for i, token in enumerate(tokens[:-1]) if token == eos), None)
    if interior is not None or (pair is None and (tokens != local["generated"] or original["work"]["stop"] != local["work"]["stop"])):
        if interior is None:
            data, command = export_end(claim, args.record), "check-end"
        else:
            data, command = export_interior_token(claim, args.record, interior), "check-interior-eos"
        path = work / "terminal.bin"
        path.write_bytes(data)
        checked = subprocess.run([args.checker, command, path, args.spec, args.attempt, args.ticket], capture_output=True, text=True)
        require(checked.returncode == 2, "terminal contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
        if args.evidence:
            with tempfile.NamedTemporaryFile(dir=args.evidence.parent) as output:
                output.write(data)
                output.flush()
                os.link(output.name, args.evidence)
        return dict(record=args.record, kind=command, coordinates=[], interior_position=interior, court_exit=2,
                    court_result=checked.stderr.strip())
    if pair is None:
        raise ValueError("no differing token decision in these answers")
    decision, selected, challenger = pair
    position = len(original["input_ids"]) - 1 + decision
    left, right = original["trace_positions"], local["trace_positions"]
    require(position < min(len(left), len(right)) and left[position] == right[position],
            "different numerical commitment at the decision: locate the disputed tile with localize_decoder_trace.py")
    program = work / "program.bin"
    program.write_bytes(export_logit_program(claim, args.artifact))
    checker = args.checker.resolve(strict=True)
    coords = []
    for token in (selected, challenger):
        index = int(subprocess.check_output([checker, "logit-index", program, args.spec, str(position), str(token)], text=True))
        coords.append(f"{args.record},{position},{index}")
    details = dict(record=args.record, decision=decision, position=position, selected=selected, challenger=challenger,
                   coordinates=list(dict.fromkeys(coords)))
    if args.coordinates:
        return details
    for coordinate, filename in zip(coords, ("selected.bin", "challenger.bin")):
        opened = opening_for_claim(select_opening(panel, coordinate), claim)
        (work / filename).write_bytes(export(opened))
    (work / "answer.path").write_bytes(export_position_token(opened, decision=True))
    command = court_command(args, position, selected, challenger)
    check = subprocess.run([checker, *command], cwd=work, capture_output=True, text=True)
    require(check.returncode == 2, check.stderr.strip() or check.stdout.strip() or "Court did not find a contradiction")
    details.update(checker_args=command, court_exit=check.returncode, court_result=check.stderr.strip())
    if args.evidence:
        # Publish only verified evidence, without replacing a previous bundle.
        with tempfile.NamedTemporaryFile(dir=args.evidence.parent) as output:
            with zipfile.ZipFile(output, "w") as bundle:
                for name in MATERIAL:
                    bundle.write(work / name, name)
                bundle.writestr("decision.json", json.dumps(details, indent=2) + "\n")
            output.flush()
            os.link(output.name, args.evidence)
    return details


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    prepare = commands.add_parser("prepare", help="locate or export a decision contradiction")
    verify = commands.add_parser("verify", help="verify saved material without model weights or replay reports")
    for name in ["claim", "panel", "artifact"]:
        prepare.add_argument(name, type=Path)
    verify.add_argument("bundle", type=Path)
    for command in (prepare, verify):
        command.add_argument("checker", type=Path)
        for name in ["spec", "attempt", "ticket"]:
            command.add_argument(name, help="independently pinned " + name)
    prepare.add_argument("--record", type=int, default=0)
    mode = prepare.add_mutually_exclusive_group()
    mode.add_argument("--coordinates", action="store_true", help="report the tile coordinates for an opening replay")
    mode.add_argument("--evidence", type=Path, help="save the verified Court inputs as a decision ZIP or native terminal opening")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="palw-decision-") as temp:
            if args.action == "verify":
                raise SystemExit(verify_bundle(args, Path(temp)))
            print(json.dumps(inspect(args, Path(temp)), indent=2))
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")
