"""Synthetic ledger and local journal tests only. No live worker is involved."""
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
from contextlib import redirect_stdout
from io import StringIO

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t13_reinvestment as audit
from test_t13_payment_reuse import RUN, MODEL, ServiceObserver, receipt_bytes, fixtures, h, reuse


def key(n):
    return bytes.fromhex(h(n))


def u32(n):
    return struct.pack("<I", n)


def u64(n):
    return struct.pack("<Q", n)


def vector(data):
    return u32(len(data)) + data


def digest(data):
    return hashlib.blake2b(data).digest()


def credentials(root):
    """Independent wire fixture. Only synthetic in-memory keys are used."""
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey

    def owner(n):
        keypair = MLDSA87PrivateKey.from_seed_bytes(bytes([n])*32)
        vk = keypair.public_key().public_bytes_raw()
        return keypair, vk.hex(), hashlib.blake2b(vk, key=b"kaspa-pq-v2/address/mldsa87").hexdigest()

    def persist(name, terms, vk, signature):
        data = dict(terms=terms, verification_key_hex=vk, signature_hex=signature.hex())
        (root / name).write_text(json.dumps(data))

    wc = b"MISAKA/PALW/FastFinal600/resident-worker-policy/v1"
    pc = b"MISAKA/autonomous-operation-policy/v1"
    core = key(1) + bytes.fromhex("12"*32 + "34"*32)
    base = dict(version=1, genesis=h(1), consensus_params="12"*32, consensus_schedule="34"*32,
                not_before_daa=39, expires_daa=42, drain_until_daa=45)
    secret, vk, holder = owner(1)
    terms = dict(base, profile=h(500), holder=holder, first_sequence=20, end_sequence_exclusive=21,
                 maximum_leases=1, maximum_rounds=2, maximum_actions=2, maximum_signed_bytes=15000,
                 maximum_private_bytes=1000, maximum_private_attempts_per_route=2, maximum_pending_packets=1)
    body = (b"\x01\x00" + core + key(500) + bytes.fromhex(holder)
            + b"".join(u64(n) for n in (39, 42, 45, 20, 21)) + u32(1) + u32(2) + u32(2)
            + u64(15000) + u64(1000) + b"\x02" + u32(1))
    worker = digest(wc + body)
    persist("fast-cycle-worker-policy-v1.json", terms, vk, secret.sign(body, wc))
    (root / "fast-cycle-authority").write_bytes(worker)

    entry = dict(assignment=worker.hex(), packet="resident-job-v2.packet", outpoint="ordinary-policy")
    plan = dict(genesis=h(1), maximum_fee_sompi=1, entries=[entry])
    (root / "common-fees.json").write_text(json.dumps(plan))
    plan_id = digest(b"MISAKA/autonomous-fee-plan/v1" + key(1) + u64(1) + u32(1)
                     + worker + vector(b"resident-job-v2.packet") + vector(b"ordinary-policy"))
    network = hashlib.blake2b(u64(8)+b"devnet-1"+key(1), key=b"misaka-palw/attempt-v2/network-domain/v1").digest()
    secret, vk, payer = owner(2)
    terms = dict(base, network=network.hex(), gc2_profile=h(302), fast_final_profile=h(500),
                 payer=payer, change_recipient=payer, fee_plan=plan_id.hex(), maximum_actions=3,
                 maximum_fee_per_action_sompi=1, maximum_total_fees_sompi=3, maximum_reserved_input_sompi=100,
                 maximum_signed_bytes=10000, maximum_retry_bytes=50000,
                 authorized_sources=[dict(transactionId=h(400), index=7)],
                 service_income=dict(from_block=h(30), maximum_outputs=2, maximum_sompi=8), confirmed_change=None)
    body = (b"\x01\x00" + network + core + b"\x01" + key(302) + b"\x01" + key(500)
            + bytes.fromhex(payer)*2 + plan_id + u64(39) + u64(42) + u64(45) + u32(3)
            + u64(1) + u64(3) + u64(100) + u64(10000) + u64(50000)
            + u32(1) + key(400) + u32(7) + b"\x01" + key(30) + u32(2) + u64(8) + b"\x00")
    policy = digest(pc + body)
    signature = secret.sign(body, pc)
    persist("autonomous-operation-policy-v1.json", terms, vk, signature)
    (root / f"autonomous-policy-{policy.hex()}").write_bytes(body + signature)
    return worker, policy, payer


class WorkerFixture(unittest.TestCase):
    observers = 4
    observer = ServiceObserver

    def income_bytes(self, payer):
        return receipt_bytes(37, recipient=payer)

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        worker, policy, payer = credentials(self.root)
        self.worker, self.policy = worker.hex(), policy.hex()
        peers = self.peers = [self.observer(i, payer) for i in range(self.observers)]
        payload = fixtures.MESSAGE + bytes(3*4627)
        self.job_action = self.root / f"fast-cycle-action-{self.worker}-0"
        trial_id = digest(vector(b"cycle-job-offer") + key(93) + u64(2))
        self.job_action.write_bytes(trial_id + digest(fixtures.MESSAGE) + u64(len(payload)) + u64(0))
        packet = self.root / f"resident-job-{h(93)}-2.signed"
        packet.write_bytes(payload)
        income = self.root / f"autonomous-income-{self.policy}-1"
        income.write_bytes(self.income_bytes(payer))
        self.first = self.root / f"autonomous-income-{self.policy}-0"
        self.first.write_bytes(receipt_bytes(37, False, payer).replace(key(710), key(711)))
        self.prior = reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=payer, custody=self.root, worker=self.worker)
        wire = b"selected signed transaction"
        for peer in peers:
            peer.spend.update(payloadBytes=len(payload), payloadSha256=hashlib.sha256(payload).hexdigest())
            peer.height = 100
            peer.spend["signedTransactionSha256"] = hashlib.sha256(wire).hexdigest()
        self.spent = reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=payer, offer=h(231),
                                   previous=self.prior, packet=packet, income_journal=income, custody=self.root, worker=self.worker)
        self.spent["previousSha256"] = "c"*64
        trial = digest(vector(b"resident-job-trial/v1") + key(93) + u64(2))
        action = digest(vector(b"MISAKA/autonomous/funded-action/v1") + key(1) + worker + vector(b"job-" + trial.hex().encode()))
        rid = digest(vector(b"MISAKA/reinvestment-observation/v1") + policy + action)
        self.intent = self.root / f"funded-action-{action.hex()}.intent"
        self.intent.write_bytes(key(77))
        self.signed = self.root / f"funded-action-{action.hex()}.signed"
        self.signed.write_bytes(digest(wire) + wire)
        self.reservation = self.root / f"autonomous-reservation-{self.policy}-2"
        source = key(710) + u32(2)
        self.reservation.write_bytes(action + key(77) + u32(1) + source + b"\x03" + u64(1) + u64(4)
                                     + u64(len(wire)) + key(40) + u64(1) + u64(41))
        self.seal = self.root / f"autonomous-commit-v1-{self.policy}-2"
        self.seal.write_bytes(digest(self.reservation.read_bytes()))
        self.receipt = self.root / f"autonomous-reinvested-{rid.hex()}"
        self.receipt.write_bytes(b"\x01\x00" + policy + action + bytes.fromhex(peers[0].income["incomeId"]) + source + key(720)
                                 + u64(1) + key(720) + u32(0) + u64(3) + key(100) + key(7101) + u64(1))
        for peer in peers:
            peer.height = 101

    def verify(self, peer="0"):
        return audit.verify(self.peers, RUN, self.spent, self.root, self.worker, peer, 2, h(101))


class FollowTests(WorkerFixture):
    def setUp(self):
        super().setUp()
        self.page = dict(removedChainBlockHashes=[], addedChainBlockHashes=[h(101)])
        first = self.peers[0]
        original = first.call
        def call(method, params=None):
            if method == "getVirtualChainFromBlock":
                self.assertEqual(params, dict(startHash=h(100),includeAcceptedTransactionIds=False,minConfirmationCount=None))
                return self.page
            return original(method, params)
        first.call = call

    def follow(self):
        return audit.follow(self.peers, RUN, MODEL, h(130), h(2), previous=self.prior, digest="c"*64,
                            directory=self.root, worker=self.worker, peer_id="0",
                            recipient=self.prior["serviceRecipient"], offer=h(231))

    def test_automatic_job_and_worker_evidence(self):
        result = self.follow()
        self.assertEqual(result["workerVerification"], self.verify())
        self.assertEqual(result["journal"], self.spent["journal"])
        self.assertEqual(result["incomeJournal"], self.spent["incomeJournal"])
        self.assertEqual(result["unattended"], "not_checked")
        self.assertFalse(result["successorFinalChecked"])

    def test_no_guessing_with_multiple_or_missing_records(self):
        for original in (self.reservation, self.root / self.spent["incomeJournal"]["file"]):
            alias = original.with_name(original.name[:-1]+"3")
            alias.write_bytes(original.read_bytes())
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                self.follow()
            alias.unlink()
        packet = self.root / self.spent["journal"]["file"]
        packet.rename(self.root / f"resident-job-{h(99)}-2.signed")
        with self.assertRaisesRegex(ValueError, "no unique resident"):
            self.follow()

    def test_child_must_exist_and_stay_selected(self):
        for removed,added in (([h(100)],[h(101)]),([],[]),([],[h(100)])):
            self.page.update(removedChainBlockHashes=removed,addedChainBlockHashes=added)
            with self.subTest(removed=removed,added=added), self.assertRaises(ValueError):
                self.follow()

    def test_conflicting_reservation_added_during_rpc(self):
        original = self.peers[0].call
        def call(method, params=None):
            if method == "getVirtualChainFromBlock":
                (self.root / f"autonomous-reservation-{self.policy}-0").write_bytes(self.reservation.read_bytes())
            return original(method, params)
        self.peers[0].call = call
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            self.follow()

    def test_reject_oversize_payment_record(self):
        self.reservation.write_bytes(bytes((16 << 10)+1))
        with self.assertRaisesRegex(audit.resident.Refusal, "exceeds its bound"):
            self.follow()

    def test_multi_input_and_group_cannot_hide_a_second_reservation(self):
        data = self.reservation.read_bytes()
        extra = self.root / f"autonomous-reservation-{self.policy}-0"
        other = key(10) + data[64:132] + key(300) + data[196:200] + bytes(1) + data[201:]
        multi = other[:128] + u32(2) + other[132:200] + data[132:]
        group = bytes(4) + b"TB1FEE01" + bytes([2]) + other + data
        policy = bytes.fromhex(self.policy)
        grouped = policy + digest(policy + u64(0) + group) + group
        for body in [multi, grouped]:
            extra.write_bytes(body)
            with self.assertRaisesRegex(ValueError, "single-input reservation"):
                self.follow()
        extra.write_bytes(grouped[:-1] + b"x")
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.follow()

    def test_unrelated_group_and_multi_input_can_coexist(self):
        data = self.reservation.read_bytes()
        def ordinary(n):
            return key(n) + data[64:132] + key(300+n) + data[196:200] + bytes(1) + data[201:]
        for tag, count in ((b"TB1FEE01", 2), (b"TB1FEE03", 5)):
            group = bytes(4) + tag + bytes([count]) + b"".join(ordinary(n+1) for n in range(count))
            policy = bytes.fromhex(self.policy)
            grouped = policy + digest(policy + u64(0) + group) + group
            self.assertEqual(len(audit.reservation_sources(grouped, policy, 0)), count)
            with self.assertRaisesRegex(ValueError, "checksum"):
                audit.reservation_sources(grouped, policy, 1)
        other = ordinary(1)
        multiple = other[:128] + u32(2) + other[132:200] + ordinary(2)[132:]
        (self.root / f"autonomous-reservation-{self.policy}-0").write_bytes(multiple)
        self.assertEqual(self.follow()["workerVerification"]["workerRecord"]["policy"], self.policy)

    def test_wrong_unspent_clock(self):
        self.prior["unspentVirtualDaa"] = 38
        with self.assertRaisesRegex(ValueError, "unspent clock"):
            self.follow()

    def test_enrollment_hold_is_not_a_second_payment(self):
        policy = bytes.fromhex(self.policy)
        data = self.reservation.read_bytes()
        join = key(1) + data[64:132] + key(301) + data[196:200] + bytes(1) + data[201:]
        hold = key(2) + digest(b"") + data[128:132] + key(302) + data[196:200] + bytes(1) + data[201:]
        body = bytes(4) + b"TB1FEE04" + bytes([2]) + join + hold
        group = policy + digest(policy + u64(0) + body) + body
        (self.root / f"autonomous-reservation-{self.policy}-0").write_bytes(group)
        (self.root / f"autonomous-reservation-{self.policy}-1").write_bytes(key(2) + key(555) + hold[128:])
        self.assertEqual(self.follow()["workerVerification"]["peer"], "0")

    def test_enrollment_group_cannot_hide_a_mismatched_key_quote(self):
        policy = bytes.fromhex(self.policy)
        join = list(audit.RESERVATION.unpack(self.reservation.read_bytes()))
        hold = join.copy()
        hold[0], hold[1], hold[3], hold[5] = key(992), digest(b""), key(993), 0
        def decode(first, second):
            body = (bytes(4) + b"TB1FEE04" + bytes([2])
                    + audit.RESERVATION.pack(*first) + audit.RESERVATION.pack(*second))
            return audit.reservation_sources(policy + digest(policy + u64(0) + body) + body, policy, 0)
        self.assertEqual(decode(join, hold), [(join[0], [tuple(join[3:5])], 3)])
        for side, field, value in (("join", 1, digest(b"")), ("join", 5, 5),
                                   ("hold", 0, join[0]), ("hold", 3, join[3]),
                                   ("hold", 9, key(994)), ("hold", 10, join[10]+1),
                                   ("hold", 11, join[11]+1)):
            with self.subTest(side=side, field=field):
                first, second = join.copy(), hold.copy()
                (first if side == "join" else second)[field] = value
                with self.assertRaisesRegex(ValueError, "invalid enrollment hold"):
                    decode(first, second)


class FollowCliTests(WorkerFixture):
    observers = 8

    def test_cli_binds_prior_digest_and_eighth_observer(self):
        prior = self.root / "unspent.json"
        prior.write_bytes(audit.resident.canonical(self.prior))
        pin = hashlib.sha256(prior.read_bytes()).hexdigest()
        output = self.root / "worker.json"
        for peer in self.peers:
            peer.close = lambda: None
        first = self.peers[0]
        original = first.call
        def call(method, params=None):
            if method == "getVirtualChainFromBlock":
                return dict(removedChainBlockHashes=[], addedChainBlockHashes=[h(101)])
            return original(method, params)
        first.call = call
        def run(expected):
            argv = ["observe", str(self.root), MODEL, h(130), h(2), str(output), "--eight",
                    "--previous", str(prior), "--previous-sha256", expected, "--offer", h(231),
                    "--service-recipient", self.prior["serviceRecipient"], "--worker-policy", self.worker,
                    "--service-custody", str(self.root), "--follow-worker", "0"]
            with patch.object(sys, "argv", argv), patch.object(reuse, "local_fleet", return_value=(RUN,None,range(8))), \
                 patch.object(reuse, "PaidPeerRpc", side_effect=lambda host,port,timeout:self.peers[port]), \
                 redirect_stdout(StringIO()) as log:
                reuse.main()
            return json.loads(log.getvalue())
        with self.assertRaisesRegex(ValueError, "digest differs"):
            run("e"*64)
        self.peers[-1].orphan = h(40)
        with self.assertRaisesRegex(ValueError, "not selected"):
            run(pin)
        self.assertFalse(output.exists())
        self.peers[-1].orphan = None
        receipt = run(pin)
        self.assertEqual(receipt["sha256"], hashlib.sha256(output.read_bytes()).hexdigest())
        result = json.loads(output.read_bytes())
        self.assertEqual(result["previousSha256"], pin)
        self.assertEqual(len(result["workerVerification"]["nodes"]), 8)
        self.assertEqual(result["workerVerification"]["history"]["child"]["block"], h(101))
        self.assertEqual(result["unattended"], "not_checked")
        with self.assertRaises(FileExistsError):
            run(pin)


class WorkerTests(WorkerFixture):
    def test_later_child_confirms_worker_record_without_live_change(self):
        result = self.verify()
        self.assertEqual(result["workerRecord"]["policy"], self.policy)
        self.assertEqual(result["workerRecord"]["observedAt"], h(100))
        signed = result["workerRecord"]["signedScope"]
        self.assertEqual(signed["incomeSompi"], "8")
        self.assertEqual(signed["incomeOutputs"], 2)
        self.assertFalse(signed["spendingAuthorized"])
        self.assertTrue(signed["pinnedAtBothCheckpoints"])
        self.assertEqual(result["history"]["incomeAnchor"]["block"], h(30))
        self.assertEqual(result["unattended"], "not_checked")
        self.assertEqual(result["signingAuthority"], "not_checked")

    def test_unknown_worker_and_mixed_import_epoch(self):
        with self.assertRaises(ValueError):
            self.verify("unrelated")
        self.peers[0].epoch += 1
        with self.assertRaises(ValueError):
            self.verify()

    def test_witness_replacement_even_with_valid_local_checksum(self):
        wire = b"other signed transaction"
        self.signed.write_bytes(digest(wire) + wire)
        with self.assertRaisesRegex(ValueError, "complete selected"):
            self.verify()

    def test_invalid_journals(self):
        for path, offsets in ((self.intent, [0]), (self.reservation, [0, 64, 128, 132, 196, 200, 201, 209, 217, 289]),
                              (self.receipt, [0, 2, 66, 130, 194, 258, 262, 326, 334, 398, 402, 410, 474, 538])):
            original = path.read_bytes()
            for offset in offsets:
                with self.subTest(path=path.name, offset=offset):
                    changed = bytearray(original)
                    changed[offset] ^= 1
                    path.write_bytes(changed)
                    with self.assertRaises(ValueError):
                        self.verify()
            path.write_bytes(original)

    def test_reorg_detaches_payment_or_allocation(self):
        for block in (h(901), h(9021)):
            self.peers[-1].orphan = block
            with self.assertRaises(ValueError):
                self.verify()

    def test_worker_rechecks_contributions_and_genesis(self):
        self.spent["observation"]["receipt"]["contributions"][0]["work"] = h(977)
        with self.assertRaisesRegex(ValueError, "native income receipt"):
            self.verify()

    def test_reorg_detaches_original_spend(self):
        self.peers[2].orphan = h(235)
        with self.assertRaises(ValueError):
            self.verify()

    def test_unrelated_reimbursement_is_rejected(self):
        self.spent["source"] = "expense_refund"
        with self.assertRaisesRegex(ValueError, "earned-service"):
            self.verify()


class GrantTests(WorkerFixture):
    def unspent(self):
        for peer in self.peers:
            peer.height = 39
        return reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=self.spent["serviceRecipient"],
                             custody=self.root, worker=self.worker)

    def test_coinbase_boundary_uses_accepting_child_and_raw_virtual_clock(self):
        age = self.prior["coinbaseAge"]
        self.assertEqual((age["acceptedDaa"], age["eligibleDaa"], age["acceptingBlock"]), (37, 39, h(9021)))
        self.assertEqual(self.verify()["workerRecord"]["coinbaseAge"], dict(age, pinnedAtBothCheckpoints=True))
        # The carrier at 36 and the award view at 40 would both pass too soon.
        for peer in self.peers:
            peer.age_policy.update(baseDaa=3, withoutAnchorDaa=3)
        with self.assertRaisesRegex(ValueError, "coinbase is immature"):
            self.unspent()

    def test_historical_age_uses_admission_even_after_expiry(self):
        # A later virtual clock cannot make an early reservation valid.
        for peer in self.peers:
            peer.age_policy.update(longDaa=4, withoutAnchorDaa=4)
        self.spent["coinbaseAge"].update(policy=dict(self.peers[0].age_policy), eligibleDaa=41)
        self.assertEqual(self.verify()["workerRecord"]["reservationDaa"], 41)
        new = self.reservation.read_bytes()[:-80] + key(39) + u64(1) + u64(40)
        self.reservation.write_bytes(new)
        self.seal.write_bytes(digest(new))
        with self.assertRaisesRegex(ValueError, "before service coinbase maturity"):
            self.verify()

    def test_reject_stale_missing_or_malformed_fence(self):
        peer = self.peers[-1]
        original = peer.call
        for modification in (dict(nowDaa=102), dict(found=False), dict(available=False)):
            def call(method, params=None):
                reply = original(method, params)
                if method == "getPalwFenceSchedule" and params["view"] == "fence-schedule":
                    reply.update(modification)
                return reply
            peer.call = call
            with self.subTest(modification=modification), self.assertRaises(ValueError):
                self.verify()
        peer.call = original
        policy = peer.age_policy
        for altered in (None, dict(policy, genesis=h(11)), dict(policy, baseDaa=True), dict(policy, longDaa=3)):
            peer.age_policy = altered
            with self.subTest(policy=altered), self.assertRaises(ValueError):
                self.verify()

    def test_full_policy_pinned_across_every_read(self):
        for peer in self.peers:
            peer.height = 100
            peer.age_policy.update(baseDaa=2)  # same max, different contract
        with self.assertRaisesRegex(ValueError, "changed coinbase age evidence"):
            reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=self.spent["serviceRecipient"],
                          custody=self.root, worker=self.worker, offer=h(231), previous=self.prior,
                          packet=self.root / self.spent["journal"]["file"],
                          income_journal=self.root / self.spent["incomeJournal"]["file"])
        for peer in self.peers:
            peer.height = 101
        with self.assertRaisesRegex(ValueError, "changed coinbase age evidence"):
            self.verify()
        for peer in self.peers:
            peer.age_policy.update(baseDaa=1)
        del self.spent["coinbaseAge"]
        with self.assertRaisesRegex(ValueError, "missing or changed coinbase"):
            self.verify()

    def test_no_eligible_daa_wraparound(self):
        for peer in self.peers:
            peer.age_policy.update(longDaa=2**64-1, withoutAnchorDaa=2**64-1)
        with self.assertRaisesRegex(ValueError, "exact unsigned integer"):
            self.unspent()

    def test_both_signatures_and_retained_copies(self):
        for name in ["autonomous-operation-policy-v1.json", "fast-cycle-worker-policy-v1.json"]:
            path = self.root / name
            original = path.read_bytes()
            doc = json.loads(original)
            doc["signature_hex"] = "0"*9254
            path.write_text(json.dumps(doc))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "invalid signed authority"):
                self.verify()
            path.write_bytes(original)
        for name in ["fast-cycle-authority", "autonomous-policy-" + self.policy]:
            path = self.root / name
            original = path.read_bytes()
            path.write_bytes(original[:-1])
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "retained authority"):
                self.verify()
            path.write_bytes(original)

    def test_reordered_or_retired_fee_grant(self):
        path = self.root / "common-fees.json"
        plan = json.loads(path.read_bytes())
        plan["entries"].append(dict(packet="resident-cycle-lease-v1.packet", outpoint="ordinary-policy",
                                    assignment=self.worker))
        path.write_text(json.dumps(plan))
        with self.assertRaisesRegex(ValueError, "ordered fee plan"):
            self.verify()
        plan["entries"].pop(0)
        path.write_text(json.dumps(plan))
        with self.assertRaisesRegex(ValueError, "no resident Job grant"):
            self.verify()

    def test_service_authority_cannot_disappear_between_reads(self):
        with self.assertRaisesRegex(ValueError, "signed scope changed"):
            reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=self.spent["serviceRecipient"], offer=h(231),
                          previous=self.prior, packet=self.root / self.spent["journal"]["file"],
                          income_journal=self.root / self.spent["incomeJournal"]["file"])

    def test_preflight_rejects_static_coin_wrong_worker_and_overspend(self):
        row = self.spent["observation"]["receipt"]
        run = self.spent["network"]
        with self.assertRaisesRegex(ValueError, "different worker"):
            audit.authority.preflight(self.root, h(528), run, row)
        for change in (dict(transactionId=h(400), index=7), dict(outputSompi="9")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "input ceiling"):
                audit.authority.preflight(self.root, self.worker, run, dict(row, **change))
        with self.assertRaisesRegex(ValueError, "different worker"):
            audit.authority.preflight(self.root, self.worker, dict(run, genesis=h(500)), row)

    def test_budget_applies_to_whole_retained_series(self):
        original = self.first.read_bytes()
        for body, reason in [(original.replace(key(711), key(710)), "duplicate income"),
                             (original[:388]+u64(5)+original[396:-8]+u64(5), "cumulative income"),
                             (original[:-1], "invalid income header")]:
            self.first.write_bytes(body)
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                self.verify()
        self.first.unlink()
        with self.assertRaisesRegex(ValueError, "discontinuous"):
            self.verify()

    def test_reservation_receipt_and_deadline(self):
        self.seal.write_bytes(key(12))
        with self.assertRaisesRegex(ValueError, "commit differs"):
            self.verify()
        original = self.reservation.read_bytes()
        for daa, valid in [(38, False), (39, True), (41, True), (42, False)]:
            new = original[:-8] + u64(daa)
            self.reservation.write_bytes(new)
            self.seal.write_bytes(digest(new))
            with self.subTest(daa=daa):
                if valid:
                    self.assertEqual(self.verify()["workerRecord"]["reservationDaa"], daa)
                else:
                    with self.assertRaisesRegex(ValueError, "outside signed operation"):
                        self.verify()

    def test_worker_action_is_required_and_bounded(self):
        original = self.job_action.read_bytes()
        for offset in [0, 64, 128, 136]:
            data = bytearray(original)
            data[offset] ^= 1
            self.job_action.write_bytes(data)
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                self.verify()
        self.job_action.write_bytes(original)
        other = self.root / f"fast-cycle-action-{self.worker}-1"
        other.write_bytes(original)
        with self.assertRaisesRegex(ValueError, "duplicate worker action"):
            self.verify()
        other.write_bytes(key(55)+key(9)+u64(1500)+u64(1))
        with self.assertRaisesRegex(ValueError, "over budget"):
            self.verify()

    def test_unspent_scope_does_not_outlive_grant(self):
        for peer in self.peers:
            peer.height = 39
            prior = peer.call
            def clock(method, params=None, prior=prior):
                doc = prior(method, params)
                if method == "getBlockDagInfo":
                    doc["virtualDaaScore"] = 42
                if method == "getPalwFenceSchedule" and params["view"] == "moe3-award":
                    doc["nowDaa"] = 42
                return doc
            peer.call = clock
        with self.assertRaisesRegex(ValueError, "outside signed authority window"):
            reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=self.spent["serviceRecipient"],
                          custody=self.root, worker=self.worker)

    def test_no_coincidental_ancestry(self):
        anchor = audit.authority.selected_anchor
        allocation = self.spent["observation"]["allocation"]
        for lower in [h(1), allocation["block"]]:
            self.assertEqual(anchor(self.peers[0], lower, h(1), allocation)["block"], lower)
        with self.assertRaisesRegex(ValueError, "predates"):
            anchor(self.peers[0], h(36), h(1), allocation)

    def test_lower_bound_detached_on_one_node(self):
        self.peers[-1].orphan = h(30)
        with self.assertRaisesRegex(ValueError, "not selected"):
            self.verify()

    def test_reject_malformed_or_out_of_scope_authority(self):
        doc = json.loads((self.root / "autonomous-operation-policy-v1.json").read_bytes())
        for name, value in [("service_income", None), ("unknown", 1), ("version", True),
                            ("maximum_actions", 2**32), ("maximum_retry_bytes", 49999)]:
            with self.subTest(name=name), self.assertRaises(ValueError):
                audit.authority.operation_body(dict(doc["terms"], **{name: value}))

class EightWorkerTests(WorkerTests):
    observers = 8

    def test_last_observer_has_different_policy_with_same_delay(self):
        self.peers[-1].age_policy.update(baseDaa=2)
        with self.assertRaisesRegex(ValueError, "different coinbase age policies"):
            self.verify()

    def test_historical_fleet_cannot_shrink(self):
        result = self.verify()
        self.assertEqual(len(result["nodes"]), 8)
        self.peers = self.peers[:4]
        with self.assertRaises(ValueError):
            self.verify()

    def test_last_peer_drift(self):
        self.peers[-1].epoch += 1
        with self.assertRaises(ValueError):
            self.verify()


if __name__ == "__main__":
    unittest.main()
