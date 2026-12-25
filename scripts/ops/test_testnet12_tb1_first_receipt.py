"""Test-only simulated receipts. Neither a signature nor an execution witness."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

import testnet12_tb1_first_receipt as check
import test_testnet12_tb1_trial_fleet as fx
from testnet12_mad2_payments import canonical

fleet = fx.batch


class FirstReceipt(TestCase):
    def setUp(self):
        self.session = Path(self.enterContext(TemporaryDirectory())).resolve()
        run = self.session/'runtime'
        drive = self.drive = run/'drive'
        drive.mkdir(parents=True)
        trial = fx.TrialFleet()
        self.addCleanup(trial.doCleanups)
        trial.setUp()
        self.rows = {}
        genesis = trial.after['genesis']
        self.rows[self.session/'after.json'] = trial.after
        self.rows[run/'active.json'] = dict(peers=trial.ids)
        point = trial.before
        self.stages = {}
        assignment, claim = 'ab'*64, '12'*64
        number = 20

        def advance(*tags):
            nonlocal point, number
            txs = []
            self.rows[drive/f"request-{point['sink']}.json"] = dict(before=point)
            for tag in tags:
                number += 1
                tx = fx.transaction(number, tag=tag)
                if tag in ('MOE2REF1','MOE2REF2'):
                    ref = claim + '34'*32 + self.stages['EXEC'] + '56'*8 + '78'*64
                    tx['payload'] = tag.encode().hex()+ref+('00' if tag == 'MOE2REF2' else '')
                    tx['verboseData'] = dict(transactionId=fleet.carrier.transaction_hash(tx, identifier=True),
                                             hash=fleet.carrier.transaction_hash(tx))
                txs.append(tx)
            point = trial.child(txs)
            self.rows[drive/f"view-{point['blue']}.json"] = dict(row=point)
            if txs:
                block = trial.blocks[point['sink']]
                ids = block['verboseData']['transactionIds']
                details = [fleet._transaction(tx, tags=fleet.PAID_TAGS | fleet.TAGS) for tx in txs]
                inclusion = dict(included=ids[1:], notIncluded=[], includedBlock=point['sink'],
                                 matchingSyncedPeers=8, resendAuthorized=False)
                self.rows[drive/f"body-{point['blue']}.json"] = dict(selected=point, block=block,
                                                                     inclusion=inclusion, details=details)
                root = fleet.carrier.chained(block['header']['acceptedIdMerkleRoot'], ids)
                rows = []
                for item in details:
                    identity = {k: item[k] for k in ('transactionId','signedHash')}
                    receipt = dict(identity, acceptingBlock=f'{trial.blue+1:0128x}', acceptingDaa=trial.virtual,
                                   parent=point['sink'], sources=[point['sink']], acceptedRoot=root,
                                   acceptedCount=len(ids))
                    rows.append(dict(identity, receipt=receipt, state='Accepted'))
                self.rows[drive/f"receipts-{point['blue']}.json"] = dict(inclusion, transactions=rows)
            return point

        joint = advance('TB1JRD02')
        point = advance()
        self.rows[drive/'generation-1-joint.json'] = dict(
            genesis=genesis, peers=trial.ids, importEpochs=[0]*8, selected=point,
            joint=dict(block=joint['sink'],parent=joint['parent']),
            jointTxid=trial.blocks[joint['sink']]['verboseData']['transactionIds'][1])
        gen = dict(generation=1, assignment=assignment, execWindow=dict(jointReadyBlock=joint['sink']))
        self.rows[drive/f"view-{point['blue']}.json"]['view'] = dict(selectedTip=point['sink'],currentGeneration=gen)
        for stage, tags in zip(check.ORDER, [
            ('FOW1MP01','TB1EXC01'), ('TB1ORG01','MOE2REF2','FOW1PR01'), ('TB1PNC01',),
            ('TB1RPL01','MOE2REF1'), ('FOW1FN01','MOE2REF1','TB1QFW01'),
        ], strict=True):
            self.stages[stage] = advance(*tags)['sink']
            point = advance()
        self.proof = dict(generation=1, assignment=assignment, claim=claim, genesis=genesis,
                          includedBlock=self.stages['Final'], acceptingBlock=point['sink'], acceptingDaa=point['daa'],
                          stages=self.stages, matchingSyncedPeers=8, scope='isolatedSelectedReceipt',
                          publicFinalVerified=False)
        self.rows[drive/'first-final-receipt.json'] = self.proof

    def replay(self, **options):
        for path, data in self.rows.items():
            path.write_bytes(canonical(data))
            path.chmod(0o600)
        return check.review(self.session, **options)

    def test_reconciles_all_five_and_keeps_public_and_replay_unconfirmed(self):
        self.assertEqual(self.replay(joint_only=True)['stagesChecked'], 0)
        result = self.replay()
        self.assertEqual(result['stagesChecked'], 5)
        self.assertEqual(result['reservation'], '78'*64)
        self.assertFalse(result['replayVerified'] or result['publicFinalVerified'] or result['signingAuthorized'])

    def test_wrong_claim_branch_or_duty(self):
        saved = deepcopy(self.proof)
        for key, value in [('claim','88'*64),('assignment','11'*64),('acceptingBlock','cd'*64),
                           ('publicFinalVerified',True),('matchingSyncedPeers',7)]:
            self.proof[key] = value
            with self.assertRaises(ValueError):
                self.replay()
            self.proof.update(saved)

    def test_reject_receipt_replacement_and_wrong_reservation(self):
        blue = int(self.stages['G14'],16)
        receipt = self.rows[self.drive/f'receipts-{blue}.json']['transactions'][0]
        receipt['receipt']['acceptedRoot'] = 'bc'*64
        with self.assertRaises(ValueError):
            self.replay()
        groups = {}
        for stage,key in self.stages.items():
            txs = self.rows[self.drive/f'body-{int(key,16)}.json']['block']['transactions'][1:]
            groups[stage] = [fleet.carrier.raw(t['payload']) for t in txs]
        groups['G14'][1] = groups['G14'][1][:-1]+b'\x00'
        with self.assertRaisesRegex(ValueError, '232-byte'):
            check.reference(groups,self.stages,self.proof['claim'])

    def test_missing_request_between_accepted_stages(self):
        del self.rows[self.drive/f"request-{self.stages['PANEL']}.json"]
        with self.assertRaises((OSError,ValueError)):
            self.replay()
