"""Synthetic public inventories only. Never opens a signer or a wallet."""
from hashlib import blake2b
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch,Mock

from testnet12_tb1_edge_worker import direct_original as o


def h(i):
    return f'{i:0128x}'


def point(i):
    return dict(transactionId=h(20),index=i)


class Original(TestCase):
    def setUp(self):
        self.native = dict(premineTxid=h(20),genesis=h(21),consensusParamsId='1'*64,consensusScheduleId='2'*64)
        self.job = bytes(448)+o.direct_job._prompt([1,2])
        self.review = bytes(194)+o.r._point(point(4))
        stock = dict(inputs=[point(i) for i in range(8,16)],limitSompi=60)
        self.service = dict(models={h(1):stock})
        grant = dict(original_fee_inputs=[point(8),point(9)],review_fee_inputs=[point(10),point(11)],
                     maximum_total_reward_sompi=20,maximum_total_original_fees_sompi=10,
                     maximum_total_review_fees_sompi=10,not_before_daa=10,expires_daa=20)
        self.jobs = [dict(ordinal=i,prompt=[1,2],supplier=dict(bond=point(3),lot=i+1,principal=5,
                     maximumTotalFee=3,maxUntilExclusive=50,responseFees=[1,1],reuseResponseChange=False,
                     responseInputs=[point(12+2*i),point(13+2*i)])) for i in range(2)]
        self.production = dict(maximumSignedBytes=1024,maximumRetainedBytes=4096,jobs=self.jobs,
                               **dict(zip(o.CAPS,[10,6,4])))
        self.plan = dict(model=h(1),profile=h(3),job=grant,originalProduction=self.production,
                         gateways=dict(model=dict(path='/models/one')))

    def check(self):
        return o._terms(self.native,self.plan,self.service,self.job,self.review)

    def test_stock_must_be_funded_distinct_and_bounded(self):
        self.assertEqual(self.check(),(4,3))
        for i in (3,4,8,10,12,16):
            with patch.dict(self.jobs[1]['supplier'],responseInputs=[point(i),point(15)]),self.assertRaises(ValueError):
                self.check()
        for delta in (dict(lot=1),dict(principal=6),dict(bond=point(4)),dict(responseFees=[1,2])):
            with patch.dict(self.jobs[1]['supplier'],delta),self.assertRaises(ValueError):
                self.check()
        with patch.dict(self.service['models'][h(1)],limitSompi=59),self.assertRaises(ValueError):
            self.check()
        with patch.dict(self.jobs[0],prompt=[2,1]),self.assertRaises(ValueError):
            self.check()

    def test_response_stock_uses_the_supplier_and_the_whole_pair_mandate(self):
        from testnet12_tb1_edge_worker import direct_allocation
        public = [bytes([i])*2592 for i in (1,2,3)]
        expected = blake2b(public[2],key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        duty = dict(local_evidence=dict(concurrent_cases=2,openings_per_case=859))
        def read():
            return o.response_stock(None,self.native,self.plan,self.service)
        with patch.object(o,'validate',return_value=([],public)),patch.object(direct_allocation,'_duty',return_value=duty):
            self.assertEqual(read(),[(h(20)+':'+str(i),1,expected) for i in range(12,16)])
            self.service['models'][h(1)]['twoClaimReserveSompi'] = 10
            with self.assertRaisesRegex(ValueError,'confirmed change'):
                read()
            for row in self.jobs:
                row['supplier'].update(reuseResponseChange=True,maximumTotalFee=3436)
            self.assertEqual(read(),[(h(20)+':'+str(i),1718,expected) for i in range(12,16)])
            self.jobs[1]['supplier']['responseFees'][1] = 2**64-1
            with self.assertRaises(ValueError):
                read()

    def test_template_only_after_joint_ready_and_all_consents(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            keys = root/'node-1'/'keys'
            keys.mkdir(mode=0o700,parents=True)
            paths = [keys/str(i) for i in range(3)]
            pubs = [bytes([i+1])*2592 for i in range(3)]
            def read(cli,seat,*args):
                raw = args[-1].read_bytes()
                return dict(terms=o.r._document(raw),kind='original-settings',authorityId=blake2b(raw).hexdigest(),
                            signaturesVerified=False,nativeAdmissionConfirmed=False,runtimeConfigurationInstalled=False)
            def grant(cli,guard,seat,stage,kind,terms,signers,*,public):
                self.assertFalse((keys/o.SETTINGS).exists())
                self.assertEqual(signers,paths)
                self.assertEqual([p.read_text() for p in public],[p.hex() for p in pubs])
                if kind=='original-template':
                    self.assertEqual((terms['base_authority'],terms['job_template']),(h(90),h(91)))
                return h(90),o.canonical(terms)
            with patch.object(o,'validate',return_value=(paths,pubs)),patch.object(o.r,'_call',side_effect=read), \
                 patch.object(o.r,'_grant',side_effect=grant):
                o.install(root,self.native,self.plan,self.service,h(91),Mock(),Mock())
            settings = o.r._document((keys/o.SETTINGS).read_bytes())
            self.assertEqual((settings['version'],settings['jobs']),(3,[]))
            self.assertEqual(o.r._document((keys/o.POLICY).read_bytes())['maximumJobs'],2)
            self.assertFalse((keys/o.r.TEMPLATE).exists())
