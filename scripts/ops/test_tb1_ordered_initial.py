"""Ordinary initial G1/G2 handoff using synthetic public inputs. No worker is launched."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
from struct import pack
from tempfile import TemporaryDirectory
from unittest import TestCase

import test_tb1_first_funding as single
import test_testnet12_tb1_edge_worker as edge
import test_testnet12_tb1_initial_window as window
import testnet12_tb1_paired_inputs as inputs
from testnet12_tb1_edge_worker import job_plan, worker_connection as connection, worker_path as w
from testnet12_tb1_edge_worker.scope import FIRST
from testnet12_tb1_edge_worker.ordered_preflight import estimate


def configure(native):
    native.update(fullDaa=16,recoveryDaa=40,bondCount=8)
    desc = native['tb1Generation']
    rules = desc['rules']
    words = [v for n in (269,285,288) for v in (n,n+3,2,1,*([0]*8))]
    rules.update(daa_after_start=[[156,162],[162,170],[284,316]],
                 edge_commitments=['01'*64,'02'*64,'03'*64],
                 follow_plan=pack('<8s37Q',b'TB1FPL01',7,*words).hex())
    desc.update(firstExecV4Daa=142,id=w.generation_rule_id(rules))
    desc['inputSha256'] = sha256(inputs.generation_bytes(desc)).hexdigest()


class Material(TestCase):
    def setUp(self):
        item = self.fixture = single.FirstInputs()
        self.addCleanup(item.doCleanups)
        item.setUp()
        self.args = item.args

    def test_initial_pair_separate_from_earlier_contracts(self):
        raw = inputs.prepare_ordered(*self.args, lambda:None)
        source, plan = inputs.recheck_ordered(*self.args, raw, lambda:None)
        self.assertIs(source['selectedSeries'], True)
        self.assertEqual(self.fixture.decode.call_count, 2)
        self.assertEqual(plan['observation'], FIRST)
        self.assertEqual(plan['maximumRequestsTotal'], 3)
        self.assertEqual(sum(plan['money']['additionalTwoDedicatedGenesisInputFees'].values()), 5554025)
        self.assertEqual([j['watchWindow'] for j in plan['jobs']], [
            dict(latestExecCloseDaa=276,panelReleaseDaa=285,latestPossibleFinalDaa=292),
            dict(latestExecCloseDaa=612,panelReleaseDaa=619,latestPossibleFinalDaa=628)])
        with self.assertRaises(ValueError):
            inputs.recheck(*self.args, raw)
        with self.assertRaises(ValueError):
            inputs.recheck_first(*self.args, raw, lambda:None)
        with self.assertRaises(ValueError):
            job_plan.derive(self.fixture.n, source, inputs.local.ECONOMICS.read_bytes())
        (self.fixture.root/'generation.json').write_bytes(b'other')
        with self.assertRaises(ValueError):
            inputs.recheck_ordered(*self.args, raw, lambda:None)

    def test_no_reuse_of_later_pair_or_single(self):
        raw = inputs.prepare(*self.args, lambda:None)
        with self.assertRaises(ValueError):
            inputs.recheck_ordered(*self.args, raw, lambda:None)


class Ordered(TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        args = self.args = edge.fixture(root,b'MSKPDW09')
        static = self.s = args['static']
        native = static['native']
        desc = native['tb1Generation']
        previous = desc['inputSha256']
        configure(native)
        static['candidate']['tb1Generation']['sha256'] = desc['inputSha256']
        for node in static['topology']['node']:
            node['argv'][node['argv'].index(previous)] = desc['inputSha256']
        src = inputs._source(root/'job-inputs', native, inputs.Assets(*(root/k for k in inputs.PINS)), FIRST)
        static['source'] = src
        plan,clock,post = job_plan.derive(native,src,inputs.local.ECONOMICS.read_bytes(),first_window=True)
        static.update(plan=plan,clock=clock,post=post)
        static['candidate']['approvedPlanSha256'] = sha256(w.encode(plan)).hexdigest()
        report = args['report']
        coins = connection._checkpoint(args['funding_plan'],report,args['report_pin'])
        self.bindings,self.panel = connection._inventory(static,args['manifest'],args['model_rows'],
            args['verified_public'],args['funding_plan'],report,coins)
        self.initial = item = window.InitialWindow()
        item.setUp()
        item.g['execWindow']['jointReadyBlock'] = item.p['parent']
        aux = {b'TB1COA01'+bytes.fromhex(item.g['assignment']): bytes.fromhex(item.g['authority'])}
        model = dict(selectedBlock=item.p['sink'], model=dict(model=job_plan.SMOL,
                     effectiveAdmissionBlock=edge.h(700),miningAuthorized=True,effectiveAdmissionYes=True,
                     containerBinding=True))
        capital = dict(tipBlock=item.p['sink'],bondActive=True,bond=native['premineTxid']+':0',
                       pending=[dict(model=job_plan.SMOL,amountSompi=plan['model']['capitalSompi'])],
                       effective=[],pendingPromotionDaa=1452,pendingPromotionEpoch=2,pendingSinceEpoch=0,
                       sequence=1,assigned=True)
        quote = dict(limits=dict(max_reward=window.EXEC_PRICE,max_purchase_sompi=0,min_out=0,
                                max_purchase_units=0,max_lp_sompi=0,max_lp_units=0),
                     price_limits=dict(max_output_slippage_bps=0,max_purchase_impact_bps=0))
        confirmed = dict(report['confirmed'], block=item.p['sink'], outputs=report['confirmed']['outputs'][9:])
        static.update(confirmed=confirmed,views=[v[9:] for v in report['views']],aux=aux,
            committee=item.view,cut=item.p,proposal=item.proposal,model=model,capital=capital,
            quotes=[quote,deepcopy(quote)],predecessor=None,first_allocations=item.allocations())
        static['requirements']['roles'] = self.roles()
        args['launch_base']['clock'] = dict(mode='wall')

    def roles(self):
        return w.ordinary_roles(**{k:self.s[k] for k in ('plan','source','predecessor','committee',
            'cut','proposal','aux','native','clock','post','model')})

    def test_ordinary_launch_binds_full_inventory(self):
        from testnet12_tb1_trial_local import LISTENERS
        args,s = self.args,self.s
        native,c = s['native'],s['candidate']
        inputs.retained(s['root']/'economics.json',inputs.local.ECONOMICS.read_bytes())
        inputs.retained(Path(c['tb1Generation']['path']),inputs.generation_bytes(native['tb1Generation']))
        for node in s['topology']['node']:
            b = node['ports']['borsh']
            ports = [b-1,b,b+1,b+2,b+3]
            node['argv'].extend(f'--{flag}=127.0.0.1:{port}' for flag,port in zip(LISTENERS,ports) if port!=b)
            node['ports'] = connection.worker_ports(node['argv'],ports)
        base = args['launch_base']
        launch = connection.launch_identity(base,native,c['profile'],None,ordered=True)
        self.assertEqual(launch['clock'],dict(mode='wall'))
        def check():
            connection._check_source(s,args['manifest'],w.encode(s['plan']),launch,args['funding_plan'])
        check()
        with self.assertRaises(ValueError):
            connection.launch_identity(base,native,c['profile'],1,ordered=True)
        for invalid in [dict(mode='wall',originMs=1),dict(mode='accelerated')]:
            launch['clock'] = invalid
            with self.assertRaises(ValueError):
                check()
        launch['clock'] = base['clock']
        s['post']['from_daa'] += 1
        with self.assertRaisesRegex(ValueError,'ordered contract'):
            check()
        s['post']['from_daa'] -= 1
        s['topology']['node'][7]['ports']['evm'] += 1
        with self.assertRaises(ValueError):
            check()

    def test_selected_workers(self):
        prepared = w.assemble(**self.s)
        files,miner,argv,bindings = prepared
        self.assertEqual(bindings, self.bindings)
        self.assertEqual(argv[-3:],['--manifest-sha256',miner['manifest']['sha256'],'--after-selected-final'])
        series = json.loads(files[Path(miner['manifest']['path'])])
        self.assertEqual(len(bindings),40)
        self.assertEqual(len(self.panel),2)
        g = self.initial.g
        self.assertEqual(series['assignments'][0]['assignment'],g['assignment'])
        self.assertEqual(series['assignments'][1]['assignment'],dict(
            eligible_after=g['authority'],accepted=edge.h(700),max_hops=1))
        inspection = dict(genesis=series['genesis'],authorizedJobs=2,jobs=[])
        for i,job in enumerate(series['assignments']):
            reg = json.loads(files[Path(job['request'])])
            self.assertEqual(reg['accepted'],edge.h(700))
            self.assertEqual(reg['quote']['valid_from'],[157,457][i])
            self.assertEqual(reg['quote']['funding_bond']['index'],6+i)
            inspection['jobs'].append(dict(assignment=job['assignment'],slot=i,
                fundingInputs=[edge.f.out(*k) for k,(slot,stage,*_) in bindings.items()
                               if slot==i and stage not in w.life.FOLLOWER_FEES.values()],
                eligibleReplayActors=list(self.s['panel_actors'].values()),
                producerActor=edge.h(110+i),executorActor=edge.h(210+i)))
        def follow():
            return w.followers(prepared,inspection,self.args['launch_base'],self.s['candidate'],
                               self.s['native'],self.s['topology'],'producer',final_node=0)
        grants,manifest,commands = follow()
        self.assertEqual(len(commands),11)
        self.assertEqual(commands[0],argv)
        for i,(role,cmd) in enumerate(zip(manifest['workers'][1:],commands[1:],strict=True)):
            self.assertEqual('--series-outbox' in cmd, i>=5)
            if i>=5:
                self.assertEqual(cmd[-6:],['--series-manifest',miner['manifest']['path'],'--series-sha256',
                    miner['manifest']['sha256'],'--series-outbox',miner['outbox']])
                self.assertEqual(role['seriesManifestSha256'],miner['manifest']['sha256'])
                self.assertEqual(role['assignment'], w.launch.job_selector(series['assignments'][1]['assignment']))
            op = json.loads(grants[Path(role['request']['path'])])['operation']
            if op['stage']=='award':
                self.assertEqual(op['source_authority']['session_max_requests'],3)
        self.check_short_plan(grants,manifest,inspection)
        self.args['launch_base']['clock'] = dict(mode='accelerated')
        with self.assertRaisesRegex(ValueError,'miner ordering'):
            follow()
        self.args['launch_base']['clock'] = dict(mode='wall')
        argv.pop()
        with self.assertRaisesRegex(ValueError,'miner ordering'):
            follow()

    def check_short_plan(self,files,manifest,inspection):
        import tb1_short_plan as short
        import tb1_selected_series as series
        from testnet12_tb1_edge_worker.paid_runtime import prepare_replay_areas
        root = self.s['root']
        def pin(path,raw):
            path.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
            inputs.retained(path,raw)
            return dict(path=str(path),sha256=sha256(raw).hexdigest())
        for path,raw in files.items():
            self.assertTrue(path.is_relative_to(root))
            pin(path,raw)
        Path(manifest['workers'][0]['outbox']).mkdir(mode=0o700)
        prepare_replay_areas(root/'panel-worker-preparation',
                             [j['eligibleReplayActors'] for j in inspection['jobs']],files)
        base = connection.launch_identity(self.args['launch_base'],self.s['native'],
                                           self.s['candidate']['profile'],None,ordered=True)
        _,wire,_,economics = self.s['topology']['profile']
        pin(Path(wire),self.args['manifest'])
        base['releaseProfileSha256'] = pin(Path(economics),inputs.local.ECONOMICS.read_bytes())['sha256']
        base['topology'] = pin(root/'topology.json',w.encode(self.s['topology']))
        base['workers'] = manifest['workers']
        for key in ('nodeBinary','workerBinary'):
            base[key] = pin(Path(base[key]['path']),key.encode())
        basefile,folder,reader = root/'base.json',root/'inspection',root/'reader'
        pin(basefile,w.encode(base))
        pin(reader,b'fixture')
        report = short.init(basefile,folder,reader,session='synthetic')
        self.assertEqual(len(report['groups']['NOT_RUN']),46)
        self.assertEqual(len(report['tb1']['NOT_RUN']),6)
        plan = json.loads((folder/'launch.json').read_bytes())
        rows = series.targets(plan,fresh=True)
        self.assertEqual([r['slot'] for r in rows],[0,1])
        self.assertEqual(rows[0]['firstAuthority'],rows[1]['predecessor'])
        self.assertEqual([len(r['panels']) for r in rows],[3,3])
        Path(rows[0]['journal']).write_bytes(b'{}')
        with self.assertRaises(ValueError):
            series.targets(plan,fresh=True)

    def test_stale_or_unapproved_snapshot(self):
        for change in [dict(effectiveAdmissionYes=False), dict(miningAuthorized=False),
                       dict(effectiveAdmissionBlock='wrong'), dict(model=edge.h(6))]:
            with self.subTest(change=change):
                old=self.s['model']['model']
                self.s['model']['model']=dict(old,**change)
                with self.assertRaises(ValueError):
                    self.roles()
                self.s['model']['model']=old
        self.s['model']['selectedBlock'] = edge.h(801)
        with self.assertRaises(ValueError):
            self.roles()

    def test_no_extension_and_no_early_reuse(self):
        self.s['plan']['roles']['originalWindowBounds']['generation1']['panelReleaseDaa'] += 316
        with self.assertRaises(ValueError):
            self.roles()
        self.s['plan']['roles']['originalWindowBounds']['generation1']['panelReleaseDaa'] -= 316
        self.s['first_allocations'][0]['firstExecPool']['models'][0]['status']='used'
        with self.assertRaises(ValueError):
            w.assemble(**self.s)


    def test_milestones_are_estimates_only(self):
        review = estimate(self.s['native'], proposal=self.initial.proposal)
        self.assertEqual(review['longOperationSeconds'],43200)
        milestones = review['milestones']
        for key,ms in [('recovery',4800000),('firstPanel',34200000),
                       ('secondPanel',74280000),('seventhService',244440000)]:
            self.assertEqual(milestones[key]['estimatedMs'],ms)
        self.assertEqual(milestones['recovery']['setupMeanMsCeiling'],75000)
        self.assertEqual(milestones['seventhService']['setupPlusLongMeanMsCeiling'],46200000//2037)
        self.assertFalse(milestones['recovery']['withinSetup'])
        self.assertFalse(milestones['firstPanel']['withinShort'])
        self.assertTrue(milestones['firstPanel']['withinSetupPlusLong'])
        self.assertFalse(milestones['secondPanel']['withinSetupPlusLong'])
        for key in ('qualification','launchAuthorized','signingAuthorized'):
            self.assertIs(review[key],False)

    def test_milestones_reject_changed_contract(self):
        native = self.s['native']
        with self.assertRaises(ValueError):
            estimate(native,successors=5)
        self.initial.proposal['rounds']['PANEL']['deadlineExclusiveDaa'] += 1
        with self.assertRaises(ValueError):
            estimate(native,proposal=self.initial.proposal)
        native['tb1Generation']['id'] = '1'*128
        with self.assertRaises(ValueError):
            estimate(native)


class Inventory(TestCase):
    def setUp(self):
        import test_tb1_paired_inventory as base
        from testnet12_tb1_trial_progress import issue_once
        f = self.f = base.Reconstruct()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.cfg['clock'] = dict(mode='wall')
        f.source.update(selectedSeries=True)
        rules = edge.fixture(f.root,b'MSKPDV09')['static']['native']['tb1Generation']['rules']
        f.native['tb1Generation']['rules'] = dict(rules,genesis=f.native['genesis'])
        configure(f.native)
        inputs.retained(f.root/'generation.json',inputs.generation_bytes(f.native['tb1Generation']))
        home = f.root/'job-inputs'
        (home/inputs.REPORT).unlink()
        issue_once(home/inputs.ORDERED_REPORT,f.source)
        self.args = f.watch,f.cfg,f.wire,f.native

    def test_initial_reservations_survive_restart(self):
        import testnet12_tb1_paired_inventory as inventory
        from testnet12_tb1_trial_progress import issue_once
        f = self.f
        staged = inventory.stage(*self.args,f.source,ordered=True)
        self.assertEqual(json.loads(staged)['clockReview'],estimate(f.native))
        logs = f.root/'runtime'
        logs.mkdir(mode=0o700)
        for name in ('active','observer-report'):
            issue_once(logs/(name+'.json'),dict(peers=f.peers))
        rebuilt = inventory.prepare(*self.args,'3'*64,f.peers,source=f.source,staged=staged,ordered=True)
        self.assertEqual(rebuilt.plan['observation'],FIRST)
        self.assertEqual(len(rebuilt.worker_rows),40)
        self.assertEqual(len(rebuilt.model_rows),8)
        self.assertEqual(rebuilt.owners,[6,7])
        self.assertFalse((f.root/inventory.RECORD).exists())
        self.assertFalse((f.root/inventory.FIRST_RECORD).exists())
        with self.assertRaises(ValueError):
            inventory.prepare(*self.args,'3'*64,f.peers,source=f.source,staged=staged,ordered=True)

    def test_acceleration_rejected_before_custody(self):
        import testnet12_tb1_paired_inventory as inventory
        self.f.cfg['clock'] = dict(mode='accelerated')
        with self.assertRaisesRegex(ValueError,'ordinary clock'):
            inventory.stage(*self.args,self.f.source,ordered=True)
        self.assertFalse((self.f.root/inventory.ORDERED_RECORD).exists())
        self.assertFalse(any(inventory.payer_path(self.f.root,i).exists() for i in inventory.PAYERS))


class DirectInitialOrder(TestCase):
    """No RPC or signing. Each fixture uses four independent synthetic packets."""
    def setUp(self):
        from test_tb1_direct_fleet import direct_tx,h
        from testnet12_selected_carrier import transaction_hash
        from testnet12_tb1_edge_worker import direct_setup
        self.setup = direct_setup
        self.h = h
        self.tx = [direct_tx(i) for i in range(4)]
        self.ids = [transaction_hash(tx,identifier=True) for tx in self.tx]
        self.grants = [h(500+i) for i in range(4)]
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.network = Path(self.tmp.name).resolve()
        for i in range(4):
            (self.network/f'node-{i+1}/keys').mkdir(mode=0o700,parents=True)
        self.native = dict(network='devnet-1',genesis=h(100),build=dict(sourceCommit='a'*40),
            consensusParamsId='b'*64,consensusScheduleId='c'*64,manifestSha256='d'*64,
            tb1Generation=dict(rules=dict(activation_daa=1)),tb1DirectService=dict(configuration=h(132),assignment=h(133)),
            tb1CarriageVersion=2,tb1CarriageRulesId=h(135))
        self.view = dict(self.native,block=h(201),parent=h(200),sourceCommit='a'*40,assignment=h(133),daa=6,
                         stateRoot=h(202),registrations=[None]*4,start=None,legacyRecoveryUsed=False)
        self.fixed = dict(startUntilDaa=10,serviceUntilDaa=80,evidenceUntilDaa=160,exposureSompi=55)
        self.view['initialPosition'] = dict(blue=10,daa=7,root=h(999))
        self.signed,self.sent,self.pending = [],[],set()
        self.confirm = lambda:None

    def cli(self,i,*args):
        v,h = self.view,self.h
        if args[1]=='submit-paid-hex64':
            self.assertEqual(self.signed,list(range(4)))
            self.sent.append(i)
            return dict(transactionIds=[self.ids[i]])
        info = dict(signed=False,submitted=False,approval=self.grants[i],action='register',seat=i,
                    genesis=v['genesis'],configuration=h(132),assignment=v['assignment'],
                    registrations=[r['id'] if r else h(0) for r in v['registrations']],
                    pinnedBlock=v['block'],committedParent=v['parent'],candidateDaa=7,startUntilExclusive=10,
                    serviceUntilExclusive=80,evidenceUntilExclusive=160,exposureSompi=55,
                    joinInput=self.tx[i]['inputs'][0]['previousOutpoint'],
                    startInput=dict(transactionId=h(1102),index=i),candidateBlue=10,
                    initialPosition=deepcopy(v['initialPosition']))
        if '--approved' in args:
            self.signed.append(i)
            info.update(signed=True,packet=args[-1],transactionId=self.ids[i])
            Path(args[-1]).write_text(json.dumps(dict(genesis=v['genesis'],pinned_block=v['block'],
                source_parent=v['parent'],transactions=[self.tx[i]])))
        return info

    def drive(self,cli=None):
        return self.setup.drive(self.network,self.native,self.fixed,self.view,self.grants,cli or self.cli,
                                lambda:None,queued=lambda saved:set(saved)&self.pending,confirm=self.confirm)

    def test_four_originals_before_any_send_then_await_the_selected_child(self):
        result = self.drive()
        self.assertEqual(result['kind'],'await-selection')
        self.assertEqual([c['transactionId'] for c in result['candidates']],self.ids)
        self.drive()
        self.assertEqual(sorted(self.sent),list(range(4)))
        self.assertEqual(self.signed,list(range(4)))
        self.view['block'] = self.h(301)
        self.view['registrations'][3]=dict(id=self.h(310),seat=3)
        self.pending.update([0,1,2])
        self.assertEqual([c['seat'] for c in self.drive()['candidates']],[0,1,2])
        self.assertEqual(len(self.sent),4)
        self.assertEqual(len(self.signed),4)

    def test_market_version_keeps_other_relays_when_one_submission_is_interrupted(self):
        self.native['tb1CarriageVersion']=3
        def interrupted(i,*args):
            if args[1]=='submit-paid-hex64' and i==1:
                raise self.setup.RelayPending('interrupted before receipt')
            return self.cli(i,*args)
        self.assertEqual(self.drive(interrupted)['unconfirmed'],[1])
        self.assertEqual(sorted(self.sent),[0,2,3])
        self.drive()
        self.assertEqual(sorted(self.sent),[0,2,3])

    def test_no_replacement_signature_if_original_or_journal_disappears(self):
        self.drive()
        self.view['block']=self.h(330)
        with self.assertRaises((FileNotFoundError,ValueError)):
            self.drive()
        self.assertEqual(self.signed,list(range(4)))

    def test_mutated_witness_rejected_before_pending_or_replay(self):
        self.drive()
        self.pending.update(range(4))
        path = self.network/'node-2/keys'/f"direct-register-{self.view['block']}.packet"
        altered = json.loads(path.read_bytes())
        altered['transactions'][0]['inputs'][0]['signatureScript']='56'
        path.write_text(json.dumps(altered))
        with self.assertRaisesRegex(ValueError,'signed transaction'):
            self.drive()
        self.assertEqual(len(self.sent),4)

    def test_last_preview_must_agree_before_first_signer(self):
        for change in [dict(candidateBlue=11),dict(candidateDaa=8),
                       dict(initialPosition=dict(self.view['initialPosition'],root=self.h(334))),
                       dict(startInput=self.tx[0]['inputs'][0]['previousOutpoint'])]:
            def changed(i,*args):
                row = self.cli(i,*args)
                if i==3:
                    row.update(change)
                return row
            with self.assertRaises(ValueError):
                self.drive(changed)
            self.assertEqual(self.signed,[])
            self.assertEqual(self.sent,[])

    def test_post_state_change_stops_before_signature_or_before_relay(self):
        for stop in (1,2):
            checks = []
            def confirm():
                checks.append(1)
                if len(checks)==stop:
                    raise ValueError('position changed')
            self.confirm = confirm
            with self.assertRaisesRegex(ValueError,'position changed'):
                self.drive()
            self.assertEqual(len(self.signed),0 if stop==1 else 4)
            self.assertFalse(self.sent)
        self.confirm = lambda:None
        self.drive()
        self.assertEqual(len(self.signed),4)
        self.assertEqual(sorted(self.sent),list(range(4)))

    def published(self,kind='register'):
        """Synthetic native stage records, with no signing keys or real network."""
        from testnet12_tb1_edge_paid_inputs import jd
        from testnet12_selected_carrier import transaction_hash
        home = self.network/'node-1/keys'
        grant = self.grants[0]
        journal = home/f"tb1-direct-{self.native['genesis']}-0"
        journal.mkdir(mode=0o700,exist_ok=True)
        def put(path,data):
            self.setup.retained(path,self.setup.canonical(data))
        def stage(name,request,payload):
            intent = dict(version=1,binding=grant,request=request)
            put(journal/f'{name}.intent.json',intent)
            put(journal/f'{name}.completed.json',dict(version=1,binding=grant,request=jd(intent,False),
                payload=payload,payload_digest=jd(payload)))
        if kind=='register':
            put(home/'direct-grant.json',dict(grant=grant,assignment=self.view['assignment']))
            put(journal/'scope.json',dict(version=1,binding=grant))
            tx = self.tx[0]
            body = b'TB1G1R01'+bytes(684)
            request = jd(list(body))
            for i,name in enumerate(('owner','operator','duty','exec','panel','role','payer')):
                sig = bytes([i+1])*4627
                stage(name,request,list(sig))
                body += (bytes(2592) if i else b'')+sig
            tx['payload'] = body.hex()
            self.ids[0] = transaction_hash(tx,identifier=True)
            self.signed.append(0)
            funding,carrier = 'join','registration'
        else:
            tx = deepcopy(self.tx[0])
            tx['inputs'][0]['previousOutpoint'] = dict(transactionId=self.h(1102),index=0)
            body = b'TB1G1S01'+bytes.fromhex(self.view['assignment']+''.join(r['id'] for r in self.view['registrations']))
            tx['payload'] = body.hex()
            funding,carrier = 'registration','start'
        point = tx['inputs'][0]['previousOutpoint']
        put(home/f'direct-{funding}-funding.json',dict(point=point,output=dict(value=100,scriptPublicKey='000051'),fee_cap=1))
        stage(carrier+'-carrier',jd([grant,jd(list(body)),point,1],False),tx)
        packet = home/f"direct-{kind}-{self.view['block']}.packet"
        put(packet,dict(genesis=self.native['genesis'],pinned_block=self.view['block'],
                        source_parent=self.view['parent'],transactions=[tx]))
        return home,journal,packet

    def test_resume_after_publication_or_first_index_without_a_new_signature(self):
        from unittest.mock import patch
        from testnet12_tb1_edge_worker import direct_restart
        home,_,packet = self.published()
        raw = packet.read_bytes()
        def interrupt(path,data):
            if path.name.endswith('-transaction.json'):
                raise InterruptedError()
            self.setup.retained(path,data)
        with patch.object(direct_restart,'retained',side_effect=interrupt),self.assertRaises(InterruptedError):
            self.drive()
        self.assertFalse(self.sent)
        self.assertTrue((home/'direct-register-original.json').exists())
        self.assertEqual([r['transactionId'] for r in self.drive()['candidates']],self.ids)
        self.drive()
        self.assertEqual(self.signed,list(range(4)))
        self.assertEqual(sorted(self.sent),list(range(4)))
        self.assertEqual(packet.read_bytes(),raw)

    def test_recovery_rejects_changed_witness_consent_payment_scope_or_dispatch(self):
        home,journal,packet = self.published()
        for path,field,value in [(packet,'transactions',[dict(self.tx[0],inputs=[dict(self.tx[0]['inputs'][0],signatureScript='56')])]),
                                 (journal/'role.completed.json','payload',[1]),
                                 (journal/'scope.json','binding',self.grants[1]),
                                 (home/'direct-join-funding.json','fee_cap',2)]:
            with self.subTest(path=path):
                raw = path.read_bytes()
                path.write_text(json.dumps(dict(json.loads(raw),**{field:value})))
                with self.assertRaises(ValueError):
                    self.drive()
                path.write_bytes(raw)
        packet.with_suffix('.dispatch').touch()
        for missing in (False,True):
            if missing:
                packet.unlink()
            with self.assertRaisesRegex(ValueError,'dispatch'):
                self.drive()
        self.assertEqual(self.signed,[0])
        self.assertFalse(self.sent)
        self.assertFalse((home/'direct-register-original.json').exists())

    def test_start_recovery_needs_the_same_selected_registrations(self):
        from testnet12_tb1_edge_worker.direct_restart import recover
        home,_,_ = self.published()
        def resume(kind):
            recover(home,self.native,0,kind,self.grants[0],self.view,lambda:None,self.setup._packet)
        resume('register')
        self.view['registrations'] = [dict(id=self.h(700+i),transactionId=txid) for i,txid in enumerate(self.ids)]
        self.published('start')
        self.view['registrations'].reverse()
        with self.assertRaises(ValueError):
            resume('start')
        self.view['registrations'].reverse()
        self.view['registrations'][3]['id'] = self.h(999)
        with self.assertRaisesRegex(ValueError,'terms'):
            resume('start')
        self.view['registrations'][3]['id'] = self.h(703)
        resume('start')
        self.assertTrue(self.setup.original(home,self.native,0,'start',self.grants[0]))
