"""Reconcile the two interrupted resume31 runs. Neither crossed the commit barrier."""
import argparse
from datetime import datetime
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require

PINS = {
    "pre": "441cb2293ec6622263563961243b740707a652fde956ca58c8b7df1d19c3a043",
    "stop": "f2bd99ef0c6e5ac90ccba67dba85bc011a825486a15a73f07aeb6afeb5dfccc9",
    "post": "56d85ae6a38d0e733c38683cca1dcd5196dc6a59cb6fd4bb0f24e604bc1f0c81",
}


def verify(root):
    for tag, expected in PINS.items():
        manifest = (root / (tag + ".sha256")).read_bytes()
        require(sha256(manifest).hexdigest() == expected, "changed " + tag + " manifest")
        for line in manifest.decode().splitlines():
            digest, name = line.split()
            require(sha256((root / name).read_bytes()).hexdigest() == digest, "changed " + name)

    def read(key):
        return json.loads((root / (key + ".json")).read_bytes())

    def rows(key):
        return [json.loads(line) for line in (root / (key + ".jsonl")).read_bytes().splitlines()]

    pre, post = read("pre"), read("post")
    require(all(pre[key] == post[key] for key in ("manifest", "verified", "size")), "source copy changed")
    require((root / "exit").read_text().strip() == (root / "post.exit").read_text().strip() == "0", "harness error")
    source, after = read("before"), read("after")
    require(all(source[key] == after[key] for key in source if key not in ("at", "end")), "sender changed")
    require(source["info"]["virtualDaaScore"] == 24338 and len(source["claims"]) == 6, "wrong sender")
    summary = read("result")
    require(not summary["remaining"] and len(summary["exits"]) == 3, "incomplete process accounting")
    exits = {name: (pid, rc, when) for name, pid, rc, when in summary["exits"]}
    require(set(exits) == {"pruned", "restart", "source"} and exits["source"][1] == 0, "source not reaped")
    before = read("before-reopen")
    require(before["dirs"] == read("pruned-after")["dirs"] and "consensus-002" not in read("restart-opened")["dirs"],
            "staging generation was not replaced")
    sink = rows("pruned-samples")[0]["sink"]
    runs = {}
    for name, count, progress, generation in [("pruned", 177, 3063, "002"), ("restart", 141, 5018, "003")]:
        samples, threads = rows(name + "-samples"), rows(name + "-threads")
        require(len(samples) == count and samples[0]["progress"] == 0 and samples[-1]["progress"] == progress,
                "missing checkpoint")
        require(all(row["sink"] == sink and row["virtualDaa"] == 0 and row["synced"] is False
                    and row["importSessionAvailable"] and row["importSessionEpoch"] == 0
                    and row["pruningImportStable"] and row["importSessionPhase"] == "legacy-stable" for row in samples),
                "active receiver changed")
        for phase in ("opened", "live", "after"):
            state = read(name + "-" + phase)
            require(state["db"] == before["db"] and state["dirs"]["consensus-001"][0] == before["dirs"]["consensus-001"][0],
                    "receiver directory identity changed")
        live = read(name + "-live")
        require(set(live["dirs"]) == {"consensus-001", "consensus-" + generation}, "wrong generation")
        flags = summary[name]["flags"]
        require(not flags["committed"] and not flags["done"] and flags["progress"] == progress, "unexpected commitment")
        end = read(name + "-exit")
        pid, rc, when = exits[name]
        require(summary[name]["exit"] == end and pid == end["pid"] and rc == end["exit"] == 0 and end["vanished"],
                "process termination not verified")
        lines = (root / (name + ".log")).read_text().splitlines()
        banners = [datetime.fromisoformat(line.split(" [", 1)[0]).timestamp() for line in lines if "Kaspad has stopped" in line]
        require(len(banners) == 1 and end["at"] <= banners[0] <= when, "unexpected banner order")
        pool = [utc for utc, (_, _, pool_count), _ in threads if pool_count and utc > banners[0]]
        require(pool and end["last"] == threads[-1][1] and threads[-1][0] <= when, "missing post-banner sample")
        runs[name] = dict(processedHeaders=progress, staging=generation, stopToWaitSeconds=end["elapsed"],
                          bannerToLastPoolSeconds=pool[-1] - banners[0], bannerToExitObservationSeconds=when - banners[0],
                          firstBannerObservationToLastSampleMonotonic=end["last"][0] - end["banner"],
                          exited=True, exitCode=rc, activeVirtualDaa=0, committed=False)
    return dict(runs=runs, sourceFiles=pre["verified"], sourceUnchanged=True, receiverSynchronized=False,
                postCommitRecoveryVerified=False, causeConfirmed=False, qualification=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(parser.parse_args().root), sort_keys=True))
