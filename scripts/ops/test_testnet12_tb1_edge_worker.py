"""Synthetic handoff only. No entry into Runtime and no file authority."""
from copy import deepcopy
from hashlib import blake2b, sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
from unittest import TestCase, mock
import time

from testnet12_tb1_edge_worker import worker_connection as c

w, p, f = c.w, c.provider, c.funding


def h(i):
    return f'{i:0128x}'


def public(i):
    return bytes([i])*2592


def address(i):
    return p.dev_address(public(i))


def fixture(root, version=b'MSKPDV02'):
    genesis = h(200)
    wire = version+bytes(p.BOND_START-8-2592)+public(20)+b''.join(public(i) for i in range(1,17))+bytes(12*2592+14002)
    digest = sha256(wire)
    premine = blake2b(digest.digest(), key=b'misaka/paid-devnet-1/premine').hexdigest()
    profile = ['devnet-1', str(root/'manifest'), digest.hexdigest(), str(root/'profile')]
    holders = [dict(bond=f.out(premine,i), ownerAddress=address(2*i+1), ownerKey=str(root/f'owner{i}'),
                    operatorKey=str(root/f'operator{i}')) for i in range(8)]
    wallets = [dict(role=f'paid-workers-{i}', payerAddress=address(30+i),
                    payerKeyFile=str(root/f'worker{i}')) for i in (0,6,7)]
    identity = dict(network='devnet-1', genesis=genesis, sourceCommit=p.COMMIT,
                    consensusParamsId='3'*64, consensusScheduleId='4'*64)
    rules = dict(genesis=genesis, prior_params='5'*64, prior_schedule='6'*64, activation_daa=141, max_shift=15,
                 blue_after_result=[[167,219,239,257,273,326],[66,115,134,150,167,342],[345,399,417,433,449,620]],
                 daa_after_start=[[136,143],[144,152],[284,316]], receipt_calendar=True,
                 restart=dict(normal_until_offset=4, from_offset=8, until_offset=10))
    gen = dict(path=str(root/'generation'), sha256=sha256(w.encode(rules)).hexdigest())
    native = dict(identity, build=dict(sourceCommit=p.COMMIT, privateIntegrationConfig=True,
                                privateIntegrationClock=True), shortCourtProfile=False,
                  deferredAwardProfile=False, bondCount=8, manifestSha256=digest.hexdigest(), premineTxid=premine,
                  tb1Generation=dict(rules=rules,id=w.generation_rule_id(rules),inputSha256=gen['sha256']))
    nodes = []
    for i in range(8):
        port = 42104+10*i
        argv = ['--paid-devnet-node', *profile, w.launch.GENERATION_FLAG, gen['path'], gen['sha256'],
                f'--rpclisten-borsh=127.0.0.1:{port}']
        if i == 0:
            argv.append('--palw-produce')
        nodes.append(dict(ports=dict(borsh=port), argv=argv))
    topology = dict(profile=profile, tb1Generation=gen, node=nodes)
    amounts = f.treasury.worker_amounts([6,7])
    money = dict(job40=sum(amounts.values()), genesisModelFundingAndClose8=8*p.AMOUNT,
                 additionalTwoDedicatedGenesisInputFees=dict(modelBinding=5000000,initialCertificate=554025),
                 sourceSpendSompi=0, externalDepositSompi=0, contingentTwoClaimLiability=6)
    fees = dict(maxBootstrapCarrierFees={k:p.BOOT[k] for k in p.FEES[:-2]}, maxProviderCloseFeeEach=5000000,
                maximumBootstrapAndTwoCloseFeesTotal=sum(p.BOOT.values()), job36NonResponseCarrierFeePerInput=5000000,
                jobOrdinaryFeeMaximumFor36=180000000, sourceProducerSpends=0, serviceResponseFeePerTurn=650000,
                serviceReferenceFeePerTurn=325000, supplierTwoFeeUpperBound=1950000)
    liability = dict(supplierResponseFeesMaxEach=975000, minerPerJob=1, selectedPanelPerJob=1,
                     supplierPerJob=1, combinedTwoJobMaximum=6)
    jobs = [dict(slot=i,producer=6+i,supplier=4+i,maximumSourceParentRequests=3,selectedPanelSeats=1,
                 eligiblePanel=[1,2,3], inputTokens=[100+i], decodeLimit=64) for i in range(2)]
    plan = dict(genesis=genesis,manifestSha256=digest.hexdigest(),consensusParams='3'*64,consensusSchedule='4'*64,
                money=money,feeLimits=fees,liability=liability,model=dict(classId=h(99)),jobs=jobs)
    raw = w.encode(plan)
    candidate = dict(genesis=genesis, profile=profile, params='3'*64, schedule='4'*64, sourceCommit=p.COMMIT,
                     approvedPlanSha256=sha256(raw).hexdigest(), tb1Generation=gen,
                     cliBinary=dict(path=str(root/'dummy-cli')), nodeBinary=dict(path=str(root/'dummy-node')))
    model_rows = [dict(label=stage,stage=stage,feeCapSompi=p.BOOT[stage],allocationTargetSompi=p.AMOUNT,
                       address=address(20 if stage=='committeeEnrollment' else 30)) for stage in p.FEES]
    worker_rows = w.worker_requirements(plan,[],wallets,amounts,holders=holders)
    peers = [f'id{i}' for i in range(8)]
    protected = {(h(500+i),j) for i in range(8) for j in range((16,16,16,16,26,26,29,29)[i])}
    change = f.coin(h(40),0,10**15,address(20),150)
    del change['address']
    fp = f.build(identity,dict(hash=h(61),daaScore=150,acceptedIdMerkleRoot=h(62)),peers,address(20),
                 (change,protected,address(1)),model_rows,worker_rows,[6,7],dict(sink=h(63),virtual=154))
    fp['manifestSha256'] = digest.hexdigest()
    receipts,outputs,coins = [],[],[]
    for i,row in enumerate(fp['chain']['requirements']):
        tx, block = h(1000+i), h(2000+i)
        amount = row['allocationTargetSompi']
        receipts.append(dict(label=row['label'],transactionId=tx,acceptingBlock=block,acceptingDaa=160+i))
        outputs.append(dict(f.out(tx,0),label=row['label'],sourceLabel=row['label'],purpose=row['stage'],
                            amountSompi=amount,address=row['address']))
        coins.append(f.coin(tx,0,amount,row['address'],160+i))
    fee = 49*250000
    remaining = f.coin(tx,1,10**15-fp['chain']['maximumAllocationSompi']-fee,address(20),208)
    report = dict(f.SAFE,status='CONFIRMED',planSha256=f.pin(fp),block=block,receipts=receipts,remaining=remaining,
                  feeSompi=fee,confirmed=dict(genesis=genesis,block=block,nodes=peers[:4],outputs=outputs),
                  views=[deepcopy(coins) for _ in range(4)])
    source = dict(genesis=genesis, jobs=[dict(job=str(root/f'job{i}'),sha256=str(i+1)*64,
        geometry={'genesis':genesis,'class':h(99),'jobTokenIds':job['inputTokens'],'decodeLimit':64})
        for i,job in enumerate(jobs)])
    static = dict(root=root,candidate=candidate,native=native,topology=topology,plan=plan,source=source,
                  keys=dict(genesis=genesis,holders=holders),worker_wallets=wallets,nonces=[b'a'*32,b'b'*32],
                  panel_archive='127.0.0.1:44000',clock={},post={})
    launch = dict(sourceCommit=p.COMMIT,genesis=genesis,workerBinary=candidate['cliBinary'],nodeBinary=candidate['nodeBinary'],
                  clock=dict(mode='accelerated',command=str(root/'clock')),sourceProducer=0,workers=[],
                  tb1Generation=gen,sourceDirectory=str(root/'requests'))
    return dict(point=dict(sink=h(3000),daa=225),report_pin=f.pin(report),report=report,funding_plan=fp,
        static=static,started=time.monotonic(),plan_bytes=raw,manifest=wire,launch_base=launch,final_node=1,
        model_rows=model_rows,verified_public={holders[0]['operatorKey']:public(2),wallets[0]['payerKeyFile']:public(30)},
        observe=mock.Mock(),selected_committee=mock.Mock(),requests=lambda:0,funds=mock.Mock(),outer_guard=lambda:True)


class ConnectionTests(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.args = fixture(self.root)

    def test_independent_first_funding_with_sealed_treasury(self):
        from testnet12_tb1_edge_worker.scope import SINGLE, ONE, layout
        from testnet12_tb1_trial_limits import _profile
        args=self.args
        static=args['static']
        plan=static['plan']
        plan.update(observation=SINGLE,jobs=plan['jobs'][:1],roles=dict(originalWindowBounds={'generation0':{}}))
        static['source']['jobs']=static['source']['jobs'][:1]
        static['nonces']=static['nonces'][:1]
        args['plan_bytes']=w.encode(plan)
        static['candidate']['approvedPlanSha256']=sha256(args['plan_bytes']).hexdigest()
        self.assertEqual(_profile('',SINGLE),(3000,7200))
        self.assertEqual(layout(plan).order,(6,1,2,3,4,5,0))
        with self.assertRaises(ValueError):
            c.connection(**args)  # legacy manifest cannot activate first EXEC
        coins=c._checkpoint(args['funding_plan'],args['report'],args['report_pin'])
        bindings,panel=c._inventory(static,args['manifest'],args['model_rows'],args['verified_public'],
                                    args['funding_plan'],args['report'],coins)
        self.assertEqual((len(bindings),len(panel)),(20,1))
        self.assertTrue(all(v[0]==0 for v in [*bindings.values(),*panel.values()]))
        self.assertEqual(sum(v[4] for v in bindings.values()),ONE.amount(plan['money']))
        req=static['requirements']
        self.assertEqual(len(req['requirements']),20)
        protected={f.point(row) for row in req['protectedOutpoints']}
        self.assertEqual(protected & coins.keys(),coins.keys()-bindings.keys()-panel.keys())
        self.assertEqual(len(protected),23)
        self.assertEqual(len(args['report']['receipts']),49)
        with self.assertRaises(ValueError):
            layout(dict(plan,jobs=plan['jobs']*2))
        with self.assertRaises(ValueError):
            c.runtime.budget(dict(plan,observation='isolated-first-exec-v1'))

    def test_real_runtime_constructor_without_entering(self):
        bridge,owner = c.connection(**self.args)
        auth = mock.Mock()
        rt = c.runtime.Runtime(bridge=bridge, owner=owner, authority=auth)
        self.assertFalse(rt.entered)
        self.assertEqual(len(rt.owner.inventory),40)
        self.assertEqual(len(rt.owner.panel),2)
        self.assertEqual(len(rt.owner.protected),174)
        self.assertEqual(rt.scope,c.runtime.independent_scope(bridge,owner))
        auth.consume.assert_not_called()
        self.args['observe'].assert_not_called()
        self.args['selected_committee'].assert_not_called()
        self.args['funds'].assert_not_called()
        self.assertNotIn('roles',bridge['static']['requirements'])
        self.assertTrue(set(bridge['static']).isdisjoint(c.runtime.transition.DYNAMIC))
        self.assertEqual(list(self.root.iterdir()),[])

    def test_inventory_matches_ordinary_worker_and_provider(self):
        bridge,owner = c.connection(**self.args)
        static,report = bridge['static'],bridge['report']
        req = dict(static['requirements'],roles=[dict(slot=j['slot'],owner=j['producer'],supplierBond=j['supplier'])
                                                  for j in static['plan']['jobs']])
        worker,views = f.subset(report,list(w.STAGES))
        _,bindings = w.funding(req,worker,views,static['protected'],{})
        confirmed,views = f.subset(report,p.CLOSE)
        close = p.inventory(plan=static['plan'],model_rows=bridge['model_rows'],worker_wallets=static['worker_wallets'],
            confirmed=confirmed,views=views,bindings=bindings,protected=static['protected'],aux={},
            cut=dict(sink=report['block'],daa=208))
        self.assertEqual(bindings,owner['bindings'])
        self.assertEqual(close,owner['panel'])

    def test_repriced_plan_must_still_match_each_approved_limit(self):
        # Recompute both the bytes and their digest to reach the semantic
        # check. The downstream authority and the UTXO views stay untouched.
        for case in ('missing', 'extra', 'float', 'binding', 'certificate', 'bootstrap', 'close', 'split'):
            with self.subTest(case=case):
                args = fixture(self.root, b'MSKPDV09')
                plan = args['static']['plan']
                plan['maximumRequestsTotal'] = 3
                money, fees = plan['money'], plan['feeLimits']
                money['fundingSplitFeeUpperBound'] = 49*f.treasury.SPLIT_CAP
                dedicated = money['additionalTwoDedicatedGenesisInputFees']
                if case == 'missing':
                    del plan['maximumRequestsTotal']
                elif case in ('extra', 'float'):
                    plan['maximumRequestsTotal'] = 4 if case == 'extra' else 3.0
                elif case in ('binding', 'certificate'):
                    delta = 1 if case == 'binding' else -1
                    dedicated['modelBinding'] += delta
                    dedicated['initialCertificate'] -= delta
                elif case == 'bootstrap':
                    fees['maxBootstrapCarrierFees']['committeeBondConsent'] += 1
                    fees['maxBootstrapCarrierFees']['proposalCarrier1'] -= 1
                elif case == 'close':
                    fees['maxProviderCloseFeeEach'] += 1
                    fees['maximumBootstrapAndTwoCloseFeesTotal'] += 2
                else:
                    money['fundingSplitFeeUpperBound'] += 1
                args['plan_bytes'] = w.encode(plan)
                args['static']['candidate']['approvedPlanSha256'] = sha256(args['plan_bytes']).hexdigest()
                with self.assertRaisesRegex(ValueError, 'request|dedicated|model8|split fee'):
                    c.connection(**args)
                args['funds'].assert_not_called()
                args['observe'].assert_not_called()
                self.assertEqual(list(self.root.iterdir()), [])

    def test_current_manifest_exact_shared_limits(self):
        args = fixture(self.root, b'MSKPDV09')
        plan = args['static']['plan']
        plan['maximumRequestsTotal'] = 3
        plan['money']['fundingSplitFeeUpperBound'] = 49*f.treasury.SPLIT_CAP
        args['plan_bytes'] = w.encode(plan)
        args['static']['candidate']['approvedPlanSha256'] = sha256(args['plan_bytes']).hexdigest()
        bridge, owner = c.connection(**args)
        self.assertEqual(len(owner['bindings']), 40)
        self.assertEqual(bridge['static']['plan']['maximumRequestsTotal'], 3)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_lower_dedicated_fee_does_not_grant_the_difference_to_another_purpose(self):
        plan = self.args['static']['plan']
        fees = plan['money']['additionalTwoDedicatedGenesisInputFees']
        fees['modelBinding'] -= 1
        c.runtime.budget(plan)
        fees['initialCertificate'] += 1
        with self.assertRaisesRegex(ValueError, 'dedicated'):
            c.runtime.budget(plan)

    def test_wrong_funding_pin(self):
        self.args['report_pin']='f'*64
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_view_mismatch_even_when_repinned(self):
        self.args['report']['views'][2][-1]['utxoEntry']['amount']+=1
        self.args['report_pin']=f.pin(self.args['report'])
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_wrong_plan_bytes(self):
        self.args['plan_bytes']+=b' '
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_preloaded_committee(self):
        self.args['static']['committee']={}
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_changed_provider(self):
        self.args['verified_public'][str(self.root/'worker0')]=public(31)
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_wrong_fee_payer(self):
        self.args['static']['worker_wallets'][1]['payerKeyFile']=str(self.root/'worker0')
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_early_request_rejected(self):
        self.args['requests']=lambda:1
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_no_renewal(self):
        self.args['started']-=5401
        with self.assertRaises(ValueError):
            c.connection(**self.args)

    def test_fee_views_live_four_of_eight(self):
        a=self.args
        entries=a['report']['views'][0]
        peers=[NS(call=mock.Mock(return_value=dict(entries=deepcopy(entries)))) for _ in range(8)]
        fleet=NS(ids=a['funding_plan']['peers'],epochs=[0]*8,after=a['static']['native'],peers=peers,
                 fleet=lambda synced:a['point'],_all=lambda one:[one(peer) for peer in peers])
        funds=c.FeeViews(fleet,a['funding_plan'],a['report'],a['report_pin'])
        key=f.point(entries[-1]['outpoint'])
        self.assertEqual(funds(a['point'],(key,)),{peer:[entries[-1]] for peer in fleet.ids[:4]})
        peers[-1].call.return_value['entries'].pop()
        with self.assertRaises(ValueError):
            funds(a['point'],(key,))
        peers[-1].call.return_value['entries'].append(entries[-1])
        with self.assertRaises(ValueError):
            funds(a['point'],(key,))


class RequestTests(TestCase):
    def setUp(self):
        tmp=TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name).resolve()
        self.path=self.root/'requests'
        self.path.mkdir(mode=0o700)
        self.count=c.RequestCount(self.root,self.path,h(200))

    def put(self,index,n):
        out=self.path/f'.session-{h(200)}-{index}.json'
        c.runtime.exclusive(out,w.encode(dict(parent=h(n),extraData='fixture')))
        return out

    def test_durable_including_interruption(self):
        self.assertEqual(self.count(),0)
        for n in range(3):
            self.put(n,n+1)
            self.assertEqual(self.count(),n+1)
        self.put(3,9)
        with self.assertRaises(ValueError):
            self.count()

    def test_missing_slot(self):
        self.put(1,1)
        with self.assertRaises(ValueError):
            self.count()

    def test_deleted_reservation_seals(self):
        path=self.put(0,7)
        self.assertEqual(self.count(),1)
        path.unlink()
        with self.assertRaises(ValueError):
            self.count()
        self.put(0,7)
        with self.assertRaises(ValueError):
            self.count()

    def test_foreign_generation(self):
        c.runtime.exclusive(self.path/f'.session-{h(1)}-0.json',w.encode(dict(parent=h(7),extraData='fixture')))
        with self.assertRaises(ValueError):
            self.count()


class InventoryTests(TestCase):
    def test_missing_sponsor(self):
        roots = [(h(500+i),j) for i,k in enumerate((16,16,16,16,26,26,29,29)) for j in range(k)]
        plan = dict(root=dict(outpoint=f.out(h(10),0)),protected=roots)
        self.assertEqual(len(c.protected_inventory(plan)),174)
        for changed in (roots[:-1], roots[:-1]+[roots[0]], roots[:-1]+[(h(500),16)],
                        [(h(10),0)]+roots[1:]):
            with self.assertRaises(ValueError):
                c.protected_inventory(dict(plan,protected=changed))


class GroupExit(TestCase):
    def test_group_exit_must_be_confirmed(self):
        from unittest.mock import patch
        from testnet12_tb1_edge_worker import paid_runtime as rt
        with patch.object(rt.os, 'killpg', side_effect=[PermissionError(), None, ProcessLookupError()]) as probe:
            self.assertTrue(rt.group_gone(123, rt.time.monotonic()+2))
            self.assertEqual(probe.call_count, 3)
        for result in (PermissionError(), None):
            with patch.object(rt.os, 'killpg', side_effect=result):
                self.assertFalse(rt.group_gone(123, 0))
