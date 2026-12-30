"""One read-only Final observer attached to the isolated paid worker supervisor."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from protected_claim_observation import hash64, require, unsigned
from tb1_session import ready_for_launch, unique


class FirstFinal:
    def __init__(self, path, ledger, plan, started):
        from paid_autonomous_four import checked_file
        self.path = path.resolve(strict=True)
        self.ledger = ledger.resolve(strict=True)
        self.plan = plan
        self.digest = sha256(self.path.read_bytes()).hexdigest()
        self.check_inputs()
        spec = plan["firstPaidFinal"]
        self.output = self.ledger.parent / "first-paid-final"
        require(not os.path.lexists(self.output), "previous Final output exists")
        require(plan["clock"] == {"mode": "wall"}, "ordinary Final requires wall clock")
        self.fixture = checked_file(spec["reader"])
        self.stop = started + unsigned(spec["sessionSeconds"])
        self.prepare_until = started + unsigned(spec["preparationSeconds"])
        require(started < self.prepare_until <= started + 3000 and self.prepare_until <= self.stop <= started + 7200,
                "outside isolated session limits")
        self.dirs = [Path(spec[key]) for key in ("producerDirectory", "panelDirectory")]
        require(all(p.is_absolute() and p.resolve(strict=True) == p and p.is_dir() for p in self.dirs)
                and not self.dirs[0].samefile(self.dirs[1]), "expected separate worker directories")
        self.command = [
            sys.executable, "-B", str(Path(__file__).with_name("t12_paid_final.py")),
            "--devnet-launch", str(self.path), "--fixture", str(self.fixture),
            "--worker-dirs", *map(str, self.dirs), "--registration", hash64(spec["registration"]),
            "--reservation", hash64(spec["reservation"]), "--slot", str(unsigned(spec["slot"])),
            "--output", str(self.output), "--launch-sha256", self.digest,
            "--fixture-sha256", spec["reader"]["sha256"],
        ]
        self.child = None
        self.checked = False

    def check_inputs(self):
        raw = self.path.read_bytes()
        require(sha256(raw).hexdigest() == self.digest and json.loads(raw, object_pairs_hook=unique) == self.plan,
                "changed paid launch")
        ready_for_launch(self.ledger, self.plan, launch_digest=self.digest)

    def check_scope(self, pin, count):
        from t12_paid_replay import CANDIDATE, CANDIDATE_SHA
        model = CANDIDATE.read_bytes()
        require(sha256(model).hexdigest() == CANDIDATE_SHA, "different approved model profile")
        require(pin["network"] == "devnet-1" and count == 8 and pin["genesis"] == self.plan["genesis"]
                and pin["modelJobCounts"] == {json.loads(model)["classId"]: 2}
                and pin["chainClockMode"] == "wall", "outside isolated two-job scope")
        source = pin["awardSource"]
        limit = unsigned(source["sessionMaxRequests"])
        require(0 < limit <= 3 and all(0 < unsigned(n) <= limit for n in source["maxRequests"]),
                "outside award request limit")

    def start(self):
        from paid_autonomous_four import checked_file
        self.check_inputs()
        require(self.child is None and checked_file(self.plan["firstPaidFinal"]["reader"]) == self.fixture,
                "repeated or changed Final observer")
        require(not any(self.dirs[0].glob("original-*.jsonl")) and not any(self.dirs[1].glob("panel-*.jsonl")),
                "previous worker journals")
        from t12_paid_final import ordinary_profile
        ordinary_profile(self.path)
        self.tick()
        remaining = int(self.stop - time.monotonic())
        require(remaining > 0, "no time for Final observation")
        self.child = subprocess.Popen([*self.command, "--discover-seconds", str(remaining)], stdout=subprocess.DEVNULL)
        return self.child

    def tick(self):
        if self.child is None:
            require(time.monotonic() < self.prepare_until, "paid preparation expired")
        else:
            require(time.monotonic() < self.stop, "paid session expired")
            status = self.child.poll()
            if status is not None and not self.checked:
                path = self.output / "report.json"
                require(status == 0 and path.is_file() and not path.is_symlink(), "Final observation failed")
                report = json.loads(path.read_bytes(), object_pairs_hook=unique)
                final, replay, fleet = report["final"], report["workerReplay"], report["fleet"]
                spec = self.plan["firstPaidFinal"]
                require(report["scope"] == "isolated paid Final only"
                        and hash64(final["claim"]) == replay["claim"] and replay["matchingRoots"] == 4
                        and final["genesis"] == self.plan["genesis"] == fleet["checkpoint"]["genesis"]
                        and len(fleet["nodes"]) == len({node["peer"] for node in fleet["nodes"]}) == 4
                        and final["winner"]["registration"] == spec["registration"]
                        and final["reservation"] == spec["reservation"] and unsigned(final["slot"]) == spec["slot"],
                        "observed Final differs from paid launch")
                self.checked = True
