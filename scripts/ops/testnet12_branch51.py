"""Join archived local chain notifications and submissions. Supply the evidence parent."""
import argparse
from datetime import datetime, timezone
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import digest as fingerprint
import testnet12_parent46 as parents
from testnet12_resume_observations import PEERS

MANIFEST = "958f154efb5ba4c824d487a5dd1c06a9761a259575aa87f4b554020399d0c9f4"


def load(root):
    folder = root / "branch51"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "changed branch51 manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed " + name)
        if name in {"summary.json", "merge.json", "events.json", "b.json", "c.json"}:
            data[name] = json.loads(raw)
    clock, captures = parents.load(root)
    parents.verify(clock, captures)
    data["path"] = [r["chainBlockHeader"]["hash"] for r in clock["series.gz"]]
    data["headers"] = {h["hash"]: h for h in clock["headers.gz"]}
    data["attempts"] = captures["result.json"]["attempts"]
    for host in ("b", "c"):
        rows = clock[host+".json"]["rows"]
        data[host] = [(rows[i-1][3], row) for i, row in enumerate(rows) if row[2] == "submit"]
    return data


def stamp(micros):
    return datetime.fromtimestamp(micros / 1_000_000, timezone.utc).isoformat()


def check_local(data, host, start):
    raw = data[host+".json"]
    timeline, log = raw["branch"], raw["ev"]
    require(raw["unit"] == PEERS[host] and all(a[0] < b[0] for a, b in zip(log, log[1:])), "local log")
    changes = [r for r in timeline if r["kind"] == "chain" and (r["removed"] or r["added"])]
    removed = [r for r in changes if r["removed"]]
    require(len(removed) == 1 and removed[0]["removed"] == [parents.OLD]
            and all(len(r["added"]) == 1 for r in changes)
            and all(a["mono"] < b["mono"] for a, b in zip(changes, changes[1:])), "chain notifications")
    switch = removed[0]
    path = data["path"]
    chain = [r["added"][0] for r in changes]
    pos = chain.index(parents.OLD)
    require(chain.count(parents.OLD) == 1 and changes[pos+1] == switch, "misplaced switch")
    chain.pop(pos)
    begin = path.index(chain[0])
    require(chain == path[begin:begin+len(chain)], "divergent selected path")

    def tip(ns):
        return next(r["added"][0] for r in reversed(changes) if r["mono"] <= ns)

    for index, (counter, submit) in enumerate(data[host], start):
        row, attempt = data["events.json"][index], data["attempts"][index]
        mono, utc, _, _, block, cid = submit
        parent = attempt["parent"]
        require(row["index"] == index and row["unit"] == raw["unit"]
                and row["block"] == attempt["block"] == block and row["claim"] == attempt["claim"] == cid
                and row["parent"] == parent and row["headerMs"] == data["headers"][block]["timestamp"],
                "different submission")
        done = [mono*1000, utc, "done", block]
        require(log.count(done) == 1 and row["done"] == stamp(utc) and row["switch"] == switch["t"]
                and row["atDone"] == tip(done[0]) and row["doneFromSwitchSec"] == (done[0]-switch["mono"])/1e9,
                "completion or local switch")
        if host == "b":
            require(row["atDone"] == parent and "send" not in row and "sendFromSwitchSec" not in row,
                    "seat5 send not observed")
            if parent == parents.OLD:
                require(counter == 2517 and done[0] < switch["mono"], "seat5 order")
            continue
        end = log.index(done)
        cache, send = log[end-2:end]
        lo, hi = cache[0], send[0]
        interval = [r for r in changes if lo < r["mono"] <= hi]
        require(cache[2:] == ["cache", None] and send[2:] == ["send", block] and lo < hi < done[0]
                and row["cache"] == stamp(cache[1]) and row["send"] == stamp(send[1])
                and row["atCache"] == parent == tip(lo) and row["atSend"] == tip(hi) != parent
                and row["elapsed"] == (hi-lo)/1e9 and row["sendFromSwitchSec"] == (hi-switch["mono"])/1e9
                and row["switchFromCacheSec"] == (switch["mono"]-lo)/1e9, "cache or send")
        require(len(interval) == row["adds"] and sum(len(r["removed"]) for r in interval) == row["removes"]
                == int(parent == parents.OLD), "tip change versus removal")
        if parent == parents.OLD:
            require(counter == 713 and lo < switch["mono"] < hi, "node0 order")


def inspect(data):
    events, summary, fleet = data["events.json"], data["summary.json"], data["merge.json"]
    require(len(events) == 21 and len(data["b"]) == 16 and len(data["c"]) == 5, "submission count")
    check_local(data, "b", 0)
    check_local(data, "c", 16)
    old = [r for r in events if r["parent"] == parents.OLD]
    require([r["index"] for r in old] == [5, 18] and len(summary["rows"]) == 2
            and old[0]["doneFromSwitchSec"] == -61.669332365 and old[1]["sendFromSwitchSec"] == 349.650122309,
            "old-parent timings")
    heads = [data["headers"][r["block"]] for r in old]
    direct = heads[0]["parentsByLevel"][0]
    require(len(set(direct)) == 3 and parents.OLD in direct and direct == heads[1]["parentsByLevel"][0]
            and all(h["daaScore"] == 30658 for h in heads), "different direct parents")
    out = fleet["a"]["out"]
    require(fleet.keys() == PEERS.keys() and out.keys() == {r["block"] for r in old}, "merge coverage")
    for host, unit in PEERS.items():
        view = fleet[host]
        status = view["settlement"]
        require(view["unit"] == unit and view["out"] == out and view["first"] == view["last"]
                == [summary["sink"], summary["virtual"], [summary["sink"]]] and summary["virtual"] == 30683
                and status["available"] is True and status["settled"] is False and status["daaScore"] == 30658
                and status["sinkDaa"] == summary["sinkDaa"] == 30682
                and status["safeFrontierDaa"] == summary["safe"] == 18348, "different merge observation")
    for row, report, head in zip(old, summary["rows"], heads):
        block = row["block"]
        entry = out[block]
        info, children = entry["block"], entry["children"]
        require(entry["available"] is True and entry["found"] is False and entry["now"] == 30683
                and entry["claim"] == row["claim"] and info["header"] == fingerprint(head)
                and info["selectedParentHash"] == parents.OLD and info["isChainBlock"] is False
                and info["daa"] == 30658 and sorted(info["children"]) == sorted(children), "candidate or Claim")
        chosen = [k for k, child in children.items() if child["isChainBlock"]]
        require(chosen == [report["chosen"]] and chosen[0] in data["path"]
                and len(children) == report["red"] and all(
                    block in child["mergeSetRedsHashes"] and block in child["palwMergeView"]["genuineRedBlocks"]
                    and block not in child["mergeSetBluesHashes"] and block not in child["palwMergeView"]["roundBlocks"]
                    for child in children.values()), "child Red classification")
        require(all(report[k] == row[k] for k in ("index", "claim", "block", "parent"))
                and report["doneFromSwitch"] == row["doneFromSwitchSec"]
                and report["sendFromSwitch"] == row.get("sendFromSwitchSec"), "merge summary")
    return dict(submissions=21, oldParent=2, qwenTipChanges=5, qwenAdvancesWithoutRemoval=4,
                qwenParentRemovedDuringInterval=1, seat5DoneFromSwitchSeconds=old[0]["doneFromSwitchSec"],
                node0SendFromSwitchSeconds=old[1]["sendFromSwitchSec"], peers=4, genuineRed=2,
                claimsFoundAtObservation=0, inferenceStart=None, authorizationExpiry=None, refusalCause=None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
