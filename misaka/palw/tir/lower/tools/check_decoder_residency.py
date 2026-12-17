#!/usr/bin/env python3
"""Compare two decoder families using the shipped HF fixtures and normal CLI entry points."""
import argparse
import hashlib
import io
from copy import deepcopy
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def reseal_changed_tile(replay, replacement=None, *, changed_nodes=None):
    """Negative fixture: change a numerical lane and seal the new bytes in consistent work roots."""
    from check_decoder_work import digest
    altered = deepcopy(replay)
    spec, opening = altered["decoder_spec"], altered["trace_opening"]
    rec = altered["records"][opening["record"]]
    pos = opening["position"]
    key = bytes.fromhex(spec["digest"])
    raw = bytearray.fromhex(opening["tile_hex"])
    if replacement is None:
        raw[-1] ^= 1
    else:
        raw = bytearray(replacement)
    opening["tile_hex"] = raw.hex()
    domain = b"MISAKA/PALW/TIR/local-decoder-trace/tile/v1"
    node = digest("misaka-palw/artifact/leaf/v1", struct.pack("<I", len(domain)) + domain +
                  struct.pack("<III", 0xffffffff, 0, len(raw)) + raw)
    at, width = opening["index"], opening["tiles"]
    siblings = iter(bytes.fromhex(h) for h in opening["siblings"])
    level = 0
    while width > 1:
        if changed_nodes is not None:
            changed_nodes[level, at] = node.hex()
        level += 1
        if (at ^ 1) < width:
            sibling = next(siblings)
            node = digest("misaka-palw/artifact/node/v1", sibling + node if at % 2 else node + sibling)
        at //= 2
        width = (width + 1) // 2
    assert next(siblings, None) is None
    rec["trace_positions"][pos]["root"] = digest("MISAKA/PALW/TIR/local-decoder-trace/position/v1",
                                                  key + struct.pack("<IQ", pos, opening["tiles"]) + node).hex()
    reseal_work_roots(rec, spec)
    return altered


def reseal_work_roots(rec, spec):
    from check_decoder_work import digest, tree, trace_records
    work = rec["work"]
    key, attempt = bytes.fromhex(spec["digest"]), bytes.fromhex(rec["attempt"])
    roots = list(zip(work["counts"][:3], map(bytes.fromhex, work["roots"][:3]), strict=True))
    records = trace_records(rec["trace_positions"], rec["input_ids"], rec["generated"], spec["max_new_tokens"],
                            spec["width"], work["stop"] == "EOS", roots)
    roots.append(tree(4, records, key, attempt))
    work["roots"][3] = roots[3][1].hex()
    work["ticket"] = digest("MISAKA/PALW/TIR/hex64-work/ticket/v1",
                            key + attempt + b"".join(struct.pack("<Q", n) + r for n, r in roots), 32).hex()


def reseal_changed_readout(replay, raw):
    from check_decoder_work import tree
    altered = deepcopy(replay)
    spec, opening = altered["decoder_spec"], altered["trace_opening"]
    record, pos = opening["record"], opening["position"]
    rec = altered["records"][record]
    width = spec["width"]
    decision = pos + 1 - len(rec["input_ids"])
    start = 4 * width * sum(len(r["generated"]) for r in altered["records"][:record])
    lane = (opening["index"] - rec["trace_positions"][pos]["readout_first_tile"]) * 64
    changed = bytearray(raw)
    changed[start + 4 * (decision * width + lane)] ^= 1
    def leaves():
        for d in range(len(rec["generated"])):
            for first in range(0, width, 64):
                offset = start + 4 * (d * width + first)
                yield struct.pack("<II", d, first) + changed[offset:offset + 4 * min(64, width-first)]
    _, z = tree(3, leaves(), bytes.fromhex(spec["digest"]), bytes.fromhex(rec["attempt"]))
    rec["work"]["roots"][2] = z.hex()
    reseal_work_roots(rec, spec)
    return altered, changed


def change_selection(replay, token):
    from check_decoder_work import tree
    changed = deepcopy(replay)
    opening, spec = changed["trace_opening"], changed["decoder_spec"]
    rec = changed["records"][opening["record"]]
    decision = opening["position"] + 1 - len(rec["input_ids"])
    rec["generated"][decision] = token
    leaves = (struct.pack("<I", v) for v in rec["generated"])
    _, root = tree(2, leaves, bytes.fromhex(spec["digest"]), bytes.fromhex(rec["attempt"]))
    rec["work"]["roots"][1] = root.hex()
    reseal_work_roots(rec, spec)
    return changed


def check_greedy_fixture(binaries, work, artifact, products, generate, replay_args, run):
    from export_ticket_tile import export, export_logit_program, export_position_token
    checker = "palw-check-ticket-tile"
    program = work / "decision.program"
    program.write_bytes(export_logit_program(products, artifact))
    spec = products["decoder_spec"]["digest"]
    rec = products["records"][0]
    position = len(rec["input_ids"]) - 1
    selected = rec["generated"][0]
    tile = int(run(checker, "logit-index", program, spec, position, selected).stdout)
    opening = generate(*replay_args, "--open-trace-tile", f"0,{position},{tile}")
    from export_ticket_tile import opening_for_claim, select_opening
    coords = ["1,0,0", f"0,{position},{tile}", f"0,{position},{tile-1}"]
    options = [arg for coord in coords for arg in ("--open-trace-tile", coord)]
    multi = generate(*replay_args, *options)
    assert multi["records"] == opening["records"] and len(multi["trace_openings"]) == len(coords)
    for coord in coords:
        ref = opening if coord == coords[1] else generate(*replay_args, "--open-trace-tile", coord)
        assert export(select_opening(multi, coord)) == export(ref)
    assert "duplicate trace tile" in generate(*replay_args, *options, "--open-trace-tile", coords[0], should_pass=False)
    assert "outside replay" in generate(*replay_args, *options, "--open-trace-tile", "2,0,0", should_pass=False)
    raw = bytearray.fromhex(opening["trace_opening"]["tile_hex"])
    first = int.from_bytes(raw[19:23], "little")
    count = raw[23]
    other = first if first != selected else first + 1
    assert first <= other < first+count
    numerical, answer = work / "decision.tile", work / "decision.answer"
    def compare(report, actual, candidate, expected, pos=position):
        numerical.write_bytes(export(report))
        answer.write_bytes(export_position_token(report, decision=True))
        record = report["records"][0]
        result = run(checker, "check-decision", program, numerical, numerical, answer, spec, record["attempt"],
                     record["work"]["ticket"], pos, actual, candidate, should_pass=expected == 0)
        assert result.returncode == expected, result.stderr
    compare(opening, selected, other, 0)
    compare(opening, selected, selected, 1)
    compare(opening, selected, 0xffffffff, 1)
    compare(opening, other, selected, 1)  # wrong answer opening
    disputed = change_selection(opening, other)
    del disputed["trace_opening"]
    reanchored = opening_for_claim(select_opening(multi, coords[1]), disputed)
    compare(reanchored, other, selected, 2)
    disputed_path, replay_path = work / "disputed.json", work / "multi.json"
    disputed_path.write_text(json.dumps(disputed))
    replay_path.write_text(json.dumps(multi))
    tool = Path(__file__).with_name("check_decoder_decision_dispute.py")
    args = [sys.executable, "-B", tool, "prepare", disputed_path, replay_path, artifact, binaries / checker, spec,
            rec["attempt"], disputed["records"][0]["work"]["ticket"]]
    assert json.loads(subprocess.check_output([*args, "--coordinates"]))["coordinates"] == [coords[1]]
    bundle = work / "decision.zip"
    assert json.loads(subprocess.check_output([*args, "--evidence", bundle]))["court_exit"] == 2
    offline = [sys.executable, "-B", tool, "verify", bundle, binaries / checker, *args[-3:]]
    assert subprocess.run(offline, capture_output=True).returncode == 2
    assert subprocess.run([*offline[:-1], "00" * 32], capture_output=True).returncode == 1
    # A separately replayed record zero must also adjudicate the same claim at batch index one.
    batched = deepcopy(disputed)
    batched["records"] = [multi["records"][1], disputed["records"][0]]
    disputed_path.write_text(json.dumps(batched))
    replay_path.write_text(json.dumps(dict(multi, records=multi["records"][:1])))
    assigned = work / "assigned-decision.zip"
    assert subprocess.run([*args, "--record", "1", "--assigned-panel", "--evidence", assigned], capture_output=True).returncode == 1
    assert not assigned.exists()
    replay_path.write_text(json.dumps(dict(multi, records=[rec], trace_openings=[])))
    need = json.loads(subprocess.check_output([*args, "--record", "1", "--assigned-panel", "--coordinates"]))
    assert need["missing"] == [f"1,{position},{tile}"] and need["panel_open_coordinates"] == [f"0,{position},{tile}"]
    replay_path.write_text(json.dumps(dict(multi, records=[rec], trace_openings=[o for o in multi["trace_openings"] if o["record"] == 0])))
    assert json.loads(subprocess.check_output([*args, "--record", "1", "--assigned-panel", "--evidence", assigned]))["court_exit"] == 2
    assert subprocess.run([assigned if item == bundle else item for item in offline], capture_output=True).returncode == 2
    from export_ticket_tile import export_record_tiles
    packed = work / "assigned-tiles.bin"
    exporter = [sys.executable, "-B", Path(__file__).with_name("export_ticket_tile.py"), replay_path]
    selectors = ["--assigned-panel", "--claim-report", disputed_path]
    subprocess.run([*exporter, packed, *selectors, "--record-tiles", "1"], check=True)
    assert packed.read_bytes() == export_record_tiles(multi, 0, disputed)
    for extension, expected in (([], export(reanchored)), (["--decision-token"], export_position_token(reanchored, decision=True))):
        output = work / ("assigned-answer.bin" if extension else "assigned-tile.bin")
        subprocess.run([*exporter, output, *selectors, "--coordinate", f"1,{position},{tile}", *extension], check=True)
        assert output.read_bytes() == expected
    wrong = work / "wrong-assignment.bin"
    assert subprocess.run([*exporter, wrong, *selectors, "--coordinate", f"0,{position},{tile}"], capture_output=True).returncode == 1
    assert not wrong.exists()
    replay_path.write_text(json.dumps(multi))
    disputed_path.write_text(json.dumps(disputed))
    unchanged = bundle.read_bytes()
    assert subprocess.run([*args, "--evidence", bundle], capture_output=True).returncode == 1 and bundle.read_bytes() == unchanged
    wrong_ticket = [*args[:-1], "00" * 32, "--evidence", work / "wrong.zip"]
    assert subprocess.run(wrong_ticket, capture_output=True).returncode == 1 and not (work / "wrong.zip").exists()
    # The selected and competing logits share this tile. Change a sibling subtree in the claim.
    direct = change_selection(opening, other)
    direct["trace_opening"]["siblings"][0] = "ff" * 64
    direct = reseal_changed_tile(direct, bytes.fromhex(direct["trace_opening"]["tile_hex"]))
    disputed_path.write_text(json.dumps(direct))
    direct_args = [*args[:-1], direct["records"][0]["work"]["ticket"]]
    assert json.loads(subprocess.check_output([*direct_args]))["court_exit"] == 2
    del direct["trace_opening"]
    disputed_path.write_text(json.dumps(direct))
    missing = json.loads(subprocess.check_output([*direct_args, "--coordinates"]))
    assert missing["missing"] == [coords[1]] and missing["opening_sources"] == ["claim"]
    assert subprocess.run(direct_args, capture_output=True).returncode == 1
    disputed_path.write_text(json.dumps(disputed))
    for field in ("attempt", "input_ids", "trace_positions", "position_type"):
        invalid = deepcopy(disputed)
        item = invalid["records"][0]
        if field == "trace_positions":
            item[field][position]["root"] = "00" * 64
        elif field == "position_type":
            item["trace_positions"][position]["position"] = float(position)
        elif field == "input_ids":
            item[field][0] ^= 1
        else:
            item[field] = "ff" * 32
        try:
            opening_for_claim(opening, invalid)
        except ValueError:
            pass
        else:
            raise AssertionError(f"accepted unrelated claim {field}")
    compare(opening, selected, other, 1, pos=position-1)
    corrupted = bytearray(program.read_bytes())
    corrupted[-1] ^= 1
    invalid_program = work / "wrong-decision.program"
    invalid_program.write_bytes(corrupted)
    assert run(checker, "logit-index", invalid_program, spec, position, selected, should_pass=False).returncode == 1
    # Independently choose new lane values, then seal genuine paths for the changed claim.
    lo, hi = sorted((selected, other))
    width = (len(raw)-24)//count
    for low_value, high_value, actual, challenger, status in [(1, 2, lo, hi, 2), (1, 2, hi, lo, 0),
                                                             (2, 2, hi, lo, 2), (2, 2, lo, hi, 0)]:
        for token, value in [(lo, low_value), (hi, high_value)]:
            start = 24 + (token-first)*width
            raw[start:start+width] = value.to_bytes(width, "little", signed=True)
        report = change_selection(reseal_changed_tile(opening, raw), actual)
        compare(report, actual, challenger, status)


def change_projection_lane(report, index, position, lane, byte=0):
    """Flip one lane byte and rebuild all paths that include the changed subtree."""
    from export_ticket_tile import select_opening
    last = select_opening(report, f"0,{position},{index}")
    raw = bytearray.fromhex(last["trace_opening"]["tile_hex"])
    header = 20 + 4 * raw[14]
    count = raw[header-1]
    width = (len(raw)-header)//count
    assert 0 <= byte < width and 0 <= lane % 64 < count
    raw[header + width*(lane % 64) + byte] ^= 1
    return reseal_projection_openings(last, raw)


def reseal_projection_openings(last, raw):
    index = last["trace_opening"]["index"]
    nodes = {}
    altered = reseal_changed_tile(last, raw, changed_nodes=nodes)
    for proof in altered["trace_openings"]:
        if (proof["record"], proof["position"]) != (last["trace_opening"]["record"], last["trace_opening"]["position"]):
            continue
        if proof["index"] == index:
            proof["tile_hex"] = raw.hex()
            continue
        at, size, level, used = proof["index"], proof["tiles"], 0, 0
        while size > 1:
            if (at ^ 1) < size:
                if (level, at ^ 1) in nodes:
                    proof["siblings"][used] = nodes[level, at ^ 1]
                used += 1
            at, size, level = at//2, (size+1)//2, level+1
    del altered["trace_opening"]
    return altered


def check_trace_localization(binaries, work, artifact, generate, replay_args):
    from export_ticket_tile import select_opening
    from localize_decoder_trace import localize, pre_carry_dispute
    indices = (0, 4, 6, 7, 11)
    args = [part for index in indices for part in ("--open-trace-tile", f"0,1,{index}")]
    panel = generate(*replay_args, *args)
    claim = panel
    for index in (11, 7):
        chosen = select_opening(claim, f"0,1,{index}")
        raw = bytearray.fromhex(chosen["trace_opening"]["tile_hex"])
        raw[-1] ^= 1
        claim = reseal_projection_openings(chosen, raw)
    spec = panel["decoder_spec"]["digest"]
    rec = panel["records"][0]
    tickets = [report["records"][0]["work"]["ticket"] for report in (claim, panel)]
    def locate(left, right, pins=tickets):
        return localize(left, right, 0, spec, rec["attempt"], pins, binaries / "palw-check-ticket-tile", work)
    assert locate(panel, panel, [tickets[1]] * 2)["status"] == "matching-position-prefix"
    result = locate(claim, panel)
    assert result["coordinate"] == "0,1,7" and result["inspected"] == [0, 4, 6, 7]
    assert result["claim_tile_hex"] != result["panel_tile_hex"] and result["status"] == "different-tile"
    selected = select_opening(panel, "0,1,0")
    raw = bytearray.fromhex(selected["trace_opening"]["tile_hex"])
    raw[-1] ^= 1
    pre_claim = reseal_projection_openings(selected, raw)
    pre_ticket = pre_claim["records"][0]["work"]["ticket"]
    pre_result = locate(pre_claim, panel, [pre_ticket, tickets[1]])
    assert pre_result["coordinate"] == "0,1,0"
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        directory = Path(tmp)
        bundle = directory / "pre-carry.zip"
        pins = [spec, rec["attempt"], pre_ticket]
        result = pre_carry_dispute(pre_claim, pre_result["coordinate"], artifact, binaries / "palw-check-ticket-tile",
                                   pins, bundle, directory)
        assert result["status"] == "contradiction"
        verify = [sys.executable, "-B", Path(__file__).with_name("check_decoder_decision_dispute.py"), "verify",
                  bundle, binaries / "palw-check-ticket-tile"]
        assert subprocess.run([*verify, *pins], capture_output=True).returncode == 2
        assert subprocess.run([*verify, *pins[:2], tickets[1]], capture_output=True).returncode == 1
    partial = dict(claim, trace_openings=claim["trace_openings"][:2])
    need = locate(partial, panel)
    assert need["coordinate"] == "0,1,6" and need["needed_from"] == ["claim"]
    tampered = deepcopy(claim)
    tampered["trace_openings"][0]["siblings"][0] = "00" * 64
    for left, pins in [(tampered, tickets), (claim, tickets[::-1])]:
        try:
            locate(left, panel, pins)
        except ValueError:
            continue
        raise AssertionError("localized inconsistent or unpinned trace")


def check_vector_fixture(binaries, work, artifact, products, generate, replay_args, run, stage):
    from export_ticket_tile import export, export_logit_program, select_opening
    checker = "palw-check-ticket-tile"
    desc = products["decoder_spec"]
    rec = products["records"][0]
    spec, attempt = desc["digest"], rec["attempt"]
    position = len(rec["input_ids"])-1
    lane = rec["generated"][0] if stage == "projection" else 0
    program, frame, params = (work / (stage + "." + name) for name in ["program", "frame", "params"])
    program.write_bytes(export_logit_program(products, artifact))
    frame.write_bytes(bytes.fromhex(desc["canonical_hex"]))
    selector = []
    if stage == "layer":
        candidates = run(checker, "layer-vectors", program, spec, 0).stdout.splitlines()
        source, target, width = map(int, candidates[0].split())
        selector = [0, source, target]
        lane = width-1
        for invalid in [[65535, source, target], [0, target, source], [0, source, 65535]]:
            assert run(checker, "layer-indices", *invalid, program, spec, position, lane, should_pass=False).returncode == 1
    indices = list(map(int, run(checker, f"{stage}-indices", *selector, program, spec, position, lane).stdout.split()))
    coords = [f"0,{position},{i}" for i in indices]
    requested = list(coords)
    if stage in ("projection", "activation"):
        # The localizer probes the left edge of each subtree containing the changed output.
        for bits in range(indices[-1].bit_length(), -1, -1):
            prefix = (indices[-1] >> bits) << bits
            probe = f"0,{position},{prefix}"
            if probe not in requested:
                requested.append(probe)
    multi = generate(*replay_args, *(arg for coord in requested for arg in ("--open-trace-tile", coord)))
    files = [work / f"{stage}-{i}.bin" for i in indices]
    first = select_opening(multi, coords[0])
    wrong_layer = bytearray.fromhex(first["trace_opening"]["tile_hex"])
    wrong_layer[9] ^= 1  # layer field in the authenticated TIR tile
    cases = [(0, multi), (1, reseal_projection_openings(first, wrong_layer)),
             (2, change_projection_lane(multi, indices[-1], position, lane))]
    for status, report in cases:
        for path, coord in zip(files, coords, strict=True):
            path.write_bytes(export(select_opening(report, coord)))
        q = [spec, attempt, report["records"][0]["work"]["ticket"], position, lane]
        if status == 0:
            run(checker, f"prepare-{stage}", *selector, artifact, desc["max_new_tokens"], "none", frame, *q, params, *files[:-1])
        cmd = [checker, f"check-{stage}", *selector, params, *q, files[-1], *files[:-1]]
        assert run(*cmd, should_pass=status == 0).returncode == status
        assert run(*cmd[:-1], should_pass=False).returncode == 1
    if stage in ("projection", "activation"):
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            directory = Path(tmp)
            claim, panel, bundle = (directory / name for name in ("claim", "panel", "bundle.zip"))
            claim.write_text(json.dumps(report))
            panel.write_text(json.dumps(multi))
            pins = [spec, attempt, report["records"][0]["work"]["ticket"]]
            cmd = [sys.executable, "-B", Path(__file__).with_name("localize_decoder_trace.py"),
                   claim, panel, binaries / checker, *pins, rec["work"]["ticket"], "--model", artifact, "--evidence", bundle]
            result = json.loads(subprocess.check_output(cmd))
            assert result["coordinate"] == coords[-1] and result["arithmetic"]["stage"] == stage
            verify = [sys.executable, "-B", Path(__file__).with_name("check_decoder_decision_dispute.py"), "verify", bundle, binaries / checker]
            assert subprocess.run([*verify, *pins], capture_output=True).returncode == 2
            assert subprocess.run([*verify, *pins[:2], rec["work"]["ticket"]], capture_output=True).returncode == 1
    original = params.read_bytes()
    params.write_bytes(original[:-1])
    assert run(*cmd, should_pass=False).returncode == 1


def check_history_fixture(binaries, work, artifact, products, generate, replay_args, run):
    from export_ticket_tile import export, export_logit_program, export_record_tiles, select_opening
    checker = "palw-check-ticket-tile"
    desc, rec = products["decoder_spec"], products["records"][0]
    spec = desc["digest"]
    program, frame, params = (work / ("history." + name) for name in ["program", "frame", "params"])
    program.write_bytes(export_logit_program(products, artifact))
    frame.write_bytes(bytes.fromhex(desc["canonical_hex"]))
    target, width = map(int, run(checker, "history-targets", program, spec, 0).stdout.splitlines()[0].split())
    pos, lane = 19, width-1
    selector = [pos, 0, target, lane]
    def plan(position):
        result = run(checker, "history-indices", program, spec, position, 0, target, lane)
        return [tuple(map(int, row.split())) for row in result.stdout.splitlines()]
    assert all(t == 0 for t, _ in plan(0))
    coords = plan(pos)
    # Fixture models were lowered with --max-window 16.
    assert max(t for t, _ in coords) == pos and pos-15 <= min(t for t, _ in coords) < pos
    multi = generate(*replay_args, *(arg for t, i in coords for arg in ("--open-trace-tile", f"0,{t},{i}")))
    tile_dir = work / "history-tiles"
    tile_dir.mkdir()
    paths = [tile_dir / f"{t}-{i}.bin" for t, i in coords]
    for status, report in [(0, multi), (2, change_projection_lane(multi, coords[-1][1], pos, lane))]:
        for path, (t, i) in zip(paths, coords, strict=True):
            path.write_bytes(export(select_opening(report, f"0,{t},{i}")))
        q = [spec, rec["attempt"], report["records"][0]["work"]["ticket"], *selector]
        if status == 0:
            run(checker, "prepare-history", artifact, desc["max_new_tokens"], "none", frame, *q, tile_dir, params)
        cmd = [checker, "check-history", params, *q, tile_dir]
        assert run(*cmd, should_pass=status == 0).returncode == status
        packed = work / "history.set"
        data = export_record_tiles(report, 0)
        singles = sorted(zip(coords, paths, strict=True))
        expected = bytearray(b"PALWHSET" + struct.pack("<I", len(singles)))
        for (t, i), path in singles:
            material = path.read_bytes()
            expected.extend(struct.pack("<IIH", t, i, len(material)) + material)
        assert data == expected and export_record_tiles(report, 0, report) == expected
        if status == 2:
            try:
                export_record_tiles(multi, 0, report)
            except ValueError as error:
                assert "claim position commitment differs" in str(error)
            else:
                raise AssertionError("packed a Panel opening from a different claim position")
        packed.write_bytes(data)
        assert run(*cmd[:-1], packed, should_pass=status == 0).returncode == status
        for broken in (data[:-1], data+b"x", data[:8]+struct.pack("<I", 514)+data[12:]):
            packed.write_bytes(broken)
            assert run(*cmd[:-1], packed, should_pass=False).returncode == 1
        if status == 2:
            from localize_decoder_trace import history_dispute
            coordinate = f"0,{pos},{coords[-1][1]}"
            def tile_hex(report):
                return select_opening(report, coordinate)["trace_opening"]["tile_hex"]
            located = dict(coordinate=coordinate, claim_tile_hex=tile_hex(report), panel_tile_hex=tile_hex(multi))
            bundle = work / "history.zip"
            directory = work / "package-history"
            directory.mkdir()
            native = binaries / checker
            checked = history_dispute(report, multi, located, artifact, native, q[:3], bundle, directory)
            assert checked["status"] == "contradiction" and checked["coordinates"]["lane"] == lane
            assert not (directory / "sources").exists()
            assert not (directory / "sources.set").exists() and (directory / "tiles.bin").read_bytes() == data
            # An authentic but unrequested tile must stay out of the portable contradiction.
            extra = next(i for i in range(multi["records"][0]["trace_positions"][0]["tiles"]) if (0, i) not in coords)
            extra_opening = generate(*replay_args, "--open-trace-tile", f"0,0,{extra}")["trace_opening"]
            extra_panel = dict(multi, trace_openings=[*multi["trace_openings"], extra_opening])
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                scratch = Path(tmp)
                superset = history_dispute(report, extra_panel, located, artifact, native, q[:3], scratch / "history.zip", scratch)
                assert superset == checked and (scratch / "sources.set").is_file()
                assert (scratch / "tiles.bin").read_bytes() == data
            # Missing dependencies at a shared earlier position can be requested from the Panel.
            key = coords[0]
            def omit(source):
                return dict(source, trace_openings=[e for e in source["trace_openings"] if (e["position"], e["index"]) != key])
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                dest = Path(tmp) / "incomplete.zip"
                missing = history_dispute(omit(report), omit(multi), located, artifact, native, q[:3], dest, Path(tmp), panel_record=0)
                assert missing["missing"] == [f"0,{key[0]},{key[1]}"] and not dest.exists()
                assert missing["panel_open_coordinates"] == (missing["missing"] if key[0] != pos else [])
            verify = [sys.executable, "-B", Path(__file__).with_name("check_decoder_decision_dispute.py"), "verify",
                      bundle, native, spec, q[1]]
            assert subprocess.run([*verify, q[2]], capture_output=True).returncode == 2
            wrong_ticket = multi["records"][0]["work"]["ticket"]
            assert subprocess.run([*verify, wrong_ticket], capture_output=True).returncode == 1
        # A valid opening from another position in this ticket cannot supply an old KV row.
        wrong = next(file for file, coord in zip(paths, coords) if coord[0] != coords[0][0])
        paths[0].write_bytes(wrong.read_bytes())
        assert run(*cmd, should_pass=False).returncode == 1
        paths[0].unlink()
        assert paths[0].name in run(*cmd, should_pass=False).stderr
        pending = work / "missing-history.params"
        prepare = [checker, "prepare-history-used", artifact, desc["max_new_tokens"], "none", frame, *q, tile_dir, pending]
        refusal = run(*prepare, should_pass=False)
        assert refusal.returncode == 3 and list(map(int, refusal.stdout.split())) == list(coords[0]) and not pending.exists()
        paths[0].write_bytes(b"truncated")
        corrupt = run(*prepare, should_pass=False)
        assert corrupt.returncode == 1 and not corrupt.stdout and not pending.exists()


def check_expert_fixture(binaries, work, artifact, products, generate, replay_args, run):
    from export_ticket_tile import export_record_tiles, select_opening
    checker = "palw-check-ticket-tile"
    desc, record = products["decoder_spec"], products["records"][0]
    spec = desc["digest"]
    position = len(record["input_ids"]) - 1
    # check_history_fixture prepared the authenticated program and frame for this job.
    program, frame = work / "history.program", work / "history.frame"
    layer = 1
    tensors = run(checker, "layer-tensors", program, spec, layer).stdout.splitlines()
    node = next(int(line.split()[0]) for line in tensors if line.endswith(" [2, 64]"))
    lane = 64 + 13
    selector = [position, layer, node, lane]
    plan = run(checker, "history-indices", program, spec, *selector)
    coords = [tuple(map(int, row.split())) for row in plan.stdout.splitlines()]
    flags = [arg for pos, index in coords for arg in ("--open-trace-tile", f"0,{pos},{index}")]
    multi = generate(*replay_args, *flags)
    out_index = coords[-1][1]
    opened = select_opening(multi, f"0,{position},{out_index}")
    wrong_shape = bytearray.fromhex(opened["trace_opening"]["tile_hex"])
    assert struct.unpack_from("<II", wrong_shape, 15) == (2, 64)
    struct.pack_into("<II", wrong_shape, 15, 4, 32)
    params, packed = work / "expert.params", work / "expert.set"
    for status, report in [(0, multi), (2, change_projection_lane(multi, out_index, position, lane)),
                           (1, reseal_projection_openings(opened, wrong_shape))]:
        packed.write_bytes(export_record_tiles(report, 0))
        args = [spec, record["attempt"], report["records"][0]["work"]["ticket"], *selector]
        if status == 0:
            run(checker, "prepare-history", artifact, desc["max_new_tokens"], "none", frame, *args, packed, params)
        outcome = run(checker, "check-history", params, *args, packed, should_pass=status == 0)
        assert outcome.returncode == status
        if status == 1:
            assert "shape" in outcome.stderr
            from localize_decoder_trace import arithmetic_dispute
            coordinate = f"0,{position},{out_index}"
            located = dict(coordinate=coordinate, claim_tile_hex=wrong_shape.hex(), panel_tile_hex=opened["trace_opening"]["tile_hex"])
            native = binaries / checker
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                directory = Path(tmp)
                bundle = directory / "geometry.zip"
                checked = arithmetic_dispute(report, multi, located, artifact, native, args[:3], bundle, directory)
                assert checked["status"] == "contradiction" and "shape" in checked["court_result"]
                verify = [sys.executable, "-B", Path(__file__).with_name("check_decoder_decision_dispute.py"),
                          "verify", bundle, native, *args[:2]]
                assert subprocess.run(verify, capture_output=True).returncode == 1  # Missing pinned Ticket.
                assert subprocess.run([*verify, args[2]], capture_output=True).returncode == 2
                valid_ticket = record["work"]["ticket"]
                assert subprocess.run([*verify, valid_ticket], capture_output=True).returncode == 1
                reversed_tiles = dict(located, claim_tile_hex=located["panel_tile_hex"], panel_tile_hex=located["claim_tile_hex"])
                matched = arithmetic_dispute(multi, report, reversed_tiles, artifact, native, [spec, record["attempt"], valid_ticket],
                                             directory / "unused.zip", directory)
                assert matched["status"] == "claim-geometry-matches" and not (directory / "unused.zip").exists()
    duplicate = ["--open-trace-tile", f"0,{position},0"] * 2
    assert "duplicate" in generate(*replay_args, *duplicate, should_pass=False)
    too_many = [arg for i in range(514) for arg in ("--open-trace-tile", f"0,{position},{i}")]
    assert "513" in generate(*replay_args, *too_many, should_pass=False)


def check_indexed_input(binaries, work, common, jobs, expected):
    import signal
    source = json.loads(jobs.read_bytes())
    source["records"][1]["note"] = "second-record"
    # Exercise escaped strings, nested objects and a record crossing the reader's buffer boundary.
    source["records"][0]["note"] = {"punctuation": ['x"}\\', "{,]あ" * 3300]}
    payload = json.dumps({"other": [1.25, None], **source, "tail": {}}, ensure_ascii=False, indent=2).encode()
    path = work / "changeable-jobs.json"
    replacement = payload.replace(b"second-record", b"edited-record")
    assert len(replacement) == len(payload) and replacement != payload
    worker = [str(binaries / "palw-tir-generate"), *map(str, common)]
    env = dict(os.environ, RAYON_NUM_THREADS="2")
    invalid = deepcopy(source)
    invalid["records"][1]["attempt"] = "F" * 64
    path.write_text(json.dumps(invalid))
    dest = work / "invalid-attempt"
    rejected = subprocess.run([*worker, "--prompts", path, "--publish-job", dest, "--progress-every", "1"],
                              capture_output=True, text=True, env=env, timeout=30)
    assert rejected.returncode == 1 and "64 lowercase hexadecimal digits" in rejected.stderr
    assert "decoder progress" not in rejected.stderr and not dest.exists()
    for action in ("rewrite", "replace"):
        path.write_bytes(payload)
        dest = work / ("indexed-" + action)
        with subprocess.Popen([*worker, "--prompts", path, "--publish-job", dest, "--progress-every", "1"],
                              stderr=subprocess.PIPE, stdout=subprocess.DEVNULL, env=env, text=True) as child:
            try:
                for line in child.stderr:
                    if "record=0 positions=1" in line:
                        child.send_signal(signal.SIGSTOP)
                        break
                else:
                    raise AssertionError("worker exited before its first position")
                if action == "rewrite":
                    with path.open("r+b") as f:
                        f.seek(payload.index(b"second-record"))
                        f.write(b"edited-record")
                else:
                    other = work / "replacement.json"
                    other.write_bytes(b'{"records":[]}')
                    other.replace(path)
                child.send_signal(signal.SIGCONT)
                _, diagnostic = child.communicate(timeout=30)
            finally:
                if child.poll() is None:
                    child.kill()
        if action == "rewrite":
            assert child.returncode == 1 and "record 1 changed" in diagnostic and not dest.exists()
        else:
            assert child.returncode == 0 and json.loads((dest / "report.json").read_bytes())["records"] == expected
    dest = work / "pipe-jobs"
    piped = subprocess.run([*worker, "--prompts", "/dev/stdin", "--input-spool-bytes", str(len(payload)), "--publish-job", dest],
                           input=payload, capture_output=True, env=env, timeout=30)
    assert piped.returncode == 0, piped.stderr
    submitted = (dest / "report.json").read_bytes()
    report = json.loads(submitted)
    assert report["records"] == expected and report["input_spooled_bytes"] == len(payload)
    fixed = jobs.read_bytes()
    for delta in (-1, 0):
        read_fd, write_fd = os.pipe()
        with os.fdopen(write_fd, "wb") as writer:
            assert len(fixed) < os.fpathconf(writer.fileno(), "PC_PIPE_BUF")
            writer.write(fixed)
        panel = work / f"pipe-panel-{delta}"
        with os.fdopen(read_fd, "rb") as reader:
            replay = subprocess.run([*worker, "--prompts", "/dev/stdin", "--replay-inputs", f"/dev/fd/{reader.fileno()}",
                                     "--replay-readout", dest / "readout.i32le", "--publish-job", panel, "--progress-every", "1",
                                     "--input-spool-bytes", str(len(submitted) + len(fixed) + delta)], input=submitted,
                                    pass_fds=(reader.fileno(),), capture_output=True, env=env, timeout=30)
        if delta < 0:
            assert replay.returncode == 1 and b"input spool byte budget exceeded" in replay.stderr
            assert b"decoder progress" not in replay.stderr and not panel.exists()
        else:
            assert replay.returncode == 0, replay.stderr
            replayed = json.loads((panel / "report.json").read_bytes())
            assert replayed["records"] == expected and replayed["input_spooled_bytes"] == len(submitted) + len(fixed)

    # The spool remains live during execution and competes with the KV file in the same pool.
    kv_bytes = max(item["file_bytes"] for item in report["file_kv"])
    capacity = len(payload) + kv_bytes
    for delta in (-1, 0):
        pool = work / f"pipe-scratch-{delta}"
        target = work / f"pipe-scratch-output-{delta}"
        pool.mkdir()
        opts = ["--scratch-pool-directory", pool, "--scratch-pool-bytes", str(capacity + delta)]
        result = subprocess.run([*worker, "--prompts", "/dev/stdin", "--publish-job", target, *opts],
                                input=payload, capture_output=True, env=env, timeout=30)
        if delta:
            assert result.returncode == 1 and b"KV scratch reservation" in result.stderr and not target.exists()
        else:
            assert result.returncode == 0, result.stderr
            assert json.loads((target / "report.json").read_bytes())["records"] == expected

    oversize = work / "oversize-pipe"
    result = subprocess.run([*worker, "--prompts", "/dev/stdin", "--publish-job", oversize, *opts],
                            input=payload + b" " * (kv_bytes + 1), capture_output=True, env=env, timeout=30)
    assert result.returncode == 1 and b"input spool scratch reservation" in result.stderr and not oversize.exists()
    refusal = json.loads(next(line.removeprefix(b"decoder refusal ") for line in result.stderr.splitlines()
                              if line.startswith(b"decoder refusal ")))
    assert refusal["pool"] == "scratch" and refusal["stage"] == "input_spool"
    assert refusal["resulting_lease_bytes"] > capacity and refusal["retry_condition"] == "change_request_or_capacity"

    # Hold a pipe at EOF admission with all bytes leased. A different live process must
    # observe that charge, and SIGKILL must release it for the exact-capacity retry.
    import time
    held = work / "held-pipe-output"
    retry = work / "after-pipe-kill"
    with subprocess.Popen([*worker, "--prompts", "/dev/stdin", "--publish-job", held, *opts],
                          stdin=subprocess.PIPE, stderr=subprocess.PIPE, env=env) as child:
        try:
            child.stdin.write(payload + b" " * kv_bytes)
            child.stdin.flush()
            until = time.monotonic() + 10
            ledger = pool / "pgm1-scratch-pool-v1"
            while time.monotonic() < until:
                try:
                    if any(p.read_bytes() == capacity.to_bytes(8, "little") for p in ledger.glob("lease-*")):
                        break
                except FileNotFoundError:
                    pass
                time.sleep(.01)
            else:
                raise AssertionError("pipe did not reserve its full scratch capacity")
            args = [*worker, "--prompts", jobs, "--publish-job", retry, *opts]
            blocked = subprocess.run(args, env=env, capture_output=True, timeout=30)
            assert blocked.returncode == 1 and b"0 available" in blocked.stderr and not retry.exists()
        finally:
            child.kill()
            child.wait(timeout=5)
    assert not held.exists()
    args[args.index("--publish-job") + 1] = held
    resumed = subprocess.run(args, env=env, capture_output=True, timeout=30)
    assert resumed.returncode == 0, resumed.stderr
    assert json.loads((held / "report.json").read_bytes())["records"] == expected

    # A FIFO with no writer blocks in open(), before the first JSON byte is available.
    fifo = work / "idle-job-pipe"
    os.mkfifo(fifo)
    dest = work / "expired-pipe-job"
    expired = subprocess.run([*worker, "--prompts", fifo, "--publish-job", dest, "--deadline-ms", "250"],
                             capture_output=True, env=env, timeout=5)
    assert expired.returncode == 124 and b"deadline" in expired.stderr and not dest.exists()
    assert not list(work.glob(".palw-job-*"))


def check_batch_restart(binaries, work, common, jobs, producer, expected, rows, run):
    from fcntl import LOCK_EX, flock
    import signal
    worker = "palw-tir-generate"
    for role in ["producer", "panel"]:
        cache = work / f"cache-{role}"
        partial = work / f"partial-{role}"
        target = work / f"batch-{role}"
        args = ["--prompts", jobs] if role == "producer" else [
            "--prompts", producer, "--replay-inputs", jobs, "--replay-readout", rows]
        batch = [*common, *args, "--batch-checkpoints", cache]
        cmd = [*batch, "--checkpoint-record", 1, "--save-prefill", partial,
               "--prefill-position", 2, "--publish-job", target]
        with subprocess.Popen([binaries / worker, *map(str, cmd)], env=dict(os.environ, RAYON_NUM_THREADS="2"),
                              stderr=subprocess.PIPE, text=True) as child:
            for line in child.stderr:
                if "saved decoder prefill positions=2" in line:
                    child.kill()
                    break
            assert child.wait(timeout=30) == -signal.SIGKILL
        assert not target.exists() and len(list(cache.glob("*.record"))) == 1
        restored = run(worker, *batch, "--checkpoint-record", 1, "--resume-prefill", partial, "--publish-job", target,
                       "--record-resources")
        from check_decoder_soak import boundary_usage
        observations = [json.loads(line.removeprefix("decoder resources ")) for line in restored.stderr.splitlines()
                        if line.startswith("decoder resources ")]
        timing = boundary_usage(observations)["time_to_first_token_us"]
        assert timing["generated"]["count"] == timing["restored"]["count"] == 1
        assert [r["first_token"]["source"] for r in observations[1:]] == ["restored", "generated"]
        assert "restored batch record=0" in restored.stderr and "resumed decoder prefill positions=2" in restored.stderr
        recovered = json.loads((target / "report.json").read_bytes())
        assert recovered["records"] == expected
        full_positions = [len(row["trace_positions"]) for row in expected]
        assert recovered["position_counts"] == {
            "executed_prefill": len(expected[1]["input_ids"]) - 2,
            "executed_decode": len(expected[1]["generated"]) - 1,
            "restored": full_positions[0] + 2,
        }
        if role == "producer":
            assert (target / "readout.i32le").read_bytes() == rows.read_bytes()
        files = sorted(cache.glob("*.record"))
        assert len(files) == 2
        budget = sum(f.stat().st_size for f in files)
        denied = work / f"denied-{role}"
        assert "budget exceeded" in run(worker, *batch, "--batch-checkpoint-bytes", budget-1,
                                         "--publish-job", denied, should_pass=False).stderr
        cold = work / f"undersized-cold-{role}"
        early = run(worker, *common, *args, "--batch-checkpoints", cold, "--batch-checkpoint-bytes", 1,
                    "--progress-every", 1, "--publish-job", denied, should_pass=False)
        assert "batch checkpoint budget exceeded before record execution" in early.stderr
        assert "decoder progress" not in early.stderr and not list(cold.glob("*.record")) and not denied.exists()
        if role == "producer":
            tight = work / "partial-budget"
            fail = run(worker, *common, *args, "--batch-checkpoints", tight, "--batch-checkpoint-bytes", budget-1,
                       "--publish-job", denied, should_pass=False)
            assert "budget exceeded" in fail.stderr and len(list(tight.glob("*.record"))) == 1
            assert not list(tight.glob(".palw-batch-pending-*")) and not denied.exists()
            retry = run(worker, *common, *args, "--batch-checkpoints", tight, "--batch-checkpoint-bytes", budget,
                        "--publish-job", work / "recovered-budget")
            assert "restored batch record=0" in retry.stderr
        fd = os.open(cache, os.O_RDONLY)
        try:
            flock(fd, LOCK_EX)
            assert "in use" in run(worker, *batch, "--publish-job", denied, should_pass=False).stderr
        finally:
            os.close(fd)
        cached = work / f"reused-{role}"
        # Cache-only replay holds the mapped weights but needs no file KV for any record.
        success = run(worker, *batch, "--batch-checkpoint-bytes", budget, "--publish-job", cached,
                      "--scratch-pool-directory", work, "--scratch-pool-bytes", 1,
                      "--host-pool-directory", work, "--host-pool-bytes", common[0].stat().st_size)
        assert success.stderr.count("restored batch record=") == 2
        report = json.loads((cached / "report.json").read_bytes())
        assert report["position_counts"] == dict(executed_prefill=0, executed_decode=0, restored=sum(full_positions))
        assert report["records"] == expected and report["file_kv"] == [{"restored_complete_record": True}]*2
        assert report["batch_checkpoints"] == dict(budget_bytes=budget, existing_record_bytes=budget,
                                                   written_record_bytes=0, retained_record_bytes=budget)
        usage = json.loads((target / "report.json").read_bytes())["batch_checkpoints"]
        assert usage["budget_bytes"] is None and usage["retained_record_bytes"] == budget
        assert 0 < usage["written_record_bytes"] == budget - usage["existing_record_bytes"] < budget
        assert report["host_placement"]["worker_peak_reserved_bytes"] == common[0].stat().st_size
        original = files[0].read_bytes()
        files[0].write_bytes(original[:-1])
        run(worker, *batch, "--publish-job", denied, should_pass=False)
        assert not denied.exists()
        files[0].write_bytes(original)
        if role == "panel":
            opened = work / "batch-opening"
            inspected = run(worker, *batch, "--open-trace-tile", "1,0,0", "--publish-job", opened)
            trace = json.loads((opened / "report.json").read_bytes())
            assert inspected.stderr.count("restored batch record=") == 1
            assert trace["records"] == expected and trace["trace_opening"]["record"] == 1
            # Change the submitted second record after its first verification.
            bad = work / "bad-batch-rows"
            submitted = bytearray(rows.read_bytes())
            submitted[-1] ^= 1
            bad.write_bytes(submitted)
            error = run(worker, *common, "--prompts", producer, "--replay-inputs", jobs, "--replay-readout", bad,
                        "--batch-checkpoints", cache, "--publish-job", denied, should_pass=False)
            assert "Readout mismatch at record 1" in error.stderr and not denied.exists()
        else:
            reversed_jobs = work / "reordered-jobs.json"
            reordered = list(reversed(json.loads(jobs.read_bytes())["records"]))
            reversed_jobs.write_text(json.dumps({"records": reordered}))
            output = work / "reordered-batch"
            reuse = run(worker, *common, "--prompts", reversed_jobs, "--batch-checkpoints", cache, "--publish-job", output)
            assert reuse.stderr.count("restored batch record=") == 2
            assert json.loads((output / "report.json").read_bytes())["records"] == expected[::-1]
            boundary = len(expected[0]["generated"]) * 4 * json.loads(producer.read_bytes())["readout"]["width"]
            data = rows.read_bytes()
            assert (output / "readout.i32le").read_bytes() == data[boundary:] + data[:boundary]


def check_family(binaries, work, model, metal_budget, ticket_tiles=False):
    def run(command, *args, threads=2, should_pass=True):
        result = subprocess.run(
            [binaries / command, *map(str, args)], capture_output=True, text=True,
            env=dict(os.environ, RAYON_NUM_THREADS=str(threads)), check=False,
        )
        if should_pass != (result.returncode == 0):
            raise RuntimeError(f"{command} returned {result.returncode}\n{result.stderr}")
        return result

    sequences = work / "sequences.json"
    sequences.write_text(json.dumps({"source": "fixed fixture input", "sequences": [[2, 4, 8, 16], [3, 1, 2, 6]]}))
    prompts = work / "prompts.json"
    prompts.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}, {"input_ids": [2, 3]}]}))
    artifact = work / "model.palwtir"
    repeat = work / "repeat.palwtir"
    # A fixture tokenizer with exactly as many IDs as these model programs.
    tokenizer = work / "tokenizer.json"
    tokenizer.write_text(json.dumps({"version": "1.0", "model": {
        "type": "WordLevel", "vocab": {f"t{i}": i for i in range(64)}, "unk_token": "t0"}}))
    run("palw-tir-convert", model, "--calib", sequences, "--out", repeat, "--max-window", 16)
    assert "pinned tokenizer" in run("palw-tir-generate", repeat, "--describe-decoder", should_pass=False).stderr
    for path, threads in [(artifact, 1), (repeat, 3)]:
        run("palw-tir-convert", model, "--calib", sequences, "--out", path, "--max-window", 16, "--tokenizer", tokenizer, threads=threads)
    assert digest(artifact) == digest(repeat)

    # HF cache snapshots link names to content blobs. A lower-priority local vocabulary
    # must not override a linked tokenizer.json or mask a broken link to the chosen tokenizer.
    view = work / "snapshot"
    view.mkdir()
    for entry in model.iterdir():
        (view / entry.name).symlink_to(entry.resolve())
    (view / "tokenizer.json").symlink_to(tokenizer)
    (view / "vocab.txt").write_text("lower-priority vocabulary")
    args = [view, "--calib", sequences, "--out", repeat, "--max-window", 16]
    shared_store = work / "shared-chunks"
    shared_store.mkdir()
    retained = shared_store / "previous-job"
    retained.write_bytes(b"keep")
    run("palw-tir-convert", *args, "--chunk-store", shared_store)
    assert list(shared_store.iterdir()) == [retained] and retained.read_bytes() == b"keep"
    assert digest(repeat) == digest(artifact)
    kept = [*args, "--chunk-store", shared_store, "--keep-chunks"]
    run("palw-tir-convert", *kept)
    chunk = next(p for p in shared_store.glob("*/*") if p.is_file() and p.stat().st_size)
    data = bytearray(chunk.read_bytes())
    data[0] ^= 1
    chunk.write_bytes(data)
    failed = run("palw-tir-convert", *kept, should_pass=False)
    assert "does not hash to its address" in failed.stderr and digest(repeat) == digest(artifact)
    assert not list(work.glob(".palw-import-*"))
    (view / "tokenizer.json").unlink()
    (view / "tokenizer.json").symlink_to(view / "missing")
    for override in ([], ["--tokenizer", view / "missing"]):
        refused = run("palw-tir-convert", *args, *override, should_pass=False)
        assert "tokenizer" in refused.stderr and digest(repeat) == digest(artifact)

    def generate(*options, should_pass=True):
        report = work / "result.json"
        result = run("palw-tir-generate", artifact, *options, "--out", report, should_pass=should_pass)
        return json.loads(report.read_bytes()) if should_pass else result.stderr

    tiers = ["--pin-below-bytes", 0]
    refused = generate("--prompts", prompts, "--weight-budget-bytes", 1, *tiers, should_pass=False)
    match = re.search(r"(?:floor of|require at least) (\d+)", refused)
    if not match:
        raise ValueError(refused)
    floor = int(match[1])
    # Rebuild the canonical bytes independently. Placement is absent from the specification.
    describe = ["--describe-decoder", "--new-tokens", 3, "--eos", 2]
    spec = generate(*describe)
    assert generate(*describe, "--weight-budget-bytes", floor, *tiers) == spec
    canonical = (bytes.fromhex(spec["program_blake2b512"]) + bytes.fromhex(spec["inventory_root"])
                 + struct.pack("<I", spec["inventory_leaves"]) + bytes.fromhex(spec["tokenizer_id"])
                 + struct.pack("<IBIBHHII", 3, 1, 2, spec["block"], spec["layer"], spec["node"], spec["slot"], spec["width"]))
    assert canonical.hex() == spec["canonical_hex"]
    assert hashlib.blake2b(canonical, key=spec["domain"].encode()).hexdigest() == spec["digest"]
    pinned = ["--prompts", prompts, "--new-tokens", 3, "--eos", 2, "--expect-decoder", spec["digest"]]
    resident = generate(*pinned)
    assert resident["decoder_spec"] == spec
    file_kv = generate(*pinned, "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 4 << 20)
    assert file_kv["records"] == resident["records"] and file_kv["decoder_spec"] == spec
    assert len(file_kv["file_kv"]) == len(resident["records"])
    assert all(kv["written_bytes"] and kv["verified_rows"] for kv in file_kv["file_kv"])
    saved_report = digest(work / "result.json")
    assert "KV" in generate(*pinned, "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 1, should_pass=False)
    assert digest(work / "result.json") == saved_report
    assert generate(*pinned, "--weight-budget-bytes", floor, *tiers)["decoder_spec"] == spec
    assert "specification mismatch" in generate("--prompts", prompts, "--new-tokens", 3, "--expect-decoder", spec["digest"], should_pass=False)
    assert "specification mismatch" in generate("--prompts", prompts, "--new-tokens", 2, "--eos", 2, "--expect-decoder", spec["digest"], should_pass=False)
    # Change a single weight byte, leaving program, tokenizer, header and tensor extents intact.
    with repeat.open("r+b") as f:
        f.seek(10)
        header_bytes = int.from_bytes(f.read(4), "little")
        tensor_start = ((14 + header_bytes + 63) // 64) * 64
        f.seek(tensor_start)
        byte = f.read(1)[0]
        f.seek(tensor_start)
        f.write(bytes([byte ^ 1]))
    changed = json.loads(run("palw-tir-generate", repeat, *describe).stdout)
    assert spec["program_blake2b512"] == changed["program_blake2b512"] and spec["inventory_root"] != changed["inventory_root"]
    assert "specification mismatch" in run("palw-tir-generate", repeat, *pinned, should_pass=False).stderr

    producer = work / "producer.json"
    rows = work / "producer.rows"
    record = generate(*pinned, "--readout-out", rows)
    producer.write_text(json.dumps(record))
    replay = ["--replay-inputs", prompts, "--prompts", producer, "--replay-readout", rows, "--expect-decoder", spec["digest"], "--new-tokens", 3, "--eos", 2]
    assert generate(*replay, "--weight-budget-bytes", floor, *tiers)["records"] == record["records"]
    record["records"][0]["input_ids"][0] ^= 1
    producer.write_text(json.dumps(record))
    assert "differs from fixed job" in generate(*replay, should_pass=False)
    record["records"][0]["input_ids"][0] ^= 1
    producer.write_text(json.dumps(record))
    original = rows.read_bytes()
    for damaged, error in [(bytes([original[0] ^ 1]) + original[1:], "lane 0"), (original[:-1], "position"), (original + b"x", "trailing")]:
        rows.write_bytes(damaged)
        assert error in generate(*replay, should_pass=False)
    rows.write_bytes(original)
    correct = record["records"][0]["generated"]
    for bad, index, submitted, computed in [
        ([correct[0] ^ 1, *correct[1:]], 0, correct[0] ^ 1, correct[0]),
        (correct[:-1], len(correct) - 1, "end", correct[-1]),
        ([*correct, 0], len(correct), 0, "end"),
    ]:
        record["records"][0]["generated"] = bad
        producer.write_text(json.dumps(record))
        assert f"decision {index}: submitted {submitted}, replay {computed}" in generate(*replay, should_pass=False)
    record["records"][0]["generated"] = correct
    record["readout"]["slot"] += 1
    producer.write_text(json.dumps(record))
    # Invalid coordinates must fail before any bytes are read or inference is started.
    rows.write_bytes(b"")
    assert "Readout coordinates" in generate(*replay, should_pass=False)
    rows.write_bytes(original)
    record["decoder_spec"]["tokenizer_id"] = "00" * 64
    producer.write_text(json.dumps(record))
    assert "producer report" in generate(*replay, should_pass=False)

    traced = generate(*pinned, "--readout-out", rows, "--trace-positions")
    producer.write_text(json.dumps(traced))
    pos = len(traced["records"][0]["input_ids"]) - 1
    entry = traced["records"][0]["trace_positions"][pos]
    tile = entry["readout_first_tile"]
    traced_replay = [*replay, "--trace-positions", "--open-trace-tile", f"0,{pos},{tile}"]
    verified = generate(*traced_replay, "--weight-budget-bytes", floor, *tiers)
    assert verified["records"] == traced["records"]
    from check_decoder_trace_opening import check
    proof = verified["trace_opening"]
    check(traced, proof, rows, 0, pos, 0)
    for field, replacement in [("index", tile + 1), ("siblings", ["00" * 64] + proof["siblings"]),
                               ("tile_hex", proof["tile_hex"][:-2]), ("position", pos + 1)]:
        try:
            check(traced, dict(proof, **{field: replacement}), rows, 0, pos, 0)
        except ValueError:
            pass
        else:
            raise AssertionError(f"accepted altered {field}")
    traced["records"][0]["trace_positions"][0]["root"] = "00" * 64
    producer.write_text(json.dumps(traced))
    assert "Trace mismatch at record 0, position 0: root" in generate(*traced_replay, should_pass=False)
    assert "trace mode differs" in generate(*replay, should_pass=False)
    # The local HEX64 profile takes the verifier's attempt into the numerical input.
    frame = work / "attempt-frame.json"
    adapter = {"prefix":[2], "hex_digits":list(range(16, 32)), "middle":[3], "suffix":[4]}
    frame.write_text(json.dumps(adapter))
    jobs = work / "jobs.json"
    attempts = [bytes(range(32)).hex(), "ff" * 32]
    fixed_jobs = {"records":[{"input_ids":[7], "attempt":v} for v in attempts]}
    jobs.write_text(json.dumps(fixed_jobs))
    opts = ["--attempt-frame", frame, "--new-tokens", 1]
    from check_decoder_work import worker_descriptor
    framed_spec = worker_descriptor(generate(*opts, "--describe-decoder"), artifact)
    pinned_frame = [*opts, "--expect-decoder", framed_spec["digest"], "--trace-positions"]
    products = generate(*pinned_frame, "--prompts", jobs, "--readout-out", rows)
    producer.write_text(json.dumps(products))
    from check_decoder_work import check as verify_work, check_report
    with rows.open("rb") as stream:
        verify_work(products, fixed_jobs, stream, framed_spec["digest"])
    assert check_report(producer, None, fixed_jobs, rows, framed_spec["digest"])["decoder_spec"] == framed_spec
    for field, value in (("slot", framed_spec["slot"] + 1), ("rows", float(products["readout"]["rows"]))):
        wrong = dict(products, readout=dict(products["readout"], **{field: value}))
        wrong_path = work / "mislabelled-readout.json"
        wrong_path.write_text(json.dumps(wrong))
        try:
            check_report(wrong_path, framed_spec, fixed_jobs, rows, framed_spec["digest"])
        except ValueError as error:
            assert str(error) == f"Readout metadata mismatch at {field}"
        else:
            raise AssertionError("accepted mislabelled Readout")
    damaged = bytearray(rows.read_bytes())
    damaged[-1] ^= 1
    try:
        verify_work(products, fixed_jobs, io.BytesIO(damaged), framed_spec["digest"])
    except ValueError as error:
        assert str(error) == f"Readout root mismatch at record 1, attempt {attempts[1]}"
    else:
        raise AssertionError("accepted damaged Readout")
    framed_replay = [*pinned_frame, "--prompts", producer, "--replay-readout", rows, "--replay-inputs", jobs]
    assert generate(*framed_replay)["records"] == products["records"]
    # The publication directory appears only after both the report and Readout are ready.
    published, panel = work / "published", work / "panel"
    worker = "palw-tir-generate"
    common = [artifact, *pinned_frame, "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 1 << 20]
    produce = [*common, "--prompts", jobs, "--publish-job", published]
    assert run(worker, *produce, "--deadline-ms", 0, should_pass=False).returncode == 124
    assert not published.exists()
    assert "output byte budget exceeded" in run(worker, *produce, "--output-budget-bytes", 0, should_pass=False).stderr
    assert not published.exists()
    if metal_budget is not None:
        from fcntl import LOCK_EX, flock
        # An oversized request initializes the pool but publishes nothing.
        pool = work / "gpu-pool"
        pool.mkdir()
        capacity = ["--device-pool-directory", pool, "--device-pool-bytes", metal_budget]
        refused = run(worker, *produce, *capacity, "--metal-buffer-bytes", metal_budget + 1, should_pass=False)
        assert "device pool requested" in refused.stderr and not published.exists()
        refusal = json.loads(next(line.removeprefix("decoder refusal ") for line in refused.stderr.splitlines()
                                  if line.startswith("decoder refusal ")))
        assert refusal["kind"] == "pool_capacity" and refusal["stage"] == "gpu_admission"
        assert refusal["retry_condition"] == "change_request_or_capacity" and refusal["capacity_bytes"] == metal_budget
        assert refusal["expected_decoder"] == framed_spec["digest"]
        ledger_fd = os.open(pool / "pgm1-device-pool-v1", os.O_RDONLY)
        try:
            flock(ledger_fd, LOCK_EX)
            failed = run(worker, *produce, *capacity, "--metal-buffer-bytes", metal_budget, "--deadline-ms", 100, should_pass=False)
            assert failed.returncode == 124 and not published.exists()
            for inputs in (["--prompts", prompts, "--out", work / "pool-result"],
                           ["--sequences", sequences, "--logits-out", work / "pool-logits"]):
                failed = run(worker, artifact, *inputs, *capacity, "--metal-buffer-bytes", metal_budget,
                             "--deadline-ms", 100, should_pass=False)
                assert failed.returncode == 124 and not inputs[-1].exists()
        finally:
            os.close(ledger_fd)
        observed = run(worker, *produce, *capacity, "--metal-buffer-bytes", metal_budget, "--record-resources")
        assert json.loads((published / "report.json").read_bytes())["metal"]["shared_pool_capacity_bytes"] == metal_budget
    else:
        observed = run(worker, *produce, "--record-resources")
    from check_decoder_candidate import published_storage
    from check_decoder_soak import check_storage

    def storage_samples(result, role, directory):
        samples = [json.loads(line.removeprefix("decoder resources ")) for line in result.stderr.splitlines()
                   if line.startswith("decoder resources ")]
        check_storage(role, samples, published_storage(directory, None))
        return samples

    samples = storage_samples(observed, "producer", published)
    count = len(fixed_jobs["records"])
    assert [s["completed_records"] for s in samples] == list(range(count + 1))
    assert all(s["role"] == "producer" and s["total_records"] == count and s["process_memory"]["resident_bytes"] > 0 for s in samples)
    assert published.stat().st_mode & 0o077 == 0
    verified = check_report(published / "report.json", None, fixed_jobs, published / "readout.i32le", framed_spec["digest"])
    assert verified["decoder_spec"] == framed_spec
    sealed = json.loads((published / "report.json").read_bytes())
    assert sealed["records"] == products["records"] and (published / "readout.i32le").read_bytes() == rows.read_bytes()
    assert all(stat["verified_rows"] and stat["written_bytes"] for stat in sealed["file_kv"])
    # A completed generation owns the charge after the producer exits. Deleting a test
    # generation releases its capacity for the next process, including a retry of the same job.
    pool = work / "retained-pool"
    pool.mkdir()
    payload = sum(p.stat().st_size for p in published.iterdir())
    hold = work / "retained-output"
    retry = work / "retained-retry"
    options = [*common, "--prompts", jobs, "--retained-pool-directory", pool, "--retained-pool-bytes", payload + 512]
    invalid = list(options)
    invalid[invalid.index("--retained-pool-directory") + 1] = jobs
    refused = run(worker, *invalid, "--publish-job", hold, "--progress-every", 1, should_pass=False)
    assert "publication filesystem" in refused.stderr and "decoder progress" not in refused.stderr and not hold.exists()
    run(worker, *options, "--publish-job", hold)
    marker = hold / ".palw-retained-quota-v1"
    charged = sum((hold / name).stat().st_size for name in ("report.json", "readout.i32le"))
    assert marker.read_bytes() == charged.to_bytes(8, "little")
    assert marker.stat().st_nlink == 2
    failed = run(worker, *options, "--publish-job", retry, should_pass=False)
    assert "retained output reservation" in failed.stderr and not retry.exists()
    shutil.rmtree(hold)
    run(worker, *options, "--publish-job", retry)
    assert json.loads((retry / "report.json").read_bytes())["records"] == products["records"]
    run(worker, *produce, should_pass=False)
    race = work / "concurrent"
    race_args = [binaries / worker, *map(str, [*common, "--prompts", jobs, "--publish-job", race])]
    workers = [subprocess.Popen(race_args, env=dict(os.environ, RAYON_NUM_THREADS="2"),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for _ in range(2)]
    assert sorted(p.wait(timeout=30) for p in workers) == [0, 1]
    assert json.loads((race / "report.json").read_bytes())["records"] == products["records"]
    assert (race / "readout.i32le").read_bytes() == rows.read_bytes()
    replay_job = [*common, "--prompts", published / "report.json", "--replay-inputs", jobs,
                  "--replay-readout", published / "readout.i32le", "--publish-job", panel]
    # The final EOF is part of replay verification. Hold the writer open after sending
    # all correct rows, then interrupt the worker while it waits to rule out trailing data.
    import signal
    held = list(replay_job)
    held[held.index("--replay-readout") + 1] = "/dev/stdin"
    with subprocess.Popen([binaries / worker, *map(str, held)], env=dict(os.environ, RAYON_NUM_THREADS="2"),
                          stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as child:
        try:
            child.stdin.write(rows.read_bytes())
            child.stdin.flush()
            completed = 0
            for line in child.stderr:
                if b" prompt ids -> " in line:
                    completed += 1
                    if completed == len(sealed["records"]):
                        break
            assert completed == len(sealed["records"])
            child.send_signal(signal.SIGINT)
            assert child.wait(timeout=3) == 130 and not panel.exists()
        finally:
            if child.poll() is None:
                child.kill()
    for role in (produce, replay_job):
        # A one-byte budget cannot hold even the mandatory root strings. Use an unused destination
        # for the producer so an existing sealed directory cannot account for the refusal.
        args = list(role)
        args[args.index("--publish-job") + 1] = work / "under-output-budget"
        failed = run(worker, *args, "--output-budget-bytes", 1, "--progress-every", 1, should_pass=False)
        assert "budget exceeded before execution" in failed.stderr and "decoder progress" not in failed.stderr
        assert not (work / "under-output-budget").exists()
    # A late mismatch must discard any already streamed records.
    wrong = deepcopy(sealed)
    wrong["records"][-1]["work"]["ticket"] = "00" * 32
    wrong_path = work / "late-ticket.json"
    wrong_path.write_text(json.dumps(wrong))
    invalid = list(replay_job)
    invalid[invalid.index("--prompts") + 1] = wrong_path
    failed = run(worker, *invalid, should_pass=False)
    assert "ticket mismatch at record 1" in failed.stderr and not panel.exists()
    # Exhaust the combined budget just as a producer appends its records; Readout already uses part of it.
    record_bytes = len(json.dumps({"records": sealed["records"]}, separators=(",", ":")).encode()) - 2
    limit = record_bytes + rows.stat().st_size - 1
    partial = work / "partial-stream"
    failed = run(worker, *common, "--prompts", jobs, "--publish-job", partial, "--output-budget-bytes", limit, should_pass=False)
    assert "job output byte budget exceeded" in failed.stderr and "before execution" not in failed.stderr and not partial.exists()
    assert not list(work.glob(".palw-job-*"))
    assert not panel.exists()
    # Sequential records reuse a scratch quota sized for the largest file.
    scratch = work / "scratch-pool"
    scratch.mkdir()
    largest = max(kv["file_bytes"] for kv in sealed["file_kv"])
    small = run(worker, *replay_job, "--scratch-pool-directory", scratch, "--scratch-pool-bytes", largest - 1, should_pass=False)
    assert "scratch pool requested" in small.stderr and not panel.exists()
    scratch = work / "scratch-exact"
    scratch.mkdir()
    replayed = run(worker, *replay_job, "--scratch-pool-directory", scratch, "--scratch-pool-bytes", largest, "--record-resources")
    panel_samples = storage_samples(replayed, "panel", panel)
    assert [s["completed_records"] for s in panel_samples] == list(range(count + 1))
    assert json.loads((panel / "report.json").read_bytes())["scratch_pool_capacity_bytes"] == largest
    assert sorted(p.name for p in panel.iterdir()) == ["report.json"]
    assert json.loads((panel / "report.json").read_bytes())["records"] == products["records"]
    # Mapped weights stay charged across records; file-KV host payload is returned between them.
    peak_host = artifact.stat().st_size + max(kv["host_payload_bytes"] for kv in sealed["file_kv"])
    for limit in (peak_host - 1, peak_host):
        host_pool = work / f"host-pool-{limit}"
        host_pool.mkdir()
        dest = work / f"host-job-{limit}"
        host_args = [*common, "--prompts", jobs, "--publish-job", dest, "--host-pool-directory", host_pool,
                     "--host-pool-bytes", limit]
        result = run(worker, *host_args, should_pass=limit == peak_host)
        if limit == peak_host:
            report = json.loads((dest / "report.json").read_bytes())
            assert report["host_placement"] == dict(pool_capacity_bytes=limit, worker_peak_reserved_bytes=limit,
                                                    worker_remaining_reserved_bytes=0, priority="New", reserved_bands_bytes=[0, 0, 0])
            assert report["records"] == products["records"]
        else:
            assert "tir-decoder-kv" in result.stderr and not dest.exists()
            event = json.loads(next(line.removeprefix("decoder refusal ") for line in result.stderr.splitlines()
                                    if line.startswith("decoder refusal ")))
            assert event["pool"] == "host" and event["stage"] == "tir-decoder-kv"
            assert event["worker_other_reserved_bytes"] == artifact.stat().st_size
            assert event["requested_bytes"] == event["available_bytes"] + 1
            assert event["priority_limit_bytes"] == limit and event["retry_condition"] == "change_request_or_capacity"
    # A trusted supervisor fixes priority bands in the shared QF1 ledger before dispatch.
    parent = work / "protected-host"
    ledger = parent / "pgm1-host-pool-v1"
    ledger.mkdir(mode=0o700, parents=True)
    bands = [0, peak_host, 1]
    (ledger / "capacity").write_bytes(struct.pack("<Q8sQQQ", peak_host + 1, b"PGM1RES1", *bands))
    target = work / "protected-replay"
    args = [*replay_job[:-1], target, "--host-pool-directory", parent, "--host-pool-bytes", peak_host + 1]
    assert "priority New" in run(worker, *args, should_pass=False).stderr and not target.exists()
    run(worker, *args, "--host-pool-priority", "panel")
    report = json.loads((target / "report.json").read_bytes())
    assert report["host_placement"]["priority"] == "Panel" and report["host_placement"]["reserved_bands_bytes"] == bands
    assert report["records"] == products["records"]
    for host, disk in [(0, 1 << 20), (1 << 20, 0)]:
        output = work / f"undersized-{host}"
        failed = run(worker, artifact, *pinned_frame, "--prompts", jobs, "--publish-job", output,
                     "--kv-host-bytes", host, "--kv-disk-bytes", disk, should_pass=False)
        assert "KV host payload bytes" in failed.stderr and not output.exists()
    assert not list(work.glob(".palw-job-*"))
    first, second = products["records"]
    assert first["input_ids"] != second["input_ids"] and first["work"]["ticket"] != second["work"]["ticket"]
    target = "00" + max(first["work"]["ticket"], second["work"]["ticket"])
    scored, scored_panel = work / "target-producer", work / "target-panel"
    run(worker, *common, "--prompts", jobs, "--publish-job", scored, "--fixed-target", target)
    report = json.loads((scored / "report.json").read_bytes())
    with (scored / "readout.i32le").open("rb") as stream:
        verify_work(report, fixed_jobs, stream, framed_spec["digest"], target)
    assert sorted(rec["work"]["ticket_meets_target"] for rec in report["records"]) == [False, True]
    export_args = [sys.executable, "-B", Path(__file__).with_name("check_decoder_work.py"), scored / "report.json",
                   jobs, scored / "readout.i32le", framed_spec["digest"], "--target-candidates"]
    result = json.loads(subprocess.check_output([*export_args, "--fixed-target", target]))
    candidates = [{"source_record": i, "attempt": rec["attempt"], "work": rec["work"]}
                  for i, rec in enumerate(report["records"]) if rec["work"]["ticket"] < target[2:]]
    assert len(candidates) == 1 and result == {"decoder": framed_spec["digest"], "fixed_target": target,
                                               "checked_records": 2, "candidate_count": 1, "candidates": candidates}
    short = work / "truncated-target-readout"
    short.write_bytes((scored / "readout.i32le").read_bytes()[:-1])
    truncated = [short if v == scored / "readout.i32le" else v for v in export_args]
    malformed_jobs = work / "trailing-jobs"
    malformed_jobs.write_bytes(jobs.read_bytes() + b"!")
    malformed = [malformed_jobs if v == jobs else v for v in export_args]
    for args in (export_args, [*truncated, "--fixed-target", target], [*malformed, "--fixed-target", target]):
        failure = subprocess.run(args, capture_output=True)
        assert failure.returncode == 1 and failure.stdout == b""
    for value, hits in ((0, 0), (1 << 256, 2)):
        boundary = value.to_bytes(33, "big").hex()
        output = work / f"boundary-{hits}"
        run(worker, *common, "--prompts", jobs, "--publish-job", output, "--fixed-target", boundary)
        args = [output / v.name if isinstance(v, Path) and v.parent == scored else v for v in export_args]
        command = [*args, "--fixed-target", boundary]
        exported = subprocess.check_output(command)
        assert subprocess.check_output([*command, "--output-budget-bytes", str(len(exported))]) == exported
        short_budget = subprocess.run([*command, "--output-budget-bytes", str(len(exported) - 1)], capture_output=True)
        assert short_budget.returncode == 1 and short_budget.stdout == b""
        assert f"candidate export needs {len(exported)} bytes".encode() in short_budget.stderr
        checked = json.loads(exported)
        assert checked["checked_records"] == 2 and checked["candidate_count"] == len(checked["candidates"]) == hits
        assert [c["source_record"] for c in checked["candidates"]] == list(range(hits))
    target_replay = [*common, "--prompts", scored / "report.json", "--replay-inputs", jobs,
                     "--replay-readout", scored / "readout.i32le", "--publish-job", scored_panel]
    for wrong in [[], ["--fixed-target", "01" + "00" * 32]]:
        assert "fixed target differs" in run(worker, *target_replay, *wrong, should_pass=False).stderr
        assert not scored_panel.exists()
    run(worker, *target_replay, "--fixed-target", target)
    assert json.loads((scored_panel / "report.json").read_bytes())["records"] == report["records"]
    from stage_decoder_replay import stage
    assignment = work / "assigned"
    expected = report["records"][1]
    source = (scored / "report.json", jobs, scored / "readout.i32le")
    pins = (framed_spec["digest"], expected["attempt"], expected["work"]["ticket"])
    for wrong in [(*pins[:2], first["work"]["ticket"], target), (*pins, None)]:
        try:
            stage(*source, *wrong[:3], assignment, wrong[3])
        except ValueError:
            assert not assignment.exists()
        else:
            raise AssertionError("staged an assignment with incorrect Ticket or target")
    for record in report["records"]:
        candidate = work / "winner-assignment"
        candidate_pins = (framed_spec["digest"], record["attempt"], record["work"]["ticket"])
        if record["work"]["ticket_meets_target"]:
            assert stage(*source, *candidate_pins, candidate, target, require_winner=True)["attempt"] == record["attempt"]
        else:
            refused = work / "nonwinning-assignment"
            try:
                stage(*source, *candidate_pins, refused, target, require_winner=True)
            except ValueError as error:
                assert "does not meet fixed target" in str(error) and not refused.exists()
            else:
                raise AssertionError("staged assigned Ticket equal to the fixed target")
    selection = stage(*source, *pins, assignment, target)
    assert selection["source_record"] == 1 and selection["replay_record"] == 0
    bundle_bytes = sum(path.stat().st_size for path in assignment.iterdir())
    limited = work / "assigned-budget"
    try:
        stage(*source, *pins, limited, target, bundle_bytes - 1)
    except ValueError as error:
        assert str(bundle_bytes) in str(error) and not limited.exists()
    else:
        raise AssertionError("staged replay above the output budget")
    assert stage(*source, *pins, limited, target, bundle_bytes) == selection
    assert all(path.read_bytes() == (limited / path.name).read_bytes() for path in assignment.iterdir())
    # The previous job's length determines the byte offset. Its contents are outside
    # this assignment, so changing its length and corresponding bytes preserves the selection.
    resized = deepcopy(report)
    prior = resized["records"][0]["generated"]
    length = 1 if len(prior) > 1 else 2
    resized["records"][0]["generated"] = [prior[0]] * length
    resized["readout"]["rows"] += length - len(prior)
    resized_report, resized_rows = work / "resized-report.json", work / "resized-rows"
    resized_report.write_text(json.dumps(resized))
    stride = report["decoder_spec"]["width"] * 4
    data = source[2].read_bytes()
    resized_rows.write_bytes(data[:stride] * length + data[len(prior) * stride:])
    resized_assignment = work / "assigned-resized"
    assert stage(resized_report, jobs, resized_rows, *pins, resized_assignment, target) == selection
    assert (resized_assignment / "readout.i32le").read_bytes() == (assignment / "readout.i32le").read_bytes()
    selected_panel = work / "assigned-panel"
    run(worker, *common, "--prompts", assignment / "report.json", "--replay-inputs", assignment / "jobs.json",
        "--replay-readout", assignment / "readout.i32le", "--fixed-target", target, "--publish-job", selected_panel)
    assert json.loads((selected_panel / "report.json").read_bytes())["records"] == [expected]
    check_indexed_input(binaries, work, common, jobs, products["records"])
    check_batch_restart(binaries, work, common, jobs, producer, products["records"], rows, run)
    single = work / "single.json"
    single.write_text(json.dumps({"records": fixed_jobs["records"][:1]}))
    origin = [*common, "--prompts", single]
    save = work / "checkpoint"
    dest = work / "resumed"
    assert "budget" in run(worker, *origin, "--publish-job", dest, "--save-prefill", save,
                           "--prefill-position", 3, "--checkpoint-budget-bytes", 1, should_pass=False).stderr
    assert not save.exists() and not dest.exists()
    crash_file = work / "before-kill"
    crash_dest = work / "after-kill"
    argv = [binaries / worker, *map(str, [*origin, "--publish-job", crash_dest,
                                         "--save-prefill", crash_file, "--prefill-position", 2])]
    with subprocess.Popen(argv, env=dict(os.environ, RAYON_NUM_THREADS="2"),
                          stderr=subprocess.PIPE, text=True) as child:
        for line in child.stderr:
            if "saved decoder prefill positions=2" in line:
                child.kill()
                break
        assert child.wait(timeout=30) == -9
    abandoned = list(work.glob(".palw-job-*/owner-v1"))
    assert len(abandoned) == 1 and not crash_dest.exists()
    run(worker, *origin, "--publish-job", crash_dest, "--resume-prefill", crash_file)
    assert not abandoned[0].parent.exists()
    assert json.loads((crash_dest / "report.json").read_bytes())["records"] == [first]
    original = work / "original"
    run(worker, *origin, "--publish-job", original, "--save-prefill", save, "--prefill-position", 3)
    prefill_bytes = save.stat().st_size
    short = work / "prefill-short"
    refused = run(worker, *origin, "--save-prefill", short, "--prefill-position", 3, "--checkpoint-budget-bytes",
                  prefill_bytes - 1, "--progress-every", 1, "--publish-job", dest, should_pass=False)
    assert f"before record execution: need {prefill_bytes} bytes" in refused.stderr and "decoder progress" not in refused.stderr
    assert not short.exists() and not dest.exists()
    resumed = run(worker, *origin, "--publish-job", dest, "--resume-prefill", save)
    assert "resumed decoder prefill positions=3" in resumed.stderr
    assert json.loads((dest / "report.json").read_bytes())["records"] == [first]
    assert (dest / "readout.i32le").read_bytes() == (original / "readout.i32le").read_bytes()
    # Restore the last decision at LIMIT and at EOS. Replaying a saved Panel prefix
    # must still compare the submitted rows, even if there are no steps left.
    for stop, extra in [("LIMIT", []), ("EOS", ["--eos", first["generated"][0]])]:
        snapshot_opts = ["--attempt-frame", frame, "--new-tokens", 1 if stop == "LIMIT" else 3, *extra]
        key = generate(*snapshot_opts, "--describe-decoder")["digest"]
        snapshot_opts += ["--expect-decoder", key, "--trace-positions", "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 1 << 20]
        checkpoint = work / f"decode-{stop}"
        generated = work / f"output-{stop}"
        restored = work / f"restored-{stop}"
        origin_args = [artifact, *snapshot_opts, "--prompts", single]
        run(worker, *origin_args, "--save-decode", checkpoint, "--decode-decision", 1, "--publish-job", generated)
        size = checkpoint.stat().st_size
        bounded = work / f"decode-{stop}-bounded"
        bounded_job = work / f"output-{stop}-bounded"
        save_args = [*origin_args, "--save-decode", bounded, "--decode-decision", 1, "--publish-job", bounded_job]
        refused = run(worker, *save_args, "--checkpoint-budget-bytes", size - 1, "--progress-every", 1, should_pass=False)
        assert f"before record execution: need {size} bytes" in refused.stderr and "decoder progress" not in refused.stderr
        assert not bounded.exists() and not bounded_job.exists()
        run(worker, *save_args, "--checkpoint-budget-bytes", size)
        assert bounded.read_bytes() == checkpoint.read_bytes()
        run(worker, *origin_args, "--resume-decode", checkpoint, "--publish-job", restored)
        report = json.loads((generated / "report.json").read_bytes())
        assert report["records"][0]["work"]["stop"] == stop
        restart_report = json.loads((restored / "report.json").read_bytes())
        assert restart_report["records"] == report["records"]
        inputs = len(report["records"][0]["input_ids"])
        assert report["position_counts"] == dict(executed_prefill=inputs, executed_decode=0, restored=0)
        assert restart_report["position_counts"] == dict(executed_prefill=0, executed_decode=0, restored=inputs)
        assert (restored / "readout.i32le").read_bytes() == (generated / "readout.i32le").read_bytes()
        if stop == "EOS":
            unused = work / "after-eos.snapshot"
            early = work / "early-eos"
            run(worker, *origin_args, "--save-decode", unused, "--decode-decision", 2, "--checkpoint-budget-bytes", 1,
                "--publish-job", early)
            assert not unused.exists() and json.loads((early / "report.json").read_bytes())["records"] == report["records"]
        panel_checkpoint = work / f"replay-{stop}.ckpt"
        panel_args = [artifact, *snapshot_opts, "--prompts", generated / "report.json", "--replay-inputs", single]
        replay_rows = generated / "readout.i32le"
        run(worker, *panel_args, "--replay-readout", replay_rows, "--save-decode", panel_checkpoint,
            "--decode-decision", 1, "--publish-job", work / f"replay-{stop}")
        wrong = deepcopy(report)
        wrong["records"][0]["generated"][0] ^= 1
        wrong_file = work / f"wrong-{stop}.json"
        wrong_file.write_text(json.dumps(wrong))
        bad_args = [artifact, *snapshot_opts, "--prompts", wrong_file, "--replay-inputs", single, "--replay-readout", replay_rows]
        rejected_ckpt = work / f"invalid-{stop}.ckpt"
        for flags in [["--save-decode", rejected_ckpt, "--decode-decision", 1], ["--resume-decode", panel_checkpoint]]:
            bad_dest = work / f"invalid-{stop}"
            error = run(worker, *bad_args, *flags, "--publish-job", bad_dest, should_pass=False)
            assert "generated token mismatch at record 0, decision 0" in error.stderr
            assert not bad_dest.exists() and not rejected_ckpt.exists()
        damaged = work / f"changed-{stop}.rows"
        data = replay_rows.read_bytes()
        damaged.write_bytes(bytes([data[0] ^ 1]) + data[1:])
        rejected = work / f"rejected-{stop}"
        assert "Readout mismatch" in run(worker, *panel_args, "--replay-readout", damaged,
                                        "--resume-decode", panel_checkpoint, "--publish-job", rejected, should_pass=False).stderr
        assert not rejected.exists()
    # A restarted worker may write a later checkpoint without repeating the prefix.
    profile = ["--attempt-frame", frame, "--new-tokens", 3]
    profile_key = generate(*profile, "--describe-decoder")["digest"]
    chain = [artifact, *profile, "--expect-decoder", profile_key, "--trace-positions",
             "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 1 << 20, "--prompts", single]
    prefix_args = []
    baseline = None
    for tag, save_flags, resume_flag in [("prefix", ["--save-prefill", "--prefill-position", 3], "--resume-prefill"),
                                          ("one", ["--save-decode", "--decode-decision", 1], "--resume-decode"),
                                          ("two", ["--save-decode", "--decode-decision", 2], "--resume-decode")]:
        snapshot, output = work / f"{tag}.snapshot", work / f"{tag}-output"
        run(worker, *chain, *prefix_args, save_flags[0], snapshot, *save_flags[1:], "--publish-job", output)
        record = json.loads((output / "report.json").read_bytes())["records"]
        if baseline is None:
            baseline = (record, (output / "readout.i32le").read_bytes())
        assert (record, (output / "readout.i32le").read_bytes()) == baseline
        prefix_args = [resume_flag, snapshot]
    last_output = work / "chained-output"
    run(worker, *chain, *prefix_args, "--publish-job", last_output)
    assert (json.loads((last_output / "report.json").read_bytes())["records"],
            (last_output / "readout.i32le").read_bytes()) == baseline
    assert "must follow" in run(worker, *chain, *prefix_args, "--save-decode", work / "earlier.snapshot",
                                "--decode-decision", 1, "--publish-job", work / "earlier", should_pass=False).stderr
    bad = work / "invalid-resume"
    replay = [*common, "--prompts", original / "report.json", "--replay-readout", original / "readout.i32le",
              "--replay-inputs", single, "--publish-job", bad, "--resume-prefill", save]
    assert "another job or role" in run(worker, *replay, should_pass=False).stderr
    data = save.read_bytes()
    for damaged in [data[:-1], data + b"!", data[:-33] + bytes([data[-33] ^ 1]) + data[-32:]]:
        save.write_bytes(damaged)
        run(worker, *origin, "--publish-job", bad, "--resume-prefill", save, should_pass=False)
        assert not bad.exists()
    save.write_bytes(data)
    single.write_text(json.dumps({"records": fixed_jobs["records"][1:]}))
    assert "another job or role" in run(worker, *origin, "--publish-job", bad, "--resume-prefill", save, should_pass=False).stderr
    if ticket_tiles:
        from export_ticket_tile import export
        cmd = [sys.executable, "-B", Path(__file__).with_name("check_decoder_candidate.py"), binaries / worker,
               artifact, tokenizer, frame, jobs, framed_spec["digest"], "--court-checker", binaries / "palw-check-ticket-tile",
               "--limit", "1", "--panel-weight-bytes", str(1 << 20), "--kv-host-bytes", str(1 << 20),
               "--kv-disk-bytes", str(4 << 20), "--readout-sample", "1,0,0", "--record-resources"]
        for pool, capacity in (("retained", 1 << 20), ("host", 8 << 20), ("scratch", 8 << 20)):
            directory = work / f"candidate-{pool}-pool"
            directory.mkdir()
            cmd += [f"--{pool}-pool-directory", directory, f"--{pool}-pool-bytes", str(capacity)]
        bundle = work / "candidate-review"
        court_directory = work / "candidate-court"
        if model.name == "mixtral":
            cmd += ["--review-directory", str(bundle)]
            court_directory = bundle / "court"
        else:
            cmd += ["--court-directory", str(court_directory)]
        trial = json.loads(subprocess.check_output(cmd, env=dict(os.environ, RAYON_NUM_THREADS="2"), stderr=subprocess.PIPE))
        assert all(u["logical_bytes"] == u["retained_charge_bytes"] for u in trial["published_storage"].values())
        fresh = dict(executed_prefill=sum(len(row["input_ids"]) for row in products["records"]), executed_decode=0, restored=0)
        assert trial["position_counts"] == {"producer": fresh, "panel": fresh}
        sample = trial["sampled_readout"]
        assert (sample["record"], sample["decision"], sample["wrong_ticket_exit"], sample["other_job_exit"]) == (1, 0, 1, 1)
        from decoder_review_material import recheck_court, recheck_trial_reports
        if model.name == "mixtral":
            from check_decoder_candidate import published_storage
            for role in ("producer", "panel"):
                assert published_storage(bundle / role, None) == trial["published_storage"][role]
            checked = recheck_trial_reports(trial, bundle, fixed_jobs, None)
            assert checked["records_per_role"] == 2 and checked["records_sha256"] == trial["records_sha256"]
            panel_report = bundle / "panel" / "report.json"
            original_report = panel_report.read_bytes()
            damaged = json.loads(original_report)
            damaged["records"][1]["work"]["ticket"] = "00" * 32
            panel_report.write_text(json.dumps(damaged))
            try:
                recheck_trial_reports(trial, bundle, fixed_jobs, None)
            except ValueError as error:
                assert "work ticket mismatch at record 1" in str(error)
            else:
                raise AssertionError("accepted a changed Panel ticket in the retained bundle")
            finally:
                panel_report.write_bytes(original_report)
        checker = binaries / "palw-check-ticket-tile"
        rechecked = recheck_court(trial, court_directory, checker)
        assert rechecked["end_checks"] == 2 and rechecked["sampled_ticket"] == second["work"]["ticket"]
        # Swapping two genuine End openings must also fail when the supplied file hashes are updated.
        swapped = deepcopy(trial)
        first_end = court_directory / "end-0.bin"
        first_end.write_bytes((court_directory / "end-1.bin").read_bytes())
        swapped["terminal_checks"][0].update(opening_bytes=first_end.stat().st_size, opening_sha256=digest(first_end))
        try:
            recheck_court(swapped, court_directory, checker)
        except subprocess.CalledProcessError as error:
            assert error.returncode == 1
        else:
            raise AssertionError("accepted another claim's Court opening")
        check_greedy_fixture(binaries, work, artifact, products, generate, framed_replay, run)
        check_history_fixture(binaries, work, artifact, products, generate, framed_replay, run)
        check_trace_localization(binaries, work, artifact, generate, framed_replay)
        if model.name == "mixtral":
            check_expert_fixture(binaries, work, artifact, products, generate, framed_replay, run)
        for stage in ["projection", "activation", "layer"]:
            check_vector_fixture(binaries, work, artifact, products, generate, framed_replay, run, stage)
        path = work / "ticket-tile.bin"
        positions = second["trace_positions"]
        for position, index in [(0, 0), (len(positions)-1, positions[-1]["readout_first_tile"])]:
            opened = generate(*framed_replay, "--open-trace-tile", f"1,{position},{index}")
            witness = export(opened)
            path.write_bytes(witness)
            args = [path, framed_spec["digest"], attempts[1], second["work"]["ticket"], position, index]
            checker = "palw-check-ticket-tile"
            assert run(checker, *args).stdout.strip() == opened["trace_opening"]["tile_hex"]
            for arg, replacement in [(1, "00"*64), (2, attempts[0]), (3, first["work"]["ticket"]),
                                     (4, position+1), (5, index+1)]:
                changed = args.copy()
                changed[arg] = replacement
                run(checker, *changed, should_pass=False)
            for offset in [8, 20, 300, 367, len(witness)-1]:
                corrupt = bytearray(witness)
                corrupt[offset] ^= 1
                path.write_bytes(corrupt)
                run(checker, *args, should_pass=False)
            for invalid in [witness[:-1], witness + bytes(64), bytes(8192)]:
                path.write_bytes(invalid)
                run(checker, *args, should_pass=False)
        from export_ticket_tile import export_readout
        row_file = work / "readout-opening.bin"
        pos = opened["trace_opening"]["position"]
        raw = rows.read_bytes()
        for report, values, expected_exit in [(opened, raw, 0), (reseal_changed_tile(opened), raw, 2),
                                               (*reseal_changed_readout(opened, raw), 2)]:
            path.write_bytes(export(report))
            row_bytes = export_readout(report, io.BytesIO(values))
            row_file.write_bytes(row_bytes)
            cmd = ["check-readout", path, row_file, framed_spec["digest"], attempts[1],
                   report["records"][1]["work"]["ticket"], pos, 0]
            assert run(checker, *cmd, should_pass=expected_exit == 0).returncode == expected_exit
            from localize_decoder_trace import locate_readout, save_readout_dispute
            evidence = work / "readout-dispute.zip"
            pinned = report["records"][1]["work"]["ticket"]
            selected = dict(status="different-tile", coordinate=f"1,{pos},{report['trace_opening']['index']}")
            stream_file = work / "claim-readout.i32le"
            stream_file.write_bytes(values)
            if report is opened or values != raw:
                lengths = [len(r["generated"]) for r in report["records"]]
                without = {k: v for k, v in report.items() if k != "trace_opening"}
                result, source = locate_readout(without, opened, 1, (stream_file, rows), (lengths, lengths), framed_spec["digest"])
                if values == raw:
                    assert result["status"] == "matching-readout" and source is None
                else:
                    assert result["status"] == "different-readout" and result["coordinate"] == selected["coordinate"]
                    assert source["trace_opening"] == opened["trace_opening"] and source["records"][1]["work"]["ticket"] == pinned
                    selected = result
                    solo = dict(opened, records=[opened["records"][1]], trace_opening=dict(opened["trace_opening"], record=0))
                    local_file, solo_file, solo_rows = (work / name for name in ("batch-claim.json", "solo-panel.json", "solo-rows"))
                    local_file.write_text(json.dumps(without))
                    solo_file.write_text(json.dumps(solo))
                    solo_rows.write_bytes(raw[lengths[0] * framed_spec["width"] * 4:])
                    portable = work / "solo-panel.zip"
                    cmd = [sys.executable, "-B", Path(__file__).with_name("localize_decoder_trace.py"),
                           local_file, solo_file, binaries / checker, framed_spec["digest"], attempts[1], pinned,
                           opened["records"][1]["work"]["ticket"], "--record", "1", "--assigned-panel",
                           "--claim-readout", stream_file, "--panel-readout", solo_rows, "--evidence", portable]
                    localized = json.loads(subprocess.check_output(cmd))
                    assert localized["coordinate"] == result["coordinate"] and localized["panel_record"] == 0 and "court_result" in localized
                    portable.unlink()
            try:
                save_readout_dispute(report, selected, stream_file, binaries / checker, framed_spec["digest"],
                                     attempts[1], pinned, evidence, work)
            except ValueError as error:
                assert expected_exit == 0 and "contradiction unconfirmed" in str(error) and not evidence.exists()
            else:
                verify = Path(__file__).with_name("check_decoder_decision_dispute.py")
                args = [sys.executable, "-B", verify, "verify", evidence, binaries / checker, framed_spec["digest"], attempts[1]]
                assert expected_exit == 2 and subprocess.run([*args, pinned], capture_output=True).returncode == 2
                assert subprocess.run([*args, "00" * 32], capture_output=True).returncode == 1
                evidence.unlink()
            row_file.write_bytes(row_bytes[:-1])
            assert run(checker, *cmd, should_pass=False).returncode == 1
        from export_ticket_tile import export_position_token
        position = 0
        token = second["input_ids"][position]
        opened = generate(*framed_replay, "--open-trace-tile", "1,0,0")
        source_path, token_path = work / "source.bin", work / "token.bin"
        frame_bytes = work / "frame.bin"
        frame_bytes.write_bytes(bytes.fromhex(framed_spec["canonical_hex"]))
        run(checker, "prepare-pre", artifact, 1, "none", frame_bytes, position, token, 0, source_path)
        token_path.write_bytes(export_position_token(opened))
        cmd = ["check-pre", path, source_path, token_path, framed_spec["digest"], attempts[1]]
        path.write_bytes(export(opened))
        assert run(checker, *cmd, second["work"]["ticket"], position, token, 0).stdout.strip() == "pre-carry matches"
        run(checker, *cmd, second["work"]["ticket"], position, token+1, 0, should_pass=False)
        altered = reseal_changed_tile(opened)
        path.write_bytes(export(altered))
        changed_ticket = altered["records"][1]["work"]["ticket"]
        assert run(checker, path, framed_spec["digest"], attempts[1], changed_ticket, position, 0).stdout.strip() == altered["trace_opening"]["tile_hex"]
        mismatch = run(checker, *cmd, changed_ticket, position, token, 0, should_pass=False)
        assert mismatch.returncode == 2 and "authenticated numerical mismatch" in mismatch.stderr
        raw_source = source_path.read_bytes()
        source_path.write_bytes(raw_source[:-1] + bytes([raw_source[-1] ^ 1]))
        bad_source = run(checker, *cmd, changed_ticket, position, token, 0, should_pass=False)
        assert bad_source.returncode == 1
        source_path.write_bytes(raw_source[:-1])
        assert "truncated" in run(checker, *cmd, changed_ticket, position, token, 0, should_pass=False).stderr
    jobs.write_text(json.dumps({"records":list(reversed(fixed_jobs["records"]))}))
    assert "attempt or job differs" in generate(*framed_replay, should_pass=False)
    jobs.write_text(json.dumps(fixed_jobs))
    def rejected(report, batch, raw):
        try:
            verify_work(report, batch, io.BytesIO(raw), framed_spec["digest"])
        except ValueError:
            return
        raise AssertionError("accepted altered framed work")

    raw = rows.read_bytes()
    # Values equal under Python coercion must still have the representation used by the Rust replay.
    for field in ("position", "tiles", "root", "readout_first_tile"):
        altered = deepcopy(products)
        entry = altered["records"][0]["trace_positions"][0]
        if field == "position":
            entry[field] = False
        elif field == "tiles":
            entry[field] = float(entry[field])
        elif field == "root":
            entry[field] = entry[field].upper()
        else:
            entry[field] = None
        rejected(altered, fixed_jobs, raw)
        producer.write_text(json.dumps(altered))
        assert "Trace mismatch" in generate(*framed_replay, should_pass=False)
    altered = deepcopy(products)
    rec = altered["records"][0]
    rec["work"]["counts"][1] = True  # The actual answer length in this fixture is one.
    rejected(altered, fixed_jobs, raw)
    producer.write_text(json.dumps(altered))
    assert "Answer count mismatch" in generate(*framed_replay, should_pass=False)
    for field in ("input_ids", "job_input_ids"):
        altered = deepcopy(products)
        ids = altered["records"][0][field]
        ids[0] = float(ids[0])
        rejected(altered, fixed_jobs, raw)
    for index in range(4):
        altered = deepcopy(products)
        altered["records"][0]["work"]["roots"][index] = "00" * 64
        rejected(altered, fixed_jobs, raw)
    altered = deepcopy(products)
    altered["records"][0]["work"]["stop"] = "EOS"
    rejected(altered, fixed_jobs, raw)
    rejected(products, fixed_jobs, bytes([raw[0] ^ 1]) + raw[1:])
    rejected(products, {"records":list(reversed(fixed_jobs["records"]))}, raw)
    rejected(dict(products, records=[first, first]), {"records":[fixed_jobs["records"][0]] * 2}, raw)
    rejected(dict(products, records=[]), {"records":[]}, b"")
    for index, tree in enumerate(["Input", "Answer", "Readout", "Trace"]):
        for field, label in [("roots", "root"), ("counts", "count")]:
            altered = deepcopy(products)
            altered["records"][0]["work"][field][index] = None
            producer.write_text(json.dumps(altered))
            assert f"{tree} {label} mismatch at record 0" in generate(*framed_replay, should_pass=False)
    first["work"]["ticket"] = "00" * 32
    producer.write_text(json.dumps(products))
    assert "ticket mismatch at record 0" in generate(*framed_replay, should_pass=False)
    eos = first["generated"][0]
    eos_spec = generate(*opts, "--eos", eos, "--describe-decoder")
    stopped = generate(*opts, "--eos", eos, "--expect-decoder", eos_spec["digest"], "--trace-positions",
                       "--prompts", jobs, "--readout-out", rows)
    assert stopped["records"][0]["work"]["stop"] == "EOS"
    with rows.open("rb") as stream:
        verify_work(stopped, fixed_jobs, stream, eos_spec["digest"])
    if ticket_tiles:
        from export_ticket_tile import export_end, export_interior_token
        end_path = work / "end-opening.bin"
        for original in (stopped, products):
            # The earlier forged-ticket test mutates record zero of products.
            record = 0 if original is stopped else 1
            rec = original["records"][record]
            spec = original["decoder_spec"]
            args = ["check-end", end_path, spec["digest"], rec["attempt"]]
            end_path.write_bytes(export_end(original, record))
            result = run(checker, *args, rec["work"]["ticket"])
            assert result.stdout.split() == [rec["work"]["stop"], str(len(rec["generated"])), str(rec["generated"][-1])]
            if len(rec["generated"]) > 1:
                token_path = work / "interior-opening.bin"
                interior = export_interior_token(original, record, 0)
                token_path.write_bytes(interior)
                pins = [spec["digest"], rec["attempt"], rec["work"]["ticket"]]
                assert run(checker, "check-interior-eos", token_path, *pins).returncode == 0
                for damaged in (interior[:-1], interior + b"x", interior[:-1] + bytes([interior[-1] ^ 1])):
                    token_path.write_bytes(damaged)
                    assert run(checker, "check-interior-eos", token_path, *pins, should_pass=False).returncode == 1
            altered = deepcopy(original)
            bad = altered["records"][record]
            bad["work"]["stop"] = "EOS" if rec["work"]["stop"] == "LIMIT" else "LIMIT"
            reseal_work_roots(bad, spec)
            opening = export_end(altered, record)
            end_path.write_bytes(opening)
            assert run(checker, *args, bad["work"]["ticket"], should_pass=False).returncode == 2
            end_path.write_bytes(opening[:-1])
            assert run(checker, *args, bad["work"]["ticket"], should_pass=False).returncode == 1
    adapter["hex_digits"][0] = adapter["hex_digits"][1]
    frame.write_text(json.dumps(adapter))
    assert "duplicate attempt digit" in generate(*opts, "--describe-decoder", should_pass=False)
    runs, logits = [], []
    for mode, flags in [("resident", []), ("streamed", ["--weight-budget-bytes", floor, *tiers])]:
        runs.append(generate("--prompts", prompts, "--new-tokens", 3, *flags))
        path = work / (mode + ".logits")
        result = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *flags)
        assert result["encoding"] == "i64le" and path.stat().st_size == 8 * 64 * 8
        logits.append(digest(path))
    paged = generate("--sequences", sequences, "--logits-out", path, "--integer-logits",
                     "--kv-host-bytes", 1 << 20, "--kv-disk-bytes", 4 << 20)
    assert paged["file_kv"]["sequences"] == 2 and 0 < paged["file_kv"]["peak_file_bytes"] <= 4 << 20
    assert digest(path) == logits[0]
    deadline = ["--deadline-ms", 30000]
    assert generate("--prompts", prompts, "--new-tokens", 3, *deadline)["records"] == runs[0]["records"]
    generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *deadline)
    assert digest(path) == logits[0]
    fifo = work / "idle-sequences"
    os.mkfifo(fifo)
    expired = subprocess.run([binaries / "palw-tir-generate", artifact, "--sequences", fifo, "--logits-out", path,
                              "--integer-logits", "--deadline-ms", "250"], capture_output=True, timeout=5)
    assert expired.returncode == 124 and b"deadline" in expired.stderr and digest(path) == logits[0]

    # A cache request at the weight floor may shrink to zero. Increasing the
    # same budget must allow reusable rows without changing any vocabulary lane.
    for budget in (floor, artifact.stat().st_size + (1 << 20)):
        cached = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *tiers,
                          "--weight-budget-bytes", budget, "--projection-cache-bytes", 16384)
        weights = cached["weights"]
        assert weights["projection_cache_limit_bytes"] == 16384 and 0 <= weights["projection_cache_bytes"] <= 16384
        if budget == floor:
            assert weights["projection_cache_bytes"] == weights["projection_served_from_cache_bytes"] == 0
        else:
            assert weights["projection_cache_bytes"] > 0 and weights["projection_served_from_cache_bytes"] > 0
        assert digest(path) == logits[0]
    assert logits[0] == logits[1] and runs[0]["records"] == runs[1]["records"]
    assert runs[1]["weights"]["whole_reads"] == 0
    if model.name == "mixtral":
        assert runs[1]["weights"]["routed_read_bytes"] > 0 and runs[1]["weights"]["routed_evictions"] > 0
    assert generate("--prompts", prompts, "--new-tokens", 0)["records"][0]["generated"] == []

    readout_path = work / "decision.rows"
    single = work / "single.json"
    single.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}]}))
    options = ["--prompts", single, "--new-tokens", 3, "--readout-out", readout_path]
    full = generate(*options)
    source = full["readout"]
    row_bytes = source["width"] * 4
    raw = readout_path.read_bytes()
    assert source["rows"] == 3 and len(raw) == 3 * row_bytes
    streamed = generate(*options, "--weight-budget-bytes", floor, *tiers)
    assert streamed["readout"] == source and readout_path.read_bytes() == raw
    first = full["records"][0]["generated"][0]
    stopped = generate(*options, "--eos", first)
    assert stopped["records"][0]["generated"] == [first] and readout_path.read_bytes() == raw[:row_bytes]
    single.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}, {"input_ids": [2 ** 32]}]}))
    assert "outside the vocabulary" in generate(*options, should_pass=False)
    assert readout_path.read_bytes() == raw[:row_bytes]
    empty = generate("--prompts", prompts, "--new-tokens", 0, "--readout-out", readout_path)
    assert empty["readout"]["rows"] == 0 and readout_path.read_bytes() == b""

    device = {}
    if metal_budget is not None:
        for name, flags in [("resident", []), ("streamed", ["--weight-budget-bytes", floor, *tiers])]:
            gpu = ["--metal-buffer-bytes", metal_budget, *flags]
            run_gpu = generate("--prompts", prompts, "--new-tokens", 3, *gpu)
            assert run_gpu["records"] == runs[0]["records"]
            observed = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *gpu)
            assert digest(path) == logits[0]
            device[name] = observed["metal"]

    if Path("/dev/stdin").exists():
        # Nonseekable sequence inputs use the same byte budget as submitted jobs.
        wire = sequences.read_bytes()
        pipe = [binaries / "palw-tir-generate", artifact, "--sequences", "/dev/stdin", "--logits-out", path, "--integer-logits"]
        for budget in (len(wire), len(wire) - 1):
            result = subprocess.run([*pipe, "--input-spool-bytes", str(budget)], input=wire, capture_output=True,
                                    env=dict(os.environ, RAYON_NUM_THREADS="2"))
            if budget == len(wire):
                assert result.returncode == 0
            else:
                assert result.returncode == 1 and b"input spool byte budget exceeded" in result.stderr
            assert digest(path) == logits[0]

    for encoding in ([], ["--integer-logits"]):
        options = ["--sequences", sequences, "--logits-out", path, *encoding]
        generate(*options)
        amount = path.stat().st_size
        expected = digest(path)
        generate(*options, "--output-budget-bytes", amount)
        assert digest(path) == expected
        error = generate(*options, "--output-budget-bytes", amount - 1, should_pass=False)
        assert "logits output byte budget exceeded before execution: sequence 1" in error and digest(path) == expected
        # Insufficient output space is detected before even reserving this sequence's KV.
        error = generate(*options, "--output-budget-bytes", amount - 1, "--kv-host-bytes", 0, "--kv-disk-bytes", 0, should_pass=False)
        assert "logits output byte budget exceeded before execution: sequence 1" in error and digest(path) == expected

    # The diagnostic must never publish logits over its input model or token file.
    for source in (artifact, sequences):
        original_hash = digest(source)
        error = generate("--sequences", sequences, "--logits-out", source, "--integer-logits", should_pass=False)
        assert "logits must have a separate output path" in error and digest(source) == original_hash

    # A malformed second sequence must preserve the previous complete output.
    sequences.write_text(json.dumps({"sequences": [[1], [2 ** 32 + 3]]}))
    error = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", should_pass=False)
    assert "token at index" in error and digest(path) == logits[1]
    return dict(family=model.name, fixture=True, weights_sha256=digest(model / "model.safetensors"),
                artifact_bytes=artifact.stat().st_size, artifact_sha256=digest(artifact),
                records=runs[0]["records"], metal=device, integer_logits_sha256=logits[0], weights=runs[1]["weights"])


def check_measurements(work):
    from check_decoder_work import measure_readout
    from check_decoder_soak import count_prefill_prefixes

    # Two equal answers may have different numerical Readout. Conversely, verify
    # nonadjacent equal byte spans even when decision counts differ in between them.
    sample_path = work / "sample-rows"
    sample_path.write_bytes(struct.pack("<5i", -1, 0, 1, 2, -1))
    inputs = [{"attempt": f"{i:064x}", "output_ids": ids} for i, ids in enumerate(([3], [3], [1, 2], [4]))]
    whole, sample = measure_readout(sample_path, inputs, 1)
    assert whole == digest(sample_path) and sample["pairs"] == 6 and sample["equal_output_id_pairs"] == 1
    assert sample["equal_readout_pairs"] == 1 and sample["equal_readout_groups"] == [[0, 3]]
    assert sample["records"][0]["sha256"] == hashlib.sha256(struct.pack("<i", -1)).hexdigest()

    for wrong, expected_error in [(b"x" * 19, "incomplete core Readout"), (b"x" * 21, "trailing core Readout")]:
        sample_path.write_bytes(wrong)
        try:
            measure_readout(sample_path, inputs, 1)
        except ValueError as error:
            assert str(error) == expected_error
        else:
            raise AssertionError("malformed Readout length accepted")

    # Count distinct token prefixes directly, including the long shared digit
    # runs of adjacent attempts and the single-record boundary.
    prefix_frame = {"prefix": [7, 8], "hex_digits": list(range(16)), "middle": [3], "suffix": []}
    for sample_jobs in [inputs[:1], inputs]:
        records = [dict(attempt=job["attempt"], input_ids=job["output_ids"]) for job in sample_jobs]
        sequences = [[7, 8] + [int(char, 16) for char in job["attempt"]] + [3] + job["input_ids"] for job in records]
        prefixes = {tuple(ids[:n]) for ids in sequences for n in range(1, len(ids) + 1)}
        counts = count_prefill_prefixes(prefix_frame, records)
        assert counts["input_positions"] == sum(map(len, sequences)) and counts["distinct_prefix_positions"] == len(prefixes)
        assert counts["longest_common_prefix"] == (65 if len(sample_jobs) > 1 else 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, help="directory with palw-tir-convert and the node-runtime palw-tir-generate")
    parser.add_argument("--metal-buffer-bytes", type=int, help="also compare Metal in both placements")
    parser.add_argument("--ticket-tiles", action="store_true", help="also test bounded openings with palw-check-ticket-tile")
    args = parser.parse_args()
    fixtures = Path(__file__).resolve().parents[1] / "tests/fixtures/hf"
    reports = []
    with tempfile.TemporaryDirectory() as work:
        check_measurements(Path(work))
    for family in ("llama", "mixtral"):
        with tempfile.TemporaryDirectory() as work:
            reports.append(check_family(args.binaries.resolve(), Path(work), fixtures / family, args.metal_buffer_bytes, args.ticket_tiles))
    print(json.dumps(reports, indent=2))


if __name__ == "__main__":
    main()
