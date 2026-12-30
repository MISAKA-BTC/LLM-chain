"""Unsigned input handoff. No live decoder, launch, or production-sized model."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_tb1_paired_inputs as inputs
from test_tb1_paired_trial import inputs as fixture


class Material(unittest.TestCase):
    def setUp(self):
        home = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.root = home/'private'
        self.root.mkdir(mode=0o700)
        self.dest = self.root/'job-inputs'
        self.assets = inputs.Assets(**{name:home/name for name in inputs.PINS})
        for name in inputs.PINS:
            p = getattr(self.assets,name)
            p.write_bytes(name.encode())
            p.chmod(0o700)
        self.enterContext(patch.dict(inputs.PINS,{k:sha256(k.encode()).hexdigest() for k in inputs.PINS}))
        self.wire = b'MSKPDV09'.ljust(85812,b'\0')+b'opening'
        self.enterContext(patch.object(inputs,'OPENING',sha256(b'opening').hexdigest()))
        self.n,_ = fixture('7'*128,inputs.job_plan.provider.COMMIT)
        self.n['manifestSha256'] = sha256(self.wire).hexdigest()
        inputs.retained(self.root/'paid-genesis-v2.borsh',self.wire)
        inputs.retained(self.root/'economics.json',inputs.local.ECONOMICS.read_bytes())
        self.records = inputs.verify(self.assets)
        self.decode = self.enterContext(patch.object(inputs.subprocess,'check_output',side_effect=self.decoder))
        self.fault = None

    def test_inspector_matches_the_node_before_setup(self):
        from testnet12_tb1_edge_worker import paired_candidate as native
        expected = f"inspect-paid-job native {native.VERSION} {native.COMMIT}\n".encode()
        for reply in (expected, expected[:-3], b"old build", expected + b"extra"):
            result = inputs.subprocess.CompletedProcess([], 0, reply, b"")
            with patch.object(inputs.subprocess, "run", return_value=result) as run:
                if reply == expected:
                    inputs.verify_inspector(self.assets, self.records, native.COMMIT)
                else:
                    with self.assertRaises(ValueError):
                        inputs.verify_inspector(self.assets, self.records, native.COMMIT)
                self.assertEqual(run.call_args.args[0], [self.assets.inspector, "--version"])

    def decoder(self,cmd,**kw):
        self.assertEqual(kw['cwd'],self.dest)
        self.assertEqual(kw['env'],inputs.local.environment(self.dest))
        self.assertEqual(cmd[:2],[self.assets.inspector,'devnet-1'])
        self.assertEqual(cmd[-3:-1],[self.dest,self.assets.tokenizer])
        first = Path(cmd[-1]).name == 'fresh-job-1.txt'
        row = inputs._geometry(self.n,23390 if first else 15420)
        if first and self.fault=='replace':
            self.assets.tokenizer.write_bytes(b'changed')
        if not first:
            if self.fault == 'bool':
                row['seasoningEpochs'] = True
            if self.fault == 'token':
                row['jobTokenIds'] = [23390]
            if self.fault == 'stale':
                row['genesis'] = '8'*128
            if self.fault == 'mass':
                row['directComputeMass'] -= 1
            if self.fault == 'duplicate':
                return b'{"genesis":"wrong",'+inputs.canonical(row)[1:]
        return inputs.canonical(row)

    def prepare(self):
        return inputs.prepare(self.root,self.n,self.wire,self.assets,self.records,lambda:None)

    def again(self,raw):
        return inputs.recheck(self.root,self.n,self.wire,self.assets,self.records,raw)

    def test_checked_pair(self):
        raw = self.prepare()
        source,plan = self.again(raw)
        self.assertEqual([j['inputTokens'] for j in plan['jobs']],[[23390],[15420]])
        self.assertEqual(source['artifact'],str(self.assets.artifact))
        self.assertEqual(plan['maximumRequestsTotal'],3)
        with self.assertRaises(FileExistsError):
            self.prepare()
        self.assertEqual(self.decode.call_count,2)

    def test_wrong_worker_before_output(self):
        self.n['build']['sourceCommit'] = '3'*40
        with self.assertRaises(ValueError):
            self.prepare()
        self.assertFalse(self.dest.exists())
        self.decode.assert_not_called()

    def test_wrong_wire(self):
        self.wire += b'x'
        with self.assertRaises(ValueError):
            self.prepare()
        self.decode.assert_not_called()

    def test_replaced_between_inputs(self):
        self.fault='replace'
        with self.assertRaisesRegex(ValueError,'asset replaced'):
            self.prepare()
        self.assertEqual(self.decode.call_count,1)
        self.assertFalse((self.dest/inputs.REPORT).exists())

    def test_bad_decoder_before_invocation(self):
        self.assets.inspector.write_bytes(b'wrong binary')
        self.records['inspector']=inputs.stamp(self.assets.inspector)
        with self.assertRaisesRegex(ValueError,'decoder'):
            self.prepare()
        self.decode.assert_not_called()

    def test_wrong_model_bytes(self):
        self.assets.artifact.write_bytes(b'different')
        with self.assertRaisesRegex(ValueError,'artifact'):
            inputs.verify(self.assets)

    def test_symlink(self):
        path = self.assets.base
        path.rename(path.with_suffix('.data'))
        path.symlink_to(path.with_suffix('.data'))
        with self.assertRaises(ValueError):
            inputs.verify(self.assets)

    def test_replaced_even_with_same_bytes(self):
        raw=self.prepare()
        new=self.assets.tokenizer.with_suffix('.new')
        new.write_bytes(self.assets.tokenizer.read_bytes())
        new.replace(self.assets.tokenizer)
        with self.assertRaisesRegex(ValueError,'approved paid inputs'):
            self.again(raw)

    def test_recheck_every_file(self):
        raw=self.prepare()
        for path in sorted(self.dest.iterdir()):
            original=path.read_bytes()
            path.write_bytes(original+b' ')
            with self.subTest(path.name),self.assertRaises(ValueError):
                self.again(raw)
            path.write_bytes(original)
        self.again(raw)

    def test_changed_input_and_report(self):
        raw=self.prepare()
        data=inputs.parse(raw)
        data['jobs'].reverse()
        changed=inputs.canonical(data)
        (self.dest/inputs.REPORT).write_bytes(changed)
        for pin in (raw,changed):
            with self.assertRaises(ValueError):
                self.again(pin)

    def reject_second(self,fault):
        self.fault=fault
        with self.assertRaises(ValueError):
            self.prepare()
        first=self.dest/'decoded-1.json'
        self.assertEqual(inputs.parse(first.read_bytes())['jobTokenIds'],[23390])
        self.assertFalse((self.dest/'decoded-2.json').exists())
        self.assertFalse((self.dest/inputs.REPORT).exists())
        with self.assertRaises(FileExistsError):
            self.prepare()

    def test_bool(self): self.reject_second('bool')
    def test_repeated_token(self): self.reject_second('token')
    def test_foreign_genesis(self): self.reject_second('stale')
    def test_different_mass(self): self.reject_second('mass')
    def test_duplicate_field(self): self.reject_second('duplicate')
