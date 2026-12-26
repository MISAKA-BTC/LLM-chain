"""Temporary operator directory and simulated native outputs only. No real keys."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import smol_admission_carriers as cli
import testnet12_mad2_payments as fees
from smol_fee_budget import LIMITS


class FirstFees(TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.enterContext(patch.object(fees, "BASE", self.base))
        self.inbox = self.base / "first" / "heartbeat.json"
        self.inbox.parent.mkdir()
        self.enterContext(patch.object(fees, "PACKET", self.inbox))
        self.called = 0
        self.dag = dict(network="testnet-12", sink="01"*64, virtualDaaScore=32001, virtualParentHashes=["01"*64])
        self.enterContext(patch.object(cli, "synced_dag_info", return_value=self.dag))
        self.fault = None
        self.tip, self.parent = "ab"*64, "cd"*64
        self.enterContext(patch.object(fees.subprocess, "run", side_effect=self.native))

    def grant(self, role):
        source = cli.CONSENT_FEE_INPUT if role == "consent" else list(cli.ROOTS)[1]
        txid, index = source.split(":")
        return dict(point=dict(transactionId=txid, index=int(index)), payer_seed=fees.PAYER,
                    output=dict(value=cli.CONSENT_INPUT_SOMPI if role == "consent" else cli.ROOTS[source],
                                scriptPublicKey=cli.SCRIPT), accepting_daa=10,
                    fee_cap=cli.CONSENT_FEE_CAP if role == "consent" else LIMITS["enrollment"])

    def tx(self, role):
        grant = self.grant(role)
        return dict(inputs=[dict(previousOutpoint=grant["point"], signatureScript="01")],
                    outputs=[dict(value=grant["output"]["value"]-grant["fee_cap"], scriptPublicKey=cli.SCRIPT)],
                    subnetworkId="4b"+"00"*19, payload=(b"MAD2BD01" if role == "consent" else b"MAD2AU01").hex())

    def native(self, cmd, **kwargs):
        role = "consent" if "fund-mad2-service-bonds" in cmd else "enrollment"
        grant = Path(cmd[cmd.index("--funding")+1])
        self.assertEqual(grant.parent, self.base)
        self.assertEqual(json.loads(grant.read_bytes()), self.grant(role))
        journal = grant.with_name(".testnet12-mad2-first-"+role)
        record = journal / "signature.completed.json"
        if not journal.exists():
            journal.mkdir(mode=0o700)
            self.called += 1
            record.write_bytes(fees.canonical(dict(payload=self.tx(role), version=1)))
            if self.fault == "lost response":
                raise RuntimeError("after sync")
        signed = json.loads(record.read_bytes())["payload"]
        target = Path(cmd[-1])
        receipt = dict(transactionId="12"*64, feeSompi=self.grant(role)["fee_cap"])
        if role == "enrollment":
            receipt.update(transactionId="34"*64, committeeConsentTransactionId="12"*64, packet=str(target))
            seal = dict(id=receipt["transactionId"], origin=dict(block=self.tip, parent=self.parent),
                        companion=dict(consentId="56"*64 if self.fault == "companion" else "12"*64))
            fees.retained(journal / "handoff.json", fees.canonical(seal))
            signed = dict(pinned_block=self.tip, source_parent=self.parent, transactions=[signed, self.tx("consent")])
        if self.fault == "wire":
            signed["inputs"][0]["signatureScript"] = "02"
        target.write_bytes(fees.canonical(signed))
        return SimpleNamespace(stdout=fees.canonical(receipt))

    def run_fee(self, role="consent", grant=None):
        with TemporaryDirectory() as tmp:
            command = "fund-mad2-service-bonds" if role == "consent" else "fund-mad2-enrollment"
            return fees.fund(role, grant or self.grant(role), ["misaka", "mining", command],
                             Path(tmp).resolve()/"out.json", "--output-transaction" if role == "consent" else "--output-packet",
                             rpc=object(), tip="01"*64, clock=32001, parents=("01"*64,))

    def test_retained_hold_blocks_first_grants(self):
        (self.base/fees.FIRST_HOLD).mkdir()
        for role in ("consent", "enrollment"):
            self.assertRaisesRegex(ValueError, "reconcile original", self.run_fee, role)
            self.assertFalse((self.base/f"first-{role}.json").exists())
        self.assertEqual(self.called, 0)

    def test_each_role_rechecks_live_tip_before_writing_grant(self):
        for role in ("consent", "enrollment"):
            for change in (dict(sink="02"*64), dict(network="testnet-13"), dict(virtualDaaScore=32002),
                           dict(virtualDaaScore=32001.0), dict(virtualParentHashes=["01"*64, "03"*64])):
                with self.subTest(role=role, change=change), patch.dict(self.dag, change):
                    self.assertRaisesRegex(ValueError, "tip moved", self.run_fee, role)
                    self.assertFalse((self.base/f"first-{role}.json").exists())
                    self.assertEqual(self.called, 0)

    def test_invalid_parent_views_never_write_a_grant(self):
        for parents in (None, [], ["02"*64], ["01"*64]*2, ["01"*64, "00"*64]):
            with self.subTest(parents=parents), patch.dict(self.dag, virtualParentHashes=parents):
                self.assertRaisesRegex(ValueError, "invalid virtual parent", self.run_fee)
                self.assertFalse((self.base/"first-consent.json").exists())
        self.assertEqual(self.called, 0)

    def test_grants_cannot_use_spent_binding_or_another_amount(self):
        txid, index = cli.BINDING_INPUT.split(":")
        for role in ("consent", "enrollment"):
            grant = self.grant(role)
            for bad in (dict(point=dict(transactionId=txid, index=int(index))),
                        dict(point=dict(grant["point"], index=1.0)),
                        dict(output=dict(grant["output"], value=grant["output"]["value"]+1)),
                        dict(output=dict(grant["output"], value=float(grant["output"]["value"]))),
                        dict(accepting_daa=True), dict(accepting_daa=-1), dict(unreviewed=True)):
                with self.subTest(role=role,fields=list(bad)):
                    self.assertRaises(ValueError, self.run_fee, role, grant | bad)
            self.assertFalse((self.base/f"first-{role}.json").exists())
        self.assertEqual(self.called, 0)

    def test_restart_reuses_both_results_across_temporary_directories(self):
        for role in ("consent", "enrollment"):
            self.fault = "lost response"
            self.assertRaisesRegex(RuntimeError, "after sync", self.run_fee, role)
            self.fault = None
            self.run_fee(role)
            self.run_fee(role)
        self.assertEqual(self.called, 2)
        pair = json.loads((self.base/"first-signed-pair.json").read_bytes())
        self.assertEqual(pair["envelope"]["transactions"], [self.tx("enrollment"), self.tx("consent")])
        self.assertNotIn("packet", pair["receipt"])
        self.assertFalse(self.inbox.exists())

    def test_missing_grant_or_journal_never_recreates(self):
        self.run_fee()
        p = self.base/"first-consent.json"
        data = p.read_bytes()
        p.unlink()
        self.assertRaisesRegex(ValueError, "lost its funding", self.run_fee)
        p.write_bytes(data)
        (self.base/".testnet12-mad2-first-consent").rename(self.base/"missing")
        self.assertRaises(FileNotFoundError, self.run_fee)
        self.assertEqual(self.called, 1)

    def test_conflict_or_alternate_payer(self):
        self.run_fee()
        for bad in (dict(payer_seed="/tmp/not-a-grant"), dict(fee_cap=1), dict(accepting_daa=12)):
            self.assertRaises(ValueError, self.run_fee, "consent", dict(self.grant("consent"), **bad))
        self.assertEqual(self.called, 1)

    def test_packet_or_submission_prevents_funding(self):
        for path in (self.base / "first-dispatch.json", self.inbox, self.inbox.parent / "testnet12-mad2-first-submit.json"):
            path.symlink_to("missing")
            self.assertRaisesRegex(ValueError, "already staged", self.run_fee)
            path.unlink()
        self.assertEqual(self.called, 0)

    def test_refuse_unrelated_handoff_or_transaction(self):
        self.fault = "wire"
        self.assertRaisesRegex(ValueError, "native journal", self.run_fee)
        self.fault = None
        self.run_fee()
        self.fault = "companion"
        self.assertRaisesRegex(ValueError, "handoff", self.run_fee, "enrollment")
        self.assertFalse((self.base/"first-signed-pair.json").exists())

    def test_first_profile_requires_journal_capable_cli(self):
        profile = self.base / "profile.json"
        profile.write_bytes(fees.canonical({fees.STAGE: {}}))
        args = SimpleNamespace(cli=profile, override_params_file=profile, borsh_port=26313, stage="enrollment")
        for stage in ("enrollment", "proposal", "vote"):
            args.stage = stage
            self.assertRaisesRegex(ValueError, "journal-capable", cli.EnrollmentCli, args, self.base)
