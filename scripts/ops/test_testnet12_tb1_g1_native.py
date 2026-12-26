from contextlib import ExitStack
import json
from hashlib import sha256
from unittest import TestCase
from unittest.mock import patch
import testnet12_tb1_g1_native as n

TIP, SIDE, ANCHOR, ROOT = [c*128 for c in "1234"]
CP = dict(block=TIP,daa=36042,blue=140001,virtualDaa=36043)
CANDIDATE = dict(daa=36043,blue=140004,parents=[TIP,SIDE],palwStateRoot=ROOT)
IDENTITY = dict(genesis=n.g.PRIOR['genesis'],params='aa'*32,schedule='bb'*32)
BASE=b'{"existing":true}'
def encode(x):
    return json.dumps(x).encode()

class Peer:
    def __init__(self,i):
        self.i=i
        self.who=dict(IDENTITY,peer=str(i),importEpoch=0)
        self.anchor=ANCHOR
        self.previews=0
        self.again=0
        self.response={}
        self.state='absent'
    def call(self,name,args=None):
        if name=='getBlockDagInfo':
            return dict(network='testnet-12',sink=TIP,virtualParentHashes=[TIP,SIDE],virtualDaaScore=36043)
        if name=='getPalwNodeStatus':
            return dict(genesisHash=IDENTITY['genesis'])
        if name=='getServerInfo':
            return dict(isSynced=True)
        if name=='getBlock':
            return dict(block=dict(header=dict(hash=TIP,daaScore=36042,blueScore=140001)))
        if name=='getBlockTemplate':
            h=dict(daaScore=36043,blueScore=140004,parentsByLevel=[[SIDE,TIP]],palwStateRoot=ROOT)
            return dict(isSynced=True,block=dict(header=h,transactions=[dict(subnetworkId="01"+"00"*19)]))
        if name!='getPalwFenceSchedule':
            raise AssertionError(name)
        if args['view']=='tb1-committee':
            value=dict(kind='palwTb1Committee',version=1,network='testnet-12',selectedTip=TIP,
                       nowDaa=36042,selectedTipBlueScore=140001,initialRecovery=dict(state=self.state))
        elif args['view']=='tb1-recovery-anchor':
            tip,anchor=args['key'].split('/')
            value=dict(point=tip,anchor=anchor,parentFinalityPoint=self.anchor,stable=anchor==self.anchor)
        elif args['view']=='tb1-common-recovery-preview':
            tip,packet,daa,blue=args['key'].split('/')
            raw=bytes.fromhex(packet)
            if len(raw)!=1708+10520:
                raise AssertionError(len(raw))
            self.previews+=1
            value=dict(point=tip,candidateClock=[int(daa),int(blue)],committedRoot=ROOT,
                       assignment=n.tb.hash_bytes(n.tb.KEY_BOUND_RECOVERY_CONTEXT,raw[:1708]).hex(),
                       commonRecoveryRuleset=raw[64:96].hex()) | self.response
        else:
            raise AssertionError(args['view'])
        return dict(available=True,found=True,nowDaa=36042,viewJson=json.dumps(value))

class Review(TestCase):
    def setUp(self):
        self.peers=[Peer(i) for i in range(4)]
        self.expected=[dict(p.who) for p in self.peers]
        p=n.g.policy()
        self.rules=dict(genesis=n.g.PRIOR['genesis'],prior_params=n.g.PRIOR['params'],
                        prior_schedule=n.g.PRIOR['schedule'],activation_daa=36038,max_shift=15,
                        daa_after_start=p['windows'],blue_after_result=p['successor'])
        self.rule=n.tb.generation_rule_id(self.rules)
        self.overlay=dict(existing=True,palw_tb1_generation=self.rules)
        stack=ExitStack()
        self.addCleanup(stack.close)
        stack.enter_context(patch.object(n,'PROFILE',sha256(BASE).hexdigest()))
        stack.enter_context(patch.object(n.native,'_pin',side_effect=lambda peer,identity:(peer.who,CP,[TIP,SIDE])))
        stack.enter_context(patch.object(n.native,'boundary',return_value=dict(
            sink=TIP,virtualDaa=36043,parents=[TIP,SIDE],importState=dict(importSessionEpoch=0))))
        stack.enter_context(patch.object(n.native,'post_root',return_value=ROOT))

    def collect(self):
        upgraded=encode(self.overlay)
        release=encode(dict(network='testnet-12',genesis=IDENTITY['genesis'],consensus_params_fingerprint=IDENTITY['params'],
                consensus_schedule_id=IDENTITY['schedule'],external_profile={'profile_sha256':sha256(upgraded).hexdigest()}))
        return n.collect(self.peers,self.expected,BASE,upgraded,release,sha256(release).hexdigest(),self.rule)

    def test_actual_clock_and_no_opening_or_private_export(self):
        result=self.collect()
        self.assertEqual(result['native']['candidateClock'],[36043,140004])
        self.assertEqual(result['stableAnchor'],ANCHOR)
        self.assertEqual(result['successorRule'],self.rule)
        self.assertNotEqual(result['firstSchedule'],self.rule)
        self.assertTrue(all(peer.previews==1 for peer in self.peers))
        self.assertFalse(result['signingAuthorized'] or result['submitted'] or result['reservationsVerified'])
        self.assertFalse({'body','opening','packet'} & result.keys())

    def test_no_recovery_before_selected_fence(self):
        self.rules['activation_daa']=36043
        self.rule=n.tb.generation_rule_id(self.rules)
        with self.assertRaisesRegex(ValueError,'Fence'):
            self.collect()

    def test_fleet_disagreement(self):
        self.peers[1].anchor='57'*64
        with self.assertRaisesRegex(ValueError,'four-node'):
            self.collect()

    def test_occupied(self):
        self.peers[1].state='authorized'
        with self.assertRaisesRegex(ValueError,'unused'):
            self.collect()

    def test_wrong_response(self):
        for response in (dict(committedRoot='99'*64),dict(candidateClock=[36043,140005]),dict(assignment='32'*64)):
            self.peers[3].response=response
            with self.subTest(response=response),self.assertRaises(ValueError):
                self.collect()

    def test_earlier_import_epoch(self):
        self.expected[3]['importEpoch']=1
        with self.assertRaisesRegex(ValueError,'identity'):
            self.collect()

    def test_bad_delta(self):
        self.overlay['existing']=1
        with self.assertRaisesRegex(ValueError,'override'):
            self.collect()

    def test_wrong_rule(self):
        self.rules['max_shift']=14
        self.rule=n.tb.generation_rule_id(self.rules)
        with self.assertRaisesRegex(ValueError,'G1-316'):
            self.collect()
    def test_duplicate_peer(self):
        self.peers[2]=self.peers[0]
        with self.assertRaisesRegex(ValueError,'independent'):
            self.collect()

    def holders(self, *, full=False, **options):
        from test_testnet12_tb1_holder_review import InventoryTests
        import testnet12_tb1_holder_inventory as local
        f=InventoryTests()
        f.setUp()
        for seat,pin in zip(f.inventory['seats'],self.expected,strict=True):
            seat['peer']=pin['peer']
            if full:
                snap=seat['snapshot']
                for key in local.KEYS:
                    if seat['bond']!=6 or key!=local.KEYS[0]:
                        snap['keys'][key]='metadataOnly'
                for name in local.CONFIGS:
                    if snap['configs'][name]=='missing':
                        snap['configs'][name]='01'*32
                _,raw=n.g.candidate.role_terms(CANDIDATE['daa'],316,self.rule)
                snap['configs']['initial-role-terms.borsh']=sha256(raw).hexdigest()
        upgraded=encode(self.overlay)
        release=encode(dict(network='testnet-12',genesis=IDENTITY['genesis'],consensus_params_fingerprint=IDENTITY['params'],
                consensus_schedule_id=IDENTITY['schedule'],external_profile={'profile_sha256':sha256(upgraded).hexdigest()}))
        return n.review_holders(self.peers,self.expected,BASE,upgraded,release,sha256(release).hexdigest(),
            self.rule,inventory=f.inventory,**options)

    def test_missing_installed_contracts_are_not_clearance(self):
        result=self.holders()
        self.assertEqual((result['missingConfigCount'],result['missingKeyMetadataCount']),(20,7))
        self.assertEqual(result['generationSevenEvidenceEnd'],36043+7*316+144)
        self.assertFalse(result['authorityDocumentsChecked'] or result['signingAuthorized'])

    def test_missing_split_pair_blocks_inspection(self):
        with self.assertRaisesRegex(ValueError,'split inventory'):
            self.holders(full=True,cli='unused',copies={})

    def test_native_binding_cannot_be_replaced_by_rule(self):
        p=self.collect()
        p['native']['assignment']=self.rule
        with self.assertRaisesRegex(ValueError,'commitment'):
            n._duty(p,self.rules)

    def test_other_parent_or_funding_view_blocks_inspection(self):
        import testnet12_tb1_holder_authority as authority
        for cp,parents in [(dict(CP,block=SIDE),[TIP,SIDE]),(CP,[TIP])]:
            with self.subTest(cp=cp,parents=parents),patch.object(authority,'_fleet',return_value=dict(
                    authorities=[],selectedFunding=dict(point=cp,virtualParents=parents))):
                with self.assertRaisesRegex(ValueError,'payment view'):
                    self.holders(full=True,cli='unused',copies={},split_inventories={})

    def test_anchor_change_during_holder_funding_review(self):
        import testnet12_tb1_holder_authority as authority
        def inspected(*args,**kwargs):
            for peer in self.peers:
                peer.anchor='46'*64
            return dict(authorities=[dict(admissionFrom=36042,admissionUntilExclusive=40000)]*4,
                        selectedFunding=dict(point=CP,virtualParents=[TIP,SIDE]))
        with patch.object(authority,'_fleet',side_effect=inspected),self.assertRaisesRegex(ValueError,'changed native'):
            self.holders(full=True,cli='unused',copies={},split_inventories={})

    def test_complete_inventory_rechecks_all_fees_no_authority(self):
        import testnet12_tb1_holder_authority as authority
        import testnet12_tb1_ordinary_funding as ordinary
        funding=dict(point=CP,virtualParents=[TIP,SIDE],outpoints=9)
        replies=[dict(admissionFrom=36042,admissionUntilExclusive=40000) for _ in range(4)]
        bundles={i:{'operation-policy':encode(dict(terms=dict(authorized_sources=[
            dict(transactionId='77'*64,index=i)]))),'common-fees':encode(dict(entries=[]))} for i in range(4)}
        with patch.object(authority,'_fleet',return_value=dict(authorities=replies,selectedFunding=funding)), \
             patch.object(ordinary,'confirm_unlocked') as read:
            result=self.holders(full=True,cli='mock',copies=bundles,split_inventories={})
            self.assertFalse(result['signingAuthorized'] or result['paymentAuthorized'] or result['reservationsVerified'])
            self.assertEqual(len(set(read.call_args.args[-1])),9)
            self.assertEqual(read.call_count,1)
            read.side_effect=ValueError('fee locked')
            with self.assertRaisesRegex(ValueError,'fee locked'):
                self.holders(full=True,cli='mock',copies=bundles,split_inventories={})

    def test_wrong_release_network(self):
        upgraded=encode(self.overlay)
        release=encode(dict(network='devnet-1',genesis=IDENTITY['genesis'],consensus_params_fingerprint=IDENTITY['params'],
            consensus_schedule_id=IDENTITY['schedule'],external_profile={'profile_sha256':sha256(upgraded).hexdigest()}))
        with self.assertRaisesRegex(ValueError,'wrong release'):
            n.release_inputs(BASE,upgraded,release,sha256(release).hexdigest(),self.rule)
