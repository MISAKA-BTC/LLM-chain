"""Offline T12-MINER-002 audit of the two frozen classes. Pass evidence root E.

post.json contains verdict summaries, not the journal lines or per-verdict hashes.
Only the submissions and four header views can be joined by full block hash.
"""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path
from statistics import median

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import digest as header_digest
from testnet12_epoch36 import bundle
from testnet12_resume_observations import PEERS, digest

MANIFEST = "13089db9597e617d14462abc9e7ae4374435c8092efe5b7bd6a1ecbc420b80b7"
HEADERS = "346f21e1111a64314e7b780cfeda05dcec8375512bef9b37d68de0c44f03a340"
# first node submission, submission count, class offset, simultaneous event timestamps
WINDOW = {"b": (2458, 57, 0, 56), "c": (692, 20, 2, 18)}


def load(root):
    folder = root / "window40"
    data = bundle(folder / "draw.sha256", MANIFEST, 9)
    raw = (folder / "submissions.gz").read_bytes()
    require(sha256(raw).hexdigest() == HEADERS, "changed submission headers")
    data["submissions.gz"] = json.loads(gzip.decompress(raw))
    return data


def counters(row, identity, node, draws):
    t = row["telemetry"]
    require(all(row[k] == identity[k] for k in ("pid", "binary", "classId", "producerBond"))
            and row["stable"] is True and t["available"] is True and digest(row["last"]), "unstable producer")
    require(row["nodeDraws"] == row["nodeProduced"] == node
            and t["draws"] == t["produced"] == t["classWins"] == draws, "counter mismatch")


def draws(data, key):
    first, n, offset, simultaneous = WINDOW[key]
    view, summary = data[f"draw-{key}.json"], data["draw-summary.json"][key]
    rows, events = view["rows"], view["events"]
    require(view["unit"] == PEERS[key] and len(rows) == summary["count"] == n
            and summary["classes"] == 1 and view["unstable"] == summary["unstable"] == int(key == "b"),
            "wrong submission coverage")
    identity = rows[0]
    require(digest(identity["classId"]) and digest(identity["binary"], 64)
            and identity["pid"] == data["journal.json"][key]["pid"], "wrong producer identity")
    stages = ["storage", "kept", "generated", "submitted"]
    if key == "c":
        stages = ["decoded", "returning", *stages, "cache"]
    require([e[2] for e in events] == stages * n, "missing draw events")
    generated = [e for e in events if e[2] == "generated"]
    submitted = [e for e in events if e[2] == "submitted"]
    ties = 0
    for i, (row, gen, sub) in enumerate(zip(rows, generated, submitted)):
        counters(row, identity, first + i, first + i + offset)
        require(gen[3] == row["nodeProduced"] and sub[3] == row["last"]
                and row["lastDraw"] == sub[1] // 1_000_000 and gen[0] <= sub[0] and gen[1] <= sub[1]
                and (not i or submitted[i-1][0] < gen[0]), "wrong generation or submission")
        ties += gen[:2] == sub[:2]
    require(ties == simultaneous, "changed timestamp ties")
    ms = [r["telemetry"]["drawMillis"] for r in rows]
    increments = [b-a for a, b in zip(ms, ms[1:])]
    require(summary["increments"] == [min(increments), median(increments), max(increments)],
            "wrong class time increments")
    return identity, {s[3]: s[1] for s in submitted}, dict(submissions=n, same_timestamp=ties,
            node_range=[first, first+n-1], class_range=[first+offset, first+n-1+offset])


def crossing(data, key, identity):
    rows = data[f"counter-{key}.json"]["cross"]
    if key == "c":
        nodes, totals = [686, 686, 686, 687, 688], [687, 688, 688, 689, 690]
        require([r["times"][0][0] for r in rows[:2]] == [1797369648896409, 1797370309284291]
                and rows[0]["lastDraw"] < rows[1]["lastDraw"], "wrong monitoring gap")
    else:
        nodes = totals = [*range(2431, 2439), *range(2438, 2446)]
    require(len(rows) == len(nodes), "wrong counter sample count")
    last = {}
    for row, node, total in zip(rows, nodes, totals):
        counters(row, identity, node, total)
        require(row["afterDraws"] == row["afterProduced"] == node
                and row["afterLast"] == row["last"] == last.setdefault(node, row["last"]), "changed submission")
    require(len(set(last.values())) == len(last), "reused submission hash")


def verify(data):
    fleet, post, journal = (data[name + ".json"] for name in ("blocks", "post", "journal"))
    require(fleet.keys() == post.keys() == journal.keys() == PEERS.keys(), "missing peer")
    classes, times, stats, owners = {}, {}, {}, {}
    for key in WINDOW:
        identity, submitted, stats[key] = draws(data, key)
        crossing(data, key, identity)
        classes[key] = identity["classId"]
        owners.update({h: (identity["classId"], identity["producerBond"]) for h in submitted})
        times.update(submitted)
    headers = data["submissions.gz"]
    require(len(set(classes.values())) == 2 and len(times) == len(headers) == 77
            and {h["hash"] for h in headers} == times.keys(), "duplicate or missing submission")
    expected = {}
    for h in headers:
        # PAV2 v6 fixed prefix, two Hash64 fields, then the class and bond outpoint.
        # This binds the observed identities, without inferring signature or consensus acceptance.
        raw = bytes(h["palwCommitment"])
        require(len(raw) >= 266 and raw[:6] == b"PAV2\x06\x00", "unexpected PALW format")
        bond = raw[198:262].hex() + ":" + str(int.from_bytes(raw[262:266], "little"))
        require((raw[134:198].hex(), bond) == owners[h["hash"]], "wrong submission owner")
        expected[h["hash"]] = (header_digest(h), h["daaScore"], h["parentsByLevel"][0])
    parents = {}
    for peer, unit in PEERS.items():
        view, report = fleet[peer], post[peer]
        require(view["unit"] == report["unit"] == journal[peer]["unit"] == unit
                and max(times.values()) < view["begin"] * 1_000_000 < view["end"] * 1_000_000, "wrong peer window")
        rows = view["rows"]
        require(len(rows) == 77 and {r[0] for r in rows} == times.keys(), "wrong header coverage")
        for block, checksum, daa, version, selected, parent in rows:
            pin, score, direct = expected[block]
            require(checksum == pin and daa == score and version == 6 and selected is False
                    and parent in direct and parents.setdefault(block, parent) == parent, "wrong header observation")
        require(report["verdict"].keys() == WINDOW.keys() and sorted(report["classes"]) == sorted(classes.values())
                and digest(report["hash"], 64), "wrong refusal classes")
        logs = 0
        for key, cls in classes.items():
            verdicts = report["verdict"][key]
            labels = ["Block", "merged blue"] if key == "b" else ["merged blue"]
            require(len(verdicts) == stats[key]["submissions"], "missing refusal summaries")
            previous = 0
            for count, (ts, kind, prefix), kinds in verdicts:
                require(count == len(labels) and kinds == labels and kind == labels[0] and prefix == cls[:16]
                        and previous < ts < view["begin"] * 1_000_000 and ts >= 1797372600000000,
                        "wrong refusal summary")
                previous = ts
                logs += count
        require(logs == report["n"] == 134, "wrong refusal log count")
    return dict(producers=stats, peers=len(fleet), nonselected_per_peer=len(times),
                frozen_refusal_summaries_per_peer=77, log_lines_per_peer=134,
                node0_gap=dict(submission=686, same_hash=True, class_draws_and_produced=[687, 688],
                               sample_utc_us=[1797369648896409, 1797370309284291],
                               later_submissions=[687, 688], storage_refusal_cause_verified=False),
                refusal_hash_join_verified=False, simultaneous_event_order_verified=False,
                header_digest="canonical JSON SHA256", dag_color=None, transaction_acceptance=None,
                award=None, paid_claim=None, reward=None, job_authorization_and_existing_duties_tested=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(load(parser.parse_args().root)), sort_keys=True))
