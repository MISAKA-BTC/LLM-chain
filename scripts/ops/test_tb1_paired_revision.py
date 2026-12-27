"""Offline release identity checks. All files and version replies are synthetic."""
from pathlib import Path
from subprocess import CompletedProcess,DEVNULL
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from hashlib import sha256

import testnet12_tb1_paired_build as pair
from testnet12_tb1_edge_worker import paired_candidate as src, paired_clock, paid_provider, fee_overlap
from testnet12_tb1_edge_model_gate import PIN


class Bundle(unittest.TestCase):
    def setUp(self):
        self.base=Path(self.enterContext(TemporaryDirectory())).resolve()
        self.folder=self.base/'bin'
        self.folder.mkdir()
        self.names=sorted(pair.PAIR|pair.HELPERS)
        self.meta=dict(pin=src.COMMIT,tree=src.TREE,lock=src.LOCK,flags=dict(RUSTY_KASPA_EXPECTED_COMMIT=src.COMMIT))
        for name in self.names:
            path=self.folder/name
            path.write_bytes(f'{name} {src.COMMIT}'.encode())
            path.chmod(0o700)
        (self.base/'build.exit').write_bytes(b'0')
        self.write()
        self.enterContext(patch.object(pair.local,'node_stack_prefix',return_value=[]))
        self.run_version=self.enterContext(patch.object(pair.subprocess,'run',side_effect=self.reply))

    def write(self):
        outputs={}
        for name in self.names:
            raw=(self.folder/name).read_bytes()
            outputs[name]=dict(size=len(raw),sha256=sha256(raw).hexdigest(),embedded=True)
        (self.base/'build.json').write_bytes(pair.canonical(self.meta))
        (self.base/'output.json').write_bytes(pair.canonical(outputs))
        self.artifacts=pair.local.binaries(self.base)
        self.release=pair.identify(self.base,self.artifacts)

    def reply(self,args,**kwargs):
        name=Path(args[0]).name
        self.assertEqual(args,[str(self.folder/name),'--version'])
        self.assertIs(kwargs['stdin'],DEVNULL)
        self.assertEqual(kwargs['env']['HOME'],str(kwargs['cwd']))
        self.assertNotIn('MISAKA_PAID_DEVNET_CLOCK',kwargs['env'])
        return CompletedProcess(args,0,f'{name} {src.VERSION} {src.COMMIT}\n'.encode(),b'')

    def check(self):
        return pair.verify_revisions(self.base,self.artifacts,self.release)

    def test_roles(self):
        self.assertEqual({src.COMMIT},{paired_clock.SOURCE,paid_provider.COMMIT,fee_overlap.SOURCE,PIN})
        self.assertEqual(sorted(self.check()),self.names)
        self.assertEqual(self.run_version.call_count,4)

    def test_independent_source(self):
        for key in ('tree','lock'):
            with self.subTest(key=key):
                old=self.meta[key]
                self.meta[key]='f'*len(old)
                self.write()
                with self.assertRaisesRegex(ValueError,'source tree'):
                    self.check()
                self.meta[key]=old
        self.run_version.assert_not_called()

    def test_wrong_program_last_digit(self):
        for target in self.names:
            def stale(args,**kw):
                r=self.reply(args,**kw)
                if Path(args[0]).name==target:
                    r.stdout=r.stdout[:-2]+(b'0' if r.stdout[-2:]!=b'0\n' else b'1')+b'\n'
                return r
            self.run_version.side_effect=stale
            with self.subTest(name=target),self.assertRaisesRegex(ValueError,'unexpected version'):
                self.check()

    def test_ambiguous_or_noisy_output(self):
        for fault in ('duplicate','stderr','side-effect','failed','wrong-role'):
            def broken(args,**kw):
                r=self.reply(args,**kw)
                if fault=='duplicate':r.stdout*=2
                if fault=='stderr':r.stderr=b'warning'
                if fault=='side-effect':(kw['cwd']/'created').touch()
                if fault=='failed':r.returncode=1
                if fault=='wrong-role':r.stdout=b'other '+r.stdout
                return r
            self.run_version.side_effect=broken
            with self.subTest(fault=fault),self.assertRaisesRegex(ValueError,'unexpected version'):
                self.check()

    def test_missing_revision(self):
        helper=self.folder/'verify-paid-devnet'
        helper.write_bytes(b'x')
        self.write()
        with self.assertRaisesRegex(ValueError,'missing embedded'):
            self.check()

    def test_changed_program(self):
        for name in self.names:
            path=self.folder/name
            original=path.read_bytes()
            path.write_bytes(b'!'+original[1:])
            with self.subTest(name=name),self.assertRaises(ValueError):
                self.check()
            path.write_bytes(original)
        self.run_version.assert_not_called()

    def test_duplicate_and_extra(self):
        extra=self.folder/'debug'
        extra.mkdir()
        with self.assertRaisesRegex(ValueError,'inventory'):
            self.check()
        extra.rmdir()
        (self.base/'alias').hardlink_to(self.folder/'misaka')
        with self.assertRaisesRegex(ValueError,'aliased'):
            self.check()
        self.run_version.assert_not_called()

    def test_replaced_during_probe(self):
        def replaced(*args,**kwargs):
            p=self.folder/'misaka'
            old=p.rename(self.base/'old')
            p.write_bytes(old.read_bytes())
            p.chmod(0o700)
            return self.reply(*args,**kwargs)
        self.run_version.side_effect=replaced
        with self.assertRaisesRegex(ValueError,'changed before version'):
            self.check()
        self.assertEqual(self.run_version.call_count,1)
