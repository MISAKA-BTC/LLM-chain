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

from decoder_report import panel_report, selected_report
from check_decoder_work import check_descriptor, require, same_json
from export_ticket_tile import export, export_logit_program, export_position_token, export_readout, export_record_tiles, export_prefix, find_opening, position_prefixes, select_opening, tile_suffix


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


def locate_readout(claim, panel, record, files, lengths, spec):
    """Called after both Tickets and their matching position records have been checked."""
    reports = (claim, panel)
    runs = [r["records"][record] for r in reports]
    for report in reports:
        check_descriptor(report["decoder_spec"], spec)
    width = claim["decoder_spec"]["width"]
    require(len(runs[0]["generated"]) == len(runs[1]["generated"]), "different Readout decision counts")
    with files[0].open("rb") as left, files[1].open("rb") as right:
        streams = (left, right)
        for stream, layout in zip(streams, lengths):
            stream.seek(0, os.SEEK_END)
            require(stream.tell() == sum(layout) * width * 4, "incorrect Readout file length")
            stream.seek(sum(layout[:record]) * width * 4)
        remaining = len(runs[0]["generated"]) * width * 4
        offset = 0
        while offset < remaining:
            size = min(remaining - offset, 64 << 10)
            a, b = (stream.read(size) for stream in streams)
            require(len(a) == len(b) == size, "truncated Readout stream")
            if a != b:
                offset += next(i for i, (x, y) in enumerate(zip(a, b)) if x != y)
                break
            offset += size
        equal = offset == remaining
        decision, lane = (0, 0) if equal else divmod(offset // 4, width)
        pos = len(runs[0]["input_ids"]) - 1 + decision
        first = runs[0]["trace_positions"][pos]["readout_first_tile"]
        index = first + lane // 64
        anchor = dict(record=record, position=pos, index=index)
        # Each raw stream must open to the Readout root under its own pinned Ticket.
        for report, stream, layout in zip(reports, streams, lengths):
            export_readout(dict(report, trace_opening=anchor), stream, layout)
    if equal:
        return dict(record=record, status="matching-readout", decisions=len(runs[0]["generated"]), width=width), None
    coord = f"{record},{pos},{index}"
    result = dict(record=record, status="different-readout", coordinate=coord, decision=decision, lane=lane)
    for report in reports:
        opening = find_opening(report, coord)
        if opening is not None:
            # Both position records match. Authenticate the numerical source under the claim Ticket before publication.
            return result, dict(claim, trace_opening=opening)
    result.update(status="opening-required", needed_from_either=["claim", "panel"])
    return result, None


def save_readout_dispute(claim, result, rows, checker, spec, attempt, ticket, output, directory, answer_lengths=None):
    require(result["status"] in ("different-tile", "different-readout"), "a localized tile is required for a Readout dispute")
    selected = select_opening(claim, result["coordinate"])
    opening = selected["trace_opening"]
    record, pos = opening["record"], opening["position"]
    first = claim["records"][record]["trace_positions"][pos].get("readout_first_tile")
    require(first is not None, "position has no Readout")
    lane = 64 * (opening["index"] - first)
    tile_path, row_path = directory / "tile.bin", directory / "row.bin"
    with rows.open("rb") as stream:
        row_path.write_bytes(export_readout(selected, stream, answer_lengths))
    tile_path.write_bytes(export(selected))
    checked = subprocess.run([checker, "check-readout", tile_path, row_path, spec, attempt, ticket, str(pos), str(lane)],
                             capture_output=True, text=True)
    require(checked.returncode == 2, "claim Readout contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
    publish_bundle(output, (tile_path, row_path), "readout.json", dict(position=pos, first_lane=lane))
    return checked.stderr.strip()


def publish_bundle(output, files, tag, coordinates):
    with tempfile.NamedTemporaryFile(dir=output.parent) as temp:
        with zipfile.ZipFile(temp, "w") as bundle:
            for path in files:
                bundle.write(path, path.name)
            bundle.writestr(tag, json.dumps(coordinates))
        temp.flush()
        os.link(temp.name, output)


def pre_carry_dispute(claim, coordinate, artifact, checker, pins, output, directory):
    selected = select_opening(claim, coordinate)
    opening = selected["trace_opening"]
    record = selected["records"][opening["record"]]
    position = opening["position"]
    inputs = record["input_ids"]
    require(0 <= position < len(inputs) + len(record["generated"]) - 1, "unknown execution position")
    token = inputs[position] if position < len(inputs) else record["generated"][position - len(inputs)]
    tile = bytes.fromhex(opening["tile_hex"])
    require(len(tile) >= 24 and tile[14] == 1, "pre-carry requires a vector opening")
    first_lane = struct.unpack_from("<I", tile, 19)[0]
    coordinates = dict(position=position, token=token, first_lane=first_lane)
    selector = list(map(str, (position, token, first_lane)))
    desc = selected["decoder_spec"]
    require([desc["digest"], record["attempt"], record["work"]["ticket"]] == pins,
            "pre-carry opening differs from pinned claim")
    if output is None:
        return dict(status="preview", coordinates=coordinates)
    frame, params = directory / "frame.bin", directory / "params.bin"
    frame.write_bytes(bytes.fromhex(desc["canonical_hex"]))
    command = [checker, "prepare-pre", artifact, str(desc["max_new_tokens"]), "none" if desc["eos"] is None else str(desc["eos"]),
               frame, *selector, params]
    subprocess.run(command, check=True)
    tile_path, token_path = directory / "tile.bin", directory / "token.path"
    tile_path.write_bytes(export(selected))
    token_path.write_bytes(export_position_token(selected))
    files = (tile_path, params, token_path)
    checked = subprocess.run([checker, "check-pre", *files, *pins, *selector],
                             capture_output=True, text=True)
    require(checked.returncode == 2, "claim pre-carry contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
    publish_bundle(output, files, "pre-carry.json", coordinates)
    return dict(status="contradiction", coordinates=coordinates, court_result=checked.stderr.strip())


def changed_lane(result):
    left, right = (bytes.fromhex(result[key]) for key in ("claim_tile_hex", "panel_tile_hex"))
    require(len(left) == len(right) and len(left) >= 20, "disputed tiles have different or invalid geometry")
    header = 20 + 4 * left[14]
    require(header <= len(left) and left[:header] == right[:header], "disputed tile headers differ")
    count = left[header - 1]
    require(0 < count <= 64 and (len(left) - header) % count == 0, "invalid numerical tile geometry")
    width = (len(left) - header) // count
    require(width in (1, 2, 4), "unsupported element width")
    layer, node = struct.unpack_from("<HH", left, 9)
    first = struct.unpack_from("<I", left, header - 5)[0]
    offset = next(i for i, (a, b) in enumerate(zip(left[header:], right[header:])) if a != b)
    lane = first + offset // width
    return layer, node, lane


def post_dispute(claim, result, artifact, checker, pins, output, directory):
    record, pos, index = map(int, result["coordinate"].split(","))
    _, _, lane = changed_lane(result)
    program = directory / "program.bin"
    program.write_bytes(export_logit_program(claim, artifact))
    selector = [str(pos), str(lane)]
    for stage in ("projection", "activation"):
        plan = subprocess.run([checker, stage + "-indices", program, pins[0], *selector], capture_output=True, text=True)
        if plan.returncode == 0:
            indices = [int(line) for line in plan.stdout.splitlines()]
            if 2 <= len(indices) <= 65 and indices[-1] == index:
                break
    else:
        raise ValueError("localized lane is outside the supported post projection and activation")
    coordinates = dict(position=pos, lane=lane)
    entries = claim.get("trace_openings") or [claim["trace_opening"]]
    available = {e["index"]: e for e in entries if (e["record"], e["position"]) == (record, pos)}
    require(len(available) == sum((e["record"], e["position"]) == (record, pos) for e in entries), "duplicate post tile")
    missing = [f"{record},{pos},{i}" for i in indices if i not in available]
    if missing or output is None:
        return dict(status="claim-openings-required" if missing else "preview", stage=stage, coordinates=coordinates, missing=missing)
    prefix = export_prefix(dict(claim, trace_opening=available[index]))
    inputs = []
    for n, i in enumerate(indices[:-1]):
        path = directory / f"input-{n}.bin"
        path.write_bytes(tile_suffix(bytearray(prefix), available[i]))
        inputs.append(path)
    out_tile = directory / "output.bin"
    out_tile.write_bytes(tile_suffix(bytearray(prefix), available[index]))
    desc = claim["decoder_spec"]
    frame, params = directory / "frame.bin", directory / "params.bin"
    frame.write_bytes(bytes.fromhex(desc["canonical_hex"]))
    subprocess.run([checker, "prepare-" + stage, artifact, str(desc["max_new_tokens"]),
                    "none" if desc["eos"] is None else str(desc["eos"]), frame, *pins, *selector, params, *inputs], check=True)
    checked = subprocess.run([checker, "check-" + stage, params, *pins, *selector, out_tile, *inputs], capture_output=True, text=True)
    require(checked.returncode == 2, "claim post arithmetic contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
    publish_bundle(output, [*inputs, out_tile, params], stage + ".json", coordinates)
    return dict(status="contradiction", stage=stage, coordinates=coordinates, court_result=checked.stdout.strip())


def layer_geometry_dispute(claim, result, artifact, checker, pins, output, directory):
    """Use the independent Panel's coordinates as a hint. The program and original Ticket decide the outcome."""
    panel = bytes.fromhex(result["panel_tile_hex"])
    require(len(panel) >= 20, "incomplete Panel geometry")
    header = 20 + 4 * panel[14]
    require(header <= len(panel), "incomplete Panel dimensions")
    layer, node = struct.unpack_from("<HH", panel, 9)
    require(layer != 65535, "Panel tile is outside the decoder layers")
    first = struct.unpack_from("<I", panel, header - 5)[0]
    _, pos, _ = map(int, result["coordinate"].split(","))
    coords = dict(position=pos, layer=layer, node=node, lane=first)
    program, tile = directory / "program.bin", directory / "tile.bin"
    program.write_bytes(export_logit_program(claim, artifact))
    tile.write_bytes(export(select_opening(claim, result["coordinate"])))
    check = subprocess.run([checker, "check-layer-geometry", program, tile, *pins, *map(str, coords.values())],
                           text=True, capture_output=True)
    require(check.returncode in (0, 2), check.stderr.strip() or "cannot authenticate original layer geometry")
    if check.returncode == 0:
        return dict(status="claim-geometry-matches", coordinates=coords)
    if output:
        publish_bundle(output, (program, tile), "layer-geometry.json", coords)
    return dict(status="contradiction", coordinates=coords, court_result=check.stderr.strip())


def matching_tile_geometry(result):
    left, right = (bytes.fromhex(result[key]) for key in ("claim_tile_hex", "panel_tile_hex"))
    if len(left) != len(right) or len(right) < 20:
        return False
    header = 20 + 4 * right[14]
    return header <= len(right) and left[:header] == right[:header]


def history_dispute(claim, panel, result, artifact, checker, pins, output, directory, *, panel_record=None):
    """Use the first changed numerical lane to plan or check a decoder-layer operation."""
    record, pos, index = map(int, result["coordinate"].split(","))
    if not matching_tile_geometry(result):
        require(output is None or (output.suffix != ".filing" and output.name != "history-lane.json"),
                "history lane comparison requires matching tensor geometry")
        return layer_geometry_dispute(claim, result, artifact, checker, pins, output, directory)
    layer, node, lane = changed_lane(result)
    require(layer != 65535, "tile is outside the decoder layers")
    coordinates = dict(position=pos, layer=layer, node=node, lane=lane)
    if output is not None and output.name == "history-lane.json":
        with tempfile.NamedTemporaryFile(dir=output.parent) as staged:
            staged.write(json.dumps(dict(coordinates, ticket=list(bytes.fromhex(pins[2])))).encode())
            staged.flush()
            os.link(staged.name, output)
        return dict(status="localized", coordinates=coordinates)
    selector = list(map(str, (pos, layer, node, lane)))
    program = directory / "program.bin"
    program.write_bytes(export_logit_program(claim, artifact))
    plan = subprocess.run([checker, "history-indices", program, pins[0], *selector], capture_output=True, text=True)
    require(plan.returncode == 0, plan.stderr.strip() or "unsupported numerical target")
    needed = [tuple(map(int, row.split())) for row in plan.stdout.splitlines()]
    require(needed and needed[-1] == (pos, index) and len(needed) <= 513, "disputed tile differs from program target")
    traces = [r["records"][record]["trace_positions"] for r in (claim, panel)]
    by_role = []
    for report, positions in zip((claim, panel), traces):
        entries = report.get("trace_openings") or ([report["trace_opening"]] if "trace_opening" in report else [])
        entries = [e for e in entries if e["record"] == record]
        require(len(entries) <= 513, "too many numerical openings for a record")
        for e in entries:
            p, i = e["position"], e["index"]
            require(type(p) is int and 0 <= p < len(positions) and type(i) is int and
                    0 <= i < e["tiles"] == positions[p]["tiles"] <= 0xffffffff, "invalid numerical opening coordinate")
        keyed = {(e["position"], e["index"]): e for e in entries}
        require(len(keyed) == len(entries), "duplicate numerical opening")
        by_role.append(keyed)
    def shared_position(p):
        return 0 <= p < min(map(len, traces)) and same_json(traces[0][p], traces[1][p])

    def missing_coordinates(keys):
        fields = {"missing": [f"{record},{p},{i}" for p, i in keys]}
        if panel_record is not None:
            fields["panel_open_coordinates"] = [f"{panel_record},{p},{i}" for p, i in keys if shared_position(p)]
        return fields

    available = {key: entry for key, entry in by_role[1].items() if shared_position(key[0])}
    available.update(by_role[0])
    if output is None:
        missing = [key for key in needed if key not in available]
        return dict(status="preview", coordinates=coordinates, preview_openings=len(needed), **missing_coordinates(missing))
    desc = claim["decoder_spec"]
    frame, tiles, params = (directory / name for name in ("frame.bin", "tiles.bin", "params.bin"))
    frame.write_bytes(bytes.fromhex(desc["canonical_hex"]))
    # Probe the claimed arithmetic using every usable opening. Reuse the packed
    # inputs whenever the demanded set is complete. An empty set uses a directory,
    # as does a merged claim/Panel inventory above the per-set wire bound.
    if 0 < len(available) <= 513:
        source = directory / "sources.set"
        source.write_bytes(export_record_tiles(dict(claim, trace_openings=list(available.values())), record))
    else:
        source = directory / "sources"
        source.mkdir()
        prefixes = position_prefixes(claim, record, available.values()) if available else {}
        for (p, i), entry in available.items():
            (source / f"{p}-{i}.bin").write_bytes(tile_suffix(bytearray(prefixes[p]), entry))
    command = [checker, "prepare-history-used", artifact, str(desc["max_new_tokens"]), "none" if desc["eos"] is None else str(desc["eos"]),
               frame, *pins, *selector, source, params]
    prepared = subprocess.run(command, capture_output=True, text=True)
    if prepared.returncode == 3:
        p, i = map(int, prepared.stdout.split())
        require(0 <= p < len(traces[0]) and 0 <= i < traces[0][p]["tiles"] and (p, i) not in available,
                "invalid missing history opening coordinate")
        return dict(status="claim-openings-required", coordinates=coordinates, **missing_coordinates([(p, i)]))
    require(prepared.returncode == 0, prepared.stderr.strip() or "cannot prepare layer material")
    used = {tuple(map(int, row.split())) for row in prepared.stdout.splitlines()}
    used.add((pos, index))
    require(0 < len(used) <= 513 and used <= available.keys(), "invalid prepared dependency list")
    if used == available.keys() and source.is_file():
        source.rename(tiles)
    else:
        collected = [available[key] for key in used]
        tiles.write_bytes(export_record_tiles(dict(claim, trace_openings=collected), record))
    if output.suffix == ".filing":
        # Publish only a complete checked disclosure to a concurrently scanning holder.
        with tempfile.TemporaryDirectory(dir=output.parent) as staging:
            filing = Path(staging) / "history.filing"
            checked = subprocess.run([checker, "file-history", params, *pins, *selector, tiles, filing],
                                     capture_output=True, text=True)
            require(checked.returncode == 0, "history filing rejected: " + checked.stderr.strip())
            os.link(filing, output)
        return dict(status="contradiction", coordinates=coordinates, opening_count=len(used), filing=str(output))
    checked = subprocess.run([checker, "check-history", params, *pins, *selector, tiles], capture_output=True, text=True)
    require(checked.returncode == 2, "claim arithmetic contradiction unconfirmed: " + (checked.stderr or checked.stdout).strip())
    publish_bundle(output, (params, tiles), "history.json", coordinates)
    return dict(status="contradiction", coordinates=coordinates, opening_count=len(used), court_result=checked.stdout.strip())


def arithmetic_dispute(claim, panel, result, artifact, checker, pins, output, directory, *, panel_record=None):
    # The numerical tile header has already been opened against the caller's Ticket.
    tile = bytes.fromhex(result["panel_tile_hex"])
    require(len(tile) >= 20, "truncated numerical header")
    slot = struct.unpack_from("<I", tile, 4)[0]
    layer, node = struct.unpack_from("<HH", tile, 9)
    if layer != 65535:
        return history_dispute(claim, panel, result, artifact, checker, pins, output, directory, panel_record=panel_record)
    # The pre-block starts at slot zero. Post slots follow all earlier schedule occurrences.
    if slot == node:
        return pre_carry_dispute(claim, result["coordinate"], artifact, checker, pins, output, directory)
    return post_dispute(claim, result, artifact, checker, pins, output, directory)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("claim", "panel", "checker"):
        parser.add_argument(name, type=Path)
    for name in ("spec", "attempt", "claim_ticket", "panel_ticket"):
        parser.add_argument(name, help="independently pinned " + name)
    parser.add_argument("--record", type=int, default=0)
    parser.add_argument("--assigned-panel", action="store_true", help="use a singleton Panel replay for the original claim batch record")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model", type=Path, help="select the arithmetic checker for the localized pre, layer or post tile")
    mode.add_argument("--post-model", type=Path, help="plan or check the localized post-block activation or output projection")
    mode.add_argument("--pre-model", type=Path, help="prepare bounded pre-block carry evidence for the localized tile")
    mode.add_argument("--layer-model", type=Path, help="plan decoder-layer arithmetic or prepare its parameter openings")
    mode.add_argument("--claim-readout", type=Path, help="original claimed Readout stream")
    parser.add_argument("--panel-readout", type=Path, help="compare independent raw Readouts when the position traces match")
    parser.add_argument("--evidence", type=Path, help="save an authenticated contradiction to a new ZIP or a decoder-layer history.filing")
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="palw-localize-") as tmp:
            require(not args.panel_readout or args.claim_readout, "--panel-readout requires --claim-readout")
            require(args.panel_readout or args.model or args.layer_model or args.post_model or bool(args.claim_readout or args.pre_model) == bool(args.evidence),
                    "select --model, --post-model or --layer-model, or provide --evidence with --pre-model or --claim-readout")
            answer_lengths = [] if args.claim_readout else None
            claim = selected_report(args.claim, args.record, answer_lengths=answer_lengths)
            panel_lengths = [] if args.panel_readout else None
            panel = panel_report(args.panel, args.record, assigned=args.assigned_panel, answer_lengths=panel_lengths)
            result = localize(claim, panel, args.record,
                              args.spec, args.attempt, [args.claim_ticket, args.panel_ticket], args.checker, Path(tmp))
            if (args.panel_readout and result["status"] == "matching-position-prefix"
                    and len(set(result["trace_lengths"])) == 1):
                result, selected = locate_readout(claim, panel, args.record, (args.claim_readout, args.panel_readout),
                                                  (answer_lengths, panel_lengths), args.spec)
                if args.evidence and selected:
                    result["court_result"] = save_readout_dispute(selected, result, args.claim_readout, args.checker, args.spec,
                                                                  args.attempt, args.claim_ticket, args.evidence, Path(tmp), answer_lengths)
            elif result["status"] == "different-tile":
                pins = [args.spec, args.attempt, args.claim_ticket]
                directory = Path(tmp)
                if args.model:
                    result["arithmetic"] = arithmetic_dispute(claim, panel, result, args.model, args.checker, pins, args.evidence, directory,
                                                              panel_record=0 if args.assigned_panel else None)
                elif args.post_model:
                    result["arithmetic"] = post_dispute(claim, result, args.post_model, args.checker, pins, args.evidence, directory)
                elif args.pre_model:
                    result["arithmetic"] = pre_carry_dispute(claim, result["coordinate"], args.pre_model, args.checker,
                                                             pins, args.evidence, directory)
                elif args.layer_model:
                    result["arithmetic"] = history_dispute(claim, panel, result, args.layer_model, args.checker,
                                                           pins, args.evidence, directory, panel_record=0 if args.assigned_panel else None)
                elif args.evidence:
                    result["court_result"] = save_readout_dispute(claim, result, args.claim_readout, args.checker,
                                                                  *pins, args.evidence, directory, answer_lengths)
        if args.assigned_panel:
            result["panel_record"] = 0
            if "panel" in result.get("needed_from", []) or "panel" in result.get("needed_from_either", []):
                result["panel_open_coordinates"] = ["0," + result["coordinate"].split(",", 1)[1]]
        print(json.dumps(result, indent=2))
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")
