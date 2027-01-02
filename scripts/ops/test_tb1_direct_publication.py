"""Synthetic, read-only CLI receipts. No actual custody, payments, workers or network."""
from hashlib import blake2b
import json
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from testnet12_tb1_edge_worker import direct_job, direct_publication as pub


def h(i):
    return f'{i:0128x}'


def point(n):
    return dict(transactionId=h(1),index=n)


def publication():
    return dict(
        publisher=dict(version=2,packetName='direct-mining.json',maximumGroups=12,maximumRetainedBytes=65536,
                       maximumGroupFeeSompi=90,maximumTrackedClaims=2,purposes=['exec','original','supply','final',
                          'work_fault',dict(award=dict(max_requests=1,session_max_requests=3))]),
        collector=dict(version=2,maximumPackets=16,maximumBytes=1<<20),
        payments=dict(version=2,not_before_daa=20,expires_daa=90,drain_until_daa=130,
                      maximum_actions=8,maximum_fee_per_action_sompi=3,maximum_total_fees_sompi=24,
                      maximum_service_sompi=36,maximum_reserved_input_sompi=1500,
                      maximum_signed_bytes=2<<20,maximum_retry_bytes=10<<20))


class Publication(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.keys = self.root/'node-1'/'keys'
        self.keys.mkdir(mode=0o700,parents=True)
        (self.keys.parent/pub.BACKUP).mkdir(mode=0o700)
        self.plan = dict(candidateIndex=0,model=h(5),profile=h(6),decision=h(7),publication=publication(),
                         servicePlanSha256='5'*64,materialsSha256='6'*64,
                         job=dict(original_fee_inputs=[point(1),point(2)],review_fee_inputs=[point(3),point(4)],
                                  not_before_daa=25,expires_daa=80,maximum_total_review_fees_sompi=60,
                                  maximum_total_original_fees_sompi=20,maximum_total_reward_sompi=80))
        funding = dict(decision=h(7),inputs=[point(k) for k in range(1,5)],limitSompi=180,availableSompi=200)
        limits = dict(not_before_daa=10,expires_daa=90,drain_until_daa=150,
                      maximum_fee_per_action_sompi=10,maximum_total_fees_sompi=120)
        self.grant = dict(profile=h(6),seats=[dict(payer=h(10+i),limits=limits,inputs=[point(10+i)]) for i in range(4)])
        self.service = dict(launch={},firstModel=h(5),models={h(5):funding},candidates=[dict(cumulativeCapSompi=40)],
                            budgetSompi=dict(pub.CEILINGS),pin=dict(awardSource=dict(node=0,sessionMaxRequests=3,maxRequests=[1,1])))
        self.policy = dict(consensus_params='1'*64,consensus_schedule='2'*64,genesis=h(8),payer=h(10),
                           network=h(9),fast_final_profile=h(6),**limits)

    def valid(self):
        return pub.validate(self.plan,self.service,self.grant)

    def test_original_miner_route_is_local_and_cannot_inject_an_authority(self):
        spec = self.plan['publication']
        panel = '127.0.0.1:23800'
        miner = '[::1]:23801'
        spec['direct'] = dict(providers=[panel,dict(miner=miner)],timeout_ms=250,max_bytes=65536,public_reserve_ms=30000)
        pub._settings(self.plan)
        for bad in [dict(miner=panel),dict(miner='192.0.2.1:23800'),dict(miner=miner,key=h(1)),
                    dict(owner=miner),dict(miner=1),dict(miner=miner,payer=h(2)),dict(miner=[miner])]:
            with self.subTest(bad=bad), patch.dict(spec['direct'],providers=[panel,bad]), self.assertRaises(ValueError):
                pub._settings(self.plan)

    def test_direct_reader_requires_a_bounded_local_work_fault_lane(self):
        spec=self.plan['publication']
        spec['direct']=dict(providers=['127.0.0.1:23800','[::1]:23801'],timeout_ms=250,
                            max_bytes=65536,public_reserve_ms=30000)
        pub._settings(self.plan)
        for invalid in (dict(providers=[]),dict(providers=['192.0.2.1:23800']),dict(timeout_ms=0),
                        dict(providers=['127.0.0.1:1']*2),dict(providers=['[::1]:0']),
                        dict(providers=['127.0.0.1:65536']),dict(providers=['[::1%en0]:32']),
                        dict(max_bytes=True),dict(public_reserve_ms=0),dict(payer=h(1))):
            with patch.dict(spec['direct'],invalid), self.assertRaises(ValueError):
                pub._settings(self.plan)
        with patch.dict(spec['publisher'],packetName=pub.DIRECT),self.assertRaises(ValueError):
            pub._settings(self.plan)
        spec['publisher']['purposes'].remove('work_fault')
        with self.assertRaises(ValueError):
            pub._settings(self.plan)

    def test_separate_mailbox_and_original_archive_without_nested_roots(self):
        old = dict(version=1,pairs=[dict(directory='direct-archive',backup='direct-backup')])
        for seat in (1,2,3):
            self.assertEqual(pub.archive(seat,old),old)
        pair, = pub.archive(0,old)['pairs']
        hot,cold = ((self.keys/pair[k]).resolve(strict=True) for k in ('directory','backup'))
        self.assertEqual(hot,self.keys)
        self.assertFalse(hot.is_relative_to(cold) or cold.is_relative_to(hot))
        self.assertEqual(pub.environment(self.root,self.plan),
                         dict(MISAKA_HEARTBEAT_PALW_PACKET=str(self.keys/'direct-mining.json')))
        for name in ('../elsewhere.json','common-fees.json','./nested.json','changed.packet',pub.PUBLISHER):
            with patch.dict(self.plan['publication']['publisher'],packetName=name),self.assertRaises(ValueError):
                pub.environment(self.root,self.plan)

    def test_finite_job_fee_input_and_session_caps(self):
        self.assertTrue(self.valid())
        spec = self.plan['publication']
        for where,change in [(spec['payments'],dict(maximum_total_fees_sompi=25)),
                             (spec['payments'],dict(maximum_actions=4097)),
                             (spec['payments'],dict(maximum_retry_bytes=1)),
                             (spec['payments'],dict(not_before_daa=26)),
                             (spec['payments'],dict(leases=[h(20)])),
                             (spec['collector'],dict(maximumPackets=5)),
                             (spec['collector'],dict(maximumBytes=(64<<20)+1)),
                             (spec['publisher'],dict(maximumRetainedBytes=0)),
                             (spec['publisher'],dict(purposes=['exec','original','supply','original'])),
                             (spec['publisher']['purposes'][-1]['award'],dict(session_max_requests=4)),
                             (self.plan['job'],dict(review_fee_inputs=[point(1),point(4)])),
                             (self.grant['seats'][0],dict(inputs=[point(2)])),
                             (self.service['budgetSompi'],dict(roles=519)),
                             (self.service['budgetSompi'],dict(external=1)),
                             (self.service['models'][h(5)],dict(limitSompi=159))]:
            with self.subTest(change=change),patch.dict(where,change),self.assertRaises(ValueError):
                self.valid()

    def test_actual_borsh_review_amounts_and_payer(self):
        raw = bytearray(482)
        struct.pack_into('<6Q',raw,434,3,5,5,4,4,90)
        fee = bytes([1])*2592
        with patch.object(pub.resident,'_read',return_value=b'{}'),patch.object(pub.resident,'_pin',return_value=b'{}'), \
             patch.object(pub.resident,'_materials',return_value=(None,fee,raw)), \
             patch.object(direct_job,'active_profile',return_value=dict(review=dict(max_replacements=1))):
            self.assertEqual(pub.validate_materials(self.root,self.plan),
                             blake2b(fee,key=b'kaspa-pq-v2/address/mldsa87').hexdigest())
            raw[442]=6
            with self.assertRaises(ValueError):
                pub.validate_materials(self.root,self.plan)

    def test_only_first_seat_can_install_exact_fee_plan_and_verified_lease(self):
        cli = Mock()
        guard = Mock()
        for i in (1,2,3):
            home = self.root/f'node-{i+1}'/'keys'
            home.mkdir(mode=0o700,parents=True)
            self.assertEqual(pub.entries(cli,i,home,self.plan,self.policy,h(20),guard),[])
            self.assertIsNone(pub.payments(cli,i,home,self.plan,self.policy,h(20),h(21),guard))
            pub.retained(home/pub.COLLECTOR,b'{}')
            with self.assertRaises(ValueError):
                pub.entries(cli,i,home,self.plan,self.policy,h(20),guard)
        cli.assert_not_called()

        def inspect(seat,_,command,action,*args):
            self.assertEqual((seat,command,action),(0,'resident-authority','inspect'))
            terms = json.loads(Path(args[args.index('--input')+1]).read_bytes())
            kind = args[args.index('--kind')+1]
            if kind!='common-fees':
                self.assertEqual(args[args.index('--consensus-params')+1],'1'*64)
                self.assertEqual(args[args.index('--consensus-schedule')+1],'2'*64)
            code = {'minimal-collector':22,'resident-publication':23,'common-fees':21}[kind]
            return dict(terms=terms,authorityId=h(code),kind=kind,signaturesVerified=False,
                        nativeAdmissionConfirmed=False,runtimeConfigurationInstalled=False)
        args = inspect,0,self.keys,self.plan,self.policy,h(20)
        with patch.object(pub,'validate_materials',return_value=h(10)), \
             patch.object(pub.resident,'_grant',return_value=(h(24),b'verified')) as signer:
            self.plan['publication']['direct']=dict(providers=['127.0.0.1:30340',{'miner':'[::1]:30341'}],timeout_ms=300,
                                                   max_bytes=65536,public_reserve_ms=90000)
            entries = pub.entries(*args,guard)
            read=json.loads((self.keys/pub.DIRECT).read_bytes())
            self.assertEqual(read,dict(version=1,genesis=self.policy['genesis'],authority=h(23),
                                       options=self.plan['publication']['direct']))
            with patch.dict(self.plan['publication']['direct'],max_bytes=90000),self.assertRaises((ValueError,FileExistsError)):
                pub.entries(*args,guard)
            self.assertEqual([r['assignment'] for r in entries],[h(22),h(22),h(23)])
            self.assertEqual([r['packet'] for r in entries],list(pub.PACKETS))
            self.assertEqual(json.loads((self.keys/pub.PUBLISHER).read_bytes())['leases'],[h(20)])
            plan = dict(genesis=h(8),entries=[{}]*4+entries,maximum_fee_sompi=10)
            pub.retained(self.keys/'direct-resident'/'common-fees.json',pub.canonical(plan))
            with self.assertRaises(ValueError):
                pub.payments(*args,h(31),guard)
            signer.assert_not_called()
            self.assertEqual(pub.payments(*args,h(21),guard),h(24))
            self.assertEqual(signer.call_args.args[4],'minimal-payments')
            self.assertEqual(signer.call_args.args[5]['fee_plan'],h(21))
            self.assertEqual(signer.call_args.args[6],[self.keys/'ready-fee.seed'])
            self.assertEqual((self.keys/pub.PAYMENTS).read_bytes(),b'verified')
            with self.assertRaises(ValueError):
                pub.entries(*args[:-1],h(30),guard)
