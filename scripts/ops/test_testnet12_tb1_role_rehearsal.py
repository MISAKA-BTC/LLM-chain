"""Small local fixtures. Never open a node, journal or signer."""
import json
import tempfile
import unittest
from hashlib import blake2b
from pathlib import Path
from unittest.mock import patch

import testnet12_tb1_role_rehearsal as r


def digest(n):
    return f'{n:0128x}'


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.drive = self.root/'runtime'/'drive'
        self.drive.mkdir(parents=True)
        self.g = dict(generation=2, assignment=digest(8), roleRound=digest(9),
                      roleDeadlineExclusiveDaa=773, startBlock=digest(12), signingAuthorized=False)
        self.rows = [dict(blue=b, daa=d, virtual=v, sink=digest(i), parent=digest(i-1),
                          parents=[digest(i-1)], transactions=t)
                     for i, (b,d,v,t) in enumerate([(10,737,737,2),(13,737,757,1),
                                                    (14,757,758,2),(16,758,759,1)],1)]
        for row in self.rows:
            self.save('request-'+row['sink'],dict(before=row))
            if row['transactions'] == 2:
                self.save(f"body-{row['blue']}",dict(selected=row))
                self.save(f"receipts-{row['blue']}",{})
        self.save('../stopped',dict(exits=[0]*8,issues=[]))
        self.save('generation-2-start',dict(committee=dict(currentGeneration=self.g),
                   proposal=dict(seats=[dict(index=h) for h in (4,2,5,3)],
                                 rounds=dict(ROLE=dict(deadlineExclusiveDaa=773,releaseFromDaa=741)))))
        self.save('view-10',dict(row=self.rows[0],view=dict(network='devnet-1',timingInput='verified_plan',
                  selectedTip=digest(1),nowDaa=737,currentGeneration=self.g)))
        self.files = {}
        for holder, seats in ((4,[0]),(2,[1]),(5,[0,1,2]),(3,[3])):
            folder = self.root/f'holder-{holder}'/('common-tb1-'+digest(8))
            folder.mkdir(parents=True)
            for seat in seats:
                key = blake2b(f'common-role-release-{digest(9)}-{digest(1)}-{seat}'.encode()).hexdigest()
                p = folder/('release-packet-'+key)
                p.write_bytes(b'not a share')
                self.files[holder,seat] = p
        self.cert = (b'TB1SFR01'+bytes(128)+bytes.fromhex(digest(8))+b'\x02'
                     +bytes.fromhex(digest(9)+digest(1))+bytes(64)
                     +b''.join(bytes([i])+bytes([1])*4627 for i in range(3)))

    def save(self, name, data):
        p = self.drive/(name+'.json')
        p.write_text(json.dumps(data))
        p.chmod(0o600)

    def replay(self):
        records = [[('TB1CRF01',dict(payload=(b'TB1CRF01'+bytes(64)).hex()))],
                   [('TB1SFR01',dict(payload=self.cert.hex()))]]
        with patch.object(r,'accepted_records',side_effect=records):
            return r.replay(self.root,10,digest(4))

    def test_actual_sponsor_only_and_child_clock(self):
        out = self.replay()
        self.assertEqual((3,3),(out['batchSeat'],out['batchHolder']))
        self.assertEqual(out['events'][1]['remainingDaaAtAcceptance'],15)
        self.assertEqual(out['firstMissingControl'],'TB1REL03')
        self.assertTrue(out['batchFilesShortAtStop'])
        self.assertFalse(out['qualification'] or out['signingAuthorized'] or out['verifiedShareContents'])

    def test_three_filenames_never_certify_a_release(self):
        for i in (0,1):
            p = self.files[5,i]
            (self.files[3,3].parent/p.name).write_bytes(b'unverified')
        out = self.replay()
        self.assertFalse(out['batchFilesShortAtStop'])
        self.assertEqual(out['firstMissingControl'],'TB1REL03')
        self.assertFalse(out['qualification'])

    def test_stopped_only(self):
        self.save('../stopped',dict(exits=[0]*7,issues=[]))
        with self.assertRaisesRegex(ValueError,'stopped'):
            self.replay()

    def test_reorg(self):
        self.save('request-'+digest(2),dict(before=dict(self.rows[1],sink=digest(42))))
        with self.assertRaisesRegex(ValueError,'invalid point'):
            self.replay()

    def test_changed_virtual_daa(self):
        self.save('request-'+digest(3),dict(before=dict(self.rows[2],virtual=759)))
        with self.assertRaisesRegex(ValueError,'different selected'):
            self.replay()

    def test_symlink_not_followed(self):
        p = self.files[3,3]
        p.unlink()
        p.symlink_to(self.files[4,0])
        with self.assertRaisesRegex(ValueError,'packet file'):
            self.replay()

    def test_wrong_close_and_duplicate_votes(self):
        original = self.cert
        for pos in (265,393):
            self.cert = original[:pos]+bytes([1])+original[pos+1:]
            with self.assertRaisesRegex(ValueError,'unrelated freeze'):
                self.replay()

    def test_unaccepted_tail_excluded(self):
        with patch.object(r,'accepted_records',return_value=[
                ('TB1CRF01',dict(payload=(b'TB1CRF01'+bytes(64)).hex()))]):
            result = r.replay(self.root,10,digest(3))
        self.assertEqual(result['firstMissingControl'],'TB1SFR01')


    def test_live_counts_only_at_change_or_receipt(self):
        from testnet12_tb1_role_delivery import DeliveryObservation
        rows = []
        obs = DeliveryObservation(self.root,lambda name,data: rows.append(data))
        proposal = r.document(self.drive/'generation-2-start.json')['proposal']
        def sample(i, tags):
            obs.observe(self.g,proposal,self.rows[i],self.rows[i+1],tags,12+i)
        sample(0,['TB1CRF01'])
        sample(1,[])
        sample(2,['TB1SFR01'])
        self.assertEqual([x['releaseFileSeats'] for x in rows],[[3],[3]])
        self.assertEqual(rows[-1]['elapsedSinceFreezeReceiptMs'],2000)
        self.assertEqual(rows[-1]['nextCandidateDaa'],759)
        self.assertFalse(rows[-1]['qualification'])
        self.files[3,3].unlink()
        sample(2,[])
        self.assertEqual(rows[-1]['releaseFileSeats'],[])
        obs.observe(dict(self.g,assignment=digest(31)),proposal,self.rows[2],self.rows[3],[],16)
        self.assertIsNone(obs.scope)

    def test_diagnostic_errors_do_not_block_drive(self):
        from testnet12_tb1_role_delivery import DeliveryObservation
        def unavailable(*args):
            raise OSError()
        obs = DeliveryObservation(self.root,unavailable)
        proposal = r.document(self.drive/'generation-2-start.json')['proposal']
        obs.observe(self.g,proposal,*self.rows[:2],['TB1CRF01'],0)
        self.assertEqual(obs.errors,1)
        obs.observe(self.g,proposal,*self.rows[1:3],['TB1CRA01'],1)
        self.assertIsNone(obs.scope)

    def test_stopped_presence_distinguishes_sender_gap_from_collector_gap(self):
        self.assertEqual(self.replay()['presenceAtStop'],
                         dict(localFileBySeat=[True]*4, localOnlySeats=[0,1,2]))
        self.files[2,1].unlink()
        self.assertEqual(self.replay()['presenceAtStop'],
                         dict(localFileBySeat=[True,False,True,True], localOnlySeats=[0,2]))

    def test_observe_sender_then_delivery_without_new_receipt(self):
        from testnet12_tb1_role_delivery import DeliveryObservation
        rows = []
        obs = DeliveryObservation(self.root,lambda name,data: rows.append(data))
        plan = r.document(self.drive/'generation-2-start.json')['proposal']
        src = self.files[4,0]
        src.unlink()
        obs.observe(self.g,plan,*self.rows[:2],['TB1CRF01'],1)
        src.write_bytes(b'not a share')
        obs.observe(self.g,plan,*self.rows[1:3],[],2)
        (self.files[3,3].parent/src.name).write_bytes(b'not a share')
        obs.observe(self.g,plan,*self.rows[2:4],[],3)
        self.assertEqual([x['localOnlySeats'] for x in rows],[[1,2],[0,1,2],[1,2]])
        self.assertEqual([x['remainingDaaAtNextCandidate'] for x in rows],[16,15,14])
        self.assertEqual(rows[-1]['releaseFileSeats'], [0,3])
        self.assertFalse(any(x['qualification'] or x['verifiedShareContents'] for x in rows))

    def test_unknown_sender_or_collector_never_classified_missing(self):
        from testnet12_tb1_role_delivery import DeliveryObservation
        rows = []
        obs = DeliveryObservation(self.root,lambda name,data: rows.append(data))
        plan = r.document(self.drive/'generation-2-start.json')['proposal']
        self.files[2,1].parent.rename(self.root/'unreadable')
        obs.observe(self.g,plan,*self.rows[:2],['TB1CRF01'],1)
        self.assertEqual(rows[-1]['localFileBySeat'], [True,None,True,True])
        self.assertEqual(rows[-1]['localOnlySeats'], [0,2])
        self.files[3,3].parent.rename(self.root/'unreadable-collector')
        obs.observe(self.g,plan,*self.rows[1:3],[],2)
        self.assertIsNone(rows[-1]['releaseFileSeats'])
        self.assertIsNone(rows[-1]['localOnlySeats'])
