"""Bounded carriage diagnostics using only synthetic public observations."""
import json
from copy import deepcopy
from hashlib import sha3_512
import importlib.util
from pathlib import Path
from unittest import TestCase
from unittest.mock import Mock,patch

from devnet_genesis_service import native_digest
from test_tb1_direct_preflight import fixture,h
from testnet12_tb1_edge_worker import direct_preflight as preflight, direct_carriage as c


def provision(native,origin=123):
    native['tb1DirectService']['openDaa']=0
    r = dict(version=1,genesis=native['genesis'],activationDaa=0,originMs=origin,intervalMs=1_000,slotLimit=50_000,
             operators=[h(i) for i in range(1,5)],order=[1,2,0,3],faults=1,quorum=3,skewMs=10,signatureMs=50,
             propagationMs=100,verificationMs=50,**c.POLICIES)
    native['tb1CarriageRulesId'] = r['rulesId'] = c.rules_id(r,1000)
    native.update(directRegistration=dict(version=2),directSupply=dict(activationDaa=0,originMs=origin,market1=True,
        roundCarriesPosition=False,closeLeadMs=30000,execEndMs=30000,panelStartMs=240000,panelEndMs=270000,
        recovery=dict(idle_ms=120000,interval_ms=120000,burst_limit=4,cooldown_ms=180000,max_inactivity_ms=240000),
        carriage=r))
    return r


class Rules(TestCase):
    def setUp(self):
        self.native,self.plan = fixture()
        self.r = provision(self.native)

    def capacity(self,market):
        self.native['capacityPolicy'] = c.STAGE.hex()
        self.native['tb1CarriageCapacity'] = dict(
            version=1,genesis=self.native['genesis'],rulesId=self.r['rulesId'],policy=c.STAGE.hex(),
            compute=dict(stage=100000,join=66834,lease=56019,planRelease=38673,
                scheduleMinimum=94692,scheduleMaximum=33166,minimum=161526,deficit=61526),
            transient=dict(stage=260000,join=224496,lease=181236,planRelease=111852,
                scheduleMinimum=293088,scheduleMaximum=35504,minimum=517584,deficit=257584),
            schedule=None if market is None else [40000,120000,600,500000,300000,5000000],
            market1=market,retainedStage=9437184,listingLane=261564576,
            listingDeficit=256564576 if market else None)
        if market is None:
            self.native.pop('directSupply')
        else:
            self.native['directSupply']['market1']=market

    def edge_capacity(self,market):
        from paid_direct_genesis import AUTH_DEPTH
        self.native['directRegistration'] = dict(AUTH_DEPTH)
        self.capacity(market)
        self.r['version'] = self.native['tb1CarriageVersion'] = 3
        view = self.native['tb1CarriageCapacity']
        view.update(version=3, paidPair=c.PAIR_STOCK,
                    originalRecovery=dict(installed=market is not None,fromMs=210000,throughMs=240000,
                        idleMs=120000,burstMs=120000,cooldownMs=180000,earliestDebitMs=330000,
                        shortageMs=90000,withinWindow=False),
                    stage=[100000,260000,16384,134217728,4194304,9437184])
        self.r['rulesId'] = view['rulesId'] = self.native['tb1CarriageRulesId'] = c.rules_id(self.r,1000)
        for axis in ('compute','transient'):
            view[axis] = {k:view[axis][k] for k in ('stage','join','lease','planRelease')}
            view[axis]['start'],view[axis]['serviceShort'] = (23520,32285) if axis=='compute' else (51240,86300)
            view[axis]['roleRelease'] = view[axis]['planRelease']
            view[axis]['roleCertificate'] = 32493 if axis=='compute' else 87132
            view[axis]['planReference'] = 18337 if axis=='compute' else 30508
        if market is not None:
            view['schedule'][:2] = [57010,142360]
        view.pop('listingDeficit')
        return view

    def test_w13_reads_native_phases_without_granting_future_supply(self):
        for installed in (None, True):
            self.setUp()
            view = self.edge_capacity(installed)
            self.r['version'] = view['version'] = self.native['tb1CarriageVersion'] = 6
            self.r['slotLimit'] = 32
            self.r['rulesId'] = view['rulesId'] = self.native['tb1CarriageRulesId'] = c.rules_id(self.r,1000)
            view['controlPhases'] = [[None,-30001,2],[-30000,-1,4],[0,30000,5],[210000,240000,3],
                                     [240000,270000,5],[450000,480000,3],[480000,510000,2]]
            supply = preflight.initial_supply(self.native)
            self.assertFalse(supply['sufficient'])
            self.assertEqual(supply['capacity']['controlPhases']['original']['minimumPositions'],3)
            if installed:
                self.assertEqual(supply['physicalBound']['deficit'],1)
                self.assertEqual([supply['windows'][k]['minimumPositions'] for k in ('freeze','exec','panel')],[4,5,5])
                with self.assertRaisesRegex(ValueError, 'physical slot deficit 1'):
                    preflight.require_supply(self.native)
            else:
                self.assertIn('W13 v6 predecessor',supply['reason'])
                from testnet12_tb1_edge_worker import direct_wallet, direct_launch, direct_fees
                from paid_direct_genesis import AUTH_DEPTH, WIRE_SIZE
                self.native.update(directRegistration=AUTH_DEPTH,build=dict(privateIntegrationConfig=True))
                def wire(limit):
                    self.r['slotLimit']=limit
                    return b'MSKPDW13'+bytes(WIRE_SIZE-8)+c.CARRIAGE.pack(
                        6,self.r['originMs'],1000,limit,*self.r['order'],1,3,10,50,100,50)
                with patch.object(direct_launch,'readback'),patch.object(direct_fees,'check'):
                    with self.assertRaisesRegex(ValueError,'physical slots'):
                        direct_wallet._funding_calendar(self.native,wire(32))
                    # 48 turns and 14 retries, missing one seat.
                    with self.assertRaisesRegex(ValueError,'physical slots'):
                        direct_wallet._funding_calendar(self.native,wire(82))
                    self.assertEqual(direct_wallet._funding_calendar(self.native,wire(83)),
                                     direct_wallet.last_proposal(wire(83)))
                    self.assertEqual(direct_wallet._funding_calendar(self.native,wire(50000)),
                                     direct_wallet.last_proposal(wire(50000)))
                    with patch.dict(self.native,tb1Generation={}):
                        with self.assertRaisesRegex(ValueError,'bare W13'):
                            direct_wallet._funding_calendar(self.native,wire(50000))
                    with self.assertRaisesRegex(ValueError,'uncovered pre-Final'):
                        preflight.require_supply(self.native)
            for i,j,value in [(0,0,0),(2,1,30001),(2,0,False),(5,2,2),(6,1,510001)]:
                phases = deepcopy(view['controlPhases'])
                phases[i][j] = value
                with patch.dict(view,controlPhases=phases), self.assertRaisesRegex(ValueError, 'W13 native control'):
                    preflight.initial_supply(self.native)

    def test_w12_recovery_cannot_pay_an_on_time_original(self):
        for market in (None,True):
            self.setUp()
            view = self.edge_capacity(market)
            supply = preflight.initial_supply(self.native)
            bound = supply['capacity']['originalRecovery']
            self.assertIs(bound['installed'],market is not None)
            self.assertEqual(bound['shortageMs'],90000)
            self.assertFalse(bound['withinWindow'])
            with self.assertRaisesRegex(ValueError,'Original debit earliest S.330000.*90000 ms'):
                preflight.require_supply(self.native)
            for key,value in [('earliestDebitMs',240000),('shortageMs',0),('withinWindow',0),
                              ('installed',market is None),('throughMs',330000)]:
                view['originalRecovery'][key] = value
                with self.assertRaisesRegex(ValueError,'Original recovery bounds'):
                    preflight.initial_supply(self.native)
                view['originalRecovery'][key] = bound[key]

    def test_w12_registration_depth_and_recovery_intersection_are_independent_of_draws(self):
        for market in (None,True):
            self.setUp()
            self.edge_capacity(market)
            supply = preflight.initial_supply(self.native,dict(self.plan,sufficient=True,ordinaryPositions=100))
            self.assertFalse(supply['sufficient'])
            self.assertEqual(supply['unreservedDrawsCredited'],0)
            bounds = supply['capacity']['preFinal']
            registration = bounds['registration']
            self.assertEqual(registration['startParentDelta'],dict(edges=3,blue=3,daa=1))
            self.assertEqual([registration[k] for k in ('earliestStartEdgeDelta','earliestStartChildDelta',
                'earliestLeaseEdgeDelta','earliestLeaseChildDelta')],[4,5,6,7])
            original = bounds['original']
            self.assertIs(original['installed'],market is not None)
            self.assertFalse(original['recoveryFits'])
            self.assertEqual(original['minimumDistinctPositions'],2)
            for mode,latest,debit in [('idle',120000,330000),('burst',120000,330000),('cooldown',60000,390000)]:
                self.assertEqual(original['recovery'][mode],dict(latestSourcePrefixMs=latest,earliestDebitMs=debit,
                                 shortageMs=debit-240000,intersects=False))
            for k,v in [('daa',True),('blue',2),('selectedEdges',2),('rulesId',h(55))]:
                with patch.dict(self.native['directRegistration'],{k:v}),self.assertRaises(ValueError):
                    preflight.initial_supply(self.native)

    def test_w12_payment_child_deadline_is_inclusive_and_no_later_child_can_rescue_it(self):
        self.w12_plan()
        first = preflight.compare(self.native,self.plan)['candidates'][0]['pair'][0]
        claim = first['positions']['claim']
        self.assertEqual(first['acceptingChildren']['claim']['edge'],claim['edge']+1)
        rows = self.plan['opportunities']
        cap = self.plan['originMs']+first['sequence']*600000+240000
        for i in range(claim['edge']+1,len(rows)):
            rows[i]['clockMs'] = max(rows[i]['clockMs'],cap)
        result = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertTrue(result['timelineFits'])
        self.assertEqual(result['pair'][0]['acceptingChildren']['claim']['clockMs'],cap)
        for i in range(claim['edge']+1,len(rows)):
            rows[i]['clockMs'] = max(rows[i]['clockMs'],cap+1)
        result = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertIn('claim missing accepting child',result['blocked'])

    def test_w12_genesis_passes_only_structural_capacity(self):
        view = self.edge_capacity(None)
        preflight.require_genesis_capacity(self.native)
        report = preflight.initial_supply(self.native)
        self.assertFalse(report['sufficient'])
        self.assertFalse(report['capacity']['launchAuthorized'])
        self.assertIsNone(report['capacity']['firstCapacityShortage'])
        view['version'] = 1
        with self.assertRaises(ValueError):
            c.profile_bounds(self.native)

    def test_w12_reports_overlap_without_assuming_selected_split(self):
        view = self.edge_capacity(None)
        report = c.profile_bounds(self.native)
        overlap = report['roleOverlapIfUnsplit']
        self.assertFalse(overlap['selected'])
        self.assertEqual(overlap['axes']['compute'],dict(required=32285,remaining=28834,deficit=3451))
        self.assertEqual(overlap['axes']['transient'],dict(required=86300,remaining=61016,deficit=25284))
        self.assertIn('unsplit ROLE overlap would lack 25284',preflight._capacity_reason(report))
        view['transient']['roleCertificate'] -= 1
        with self.assertRaisesRegex(ValueError,'funded envelope'):
            c.profile_bounds(self.native)

    def test_w12_peak_counts_only_simultaneous_untransferred_lanes(self):
        view = self.edge_capacity(None)
        report = c.profile_bounds(self.native)
        listing = report['listing']
        self.assertIsNone(listing['activeLanes'])
        self.assertEqual(listing['transferredBytesCredited'],0)
        one = listing['ifThreeRetentionRows']['oneLane']
        self.assertEqual(one,dict(lanes=1,untransferred=6706784,marketPerReplica=261564576,
                                  required=7930176,remaining=6291456,deficit=1638720))
        self.assertIsNone(report['firstCapacityShortage'])
        for n in (0,1,2,6,256):
            cost = c.listing_pressure(n,9437184,9437184,0)
            self.assertEqual(cost['required'],c.PAIR_STOCK+n*6706784)
            self.assertEqual(cost['marketPerReplica'],n*261564576)
        for n in (False,-1,257):
            with self.assertRaises(ValueError):
                c.listing_pressure(n,9437184,9437184,0)
        for offset in (-1,0,1):
            self.assertEqual(c.listing_pressure(1,9437184,7930176+offset,0)['deficit'],max(0,-offset))
        view['retainedStage'] += 1
        with self.assertRaises(ValueError):
            c.profile_bounds(self.native)

    def w12_plan(self):
        self.edge_capacity(True)
        self.plan['models'][self.plan['firstModel']]['inputs'].extend(
            dict(transactionId=h(700),index=i) for i in range(4,8))
        candidate = self.plan['candidates'][0]
        self.plan['candidates'] = [candidate]
        candidate['costs']['operator'] = [5]*6
        candidate['terms'][0]['startEdge'] = 25
        return candidate

    def reserved_pair(self):
        self.w12_plan()
        view = self.native['tb1CarriageCapacity']
        self.r['version'] = view['version'] = self.native['tb1CarriageVersion'] = 6
        self.r['rulesId'] = view['rulesId'] = self.native['tb1CarriageRulesId'] = c.rules_id(self.r,1000)
        view['controlPhases'] = [[None,-30001,2],[-30000,-1,4],[0,30000,5],[210000,240000,3],
                                 [240000,270000,5],[450000,480000,3],[480000,510000,2]]
        self.native['finalityDepth'] = 1
        self.native['build']['privateIntegrationConfig'] = True

    def test_w14_first_lease_charges_untransferred_rounds_once(self):
        self.reserved_pair()
        self.native.update(splitGenesis=True,deferredListing=dict(model=h(6)))
        cap = self.native['tb1CarriageCapacity']
        # Synthetic lease with one market lane and no pre-existing holds.
        # First verify the original smaller grant is still enforced.
        resources = cap['schedule'].copy()
        def check(stock,settled=0,begin=4,end=7):
            listing = dict(model=h(6),openedMs=0,settledRounds=settled)
            return c.opening_lease_stock(self.native,[*resources[:5],stock],listing,begin,end)
        with self.assertRaisesRegex(ValueError,'native ceiling'):
            check(7930177)
        cap['schedule'][5] = cap['stage'][5]
        for stock in (6291456,7930176):
            with self.assertRaisesRegex(ValueError,'before transfer'):
                check(stock)
        selected = check(7930177)
        self.assertEqual(selected['rounds'],[3,4])
        self.assertEqual(selected['stock']['required'],7930176)
        self.assertEqual(check(6291456,settled=5)['rounds'],[])
        self.assertEqual(check(6291456,end=4,begin=2,settled=3)['rounds'],[])
        with self.assertRaises(ValueError):
            check(7930177,settled=41)

    def test_reserved_market_operation_can_include_ready_only_on_split_genesis(self):
        self.reserved_pair()
        self.plan.update(operationEdge=0,marketReadyEdge=0)
        def screen(split):
            report = {}
            preflight._candidate(preflight.Timeline(self.plan),self.plan,self.plan['candidates'][0],
                                 dict(jobs=2,concurrentResources=[1]*6),report,commissioned=True,
                                 per_edge=True,phases=c.profile_bounds(self.native)['controlPhases'],
                                 market_operation=split)
            return report
        with self.assertRaises(ValueError):
            screen(False)
        with self.assertRaisesRegex(ValueError,'continuation authority'):
            screen(True)
        model = self.plan['firstModel']
        self.plan['pin']['modelJobCounts'][model] = 3
        self.plan['launch']['longRunLimits']['modelJobCounts'][model] = 3
        self.plan['models'][model]['inputs'].extend(dict(transactionId=h(700),index=i) for i in range(8,12))
        with self.assertRaisesRegex(ValueError,'no further initial-term'):
            screen(True)
        from test_tb1_direct_preflight import scenario
        candidate = self.plan['candidates'][0]
        candidate['terms'] = scenario(90)['terms']
        candidate['terms'][0]['startEdge'] = 25
        report = screen(True)
        self.assertGreater(report['operationToReadyMs'],0)
        for job in report['pair']:
            review = job['phaseLowerBounds']['review']
            self.assertEqual(review['lastEdge']-review['firstEdge'],2)
            self.assertGreaterEqual(self.plan['opportunities'][review['firstEdge']]['clockMs'],review['throughMs']-30_000)
            self.assertGreaterEqual(job['positions']['g14']['realMs']-job['positions']['panelCertificate']['realMs'],
                                    self.plan['pairContracts'][0]['replay']['realMs'])
            self.assertLessEqual(job['acceptingChildren']['g14']['clockMs'],review['throughMs'])
            self.assertLess(job['acceptingChildren']['g14']['edge'],job['positions']['final']['edge'])
        self.assertEqual(len(report['pair']),2)
        for change in [dict(operationEdge=1),dict(marketReadyEdge=1)]:
            with patch.dict(self.plan,change),self.assertRaises(ValueError):
                screen(True)

    def selected_job(self):
        from types import SimpleNamespace
        from testnet12_tb1_edge_worker.direct_resident import _point
        self.reserved_pair()
        self.native.update(consensusParamsId='b'*64,consensusScheduleId='c'*64)
        tip, root = h(10), h(11)
        view = dict(block=tip,blue=17,daa=13,start=dict(block=h(12)),virtualDaa=14,coinbaseSpendMaturity=5)
        rows = [dict(view,importEpoch=i) for i in range(8)]
        orig,review = [dict(transactionId=h(700),index=i) for i in (0,1)]
        terms = dict(profile=h(2),lease=h(3),first_sequence=4,not_before_daa=12,expires_daa=18,
                     maximum_total_original_fees_sompi=10,maximum_total_review_fees_sompi=20,
                     maximum_total_reward_sompi=30,original_fee_inputs=[orig,dict(orig,index=2)],
                     review_fee_inputs=[review,dict(review,index=3)])
        plan = dict(candidateIndex=0,model=self.plan['firstModel'],profile=h(2),lease=dict(resources=[100]*6))
        raw = bytearray(8800)
        for start,value in ((66,h(2)),(130,h(3)),(194,tip),(-416,h(5)),(-352,tip)):
            raw[start:start+64] = bytes.fromhex(value)
        raw[:2] = b'\x02\x00'
        raw[-606:-538] = _point(orig)
        raw[-172:-104] = _point(review)
        for start,value in ((258,4),(-220,3400000),(-212,16),(-538,5),(-104,10)):
            raw[start:start+8] = value.to_bytes(8,'little')
        q = dict(offer=sha3_512(b'MISAKA/PALW/MinimalGC2/job-offer/id/v2'+raw).hexdigest(),profile=h(2),
                 model=plan['model'],lease=h(3),sequence=4,blue=18,daa=14,candidateSnapshot=h(5),
                 bond=self.plan['candidates'][0]['registrations'][0]['bond'],originalInput=orig,reviewInput=review,
                 deadlineMs=3400000,deadlineDaa=16,originalCap=5,reviewCap=10,rewardSompi=15,
                 signed=False,fundsReserved=False,pendingIncluded=False,admissionProven=False,
                 controlSlots=[2372,2404,2644],carrier=[90,60,4,20,20,0],selectedTb1=[0]*6,
                 leaseBytes=123,reviewBytes=45,winnerMaterialBytes=100,courtService=[2,3,4],liabilitySompi='4')
        answers = [dict(kind='minimal-resident-job-resources-v1',version=1,readOnly=True,found=True,selectedBlock=tip,
                        selectedDaa='13',selectedBlue='17',nativePostStateRoot=root,genesis=self.native['genesis'],
                        consensusParamsId='b'*64,consensusScheduleId='c'*64,importEpoch=str(i),virtualGeneration=str(40+i),
                        configuredMinimalActivation=h(6),nativeMinimalActivation=h(6),rateClockAbsoluteMs='2100000',
                        state=deepcopy(q)) for i in range(8)]
        def observe(i,kind,key):
            self.assertEqual((kind,key),(answers[0]['kind'],tip+'/'+raw.hex()))
            return deepcopy(answers[i])
        from hashlib import blake2b
        payer = blake2b(bytes(2592),key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        supplier = h(701)
        stock = [(h(702)+':'+str(k), 12, supplier) for k in range(4)]
        def rpc(i,method,options):
            if method == 'getMempoolEntries':
                return dict(mempoolEntries=[])
            self.assertEqual(method,'getPalwAcceptanceReads')
            self.assertEqual(options['outpoints'],[h(700)+':'+str(i) for i in (0,2,1,3)]+[s[0] for s in stock])
            coins = [dict(present=True,outpoint=k,scriptVersion=0,scriptHex='76c440'+payer+'88a6',
                          amount=20,isCoinbase=True,blockDaaScore=7) for k in options['outpoints']]
            for coin in coins[4:]:
                coin['scriptHex'] = '76c440'+supplier+'88a6'
            return dict(sink=tip,virtualDaa=14,available=True,reserveBalances=[],outpoints=coins)
        cli = SimpleNamespace(nodes=list(range(8)),observe=observe,rpc=rpc)
        return dict(cli=cli,rows=rows,view=view,root=root,offer=bytes(raw),plan=plan,terms=terms,supplier_stock=stock),answers

    def test_w13_selected_job_supply_is_scoped_to_one_offer_and_eight_readers(self):
        live,answers = self.selected_job()
        result = preflight.initial_supply(self.native,self.plan,live_job=live)
        self.assertTrue(result['sufficient'])
        self.assertEqual(result['scope'],'first-job-selected-parent')
        self.assertEqual([r['state'] for r in result['observations']],[r['state'] for r in answers])
        self.assertEqual(len({r['feeInputsSha256'] for r in result['observations']}),1)
        self.assertEqual(result['unreservedDrawsCredited'],0)
        self.assertFalse(result['carriage']['signingAuthorized'])
        self.assertFalse(preflight.initial_supply(self.native,dict(self.plan,live_job=live))['sufficient'])
        for v in answers:
            v['state']['controlSlots'] = []
        self.assertEqual(len(preflight.require_supply(self.native,self.plan,live_job=live)),8)

    def test_w13_next_ordinal_cannot_reuse_a_spent_or_pending_input(self):
        from testnet12_tb1_edge_worker.direct_fleet import Pending
        live,_ = self.selected_job()
        rpc = live['cli'].rpc
        change = {}
        def changed(i,method,options):
            value = rpc(i,method,options)
            if i == 7 and method == 'getPalwAcceptanceReads':
                value['outpoints'][3].update(change)
            if i == 7 and method == 'getMempoolEntries' and not change:
                pending = live['terms']['review_fee_inputs'][1]
                value['mempoolEntries'] = [dict(transaction=dict(inputs=[dict(previousOutpoint=pending)]))]
            return value
        live['cli'].rpc = changed
        for record,error in [({},Pending),({'present':False},ValueError),({'amount':10},ValueError),
                             ({'scriptHex':''},ValueError),({'blockDaaScore':10},Pending),({'amount':21},ValueError)]:
            with self.subTest(record=record),patch.dict(change,record),self.assertRaises(error):
                preflight.require_supply(self.native,self.plan,live_job=live)

    def test_w13_checks_supplier_second_job_on_every_reader(self):
        from testnet12_tb1_edge_worker.direct_fleet import Pending
        live,_ = self.selected_job()
        rpc = live['cli'].rpc
        def read():
            preflight.require_supply(self.native,self.plan,live_job=live)
        change = {}
        def changed(i,method,options):
            value = rpc(i,method,options)
            if i == 6 and method == 'getPalwAcceptanceReads':
                value['outpoints'][-1].update(change)
            if i == 6 and method == 'getMempoolEntries' and not change:
                coin = dict(transactionId=h(702),index=3)
                value['mempoolEntries'] = [dict(transaction=dict(inputs=[dict(previousOutpoint=coin)]))]
            return value
        live['cli'].rpc = changed
        for record,error in [({},Pending),({'present':False},ValueError),({'amount':12},ValueError),
                             ({'scriptHex':''},ValueError),({'blockDaaScore':10},Pending),({'amount':21},ValueError)]:
            with self.subTest(record=record),patch.dict(change,record),self.assertRaises(error):
                read()
        live['supplier_stock'][-1] = (h(700)+':3',12,h(701))
        with self.assertRaisesRegex(ValueError,'repeated or incomplete'):
            read()

    def test_w13_rejects_stale_and_different_selected_job_quotes(self):
        from testnet12_tb1_edge_worker.direct_fleet import Pending
        live,answers = self.selected_job()
        def read():
            preflight.require_supply(self.native,self.plan,live_job=live)
        with patch.dict(answers[7],importEpoch='11'),self.assertRaises(Pending):
            read()
        with patch.dict(answers[7],nativePostStateRoot=h(21)),self.assertRaises(ValueError):
            read()
        with patch.dict(answers[7]['state'],leaseBytes=555),self.assertRaisesRegex(ValueError,'eight independent'):
            read()
        for field,value in dict(offer=h(9),lease=h(9),deadlineDaa=19,originalCap=6,reviewInput={},signed=True,
                                fundsReserved=True,admissionProven=True,pendingIncluded=True,controlSlots=[2400],
                                carrier=[101,60,4,20,20,0],candidateSnapshot=h(7),blue=17,daa=16).items():
            with self.subTest(field=field),patch.dict(answers[7]['state'],{field:value}),self.assertRaises(ValueError):
                read()
        with patch.dict(live,rows=live['rows'][:7]),self.assertRaises(ValueError):
            read()

    def test_w13_continuation_uses_pre_start_maturity_and_keeps_job_approval_separate(self):
        from test_tb1_direct_continuation import grant
        from testnet12_tb1_edge_worker import direct_resident
        self.reserved_pair()
        _,service,candidate,plan,fixed = grant()
        candidate['terms'][0]['startEdge'] = 25
        plan.update(continuationSha256='a'*64)
        with patch('testnet12_tb1_edge_worker.direct_readback.match'), \
                patch('testnet12_tb1_edge_worker.direct_fees.check'),patch.object(c,'require_lease_resources'):
            direct_resident._projection(plan,service,self.native,fixed,preparing=True)
            with self.assertRaisesRegex(ValueError,'initial lease'):
                direct_resident._projection(plan,service,self.native,fixed)
            plan['operators'][0]['fee']['matureDaa'] = 1
            with self.assertRaisesRegex(ValueError,'pre-Start position'):
                direct_resident._projection(plan,service,self.native,fixed,preparing=True)

    def test_w14_operator_confirmations_are_due_before_start_during_operation(self):
        from test_tb1_direct_continuation import grant
        from testnet12_tb1_edge_worker import direct_continuation
        self.reserved_pair()
        _,service,candidate,plan,_ = grant()
        candidate['terms'][0]['startEdge'] = 25
        service.update(operationEdge=10,marketReadyEdge=9)
        candidate['seatRegistrationEdges'] = [11,12,13,14]
        for row in service['models'].values():
            row['matureEdge'] = 5
            row['effectiveEdge'] = 8
        with self.assertRaises(ValueError):
            direct_continuation._screen(plan,service,candidate,native=self.native)
        native = dict(self.native,splitGenesis=True)
        direct_continuation._screen(plan,service,candidate,native=native)
        report = {}
        t = preflight.Timeline(service)
        preflight._candidate(t,service,candidate,preflight._fleet(service,t),report,commissioned=True,
                             per_edge=True,phases=c.profile_bounds(native)['controlPhases'],market_operation=True)
        third = report['continuation']
        self.assertGreater(third['positions']['job']['edge'],report['pair'][1]['acceptingChildren']['final']['edge'])
        self.assertGreater(third['acceptingChildren']['final']['edge'],third['positions']['final']['edge'])
        with patch.dict(service['pairContracts'][1],deadlineMs=third['acceptingChildren']['final']['clockMs']):
            with self.assertRaises(ValueError):
                direct_continuation._screen(plan,service,candidate,native=native)

    def test_unsigned_pair_is_never_a_live_projection(self):
        from testnet12_tb1_edge_worker import direct_resident
        self.reserved_pair()
        fixed = {}
        with patch('testnet12_tb1_edge_worker.direct_readback.match') as match, \
                patch('testnet12_tb1_edge_worker.direct_fees.check') as fees:
            report = preflight.unsigned_preparation(self.native,self.plan,fixed,0)
            match.assert_called_once()
            fees.assert_called_once()
            self.assertFalse(report['projected'])
            self.assertEqual([job['sequence'] for job in report['pair']],[4,5])
            with self.assertRaisesRegex(ValueError,'uncovered pre-Final'):
                preflight.require_supply(self.native,self.plan)
            with patch.object(c,'require_lease_resources'), self.assertRaisesRegex(ValueError,'initial lease'):
                direct_resident._projection(dict(candidateIndex=0,lease={}),self.plan,self.native,fixed)
            match.side_effect = ValueError('changed manifest')
            with self.assertRaisesRegex(ValueError,'changed manifest'):
                preflight.unsigned_preparation(self.native,self.plan,fixed,0)

    def test_pair_windows_cannot_both_spend_the_boundary_slot(self):
        self.reserved_pair()
        rule = dict(self.r, propagationMs=80)
        base = rule['originMs']
        end = base + 3_500
        # Only the fourth slot overlaps. Each of the four-slot windows
        # alone has three live turns under every one-seat outage.
        first = (4, "original", base, end, 2)
        second = (4, "panel", end, base+6_999, 2)
        for phase in (first, second):
            self.assertEqual(len(c.pair_slot_floor(rule,[phase])),1)
        with self.assertRaisesRegex(ValueError, "panel physical slots exhausted"):
            c.pair_slot_floor(rule,[first,second])
        rows = c.pair_slot_floor(rule,[first,(*second[:3],base+7_999,2)])
        self.assertTrue(all(a < b for a,b in zip(*(r["lastSlotByOutageOffset"] for r in rows))))

    def test_slot_verification_includes_final_clock_margin(self):
        self.reserved_pair()
        rule = self.r
        base = rule['originMs']
        hi = base + 2*rule['skewMs'] + c._latency(rule)
        self.assertEqual(c._slot_candidates(rule,1000,base,hi)[-1],[0])
        self.assertFalse(c._slot_candidates(rule,1000,base,hi-1)[-1])

    def test_unsigned_pair_checks_last_physical_slot_after_outage_and_retry(self):
        self.reserved_pair()
        def check(slots):
            self.r['slotLimit'] = slots
            view = self.native['tb1CarriageCapacity']
            self.r['rulesId'] = view['rulesId'] = self.native['tb1CarriageRulesId'] = c.rules_id(self.r,1000)
            return preflight.unsigned_preparation(self.native,self.plan,{},0)
        with patch('testnet12_tb1_edge_worker.direct_readback.match'), \
                patch('testnet12_tb1_edge_worker.direct_fees.check'):
            # S=3000s. Four remaining turns cover two positions plus one
            # retry after any single outage. Three do not.
            result = check(3484)
            self.assertFalse(result['projected'])
            from testnet12_tb1_edge_worker import direct_wallet
            from paid_direct_genesis import WIRE_SIZE
            def before_funding(count):
                r = self.r
                raw = b'MSKPDW13'+bytes(WIRE_SIZE-8)+c.CARRIAGE.pack(
                    6,r['originMs'],r['intervalMs'],count,*r['order'],1,3,*(r[k] for k in c.DELAYS))
                return preflight.pair_calendar(direct_wallet.predecessor_rule(raw),c.profile_bounds(self.native),
                    self.plan['originMs'],self.plan['candidates'][0]['terms'][0]['coverageUntilMs'],result['pair'])
            self.assertEqual(before_funding(3484), result['physicalSlotFloor'])
            with self.assertRaisesRegex(ValueError,'final physical slots exhausted in cycle 5'):
                before_funding(3483)
            with self.assertRaisesRegex(ValueError,'final physical slots exhausted in cycle 5'):
                check(3483)

    def test_w13_final_and_its_child_must_both_fit_the_native_cut(self):
        self.reserved_pair()
        def projection():
            return preflight.compare(self.native,self.plan)['candidates'][0]
        report = projection()
        self.assertTrue(report['timelineFits'])
        self.assertFalse(report['projected'])
        first, second = report['pair']
        registrations = [r['edge'] for r in report['registrations']]
        operators = [r['edge'] for r in report['operatorRegistrations']]
        self.assertEqual(len(set(operators)),3)
        self.assertGreater(min(operators),max(registrations))
        self.assertLess(max(operators),report['firstService']['edge'])
        self.assertLessEqual(report['operatorsConfirmed']['edge'],report['firstService']['edge'])
        for job in report['pair']:
            start = self.plan['originMs']+job['sequence']*600000
            self.assertGreaterEqual(job['positions']['final']['clockMs'],start+480000)
            self.assertLessEqual(job['acceptingChildren']['final']['clockMs'],start+510000)
            self.assertLess(job['acceptingChildren']['job']['clockMs'],start-30000)
            self.assertEqual(len(job['phaseLowerBounds']),7)
        self.assertGreater(second['positions']['job']['edge'],first['acceptingChildren']['final']['edge'])
        cut = first['phaseLowerBounds']['final']['throughMs']
        child = first['acceptingChildren']['final']['edge']
        for row in self.plan['opportunities'][child:]:
            row['clockMs'] = max(row['clockMs'],cut+1)
        self.assertIn('W13 final needs 2 distinct',projection()['blocked'])

    def test_w13_shared_inclusive_boundary_is_consumed_once(self):
        from types import SimpleNamespace
        t = SimpleNamespace(rows=[dict(daa=3)]*4,clocks=[10,20,30,40],end=4)
        need = dict(a=dict(fromMs=10,throughMs=20,minimumPositions=2),
                    b=dict(fromMs=20,throughMs=40,minimumPositions=2))
        check = lambda: preflight._phase_positions(t,need,0,0,4,41)
        self.assertEqual(check()['b']['firstEdge'],2)
        t.rows[-1] = dict(daa=4)
        with self.assertRaisesRegex(ValueError,'available 1'):
            check()

    def test_w12_projected_start_lease_and_final_need_committing_children(self):
        candidate = self.w12_plan()
        report = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertTrue(report.get('timelineFits'),report.get('blocked'))
        self.assertFalse(report['projected'])
        self.assertEqual(report['startChild']['edge'],26)
        self.assertEqual(report['generations'][0]['lease']['edge'],27)
        self.assertEqual(report['leaseChild']['edge'],28)
        a,b = report['pair']
        for job in (a,b):
            for name,child in job['acceptingChildren'].items():
                self.assertEqual(child['edge'],job['positions'][name]['edge']+1)
        self.assertGreater(b['positions']['job']['edge'],a['acceptingChildren']['final']['edge'])
        candidate['terms'][0]['startEdge'] = 24
        report = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertIn('registration daa depth',report['blocked'])

    def test_w12_carrier_on_time_but_child_too_late(self):
        candidate = self.w12_plan()
        term = candidate['terms'][0]
        term['leaseSetup'] = dict(edge=215,daa=0,blue=0,work=0,clockMs=0,realMs=1)
        report = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertIn('lease missing accepting child',report['blocked'])
        term['leaseSetup']['edge'] -= 1
        report = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertTrue(report.get('timelineFits'),report.get('blocked'))
        self.assertEqual(report['generations'][0]['leaseSlackMs'],0)
        rows = self.plan['opportunities']
        rows[26]['daa'] = candidate['startUntilDaa']
        for row in rows[27:]:
            row['daa'] = max(row['daa'],rows[26]['daa'])
        report = preflight.compare(self.native,self.plan)['candidates'][0]
        self.assertIn('start missing accepting child',report['blocked'])

    def test_w12_plan_includes_funded_reference_without_presuming_a_concurrent_lease(self):
        view = self.edge_capacity(None)
        report = c.profile_bounds(self.native)
        self.assertIsNone(report['firstCapacityShortage'])
        overlap = report['planWithServiceIfConcurrent']
        self.assertFalse(overlap['selected'])
        self.assertEqual(overlap['axes']['compute'],dict(required=89295,remaining=61327,deficit=27968))
        self.assertEqual(overlap['axes']['transient'],dict(required=228660,remaining=148148,deficit=80512))
        view['compute']['planReference'] -= 1
        with self.assertRaisesRegex(ValueError,'funded release reference'):
            c.profile_bounds(self.native)

    def test_w12_fails_at_exactly_one_missing_compute_unit_of_plan_reference(self):
        view = self.edge_capacity(True)
        view['schedule'][0] -= 1
        shortage = c.profile_bounds(self.native)['firstCapacityShortage']
        self.assertEqual(shortage['stage'],'planPublication')
        self.assertEqual(shortage['axes'],dict(compute=dict(required=57010,remaining=57009,deficit=1)))

    def test_w12_keeps_selected_schedule_and_market_checks(self):
        view = self.edge_capacity(True)
        report = c.profile_bounds(self.native)
        self.assertIsNone(report['firstCapacityShortage'])
        view['schedule'][1] = 142359
        blocked = c.profile_bounds(self.native)['firstCapacityShortage']
        self.assertEqual(blocked['stage'],'planPublication')
        self.assertEqual(blocked['axes']['transient']['deficit'],1)
        view['schedule'][1] = 142360
        resources = [32285,86300,13,70000,70000,2000000]
        c.require_lease_resources(self.native, resources)
        for axis in (0,1,2):
            short = resources.copy()
            short[axis] -= 1
            with self.assertRaises(ValueError):
                c.require_lease_resources(self.native, short)
        for i,limit in enumerate(view['schedule']):
            over = resources.copy()
            over[i] = limit+1
            with self.assertRaisesRegex(ValueError,'native ceiling'):
                c.require_lease_resources(self.native,over)
        self.assertFalse(report['listing']['custodyConfirmed'])
        self.assertFalse(report['launchAuthorized'])
        self.native['directSupply']['market1'] = view['market1'] = False
        with self.assertRaisesRegex(ValueError,'market version'):
            c.profile_bounds(self.native)

    def test_before_fleet_requires_bare_native_capacity(self):
        self.capacity(None)
        with self.assertRaisesRegex(ValueError,'partition.*293088.*35504.*257584'):
            preflight.require_genesis_capacity(self.native)
        self.native.pop('tb1CarriageCapacity')
        with self.assertRaisesRegex(ValueError,'readback unavailable'):
            preflight.require_genesis_capacity(self.native)
        self.native,self.plan = fixture()
        self.r = provision(self.native)
        self.capacity(True)
        with self.assertRaisesRegex(ValueError,'expected bare'):
            preflight.require_genesis_capacity(self.native)

    def test_genesis_only_proves_fixed_split_deficit_before_minimal(self):
        self.capacity(None)
        report=preflight.initial_supply(self.native)
        self.assertFalse(report['sufficient'])
        capacity=report['capacity']
        self.assertEqual(capacity['compute']['deficit'],61526)
        self.assertEqual(capacity['compute']['insideOnlyDeficit'],0)
        self.assertEqual(capacity['transient']['insideOnlyDeficit'],33088)
        self.assertIsNone(capacity['listing']['selected'])
        self.assertNotIn('minimumDeficit',capacity['listing'])
        with self.assertRaisesRegex(ValueError,'293088.*35504.*257584'):
            preflight.require_supply(self.native)

    def test_no_installed_schedule_cannot_claim_a_specific_failed_transaction(self):
        self.capacity(None)
        first = preflight.initial_supply(self.native)['capacity']['firstCapacityShortage']
        self.assertEqual(first['stage'], 'partition')
        self.assertIsNone(first['deadline'])
        self.assertEqual(first['axes']['transient'], dict(required=293088,remaining=35504,deficit=257584))

    def test_first_shortage_uses_both_axes_and_preserves_projected_clocks(self):
        self.capacity(False)
        for case in self.plan['candidates']:
            case['costs']['operator'] = [5]*6
        self.plan['models'][self.plan['firstModel']]['inputs'].extend(
            dict(transactionId=h(700),index=i) for i in range(4,8))
        schedule = self.native['tb1CarriageCapacity']['schedule']
        for compute, transient, stage, axes in (
                (33167,35504,'registration',{'compute'}),
                (33166,35505,'registration',{'transient'}),
                (33166,35504,'lease',{'compute','transient'})):
            schedule[:2] = [compute,transient]
            report = preflight.compare(self.native,self.plan)
            for case, result in zip(self.plan['candidates'],report['candidates'],strict=True):
                first = result['firstCapacityShortage']
                self.assertEqual(first['stage'],stage)
                self.assertEqual(set(first['axes']),axes)
                self.assertFalse(result['projected'])
                expected = (dict(daaExclusive=case['startUntilDaa']) if stage=='registration'
                            else dict(daaExclusive=case['terms'][0]['serviceUntilDaa'],clockMsInclusive=1200123))
                self.assertEqual(first['deadline'],expected)
            self.assertIsNone(report['initialSupply']['capacity']['firstCapacityShortage']['deadline'])

    def test_invalid_schedule_or_synthetic_listing_cost_is_rejected(self):
        self.capacity(True)
        view = self.native['tb1CarriageCapacity']
        for override in [dict(schedule=[100001,35504,1,1,1,1]),dict(schedule=[1,260001,1,1,1,1]),
                         dict(listingLane=5000001,listingDeficit=1)]:
            with patch.dict(view,override),self.assertRaises(ValueError):
                preflight.initial_supply(self.native,self.plan)

    def test_listing_only_for_its_adopted_profile_and_never_combined_with_mass(self):
        for selected in (False,True):
            self.capacity(selected)
            result=preflight.initial_supply(self.native,self.plan)
            self.assertFalse(result['sufficient'])
            cap=result['capacity']
            self.assertEqual(cap['transient']['insideDeficit'],173088)
            self.assertEqual(cap['transient']['outsideDeficit'],84496)
            self.assertEqual(cap['transient']['deficit'],257584)
            self.assertIs(cap['listing']['selected'],selected)
            self.assertEqual(cap['listing'].get('minimumDeficit'),256564576 if selected else None)

            self.assertEqual(cap['preparation'],dict(paidPair=1223392,limit=5000000,
                minimum=262787968 if selected else 1223392,minimumDeficit=257787968 if selected else 0))

    def test_w11_lease_resource_lower_bounds_before_authorization(self):
        self.capacity(False)
        # Even the exact unsigned payload omits the control proof and UTXOs.
        axes = [56019,181236,13,71000,70000,2000000]
        c.require_lease_resources(self.native,axes)
        for i, bad in enumerate([56018,181235,12,56362,56361,1223392]):
            with self.subTest(axis=i),self.assertRaisesRegex(ValueError,'requires at least'):
                c.require_lease_resources(self.native,axes[:i]+[bad]+axes[i+1:])
        self.capacity(True)
        with self.assertRaisesRegex(ValueError,'retained requires at least 262787969'):
            c.require_lease_resources(self.native,axes)
        with self.assertRaisesRegex(ValueError,'257787968 bytes before receipts'):
            preflight.require_supply(self.native)

    def test_native_profile_limits_and_derived_deficit_are_checked(self):
        self.capacity(True)
        view=self.native['tb1CarriageCapacity']
        for row,update in ((view,dict(policy=h(10))),(view,dict(market1=False)),(view,dict(listingDeficit=0)),
                           (view['compute'],dict(join=0)),(view['transient'],dict(lease=0)),(view['transient'],dict(scheduleMinimum=True)),
                           (view['transient'],dict(deficit=0))):
            with patch.dict(row,update),self.assertRaises(ValueError):
                preflight.initial_supply(self.native,self.plan)

    def test_exact_little_endian_rules_and_both_intervals(self):
        # u16 version + three u64 + four seats + faults/quorum + four u64
        wire = bytes.fromhex('0100'+'7b00000000000000'+'e803000000000000'+'50c3000000000000'
                             +'010200030103'+'0a00000000000000'+'3200000000000000'
                             +'6400000000000000'+'3200000000000000')
        self.assertEqual(len(wire),64)
        self.assertEqual(self.r['rulesId'],sha3_512(b'MISAKA/TB1/carriage/rules/v1'+wire).hexdigest())
        one,two = c.comparison(c.rules(self.native),self.r['originMs']+4*c.PERIOD)
        self.assertTrue(one['configured'])
        self.assertFalse(two['configured'])
        self.assertNotEqual(one['rulesId'],two['rulesId'])
        self.assertEqual(one['requiredWidthMs'],521)
        for bound,n,worst in ((one,30,22),(two,15,11)):
            self.assertEqual(bound['windows']['exec']['intersectingSlots'],n+1)
            self.assertEqual(bound['windows']['freeze']['intersectingSlots'],n)
            for data in bound['windows'].values():
                self.assertEqual(data['stampOpportunities'],n)
                self.assertEqual(data['worstOneStopped'],worst)
                self.assertEqual(data['selectedPositionsCredited'],0)

    def test_outage_at_last_legal_slot_and_unusable_interval(self):
        self.r.update(intervalMs=2_000,slotLimit=1201,signatureMs=300)
        self.native['tb1CarriageRulesId']=self.r['rulesId']=c.rules_id(self.r,2000)
        one,two = c.comparison(c.rules(self.native),self.r['originMs']+4*c.PERIOD)
        self.assertEqual(one['windows']['freeze']['stampOpportunities'],0)
        self.assertEqual(two['windows']['exec']['stampOpportunities'],1)
        self.assertEqual(two['windows']['exec']['worstOneStopped'],0)
        self.assertEqual(two['windows']['panel']['minimumShortfall'],2)

    def test_calendar_separate_from_schedule(self):
        self.r.update(originMs=self.r['originMs']+500)
        self.native['tb1CarriageRulesId']=self.r['rulesId']=c.rules_id(self.r,1000)
        one,_ = c.comparison(c.rules(self.native),self.plan['originMs']+4*c.PERIOD)
        self.assertEqual(one['windows']['freeze']['intersectingSlots'],31)
        self.assertEqual(one['windows']['freeze']['completeByCut'],29)

    def test_rule_tampering_and_invalid_calendar(self):
        for update in (dict(order=[0,2,0,3]),dict(intervalMs=500),dict(genesis=h(2)),dict(rulesId=h(888)),
                       dict(quorum=True),dict(signatureMs=290),dict(skewMs=250),dict(activationDaa=9),
                       dict(slotLimit=1<<63),dict(operators=[h(1)]*4),dict(operatorReady=True),
                       dict(parentStallPolicy='wall'),dict(selectionPolicy='override')):
            with self.subTest(update=update),patch.dict(self.r,update),self.assertRaises(ValueError):
                c.rules(self.native)

    def test_positive_plan_never_unblocks_legacy_or_new_supply(self):
        self.plan.update(sufficient=True,carriageAccepted=True)
        for _ in range(2):
            self.assertFalse(preflight.initial_supply(self.native,self.plan)['sufficient'])
            with self.assertRaisesRegex(ValueError,'uncovered pre-Final'):
                preflight.require_supply(self.native,self.plan)
            self.native['directSupply'].pop('carriage',None)
            self.native.pop('tb1CarriageRulesId',None)

    def test_legacy_genesis_cannot_acquire_rules_by_summary_only(self):
        del self.native['tb1CarriageRulesId']
        with self.assertRaises(ValueError):
            preflight.initial_supply(self.native,self.plan)

    def test_valid_body_but_different_genesis_rule_id(self):
        self.native['tb1CarriageRulesId']=h(55)
        with self.assertRaises(ValueError):
            preflight.initial_supply(self.native,self.plan)


def read_pair():
    path = Path(__file__).resolve().parents[1]/'drills/tests/test_tb1_selected_series.py'
    spec = importlib.util.spec_from_file_location('synthetic_series',path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.direct_history(dict(genesis=h(5),ledgerSha256='1'*64,launchSha256='2'*64))


class History(TestCase):
    def setUp(self):
        self.start,self.resident,self.history = read_pair()
        body = self.history['selected']
        self.native = dict(network='devnet-1',genesis=h(5),consensusParamsId='1'*64,consensusScheduleId='2'*64,
                           isolatedGc2=dict(activationDaa=0,profileId=h(91)),minimalGc2Activation=dict(activationDaa=0),
                           tb1Generation=dict(rules=dict(activation_daa=0)),
                           build=dict(sourceCommit='5'*40),tb1DirectService=dict(configuration=h(51),assignment=h(1)))
        self.rule = provision(self.native,1_000_000)
        floor = dict(edge=1,daa=0,blue=0,work=0,clockMs=1,realMs=0)
        duty = dict(seats=self.rule['operators'],serviceUntilDaa=120)
        candidate = dict(openDaa=0,startUntilDaa=10,stableRegistration=floor,terms=[duty])
        contract = dict(deadlineMs=6_000_000,deadlineDaa=100,stable=floor,inference=floor,replay=floor,finality=floor)
        self.plan = dict(launch=dict(clock=dict(mode='wall'),session='run'),peers=self.history['scope']['peers'],
                         sourceCommit='5'*40,firstModel=h(92),models={h(92):dict(decision=h(93))},genesis=h(5),
                         configuration=h(51),pairContracts=[contract,contract],originMs=1_000_000,candidates=[candidate])
        self.rows = []
        def insert(clock,stage=None,ident=None,seat=None,n=None,at=None):
            i = len(self.rows)
            block = h(1000+at) if at is not None else (h(5000+i) if i else h(5))
            parent = self.rows[-1] if i else dict(block=h(0),stateRoot=h(0),daa=0,blue=0)
            effects = [] if stage is None else [dict(stage=stage,id=ident or h(6000+i),seat=seat,sequence=n)]
            carrier = dict(original=h(7000+i),fees=h(8000+i),reservation=h(9000+i),authority=h(91),
                           validationReceipt=h(10000+i),transactions=[h(11000+i)],
                           available=dict.fromkeys(c.BUDGET,100),spent=dict.fromkeys(c.BUDGET,5))
            if stage in c.CONTROL:
                slot = (clock-1_000_000)//1_000
                who = self.rule['order'][slot%4]
                carrier.update(term=h(1),slot=slot,firstSlot=0,endSlot=50_000,stampMs=clock+10,activeMask=15,seat=who,
                               operator=self.rule['operators'][who],deadlineMs=9_000_000,deadlineDaa=120,
                               purpose=stage,round=h(9500+n) if n else None,measurement=dict.fromkeys(c.DELAYS,1),
                               timeVotes=[dict(seat=q,timeMs=clock+11) for q in range(3)])
                if stage=='execFreeze':
                    carrier['transactions'].append(h(13000+i))
                carrier['available'].update(io=80000,transport=80000,retained=20000)
                carrier['spent'].update(io=70100,transport=70000,retained=18543,signatures=13,verification=13)
                carrier['childAcceptance']=[dict(transactionId=tx,index=k+1)
                                            for k,tx in enumerate(carrier['transactions'])]
            self.rows.append(dict(edge=i,block=block,parent=parent['block'],stateRoot=h(12000+i),
                parentStateRoot=parent['stateRoot'],palwCommitment=h(500+at) if at is not None else h(700+i),
                clockMs=clock,work=0,daa=at if at is not None else parent['daa'],blue=10*at if at is not None else parent['blue'],
                lane='control' if stage in c.CONTROL else 'ordinary',effects=effects,carrier=carrier))
            if stage in c.CONTROL:
                self.rows[-1]['palwCommitment']=parent['stateRoot']
                self.rows[-1].update(securityParent=parent['block'],gc2Profile=h(91))
        insert(1_000_000)
        for i in range(4):
            insert(1_010_000+i*10000,'registration',h(81+i),seat=i)
        insert(1_090_000)
        insert(1_100_000,'start',h(57),at=0)
        insert(1_200_000,at=1)
        insert(1_300_000,'lease',h(90),at=2)
        for i in range(5,8):
            insert(1_400_000+i*10_000,'operator',seat=i)
        for i,cycle in enumerate(body['cycles']):
            b = 3+8*i
            s = 4_000_000+600_000*i
            n = i+5
            tag = lambda v:h(200+100*i+v)
            cycle['ready']['accepted']['clockMs']=str(s-200_000)
            insert(s-200_000,'jointReady',tag(9),n=n,at=b)
            insert(s-50_000,'job',tag(2),n=n,at=b+1)
            insert(s-30_000,'queueFreeze',n=n)
            insert(s-20_000,'execFreeze',tag(6),n=n,at=b+2)
            insert(s-10_000,'execStable',n=n)
            insert(s,'execShares',n=n)
            insert(s+10_000,'execCertificate',n=n,at=b+3)
            insert(s+215_000,'claim',tag(10),n=n,at=b+4)
            insert(s+220_000,'panelFreeze',tag(8),n=n)
            insert(s+225_000,'panelStable',n=n)
            insert(s+245_000,'panelShares',n=n)
            insert(s+250_000,'panelCertificate',n=n,at=b+5)
            insert(s+300_000,'g14',tag(18),n=n,at=b+6)
            insert(s+330_000,'final',tag(21),n=n,at=b+7)
        insert(5_000_000,at=19)
        body['blocks'] = [row['block'] for row in self.rows[6:]]
        records = {row['block']:row for row in self.rows}
        for item in body['points']:
            item['parent'] = records[item['block']]['parent']
            item['palwCommitment'] = records[item['block']]['palwCommitment']
        for item in self.history['observers'].values():
            item['selectedSha256'] = native_digest(body)
        self.peers = []
        for peer in self.plan['peers']:
            def call(kind,params=None,*,peer=peer):
                if kind=='getInfo': return dict(isSynced=True,p2pId=peer)
                if kind=='getPalwNodeStatus': return dict(importSessionAvailable=True,pruningImportStable=True,
                        importSessionPhase='idle',importSessionEpoch=1,consensusParamsId='1'*64,
                        consensusScheduleId='2'*64,genesisHash=h(5))
                if kind=='getBlockDagInfo': return dict(sink=h(1019))
                if kind=='getPalwFenceSchedule':
                    self.assertEqual(params['view'],c.CONTROL_VIEW)
                    tip,block=params['key'].split('/')
                    child=records[block]
                    parent=records[child['parent']]
                    state=dict(parent['carrier'],rulesId=self.rule['rulesId'],carrier=parent['block'],
                               parent=parent['parent'],parentStateRoot=parent['parentStateRoot'],
                               daa=parent['daa'],blue=parent['blue'],accepting=block,acceptingDaa=child['daa'],
                               acceptingBlue=child['blue'],acceptingClockMs=child['clockMs'])
                    doc=dict(kind=c.CONTROL_VIEW,version=1,readOnly=True,found=True,importEpoch='1',
                             selectedBlock=tip,genesis=h(5),accepting=block,state=state)
                    return dict(available=True,found=True,viewJson=json.dumps(doc))
                self.assertEqual(kind,'getBlock')
                r=records[params['hash']]
                return dict(block=dict(verboseData=dict(isChainBlock=True,hash=r['block'],selectedParentHash=r['parent']),
                    header=dict(hash=r['block'],daaScore=r['daa'],blueScore=r['blue'],palwStateRoot=r['palwCommitment'],
                                utxoCommitment=h(3))))
            self.peers.append(Mock(peer=peer,call=call))

    def read(self,peer,tip,rule):
        return dict(peer=peer.peer,session='run',launchSha256='2'*64,ledgerSha256='1'*64,
                    rulesId=rule,genesis=h(5),tip=tip,selected=self.rows,
                    monotonicNs=[i*100_000_000+int(peer.peer) for i in range(len(self.rows))])

    def measure(self,reader=True):
        return c.measure(self.native,self.plan,0,history=self.history,start=self.start,resident=self.resident,
                         peers=self.peers,guard=lambda:None,read_native=self.read if reader is True else reader)

    def test_trace_requires_eight_readers_and_remains_diagnostic(self):
        result = self.measure()
        self.assertIn('positions',result,result['firstShortage'])
        self.assertEqual(len(result['observedNs']),8)
        self.assertEqual(len(result['positions']),37)
        self.assertEqual(result['measuredFeesSompi'],185)
        self.assertEqual(result['positions'][0]['remaining']['stock'],95)
        self.assertFalse(result['sufficient'] or result['signingAuthorized'] or result['launchAuthorized'])
        self.assertNotIn('positions',self.measure(None))
        self.peers.pop()
        self.assertNotIn('positions',self.measure())

    def test_one_term_can_share_a_grant_but_cannot_reuse_an_invoice_or_reassign_it(self):
        controls = [r['carrier'] for r in self.rows if r['lane']=='control']
        for carrier in controls:
            carrier['reservation'] = h(71)
        self.assertEqual(len(self.measure()['positions']),37)
        for change in [dict(term=h(8)), *[{k:controls[0][k]} for k in
                       ('fees','validationReceipt','transactions','original')]]:
            with self.subTest(change=change),patch.dict(controls[1],change),self.assertRaises(ValueError):
                c._route(self.rows,self.rule,h(1019))

    def test_one_wrong_native_child_or_payment_blocks_all_eight_observers(self):
        old=self.peers[6].call
        for delta in (dict(accepting=h(567)),dict(fees=h(223)),dict(slot=False),dict(authority=h(0))):
            def altered(kind,params=None):
                response=old(kind,params)
                if kind=='getPalwFenceSchedule':
                    body=json.loads(response['viewJson'])
                    body['state'].update(delta)
                    response['viewJson']=json.dumps(body)
                return response
            with self.subTest(delta=delta),patch.object(self.peers[6],'call',altered):
                self.assertNotIn('positions',self.measure())

    def test_one_divergent_reader_or_incomplete_replay_cannot_count(self):
        def divergent(peer,*args):
            data = deepcopy(self.read(peer,*args))
            if peer.peer=='6': data['selected'][1]['stateRoot']=h(8888)
            return data
        self.assertNotIn('positions',self.measure(divergent))
        self.history['selected']['claims'][h(210)]['reviews'][0]['acceptedReplayRowPresent']=False
        for observer in self.history['observers'].values():
            observer['selectedSha256']=native_digest(self.history['selected'])
        self.assertNotIn('positions',self.measure())

    def test_forged_header_slot_and_empty_derived_freezes(self):
        row = self.rows[1]
        carrier = row['carrier']
        for delta in (dict(operator=h(600)),dict(activeMask=0),dict(deadlineDaa=0),
                      dict(purpose='panelFreeze'),dict(purpose='queueFreeze'),dict(timeVotes=[]),
                      dict(transactions=[]),dict(childAcceptance=[]),dict(original=self.rows[2]['carrier']['original']),
                      dict(stampMs=carrier['stampMs']+470),dict(available=dict.fromkeys(c.BUDGET,2))):
            with self.subTest(delta=delta),patch.dict(carrier,delta),self.assertRaises(ValueError):
                c._route(self.rows,self.rule,h(1019))
        with patch.dict(row,work=1),self.assertRaises(ValueError):
            c._route(self.rows,self.rule,h(1019))
        with patch.dict(row,parent=h(20)),self.assertRaises(ValueError):
            c._route(self.rows,self.rule,h(1019))

    def test_exec_group_is_one_position_and_job_uses_ordinary_carrier(self):
        freeze = next(r for r in self.rows if r['carrier'].get('purpose')=='execFreeze')
        with patch.dict(freeze['carrier'],transactions=[h(123)]),self.assertRaises(ValueError):
            c._route(self.rows,self.rule,h(1019))
        with patch.dict(freeze['effects'][0],stage='job'),self.assertRaises(ValueError):
            c._route(self.rows,self.rule,h(1019))

    def test_axes_remain_independent(self):
        floor = self.plan['pairContracts'][0]['stable']
        for axis in ('blue','work','daa','realMs','clockMs','edge'):
            with self.subTest(axis=axis),patch.dict(floor,{axis:999999}):
                report = self.measure()
                self.assertNotIn('positions',report)
                self.assertIn(axis if axis!='realMs' else 'elapsed',report['firstShortage']['reason'])

    def test_control_history_prices_storage_and_the_complete_signed_lease(self):
        carrier = self.rows[8]['carrier']
        self.assertEqual(carrier['purpose'],'lease')
        for change in (dict(signatures=12,verification=12),dict(transport=56361),dict(retained=18542)):
            with patch.dict(carrier['spent'],change):
                self.assertIn('unfunded control receipt',self.measure()['firstShortage']['reason'])
        with patch.dict(carrier['available'],storageMass=4):
            gap = self.measure()['firstShortage']
            self.assertEqual((gap['reason'],gap['required'],gap['remaining']),('storageMass',5,4))

    def test_first_capacity_deficit_reports_required_remaining_and_original_cut(self):
        self.rows[1]['carrier']['available']['stock']=3
        gap = self.measure()['firstShortage']
        self.assertEqual(gap['stage'],self.rows[1]['carrier']['original'])
        self.assertEqual((gap['reason'],gap['required'],gap['remaining']),('stock',5,3))
        self.assertEqual(gap['deadline']['deadlineDaa'],120)

    def test_late_gc2_cut_or_different_security_parent(self):
        with patch.dict(self.native['isolatedGc2'],activationDaa=1):
            self.assertNotIn('positions',self.measure())
        with patch.dict(self.rows[1],securityParent=h(900)):
            self.assertNotIn('positions',self.measure())
