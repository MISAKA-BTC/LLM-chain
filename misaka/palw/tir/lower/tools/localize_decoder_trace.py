#!/usr/bin/env python3
"""Locate the earliest differing numerical tile between two pinned HEX64 traces."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import zipfile

from check_decoder_work import require
from export_ticket_tile import export, export_readout, export_prefix, select_opening, tile_suffix


def next_tile(index, size, left, right):
    """At the left edge of a disputed subtree, right siblings cover the rest in increasing order."""
    at, span, used = index, 1, 0
    while size > 1:
        if (at ^ 1) < size:
            if left[used] != right[used]:
                require(at % 2 == 0, "previously matched subtree differs")
                return (at + 1) * span
            used += 1
        at, span, size = at // 2, span * 2, (size + 1) // 2
    raise ValueError("distinct position roots have identical tile material")


def localize(claim, panel, record, spec, attempt, tickets, checker, directory):
    reports = [claim, panel]
    require(all(r["decoder_spec"]["digest"] == spec and 0 <= record < len(r["records"]) for r in reports),
            "unknown record or different decoder")
    records = [r["records"][record] for r in reports]
    require(all(r["attempt"] == attempt and r["work"]["ticket"] == t for r, t in zip(records, tickets)),
            "record differs from pinned attempt or Ticket")
    require(records[0]["input_ids"] == records[1]["input_ids"], "different input")
    require(records[0]["work"]["roots"][0] == records[1]["work"]["roots"][0], "different committed input")
    for r in records:
        counts = r["work"]["counts"]
        require(counts[0] == len(r["input_ids"]) > 0 and counts[1] == len(r["generated"]) > 0 and
                counts[0] + counts[1] == counts[3] == len(r["trace_positions"]) + 1, "invalid decoder counts")
    traces = [r["trace_positions"] for r in records]
    fields = ("position", "tiles", "readout_first_tile", "root")
    for pos, (a, b) in enumerate(zip(*traces)):
        differences = [k for k in fields if a.get(k) != b.get(k)]
        if differences:
            break
    else:
        pos, differences = 0, []
    prefixes = []
    available = []
    for report, entries in zip(reports, traces):
        # Rebuild each complete Trace root and its Ticket before trusting the position and its ordering.
        anchor = dict(record=record, position=pos, index=0, tiles=entries[pos]["tiles"])
        prefixes.append(export_prefix(dict(report, trace_opening=anchor)))
        openings = report.get("trace_openings") or ([report["trace_opening"]] if "trace_opening" in report else [])
        available.append({o["index"] for o in openings if (o["record"], o["position"]) == (record, pos)})
    if not differences:
        return dict(record=record, status="matching-position-prefix", shared_positions=min(map(len, traces)),
                    trace_lengths=list(map(len, traces)))
    details = dict(record=record, position=pos, fields=differences)
    if differences != ["root"]:
        return dict(details, status="different-position-geometry")
    index = 0
    inspected = []
    while True:
        coordinate = f"{record},{pos},{index}"
        missing = [role for role, indices in zip(("claim", "panel"), available) if index not in indices]
        if missing:
            return dict(details, status="opening-required", coordinate=coordinate, needed_from=missing, inspected=inspected)
        decoded, siblings = [], []
        for report, prefix, ticket in zip(reports, prefixes, tickets):
            entry = select_opening(report, coordinate)["trace_opening"]
            path = directory / "tile.bin"
            path.write_bytes(tile_suffix(bytearray(prefix), entry))
            result = subprocess.run([checker, path, spec, attempt, ticket, str(pos), str(index)], capture_output=True, text=True)
            require(result.returncode == 0, result.stderr.strip() or "invalid ticket opening")
            decoded.append(bytes.fromhex(result.stdout.strip()))
            siblings.append([bytes.fromhex(s) for s in entry["siblings"]])
        inspected.append(index)
        if decoded[0] != decoded[1]:
            return dict(details, status="different-tile", coordinate=coordinate, inspected=inspected,
                        claim_tile_hex=decoded[0].hex(), panel_tile_hex=decoded[1].hex())
        index = next_tile(index, traces[0][pos]["tiles"], *siblings)


def save_readout_dispute(claim, result, rows, checker, spec, attempt, ticket, output, directory):
    require(result["status"] == "different-tile", "a localized tile is required for a Readout dispute")
    selected = select_opening(claim, result["coordinate"])
    opening = selected["trace_opening"]
    record, pos = opening["record"], opening["position"]
    first = claim["records"][record]["trace_positions"][pos].get("readout_first_tile")
    require(first is not None, "position has no Readout")
    lane = 64 * (opening["index"] - first)
    with rows.open("rb") as stream:
        row = export_readout(selected, stream)
    tile = export(selected)
    tile_path, row_path = directory / "tile.bin", directory / "row.bin"
    tile_path.write_bytes(tile)
    row_path.write_bytes(row)
    checked = subprocess.run([checker, "check-readout", tile_path, row_path, spec, attempt, ticket, str(pos), str(lane)],
                             capture_output=True, text=True)
    require(checked.returncode == 2, "claim Readout contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
    with tempfile.NamedTemporaryFile(dir=output.parent) as temp:
        with zipfile.ZipFile(temp, "w") as bundle:
            bundle.writestr("tile.bin", tile)
            bundle.writestr("row.bin", row)
            bundle.writestr("readout.json", json.dumps(dict(position=pos, first_lane=lane)))
        temp.flush()
        os.link(temp.name, output)
    return checked.stderr.strip()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("claim", "panel", "checker"):
        parser.add_argument(name, type=Path)
    for name in ("spec", "attempt", "claim_ticket", "panel_ticket"):
        parser.add_argument(name, help="independently pinned " + name)
    parser.add_argument("--record", type=int, default=0)
    parser.add_argument("--claim-readout", type=Path, help="original claimed Readout stream")
    parser.add_argument("--evidence", type=Path, help="save an authenticated Readout contradiction to a new ZIP")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="palw-localize-") as tmp:
            require(bool(args.claim_readout) == bool(args.evidence), "--claim-readout and --evidence must be supplied together")
            claim = json.loads(args.claim.read_bytes())
            result = localize(claim, json.loads(args.panel.read_bytes()), args.record,
                              args.spec, args.attempt, [args.claim_ticket, args.panel_ticket], args.checker, Path(tmp))
            if args.evidence and result["status"] == "different-tile":
                result["court_result"] = save_readout_dispute(claim, result, args.claim_readout, args.checker, args.spec,
                                                             args.attempt, args.claim_ticket, args.evidence, Path(tmp))
        print(json.dumps(result, indent=2))
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error) as error:
        parser.exit(1, f"{error}\n")
