"""Synthetic local file pairs and private argument parser failures."""
from hashlib import sha256
from pathlib import Path
from subprocess import CompletedProcess, DEVNULL
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_tb1_paired_build as pair


class PairedBuild(unittest.TestCase):
    def setUp(self):
        self.build = Path(self.enterContext(TemporaryDirectory())).resolve()
        (self.build/'bin').mkdir()
        self.node = self.build/'bin'/pair.local.NODE
        self.cli = self.build/'bin/misaka'
        self.commit = '1'*40
        self.cli.write_bytes(self.commit.encode())
        self.node.write_bytes(self.commit.encode()+pair.SOURCE_ONLY[2:].encode())
        (self.build/'build.json').write_bytes(pair.canonical(dict(pin=self.commit)))
        (self.build/'build.exit').write_bytes(b'0')
        self.artifacts, self.release = self.freeze()

    def freeze(self, *helpers):
        outputs = {}
        for p in (self.node,self.cli,*helpers):
            p.chmod(0o700)
            outputs[p.name] = dict(size=p.stat().st_size,sha256=sha256(p.read_bytes()).hexdigest(),embedded=p not in helpers)
        (self.build/'output.json').write_bytes(pair.canonical(outputs))
        artifacts = pair.local.binaries(self.build)
        return artifacts,pair.identify(self.build,artifacts)

    def helpers(self):
        helpers = [self.build/'bin'/name for name in sorted(pair.HELPERS)]
        for file in helpers:
            file.write_bytes(file.name.encode())
        return helpers

    def test_preparation_needs_both_helpers(self):
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.verify_tools(self.build,self.artifacts,self.release)
        first,second = self.helpers()
        with self.assertRaisesRegex(ValueError,'inconsistent'):
            self.freeze(first)
        artifacts,release = self.freeze(first,second)
        pair.check(self.build,artifacts,release)
        pair.verify_tools(self.build,artifacts,release)
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.verify_tools(self.build,artifacts,self.release)

    def test_helper_replacement(self):
        helpers = self.helpers()
        artifacts,release = self.freeze(*helpers)
        file = helpers[0]
        file.write_bytes(b'x'*file.stat().st_size)
        with self.assertRaisesRegex(ValueError,'digest'):
            pair.verify_tools(self.build,artifacts,release)
        artifacts,_ = self.freeze(*helpers)
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.verify_tools(self.build,artifacts,release)

    def test_nonexecutable_or_aliased_helper(self):
        helpers = self.helpers()
        artifacts,release = self.freeze(*helpers)
        file = helpers[1]
        file.chmod(0o600)
        with self.assertRaisesRegex(ValueError,'helper'):
            pair.verify_tools(self.build,artifacts,release)
        file.chmod(0o700)
        target = file.rename(self.build/'moved')
        file.symlink_to(target)
        with self.assertRaisesRegex(ValueError,'helper'):
            pair.verify_tools(self.build,artifacts,release)

    def test_pair(self):
        pair.check(self.build,self.artifacts,self.release)

    def test_mixed_pair_even_with_rewritten_metadata(self):
        self.cli.write_bytes(b'other'+self.cli.read_bytes())
        with self.assertRaises(ValueError):
            pair.local.binaries(self.build)
        current,_ = self.freeze()
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.check(self.build,current,self.release)

    def test_swapped_roles(self):
        self.node.write_bytes(self.cli.read_bytes())
        self.cli.write_bytes(self.commit.encode()+pair.SOURCE_ONLY.encode())
        current,_ = self.freeze()
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.check(self.build,current,self.release)

    def test_changed_build_record(self):
        (self.build/'build.json').write_bytes(pair.canonical(dict(pin=self.commit,flags=['changed'])))
        with self.assertRaisesRegex(ValueError,'unreviewed'):
            pair.check(self.build,self.artifacts,self.release)

    def test_mismatched_metadata(self):
        (self.build/'output.json').write_bytes(b'{}')
        with self.assertRaisesRegex(ValueError,'inconsistent'):
            pair.check(self.build,self.artifacts,self.release)

    def test_flag_required_in_node(self):
        self.node.write_bytes(self.commit.encode())
        with self.assertRaisesRegex(ValueError,'source option'):
            pair.check(self.build,*self.freeze())

    def test_embedded_claim_is_insufficient(self):
        for path in (self.cli,self.node):
            raw = path.read_bytes()
            path.write_bytes(raw.replace(self.commit.encode(),b'2'*40))
            with self.assertRaisesRegex(ValueError,'embedded'):
                pair.check(self.build,*self.freeze())
            path.write_bytes(raw)


class Parser(unittest.TestCase):
    def setUp(self):
        self.root = Path('/isolated')
        self.cfg = dict(build=dict(directory='/pinned'),
                        profile=['devnet-1','/isolated/paid-genesis-v2.borsh','1'*64,'/isolated/economics.json'],
                        extra=['--tb1-generation-rules','/isolated/generation.json','2'*64])
        self.native = dict(manifestSha256='1'*64,tb1Generation=dict(inputSha256='2'*64))
        self.enterContext(patch.object(pair.local,'node_stack_prefix',return_value=[]))
        self.run_native = self.enterContext(patch.object(pair.subprocess,'run'))
        self.stop = b'private RFC12 node: paid Devnet requires --devnet\n'

    def test_probe_cannot_select_devnet(self):
        self.run_native.return_value = CompletedProcess([],1,b'',self.stop)
        pair.probe(self.root,self.cfg,self.native)
        args,kw = self.run_native.call_args
        self.assertEqual(args[0],['/pinned/bin/'+pair.local.NODE,'--paid-devnet-node',
                                  *self.cfg['profile'],*self.cfg['extra'],'--palw-produce','--palw-moe3-source-only'])
        self.assertIs(kw['stdin'],DEVNULL)
        self.assertEqual(kw['env'],pair.local.environment(self.root))

    def test_reject_unknown_flag_success_or_unrelated_error(self):
        for rc,out,err in [(0,b'',self.stop),(1,b'unexpected',self.stop),(1,b'',b'unknown flag'),
                           (2,b'',self.stop),(1,b'',b'error '+self.stop)]:
            self.run_native.return_value = CompletedProcess([],rc,out,err)
            with self.assertRaises(ValueError):
                pair.probe(self.root,self.cfg,self.native)

    def test_reject_extra_flags_and_injected_hash(self):
        for key in ('profile','extra'):
            self.cfg[key].append('--devnet')
            with self.assertRaises(ValueError):
                pair.probe(self.root,self.cfg,self.native)
            self.cfg[key].pop()
        self.cfg['extra'][2] = self.native['tb1Generation']['inputSha256'] = '--devnet'
        with self.assertRaises(ValueError):
            pair.probe(self.root,self.cfg,self.native)
        self.run_native.assert_not_called()
