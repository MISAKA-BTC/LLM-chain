"""Synthetic proposal and independent test keys. No live votes, node or fee input."""
from copy import deepcopy
from hashlib import sha3_512
from itertools import combinations
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch

import testnet12_mad2_ballots as b
from testnet12_mad2_issuer import UNITS
try:
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
except ImportError:
    MLDSA87PrivateKey = None


@skipUnless(MLDSA87PrivateKey, "requires test ML-DSA-87 signing")
class Quorum(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.enterContext(patch.object(b, "ROOT", self.root))
        self.keys = [MLDSA87PrivateKey.generate() for _ in range(4)]
        self.table = bytes.fromhex("01"*8+"00000001") + b"".join(k.public_key().public_bytes_raw() for k in self.keys)
        self.raw = b.canonical(dict(mad2TermsHex=("14"*64+"00"*7+"01")+self.table.hex()))
        self.manifest = self.root/"manifest"
        self.manifest.write_bytes(self.raw)
        self.enterContext(patch.object(b, "SERVICE_SEATS", self.manifest))
        self.enterContext(patch.object(b.c, "SERVICE_MANIFEST", b.sha256(self.raw).hexdigest()))
        self.tip, self.anchor, self.commitment, self.registration = ("18"*64, "19"*64, "20"*64, "21"*64)
        self.authority, _, _ = b.roster(self.raw)
        self.proposal = dict(selectedTip=self.tip, selectedDaa=32100, nowDaa=32101,
                             proposalBlock=self.anchor, commitment=self.commitment,
                             generation=1, deadlineExclusive=32110, evidenceUntilExclusive=32174, authorityBlock=self.registration,
                             authority=self.authority)
        enrolled = dict(**self.authority, transactionId="23"*64, committeeConsent=dict(transactionId="24"*64))
        self.enterContext(patch.object(b.c, "lookup_packet", return_value=enrolled))
        self.enterContext(patch.object(b.c, "check_funded_enrollment"))
        self.enterContext(patch.object(b.c, "verify_proposal", side_effect=lambda _, peer: peer.proposal))
        pair = dict(releaseDaa=36160, matchedSeats=4, ownerSignaturesIndependentlyVerified=True, manifestSha256=b.c.SERVICE_MANIFEST,
                    enrollmentId="23"*64, consentId="24"*64)
        sample = dict(checkpoint=dict(block=self.tip, daa=32100),
                      nodes=[dict(peer=h, sink=self.tip, virtualDaa=32101) for h in b.HOSTS])
        self.live = dict(before=sample, after=deepcopy(sample), matchingPeers=4, matchedServices=4,
                         history=dict(phase="registered", registrationDaa=32069, serviceEnd=36096, registrationBlock=self.registration, pair=pair),
                         serviceObservations={unit: dict(unit=unit, activationDaa=32000, service=dict(peer=h)) for h, unit in UNITS.items()})
        self.peers = [SimpleNamespace(call=Mock(return_value=dict(p2pId=h)), proposal=deepcopy(self.proposal))
                      for h in b.HOSTS]
        self.calls = []

    def vote(self, slot):
        digest = b.message(self.commitment, self.anchor, True)
        return dict(slot=slot, signatureHex=self.keys[slot].sign(digest, b.SIGN).hex())

    def invoke(self, host, service, action, raw):
        self.assertEqual(action, "ballot")
        req = b.document(raw)
        self.assertEqual(host, b.HOSTS[req["slot"]])
        self.assertEqual(service["unit"], UNITS[host])
        self.assertEqual(req["tip"], self.tip)
        self.calls.append(host)
        return b.canonical(self.vote(req["slot"]))

    def collect(self, slots=(0, 2, 3), **extra):
        return b.collect(SimpleNamespace(db=self.root/"fixture"), self.peers, slots=slots, yes=True,
                         observe=extra.get("observe", lambda: self.live), invoke=extra.get("invoke", self.invoke))

    def test_all_distinct_quorums_and_carriers(self):
        for slots in combinations(range(4), 3):
            data = self.collect(slots)
            request = data["assembly"]
            votes = request["operation"]["votes"]
            self.assertEqual([r["slot"] for r in votes], list(slots))
            rows = b"".join(v["slot"].to_bytes(4, "big")+bytes.fromhex(v["signatureHex"]) for v in votes)
            wire = b"MAD2QC03"+self.table+bytes.fromhex(self.anchor)+b"\x01"+rows
            ballot = sha3_512(b.SIGN+bytes.fromhex(self.commitment+self.anchor+"01")).digest()
            self.assertEqual(b.expected_wire(self.raw, request), (sha3_512(b.QUORUM+ballot+rows).hexdigest(), wire.hex()))
            self.assertEqual(len(wire), 24346)

    def test_seat_or_decision_substitution(self):
        req = self.collect()["assembly"]
        for k, v in (("yes", False), ("yes", 1), ("anchor", self.tip), ("expectedCommitment", self.anchor)):
            self.assertRaises(ValueError, b.verify_quorum, self.raw, dict(req, **{k: v}))
        votes = req["operation"]["votes"]
        for rows in (votes[:2], votes[::-1], [votes[0]]*3, [votes[0], votes[1], dict(votes[0], slot=3)]):
            self.assertRaises(ValueError, b.verify_quorum, self.raw, dict(req, operation=dict(action="assemble", votes=rows)))

    def test_no_request_for_wrong_enrollment_or_clock(self):
        for phase in ("boundary_only", "awaiting_child_of_crossing", "original"):
            with patch.dict(self.live["history"], phase=phase):
                self.assertRaises(ValueError, self.collect)
        with patch.dict(self.live["history"]["pair"], ownerSignaturesIndependentlyVerified=False):
            self.assertRaises(ValueError, self.collect)
        for k, v in (("nowDaa", 32102), ("authorityBlock", self.tip), ("commitment", self.anchor)):
            with patch.dict(self.peers[-1].proposal, {k: v}):
                self.assertRaises(ValueError, self.collect)
        self.peers[-1].call.return_value = dict(p2pId=b.HOSTS[0])
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_no_substitution_for_lost_reply_or_replaced_service(self):
        def missing(host, *args):
            if host == "Host95":
                raise TimeoutError
            return self.invoke(host, *args)
        self.assertRaises(TimeoutError, self.collect, invoke=missing)
        self.assertNotIn("seat5", self.calls)
        moved = deepcopy(self.live)
        moved["serviceObservations"][UNITS["IBM"]]["service"]["importEpoch"] = 2
        for count in (1, 2):
            snapshots = iter([self.live]*count + [moved])
            self.calls.clear()
            self.assertRaises(ValueError, self.collect, observe=lambda: next(snapshots))
            self.assertEqual(len(self.calls), 0 if count == 1 else 3)

    def test_local_slot_three_uses_ballot_host_and_immutable_native_record(self):
        candidate = self.root / "candidate"
        candidate.write_bytes(b.canonical(dict(descriptor="33"*64)))
        self.enterContext(patch.object(b.c, "CANDIDATE", b.sha256(candidate.read_bytes()).hexdigest()))
        req = dict(slot=3, tip=self.tip, anchor=self.anchor, registration=self.registration, yes=True,
                   commitment=self.commitment, generation=1, deadline=32110)
        latest = dict(state="VOTING", anchor=self.anchor, generation=1, deadlineExclusive=32110)
        model = dict(model=b.c.CLASS, pendingAdmissionAuthority=dict(self.authority, block=self.registration),
                     pendingAdmissionOpening=dict(descriptor="33"*64, artifactRoot=b.c.INVENTORY),
                     latestProposal=latest, stopped=False, latestEvidenceUntilExclusive=32174)
        report = dict(model=model, selectedDaa=32100, nowDaa=32101)
        self.enterContext(patch.object(b.c, "selected_admission", return_value=(self.tip, report)))
        path = b.journal_path(self.authority["rosterMarker"], 1, 3)
        saved = path.with_suffix(".sig")
        key = self.root/"seat3-fixture.secret.json"
        key.write_bytes(b"dummy")
        key.chmod(0o600)
        row = self.vote(3)

        def sign(cmd, **kwargs):
            self.assertEqual(cmd[-4:], ["--slot", "3", "--directory", str(self.root)])
            if not path.exists():
                path.write_bytes(b.message(self.commitment, self.anchor, True))
                saved.write_bytes(bytes.fromhex(row["signatureHex"]))
                for p in (path, saved):
                    p.chmod(0o600)
            return b.canonical(row)

        command = self.enterContext(patch.object(b.subprocess, "check_output", side_effect=sign))
        cli = SimpleNamespace(first={"activation_daa":32000}, pinned_command=lambda name, tip: [name, tip])
        args = (None, cli, req, self.manifest, candidate)
        self.assertRaises(ValueError, b.sign_local, "seat7", *args)
        with patch.dict(report, nowDaa=32110):
            self.assertRaises(ValueError, b.sign_local, "Host95", *args)
        with patch.dict(model, latestEvidenceUntilExclusive=32173):
            self.assertRaisesRegex(ValueError, "evidence deadline", b.sign_local, "Host95", *args)
        for changed in [("ab"*64, report), (self.tip, dict(report, nowDaa=32110)),
                        (self.tip, dict(report, model=dict(model, stopped=True)))]:
            with patch.object(b.c, "selected_admission", side_effect=[(self.tip, report), changed]):
                self.assertRaisesRegex(ValueError, "changed before ballot", b.sign_local, "Host95", *args)
            self.assertFalse(path.exists() or saved.exists())
        command.assert_not_called()
        for _ in range(2):
            self.assertEqual(b.document(b.sign_local("Host95", *args)), row)
        with patch.dict(req, yes=False):
            self.assertRaisesRegex(ValueError, "conflicting", b.sign_local, "Host95", *args)
        path.unlink()
        self.assertRaisesRegex(ValueError, "missing original", b.sign_local, "Host95", *args)
        self.assertEqual(command.call_count, 2)

    def test_funded_packet_must_contain_the_original_quorum(self):
        outcome = self.collect()
        request = outcome["assembly"]
        marker, payload = b.expected_wire(self.raw, request)
        checked = self.root/"request"
        checked.write_bytes(b.canonical(request))
        cli = SimpleNamespace(first={"activation_daa": 32000}, pinned_command=lambda name, tip: [name, tip])
        opening = outcome["proposal"]
        review = dict(reviewDaa=32100, selectedParent=self.registration)
        fault = None

        def fund(command, **kwargs):
            self.assertEqual(command[0], "prepare-mad2-model-quorum")
            tx = dict(inputs=[dict(signatureScript="01")], payload=payload+"00" if fault == "body" else payload)
            envelope = dict(genesis=b.c.TESTNET12_GENESIS, pinned_block=self.tip,
                            source_parent=self.registration, transactions=[tx])
            Path(command[-1]).write_bytes(b.canonical(envelope))
            return SimpleNamespace(stdout=b.canonical(dict(review, point=self.registration, transactionId="39"*64,
                transactions=[tx], decisionMarker=self.tip if fault == "marker" else marker, deadlineExclusive=32110)))

        self.enterContext(patch.object(b.c.subprocess, "run", side_effect=fund))
        args = (cli, "vote", self.tip, self.manifest, None, checked, review, request, opening)
        self.assertEqual(b.c.funded_model_packet(*args)["decisionMarker"], marker)
        for fault in ("body", "marker"):
            self.assertRaisesRegex(ValueError, "three verified votes", b.c.funded_model_packet, *args)

    def test_first_vote_deadline_and_evidence_boundary(self):
        self.assertEqual(b.model_window(32000, 36096), 36160)
        for deadline in (True, 32000, 36097, 2**64):
            self.assertRaises(ValueError, b.model_window, 32000, deadline)
        self.assertRaises(ValueError, b.model_window, 2**64-4160, 2**64-64)
        for row, change in ((self.live["history"], dict(serviceEnd=36097)),
                            (self.live["history"]["pair"], dict(releaseDaa=36159)),
                            (self.live["serviceObservations"][UNITS["Host95"]], dict(activationDaa=32001)),
                            (self.live["history"], dict(registrationDaa=32102))):
            with patch.dict(row, change):
                self.assertRaisesRegex(ValueError, "first service dates", self.collect)
        for peer in self.peers:
            peer.proposal["evidenceUntilExclusive"] = 32173
        self.assertRaisesRegex(ValueError, "evidence deadline", self.collect)
        self.assertFalse(self.calls)
