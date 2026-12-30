#!/usr/bin/env python3
"""Bind four decoded lease-source views to public seat policies, offline.

For resident G1 pin either --direct-start-block or --initial-recovery-block
to the independently selected origin and supply four TIP/initial observations.
Never infer a contract upgrade from a policy file or a later selected tip.
Feed each seat-N.json to 'palw resident-authority prepare --kind native-lease
--terms ...'. Rust checks the profile ID, finite limits and derived native body.
Compare all four prepared leases before proceeding. Files alone cannot establish
node independence, freshness, import stability, authority or acceptance.
"""
import argparse
import json
from pathlib import Path
import re
import stat

KIND = "minimal-resident-lease-source-v2"
LIMIT = 512 * 1024
MAX = (1 << 64) - 1


def require(ok, why):
    if not ok:
        raise ValueError(why)


def unique(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate JSON field")
    return obj


def reject_number(_):
    raise ValueError("expected integers only")


def load(path, seen):
    info = path.stat()
    identity = info.st_dev, info.st_ino
    require(stat.S_ISREG(info.st_mode) and identity not in seen, "expected distinct regular files")
    seen.add(identity)
    with path.open("rb") as f:
        raw = f.read(LIMIT + 1)
    require(len(raw) <= LIMIT, "oversized document")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique,
                      parse_float=reject_number, parse_constant=reject_number)


def fields(obj, names):
    require(type(obj) is dict and obj.keys() == set(names.split()), "missing or unexpected fields")


def uint(n, maximum=MAX):
    require(type(n) is int and 0 <= n <= maximum, "expected unsigned integer in range")
    return n


def decimal(s):
    require(type(s) is str and re.fullmatch(r"0|[1-9][0-9]{0,19}", s), "expected canonical decimal")
    return uint(int(s))


def digest(s, size=128):
    require(type(s) is str and len(s) == size and re.fullmatch("[0-9a-f]+", s)
            and s != "0" * size, "invalid identifier")


def four(ids):
    require(type(ids) is list and len(ids) == 4, "expected four seats")
    for item in ids:
        digest(item)


def common_view(views, initial=None, *, direct=None):
    require(initial is None or direct is None, "ambiguous G1 origin")
    require(len(views) == 4, "expected four views")
    # Only a successful RPC observation passes the server's before/after
    # import checks. importEpoch is a local counter, not an active flag.
    reference = None
    for v in views:
        fields(v, """version kind selectedBlock selectedDaa selectedBlue nativePostStateRoot
            acceptedTimestampMs importEpoch genesis consensusParamsId consensusScheduleId
            configuredMinimalActivation nativeMinimalActivation rateClockElapsedMs
            rateClockAbsoluteMs found state reason readOnly""")
        decimal(v["importEpoch"])
        snapshot = json.dumps({k: x for k, x in v.items() if k != "importEpoch"}, sort_keys=True)
        require(reference is None or snapshot == reference, "checked views disagree")
        reference = snapshot
    v = views[0]
    require(uint(v["version"]) == 1 and v["kind"] == KIND and v["found"] is True
            and v["readOnly"] is True and v["reason"] is None, "not a successful lease-source view")
    for k in ("genesis", "selectedBlock", "nativePostStateRoot", "nativeMinimalActivation"):
        digest(v[k])
    for k in ("consensusParamsId", "consensusScheduleId"):
        digest(v[k], 64)
    require(v["nativeMinimalActivation"] == v["configuredMinimalActivation"], "activation mismatch")
    decimal(v["selectedBlue"])
    state = v["state"]
    extra = "" if initial is None else " initialRecoveryBlock leaseVersion"
    if direct is not None:
        extra = " directStartBlock leaseVersion jobIntakeAuthorized"
    fields(state, "currentRole ownerKeyIds profileId profile source inclusionClockMs" + extra)
    digest(state["profileId"])
    role, profile, s = state["currentRole"], state["profile"], state["source"]
    fields(role, """epoch assignment authority capacityPolicy activatedAt keyAcceptanceBlocks
        operationalKeyIds operationalKeyCommitments""")
    for k in ("assignment", "authority", "activatedAt"):
        digest(role[k])
    if role["capacityPolicy"] is not None:
        digest(role["capacityPolicy"])
    four(role["keyAcceptanceBlocks"])
    if initial is not None:
        digest(initial)
        require(state["initialRecoveryBlock"] == initial and uint(state["leaseVersion"]) == 3
                and role["epoch"] == "1" and role["capacityPolicy"] is not None
                and role["activatedAt"] in role["keyAcceptanceBlocks"]
                and initial not in role["keyAcceptanceBlocks"] and initial != v["selectedBlock"],
                "wrong initial recovery, capacity, version or key history")
    if direct is not None:
        digest(direct)
        blocks = role["keyAcceptanceBlocks"]
        require(state["directStartBlock"] == direct == role["activatedAt"]
                and state["jobIntakeAuthorized"] is False and uint(state["leaseVersion"]) == 3
                and role["epoch"] == "1" and role["capacityPolicy"] is not None
                and len(set(blocks)) == 4 and direct not in blocks and v["selectedBlock"] not in blocks,
                "wrong direct start, capacity, version or registration history")
    for keys in (state["ownerKeyIds"], role["operationalKeyIds"], role["operationalKeyCommitments"]):
        four(keys)
        require(len(set(keys)) == 4, "repeated seat key")
    fields(s, """source_anchor source_daa_score source_cycle_sequence role_assignment role_epoch
        operational_keys original_service_until_exclusive_daa original_evidence_until_exclusive_daa""")
    daa = uint(s["source_daa_score"])
    tip_daa = decimal(v["selectedDaa"])
    historical = direct is not None and direct != v["selectedBlock"]
    require(s["source_anchor"] == (direct if direct is not None else v["selectedBlock"])
            and (daa <= tip_daa if historical else daa == tip_daa)
            and s["role_assignment"] == role["assignment"] and uint(s["role_epoch"]) == decimal(role["epoch"])
            and s["operational_keys"] == role["operationalKeyCommitments"], "source differs from selected ROLE")
    require(tip_daa < uint(s["original_service_until_exclusive_daa"])
            < uint(s["original_evidence_until_exclusive_daa"]) < MAX, "invalid original duty window")
    fields(profile, """network activation_daa origin_ms capacity_commitment carrier_policy job_class
        max_payload_bytes court economics meter retarget max_jobs_per_cycle review""")
    for k in ("network", "capacity_commitment", "carrier_policy", "job_class"):
        digest(profile[k])
    require(uint(profile["max_payload_bytes"]) and uint(profile["max_jobs_per_cycle"])
            and type(profile["review"]) is dict and profile["review"] and type(profile["court"]) is dict
            and 0 < uint(profile["activation_daa"]) <= daa,
            "inactive minimal review profile")
    origin = uint(profile["origin_ms"])
    stamp = decimal(v["acceptedTimestampMs"])
    absolute = decimal(v["rateClockAbsoluteMs"])
    clock = decimal(state["inclusionClockMs"])
    # For direct starts the server reopens the original selected source.
    # A later snapshot's monotonic prefix contains that earlier clock.
    require(stamp >= origin and origin + decimal(v["rateClockElapsedMs"]) == absolute
            and (origin <= clock <= absolute if historical else clock == max(stamp, absolute))
            and (clock - origin) // 600_000 == uint(s["source_cycle_sequence"]), "source clock mismatch")
    return v


def preview(v, p, seat, *, initial=None, direct=None):
    require(initial is None or direct is None, "ambiguous G1 origin")
    st = v["state"]
    role, s = st["currentRole"], st["source"]
    bindings = dict(version=2 if initial is None and direct is None else 3, genesis=v["genesis"], consensus_params=v["consensusParamsId"],
                    consensus_schedule=v["consensusScheduleId"], profile=st["profileId"],
                    owner=st["ownerKeyIds"][seat], worker=role["operationalKeyIds"][seat],
                    initial_assignment=role["assignment"], initial_authority=role["authority"],
                    initial_source_anchor=s["source_anchor"])
    small = "maximum_successor_generations maximum_leases maximum_exchange_attempts_per_peer"
    large = """not_before_daa expires_daa drain_until_daa first_sequence end_sequence_exclusive
        cycles_per_lease maximum_exchange_bytes per_seat_exposure_sompi maximum_total_exposure_sompi
        coverage_until_ms maximum_service_until_daa maximum_evidence_until_daa"""
    fields(p, " ".join([*bindings, small, large, "resources phases"]))
    require(all(p[k] == value for k, value in bindings.items()), f"seat {seat} policy binding mismatch")
    for k in small.split():
        require(uint(p[k], 65535) or k == "maximum_successor_generations", f"invalid {k}")
    for k in large.split():
        require(uint(p[k]) or k in ("first_sequence", "not_before_daa"), f"invalid {k}")
    fields(p["phases"], "lead_ms exchange_end_ms complaints_end_ms reveals_end_ms consistent_end_ms ready_end_ms")
    require(type(p["resources"]) is list and len(p["resources"]) == 6
            and all(uint(n) for n in [*p["resources"], *p["phases"].values()]), "invalid resources or phases")
    require(p["first_sequence"] < p["end_sequence_exclusive"] < MAX
            and decimal(st["inclusionClockMs"]) < p["coverage_until_ms"] < MAX, "expired or empty cycle window")
    require(p["not_before_daa"] <= s["source_daa_score"] < p["expires_daa"] <= p["drain_until_daa"] < MAX
            and s["original_service_until_exclusive_daa"] <= p["maximum_service_until_daa"]
            < p["maximum_evidence_until_daa"] < MAX
            and s["original_evidence_until_exclusive_daa"] <= p["maximum_evidence_until_daa"],
            f"seat {seat} authority does not cover original duty")
    if initial is not None or direct is not None:
        if direct is not None:
            require(st.get("directStartBlock") == direct == s["source_anchor"]
                    and st.get("jobIntakeAuthorized") is False and "initialRecoveryBlock" not in st
                    and decimal(v["selectedDaa"]) < p["expires_daa"], "wrong or expired direct source")
        else:
            require(st.get("initialRecoveryBlock") == initial and "directStartBlock" not in st,
                    "wrong initial recovery")
        # Mirrors lease_window and PreparationPhasesV1::CANDIDATE. Use the
        # selected clock, never the old TB1 release offsets or a wall clock.
        require(st["leaseVersion"] == 3
                and p["phases"] == dict(lead_ms=1_200_000, exchange_end_ms=180_000,
                    complaints_end_ms=360_000, reveals_end_ms=540_000,
                    consistent_end_ms=720_000, ready_end_ms=900_000), "unadopted preparation phases")
        first = max(p["first_sequence"], s["source_cycle_sequence"] + 4)
        end = min(first + p["cycles_per_lease"], p["end_sequence_exclusive"])
        require(first < end and end-first <= 1120 and first+p["cycles_per_lease"] <= MAX,
                "no complete resident sequence")
        last_ms = st["profile"]["origin_ms"] + (end-1)*600_000
        require(last_ms + 21_600_000 <= p["coverage_until_ms"], "last cycle outside signed coverage")
    return dict(profile=st["profile"], source=s, policy=p)


def generate(views, policies, out, *, initial=None, direct=None):
    require(len(views) == len(policies) == 4, "expected four views and four policies")
    seen = set()
    view = common_view([load(path, seen) for path in views], initial, direct=direct)
    docs = [preview(view, load(path, seen), i, initial=initial, direct=direct) for i, path in enumerate(policies)]
    # Seat-specific exchange and authorization ceilings need not be identical.
    for k in ("first_sequence", "end_sequence_exclusive", "cycles_per_lease", "per_seat_exposure_sompi",
              "resources", "phases", "coverage_until_ms"):
        require(all(d["policy"][k] == docs[0]["policy"][k] for d in docs), f"different lease terms for {k}")
    out.mkdir(mode=0o700)
    for i, doc in enumerate(docs):
        with (out / f"seat-{i}.json").open("x", encoding="utf-8") as f:
            json.dump(doc, f, sort_keys=True, separators=(",", ":"))
            f.write("\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--views", nargs=4, type=Path, required=True, help="decoded view_json files")
    parser.add_argument("--policies", nargs=4, type=Path, required=True, help="unsigned policies in seat order")
    parser.add_argument("--out", type=Path, required=True, help="new directory for unsigned previews")
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument("--direct-start-block", help="pinned selected direct start for four resident V3 views")
    origin.add_argument("--initial-recovery-block", help="pinned G1 recovery for four TIP/initial resident V3 views")
    args = parser.parse_args(argv)
    try:
        generate(args.views, args.policies, args.out, initial=args.initial_recovery_block, direct=args.direct_start_block)
    except (ValueError, OSError, RecursionError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
