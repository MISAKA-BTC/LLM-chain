"""Immutable owner0 funding carried across one verified same-profile reopen."""
import json


def need(condition, message):
    if not condition:
        raise ValueError(message)


def equal_json(a, b):
    # JSON booleans must never equal integer counters or profile values.
    return json.dumps(a, sort_keys=True, allow_nan=False) == json.dumps(b, sort_keys=True, allow_nan=False)


def verify_reopened_config(old, new, runtime, funding, original_config, *, retired=False):
    need(new.get("previousContext") == original_config and new.get("runtimeContext") != old["runtimeContext"],
         "one new runtime and an explicit original cohort predecessor required")
    expect = dict(old, previousContext=original_config, runtimeContext=new["runtimeContext"])
    need(equal_json(new, expect), "reopen changed the original cohort contract")
    schema, kind = (("same-claim-retired-source-runtime-context-v1", "retired-source-producer-disabled")
                    if retired else ("same-claim-current-runtime-context-v1", "same-profile-reopen"))
    need(runtime.get("schema") == schema and runtime["contextKind"] == kind and runtime["predecessorContext"] == old["runtimeContext"] and
         runtime["authorizedAdditions"] == {} and runtime["authorizedReplacements"] == [],
         "actual same-profile reopen without key or fee changes required")
    need(funding["context"] == original_config and funding["submitted"]["context"] == original_config,
         "original owner0 funding config differs")


def verify_checkpoint(operation, before, after, original, verifier_ref, *, operation_kind="reopen"):
    need(operation["helper"] == verifier_ref and operation["operation"] == operation_kind and
         equal_json(before["checkpoint"], original["source"]) and equal_json(after["checkpoint"], original["source"]),
         "runtime reopen did not preserve the actual funding checkpoint")
    need(before["clockSha256"] == after["clockSha256"] and before["origin"] == after["origin"] and
         len(before["nodes"]) == len(after["nodes"]) == 4 and
         all(row["pendingTransactions"] == [] for row in before["nodes"] + after["nodes"]),
         "reopen changed the held clock or crossed an in-flight transfer")
    need(all(row["isSynced"] is True for row in after["nodes"]), "four synced reopened peers required")
