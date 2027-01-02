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
from tb1_paid_limits import SessionClock, durations, scope, verify_quotes


class FirstFinal:
    direct = False
    intake_sha256 = None

    def __init__(self, path, ledger, plan, started):
        from paid_autonomous_four import checked_file
        self.path = path.resolve(strict=True)
        self.ledger = ledger.resolve(strict=True)
        self.plan = plan
        self.digest = sha256(self.path.read_bytes()).hexdigest()
        self.check_inputs()
        spec = plan["firstPaidFinal"]
        self.output = self.ledger.parent / "first-paid-final"
        require(plan["clock"] == {"mode": "wall"}, "ordinary Final requires wall clock")
        self.fixture = checked_file(spec["reader"])
        prep, seconds = durations(plan)
        self.clock = None
        self.stop = started + seconds
        self.prepare_until = started + prep
        if "longRunLimits" in plan:
            self.clock = SessionClock(self.ledger, plan, self.digest, started)
            self.prepare_until = self.clock.until
            self.stop = self.clock.until if self.clock.resumed else None
            # Recheck selected-chain discovery after restart. Preserve every
            # previous result or interrupted reader directory as evidence.
            if self.clock.resumed:
                attempt = 1
                while os.path.lexists(self.output) or os.path.lexists(self.output.with_name(self.output.name+"-shared.jsonl")):
                    self.output = self.ledger.parent / f"first-paid-final-resume-{attempt}"
                    attempt += 1
        require(not os.path.lexists(self.output) and
                not os.path.lexists(self.output.with_name(self.output.name+"-shared.jsonl")), "previous Final output exists")
        self.child = None
        self.live_peers = []
        self.live_claim = self.shared_trace = None
        self.node_exits, self.worker_exits = [], []
        self.pair_sha256 = None
        self.first_sha256 = None
        self.checked = False
        self.series = None
        self.direct = "directService" in plan
        require(not self.direct or spec.get("selectedSeries") is True,"W10 requires a selected resident pair")
        if "selectedSeries" in spec:
            from tb1_selected_series import targets
            self.series = targets(plan, fresh=True)
            require(all(not os.path.lexists(self.ledger.parent/name)
                        for name in ("second-paid-final", "selected-pair.json", "first-selected.json",
                                     "mining-close.json", "suites/mining.json", "direct/second-job.json")), "previous series evidence")
            return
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

    def bind_short_launch(self, started):
        """Preserve the original combined setup/operation window for short CLI launches."""
        require(self.clock is None and "longRunLimits" not in self.plan, "different paid launch")
        self.clock = SessionClock(self.ledger, self.plan, self.digest, started)
        self.prepare_until = self.clock.until

    def check_inputs(self):
        raw = self.path.read_bytes()
        require(sha256(raw).hexdigest() == self.digest and json.loads(raw, object_pairs_hook=unique) == self.plan,
                "changed paid launch")
        ready_for_launch(self.ledger, self.plan, launch_digest=self.digest)

    def check_scope(self, pin, count):
        from t12_paid_replay import CANDIDATE, CANDIDATE_SHA
        model = CANDIDATE.read_bytes()
        require(sha256(model).hexdigest() == CANDIDATE_SHA, "different approved model profile")
        if self.clock and self.clock.long:
            scope(self.plan, pin, count, json.loads(model)["classId"])
            return
        require(pin["network"] == "devnet-1" and count == 8 and pin["genesis"] == self.plan["genesis"]
                and pin["modelJobCounts"] == {json.loads(model)["classId"]: 2}
                and pin["chainClockMode"] == "wall", "outside isolated two-job scope")
        source = pin["awardSource"]
        limit = unsigned(source["sessionMaxRequests"])
        require(0 < limit <= 3 and all(0 < unsigned(n) <= limit for n in source["maxRequests"]),
                "outside award request limit")

    def begin_market(self, snapshot):
        self.check_inputs()
        require(self.direct and self.series and self.child is None and self.clock.sealed
                and len(set(self.live_peers)) == 8, 'missing sealed W14 fleet')
        self.tick()
        self.stop = self.clock.begin(market=snapshot)

    def start(self, commands=None, checkpoint=None):
        from paid_autonomous_four import checked_file
        self.check_inputs()
        require(self.child is None and checked_file(self.plan["firstPaidFinal"]["reader"]) == self.fixture,
                "repeated or changed Final observer")
        if self.series:
            from tb1_selected_series import targets
            require(self.clock and (not self.clock.long or self.direct) and checkpoint and targets(self.plan, fresh=True) == self.series,
                    "changed or unbound short series")
            self.baseline = hash64(checkpoint['block'])
        elif not self.clock or not self.clock.resumed:
            require(not any(self.dirs[0].glob("original-*.jsonl")) and not any(self.dirs[1].glob("panel-*.jsonl")),
                    "previous worker journals")
        from t12_paid_final import ordinary_profile
        if not self.direct:
            ordinary_profile(self.path)
        self.tick()
        if self.clock:
            if self.clock.long:
                verify_quotes(self.plan, commands, self.clock.until, self.clock.resumed, checkpoint)
            self.check_inputs()
            self.stop = self.clock.begin()
        remaining = int(self.stop - time.monotonic())
        require(remaining > 0, "no time for Final observation")
        if self.series:
            from tb1_selected_series import target_digest
            command = [sys.executable, "-B", str(Path(__file__).with_name("tb1_selected_series.py")),
                       str(self.path), self.digest, str(self.ledger.parent), str(self.stop),
                       target_digest(self.series), self.baseline]
            if self.direct:
                from tb1_short_plan import _publish
                from paid_archive_file import read_public
                archive = self.ledger.parent/'launch.json'
                if not os.path.lexists(archive):
                    _publish(archive,self.path.read_bytes(),lambda _:None)
                require(sha256(read_public(archive.parent,archive.name,4<<20)).hexdigest() == self.digest,
                        'different W10 launch archive')
                self.opening_digest = sha256(self.ledger.read_bytes()).hexdigest()
                command.append(self.opening_digest)
        else:
            command = [*self.command, "--discover-seconds", str(remaining)]
        self.child = subprocess.Popen(command, stdout=subprocess.DEVNULL)
        return self.child

    def tick(self):
        if self.clock:
            self.clock.check()
        if self.child is None:
            if not self.clock or self.clock.operation is None:
                require(time.monotonic() < self.prepare_until, "paid preparation expired")
        else:
            require(time.monotonic() < self.stop, "paid session expired")
            if self.series and self.first_sha256 is None:
                self.observe_first()
            if self.direct and self.first_sha256 is not None and self.intake_sha256 is None:
                self.observe_intake()
            status = self.child.poll()
            if status is not None and not self.checked:
                path = self.output / "report.json"
                require(status == 0 and path.is_file() and not path.is_symlink(), "Final observation failed")
                if self.series:
                    self.check_pair()
                    self.checked = True
                    return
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
                self.live_claim = final["claim"]
                self.checked = True

    def direct_records(self,mark,pair=None,*,intake_sha256=None):
        from devnet_genesis_service import checked_snapshots
        from paid_archive_file import read_public
        def read(name,limit=4<<20,*,expected=None):
            raw = read_public(self.ledger.parent,name,limit)
            require(expected is None or sha256(raw).hexdigest()==expected, "changed direct evidence")
            return json.loads(raw,object_pairs_hook=unique)
        require(self.opening_digest == sha256(self.ledger.read_bytes()).hexdigest(), "changed initial ledger")
        scope = dict(self.series,launchSha256=self.digest,ledgerSha256=self.opening_digest,baseline=self.baseline)
        return checked_snapshots(read,scope,self.live_peers,mark,pair,intake_sha256=intake_sha256)

    def observe_first(self):
        """Report the first verified Final independently of successor eligibility."""
        from tb1_selected_series import _file
        path = self.ledger.parent / "first-selected.json"
        if not path.exists():
            return
        raw = _file(path, 8192)
        mark = json.loads(raw, object_pairs_hook=unique)
        if self.direct:
            first, = self.direct_records(mark)
            self.first_sha256 = sha256(raw).hexdigest()
            self.live_claim = first["claim"]
            print(json.dumps(dict(event="first-selected-final",claim=self.live_claim,finalBlock=first["finalBlock"],
                                  peers=8,qualification=False)),flush=True)
            return
        report = _file(self.output / "report.json", 4 << 20)
        doc = json.loads(report, object_pairs_hook=unique)
        final = doc["final"]
        peers = {node["peer"] for node in doc["fleet"]["nodes"]}
        require(mark["launchSha256"] == self.digest and mark["workerStart"] == self.baseline
                and mark["qualification"] is False and mark["reportSha256"] == sha256(report).hexdigest()
                and hash64(mark["claim"]) == final["claim"] == doc["workerReplay"]["claim"]
                and hash64(mark["finalBlock"]) == final["finalBlock"] and final["ordinaryPaidFinal"] is True
                and final["genesis"] == self.plan["genesis"] and doc["workerReplay"]["matchingRoots"] == 4
                and len(peers) == len(doc["fleet"]["nodes"]) == 4 and peers < set(self.live_peers),
                "different first selected Final")
        self.first_sha256 = sha256(raw).hexdigest()
        self.live_claim = mark["claim"]
        print(json.dumps(dict(event="first-selected-final", claim=mark["claim"], finalBlock=mark["finalBlock"],
                              peers=4, qualification=False)), flush=True)

    def observe_intake(self):
        """Read-only milestone. Only the Holder may authorize the second Job."""
        from devnet_genesis_service import INTAKE
        from paid_archive_file import read_public
        root = self.ledger.parent
        if not (root/INTAKE).exists():
            return
        raw = read_public(root,'first-selected.json',8192)
        require(sha256(raw).hexdigest()==self.first_sha256, 'changed initial Final marker')
        digest = sha256(read_public(root,INTAKE,32<<20)).hexdigest()
        accepted = self.direct_records(json.loads(raw,object_pairs_hook=unique),intake_sha256=digest)
        self.intake_sha256 = digest
        print(json.dumps(dict(event='second-job-accepted',job=accepted['job'],jobBlock=accepted['jobBlock'],
                              previousFinal=accepted['previousFinal'],peers=8,qualification=False)),flush=True)

    def check_pair(self):
        from tb1_selected_series import ordered, targets, verify_fleets, _file
        self.check_inputs()
        require(targets(self.plan) == self.series, "changed paid inputs")
        root = self.ledger.parent
        if self.first_sha256 is None:
            self.observe_first()
        require(sha256(_file(root/"first-selected.json", 8192)).hexdigest() == self.first_sha256,
                "changed first Final marker")
        pair_raw = _file(root/"selected-pair.json", 128 << 10)
        pair = json.loads(pair_raw, object_pairs_hook=unique)
        if self.direct:
            mark = json.loads(_file(root/"first-selected.json",8192),object_pairs_hook=unique)
            if self.intake_sha256 is None:
                self.observe_intake()
            require(self.intake_sha256 and pair['intakeSha256']==self.intake_sha256, 'changed second Job receipt')
            first,second = self.direct_records(mark,pair,intake_sha256=self.intake_sha256)
            self.pair_sha256 = sha256(pair_raw).hexdigest()
            print(json.dumps(dict(event='second-selected-final',claim=second['claim'],finalBlock=second['finalBlock'],
                                  previousFinal=first['finalBlock'],peers=8,qualification=False)),flush=True)
            return
        require(pair["scope"] == "two isolated paid Finals" and pair["qualification"] is False
                and pair["launchSha256"] == self.digest and pair["workerStart"] == self.baseline,
                "unbound paid series")
        reports = []
        for name, digest, claim, row in zip(("first-paid-final", "second-paid-final"), pair["reports"],
                                             pair["claims"], self.series, strict=True):
            raw = _file(root/name/"report.json", 4 << 20)
            report = json.loads(raw, object_pairs_hook=unique)
            final, replay, fleet = report["final"], report["workerReplay"], report["fleet"]
            require(sha256(raw).hexdigest() == digest and report["scope"] == "isolated paid Final only"
                    and final["ordinaryPaidFinal"] is True and hash64(claim) == final["claim"] == replay["claim"]
                    and replay["matchingRoots"] == 4 and final["winner"]["accepted"] == row["decision"]
                    and final["genesis"] == self.plan["genesis"] == fleet["checkpoint"]["genesis"]
                    and len(fleet["nodes"]) == len({node["peer"] for node in fleet["nodes"]}) == 4
                    and unsigned(final["slot"]) == row["slot"], "observed series differs from paid launch")
            reports.append(report)
        require(pair["selector"] == self.series[1]["selector"], "changed paid successor selector")
        milestone = json.loads(_file(root/"first-selected.json", 8192), object_pairs_hook=unique)
        require(milestone["reportSha256"] == pair["reports"][0] and self.live_claim == pair["claims"][0],
                "changed first Final after observation")
        ordered(*reports, selector=pair["selector"])
        verify_fleets(reports, pair["fleets"], self.live_peers)
        self.pair_sha256 = sha256(pair_raw).hexdigest()
