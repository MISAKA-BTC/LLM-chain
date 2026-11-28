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
    for key in ("artifact_root", "class", "tokenizer", "local_descriptor"):
        expected = identity[key]
        require(isinstance(expected, str) and len(expected) == 128 and bytes.fromhex(expected).hex() == expected
                and report[key] == expected, f"authenticated plan differs at {key}")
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
    args = parser.parse_args()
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
    if any(value is not None for value in pins.values()):
        result["checked_assignment"] = {name: value.lower() for name, value in pins.items() if value is not None}
    if "ticket_meets_target" in original["trace"]:
        result["ticket_meets_target"] = original["trace"]["ticket_meets_target"]
    result["full_replay_compared"] = args.replay is not None
    result["generation_limit_from_plan"] = plan["generation_limit"]
    result["generation_limit_in_producer_report"] = "decode_limit" in original
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
