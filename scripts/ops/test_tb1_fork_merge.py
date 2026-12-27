"""Native merge observation checks. These are fixtures and never count as Devnet results."""
from copy import deepcopy
import unittest
from unittest.mock import patch

from testnet12_tb1_fork_merge import exact_parents, merged_tip, request, verify, verify_retained
from testnet12_tb1_fork_plan import plan

SINK, SIDE, JOIN = [str(i)*128 for i in range(1, 4)]


class Merge(unittest.TestCase):
    def setUp(self):
        self.dag = dict(sink=SINK, tipHashes=[SINK,SIDE], virtualParentHashes=[SIDE,SINK], virtualDaaScore=42)
        self.grant = request([self.dag]*8, SINK, SIDE)
        self.before = dict(hash=SINK, timestamp=100, blueScore=90)
        self.block = dict(header=dict(hash=JOIN, parentsByLevel=[[SIDE,SINK]], powAlgoId=8, timestamp=200,
                                      daaScore=42, blueScore=92),
                          verboseData=dict(selectedParentHash=SINK, isChainBlock=True, hash=JOIN,
                              blockKind='LEGACY_HEARTBEAT', mergeSetBluesHashes=[SINK,SIDE],
                              mergeSetRedsHashes=[], transactionIds=['coin']),
                          transactions=[dict(subnetworkId='01'+'00'*19, inputs=[], verboseData=dict(transactionId='coin'))])

    def test_no_ordinary_authority(self):
        self.assertEqual(self.grant,dict(mergeCoinbaseOnlySink=SINK, otherParent=SIDE, daa=42))
        for n in (0,4,7,9):
            with self.assertRaises(ValueError):
                request([self.dag]*n, SINK, SIDE)
        for change in [dict(sink=SIDE),dict(tipHashes=[SINK]),dict(virtualParentHashes=[SIDE,SIDE]),
                       dict(virtualDaaScore=43),dict(virtualParentHashes=[SIDE,SINK,JOIN])]:
            with self.assertRaises(ValueError):
                request([self.dag]*7+[dict(self.dag,**change)], SINK, SIDE)

    def test_joined_tip_cannot_stand_in_for_merge_block(self):
        self.assertTrue(exact_parents(self.dag, SINK, SIDE))
        self.assertFalse(merged_tip(self.dag,SINK))
        self.assertEqual(verify(self.block,self.grant,self.before), JOIN)
        for group,key,value in [('header','powAlgoId',0),('header','blueScore',91),('header','daaScore',41),
                                ('header','parentsByLevel',[[SINK]]),('header','parentsByLevel',[[SINK,JOIN]]),
                                ('verboseData','mergeSetBluesHashes',[SINK]), ('verboseData','isChainBlock',False),
                                ('verboseData','selectedParentHash',SIDE), ('verboseData','transactionIds',[])]:
            bad=deepcopy(self.block)
            bad[group][key]=value
            with self.assertRaises(ValueError, msg=key):
                verify(bad,self.grant,self.before)

    def test_red_membership_does_not_inflate_blue_score(self):
        self.block['verboseData'].update(mergeSetBluesHashes=[SINK],mergeSetRedsHashes=[SIDE])
        with self.assertRaises(ValueError):
            verify(self.block,self.grant,self.before)
        self.block['header']['blueScore']=91
        self.assertEqual(verify(self.block,self.grant,self.before), JOIN)
        self.block['transactions'][0]['inputs'].append({})
        with self.assertRaises(ValueError):
            verify(self.block,self.grant,self.before)

    def test_ibd_requires_real_side_body(self):
        from pathlib import Path
        old = dict(header=dict(hash=SIDE), verboseData=dict(isHeaderOnly=False,transactionIds=['id']),
                   transactions=[dict(outputs=[1])])
        def fetch(path):
            return {'merge.json':dict(block=self.block,constraint=self.grant),
                    'short1.json':dict(block=old),'long3.json':dict(block=dict(header=self.before))}[path.name]
        with patch('testnet12_tb1_fork_merge.load',side_effect=fetch):
            for changed in ('header','body','pass'):
                received = deepcopy(old)
                if changed=='header':
                    received['verboseData']['isHeaderOnly']=True
                if changed=='body':
                    received['transactions'][0]['outputs']=[2]
                with patch('testnet12_tb1_fork_merge.read_body',side_effect=[self.block,received]):
                    if changed=='pass':
                        self.assertEqual(verify_retained(None,Path('fixture'),JOIN)['side'],SIDE)
                    else:
                        with self.assertRaises(ValueError):
                            verify_retained(None,Path('fixture'),JOIN)

    def test_no_results_inherited_for_merge(self):
        rows = plan('fixture',dict(nativeMerge=True))['cases']
        self.assertEqual(len(rows),46)
        self.assertTrue(all(x['status']=='NOT_RUN' and '合流ブロック' in x['plan'] for x in rows))


class MergeCapability(unittest.TestCase):
    @patch('testnet12_tb1_fork_merge.subprocess.check_output')
    @patch('testnet12_tb1_fork_merge.digest', return_value='pin')
    def test_pinned_candidate_must_support_exact_wire(self, digest, help_output):
        from testnet12_tb1_fork_merge import check_node
        build = dict(directory='/fixture')
        with self.assertRaisesRegex(ValueError, 'changed merge'):
            check_node(build, 'different')
        help_output.assert_not_called()
        help_output.return_value = 'older node\n'
        with self.assertRaisesRegex(ValueError, 'lacks'):
            check_node(build, 'pin')
        help_output.return_value = 'Isolated heartbeat restriction: mergeCoinbaseOnlySink + otherParent + daa\n'
        check_node(build, 'pin')
        self.assertEqual(help_output.call_args.args[0][-1], '--help')
