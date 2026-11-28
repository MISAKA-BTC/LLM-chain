#!/usr/bin/env python3
"""Locate the first conflicting token and check a bounded greedy-decision witness for a pinned Ticket."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zipfile

from decoder_report import panel_report, selected_report
from check_decoder_work import require
from export_ticket_tile import export, export_end, export_interior_token, export_logit_program, export_position_token, find_opening, opening_for_claim


MATERIAL = {"program.bin": 1 << 20, "selected.bin": 6519, "challenger.bin": 6519, "answer.path": 32 * 64}


def court_command(args, position, selected, challenger):
    return ["check-decision", *MATERIAL, args.spec, args.attempt, args.ticket, str(position), str(selected), str(challenger)]


def verify_bundle(args, work):
    with args.bundle.open("rb") as stream:
        terminal = {b"PALWEND1": "check-end", b"PALWEOS1": "check-interior-eos"}.get(stream.read(8))
    if terminal:
        return subprocess.run([args.checker, terminal, args.bundle, args.spec, args.attempt, args.ticket]).returncode
    # Each format fixes the file names, resource bounds, and native operation locally.
    formats = {
        "decision.json": (MATERIAL, ("position", "selected", "challenger")),
        "readout.json": ({"tile.bin": 6519, "row.bin": 1 << 20}, ("position", "first_lane")),
        "pre-carry.json": ({"tile.bin": 6519, "params.bin": 1 << 20, "token.path": 32 * 64}, ("position", "token", "first_lane")),
        "layer-geometry.json": ({"program.bin": 1 << 20, "tile.bin": 6519}, ("position", "layer", "node", "lane")),
        "history.json": ({"params.bin": 1 << 20, "tiles.bin": 12 + 513 * (10 + 6519)}, ("position", "layer", "node", "lane")),
    }
    size = args.bundle.stat().st_size
    require(size <= max(sum(files.values()) for files, _ in formats.values()) + 8192, "oversized Court bundle")
    with zipfile.ZipFile(args.bundle) as bundle:
        post = {"projection.json", "activation.json"}
        tags = (formats.keys() | post) & set(bundle.namelist())
        require(len(tags) == 1, "unknown or ambiguous Court bundle")
        tag = tags.pop()
        if tag in post:
            n = len(bundle.namelist()) - 3
            require(1 <= n <= 64, "invalid number of post input tiles")
            inputs = [f"input-{i}.bin" for i in range(n)]
            files = {"params.bin": 1 << 20, "output.bin": 6519, **dict.fromkeys(inputs, 6519)}
            fields = ("position", "lane")
        else:
            files, fields = formats[tag]
        limits = {**files, tag: 4096}
        require(size <= sum(limits.values()) + 4096 and sorted(bundle.namelist()) == sorted(limits), "unexpected Court bundle contents")
        for name, limit in limits.items():
            entry = bundle.getinfo(name)
            require(entry.flag_bits & 1 == 0 and entry.compress_type == zipfile.ZIP_STORED and entry.file_size <= limit, "invalid Court material size or encoding")
            data = bundle.read(entry)
            if name == tag:
                description = json.loads(data)
            else:
                (work / name).write_bytes(data)
    values = [description[k] for k in fields]
    require(all(type(v) is int and 0 <= v < 2**32 for v in values), "invalid Court coordinate or token")
    pins = [args.spec, args.attempt, args.ticket]
    if tag in post:
        command = ["check-" + tag.removesuffix(".json"), "params.bin", *pins, *map(str, values), "output.bin", *inputs]
    elif tag == "readout.json":
        command = ["check-readout", "tile.bin", "row.bin", *pins, *map(str, values)]
    elif tag == "pre-carry.json":
        command = ["check-pre", "tile.bin", "params.bin", "token.path", *pins, *map(str, values)]
    elif tag == "layer-geometry.json":
        command = ["check-layer-geometry", "program.bin", "tile.bin", *pins, *map(str, values)]
    elif tag == "history.json":
        command = ["check-history", "params.bin", *pins, *map(str, values), "tiles.bin"]
    else:
        command = court_command(args, *values)
    checked = subprocess.run([args.checker.resolve(strict=True), *command], cwd=work)
    return checked.returncode


def inspect(args, work):
    claim = selected_report(args.claim, args.record)
    panel = panel_report(args.panel, args.record, assigned=args.assigned_panel)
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
    require(position < min(len(left), len(right)), "missing decision position")
    shared = left[position] == right[position]
    program = work / "program.bin"
    program.write_bytes(export_logit_program(claim, args.artifact))
    checker = args.checker.resolve(strict=True)
    coords = []
    for token in (selected, challenger):
        index = int(subprocess.check_output([checker, "logit-index", program, args.spec, str(position), str(token)], text=True))
        coords.append(f"{args.record},{position},{index}")
    details = dict(record=args.record, decision=decision, position=position, selected=selected, challenger=challenger,
                   coordinates=list(dict.fromkeys(coords)))
    available = {}
    for coordinate in details["coordinates"]:
        opening = find_opening(claim, coordinate)
        if opening is not None:
            available[coordinate] = dict(claim, trace_opening=opening)
        elif shared:
            opening = find_opening(panel, coordinate)
            if opening is not None:
                available[coordinate] = opening_for_claim(dict(panel, trace_opening=opening), claim)
    missing = [coord for coord in details["coordinates"] if coord not in available]
    if missing:
        details.update(missing=missing, opening_sources=["claim", "panel"] if shared else ["claim"])
    if args.coordinates:
        return details
    require(not missing, f"missing decision opening(s) {', '.join(missing)} from " + ("claim or Panel" if shared else "claim"))
    for coordinate, filename in zip(coords, ("selected.bin", "challenger.bin")):
        opened = available[coordinate]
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


class CourtArgumentParser(argparse.ArgumentParser):
    def error(self, message):
        # Supervisors reserve 2 for an authenticated contradiction from the checker.
        self.print_usage(sys.stderr)
        self.exit(1, f"{self.prog}: {message}\n")


if __name__ == "__main__":
    parser = CourtArgumentParser(description=__doc__)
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
    prepare.add_argument("--assigned-panel", action="store_true", help="use a singleton Panel replay for the original claim batch record")
    mode = prepare.add_mutually_exclusive_group()
    mode.add_argument("--coordinates", action="store_true", help="report the tile coordinates for an opening replay")
    mode.add_argument("--evidence", type=Path, help="save the verified Court inputs as a decision ZIP or native terminal opening")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="palw-decision-") as temp:
            if args.action == "verify":
                raise SystemExit(verify_bundle(args, Path(temp)))
            result = inspect(args, Path(temp))
            if args.assigned_panel:
                result["panel_record"] = 0
                if "panel" in result.get("opening_sources", []):
                    result["panel_open_coordinates"] = ["0," + coord.split(",", 1)[1] for coord in result["missing"]]
            print(json.dumps(result, indent=2))
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")
