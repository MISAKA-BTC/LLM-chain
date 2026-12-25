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

        key = b'k'*2592

        def advance(*tags):
            nonlocal point, number
            txs = []
            self.rows[drive/f"request-{point['sink']}.json"] = dict(before=point)
            for tag in tags:
                number += 1
                tx = fx.transaction(number, tag=tag)
                if tag in ('MOE2REF1','MOE2REF2'):
                    ref = claim + '34'*32 + self.stages['EXEC'] + '00'*8 + '78'*64
                    tx['payload'] = tag.encode().hex()+ref+('00' if tag == 'MOE2REF2' else '')
                elif tag == 'TB1RPL01':
                    tx['payload'] = (tag.encode()+key+b'r'*4627).hex()
                elif tag == 'G14LOT01':
                    lot = bytearray(b'l'*12522)
                    lot[:8] = tag.encode()
                    lot[136:264] = bytes.fromhex(claim+self.stages['Original'])
                    lot[520:584] = bytes.fromhex(check.actor(key))
                    lot[676:3268] = key
                    tx['payload'] = lot.hex()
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
        gen = dict(generation=1, assignment=assignment, execWindow=dict(jointReadyBlock=joint['sink']),
                   authority='ac'*64, roleRound='fa'*64, startBlock='bc'*64, roleDeadlineExclusiveDaa=1000)
        def observe(row):
            self.rows[drive/f"view-{row['blue']}.json"]['view'] = dict(
                kind='palwTb1Committee', network='devnet-1', selectedTip=row['sink'],
                selectedTipBlueScore=row['blue'], nowDaa=row['daa'], currentGeneration=deepcopy(gen))
        observe(point)
        for stage, tags in zip(check.ORDER, [
            ('FOW1MP01','TB1EXC01','TB1PAY01','TB1PAY01','TB1PAY01'),
            ('TB1ORG01','MOE2REF2','FOW1PR01','G14SUP02'), ('TB1PNC01',),
            ('TB1RPL01','MOE2REF1','G14LOT01'), ('FOW1FN01','MOE2REF1','TB1QFW01'),
        ], strict=True):
            self.stages[stage] = advance(*tags)['sink']
            point = advance()
            observe(point)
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
        groups = self.groups()
        groups['G14'][1] = groups['G14'][1][:-1]+bytes(1)
        with self.assertRaisesRegex(ValueError, '232-byte'):
            check.reference(groups,self.stages,self.proof['claim'])

    def groups(self):
        groups = {}
        for stage,key in self.stages.items():
            txs = self.rows[self.drive/f'body-{int(key,16)}.json']['block']['transactions'][1:]
            groups[stage] = [fleet.carrier.raw(t['payload']) for t in txs]
        return groups

    def test_no_missing_responsibility_supplier_or_exec_funding(self):
        for stage in ('EXEC','Original','G14'):
            groups = self.groups()
            groups[stage].pop()
            with self.subTest(stage=stage), self.assertRaises(ValueError):
                check.reference(groups,self.stages,self.proof['claim'])

    def test_wrong_actor_claim_original_key_lot_or_missing_signature(self):
        for packet, start, size in [(0,8,1),(0,2600,4627),(2,136,1),(2,200,1),(2,520,1),
                                    (2,652,8),(2,660,8),(2,668,8),(2,676,1),(2,3268,4627),(2,7895,4627)]:
            groups = self.groups()
            raw = bytearray(groups['G14'][packet])
            raw[start:start+size] = bytes(size) if size > 1 else bytes([raw[start]^1])
            groups['G14'][packet] = raw
            with self.subTest(packet=packet, start=start), self.assertRaises(ValueError):
                check.reference(groups,self.stages,self.proof['claim'])

    def test_changed_observation_before_checkpoint_digest_is_taken(self):
        blue = int(self.stages['PANEL'],16)+1
        sample = self.rows[self.drive/f'view-{blue}.json']
        for field, value in [('selectedTip','ab'*64), ('selectedTipBlueScore',blue+1), ('nowDaa',999),
                             ('network','testnet-12'), ('assignment','cd'*64), ('authority','ef'*64),
                             ('roleRound','45'*64), ('roleDeadlineExclusiveDaa',999), ('generation',True),
                             ('execWindow',dict(jointReadyBlock='23'*64))]:
            original = sample['view']
            sample['view'] = v = deepcopy(original)
            (v if field in v else v['currentGeneration'])[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.replay(through='PANEL',child_blue=blue)
            sample['view'] = original
        final = int(self.stages['Final'],16)+1
        self.rows[self.drive/f'view-{final}.json']['view']['selectedTip'] = '55'*64
        with self.assertRaisesRegex(ValueError, 'committee observation'):
            self.replay()

    def test_no_successor_in_initial_receipt(self):
        groups = self.groups()
        for name in ('Original','G14','Final'):
            raw = groups[name][1]
            groups[name][1] = raw[:175]+bytes([1])+raw[176:]
        with self.assertRaises(ValueError):
            check.reference(groups,self.stages,self.proof['claim'])

    def test_missing_request_between_accepted_stages(self):
        del self.rows[self.drive/f"request-{self.stages['PANEL']}.json"]
        with self.assertRaises((OSError,ValueError)):
            self.replay()

    def test_recheck_each_accepting_child_without_reading_a_later_job(self):
        del self.rows[self.drive/'first-final-receipt.json']
        for path,data in self.rows.items():
            path.write_bytes(canonical(data))
            path.chmod(0o600)
        for i,stage in enumerate(check.ORDER):
            blue=int(self.stages[stage],16)+1
            def read(path):
                if path.name.startswith(('view-','receipts-','body-')):
                    self.assertLessEqual(int(path.stem.split('-')[1]),blue)
                self.assertNotIn('final-receipt',path.name)
                return check.fleet.progress.document(path)
            result=check.review(self.session,through=stage,child_blue=blue,read=read)
            self.assertEqual(result['stagesChecked'],i+1)
            self.assertEqual(result['accepted'][stage]['acceptingBlock'],result['acceptingBlock'])
            self.assertFalse(result['replayVerified'] or result['signingAuthorized'])
            with self.assertRaises(ValueError):
                check.review(self.session,through=stage,child_blue=blue-1,read=read)

    def test_panel_checkpoint_is_independent_of_later_g14_lot(self):
        del self.rows[self.drive/'first-final-receipt.json']
        del self.rows[self.drive/f"receipts-{int(self.stages['G14'],16)}.json"]
        self.assertEqual(self.replay(through='PANEL',child_blue=int(self.stages['PANEL'],16)+1)['stagesChecked'],3)
        with self.assertRaises(OSError):
            self.replay(through='G14',child_blue=int(self.stages['G14'],16)+1)
