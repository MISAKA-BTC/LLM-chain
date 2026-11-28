#!/usr/bin/env python3
"""Check a QF1 runtime report using the reference schedule and byte codecs."""
import argparse
import json
from pathlib import Path

import qf1_reference as q


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_assignment(trace, attempt, ticket, expected_attempt, expected_ticket, fixed_target):
    for observed, pinned, label in ((attempt, expected_attempt, "attempt"), (ticket, expected_ticket, "Ticket")):
        if pinned is not None:
            require(observed.hex() == pinned.lower(), f"{label} differs from assignment")
    scored = "fixed_target_decimal" in trace
    require(scored == ("ticket_meets_target" in trace), "incomplete Ticket comparison")
    if fixed_target is not None:
        raw = bytes.fromhex(fixed_target)
        require(len(raw) == 33 and raw.hex() == fixed_target.lower(), "expected a 33-byte big-endian target")
        threshold = int.from_bytes(raw, "big")
        require(threshold <= 1 << 256 and trace.get("fixed_target_decimal") == str(threshold),
                "fixed target differs from assignment")
    if scored:
        decimal = trace["fixed_target_decimal"]
        require(isinstance(decimal, str) and decimal.isascii() and decimal.isdecimal() and len(decimal) <= 78,
                "invalid decimal target")
        theta = int(decimal)
        require(str(theta) == decimal and trace["ticket_meets_target"] is q.is_winner(ticket, theta), "Ticket comparison")


def check_plan_instance(report, geometry, required):
    authenticated = geometry.get("payload_authenticated", False)
    require(type(authenticated) is bool and authenticated == ("authenticated_instance" in geometry),
            "inconsistent plan authentication fields")
    if not authenticated:
        require(not required, "expected a payload-authenticated plan")
        return False
    identity = geometry["authenticated_instance"]
    keys = ("artifact_root", "class", "tokenizer", "local_descriptor")
    # Historical authenticated plans bind these through the class ID.
    if "graph_ir_root" in identity or "layout_digest" in identity:
        require("graph_ir_root" in identity and "layout_digest" in identity, "incomplete authenticated graph and layout")
        keys += ("graph_ir_root", "layout_digest")
    for key in keys:
        expected = identity[key]
        require(isinstance(expected, str) and len(expected) == 128 and bytes.fromhex(expected).hex() == expected
                and report.get(key) == expected, f"authenticated plan differs at {key}")
    leaves = q.uint(identity["inventory_leaves"], 64)
    require(leaves > 0 and leaves == q.uint(report["inventory_leaves"], 64), "authenticated plan differs at inventory_leaves")
    return True


def check_report(report, prompt, geometry, *, expected_attempt=None, expected_ticket=None, fixed_target=None, require_authenticated_plan=False):
    plan_bound = check_plan_instance(report, geometry, require_authenticated_plan)
    trace = report["trace"]
    answer = report["output_ids"]
    steps = len(answer)
    # Older producer reports omit the configured limit. The caller supplies
    # the plan for the original invocation, including its declared limit.
    limit = geometry["generation_limit"]
    if "decode_limit" in report:
        require(report["decode_limit"] == limit, "generation limit differs from plan")
    schedule = q.schedule(prompt, answer, limit)
    require(report["input_positions"] == len(prompt), "input count")
    require(report["processed_positions"] == schedule["processed_positions"], "processed positions")
    require(report["stop"].upper() == schedule["stop_reason"], "Stop")
    attempt = bytes.fromhex(trace["attempt"])
    roots = [bytes.fromhex(value) for value in trace["roots"]]
    readout = q.exact_bytes(bytes.fromhex(report["readout_z"]), 64, "Readout")
    leaves = ([q.le(t, 32) for t in prompt], [q.le(t, 32) for t in answer], [readout])
    for kind, values in enumerate(leaves, 1):
        require(q.root(attempt, kind, values) == roots[kind - 1], f"root of tree {kind}")
    message_bytes = len(q.DOM_Z) + steps * (5 + 2 * q.STATE_ROLES * q.WIDTH) + 5
    chunks = (message_bytes + q.CHUNK_BYTES - 1) // q.CHUNK_BYTES
    verify = geometry["verification"]
    require(geometry["input_positions"] == len(prompt), "plan shape")
    require(verify["answer_length"] == steps and verify["readout_chunks"] == chunks, "planned Answer or Readout chunks")
    trace_count = verify["body_tiles"] + steps + chunks + 3
    require(verify["trace_leaves"] == trace_count == trace["trace_count"], "TRACE count")
    ticket = q.ticket(attempt, [len(prompt), steps, 1, trace_count], roots)
    encoded = trace["ticket"]
    require(isinstance(encoded, list) and len(encoded) == 32 and ticket == bytes(q.uint(v, 8) for v in encoded), "Ticket")
    check_assignment(trace, attempt, ticket, expected_attempt, expected_ticket, fixed_target)
    return {"authenticated_plan_compared": plan_bound, "input_positions": len(prompt), "answer_count": steps, "stop": report["stop"],
            "processed_positions": schedule["processed_positions"], "readout_chunks": chunks,
            "planned_body_tiles": verify["body_tiles"], "trace_count": trace_count,
            "roots": trace["roots"], "ticket_hex": ticket.hex()}


def check_init_opening(path, original, checked, plan, attempt, context, descriptor):
    """Check the retained first TRACE leaf against the assignment and the rebuilt Input root."""
    with path.open("rb") as stream:
        raw = stream.read(16385)
    require(len(raw) <= 16384, "oversized Init disclosure")
    opening = json.loads(raw)
    require(q.uint(opening["index"], 64) == 0, "expected Init at TRACE index zero")
    trace = original["trace"]
    require(trace.get("context_digest") == context.lower() and original["local_descriptor"] == descriptor.lower(),
            "reported context or descriptor differs from assignment")
    require(len(context) == len(descriptor) == 128, "expected 64-byte context and descriptor in hex")
    seed = q.exact_bytes(bytes.fromhex(attempt), 32, "attempt")
    payload = (q.exact_bytes(bytes.fromhex(context), 64, "context")
               + q.exact_bytes(bytes.fromhex(descriptor), 64, "descriptor") + seed
               + bytes.fromhex(checked["roots"][0]) + q.le(checked["input_positions"], 32)
               + q.le(plan["generation_limit"], 16))
    expected = bytes([0]) + q.le(len(payload), 32) + payload
    require(isinstance(opening["record"], list) and len(opening["record"]) == len(expected)
            and bytes(q.uint(x, 8) for x in opening["record"]) == expected, "Init record differs from assignment")
    siblings = opening["siblings"]
    count = checked["trace_count"]
    require(isinstance(siblings, list) and len(siblings) == (count - 1).bit_length(), "incorrect Init path length")
    require(q.verify_opening(seed, 4, count, 0, expected, [bytes.fromhex(h) for h in siblings],
                             bytes.fromhex(checked["roots"][3])), "Init opening differs from TRACE root")


def check_streamed_metal_run(report, plan, *, producer):
    """Compare measured logical traffic and reservations to the plan for this role."""
    def count(row, key):
        return q.uint(row[key], 64, key)

    verify = plan["verification"]
    require("gpu_required" in report, "runtime report lacks the required-GPU observation")
    if "backend" in report:
        require(report["backend"] == plan["backend"], "runtime backend differs from plan")
    if "memory_mode" in plan and "memory_mode" in report:
        require(report["memory_mode"] == plan["memory_mode"], "runtime weight placement differs from plan")
    if "replay_prefill_batch" in report:
        require(count(report, "replay_prefill_batch") == count(plan, "replay_prefill_batch"), "runtime prefill batch differs from plan")
    require(plan["backend"] == "metal-gqa" and report["gpu_required"] is True
            and report["cpu_retry"] is None and count(report, "committed_gpu_kernels") > 0,
            "expected required Metal replay without CPU retry")
    peak = count(report, "process_host_peak_reserved_bytes")
    trace = report["trace"]
    retained = trace.get("retained_generation") is not None
    if producer:
        host_quote = count(plan, "streamed_retained_process_host_bytes") if retained else count(plan["root_only_producer"], "process_host_bytes")
    else:
        host_quote = count(verify, "process_host_bytes")
    require(0 < peak <= host_quote and peak <= count(report, "process_host_budget_bytes"),
            "replay host reservation exceeds budget or plan")
    heap = report["metal_buffer_heap"]
    device_peak = count(heap, "peak_reserved_bytes")
    require(0 < device_peak <= count(heap, "budget_bytes") == count(plan, "metal_heap_budget_bytes"),
            "replay Metal reservation or budget differs from plan")
    weights = report["weight_store"]
    require(count(report, "weight_budget_bytes") == count(plan, "weight_budget_bytes"),
            "replay weight budget differs from plan")
    tile = count(weights, "projection_tile_bytes")
    cache = count(weights, "projection_cache_bytes")
    require(tile == count(plan, "weight_tile_bytes") and cache == count(plan, "projection_cache_bytes")
            and count(weights, "pinned_bytes") + tile + cache <= report["weight_budget_bytes"],
            "projection placement differs from weight plan")
    if "gathered_cache_charge_bytes" in weights or "gathered_cache_capacity_bytes" in weights:
        require(count(weights, "gathered_cache_charge_bytes") <= count(weights, "gathered_cache_capacity_bytes")
                <= count(plan, "spare_weight_bytes_before_composites"), "gathered cache exceeds its weight allowance")
    require(count(weights, "whole_reads") == 0, "unexpected whole-weight read during streamed execution")
    execution_reads = count(weights, "execution_logical_read_bytes")
    require(count(weights, "open_logical_read_bytes") + execution_reads == count(weights, "logical_read_bytes"),
            "weight opening and execution reads differ from total")
    require(sum(count(weights, k) for k in ("projection_read_bytes", "gathered_read_bytes", "routed_read_bytes")) == execution_reads,
            "execution weight reads differ from projection, gathered and routed traffic")
    projection = verify["projection_logical_io"]
    for actual, planned in (("projection_read_bytes", "total_read_bytes"),
                            ("projection_served_from_cache_bytes", "served_from_cache_bytes")):
        require(count(weights, actual) == count(projection, planned), f"projection traffic differs at {actual}")
    kv = report["kv_io"]
    for key in ("read_bytes", "written_bytes", "read_pages", "written_pages", "verified_rows"):
        require(count(kv, key) == count(verify["kv_spill_logical_io"], key), f"KV traffic differs at {key}")
    budgets = report["kv_spill_budgets"]
    for actual, planned, budget in (("disk_reserved_bytes", "kv_spill_disk_bytes", "disk_bytes"),
                                    ("host_payload_quote_bytes", "kv_spill_host_payload_bytes", "host_payload_bytes")):
        require(count(kv, actual) == count(plan, planned) <= count(budgets, budget), f"KV reservation differs at {actual}")
    result = {"host_peak_reserved_bytes": peak, "metal_peak_reserved_bytes": device_peak,
            "committed_gpu_kernels": report["committed_gpu_kernels"], "kv_read_bytes": kv["read_bytes"],
            "kv_written_bytes": kv["written_bytes"], "projection_read_bytes": weights["projection_read_bytes"],
            "projection_served_from_cache_bytes": weights["projection_served_from_cache_bytes"]}
    if producer:
        limit = count(plan, "generation_limit")
        spool = trace["spool_reserved_bytes"]
        if limit == 1:
            require(spool is None and trace["spool_written_bytes"] is None, "unexpected single-decision spool")
        else:
            reserved = count(plan, "body_spool_bytes")
            written = count(trace, "spool_written_bytes")
            require(q.uint(spool, 64) == reserved and 0 < written <= reserved, "producer body spool reservation")
            if len(report["output_ids"]) == limit:
                require(written == reserved, "producer body spool at generation limit")
            on_disk = count(plan, "unretained_spool_file_bytes") > 0
            require(trace["spool_file_backed"] is on_disk
                    and trace["spool_shares_retained_records"] is (on_disk and retained), "producer body spool placement")
        files = trace["retained_files"]
        require(retained == (files is not None), "missing or surplus retained Original")
        if retained:
            require(0 < count(files, "logical_bytes") <= count(plan, "retained_original_file_bytes"),
                    "retained Original exceeds reservation")
        result.update(retained=retained, spool_written_bytes=trace["spool_written_bytes"])
    else:
        require(all(trace[k] is None for k in ("spool_reserved_bytes", "spool_written_bytes", "spool_file_backed",
                                               "spool_shares_retained_records", "retained_generation", "retained_files")),
                "verification-only Panel reported a producer spool or retained Original")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prompt", type=Path)
    parser.add_argument("original", type=Path)
    parser.add_argument("plan", type=Path, help="plan with --verify-answer-length set to the actual output count")
    parser.add_argument("--replay", type=Path, help="full trace --verify-original report")
    parser.add_argument("--attempt", help="independently assigned 32-byte attempt in hex")
    parser.add_argument("--ticket", help="expected 32-byte Original Ticket in hex")
    parser.add_argument("--fixed-target", help="independently assigned 33-byte big-endian target in hex")
    parser.add_argument("--require-authenticated-plan", action="store_true", help="require model identity from a plan made with --authenticate")
    parser.add_argument("--init-opening", type=Path, help="open-original trace 0 disclosure for an externally pinned EXEC")
    parser.add_argument("--context-digest", help="expected 64-byte EXEC context for the Init opening")
    parser.add_argument("--instance-descriptor", help="expected 64-byte registered descriptor for the Init opening")
    parser.add_argument("--check-streamed-metal-producer", action="store_true",
                        help="compare the Metal producer’s host/device, spool, retention and logical I/O to its plan")
    parser.add_argument("--check-streamed-metal-replay", action="store_true",
                        help="compare the full Metal verifier’s host/device reservations and logical KV/projection I/O to its plan")
    args = parser.parse_args()
    if args.check_streamed_metal_replay and not args.replay:
        parser.error("--check-streamed-metal-replay requires --replay")
    if any(x is not None for x in (args.init_opening, args.context_digest, args.instance_descriptor)):
        if not all((args.init_opening, args.context_digest, args.instance_descriptor, args.attempt, args.ticket)):
            parser.error("Init verification requires --init-opening, --context-digest, --instance-descriptor, --attempt and --ticket")
    pins = dict(expected_attempt=args.attempt, expected_ticket=args.ticket, fixed_target=args.fixed_target)
    prompt, original, plan = (json.loads(path.read_bytes()) for path in (args.prompt, args.original, args.plan))
    require(original["trace"]["complete_replay"] is False, "expected producer report")
    result = check_report(original, prompt, plan, require_authenticated_plan=args.require_authenticated_plan, **pins)
    if args.replay:
        replay = json.loads(args.replay.read_bytes())
        require(replay["trace"]["complete_replay"] is True, "expected full Original replay")
        require(result == check_report(replay, prompt, plan, require_authenticated_plan=args.require_authenticated_plan, **pins), "different replay commitments")
        for key in ("artifact_root", "class", "local_descriptor", "layout_digest", "graph_ir_root",
                    "tokenizer", "output_ids", "readout_z"):
            require(original[key] == replay[key], f"replay differs at {key}")
        require(original["trace"].get("fixed_target_decimal") == replay["trace"].get("fixed_target_decimal"),
                "replay differs at fixed_target_decimal")
        for key in ("attempt", "job", "context_digest"):
            if key in original["trace"]:
                require(original["trace"][key] == replay["trace"].get(key), f"replay differs at {key}")
        if args.check_streamed_metal_replay:
            result["streamed_metal_replay"] = check_streamed_metal_run(replay, plan, producer=False)
    if args.check_streamed_metal_producer:
        result["streamed_metal_producer"] = check_streamed_metal_run(original, plan, producer=True)
    if args.init_opening:
        check_init_opening(args.init_opening, original, result, plan, args.attempt, args.context_digest, args.instance_descriptor)
        result["checked_init"] = {"index": 0, "context_digest": args.context_digest.lower(),
                                  "instance_descriptor": args.instance_descriptor.lower()}
    if any(value is not None for value in pins.values()):
        result["checked_assignment"] = {name: value.lower() for name, value in pins.items() if value is not None}
    result["graph_and_layout_compared_to_plan"] = "graph_ir_root" in plan.get("authenticated_instance", {})
    if "ticket_meets_target" in original["trace"]:
        result["ticket_meets_target"] = original["trace"]["ticket_meets_target"]
    result["full_replay_compared"] = args.replay is not None
    result["generation_limit_from_plan"] = plan["generation_limit"]
    result["generation_limit_in_producer_report"] = "decode_limit" in original
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
