"""Synthetic five-observer results, never used as operating evidence."""
from hashlib import sha256
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import devnet_suites as suites
import tb1_session as session
import test_tb1_session as fixture
from test_devnet_tb1_handover import h


class Integrated(unittest.TestCase):
    def setUp(self):
        f = self.fixture = fixture.Session()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.out = f.root/"closed.json"
        self.opening = f.path
        (f.root/"suites").mkdir()
        f.data["launchSha256"] = "3"*64
        f.audit(ready=True)
        self.open_hash = sha256(f.path.read_bytes()).hexdigest()
        self.files = {}
        for name, spec in f.data["suites"].items():
            common = {k: f.data[k] for k in ("session", "profile", "commit", "binarySha256")}
            self.files[name] = dict(common, kind=suites.KIND, suite=name, ledgerSha256=self.open_hash,
                                    genesis=h(5), peers=[str(i) for i in range(8)], activeMs=[100, 500], observations={})

    def add(self, case, **kwargs):
        f = self.fixture
        f.attach(case, **kwargs)
        doc = f.artifacts[case]
        doc.update(mode="live")
        if case in suites.SIGNALS:
            doc["signals"] = {k: dict(mode="live", source=doc["sources"][0]["path"], ok=True)
                              for k in suites.SIGNALS[case].split()}
        owner, = [name for name, spec in f.data["suites"].items() if case in spec["cases"]]
        self.files[owner]["observations"][case] = doc
        return doc

    def close(self, *, interrupted=False):
        for name, doc in self.files.items():
            self.fixture.pin("suites/"+name+".json", doc)
        return suites.collect(self.opening, self.out, interrupted=interrupted, trace=getattr(self, "trace", None))

    def add_clock(self, sample, *, seconds=43200, resumed=False, workers=()):
        from tb1_paid_limits import NS, _save, _json
        root = self.fixture.root
        folder = root/"paid-session-clock"
        folder.mkdir()
        anchor = dict(session="unit", launchSha256="3"*64, sessionSeconds=43200, genesis=h(5))
        op = dict(anchor, monotonicNs=100_000_000, wallNs=NS)
        end = dict(anchor, operationSha256=sha256(_json(op)).hexdigest(), nodes=[None]*8, firstFinalObserved=True, resumed=resumed, workers=list(workers),
                   observedWallNs=NS + seconds*NS, elapsedNs=seconds*NS, monotonicElapsedNs=seconds*NS)
        for name, data in (("operation.json", op), ("elapsed-43200.json", end)):
            _save(folder/name, data)
            file = "paid-session-clock/"+name
            sample["sources"].append(dict(path=file, sha256=suites.matrix.evidence_digest(root, file)))

    def test_next_job_alone_does_not_establish_reinvestment(self):
        point = dict(transactionId=h(200), index=3)
        row = self.add("C05", job=h(1), nextJob=h(2), nextJobAccepted=True,
                       settledOutput=point, reinvestedInput=point)
        self.add_clock(row)
        self.assertIn("C05", self.close()["groups"]["PARTIAL"])

    def test_wrong_award_rejects_payment_without_a_next_job(self):
        self.add("C01", **fixture.final(1), naturalAward=True, awardBlock=h(100))
        self.add("C03", mature=True, settledOutput=dict(transactionId=h(200),index=3), awardBlock=h(101))
        self.assertEqual(self.close()["groups"]["FAIL"], ["C03"])

    def test_foreign_award_cannot_back_an_otherwise_matching_spend(self):
        self.populate()
        self.fixture.artifacts["C03"]["awardBlock"] = h(101)
        groups = self.close()["groups"]
        self.assertIn("C03", groups["FAIL"])
        self.assertIn("C05", groups["PARTIAL"])
        self.assertIn("C01", groups["PASS"])

    def test_clock_must_follow_original_deadline(self):
        point = dict(transactionId=h(200), index=3)
        row = self.add("C05", job=h(1), nextJob=h(2), nextJobAccepted=True,
                       settledOutput=point, reinvestedInput=point)
        self.add_clock(row, seconds=43199)
        self.assertIn("C05", self.close()["groups"]["FAIL"])

    def test_resumption_cannot_count_as_continuous_operation(self):
        point = dict(transactionId=h(200), index=3)
        row = self.add("C05", job=h(1), nextJob=h(2), nextJobAccepted=True,
                       settledOutput=point, reinvestedInput=point)
        self.add_clock(row, resumed=True)
        self.assertIn("C05", self.close()["groups"]["FAIL"])

    def populate(self):
        paid = fixture.final
        first = paid(1)
        pair = [first, dict(paid(2), previousFinal=first["finalBlock"])]
        for row in pair:
            row["peers"] = {str(n): [row["claim"], row["finalBlock"]] for n in range(8)}
        point = dict(transactionId=h(200), index=3)
        rollback = dict(assetsBefore=h(1), assetsRestored=h(1), oldTip=h(2), newTip=h(3), doubleSpends=0)
        terms = dict(A05=dict(finals=pair), A13=rollback, C06=rollback,
                     A09=dict(generations=[dict(generation=i, assignment=h(i), predecessor=h(i-1) if i>1 else None,
                                            accepted=True, registrations=4, nextPrepared=True) for i in range(1,8)]),
                     B01=dict(paidModels=[dict(paid(i), model=h(i+50), activeMs=[101,199]) for i in range(1,7)],
                              marketActiveMs=[125,160]),
                     B06=dict(paid(4), activeBftSeats=0, previouslyAuthorized=True, votingDisabled=True),
                     C01=dict(first, naturalAward=True, awardBlock=h(100)),
                     C03=dict(mature=True, settledOutput=point, awardBlock=h(100)),
                     C05=dict(job=h(1), nextJob=h(2), nextJobAccepted=True, settledOutput=point, reinvestedInput=point))
        for case in self.fixture.rows:
            self.add(case, **terms.get(case, {}))
        self.add_clock(self.fixture.artifacts["C05"])
        self.regression = dict(kind="devnet-regression-v1", ledgerSha256=self.open_hash, exitCode=0,
                               runner="unittest", log="regression.log", tests={},
                               **{k:self.fixture.data[k] for k in ("session","profile","commit","binarySha256")})
        raw = b"test_limit (limits.test_limit) ... ok\ntest_fee (rewards.test_fee) ... ok\nRan 2 tests in 1.2s\nOK\n"
        (self.fixture.root/"regression.log").write_bytes(raw)
        self.regression["logSha256"] = sha256(raw).hexdigest()
        for case, test in (("D05","limits.test_limit"),("C04","rewards.test_fee")):
            self.regression["tests"][case] = {suites.REGRESSION[case]:[test]}
        self.bind_regression()

    def bind_regression(self):
        manifest = self.fixture.pin("regression.json",self.regression)
        for case in ("C04","D05"):
            row = self.fixture.artifacts[case]
            row["signals"][suites.REGRESSION[case]].update(mode="regression",source="regression.json")
            row["sources"][1:] = [manifest, dict(path="regression.log",sha256=self.regression["logSha256"])]

    def test_foreign_regression_is_not_live_or_same_candidate(self):
        self.populate()
        self.regression["commit"] = "7"*40
        self.bind_regression()
        self.assertEqual(self.close()["groups"]["FAIL"], ["C04","D05"])

    def test_wrong_subcheck_does_not_erase_other_results(self):
        self.populate()
        self.regression["tests"]["D05"]["rollingLimit"] = ["unrun"]
        self.bind_regression()
        self.assertEqual(self.close()["groups"]["FAIL"], ["D05"])

    def test_regression_cannot_prove_live_event(self):
        self.populate()
        self.fixture.artifacts["D05"]["signals"]["burn"]["source"] = "regression.log"
        self.assertEqual(self.close()["groups"]["FAIL"], ["D05"])

    def test_libtest_regression(self):
        from devnet_regression import passed_tests
        raw = (b"test check::fee ... ok\ntest check::ignored ... ignored\n"
               b"test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.02s\n")
        self.assertEqual(passed_tests(raw,"libtest"),{"check::fee"})
        self.assertEqual(passed_tests(raw.replace(b"... ok",b"... timing=1s\nok"),"libtest"),{"check::fee"})
        with self.assertRaises(ValueError):
            passed_tests(raw.replace(b"... ok",b"... missing"),"libtest")
        for value in (raw.replace(b"1 passed",b"2 passed"),raw.replace(b"0 failed",b"1 failed"),raw[:30]):
            with self.assertRaises(ValueError):
                passed_tests(value,"libtest")

    def test_missing_live_suite_means_incomplete_overlap(self):
        self.populate()
        del self.files["recovery"]
        self.assertIn("B01",self.close()["groups"]["PARTIAL"])


    def direct(self, *, change=None, labels=False):
        import devnet_genesis_service as direct
        f = self.fixture
        f.data["directGenesis"] = h(5)
        f.audit(ready=True)
        self.open_hash = sha256(self.opening.read_bytes()).hexdigest()
        for suite in self.files.values():
            suite["ledgerSha256"] = self.open_hash
        self.populate()
        (f.root/"direct").mkdir()
        common = dict(genesis=h(5),launchSha256=f.data["launchSha256"],ledgerSha256=self.open_hash)
        from test_tb1_selected_series import direct_history
        start_doc,resident,history = direct_history(common)
        if labels:
            start_doc['peerIds'] = {'seat-'+p:p for p in start_doc['peers']}
            start_doc['peers'] = {label:start_doc['peers'][p] for label,p in start_doc['peerIds'].items()}
            history['scope']['peers'] = list(start_doc['peers'])
        peers = start_doc['peers']
        chain = f.artifacts["A09"]["generations"]
        for g in chain:
            g["startKind"] = "direct" if g["generation"] == 1 else "normal"
        pair = f.artifacts["A05"]["finals"]
        rows = direct.native_series(history,start_doc,resident,history['scope'],list(history['observers']),2)
        for j,row in zip(pair,rows,strict=True):
            j.update(row)
        for name in ("A02","A03","A04"):
            f.artifacts[name].update({k:pair[0][k] for k in ('job','claim','finalBlock')})
        edges = history['selected']['blocks']
        if change:
            change(peers,chain,pair,edges)
        start = f.pin(direct.START,start_doc)
        f.artifacts["A05"]["sources"].append(f.pin(direct.RESIDENT,resident))
        for key in direct.CASES:
            f.artifacts[key]["sources"].append(start)
            f.artifacts[key]["assignment"] = h(1)
        f.artifacts["A05"]["sources"].append(f.pin(direct.HISTORY,history))

        self.market_trace()

    def market_trace(self, short=0, late=0):
        from tb1_paid_limits import NS, _load
        from devnet_shared_trace import ROWS
        root = self.fixture.root
        op = _load(root/"paid-session-clock/operation.json")
        peers = [str(i) for i in range(8)]
        end = op['monotonicNs'] + 43200*NS
        head = dict(operation=op, peers=peers, session=op["session"], launchSha256=op["launchSha256"],
                    untilNs=end, wallStopNs=op['wallNs']+43200*NS, genesis=op['genesis'],
                    qualification=False, ledgerSha256=self.open_hash, models=[h(51)])
        nodes = [dict(peer=p,genesis=op['genesis'],importEpoch=0) for p in peers]
        samples = [head]
        for i in range(361):
            now = op['monotonicNs']+120*i*NS
            wall = op['wallNs']+120*i*NS
            listing = dict(model=h(51),openedMs=100,elapsedMs=120000*i-(short if i==360 else 0))
            samples.append(dict(startedNs=now-1 if i else now,observedNs=now+(late if i==360 else 0),
                                startedWallNs=wall,observedWallNs=wall,observers=nodes,
                                values=dict(tip=h(i+1),listing=listing)))
        samples.append(dict(stoppedNs=end+50,counts={k:361 if f in ('listing','tip') else 0 for k,(f,*_) in ROWS.items()}))
        raw = b''.join(json.dumps(s).encode()+b'\n' for s in samples)
        (root/'synthetic.jsonl').write_bytes(raw)
        self.trace = dict(path='synthetic.jsonl',sha256=sha256(raw).hexdigest())

    def test_short_observation_cannot_be_rounded_up_by_a_receipt(self):
        self.direct()
        self.market_trace(short=1)
        self.assertEqual(self.close()["groups"]["FAIL"],["D05"])

    def test_late_market_sample_invalidates_360th_period(self):
        self.direct()
        self.market_trace(late=1)
        self.assertEqual(self.close()["groups"]["FAIL"],["D05"])

    def test_direct_term_pair_and_six_ordinary_handovers(self):
        self.direct()
        self.assertTrue(self.close()["allReportedPass"])
        closed = json.loads(self.out.read_bytes())
        del closed["directGenesis"]
        self.out.write_text(json.dumps(closed))
        with self.assertRaises(ValueError):
            session.audit(self.out,complete=True)

    def test_direct_labels_use_observed_ids_for_every_suite(self):
        self.direct(labels=True)
        self.assertTrue(self.close()["allReportedPass"])

    def test_direct_pair_rejects_foreign_first_claim(self):
        self.direct()
        self.fixture.artifacts["A04"]["claim"] = h(701)
        self.assertEqual(self.close()["groups"]["FAIL"],["A05"])

    def test_direct_pair_rejects_successor(self):
        self.direct(change=lambda peers,chain,pair,edges: pair[1].update(assignment=h(2)))
        self.assertEqual(self.close()["groups"]["FAIL"],["A05"])

    def test_direct_pair_rejects_earlier_registration(self):
        def early(peers,chain,pair,edges):
            pair[1].update(jobBlock=pair[0]["jobBlock"])
        self.direct(change=early)
        self.assertEqual(self.close()["groups"]["FAIL"],["A05"])

    def test_direct_pair_rejects_reused_release(self):
        self.direct(change=lambda peers,chain,pair,edges: pair[1].update(panelRelease=pair[0]["panelRelease"]))
        self.assertEqual(self.close()["groups"]["FAIL"],["A05"])

    def test_direct_pair_rejects_history_gap(self):
        self.direct(change=lambda peers,chain,pair,edges: edges.pop(2))
        self.assertEqual(self.close()["groups"]["FAIL"],["A05"])

    def test_direct_recovery_does_not_count_as_rotation(self):
        self.direct(change=lambda peers,chain,pair,edges: chain[3].update(startKind="recovery"))
        self.assertEqual(self.close()["groups"]["FAIL"],["A09"])

    def test_direct_start_requires_eight_matching_views(self):
        self.direct(change=lambda peers,chain,pair,edges: peers["7"].update(root=h(45)))
        self.assertEqual(self.close()["groups"]["FAIL"],["A01","A02","A03","A04","A05","A09"])

    def test_all_cases_from_five_files(self):
        self.populate()
        report = self.close()
        self.assertEqual(report["overlapMs"], [125, 160])
        self.assertEqual(len(report["suites"]), 5)
        self.assertEqual(sum(len(s["cases"]) for s in report["suites"].values()), 52)
        self.assertTrue(all(s["passed"] for s in report["suites"].values()))
        self.assertTrue(report["allReportedPass"] and report["requiresEvidenceReview"])
        self.assertFalse(report["activationAuthorized"])
        self.assertEqual(report, session.audit(self.out, complete=True))
        self.assertEqual(self.open_hash, sha256(self.opening.read_bytes()).hexdigest())
        with self.assertRaises(ValueError):
            self.close()
        self.fixture.pin("suites/rewards.json", {})
        with self.assertRaises(ValueError):
            session.audit(self.out, complete=True)

    def test_disjoint_fleet_windows_cannot_be_added(self):
        self.populate()
        self.files["market"]["activeMs"] = [200, 800]
        result = self.close()
        self.assertEqual(result["groups"]["FAIL"], ["B01"])
        self.assertFalse(result["allReportedPass"])

    def test_foreign_fleet_rejected(self):
        self.populate()
        self.files["recovery"]["peers"][7] = "other"
        self.assertEqual(self.close()["groups"]["FAIL"], ["B01"])

    def test_ledger_does_not_drop_rows_on_bad_parity(self):
        self.populate()
        self.fixture.artifacts["D11"]["index"] = "absent.json"
        result = self.close()
        self.assertEqual(result["groups"]["FAIL"], ["D11"])
        self.assertEqual(len(result["groups"]["PASS"]), 45)

    def test_missing_failure_and_one_raw_trace_for_multiple_rows(self):
        a, b = self.add("A01"), self.add("A02")
        b["sources"] = a["sources"]
        for signal in b["signals"].values():
            signal["source"] = a["sources"][0]["path"]
        self.add("D05")["cycles"] = 359
        self.add("C01", **fixture.final(1), naturalAward=True, awardBlock=h(100))["signals"]["naturalAward"]["mode"] = "regression"
        self.add("A09")["mode"] = "regression"
        self.add("C06", assetsBefore=h(2), assetsRestored=h(1), oldTip=h(2), newTip=h(3), doubleSpends=0)
        self.add("A05", finals=[fixture.final(1)])
        self.add("B01", paidModels=[dict(fixture.final(i), model=h(i+50), activeMs=[i,i+1]) for i in range(1,7)],
                 marketActiveMs=[1,10])
        result = self.close()
        self.assertEqual(result["groups"]["PASS"], ["A01", "A02"])
        self.assertEqual(result["groups"]["FAIL"], ["A05", "A09", "B01", "C01", "C06", "D05"])
        self.assertIn("D05", result["suites"]["combined"]["pending"])
        self.assertEqual(len(result["tb1"]["NOT_RUN"]), 6)
        self.fixture.pin("A01-raw.json", {"changed":True})
        with self.assertRaises(ValueError):
            session.audit(self.out, close=True)

    def test_different_launch_and_interruption(self):
        self.add("A01")
        self.add("C04")
        self.files["mining"]["ledgerSha256"] = "0"*64
        report = self.close(interrupted=True)
        self.assertIn("A01", report["groups"]["BLOCKED"])
        self.assertEqual(report["groups"]["PASS"], [])

    def test_absent_observers_are_not_success(self):
        report = suites.collect(self.opening, self.out)
        self.assertEqual(len(report["groups"]["NOT_RUN"]), 46)
        self.assertFalse(any(row["passed"] for row in report["suites"].values()))
        with self.assertRaises(ValueError):
            suites.collect(self.out, self.out.with_name("second.json"))
