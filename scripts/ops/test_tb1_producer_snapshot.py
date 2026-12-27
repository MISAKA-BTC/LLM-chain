import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from testnet12_tb1_producer_snapshot import observe, status_row


class ProducerSnapshot(unittest.TestCase):
    def setUp(self):
        self.profile = dict(genesis='ab'*64, consensusParamsId='params', consensusScheduleId='schedule')
        self.status = dict(genesisHash='ab'*64, consensusParamsId='params', consensusScheduleId='schedule',
                           producerState='holding', producerReason='waiting for selected MOE3 source request',
                           producerSinceUnix=4, draws=1, networkLost=0, producedBlocks=0, receiptBlocks=0)
        self.peers = [Mock() for _ in range(8)]
        for i,p in enumerate(self.peers):
            p.call.return_value = self.status if not i else dict(self.status,producerState='off',producerReason='')
        self.fleet = SimpleNamespace(peers=self.peers, ids=list('abcdefgh'), after=self.profile,
                                     check=Mock(), epochs=[0]*8, _read_all=lambda f,ids:list(map(f,ids)))

    def test_cadence_hint_requires_exact_native_message(self):
        peer=self.peers[0]
        reason='G14 BASE cadence: next attempt submission in 60240 ms'
        peer.call.return_value=dict(self.status,producerReason=reason)
        self.assertEqual(status_row(peer,self.profile,'a')['cadenceRemainingMs'],60240)
        for bad in (reason+' extra',reason.replace('60240','-1'),reason.replace('ms','s')):
            peer.call.return_value=dict(self.status,producerReason=bad)
            self.assertNotIn('cadenceRemainingMs',status_row(peer,self.profile,'a'))

    def test_source_profile_and_budget_are_distinct_exact_holds(self):
        peer = self.peers[0]
        for message, field in [('MOE3 source profile not active', 'sourceProfileInactive'),
                               ('retention storage budget paused', 'storageBudgetPaused')]:
            for state, reason in [('holding', message), ('drawing', message), ('holding', message+' /hidden')]:
                peer.call.return_value = dict(self.status, producerState=state, producerReason=reason)
                row = status_row(peer,self.profile,'a')
                flags = {k for k in ('storageBudgetPaused','sourceProfileInactive','retentionUnavailable') if row.get(k)}
                self.assertEqual(flags, {field} if state=='holding' and reason==message else set())
                self.assertFalse(row['sourceWait'])
                self.assertNotIn(reason, str(row))

    def test_retention_hold_does_not_imply_disk_pressure(self):
        reason = 'local attempt retention unavailable'
        for state,detail,expected in [('holding',reason,True),('drawing',reason,False),('holding',reason+' /hidden',False)]:
            self.peers[0].call.return_value = dict(self.status,producerState=state,producerReason=detail)
            row = status_row(self.peers[0],self.profile,'a')
            self.assertIs(row.get('retentionUnavailable',False),expected)
            self.assertNotIn('missingBytes',row)
            self.assertNotIn('/hidden',str(row))

    def test_marks_stable_and_excludes_moved_tip(self):
        point = dict(sink='aa'*64)
        mark = (0, True, point, True)
        for last,stable in [(mark,True), ((0,True,dict(sink='bb'*64),True),False), ((1,True,point,True),False)]:
            with patch('testnet12_tb1_producer_snapshot.sample', side_effect=[mark]*15+[last]):
                result = observe(self.fleet,point)
            self.assertIs(result['allStable'],stable)
            self.assertIs(result['observers'][7]['stableAtFinal'],stable)
            self.assertTrue(result['observers'][0]['sourceWait'])
            self.assertFalse(result['observers'][1]['sourceWait'])
            self.assertEqual(result['producerPeer'],'a')
        self.fleet.ids[-1]='a'
        with self.assertRaises(ValueError):
            observe(self.fleet,point)

    def test_cadence_and_untrusted_status(self):
        p = self.peers[0]
        for reason,cadence in [('G14 BASE cadence: 1 ms',True), ('local path /hidden',False)]:
            p.call.return_value = dict(self.status,producerReason=reason)
            row = status_row(p,self.profile,'a')
            self.assertEqual(row['cadence'],cadence)
            self.assertFalse(row['sourceWait'])
            self.assertNotIn(reason,str(row))
        for k,v in [('genesisHash','bb'*64), ('consensusScheduleId','wrong'), ('draws',True), ('producerState','unknown')]:
            p.call.return_value = dict(self.status, **{k:v})
            with self.assertRaises(ValueError):
                status_row(p,self.profile,'a')
