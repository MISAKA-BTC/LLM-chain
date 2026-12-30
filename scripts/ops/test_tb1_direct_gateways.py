"""Synthetic files only. No real key material, signing, RPC or node startup."""
from hashlib import sha256, sha3_512
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from testnet12_tb1_edge_worker import direct_gateways as g


def h(i):
    return f'{i:0128x}'


def store(path, data):
    raw = data if isinstance(data,bytes) else g.canonical(data)
    g.retained(path,raw)
    return dict(path=str(path),sha256=sha256(raw).hexdigest())


class Gateways(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = self.root = Path(temp.name).resolve()
        self.dirs = [root/f'node-{i+1}'/'gateway' for i in range(4,8)]
        wire = bytearray(102246)
        wire[:8] = b'MSKPDW10'
        self.public = {i:bytes([i])*2592 for i in range(4,8)}
        for i in (5,6,7):
            offset = 10644+5184*(i+1)
            wire[offset:offset+2592] = self.public[i]
        digest = store(root/g.MANIFEST,bytes(wire))['sha256']
        holder = store(root/'holder.json',dict(profile=h(3),seats=[dict(port=19000)]))
        activation = store(root/'activation.json',dict(release=dict(minimal=dict(genesis=h(1),
                           profile=dict(meter=dict(max_facts_bytes=1024))))))
        self.topology = dict(node=[],minimalGc2Activation=activation,directHolder=holder)
        for i in range(8):
            home = root/f'node-{i+1}'
            home.mkdir(mode=0o700)
            (home/'keys').mkdir(mode=0o700)
            args = ['--utxoindex','--archival',f"--appdir={home/'p2-db'}"]
            self.topology['node'].append(dict(argv=args))
        store(root/'node-1'/'keys'/g.PEERS,dict(listen='127.0.0.1:19000'))
        self.native = dict(network='devnet-1',genesis=h(1),manifestSha256=digest,bondCount=8,
                     consensusParamsId='2'*64,consensusScheduleId='3'*64,consensusIdentityId='4'*64,
                     isolatedGc2=dict(profileId=h(2)),minimalGc2Activation=dict(genesis=h(1),
                     publicDeployment=False,minimalProfileId=h(3),inputPath=activation['path'],inputSha256=activation['sha256']))
        self.paid = dict(launch=dict(directHolder=holder,**{k:self.native[k] for k in g.launch.IDENTITY}))
        limits = dict(not_before_daa=6,expires_daa=25,drain_until_daa=26,
                      maximum_duties=5,maximum_signed_bytes=50_000,maximum_retry_bytes=1_000_000)
        model = store(root/'model.tir',b'fake')
        self.plan = dict(gateways=dict(version=1,limits=[limits.copy() for _ in range(4)],model=model),
                         profile=h(3),model=h(4),job=dict(not_before_daa=7,expires_daa=24,
                         maximum_successor_generations=0,original_fee_inputs=[{},{}]))
        mapping = {g._seed(root,i):v for i,v in self.public.items()}
        for obj,name,fn in [(g.base,'check_genesis_openssl',lambda:None),
                            (g,'_public',lambda path,_:mapping[path]),
                            (g.resident,'_grant',self.grant)]:
            mock = patch.object(obj,name,side_effect=fn)
            mock.start()
            self.addCleanup(mock.stop)
        self.signed = []
        self.guard = Mock()

    def stage(self):
        return g.stage(self.root,self.paid,self.native,self.topology,plan=self.plan)

    def seal(self, successors=False):
        if successors:
            self.plan.update(lease=dict(maximum_successor_generations=1,first_sequence=4,end_sequence_exclusive=13),
                             continuationSha256='c'*64)
            self.plan['job'].update(maximum_successor_generations=1,original_fee_inputs=[{}]*3)
        self.stage()
        store(self.root/'after.json',self.native)
        manifest = self.paid['launch']
        manifest['topology'] = store(self.root/'topology.json',self.topology)
        service = store(self.root/'direct-service-plan.json',dict(launch=manifest))
        self.plan['servicePlanSha256'] = service['sha256']
        material = bytearray(3300)
        material[705:3297] = self.public[4]
        material[321:385] = bytes.fromhex(self.plan['model'])
        self.plan['materialsSha256'] = store(self.root/'direct-job-materials.borsh',bytes(material))['sha256']
        pin = store(self.root/'direct-resident-plan.json',self.plan)
        origin = dict(kind='resident',planSha256=pin['sha256'],initialAuthority=h(5),assignment=h(6),initialSourceAnchor=h(7))
        store(self.root/'direct-resident-origin.json',origin)
        for i in range(4):
            path = self.root/f'node-{i+1}'/'keys'/'direct-resident'
            path.mkdir(mode=0o700)
            store(path/'native-lease.json',dict(derived_lease=dict(version=3,role_epoch=1,source_anchor=h(7),
                  role_assignment=h(6),profile=h(3))))
        self.manifest = dict(manifest,directService=dict(serviceSha256=service['sha256'],residentSha256=pin['sha256']))

    def grant(self, cli, guard, i, stage, kind, terms, paths):
        self.assertFalse(any((p/g.READY).exists() for p in self.dirs))
        self.assertEqual(paths,[g._seed(self.root,i)])
        self.signed.append((i,kind))
        raw = g.canonical(dict(terms=terms,verification_key_hex=self.public[i].hex(),signature_hex='test'))
        store(stage/(kind+'.signed'),raw)
        store(stage/(kind+'.verified'),sha256(raw).digest())
        return h(i),raw

    def cli(self, i, *args):
        self.assertEqual(args[:4],('palw','resident-authority','inspect','--kind'))
        kind,path = args[4],Path(args[6])
        raw = path.read_bytes()
        identity = h(8) if kind=='native-lease' else sha3_512(b'MISAKA/autonomous-worker-configuration/v1'+raw).hexdigest()
        return dict(kind=kind,path=str(path),terms=json.loads(raw),authorityId=identity,
                    signaturesVerified=False,nativeAdmissionConfirmed=False,runtimeConfigurationInstalled=False)

    def authorize(self, lease=h(8)):
        g.authorize(self.root,self.plan,lease,self.cli,self.guard)

    def validate(self):
        g.validate(self.root,self.manifest,self.topology,self.native)

    def test_fleet_catalog_bound_to_all_workers_and_aggregate_duties(self):
        from paid_model_admission_fleet import BASE
        assets = {h(i): store(self.root/f"paid-{i}.tir",bytes([i])) for i in range(1,7)}
        counts = {k:3 if k==self.plan['model'] else 1 for k in assets}
        roots = {BASE:h(50),**{k:h(i+51) for i,k in enumerate(assets)}}
        service = dict(pin=dict(fleetRoots=roots,modelJobCounts=counts), models={k:{} for k in assets},
                       firstModel=self.plan['model'],launch=dict(longRunLimits=dict(modelJobCounts=counts)))
        raw = dict(self.plan,gateways=dict(version=2,limits=self.plan['gateways']['limits']))
        for data, carry in ((assets,False),(None,True)):
            with self.assertRaises(ValueError):
                g.launch._model_inventory(self.root,self.native,service,raw,data,carry)
        with self.assertRaises(ValueError):
            g.launch._model_inventory(self.root,self.native,dict(launch={}),self.plan,assets,True)
        plan = g.launch._model_inventory(self.root,self.native,service,raw,assets,True)
        plan['continuationSha256'] = 'd'*64
        plan['job']['original_fee_inputs'] = [{}]*3
        def check(staged=False):
            return g._records(self.root,self.native,self.topology,plan,staged=staged,service=service)
        with self.assertRaisesRegex(ValueError,'envelope'):
            check()
        for limit in plan['gateways']['limits']:
            limit.update(maximum_duties=8,maximum_signed_bytes=100_000,maximum_retry_bytes=2_000_000)
        with patch.dict(plan['gateways'],version=1),self.assertRaises(ValueError):
            check()
        g.stage(self.root,self.paid,self.native,self.topology,plan=plan,service=service)
        pin,rows = check(True)
        self.assertEqual([r[5]['model'] for r in rows],[plan['gateways']['model']['path']]*4)
        with patch.dict(roots,{h(2):h(300)}),self.assertRaises(ValueError):
            check(True)
        Path(assets[h(1)]['path']).write_bytes(b'other')
        with self.assertRaises(ValueError):
            check(True)

    def test_owner_and_review_install_after_pinned_lease(self):
        self.seal()
        self.validate()
        for i,path in enumerate(self.dirs,4):
            self.assertEqual(list(path.iterdir()),[path/g.MARKER])
            self.assertEqual(self.topology['node'][i]['argv'][-1],f'--palw-tb1-custody-dir={path}')
            self.assertEqual(json.loads((path/g.MARKER).read_bytes())['seat'],i)
        self.assertFalse(self.signed)
        self.authorize()
        self.validate()
        self.authorize()
        self.assertEqual(self.signed,[(i,'worker-policy') for i in range(4,8)])
        for i,path in enumerate(self.dirs,4):
            gateway,worker,policy = [(path/name).read_bytes() for name in g._names(i)]
            self.assertEqual(json.loads(gateway)['collectors'],['127.0.0.1:19000'])
            settings = json.loads(worker)
            if i==4:
                self.assertEqual(settings['leases'],[h(8)])
                self.assertEqual(settings['ownerSeed'],str(g._seed(self.root,i)))
            else:
                self.assertEqual(settings['operator'],g.operator_id(self.public[i]).hex())
            raw = (path/g.MARKER).read_bytes()+b''.join(sha256(data).digest() for data in (gateway,worker,policy))
            self.assertEqual((path/g.READY).read_bytes(),sha256(raw).digest())

    def test_wrong_or_changed_lease_never_reuses_a_grant(self):
        self.seal()
        with self.assertRaises(ValueError):
            self.authorize(h(9))
        self.assertFalse(self.signed)
        self.authorize()
        with self.assertRaises(ValueError):
            self.authorize(h(9))
        self.assertEqual(len(self.signed),4)

    def test_gateway_rejects_lost_ready_or_modified_worker(self):
        self.seal()
        self.authorize()
        path = self.dirs[1]/g._names(5)[1]
        saved = path.read_bytes()
        path.write_bytes(saved+b' ')
        with self.assertRaises(ValueError):
            self.validate()
        path.write_bytes(saved)
        (self.dirs[2]/g.READY).unlink()
        with self.assertRaises(ValueError):
            self.authorize()
        self.assertFalse((self.dirs[2]/g.READY).exists())
        self.assertEqual(len(self.signed),4)

    def test_changed_model_and_duplicated_arguments(self):
        self.seal()
        flag = self.topology['node'][4]['argv'][-1]
        self.topology['node'][6]['argv'].append(flag)
        with self.assertRaises(ValueError):
            self.validate()
        (self.root/'model.tir').write_bytes(b'other')
        with self.assertRaises(ValueError):
            self.authorize()
        self.assertFalse(self.signed)

    def test_owner_extension_is_separately_bound_and_signed(self):
        self.seal(successors=True)
        self.authorize()
        self.assertIn((4,'miner-successors'),self.signed)
        extension = self.dirs[0]/g.EXTENSION
        self.assertEqual(json.loads(extension.read_bytes())['terms']['scope']['initial_authority'],h(5))
        extension.write_bytes(b'{}')
        with self.assertRaises(ValueError):
            self.authorize()

    def test_insufficient_retry_or_duty_caps_before_any_directory(self):
        limits = self.plan['gateways']['limits']
        for key,value in [('maximum_duties',1),('maximum_retry_bytes',999_999),('maximum_signed_bytes',48_000),
                          ('expires_daa',23)]:
            with patch.dict(limits[0],{key:value}),self.assertRaises(ValueError):
                self.stage()
        self.assertFalse(any(path.exists() for path in self.dirs))

    def test_pending_gateway_cannot_be_repurposed(self):
        self.seal()
        store(self.dirs[1]/'ready-fees.json',{})
        with self.assertRaises(ValueError):
            self.authorize()
        self.assertFalse(self.signed)
