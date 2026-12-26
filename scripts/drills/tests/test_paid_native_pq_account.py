"""Synthetic receipts for the isolated two-command wallet drill."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_native_pq_account as trial


class Account(unittest.TestCase):
    def setUp(self):
        self.point = dict(sink="a"*128, parent="b"*128, daa=65, parentRoot="c"*128)
        self.manifest = dict(genesis="1"*128, consensusParamsId="2"*64, consensusScheduleId="3"*64,
                             nativePqTrial=dict(activationDaa=64))
        self.owner = "f"*128
        self.wire = b"LMCAUTH1\x00"+bytes.fromhex(self.owner)+b"\x00"
        self.input = dict(transactionId="4"*128, index=41)
        self.script = "000076c440"+"9"*128+"88a6"
        fee = trial.FEES["register"]
        self.funding = dict(point=self.input, output=dict(value=trial.FLOAT, scriptPublicKey=self.script), fee_cap=fee)
        self.tx = dict(version=0, inputs=[dict(previousOutpoint=self.input, signatureScript="01",
                                            sequence=1, sigOpCount=1)],
                       outputs=[dict(value=trial.FLOAT-fee, scriptPublicKey=self.script)],
                       subnetworkId=trial.progress.LIFECYCLE, payload=self.wire.hex(), gas=0, lockTime=0, mass=42)
        self.stage = dict(genesis=self.manifest["genesis"], pinned_block=self.point["sink"],
                          source_parent=self.point["parent"], transactions=[self.tx])
        self.quote = dict(feeSompi=fee, selected=self.point["sink"], parent=self.point["parent"], owner=self.owner,
                          transactionId=trial.progress.carrier.transaction_hash(self.tx, identifier=True),
                          submitted=False, resumed=False)

    def check(self, stage):
        return trial.check_stage(stage, self.quote, self.manifest, self.point, self.funding, self.wire, "register")

    def test_command_stage(self):
        ok = self.check(self.stage)
        for key in ("source_parent", "pinned_block", "genesis"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.check(dict(self.stage, **{key:"6"*128}))
        for change in (dict(value=1), dict(scriptPublicKey="0000")):
            bad = deepcopy(self.stage)
            bad["transactions"][0]["outputs"][0].update(change)
            with self.assertRaises(ValueError):
                self.check(bad)
        bad = deepcopy(self.stage)
        bad["transactions"][0]["inputs"][0]["signatureScript"] = "02"
        self.assertEqual(self.check(bad)["transactionId"], ok["transactionId"])
        self.assertNotEqual(self.check(bad)["signedHash"], ok["signedHash"])

    def test_dedicated_float_only(self):
        entry = dict(amount=trial.FLOAT, scriptPublicKey=self.script, blockDaaScore=0, isCoinbase=False)
        def inspect(point, row):
            return trial.one_coin([dict(outpoint=point, utxoEntry=row)], "4"*128, 41, trial.FLOAT, self.script)
        self.assertEqual(inspect(self.input, entry), entry)
        for index in [0, 7, 40, 42]:
            with self.assertRaises(ValueError):
                inspect(dict(self.input, index=index), entry)
        with self.assertRaises(ValueError):
            inspect(self.input, dict(entry, isCoinbase=True))

    def test_one_fee_attempt_across_copies(self):
        with TemporaryDirectory() as t:
            path = Path(t)/"attempt"
            trial.progress.issue_once(path, self.quote)
            with self.assertRaises(FileExistsError):
                trial.progress.issue_once(path, dict(self.quote, owner="7"*128))

    def test_four_owner_snapshots_must_match_authenticated_policy(self):
        net = trial.network_domain("devnet-1", self.manifest["genesis"])
        address = trial.keyed("MISAKA/evm/account-index/v1", net+bytes.fromhex(self.owner))[:20].hex()
        state = dict(dualRequired=True, keyCommitment="8"*128, generation=1, falcon=None)
        policy = dict(require_both_for_spend=True, key_commitment="8"*128, generation=1)
        post = dict(network=net.hex(), owner=self.owner, address=address, account=state, selected=self.point["sink"],
                    daa=65, normalActive=True, evmExists=False, nonce=0, balance="00"*32,
                    depositLocked=False, positionOrSettlement=False)
        row = dict(genesis=self.manifest["genesis"], paramsId="2"*64, scheduleId="3"*64, evmPq=False,
                   activationDaa=64, parentDaa=64, root=self.point["parentRoot"], selectedParent=self.point["parent"],
                   committedBy=self.point["sink"], selectedPostState=post, enrollmentVacant=False)
        def status(rows):
            return trial.wallet_state(rows, self.manifest, self.point, self.owner, policy)
        self.assertEqual(status([row]*4), row)
        with self.assertRaises(ValueError):
            status([row]*3)
        for change in (dict(dualRequired=False), dict(generation=0), dict(generation=True), dict(keyCommitment="7"*128)):
            with self.assertRaises(ValueError):
                status([dict(row, selectedPostState=dict(post, account=dict(state, **change)))]*4)
