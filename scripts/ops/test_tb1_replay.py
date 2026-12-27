"""Offline assertions for replay measurement; never represent them as running nodes."""
import unittest
from unittest.mock import Mock
from testnet12_tb1_replay_metrics import body, history, result, summary
from testnet12_tb1_replay_plan import plan


def logs(n):
    return f'IBD: {n} missing block bodies to sync from peer host\n'


END = 'IBD with peer host completed successfully\n'


class Replay(unittest.TestCase):
    def test_all_cases_start_unmeasured(self):
        rows = plan('probe',{})['cases']
        self.assertEqual(len(rows),46)
        self.assertTrue(all(r['status']=='NOT_RUN' and r['plan'] and not r['evidence'] for r in rows))

    def test_completed_download_is_not_a_resume(self):
        self.assertEqual(result(None, logs(30)+END,30,0,30)['imported'],30)
        self.assertEqual(result(logs(30), logs(18)+END,30,12,18)['retained'],12)
        for before, after, retained, count in [
                (logs(30)+END, logs(18)+END,12,18), (logs(30),logs(0)+END,30,0),
                (logs(30),logs(30)+END,0,30), (logs(30),logs(18),12,18),
                (logs(30),logs(18)+END,12,30), (logs(30),logs(17)+END,12,17),
                (logs(30),logs(18)*2+END,12,18), (logs(30),logs(18)+END*2,12,18)]:
            with self.assertRaises(ValueError):
                result(before,after,30,retained,count)

    def test_header_only_cannot_stand_for_a_body(self):
        peer = Mock()
        data = dict(hash='a',isHeaderOnly=True,transactionIds=[])
        block = dict(header=dict(hash='a'),verboseData=data,transactions=[])
        peer.call.return_value = dict(block=block)
        self.assertIsNone(body(peer,'a'))
        data['isHeaderOnly']=False
        with self.assertRaises(ValueError):
            body(peer,'a')
        data['transactionIds']=['id']
        block['transactions']=[dict(payload='one',verboseData=dict(transactionId='id'))]
        observed=body(peer,'a')
        block['transactions'][0]['payload']='two'
        self.assertNotEqual(body(peer,'a'),observed)

    def test_history_compares_all_batches_and_acceptance(self):
        def page(h):
            return dict(addedChainBlockHashes=[h],removedChainBlockHashes=[],
                        acceptedTransactionIds=[dict(acceptingBlockHash=h,acceptedTransactionIds=['id'])])
        peer=Mock()
        peer.call.side_effect=[page('a'),page('b')]
        self.assertEqual(history(peer,'g','b')['hashes'],['a','b'])
        for last in [page('a'),dict(page('b'),acceptedTransactionIds=[]),
                     dict(page('b'),removedChainBlockHashes=['a'])]:
            peer.call.side_effect=[page('a'),last]
            with self.assertRaises(ValueError):
                history(peer,'g','b')

    def test_process_counters_stay_with_one_epoch(self):
        a=dict(pid=2,start=100,end=120,counters=dict(nodeBodiesProcessedCount=4),rss=2,cpu=0)
        b=dict(a,start=200,end=210,counters=dict(nodeBodiesProcessedCount=6))
        self.assertEqual(summary([a,b])['delta']['nodeBodiesProcessedCount'],2)
        for bad in [dict(b,pid=1),dict(b,start=120),dict(b,counters=dict(nodeBodiesProcessedCount=0))]:
            with self.assertRaises(ValueError):
                summary([a,bad])

    def test_virtual_recovery_requires_offline_work_after_interruption(self):
        from testnet12_tb1_replay_metrics import resolution_result
        first = logs(3)+'virtual resolution was not completed'
        last = 'Consensus startup: re-evaluating persisted body tips'
        interrupt = dict(applied=2,bodies=3)
        counters = dict(nodeChainBlocksProcessedCount=1,nodeBodiesProcessedCount=0,p2pBytesRx=0,p2pBytesTx=0)
        opened = dict(metrics=dict(counters=counters),missing=[],retained=['a','b','c'])
        stats = dict(delta=dict(nodeBodiesProcessedCount=0))
        self.assertEqual(resolution_result(first,last,3,interrupt,opened,stats)['offlineApplied'],1)
        for key in counters:
            invalid = dict(opened,metrics=dict(counters=dict(counters,**{key:1-counters[key]})))
            with self.assertRaises(ValueError):
                resolution_result(first,last,3,interrupt,invalid,stats)
        for a,b,info,measurement in [
                (first+END,last,interrupt,stats), (first,last+logs(1),interrupt,stats),
                (first,last,dict(applied=3,bodies=3),stats),
                (first,last,interrupt,dict(delta=dict(nodeBodiesProcessedCount=1)))]:
            with self.assertRaises(ValueError):
                resolution_result(a,b,3,info,opened,measurement)

    def test_os_measurement_rejects_reused_pid_and_decreasing_counters(self):
        native = dict(epoch=4,cpuNs=80,diskRead=6,diskWrite=7,rss=15)
        a = dict(pid=2,start=100,end=120,counters=dict(nodeBodiesProcessedCount=4),rss=0,cpu=0,os=native)
        b = dict(a,start=200,end=210,os=dict(native,cpuNs=85,diskRead=7,rss=17))
        self.assertEqual(summary([a,b])['native'],dict(cpuNs=5,diskRead=1,diskWrite=0,maxRSS=17))
        for os_values in [dict(native,epoch=3),dict(native,cpuNs=79),dict(native,diskWrite=0)]:
            with self.assertRaises(ValueError):
                summary([a,dict(b,os=os_values)])
