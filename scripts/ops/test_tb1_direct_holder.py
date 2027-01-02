"""Synthetic Holder launch and payment fixtures. No node, signer or live RPC."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from testnet12_tb1_edge_worker import direct_holder as h
from testnet12_tb1_edge_worker import direct_fleet, direct_resident


def digest(i):
    return f'{i:0128x}'


def point(i):
    return dict(transactionId=digest(90),index=i)


def seat(i):
    limits = dict(not_before_daa=40,expires_daa=130,drain_until_daa=200,
                  maximum_actions=10, maximum_fee_per_action_sompi=100,maximum_total_fees_sompi=1000,
                  maximum_reserved_input_sompi=5000000,maximum_signed_bytes=100,maximum_retry_bytes=500,
                  confirmed_change=dict(maximum_depth=9,maximum_outputs=9,maximum_total_sompi=5000000))
    return dict(port=20000+i,payer=digest(10+i),limits=limits,
                inputs=[dict(point(i),availableSompi=5000,capSompi=1000,matureDaa=30)])


def store(path,doc):
    data = h.canonical(doc)
    h.retained(path,data)
    return dict(path=str(path),sha256=sha256(data).hexdigest())


class DirectHolder(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = root = Path(temp.name).resolve()
        self.keys = []
        self.grant = dict(version=1,profile=digest(32),seats=[seat(i) for i in range(4)],
                          archive=dict(maximum_total_claims=10,maximum_live_claims=2,maximum_payload_bytes_per_claim=5000))
        self.fixed = dict(registrations=[dict(keys=[digest(20+i)],payer=digest(40+i),bond=dict(index=i)) for i in range(4)])
        self.native = dict(genesis=digest(1),manifestSha256='1'*64,network='devnet-1',
                           isolatedGc2=dict(profileId=digest(2)),consensusParamsId='2'*64,
                           consensusScheduleId='3'*64,consensusIdentityId='4'*64,build=dict(sourceCommit='1'*40))
        original = ['devnet-1','wire','1'*64,'economics']
        flags = [str(i) for i in range(12)]
        self.paid = dict(profile=original,flags=flags,topology={},launch={k:self.native[k] for k in h.launch.IDENTITY})
        self.topology = dict(profile=original,node=[])
        for i in range(8):
            home = root/f'node-{i+1}'
            (home/'keys').mkdir(mode=0o700, parents=True)
            (home/'p2-db').mkdir(mode=0o700)
            if i < 4:
                self.keys.append(home/'keys')
            self.topology['node'].append(dict(ports=dict(borsh=30000+i),argv=['--paid-devnet-node',*original,*flags,
                        '--devnet','--archival','--utxoindex',f"--appdir={home/'p2-db'}"]))
        bindings = [dict(payer=s['payer'],inputs=deepcopy(s['inputs'])) for s in self.grant['seats']]
        for obj,key,value in [(h.launch,'profile',(original,b'fixture')), (h.launch,'check_custody',None),
                              (h.base,'check_genesis_openssl',None),(h.launch.local,'free_ports',None),
                              (h,'readback',self.fixed),(h,'_allocation',bindings),(h,'_payer',None)]:
            cap = patch.object(obj,key,return_value=value)
            cap.start()
            self.addCleanup(cap.stop)

    def stage(self):
        h.stage(self.root,self.paid,self.native,self.topology,self.grant)
        registrations = [dict(join=point(10+i),registration=point(20+i),bond=point(30+i)) for i in range(4)]
        self.service = dict(launch=self.paid['launch'],models={'model':dict(inputs=[point(50)])},
                            candidates=[dict(registrations=registrations,cumulativeCapSompi=1000)],
                            budgetSompi=dict(roles=5000))
        service = store(self.root/'direct-service-plan.json',self.service)
        self.plan = dict(candidateIndex=0,profile=self.grant['profile'],servicePlanSha256=service['sha256'],
                         lease=dict(not_before_daa=40,expires_daa=120,drain_until_daa=200))
        resident = store(self.root/'direct-resident-plan.json',self.plan)
        self.launch = dict(self.paid['launch'],directService=dict(candidateIndex=0,serviceSha256=service['sha256'],
                                                                  residentSha256=resident['sha256']))
        store(self.root/'after.json',self.native)

    def validate(self):
        return h.validate(self.root,self.launch,self.topology,self.native)

    def test_income_grant_never_substitutes_for_independent_holder_funds(self):
        row = seat(0)
        profile = self.grant['profile']
        native = dict(self.native,splitGenesis=True)
        income = dict(from_block=native['genesis'],maximum_outputs=2,maximum_sompi=10000)
        row['limits']['service_income'] = income
        self.assertEqual(h._policy(native,profile,row)['service_income'],income)
        with self.assertRaises(ValueError):
            h._policy(self.native,profile,row)
        for change in [dict(from_block=digest(11)),dict(maximum_outputs=11),dict(maximum_sompi=4995001),
                       dict(maximum_outputs=0),dict(maximum_sompi=True)]:
            with patch.dict(income,change),self.assertRaises(ValueError):
                h._policy(native,profile,row)
        with patch.dict(row,inputs=[]),self.assertRaises(ValueError):
            h._policy(native,profile,row)
        self.grant['seats'][0] = row
        self.native.update(splitGenesis=True)
        with self.assertRaises(ValueError):
            self.stage()

    def test_four_keys_eight_archives_no_initial_authority(self):
        self.stage()
        self.assertEqual(self.validate(),self.grant)
        for i,row in enumerate(self.topology['node']):
            flags = [f for f in row['argv'] if f.startswith('--palw-tb1-')]
            self.assertEqual(flags, [f'--palw-tb1-custody-dir={self.keys[i]}'] if i<4 else [])
        for i,keys in enumerate(self.keys):
            peers = json.loads((keys/h.PEERS).read_text())
            self.assertEqual(peers['listen'],f'127.0.0.1:{20000+i}')
            self.assertEqual(len(peers['endpoints']),4)
            self.assertFalse(any((keys/name).exists() for name in (h.READY,h.FEES,h.OPERATION)))
        self.topology['node'][7]['argv'].append('--palw-tb1-holder-dir='+str(self.keys[0]))
        with self.assertRaises(ValueError):
            self.validate()

    def test_no_shared_ports_changed_inputs_or_modified_peers(self):
        for key,value in [('port',30000),('port',20000),('inputs',seat(0)['inputs'])]:
            with patch.dict(self.grant['seats'][2],{key:value}),self.assertRaises(ValueError):
                h.stage(self.root,self.paid,self.native,self.topology,self.grant)
        self.stage()
        (self.keys[2]/h.PEERS).write_text('{}')
        with self.assertRaises(ValueError):
            self.validate()

    def test_money_time_capacity_and_collision_are_bounded(self):
        self.stage()
        h._budget(self.service,self.plan,self.grant)
        for key,value in [('maximum_actions',11),('maximum_retry_bytes',499),('maximum_total_fees_sompi',1001),
                          ('expires_daa',119),('drain_until_daa',199),('maximum_reserved_input_sompi',4999)]:
            with patch.dict(self.grant['seats'][0]['limits'],{key:value}),self.assertRaises(ValueError):
                h._budget(self.service,self.plan,self.grant)
        with patch.dict(self.service['budgetSompi'],dict(roles=4999)),self.assertRaises(ValueError):
            h._budget(self.service,self.plan,self.grant)
        self.service['models']['model']['inputs'] = [point(3)]
        with self.assertRaises(ValueError):
            h._budget(self.service,self.plan,self.grant)

    def rpc(self, node, method, request):
        self.assertEqual(method,'getPalwAcceptanceReads')
        coins = []
        for outpoint in request['outpoints']:
            i = int(outpoint.split(':')[1])
            coins.append(dict(outpoint=outpoint,present=True,amount=5000,blockDaaScore=29,
                              scriptVersion=0,scriptHex='76c440'+digest(10+i)+'88a6',isCoinbase=True))
        return dict(sink=digest(5),virtualDaa=50,available=True,reserveBalances=[],outpoints=coins)

    def test_selected_fees_require_all_nodes_scripts_and_maturity(self):
        view = dict(block=digest(5),virtualDaa=50,daa=48,coinbaseSpendMaturity=1)
        cli = Mock(nodes=range(8),rpc=Mock(side_effect=self.rpc))
        h._selected(cli,view,self.grant['seats'],Mock())
        self.assertEqual(cli.rpc.call_count,8)
        with self.assertRaises(direct_fleet.Pending):
            h._selected(cli,dict(view,virtualDaa=51),self.grant['seats'],Mock())
        with self.assertRaises(ValueError):
            h._selected(cli,dict(view,coinbaseSpendMaturity=2),self.grant['seats'],Mock())
        with patch.dict(self.grant['seats'][0],payer=digest(12)),self.assertRaises(ValueError):
            h._selected(cli,view,self.grant['seats'],Mock())

    def test_publisher_backup_never_replaces_the_grant_pin(self):
        from testnet12_tb1_edge_worker.direct_publication import BACKUP
        pin = h.stage(self.root,self.paid,self.native,self.topology,self.grant,publishing=True)
        self.assertEqual(pin['path'],str(self.root/'direct-holder-grant.json'))
        self.assertEqual(h.launch._json(self.root,pin,4<<20),self.grant)
        self.assertTrue((self.keys[0].parent/BACKUP).is_dir())
        for i,keys in enumerate(self.keys):
            pair = json.loads((keys/h.ARCHIVE).read_text())['pairs'][0]
            self.assertEqual(pair['directory'],'.' if not i else 'direct-archive')
            self.assertFalse((keys/pair['backup']).resolve().is_relative_to((keys/pair['directory']).resolve()))

    def test_all_grants_precede_first_activation_and_restart_keeps_originals(self):
        self.stage()
        view = dict(block=digest(5),virtualDaa=50,daa=48,coinbaseSpendMaturity=1)
        ids = [(digest(60+i),digest(70+i)) for i in range(4)]
        def inspect(cli,i,*args):
            doc = json.loads(args[-1].read_text())
            self.assertEqual([r['assignment'] for r in doc['entries']], [ids[i][1]]*3+[ids[i][0]])
            return dict(terms=doc,kind='common-fees',authorityId=digest(80+i),signaturesVerified=False,
                        nativeAdmissionConfirmed=False,runtimeConfigurationInstalled=False)
        def sign(cli,guard,i,folder,kind,terms,keys):
            self.assertEqual(kind,'operation-policy')
            self.assertEqual(keys,[self.keys[i]/'ready-fee.seed'])
            raw = h.canonical(dict(terms=terms))
            h.retained(folder/'operation-policy.signed',raw)
            return digest(i+1),raw
        cli = Mock(nodes=range(8),rpc=Mock(side_effect=self.rpc))
        with patch.object(direct_resident,'_call',side_effect=inspect),patch.object(direct_resident,'_grant',side_effect=sign):
            with patch.object(direct_resident,'_grant',side_effect=RuntimeError('stop')),self.assertRaises(RuntimeError):
                h.authorize(self.keys,self.plan,ids,cli,Mock(),view)
            self.assertFalse(any((p/h.READY).exists() for p in self.keys))
            h.authorize(self.keys,self.plan,ids,cli,Mock(),view)
            cli.rpc.side_effect = AssertionError('must not treat already paid coins as new')
            h.authorize(self.keys,self.plan,ids,cli,Mock(),view)
        for i,keys in enumerate(self.keys):
            self.assertEqual((keys/h.READY).read_bytes(),bytes.fromhex(digest(80+i)))
            with self.assertRaises(ValueError):
                h._ready(keys,digest(99))


class OriginalAllocation(TestCase):
    def test_grant_keeps_all_confirmed_output_caps(self):
        from testnet12_tb1_edge_worker.direct_allocation import f
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            native = dict(manifestSha256='1'*64,genesis=digest(2),build=dict(sourceCommit='1'*40))
            rows = [dict(seat=i,ready=seat(i)['inputs'],readyAddress=digest(10+i),registration=dict(seat=i)) for i in range(4)]
            initial = dict(identity=dict(manifestSha256='1'*64,genesis=digest(2),sourceCommit='1'*40),lanes=rows)
            store(root/'direct-allocation.json',initial)
            confirmed = dict(kind='confirmed',planSha256=f.pin(initial),ready=[r['ready'] for r in rows],
                             registrations=[r['registration'] for r in rows])
            store(root/'direct-allocation-confirmed.json',confirmed)
            with patch.object(f,'script',side_effect=lambda a:'000076c440'+a+'88a6'):
                grant = h.grant_from_allocation(root,native,profile=digest(7),archive={},ports=range(20000,20004),
                                                limits=[seat(i)['limits'] for i in range(4)])
                self.assertEqual(grant['seats'],[seat(i) for i in range(4)])
                confirmed['ready'][2][0]['capSompi'] += 1
                (root/'direct-allocation-confirmed.json').write_bytes(h.canonical(confirmed))
                with self.assertRaises(ValueError):
                    h._allocation(root,native)
