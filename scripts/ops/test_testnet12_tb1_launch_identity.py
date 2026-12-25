"""Unsigned handoff checks, before consuming an isolated setup window."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from test_testnet12_tb1_edge_worker import fixture, c, w, h
from testnet12_tb1_isolated_rules import generation_bytes, isolated_id
from testnet12_mad2_payments import canonical
from testnet12_tb1_trial_local import LISTENERS


class InitialLaunch(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        args = fixture(self.root, b'MSKPDV09')
        self.base = args['launch_base']
        self.native = args['static']['native']
        self.profile = args['static']['candidate']['profile']
        plan = w.launch.read(Path(c.__file__).with_name('trial-spec.json'))['follow_plan']
        self.rules = dict(self.native['tb1Generation']['rules'], edge_commitments=[h(i) for i in (1,2,3)], follow_plan=plan)

    def descriptor(self, raw):
        path = self.root/'descriptor.json'
        path.write_bytes(raw)
        pin = dict(path=str(path), sha256=sha256(raw).hexdigest())
        return w.launch.generation_pin(pin, self.native['genesis'])[1]

    def test_both_pins_and_original_bytes(self):
        legacy = self.descriptor(canonical(self.rules))
        data = dict(rules=self.rules, firstExecV4Daa=142)
        raw = generation_bytes(data)
        meta = self.descriptor(raw)
        self.assertEqual(meta, dict(data, id=isolated_id(self.rules), inputSha256=sha256(raw).hexdigest()))
        self.assertEqual(legacy['id'], meta['id'])
        self.assertNotEqual(legacy['inputSha256'], meta['inputSha256'])
        self.assertNotIn('firstExecV4Daa', legacy)
        with self.assertRaises(ValueError):
            w.launch.check_generation_metadata(dict(tb1Generation=legacy), meta)

    def test_wrong_activation_profile_or_envelope(self):
        outer = dict(tb1=self.rules, first_exec_v4_daa=142)
        for bad in (dict(outer, first_exec_v4_daa=143), dict(outer, extra=1),
                    dict(outer, tb1=dict(self.rules, activation_daa=142)),
                    dict(outer, tb1=dict(self.rules, edge_commitments=[h(1)]*3))):
            with self.assertRaises(ValueError):
                self.descriptor(canonical(bad))
        with self.assertRaises(ValueError):
            self.descriptor(canonical(outer)+b' ')

    def test_manifest_ready_before_approval(self):
        launch = c.launch_identity(self.base,self.native,self.profile,100)
        for field in ('manifestSha256','consensusParamsId','consensusScheduleId'):
            self.assertEqual(launch[field], self.native[field])
            with self.assertRaises(ValueError):
                c.launch_identity(dict(launch, **{field:'changed'}),self.native,self.profile,100)
        self.assertNotIn('originMs',self.base['clock'])
        self.assertEqual(launch['clock']['originMs'],100)
        for origin in (True,0,101):
            with self.assertRaises(ValueError):
                c.launch_identity(launch,self.native,self.profile,origin)

    def test_map_five_ports_with_no_duplicates(self):
        ports = list(range(42800,42805))
        args = [f'--{name}=127.0.0.1:{port}' for name,port in zip(LISTENERS,ports,strict=True)]
        self.assertEqual(c.worker_ports(args,ports),dict(p2p=42800,borsh=42801,json=42802,grpc=42803,evm=42804))
        for wrong in (args[:2],args+args[:1],[args[0].replace('127.0.0.1','0.0.0.0'),*args[1:]]):
            with self.assertRaises(ValueError):
                c.worker_ports(wrong,ports)

    def test_only_offline_provider_decoder_omits_worker_flags(self):
        prefix=['cli','--network','devnet-1','--rpc','127.0.0.1:42801','--paid-devnet-profile','file','mining']
        self.assertEqual(c.runtime.provider_inspection(prefix,'request'),
                         ['cli','--network','devnet-1','mining','inspect-paid-inputs','--manifest','request'])
        self.assertIn('--paid-devnet-profile',prefix)
        prefix[2]='testnet-12'
        with self.assertRaises(ValueError):
            c.runtime.provider_inspection(prefix,'request')
