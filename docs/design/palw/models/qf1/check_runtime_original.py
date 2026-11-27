#!/usr/bin/env python3
"""Check a QF1 runtime report using the reference schedule and byte codecs."""
import argparse
import json
from pathlib import Path

import qf1_reference as q


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_report(report, prompt, geometry):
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
    require(ticket == bytes(trace["ticket"]), "Ticket")
    if "fixed_target_decimal" in trace:
        winner = q.is_winner(ticket, int(trace["fixed_target_decimal"]))
        require(trace["ticket_meets_target"] is winner, "Ticket comparison")
    return {"input_positions": len(prompt), "answer_count": steps, "stop": report["stop"],
            "processed_positions": schedule["processed_positions"], "readout_chunks": chunks,
            "planned_body_tiles": verify["body_tiles"], "trace_count": trace_count,
            "roots": trace["roots"], "ticket_hex": ticket.hex()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prompt", type=Path)
    parser.add_argument("original", type=Path)
    parser.add_argument("plan", type=Path, help="plan with --verify-answer-length set to the actual output count")
    parser.add_argument("--replay", type=Path, help="full trace --verify-original report")
    args = parser.parse_args()
    prompt, original, plan = (json.loads(path.read_bytes()) for path in (args.prompt, args.original, args.plan))
    require(original["trace"]["complete_replay"] is False, "expected producer report")
    result = check_report(original, prompt, plan)
    if args.replay:
        replay = json.loads(args.replay.read_bytes())
        require(replay["trace"]["complete_replay"] is True, "expected full Original replay")
        require(result == check_report(replay, prompt, plan), "different replay commitments")
        for key in ("artifact_root", "class", "local_descriptor", "layout_digest", "graph_ir_root",
                    "tokenizer", "output_ids", "readout_z"):
            require(original[key] == replay[key], f"replay differs at {key}")
        for key in ("attempt", "job", "context_digest", "fixed_target_decimal"):
            if key in original["trace"]:
                require(original["trace"][key] == replay["trace"].get(key), f"replay differs at {key}")
    result["full_replay_compared"] = args.replay is not None
    result["generation_limit_from_plan"] = plan["generation_limit"]
    result["generation_limit_in_producer_report"] = "decode_limit" in original
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
