"""Synthetic exact-child reads and negative cases. No live node or signing materials."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_tb1_first_court as court
from testnet12_tb1_trial_progress import canonical, document
from testnet12_tb1_trial_local import ECONOMICS


def fixture_record(stage, point, peers, claim, genesis, original, close, accepted, final_daa):
    now = max(point['virtual'], point['daa']+1)
    duty = json.loads(ECONOMICS.read_bytes())['palw_common_duty']
    signed, applied = {}, dict(acceptedDaa=accepted)
    for name in ('notice','hard','material','liability'):
        signed[name+'Daa'] = duty['court_clock'][name]
        applied[name+'UntilInclusive'] = accepted + signed[name+'Daa']
    if stage == 'Final':
        applied['noticeUntilInclusive'] = final_daa + duty['post_final']['notice_width_daa']
    contract = dict(version=1, originalBlock=original, closeBlock=close, serviceReadError=None,
                    signedClock=signed, appliedClock=applied, originalDeadlineExclusive=accepted+12240)
    status = dict(kind='palwCourtState', nowDaa=now, claimId=claim, selectedBlock=point['sink'],
                  claimHeld=False, courtClocks=None, phase=None, openCourts=0, accusationPending=False,
                  dispute=dict(record=False,holds=False), courtSessions=[], daSessions=[],
                  winnerCourtContract=contract)
    award = dict(kind='palwMoe3Award', claim=claim, selectedBlock=point['sink'], receipt=None)
    def reply(data):
        return dict(available=True, found=True, nowDaa=now, viewJson=json.dumps(data))
    row = [[0, True, point, True], reply(status), reply(award)]
    return dict(stage=stage, claim=claim, genesis=genesis, peers=peers, rows=[deepcopy(row) for _ in peers])


class FirstCourtTest(TestCase):
    def setUp(self):
        self.drive = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.f = SimpleNamespace(after=dict(genesis='a'*128), ids=list(range(8)), epochs=[0]*8,
             peers=[Mock() for _ in range(8)], check=Mock(), _read_all=lambda fn,ids:list(map(fn,ids)))
        self.claim = 'b'*128
        self.point = dict(sink='c'*128, parent='d'*128, daa=20, virtual=21)
        self.row = fixture_record('Original',self.point,self.f.ids,self.claim,'a'*128,
                                  'd'*128,'e'*128,19,26)['rows'][0]
        self.read = self.enterContext(patch.object(court,'observe_winner',return_value=self.row))

    def capture(self,stage='Original',pins=None):
        return court.capture(self.drive,self.f,stage,self.claim,self.point,{} if pins is None else pins)

    def test_once_all_ids_and_saved_digest(self):
        pins=self.capture()
        self.assertEqual([args.args[3] for args in self.read.call_args_list],list(range(8)))
        path=self.drive/'first-court-Original.json'
        self.assertEqual(document(path)['rows'],[self.row]*8)
        self.assertEqual(sha256(path.read_bytes()).hexdigest(),pins['Original'])
        with self.assertRaises(FileExistsError):
            self.capture()
        with self.assertRaises(ValueError):
            self.capture('Final',pins)

    def test_alias_or_missing_peer(self):
        self.f.peers[7]=self.f.peers[0]
        with self.assertRaises(ValueError):
            self.capture()
        self.read.assert_not_called()

    def test_partial_or_changed_snapshot(self):
        for i in (0,1,2):
            last=deepcopy(self.row)
            if i==0:
                last[0][2]['sink']='0'*128
            else:
                last[i]['found']=False
            self.read.side_effect=[self.row]*7+[last]
            with self.assertRaises(ValueError):
                self.capture()
            self.assertFalse(list(self.drive.iterdir()))

    def test_import_or_replaced_roster(self):
        self.f.epochs[-1]=1
        with self.assertRaises(ValueError):
            self.capture()
        self.f.epochs[-1]=0
        self.f.check.side_effect=[None,ValueError('closed')]
        with self.assertRaisesRegex(ValueError,'closed'):
            self.capture()
        self.assertFalse(list(self.drive.iterdir()))
