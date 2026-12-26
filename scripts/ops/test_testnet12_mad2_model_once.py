"""One-stage model sessions with isolated signing keys, fake services and simulated chain."""
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch

import test_testnet12_mad2_model_dispatch as fixture
import test_testnet12_mad2_once as enrollment
import test_testnet12_mad2_transport as transport
from testnet12_mad2_once_fleet import Attempt, canonical, connect, document, worker
import testnet12_mad2_once_fleet as fleet


class ModelOnce(TestCase):
    def setUp(self):
        setup = self.setup = enrollment.Once()
        setup.setUp()
        self.addCleanup(setup.doCleanups)
        self.model = dict(stage="vote", registration="13"*64, deadline=32120, anchor="b1"*64,
                          commitment="75"*64, yes=False, generation=1, slots=[0, 1, 3])
        self.request = {k: v for k, v in self.model.items() if k not in ("stage", "slots")}
        self.request.update(slot=3, tip=enrollment.TIP)

    def test_prepared_seat_does_not_follow_bond_custody(self):
        for holder, i in (("seat7", 3), ("Host95", 2), ("IBM", False), ("seat7", 2)):
            self.assertRaises(ValueError, worker.route, **self.setup.config(holder, "ballot", i), model=self.model)
        for bad in (dict(yes=1), dict(slots=[0, 1, 1]), dict(slots=[0, True, 3]),
                    dict(slots=[0, 1]), dict(slots=[0, 1, 2, 3]), dict(stage="proposal"), dict(generation=True)):
            self.assertRaises(ValueError, worker.model_routes, dict(self.model, **bad))

    def test_worker_rejects_changed_ballot_before_signing(self):
        setup = self.setup
        setup.cfg = dict(setup.config("Host95", "ballot", 3), model=self.model)
        with patch.object(worker, "IntegratedReview") as review, patch.object(worker.endpoint.issuer, "execute") as call:
            review.return_value.first = setup.cfg["expected"]
            for bad in (dict(yes=True), dict(slot=1), dict(registration="ab"*64), dict(deadline=32121),
                        dict(commitment="be"*64), dict(generation=2), dict(anchor="c0"*64)):
                raw = canonical(dict(self.request, **bad))
                self.assertRaises(ValueError, setup.serve, worker.frame(setup.key, raw))
            call.assert_not_called()
            call.return_value = b"test"
            self.assertEqual(setup.serve(worker.frame(setup.key, canonical(self.request))), b"test")
            call.assert_called_once()

    def prior(self, attempt, model, ibm):
        req = dict(stage=model["stage"], registration=model["registration"], deadline=model["deadline"],
                   tip=enrollment.TIP, acceptedChild=model.get("anchor", model["registration"]))
        attempt.channels[worker.PRIOR].send.return_value = canonical(fixture.d.prior_reply(req))
        attempt.invoke("IBM", ibm, "model-prior", canonical(req))

    def test_unchecked_or_different_predecessor_blocks_the_ballot(self):
        ibm = self.setup.expected[fleet.UNITS["IBM"]]
        for failure in ("missing", "changed", "invalid reply"):
            channels = {k: Mock() for k in worker.model_routes(self.model)}
            a = Attempt(channels, self.setup.expected, model=self.model)
            sign = channels["Host95", "ballot", 3]
            if failure != "missing":
                req = dict(stage="vote", registration=self.model["registration"], deadline=32120,
                           tip=enrollment.TIP, acceptedChild=self.model["anchor"] if failure == "invalid reply" else "de"*64)
                channels[worker.PRIOR].send.return_value = b"{}"
                self.assertRaises(ValueError, a.invoke, "IBM", ibm, "model-prior", canonical(req))
            self.assertRaises(ValueError, a.invoke, "Host95", self.setup.expected[fleet.UNITS["Host95"]],
                              "ballot", canonical(self.request))
            sign.send.assert_not_called()

    def test_controller_rejects_missing_or_replaced_signatures(self):
        vote = dict(stage="vote", tip=enrollment.TIP, deadline=32120, registration=self.model["registration"])
        ibm = self.setup.expected[fleet.UNITS["IBM"]]
        for missing in (True, False):
            votes = []
            channels = {k: Mock() for k in worker.model_routes(self.model)}
            pay = channels[worker.FEES]
            a = Attempt(channels, self.setup.expected, model=self.model)
            self.prior(a, self.model, ibm)
            for i in self.model["slots"]:
                host = fleet.HOSTS[i]
                row = dict(slot=i, signatureHex="ef"*4627)
                votes.append(row)
                if missing and i == 3:
                    continue
                channels[host, "ballot", i].send.return_value = canonical(row)
                a.invoke(host, self.setup.expected[fleet.UNITS[host]], "ballot", canonical(dict(self.request, slot=i)))
            if not missing:
                votes[1]["signatureHex"] = "cc"*4627
            terms = dict(anchor=self.model["anchor"], expectedCommitment=self.model["commitment"], yes=False,
                         operation=dict(action="assemble", votes=votes))
            self.assertRaises(ValueError, a.invoke, "IBM", ibm, "model-fees", canonical(dict(vote, terms=terms, priorSha256=a.prior_sha256)))
            pay.send.assert_not_called()
            self.assertTrue(a.failed)

    def test_payment_and_dispatch_must_match(self):
        model = dict(stage="proposal", registration="13"*64, deadline=32120, proposalId="25"*64)
        req = dict(stage="proposal", registration="13"*64, deadline=32120, tip=enrollment.TIP,
                   terms=dict(proposalId="25"*64, deadlineExclusive=32120))
        ibm = self.setup.expected[fleet.UNITS["IBM"]]
        for diff in (None, dict(parent="23"*64), dict(tip="22"*64)):
            channels = {k: Mock() for k in worker.model_routes(model)}
            send = channels[worker.DISPATCH]
            a = Attempt(channels, self.setup.expected, model=model)
            self.prior(a, model, ibm)
            if diff:
                a.invoke("IBM", ibm, "model-fees", canonical(dict(req, priorSha256=a.prior_sha256)))
            changed = dict(req, **(diff or {}))
            dispatch = dict(payment=changed, tip=changed["tip"])
            self.assertRaises(ValueError, a.invoke, "IBM", ibm, "model-dispatch", canonical(dispatch))
            send.send.assert_not_called()

    @skipUnless(fixture.fixture.MLDSA87PrivateKey, "requires isolated ML-DSA-87 keys")
    def test_separate_attempts_from_proposal_through_vote(self):
        ctrl = fixture.ModelDispatch()
        self.addCleanup(ctrl.doCleanups)
        ctrl.setUp()
        ctrl.setup_controller()
        f = ctrl.f
        live = ctrl.full_view
        setup = self.setup
        for pins in setup.pins.values():
            pins["prior"]["profile"] = "32"*32

        def observe():
            row = live()
            for host, unit in fleet.UNITS.items():
                row["serviceObservations"][unit].update(transport.service(host, setup.pins[host]))
            return row

        ctrl.full_view = observe
        original = ctrl.invoke
        opened = []

        def start(session, files, cfg):
            def send(raw):
                worker.check_model(cfg["model"], cfg["action"], cfg["slot"], document(raw))
                return original(cfg["host"], cfg["expected"], cfg["action"], raw)
            ch = Mock(send=send)
            opened.append(ch)
            return ch

        def stage(model, **kwargs):
            observed = Mock(side_effect=observe)
            with patch.object(fleet.transport, "sources", return_value={}), patch.object(fleet, "Once", side_effect=start), \
                    connect("x", setup.sessions, setup.pins, observe()["serviceObservations"], model=model) as a, \
                    patch.object(ctrl, "invoke", a.invoke):
                result = ctrl.advance(model["stage"], observe=observed, **kwargs)
                self.assertTrue(result["inboxInstalled"])
                self.assertFalse(result["acceptanceConfirmed"])
                self.assertEqual(a.done, worker.model_routes(model))
                self.assertFalse(a.channels)
                self.assertEqual(observed.call_count, 5 if model["stage"] == "proposal" else 8)

        stage(dict(stage="proposal", registration=f.reg, deadline=f.terms["deadlineExclusive"],
                   proposalId=f.terms["proposalId"]), proposal_terms=f.terms)
        self.assertEqual(len(opened), 3)
        self.assertFalse(ctrl.voted)
        proposal = fixture.budget.lookup_packet(f.db, "proposal")
        f.accept_proposal(proposal)
        ctrl.pointer.write_bytes(bytes.fromhex(proposal["templateParent"]+f.parent))
        model = dict(self.model, anchor=f.parent, commitment=proposal["commitment"], slots=[0, 2, 3], yes=True)
        stage(model, slots=model["slots"], yes=True, peers=ctrl.readers)
        self.assertEqual(len(opened), 9)
        self.assertEqual(sorted(ctrl.voted), model["slots"])
        self.assertEqual(len(f.native_calls), 2)
        for ch in opened:
            ch.close.assert_called_once()
        f.accept_decision(proposal, fixture.budget.lookup_packet(f.db, "vote"), True)
        self.assertTrue(f.audit()["candidateMiningAuthorized"])
