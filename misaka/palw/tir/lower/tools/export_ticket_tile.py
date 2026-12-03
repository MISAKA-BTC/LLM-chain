#!/usr/bin/env python3
"""Export a bounded opening for a selected numerical tile from a local HEX64 replay."""
import argparse
from bisect import bisect_left
import struct
import os
import tempfile
from pathlib import Path

from decoder_report import DecoderReport, panel_report, selected_report
from check_decoder_work import digest, require, same_json, trace_records, decoder_bytes


def work_paths(kind, count, targets, records):
    """Hash each ordered leaf once and collect bottom-up paths for the requested indices."""
    targets = sorted(set(targets))
    require(targets and 0 <= targets[0] <= targets[-1] < count < 2**64, "invalid work opening coordinate")
    source = iter(records)
    selected = {}
    siblings = {index: bytearray() for index in targets}

    def walk(start, size, lo, hi):
        if size == 1:
            raw = next(source, None)
            require(raw is not None, "missing work leaf")
            if lo < hi:
                selected[start] = raw
            return digest("MISAKA/PALW/TIR/hex64-work/leaf/v1", struct.pack("<BQ", kind, start) + raw)
        left_size = 1 << ((size-1).bit_length()-1)
        mid = bisect_left(targets, start + left_size, lo, hi) if lo < hi else lo
        left = walk(start, left_size, lo, mid)
        right = walk(start + left_size, size - left_size, mid, hi)
        if lo < hi:
            for i in range(lo, mid):
                siblings[targets[i]].extend(right)
            for i in range(mid, hi):
                siblings[targets[i]].extend(left)
        return digest("misaka-palw/artifact/node/v1", left + right)

    top = walk(0, count, 0, len(targets))
    require(next(source, None) is None, "trailing work leaves")
    return selected, siblings, top


def work_path(kind, count, target, records):
    selected, siblings, top = work_paths(kind, count, [target], records)
    return selected[target], bytes(siblings[target]), top


def descriptor_fields(desc):
    base, frame = decoder_bytes(desc), bytes.fromhex(desc["canonical_hex"])
    return struct.pack("<II", len(base), len(frame)) + base + frame


def work_headers(work):
    require(work["codec"] == "hex64-work-v1", "incorrect work codec")
    roots = list(zip(work["counts"], map(bytes.fromhex, work["roots"]), strict=True))
    require(len(roots) == 4 and all(len(v) == 64 for _, v in roots), "invalid work headers")
    return roots, b"".join(struct.pack("<Q", n) + root for n, root in roots)


def export_interior_token(report, record, index):
    require(0 <= record < len(report["records"]), "unknown record")
    rec, desc = report["records"][record], report["decoder_spec"]
    roots, headers = work_headers(rec["work"])
    tokens = rec["generated"]
    require(0 <= index < len(tokens) - 1 and len(tokens) == roots[1][0], "invalid interior answer position")
    token, path, top = work_path(2, len(tokens), index, (struct.pack("<I", value) for value in tokens))
    prefix = bytes.fromhex(desc["digest"]) + bytes.fromhex(rec["attempt"])
    require(digest("MISAKA/PALW/TIR/hex64-work/root/v1", prefix + struct.pack("<BQ", 2, len(tokens)) + top) == roots[1][1],
            "answer opening differs from work root")
    return b"PALWEOS1" + headers + descriptor_fields(desc) + struct.pack("<I", index) + token + path


def export_end(report, record):
    require(0 <= record < len(report["records"]), "unknown record")
    rec, desc = report["records"][record], report["decoder_spec"]
    roots, headers = work_headers(rec["work"])
    y = rec["generated"]
    require(rec["work"]["stop"] in ("EOS", "LIMIT"), "unknown stop reason")
    require(len(y) == roots[1][0] > 0, "incorrect answer length")
    last, y_path, y_top = work_path(2, len(y), len(y)-1, (struct.pack("<I", token) for token in y))
    records = trace_records(rec["trace_positions"], rec["input_ids"], y, desc["max_new_tokens"],
                            desc["width"], rec["work"]["stop"] == "EOS", roots[:3])
    end, t_path, t_top = work_path(4, roots[3][0], roots[3][0]-1, records)
    prefix = bytes.fromhex(desc["digest"]) + bytes.fromhex(rec["attempt"])
    for kind, top in [(2, y_top), (4, t_top)]:
        count, expected = roots[kind-1]
        require(digest("MISAKA/PALW/TIR/hex64-work/root/v1", prefix + struct.pack("<BQ", kind, count) + top) == expected,
                "end material differs from work roots")
    return b"PALWEND1" + headers + descriptor_fields(desc) + last + end + y_path + t_path


def readout_leaves(stream, width, count):
    chunks = (width + 63) // 64
    for i in range(count):
        row, tile = divmod(i, chunks)
        lane = tile * 64
        size = min(64, width - lane) * 4
        raw = stream.read(size)
        require(len(raw) == size, "short Readout chunk")
        yield struct.pack("<II", row, lane) + raw


def public_leaf(report, record, kind, index, readout, lengths):
    run = report["records"][record]
    desc = report["decoder_spec"]
    roots, _ = work_headers(run["work"])
    require(kind in (1, 2, 3, 4), "invalid Original tree")
    count, root = roots[kind - 1]
    if kind in (1, 2):
        records = (struct.pack("<I", token) for token in run["input_ids" if kind == 1 else "generated"])
    elif kind == 4:
        records = trace_records(run["trace_positions"], run["input_ids"], run["generated"], desc["max_new_tokens"],
                                desc["width"], run["work"]["stop"] == "EOS", roots[:3])
    else:
        width = desc["width"]
        require(readout and lengths and len(run["generated"]) == lengths[record], "missing Readout stream layout")
        require(count == lengths[record] * ((width + 63) // 64), "incorrect Readout count")
        with readout.open("rb") as rows:
            require(os.fstat(rows.fileno()).st_size == 4 * width * sum(lengths), "invalid Readout stream length")
            rows.seek(4 * width * sum(lengths[:record]))
            leaf, path, top = work_path(kind, count, index, readout_leaves(rows, width, count))
    if kind != 3:
        leaf, path, top = work_path(kind, count, index, records)
    prefix = bytes.fromhex(desc["digest"]) + bytes.fromhex(run["attempt"])
    require(digest("MISAKA/PALW/TIR/hex64-work/root/v1", prefix + struct.pack("<BQ", kind, count) + top) == root,
            "supplied work records differ from Original root")
    require(0 < len(leaf) <= 4096 and len(path) <= 63 * 64, "public opening exceeds reply bound")
    return struct.pack(">H", len(leaf)) + leaf + path


def export_readout(replay, stream, answer_lengths=None):
    opening = replay["trace_opening"]
    records = replay["records"]
    record = opening["record"]
    require(0 <= record < len(records), "unknown record")
    run, desc = records[record], replay["decoder_spec"]
    width, pos = desc["width"], opening["position"]
    require(width > 0 and 0 <= pos < len(run["trace_positions"]), "invalid Readout coordinates")
    decision = pos + 1 - len(run["input_ids"])
    require(0 <= decision < len(run["generated"]), "no decision at position")
    chunks = (width + 63) // 64
    chunk = opening["index"] - run["trace_positions"][pos]["readout_first_tile"]
    require(0 <= chunk < chunks, "requested tile outside Readout")
    target = decision * chunks + chunk
    count = len(run["generated"]) * chunks
    require(count == run["work"]["counts"][2], "Readout leaf count")
    stream.seek(0, os.SEEK_END)
    if answer_lengths is None:
        answer_lengths = [len(r["generated"]) for r in records]
    require(len(answer_lengths) == len(records) and answer_lengths[record] == len(run["generated"]), "Readout batch layout")
    require(stream.tell() == 4 * width * sum(answer_lengths), "Readout file length")
    stream.seek(4 * width * sum(answer_lengths[:record]))
    leaf, path, top = work_path(3, count, target, readout_leaves(stream, width, count))
    root = digest("MISAKA/PALW/TIR/hex64-work/root/v1", bytes.fromhex(desc["digest"]) +
                  bytes.fromhex(run["attempt"]) + struct.pack("<BQ", 3, count) + top)
    require(root.hex() == run["work"]["roots"][2], "Readout differs from original root")
    return b"PALWROW1" + descriptor_fields(desc) + leaf[8:] + path


def export_logit_program(report, artifact):
    """Extract only the bounded canonical TIR program and the pinned decoder preimages."""
    import hashlib
    with artifact.open("rb") as source:
        head = source.read(20)
        require(len(head) == 20 and head[:8] == b"PALWTIR1", "not a PALWTIR1 container")
        version, header_size, inner_version, program_size = struct.unpack("<HIHI", head[8:])
        require(version == inner_version == 1 and program_size + 6 <= header_size and program_size <= 1 << 20,
                "invalid program extent")
        program = source.read(program_size)
    desc = report["decoder_spec"]
    require(len(program) == program_size and hashlib.blake2b(program).hexdigest() == desc["program_blake2b512"],
            "program differs from reported decoder")
    material = b"PALWLOG1" + descriptor_fields(desc) + program
    require(len(material) <= 1 << 20, "decision material exceeds budget")
    return material


def export_position_token(replay, decision=False):
    opening = replay["trace_opening"]
    row = replay["records"][opening["record"]]
    pos = opening["position"]
    inputs, answer = row["input_ids"], row["generated"]
    require(0 <= pos < len(inputs) + len(answer) - 1, "invalid consumed token")
    if decision:
        ids, kind, at = answer, 2, pos + 1 - len(inputs)
        require(0 <= at < len(answer), "not a prediction")
    else:
        ids, kind, at = (inputs, 1, pos) if pos < len(inputs) else (answer, 2, pos-len(inputs))
    _, path, top = work_path(kind, len(ids), at, (struct.pack("<I", token) for token in ids))
    root = digest("MISAKA/PALW/TIR/hex64-work/root/v1", bytes.fromhex(replay["decoder_spec"]["digest"]) +
                  bytes.fromhex(row["attempt"]) + struct.pack("<BQ", kind, len(ids)) + top)
    require(root.hex() == row["work"]["roots"][kind-1], "incorrect token root")
    return path


def export(replay):
    return tile_suffix(bytearray(export_prefix(replay)), replay["trace_opening"])


def export_prefix(replay):
    opening = replay["trace_opening"]
    return position_prefixes(replay, opening["record"], [opening])[opening["position"]]


def position_prefixes(report, record, openings):
    require(0 <= record < len(report["records"]), "unknown job")
    rec = report["records"][record]
    positions = rec["trace_positions"]
    targets = set()
    for opening in openings:
        pos = opening["position"]
        require(opening["record"] == record and 0 <= pos < len(positions), "unknown record or position")
        require(0 <= opening["index"] < opening["tiles"] == positions[pos]["tiles"], "unknown tile")
        targets.add(pos)
    work, spec = rec["work"], report["decoder_spec"]
    roots, headers = work_headers(work)
    leaves = trace_records(positions, rec["input_ids"], rec["generated"], spec["max_new_tokens"],
                           spec["width"], work["stop"] == "EOS", roots[:3])
    _, paths, top = work_paths(4, roots[3][0], targets, leaves)
    spec_digest, attempt = bytes.fromhex(spec["digest"]), bytes.fromhex(rec["attempt"])
    require(len(spec_digest) == 64 and len(attempt) == 32, "invalid spec or attempt")
    tau = digest("MISAKA/PALW/TIR/hex64-work/root/v1", spec_digest + attempt +
                 struct.pack("<BQ", 4, roots[3][0]) + top)
    require(tau == roots[3][1], "position records differ from Trace root")
    ticket = digest("MISAKA/PALW/TIR/hex64-work/ticket/v1", spec_digest + attempt +
                    b"".join(struct.pack("<Q", n) + root for n, root in roots), 32)
    require(ticket.hex() == work["ticket"], "inconsistent ticket")
    prefixes = {}
    for pos, path in paths.items():
        entry = positions[pos]
        first = entry.get("readout_first_tile")
        flag = b"\0" if first is None else b"\1" + struct.pack("<Q", first)
        prefixes[pos] = b"PALWTOP1" + headers + struct.pack("<I", entry["tiles"]) + bytes.fromhex(entry["root"]) + flag + path
    return prefixes


def tile_suffix(out, opening):
    raw = bytes.fromhex(opening["tile_hex"])
    require(len(raw) <= 2048 and len(opening["siblings"]) <= 32, "oversized tile opening")
    out += struct.pack("<H", len(raw)) + raw
    for sibling in opening["siblings"]:
        value = bytes.fromhex(sibling)
        require(len(value) == 64, "bad sibling size")
        out += value
    return bytes(out)


def export_record_tiles(replay, record, claim=None):
    """Pack individually checkable openings; reuse the outer position path for every tile at that position."""
    entries = replay.get("trace_openings") or [replay["trace_opening"]]
    entries = sorted((e for e in entries if e["record"] == record), key=lambda e: (e["position"], e["index"]))
    require(0 < len(entries) <= 513, "expected 1 to 513 openings for this record")
    result = bytearray(b"PALWHSET" + struct.pack("<I", len(entries)))
    if claim is not None:
        a, b = matching_claim_records(replay, claim, record)
        for pos in {entry["position"] for entry in entries}:
            check_claim_position(a, b, pos)
    prefixes = position_prefixes(claim if claim is not None else replay, record, entries)
    previous = None
    for entry in entries:
        pos, index = entry["position"], entry["index"]
        coord = (pos, index)
        require(coord != previous, "duplicate tile coordinate")
        material = tile_suffix(bytearray(prefixes[pos]), entry)
        require(len(material) <= 6519, "oversized opening")
        result.extend(struct.pack("<IIH", pos, index, len(material)))
        result.extend(material)
        previous = coord
    return result


def matching_claim_records(panel, claim, record):
    require(same_json(panel["decoder_spec"], claim["decoder_spec"]), "claim decoder differs from Panel")
    require(0 <= record < min(len(panel["records"]), len(claim["records"])), "unknown claim record")
    a, b = panel["records"][record], claim["records"][record]
    require(a["attempt"] == b["attempt"] and same_json(a["input_ids"], b["input_ids"]), "claim attempt or input differs from Panel")
    return a, b


def check_claim_position(a, b, pos):
    require(0 <= pos < min(len(a["trace_positions"]), len(b["trace_positions"])), "unknown claim position")
    require(same_json(a["trace_positions"][pos], b["trace_positions"][pos]), "claim position commitment differs from Panel")


def opening_for_claim(panel, claim):
    """Combine replayed numerical siblings with the disputed report's work paths at a common position."""
    opening = panel["trace_opening"]
    a, b = matching_claim_records(panel, claim, opening["record"])
    check_claim_position(a, b, opening["position"])
    return dict(claim, trace_opening=opening)


def select_opening(report, coordinate):
    single = report.get("trace_opening")
    if coordinate is None:
        require(single is not None or "trace_openings" not in report, "select a tile using --coordinate RECORD,POSITION,INDEX")
        return report
    opening = find_opening(report, coordinate)
    require(opening is not None, "coordinate must identify one reported opening")
    return dict(report, trace_opening=opening)


def find_opening(report, coordinate):
    """Return a unique disclosed tile, or None when the coordinate has not been disclosed."""
    requested = tuple(map(int, coordinate.split(",")))
    require(len(requested) == 3 and all(0 <= n < 2**32 for n in requested), "invalid trace coordinate")
    single = report.get("trace_opening")
    entries = [single] if single is not None else report.get("trace_openings", [])
    matches = [entry for entry in entries if tuple(entry[k] for k in ("record", "position", "index")) == requested]
    require(len(matches) <= 1, "coordinate must identify one reported opening")
    return matches[0] if matches else None


def load_opening_report(path, record, readout):
    lengths = [] if readout else None
    if record is not None:
        return selected_report(path, record, answer_lengths=lengths), lengths

    # The worker writes opening metadata after the records. Most single openings are in job 0.
    report = select_opening(selected_report(path, 0, answer_lengths=lengths), None)
    record = report["trace_opening"]["record"]
    if record != 0:
        del report
        lengths = [] if readout else None
        report = select_opening(selected_report(path, record, answer_lengths=lengths), None)
        require(report["trace_opening"]["record"] == record, "opening record changed during export")
    return report, lengths


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path)
    parser.add_argument("opening", type=Path)
    parser.add_argument("--coordinate", help="select RECORD,POSITION,INDEX in a multiple-opening report")
    parser.add_argument("--claim-report", type=Path, help="use the disputed report’s work paths at a matching Panel position")
    parser.add_argument("--assigned-panel", action="store_true", help="take openings from a singleton Panel replay for the specified original claim record")
    mode = parser.add_mutually_exclusive_group()
    parser.add_argument("--material-readout", type=Path, help="raw Readout stream for a public Readout leaf")
    mode.add_argument("--material-tile", nargs=3, type=int, metavar=("RECORD", "POSITION", "TILE"),
                      help="export a public response for an authenticated Trace position's numerical tile")
    mode.add_argument("--material-leaf", nargs=3, type=int, metavar=("RECORD", "TREE", "INDEX"),
                      help="export one public supply record; tree IDs are Input 1, Answer 2, Readout 3 and Trace 4")
    mode.add_argument("--readout", type=Path, help="open the matching decision and lanes from the raw Readout file")
    mode.add_argument("--record-tiles", type=int, metavar="RECORD", help="pack all reported tiles for a record into one history opening set")
    mode.add_argument("--end", type=int, metavar="RECORD", help="open the final answer token and terminal record")
    mode.add_argument("--execution-token", action="store_true", help="export the path for the token consumed at this position")
    mode.add_argument("--decision-token", action="store_true", help="open the chosen answer at this decision")
    mode.add_argument("--logit-program", type=Path, help="extract pinned logit geometry from a PALWTIR1 header")
    args = parser.parse_args()
    try:
        record = args.end if args.end is not None else args.record_tiles
        if args.material_tile:
            record, position, tile = args.material_tile
            require(min(args.material_tile) >= 0 and not (args.claim_report or args.assigned_panel or args.coordinate or args.material_readout),
                    "invalid public tile selection")
            args.coordinate = f"{record},{position},{tile}"
        if args.material_leaf:
            record, tree, index = args.material_leaf
            require(record >= 0 and not (args.claim_report or args.assigned_panel or args.coordinate), "invalid public material selection")
            require((tree == 3) == bool(args.material_readout), "public Readout leaf requires its raw stream")
        if args.coordinate is not None and record is None:
            record = int(args.coordinate.split(",", 1)[0])
        claim = None
        if args.assigned_panel:
            require(args.claim_report is not None and (args.coordinate is not None or args.record_tiles is not None),
                    "--assigned-panel requires --claim-report and a claim coordinate or record tile set")
            require(args.end is None and args.logit_program is None and args.readout is None and not args.execution_token,
                    "--assigned-panel applies to numerical tiles and decision tokens")
            claim = selected_report(args.claim_report, record)
            replay = panel_report(args.replay, record, assigned=True)
        elif args.logit_program and record is None:
            replay = DecoderReport(args.replay).read_metadata()
        else:
            replay, answer_lengths = load_opening_report(args.replay, record, args.material_readout or args.readout)
        if args.record_tiles is not None:
            require(args.coordinate is None, "--record-tiles selects the whole record")
        elif args.coordinate is not None or (args.logit_program is None and args.end is None and args.material_leaf is None):
            replay = select_opening(replay, args.coordinate)
        if args.claim_report and args.record_tiles is None:
            require(not (args.logit_program or args.end is not None or args.readout or args.execution_token),
                    "--claim-report applies to numerical tiles and decision tokens")
            if claim is None:
                claim = selected_report(args.claim_report, replay["trace_opening"]["record"])
            replay = opening_for_claim(replay, claim)
        if args.record_tiles is not None:
            if args.claim_report and claim is None:
                claim = selected_report(args.claim_report, args.record_tiles)
            data = export_record_tiles(replay, args.record_tiles, claim)
        elif args.material_tile:
            opening = replay["trace_opening"]
            # Authenticate the outer position before exporting its numerical path.
            position_prefixes(replay, record, [opening])
            framed = tile_suffix(bytearray(), opening)
            data = framed[:2][::-1] + framed[2:]
        elif args.material_leaf:
            data = public_leaf(replay, record, tree, index, args.material_readout, answer_lengths)
        elif args.logit_program:
            data = export_logit_program(replay, args.logit_program)
        elif args.decision_token:
            data = export_position_token(replay, decision=True)
        elif args.end is not None:
            data = export_end(replay, args.end)
        elif args.readout:
            with args.readout.open("rb") as rows:
                data = export_readout(replay, rows, answer_lengths)
        else:
            data = export_position_token(replay) if args.execution_token else export(replay)
        with tempfile.NamedTemporaryFile(dir=args.opening.parent) as f:
            f.write(data)
            f.flush()
            os.link(f.name, args.opening)
    except (ValueError, TypeError, IndexError, KeyError, OSError, struct.error) as e:
        parser.exit(1, f"{e}\n")
