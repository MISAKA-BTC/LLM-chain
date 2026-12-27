"""No network, real credentials, or submission. Exercise both sides of the setup split."""
from hashlib import blake2b,sha256,sha3_512
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
from unittest import TestCase
from unittest.mock import patch

from testnet12_mad2_payments import retained
from testnet12_tb1_trial_progress import issue_once,document,canonical
import testnet12_tb1_paired_inventory as inv
from test_tb1_paired_trial import inputs


def public(seed):
    return blake2b(seed).digest()*40+sha256(seed).digest()


class Reconstruct(TestCase):
    def setUp(self):
        self.root=r=Path(self.enterContext(TemporaryDirectory())).resolve()
        self.native,self.source=inputs('6'*128,inv.jobs.provider.COMMIT)
        n=self.native
        keys=[public(bytes([i])*32) for i in range(1,34)]
        _,terms=inv.local.genesis.genesis_terms(b'1'*64,keys[:4],keys[4],keys[5:21],keys[21:25],keys[25:29],keys[29:])
        self.wire=b'MSKPDV09'+struct.pack('<IQQ',1,16,40)+terms+bytes(14002)
        self.bind(self.wire)
        model=inv.local.first_candidate()
        n['deferredListing']=dict(model=model['classId'],artifact=model['inventoryRoot'])
        ref=sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+bytes.fromhex(''.join(model[k] for k in ('classId','inventoryRoot','container','programDisclosureHex')))).hexdigest()
        self.opening=dict(generation=1,artifactRoot=model['inventoryRoot'],descriptor=model['descriptor'],
                          kernelContract='4'*128,registrationRef=ref)
        self.cfg=dict(build=dict(commit=inv.jobs.provider.COMMIT),profile=['devnet-1',str(r/'paid-genesis-v2.borsh')])
        self.watch=NS(root=r,guard=lambda:True,authority=NS(check_setup=lambda:True))
        for i in range(8):
            for j,kind in enumerate(('owner','operator')):
                path=inv.bond_path(r,i,kind)
                path.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
                path.parent.parent.chmod(0o700)
                retained(path,bytes([6+i*2+j])*32)
        retained(r/'paid-genesis-v2.borsh',self.wire)
        retained(r/'economics.json',inv.local.ECONOMICS.read_bytes())
        issue_once(r/'first-listing.json',self.opening)
        (r/'job-inputs').mkdir(mode=0o700)
        issue_once(r/'job-inputs/two-fresh-job-inputs.json',self.source)
        self.enterContext(patch.object(inv.local.genesis,'check_genesis_openssl',return_value='fixture'))
        self.enterContext(patch.object(inv.local.genesis,'_derive_public_key',side_effect=lambda exe,seed:public(seed)))
        self.enterContext(patch.object(inv.local,'job_listing',return_value=self.opening))
        self.peers=[str(i) for i in range(8)]
        self.submit=self.enterContext(patch.object(inv.opening,'prepare_paid',side_effect=self.handoff))

    def bind(self,wire):
        self.native.update(manifestSha256=sha256(wire).hexdigest(),
            premineTxid=blake2b(sha256(wire).digest(),key=b'misaka/paid-devnet-1/premine').hexdigest())

    def handoff(self,root,funded,peers,models,workers,owners):
        self.assertEqual((root,funded,peers,owners),(self.root,'3'*64,self.peers,[6,7]))
        self.assertEqual((len(models),len(workers)),(8,40))
        request=dict(model=models,workers=workers,peers=peers)
        issue_once(root/'paid-input-plan.json',request)
        return request,inv.jobs.funding.pin(request)

    def stage(self):
        return inv.stage(self.watch,self.cfg,self.wire,self.native,self.source)

    def restart(self):
        self.staged=self.stage()
        logs=self.root/'runtime'
        logs.mkdir(mode=0o700)
        for name in ('active','observer-report'):
            issue_once(logs/(name+'.json'),dict(peers=self.peers))

    def finish(self):
        return inv.prepare(self.watch,self.cfg,self.wire,self.native,'3'*64,self.peers,
                           source=self.source,staged=self.staged)

    def test_same_originals(self):
        self.restart()
        item=self.finish()
        self.assertEqual(canonical(inv._snapshot(item)),self.staged)
        self.assertEqual(item.admission['voteSlots'],[0,1,2])
        self.assertEqual(item.admission['deadlineExclusive'],732)
        self.assertEqual(len(item.public),19)
        self.assertEqual(len({r['payerAddress'] for r in item.wallets}),3)
        for owner in (6,7):
            rows=[w for w in item.worker_rows if w['owner']==owner]
            self.assertEqual(sum(w['allocationTargetSompi'] for w in rows),17499250000)
            for row in rows:
                expected=inv.payer_path(self.root,owner)
                if row['stage'] in inv.jobs.w.MINER:
                    expected=inv.bond_path(self.root,owner,'owner')
                if row['stage']=='supplierResponse':
                    expected=inv.bond_path(self.root,owner-2,'owner')
                self.assertEqual(row['payerKeyFile'],str(expected))
                self.assertEqual(row['address'],inv.local.dev_address(item.public[str(expected)]))
        with self.assertRaises(ValueError):
            self.finish()
        self.submit.assert_called_once()

    def test_reuse_rejected(self):
        self.stage()
        with self.assertRaises(ValueError):
            self.stage()

    def test_aliased_key(self):
        path=inv.bond_path(self.root,4,'owner')
        path.unlink()
        path.symlink_to(inv.bond_path(self.root,5,'owner'))
        with self.assertRaises((ValueError,OSError)):
            self.stage()

    def test_wrong_bond(self):
        inv.bond_path(self.root,7,'operator').write_bytes(b'q'*32)
        with self.assertRaisesRegex(ValueError,'bond key'):
            self.stage()
        self.assertFalse(inv.payer_path(self.root,0).parent.exists())

    def test_bond_as_payer(self):
        with patch.object(inv.secrets,'token_bytes',return_value=bytes([6])*32),self.assertRaisesRegex(ValueError,'reused'):
            self.stage()

    def test_payer_twice(self):
        with patch.object(inv.secrets,'token_bytes',return_value=b'z'*32),self.assertRaisesRegex(ValueError,'reused'):
            self.stage()

    def test_safety_alias(self):
        with patch.object(inv.secrets,'token_bytes',return_value=bytes([28])*32),self.assertRaisesRegex(ValueError,'reused'):
            self.stage()

    def test_wrong_committee(self):
        wire=bytearray(self.wire)
        wire[inv.BOND_START+17*inv.KEY_WIDTH]^=1
        self.bind(wire)
        with self.assertRaisesRegex(ValueError,'assignment'):
            inv.identities(bytes(wire),self.native)

    def test_wrong_opening(self):
        (self.root/'first-listing.json').write_bytes(canonical(dict(self.opening,generation=True)))
        with self.assertRaisesRegex(ValueError,'opening'):
            self.stage()

    def test_no_authority(self):
        self.watch.authority.check_setup=lambda:False
        with self.assertRaises(ValueError):
            self.stage()
        self.assertFalse(inv.payer_path(self.root,0).parent.exists())

    def test_no_regeneration(self):
        self.restart()
        path=inv.payer_path(self.root,7)
        path.unlink()
        with self.assertRaises(FileNotFoundError):
            self.finish()
        self.assertFalse(path.exists())
        self.submit.assert_not_called()

    def test_payees_swapped(self):
        self.restart()
        a,b=[inv.payer_path(self.root,i) for i in (6,7)]
        raw=a.read_bytes()
        a.write_bytes(b.read_bytes())
        b.write_bytes(raw)
        with self.assertRaisesRegex(ValueError,'changed paired inventory'):
            self.finish()
        self.submit.assert_not_called()

    def test_mutated_record(self):
        self.restart()
        data=document(self.root/inv.RECORD)
        data['workers'].reverse()
        (self.root/inv.RECORD).write_bytes(canonical(data))
        with self.assertRaises(ValueError):
            self.finish()
        self.submit.assert_not_called()

    def test_old_peer_order(self):
        self.restart()
        self.peers.reverse()
        with self.assertRaises(ValueError):
            self.finish()
        self.submit.assert_not_called()


class Stack(TestCase):
    def test_native_inspection_uses_the_node_stack(self):
        root=Path('/isolated')
        node=Path('/fixture/node')
        for prefix in ([],['launcher','--']):
            with patch.object(inv.local,'node_stack_prefix',return_value=prefix), \
                    patch.object(inv.local.subprocess,'check_output',return_value=b'{}') as proc:
                inv.local.inspect_genesis(root,node,['devnet-1','file name'],'--tb1-first-listing','{}')
                proc.assert_called_once_with([*prefix,node,'--print-paid-devnet-genesis','devnet-1',
                    'file name','--tb1-first-listing','{}'],cwd=root,env=inv.local.environment(root),timeout=120)
