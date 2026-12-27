"""Synthetic custody fixtures and loopback argv. No signer, real keys or live network."""
from hashlib import sha256
from types import SimpleNamespace as NS
import unittest
from unittest.mock import Mock,patch
from testnet12_tb1_trial_progress import issue_once
import test_tb1_paired_inventory as fixture
import testnet12_tb1_paired_resources as res


class ResourceTests(unittest.TestCase):
    def setUp(self):
        self.case=c=fixture.Reconstruct()
        self.addCleanup(c.doCleanups)
        c.setUp()
        c.restart()
        self.i=i=c.finish()
        self.r=r=res.Resources(c.watch,i,43100,'3'*64)
        self.root=c.root
        self.watch=c.watch
        self.watch.authority.approve_pair=Mock()
        self.watch.authority.started=self.watch.started=99
        self.drive=d=NS(root=c.root,cfg=c.cfg,paired_parent=NS(watch=c.watch,started=99),
                        fleet=NS(after=c.native,source_turns=True),session=NS(manifest=c.wire))
        self.capture=NS(fleet=d.fleet,expected=i.plan_pin,plan=res.document(c.root/'paid-input-plan.json'))
        self.caps={'misaka':dict(sha256='a'*64),res.local.NODE:dict(sha256='b'*64)}
        c.cfg['build'].update(outputs=self.caps,directory=str(c.root/'build'))
        c.cfg['profile']+=[c.native['manifestSha256'],str(c.root/'economics.json')]
        c.cfg['extra']=['--tb1-generation-rules',str(c.root/'generation.json'),'f'*64]
        c.cfg['candidates']=[]
        c.cfg['ports']=[[41000+10*i+j for j in range(5)] for i in range(4)]
        for i in range(4):
            res.save(c.root/f'node-{i+1}/keys/mad2-ballot.seed',bytes([22+i])*32)
        ports=res.eight_ports(c.cfg,43100)['ports']
        self.argv=[]
        for i,row in enumerate(ports):
            argv=[str(c.root/'build/bin'/res.local.NODE),'--paid-devnet-node',*c.cfg['profile']]
            argv.extend(f'--{key}=127.0.0.1:{port}' for key,port in zip(res.local.LISTENERS,row,strict=True))
            if i==0:
                argv.extend(['--palw-produce',res.SOURCE_ONLY])
            self.argv.append(argv)
            issue_once(c.root/f'runtime/node-{i+1}.json',dict(argv=argv))
        issue_once(c.root/'connected.json',dict(originMs=100))
        for part in ('base','frame'):
            res.save(c.root/f'job-inputs/smol-{part}.borsh',part.encode())
        self.enterContext(patch.dict(res.PINS,{k:sha256(k.encode()).hexdigest() for k in ('base','frame')}))

    def run_preflight(self):
        with patch.object(res,'require_profile'),patch.object(res.rt.w,'arg_prefix'), \
             patch.object(res.wc,'_check_source') as validate, \
             patch.object(res,'source',return_value=dict(sourceDirectory=str(self.root/'claim-worker-launch/producer-requests'))):
            self.assertTrue(self.r.preflight(self.drive,self.capture,99))
            validate.assert_called_once()

    def test_session_two_inputs(self):
        self.run_preflight()
        self.assertEqual(self.r.static['plan']['maximumRequestsTotal'],3)
        self.assertEqual(len(set(self.r.static['nonces'])),2)
        self.assertEqual(len(self.r.top['node']),8)
        self.assertEqual(self.r.launch['clock']['originMs'],100)
        self.assertEqual(self.r.candidate['nodeBinary']['sha256'],'b'*64)
        self.assertEqual(len(res.model_review.orig.materials(self.i.opening)[0]),14740)
        committee,_,_,_=res.model_review.orig.committee(self.case.wire,self.case.native)
        self.assertEqual(len(committee['serviceSeats']),4)
        for i in range(4):
            self.assertEqual(res.read(self.root/f'node-{i+1}/ballot-journal/signing.seed'),bytes([22+i])*32)
        with self.assertRaises(ValueError):
            self.run_preflight()
        self.watch.authority.approve_pair.assert_not_called()

    def test_missing_authority(self):
        del self.watch.authority.approve_pair
        with self.assertRaisesRegex(ValueError,'approval'):
            self.run_preflight()

    def test_other_registration(self):
        self.i.admission['payerAddress']='foreign'
        with self.assertRaisesRegex(ValueError,'session inputs'):
            self.run_preflight()

    def test_source_flag_removed_or_duplicated(self):
        for i in (0,5):
            path=self.root/f'runtime/node-{i+1}.json'
            raw=path.read_bytes()
            argv=self.argv[i].copy()
            argv.remove(res.SOURCE_ONLY) if i==0 else argv.append(res.SOURCE_ONLY)
            path.unlink()
            issue_once(path,dict(argv=argv))
            with self.assertRaisesRegex(ValueError,'producer'):
                res.topology(self.drive,43100,source_turns=True)
            path.write_bytes(raw)

    def test_first_producer_uses_environment_only(self):
        from testnet12_tb1_first_setup import FirstResources
        self.assertIs(FirstResources._turns, False)
        self.assertIs(res.Resources._turns, True)
        self.drive.fleet.source_turns=False
        def check():
            return res.topology(self.drive,43100,source_turns=FirstResources._turns)
        with self.assertRaisesRegex(ValueError,'producer'):
            check()
        self.argv[0].remove(res.SOURCE_ONLY)
        path=self.root/'runtime/node-1.json'
        def replace(flags):
            path.unlink()
            issue_once(path,dict(argv=flags))
        replace(self.argv[0])
        self.assertEqual(len(check()['node']),8)
        for flag in (res.SOURCE_ONLY+'=true','--palw-produce','--palw-produce=false'):
            replace([*self.argv[0],flag])
            with self.assertRaisesRegex(ValueError,'producer'):
                check()
        replace(self.argv[0][:-1])
        with self.assertRaisesRegex(ValueError,'producer'):
            check()
        replace(self.argv[0])
        for i in range(2,9):
            path=self.root/f'runtime/node-{i}.json'
            for flag in (res.SOURCE_ONLY,'--palw-produce'):
                replace([*self.argv[i-1],flag])
                with self.assertRaisesRegex(ValueError,'producer'):
                    check()
            replace(self.argv[i-1])

    def test_turns_must_match_fleet(self):
        for mode, fleet in [(True,False),(False,True),(0,0),(1,1)]:
            self.drive.fleet.source_turns=fleet
            with self.assertRaisesRegex(ValueError,'handoff'):
                res.topology(self.drive,43100,source_turns=mode)

    def test_unrelated_ballot(self):
        (self.root/'node-4/keys/mad2-ballot.seed').write_bytes(bytes([32])*32)
        with self.assertRaisesRegex(ValueError,'seat'):
            self.run_preflight()
        with self.assertRaises(ValueError):
            self.run_preflight()
        self.watch.authority.approve_pair.assert_not_called()

    def test_ballot_dir_reused(self):
        (self.root/'node-4/ballot-journal').mkdir(mode=0o700)
        with self.assertRaisesRegex(ValueError,'reused'):
            self.run_preflight()
        self.assertFalse((self.root/'node-1/ballot-journal').exists())

    def test_wrong_job_material(self):
        (self.root/'job-inputs/smol-frame.borsh').write_bytes(b'other')
        with self.assertRaisesRegex(ValueError,'paired input'):
            self.run_preflight()
