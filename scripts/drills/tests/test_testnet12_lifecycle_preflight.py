import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import testnet12_lifecycle_preflight as preflight


class CycleCapacityEvidence(unittest.TestCase):
    def test_qwen_measurement_reports_overload_and_unmeasured_capacity(self):
        source = preflight.ROOT / 'docs/evidence/palw/testnet12-cycle-capacity-qwen8b.json'
        report = preflight.cycle_capacity_report(source)
        self.assertEqual(report['public600SecondQualification'], 'unmeasured')
        self.assertEqual(report['comparisonStatus'], 'conditional-comparison')
        for scenario in report['comparison']['scenarios']:
            resources = {row['resource']: row for row in scenario['resources']}
            self.assertEqual(resources['Miner execution']['status'], 'exceeds')
            self.assertEqual(resources['Panel execution']['status'], 'exceeds')
            self.assertEqual(resources['Body spool stock illustration']['status'], 'unknown')
            self.assertIn('max-combined-8192.json', resources['Panel execution']['basis'])

    def test_missing_comparison_is_unmeasured(self):
        self.assertEqual(preflight.cycle_capacity_report(None),
                         dict(public600SecondQualification='unmeasured', comparisonStatus='not-supplied'))


class LegacyCapacityAudit(unittest.TestCase):
    def setUp(self):
        self.block = 'a' * 128
        self.bonds = ['b' * 128 + ':' + str(i) for i in range(8)]
        self.ids = [f'{i:0128x}' for i in range(1, 22)]
        self.roster = dict(block=self.block, activeBonds=[self.bonds[i] for i in (0, 5, 7)], claimIds=self.ids)
        self.views = {}
        for index, key in enumerate(self.ids):
            done = index >= 15
            audit = dict(status='applicable', validReceipts=2 if done else 1, requiredReceipts=2,
                         satisfied=done, awaiting=not done, auditedAtDaa=30300 if done else None)
            if not done:
                audit['additionalEligibleBonds'] = [self.bonds[3]]
            self.views[key] = dict(tipBlock=self.block,kind='palwClaimLifecycle',claimId=key,nowDaa=30331,capacityAudit=audit)

    def run_check(self, alternate=None):
        class Peer:
            def __init__(self, views):
                self.views = views

            def call(self, method, args):
                if method != 'getPalwFenceSchedule' or args['view'] != 'claim-lifecycle':
                    raise AssertionError('unexpected RPC')
                return dict(available=True, found=True, viewJson=json.dumps(self.views[args['key']]))

        peers = [Peer(self.views) for _ in range(3)] + [Peer(alternate or self.views)]
        return preflight.legacy_capacity_audit(peers, dict(block=self.block), self.roster)

    def test_pending_claims_need_an_independent_remaining_bond(self):
        report = self.run_check()
        self.assertEqual(report['insufficientClaims'], 15)
        self.assertEqual([r['shortfall'] for r in report['claims']], [1]*15 + [0]*6)
        self.roster['activeBonds'].append(self.bonds[3])
        report = self.run_check()
        self.assertEqual(report['insufficientClaims'], 0)
        self.assertFalse(report['executionVerified'])

    def test_unconfirmed_cut_or_missing_receipts_are_not_zero(self):
        first = self.ids[0]
        for change in (dict(nowDaa=30332), dict(tipBlock='f'*128), dict(capacityAudit=dict(status='unknown'))):
            altered = {**self.views, first: {**self.views[first], **change}}
            with self.assertRaises((ValueError, preflight.CutMoved)):
                self.run_check(altered)
        self.roster['activeBonds'].append(self.bonds[5])
        with self.assertRaisesRegex(ValueError, 'duplicate audit outpoint'):
            self.run_check()


class InitialVssHistory(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.run_dir = Path(temporary.name)
        (self.run_dir/'initial-setup').mkdir()
        self.checkpoint = dict(genesis='g', block=f'{2942:0128x}', parent=f'{2941:0128x}', blue=2942, daa=1466)
        self.jobs = dict(jobs=[dict(selector='a'*128), dict(selector=dict(successor_of_initial_duty='a'*128))])
        rounds = dict(PANEL=dict(vssAndFreezeBlue=[2650,2698,2722,2746,2770,3010]),
                      EXEC=dict(vssAndFreezeBlue=[2802,2850,2874,2898,2922,2962],releaseFromDaa=1483))
        calendar = dict(genesis='g', dutyAssignment='a'*128, assignment='b'*128, proposal=dict(rounds=rounds))
        self.calendar_path = self.run_dir/'initial-setup/recovery-calendar-court-and-two-payments.json'
        self.calendar_path.write_text(json.dumps(calendar))
        reviews = [dict(dutyAssignment='a'*128,approvedAssignment='b'*128)]*4
        (self.run_dir/'four-node-funded-recovery.json').write_text(json.dumps(dict(genesis='g',reviews=reviews)))

    def history(self, gap=None, divergent=False):
        from unittest.mock import patch
        peers = [object() for _ in range(4)]
        def selected(peer, block):
            blue = int(block,16)
            if divergent and peer is peers[-1] and blue == 2698:
                block = 'c'*128
            parent = blue-2 if blue-1 == gap else blue-1
            return dict(blue=blue,block=block,parent=f'{parent:0128x}')
        with patch.object(preflight,'selected_header',side_effect=selected):
            return preflight.initial_vss_history(peers,self.checkpoint,self.run_dir,self.jobs)

    def test_selected_2697_to_2699_blocks_before_miner(self):
        with self.assertRaisesRegex(ValueError,'PANEL VSS cut at Blue 2698'):
            self.history(gap=2698)

    def test_exec_ready_deadline_is_also_a_cut(self):
        with self.assertRaisesRegex(ValueError,'EXEC VSS cut at Blue 2922'):
            self.history(gap=2922)

    def test_unrelated_skip_and_future_scores(self):
        self.assertEqual(len(self.history(gap=2700)['selectedBlocks']),10)
        self.checkpoint.update(blue=2898,block=f'{2898:0128x}',parent=f'{2897:0128x}')
        report = self.history()
        self.assertEqual(report['futureBlue'],[2922])
        self.assertEqual(len(report['selectedBlocks']),9)

    def test_even_one_observer_with_different_cut_blocks(self):
        with self.assertRaisesRegex(ValueError,'different selected VSS'):
            self.history(divergent=True)

    def test_reject_calendar_for_another_assignment(self):
        self.jobs['jobs'][1]['selector']['successor_of_initial_duty']='d'*128
        with self.assertRaisesRegex(ValueError,'funded recovery'):
            self.history()

    def test_exec_close_is_exclusive_even_before_daa_deadline(self):
        self.checkpoint['blue']=2962
        with self.assertRaisesRegex(ValueError,'close elapsed'):
            self.history()


class Lifecycle(unittest.TestCase):
    def test_only_the_bound_producer_may_read_the_source_directory(self):
        launch = dict(sourceProducer=0, sourceDirectory='/session/requests')
        env = ['MISAKA_MOE3_SOURCE_REQUEST=/session/requests']
        preflight.check_source_environment(launch, 0, env)
        preflight.check_source_environment(launch, 1, [])
        for index, raw in ((0, []), (0, env * 2), (1, env), (0, ['MISAKA_MOE3_SOURCE_REQUEST=/other']),
                           (1, ['MISAKA_PRIVATE_MOE3_LAUNCH_DIR=/other']),
                           (0, env + ['MISAKA_PRIVATE_MOE3_SOURCE_REQUEST=/other'])):
            with self.subTest(index=index, raw=raw), self.assertRaisesRegex(ValueError, 'source request directory'):
                preflight.check_source_environment(launch, index, raw)

    def test_eight_node_awards_require_both_sealed_grants_and_the_same_running_producer(self):
        source = dict(node=0, peer='node0', maxRequests=[3, 3], sessionMaxRequests=3)
        fleet = dict(nodes=[dict(peer=f'node{i}') for i in range(8)])
        preflight.check_award_source(source, fleet)
        for changed in (None, dict(source, peer=None), dict(source, node=1, peer='node1'),
                        dict(source, maxRequests=[3]), dict(source, maxRequests=[3, 4]),
                        dict(source, sessionMaxRequests=None), dict(source, sessionMaxRequests=6)):
            with self.subTest(source=changed), self.assertRaisesRegex(ValueError, 'two-job source'):
                preflight.check_award_source(changed)
        fleet['nodes'][0]['peer'] = 'restarted'
        with self.assertRaisesRegex(ValueError, 'running source producer'):
            preflight.check_award_source(source, fleet)

    def test_launch_reuses_reports_from_the_same_validated_prepare(self):
        from unittest.mock import patch
        workers = [{'command': 'mine-paid-series'}, {'command': 'follow-paid-claim'}]
        candidate = dict(sourceCommit='e'*40, nodeBinary={'path':'node'},
                         cliBinary={'path':'cli'}, genesis='g')
        manifest = dict(sourceCommit=candidate['sourceCommit'], nodeBinary=candidate['nodeBinary'],
                        workerBinary=candidate['cliBinary'], workers=workers)
        report = dict(stage='award', fundingInputs=['same validated native report'])
        def prepared(value, *, authority_inspections):
            self.assertIs(value, manifest)
            self.assertEqual(authority_inspections, [])
            authority_inspections.extend([{'genesis':'g'}, report])
            return {'genesis':'g'}, [], [], [['miner'], ['follower']], set(), []
        with patch.object(preflight, 'read', return_value=manifest), \
             patch.object(preflight, 'prepare', side_effect=prepared), \
             patch.object(preflight.subprocess, 'check_output',
                          side_effect=AssertionError('duplicate native inspection')):
            result = preflight.inspect_launch('fixture-manifest', candidate)
        self.assertEqual(result[2], ['miner'])
        self.assertEqual(result[4], [None, report])

    def test_bad_selected_reply_does_not_become_a_tip_retry(self):
        from unittest.mock import Mock, patch
        from palw_fleet_pin import SelectionLost
        old, new = 'a'*128, 'b'*128
        for error, tip, retry in [(ValueError('bad hash'), new, False), (SelectionLost(), new, True),
                                  (SelectionLost(), None, False), (SelectionLost(), old, False)]:
            peers = [Mock() for _ in range(4)]
            for peer in peers:
                peer.call.side_effect = [dict(sink=old), dict(sink=tip)]
            with (self.subTest(error=error, tip=tip), patch.object(preflight, 'identity'),
                  patch.object(preflight, 'selected_header', side_effect=error)):
                with self.assertRaises(ValueError) as ctx:
                    preflight.selected(peers, {})
                self.assertEqual(isinstance(ctx.exception, preflight.CutMoved), retry)

    def test_four_peer_cut_retries_only_whole_observations_on_branch_race(self):
        import threading
        from unittest.mock import patch
        tip1,tip2,root,parent=(str(i)*128 for i in range(1,5))
        barrier=threading.Barrier(4,timeout=3)
        class Peer:
            def __init__(self,index):
                self.index=index
                self.attempt=0
                self.lock=threading.Lock()

            def call(self,name,params=None):
                # A single connection must never receive overlapping calls.
                if not self.lock.acquire(False):
                    raise AssertionError('concurrent calls on a single connection')
                try:
                    tip=tip1 if self.attempt==1 and self.index==0 else tip2
                    if name=='getBlockDagInfo':
                        barrier.wait()
                        return dict(sink=tip,virtualDaaScore=10)
                    if name=='getPalwStateCarriage':
                        return dict(available=True,offset=0,totalBytes=3,header={'hash':tip},
                                    parentHeader={'hash':parent,'daaScore':8},stateRoot=root)
                    raise AssertionError(name)
                finally:
                    self.lock.release()
        peers=[Peer(i) for i in range(4)]
        candidate=dict(genesis='g',params='p',schedule='s')
        def attempt(checks):
            for peer in peers:
                peer.attempt+=1
            checks.check('before','ledger',lambda:peers[0].attempt)
            checks.check('cut','ledger',lambda:preflight.selected(peers,candidate,11))
        with patch.object(preflight,'identity',side_effect=lambda p:dict(candidate,peer=str(p.index),importEpoch=1)), \
             patch.object(preflight,'selected_header',side_effect=lambda p,t:dict(block=t,parent=parent,daa=9)):
            rows,n=preflight.retry_cut(attempt,3)
            self.assertEqual(n,2)
            self.assertEqual(rows[0]['evidence'],2)
            self.assertEqual(rows[1]['evidence']['checkpoint']['block'],tip2)
            rows,n=preflight.retry_cut(lambda c:c.check('cut','ledger',lambda:preflight.selected(peers,candidate,10)),3)
            self.assertEqual(n,1)
            self.assertEqual(rows[0]['status'],'blocked')

    def test_exhausted_cut_discards_passes_and_persistent_errors_do_not_retry(self):
        def race(checks):
            checks.check('old-view','ledger',lambda:'stale')
            checks.check('tip','ledger',lambda:preflight.same_cut(False,'cut moved'))
        rows,n=preflight.retry_cut(race,3)
        self.assertEqual(n,3)
        self.assertTrue(all(r['status']=='blocked' and 'evidence' not in r for r in rows))
        rows,n=preflight.retry_cut(lambda c:c.check('contract','ledger',lambda:preflight.require(False,'wrong scope')),3)
        self.assertEqual(n,1)

    def test_negative_stock_cannot_offset_existing_reservations(self):
        row = dict(job=0, status='selected-state-lower-bound', selectedCapacityVerified=False,
                   currentNativeAdmissionStillRequired=True, minimum={'stockBytes':5}, stockLimitBytes=10,
                   unassignedBytes='-8', assignedBytes='12')
        capacity = dict(profile='ordinary-paid', stateParent='p', stateRoot='s', status='future-demands-pending',
                        refusal=None, fullSeriesAdmissionProven=False, fixedInputBoundsComplete=True,
                        currentNativeAdmissionStillRequired=True, runtimeRecheck='ordinary-exec-registration-before-signing',
                        reservationsCreated=0, signatures=0, jobs=[row])
        with self.assertRaisesRegex(ValueError, 'invalid native stock counter'):
            preflight.check_capacity(capacity, dict(parent='p', parentStateRoot='s'), 1)

    def test_receipt_alias_across_generations_is_rejected(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            for i,role in enumerate(('worker','holder','successor-holder')):
                data=dict(genesis='g',nodes=[0,1,2,3],outputs=[dict(label=role,address='a',amountSompi=5,
                         transactionId='01'*64,index=min(i,1))])
                (root/f'{role}-fee-outputs-confirmed.json').write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError,'duplicate outpoint'):
                preflight.inventory(root,{'genesis':'g'})

    def test_shared_capacity_pending_refused_and_different_parent_fail_closed(self):
        cut=dict(parent='p',parentStateRoot='s')
        quote=dict(stateParent='p',stateRoot='s',reservationsCreated=0,signatures=0,
                   jobs=[dict(job=i,status='exact-current-native-demand') for i in (0,1)],
                   refusal=None,status='exact-prospective-set-fits',fullSeriesAdmissionProven=True,
                   unresolvedJobs=0,prospectivePhases=[1],currentNativeAdmissionStillRequired=True,
                   requestedBytes=20,limitBytes=25,unassignedBytes='2',assignedBytes='3')
        self.assertEqual(preflight.check_capacity(quote,cut,2)['requestedBytes'],20)
        for changes in ({'requestedBytes':21},{'stateParent':'moved'},{'unresolvedJobs':1},
                        {'status':'future-demands-pending'}, {'refusal':'full'},{'jobs':quote['jobs'][:1]}):
            with self.subTest(changes=changes),self.assertRaises(ValueError):
                preflight.check_capacity(dict(quote,**changes),cut,2)
        with self.assertRaises(ValueError):
            preflight.check_capacity(None,cut,2)

    def test_future_native_recheck_is_conditional_without_reserving_or_promising_seats(self):
        cut=dict(parent='p',parentStateRoot='s')
        future=dict(job=1,status='awaiting-native-election',minimum={
            'stockBytes':8,'service':dict(compute_mass=3,transient_mass=5,verification_units=4)})
        data=dict(stateParent='p',stateRoot='s',reservationsCreated=0,signatures=0,requestedBytes=13,
                  limitBytes=20,assignedBytes='5',unassignedBytes='2',refusal=None,unresolvedJobs=1,
                  jobs=[dict(job=0,status='exact-current-native-demand',quote={'status':'native-unsigned-admission-quote'}),future],
                  runtimeRecheck='ordinary-exec-registration-before-signing',fixedInputBoundsComplete=True,
                  fullSeriesAdmissionProven=False,currentNativeAdmissionStillRequired=True,status='future-demands-pending')
        report=preflight.Checks()
        out=report.check('aggregate-service-mass-verification-and-stock','ledger',lambda:preflight.check_capacity(data,cut,2))
        self.assertEqual(report.rows[0]['status'],'conditional')
        self.assertFalse(out['fullSeriesAdmissionProven'])
        for change in ({'fixedInputBoundsComplete':False},{'runtimeRecheck':'manual'},{'requestedBytes':14},
                       {'fullSeriesAdmissionProven':True},{'jobs':[data['jobs'][0],dict(job=1,status='waiting')]}):
            with self.subTest(change=change),self.assertRaises((ValueError,KeyError)):
                preflight.check_capacity(dict(data,**change),cut,2)

    def test_quote_distinguishes_selected_daa_and_registration_candidate(self):
        cut = dict(daa=10, parentDaa=10, blue=21)
        pending = 'awaiting-actual-close-candidate'
        exact = 'native-unsigned-admission-quote'
        jobs = [dict(job=0, registrationQuote=dict(status=pending)),
                dict(job=1, registrationQuote=dict(status=exact, candidateDaa=12, candidateBlue=22))]
        bounds = [dict(job=0, registrationStatus=pending, evaluatedAtDaa=10, status='selected-state-lower-bound'),
                  dict(job=1, registrationStatus=exact, candidateBlue=22, evaluatedAtDaa=12, status='exact-native-admission')]
        capacity = dict(profile='ordinary-paid', stateParentDaa=10, evaluatedAtDaa=10, jobs=bounds)
        quote = dict(stateParentDaa=10, jobs=jobs, capacity=capacity)
        preflight.quote_clocks(quote, cut)
        for row,key,wrong in ((cut,'parentDaa',11), (quote,'stateParentDaa',9), (capacity,'stateParentDaa',11),
                              (capacity,'evaluatedAtDaa',True), (bounds[0],'evaluatedAtDaa',12),
                              (bounds[1],'evaluatedAtDaa',10), (bounds[1],'registrationStatus',pending),
                              (bounds[0],'job',False), (bounds[1],'status','selected-state-lower-bound')):
            old, row[key] = row[key], wrong
            with self.subTest(key=key,wrong=wrong),self.assertRaises(ValueError):
                preflight.quote_clocks(quote,cut)
            row[key] = old
        for blue, daa in ((21,10), (22,9), (23,10)):
            jobs[1]['registrationQuote'].update(candidateBlue=blue,candidateDaa=daa)
            bounds[1]['evaluatedAtDaa'] = daa
            with self.assertRaises(ValueError):
                preflight.quote_clocks(quote,cut)
        jobs[1]['registrationQuote'].update(candidateBlue=22,candidateDaa=10)
        preflight.quote_clocks(quote,cut)
        bounds.pop()
        with self.assertRaises(ValueError):
            preflight.quote_clocks(quote, cut)

    def test_p2_clocks_follow_native_aggregate_not_outer_quote(self):
        def demand(blue):
            clock = dict(candidateBlue=blue, candidateDaa=20)
            quote = dict(clock, completeP2PopulationVerified=True, courtBucketAtParent=dict(nativeAggregateInput=clock))
            return dict(status='exact-current-native-demand', quote=quote)
        cut = dict(blue=30, daa=20, parentDaa=19)
        capacity = dict(candidateBlue=31, candidateDaa=20, stateParentDaa=19,
                        jobs=[demand(31), demand(31)], status='exact-prospective-set-fits')
        report = dict(stateParentDaa=19, capacity=capacity)
        preflight.quote_clocks(report,cut)
        capacity['jobs'][1] = demand(32)
        with self.assertRaisesRegex(ValueError, 'exact clocks'):
            preflight.quote_clocks(report,cut)
        capacity['status'] = 'future-demands-pending'
        preflight.quote_clocks(report,cut)
        capacity['jobs'][0]['quote']['candidateBlue'] = 34
        with self.assertRaisesRegex(ValueError, 'aggregate clocks'):
            preflight.quote_clocks(report,cut)

    def test_native_quote_refuses_a_shared_payer_source_or_stale_cut(self):
        cut=dict(block='b',parent='p',parentStateRoot='root',genesis='g',parentDaa=7,daa=8,blue=17)
        def job(n):
            fee=dict(outpoint=dict(transactionId='23'*64,index=n),coinSelection='exact-authorized-input',
                     inputSompi=500,maximumFeeSompi=5)
            return dict(job=n,slot=n,assignment='a',funding=[fee])
        value=dict(outcome='finite_series_unsigned_preflight',genesis='g',sink='b',stateParent='p',stateParentDaa=7,
                   signatures=0,privateKeyReads=0,submitted=False,jobs=[job(0),job(1)],capacity=dict(
                       stateRoot='root',stateParent='p',stateParentDaa=7,status='future-demands-pending',
                       jobs=[dict(status='future-demand-lower-bound-only') for _ in range(2)],
                       candidateBlue=17,candidateDaa=8))
        self.assertEqual(len(preflight.quoted_series(value,cut,2)),2)
        with self.assertRaises(ValueError):
            preflight.quoted_series(dict(value,sink='prior'),cut,2)
        value['jobs'][1]['funding']=value['jobs'][0]['funding']
        with self.assertRaisesRegex(ValueError,'alias'):
            preflight.quoted_series(value,cut,2)



class CandidateFleet(unittest.TestCase):
    def nodes(self, root, count, pairs=1):
        nodes=[]
        for index in range(count):
            db=root/f'db-{index}'
            custody=root/f'holder-{index}'
            db.mkdir();custody.mkdir()
            (db/'data').write_bytes(b'x'*(index+1))
            node=dict(argv=[f'--appdir={db}',f'--palw-tb1-custody-dir={custody}'],ports=dict(json=20000+index))
            archives=dict(genesis='01'*64,maximum_live_claims=2,maximum_total_claims=2,
                          maximum_payload_bytes_per_claim=7,pairs=[dict(directory=str(root/f'archive-{index}-{j}'),
                          backup=str(root/f'backup-{index}-{j}')) for j in range(pairs)])
            (custody/'managed-court-archives-v1.json').write_text(json.dumps(archives))
            nodes.append(node)
        return nodes

    def test_all_candidate_connections_are_required_but_four_observers_stay_distinct(self):
        from unittest.mock import patch
        candidate=dict(genesis='g',params='p',schedule='s')
        class Peer:
            def __init__(self,index,count):
                self.index=index
                self.adjacent=[str(i) for i in range(count) if i!=index]
                self.daa=3
                self.ip='127.0.0.1'
            def call(self,name):
                if name=='getConnectedPeerInfo':return dict(peerInfo=[dict(id=i,address=dict(ip=self.ip,port=30000+n))
                    for n,i in enumerate(self.adjacent)])
                if name=='getBlockDagInfo':return dict(virtualDaaScore=self.daa)
                raise AssertionError(name)
        with patch.object(preflight,'identity',side_effect=lambda p:dict(candidate,peer=str(p.index),importEpoch=1)):
            for count in (4,8):
                peers=[Peer(i,count) for i in range(count)]
                result=preflight.candidate_connections(peers,candidate,4)
                self.assertEqual(result['candidates'],count)
                self.assertTrue(result['fullMesh'])
                selected=preflight.observation_indices({'observation_nodes':[0,2,4,7]},count) if count==8 else range(4)
                self.assertEqual(len(preflight.peer_map([peers[i] for i in selected],lambda p:p.index)),4)
                peers[-1].ip='203.0.113.1'
                with self.assertRaisesRegex(ValueError,'isolated loopback endpoint'):
                    preflight.candidate_connections(peers,candidate,4)
                peers[-1].ip='127.0.0.1'
                peers[-1].daa=4
                with self.assertRaisesRegex(ValueError,'original EXEC window elapsed'):
                    preflight.candidate_connections(peers,candidate,4)
                peers[-1].daa=3
                peers[-1].adjacent.pop()
                if count==8:
                    with self.assertRaisesRegex(ValueError,'full mesh'):
                        preflight.candidate_connections(peers,candidate,4)
                peers[-1].adjacent=['external']
                with self.assertRaisesRegex(ValueError,'outside the isolated fleet'):
                    preflight.candidate_connections(peers,candidate,4)

    def test_candidate_metadata_applies_the_role_release_overlay(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as t:
            root=Path(t).resolve()
            for name in ('wire', 'economics', 'node', 'cli'):
                (root/name).write_text(name)
            genesis='01'*64
            descriptor=dict(genesis=genesis, prior_params_id='2'*64, prior_schedule_id='3'*64, activation_daa=41)
            role=root/'role.json'
            role.write_text(json.dumps(descriptor))
            def pin(path):
                return dict(path=str(path),sha256=preflight.sha256_file(path))
            profile=['devnet-1', str(root/'wire'), pin(root/'wire')['sha256'], str(root/'economics')]
            candidate=dict(workspace=str(root), sourceCommit='4'*40, nodeBinary=pin(root/'node'),
                           cliBinary=pin(root/'cli'), profile=profile, genesis=genesis, params='5'*64,
                           schedule='6'*64, roleReleaseV2=pin(role))
            native=dict(network=profile[0], manifestSha256=profile[2], genesis=genesis,
                        consensusParamsId=candidate['params'], consensusScheduleId=candidate['schedule'],
                        build=dict(sourceCommit=candidate['sourceCommit'],privateIntegrationConfig=True),
                        commonRoleReleaseV2=dict(descriptor=descriptor,inputSha256=pin(role)['sha256']))
            def output(argv, **_):
                if 'rev-parse' in argv or '--version' in argv:
                    return candidate['sourceCommit']
                self.assertEqual(argv,[root/'node','--print-paid-devnet-genesis',*profile,
                                       '--common-role-release-v2',str(role),pin(role)['sha256']])
                return json.dumps(native)
            with patch.object(preflight.subprocess,'check_output',side_effect=output), patch.object(preflight.subprocess,'run'):
                self.assertEqual(preflight.inspect_candidate(candidate)['genesis'],genesis)
                native.pop('commonRoleReleaseV2')
                with self.assertRaisesRegex(ValueError,'native metadata differs'):
                    preflight.inspect_candidate(candidate)

    def test_configured_nodes_preserve_pinned_generation_on_restart(self):
        for count in (4, 8):
            with self.subTest(count=count), tempfile.TemporaryDirectory() as t:
                root = Path(t).resolve()
                nodes = self.nodes(root, count)
                rules = dict(genesis='01'*64, prior_params='4'*64, prior_schedule='5'*64,
                             activation_daa=141, max_shift=15,
                             blue_after_result=[[321,385,409,433,457,474], [161,225,249,273,297,491],
                                                [573,637,661,685,709,733]],
                             daa_after_start=[[180,187],[188,196],[312,344]])
                descriptor = root/'rules.json'
                descriptor.write_text(json.dumps(rules))
                pin = dict(path=str(descriptor), sha256=preflight.sha256_file(descriptor))
                profile = ['devnet-1', str(root/'base'), '4'*64, str(root/'economics')]
                for row in nodes:
                    row['argv'][:0] = ['--paid-devnet-node', *profile, '--tb1-generation-rules', str(descriptor), pin['sha256']]
                topology = dict(node=nodes, profile=profile, tb1Generation=pin)
                candidate = dict(profile=profile, genesis=rules['genesis'], tb1Generation=pin)
                path = root/'local-nodes.json'
                path.write_text(json.dumps(topology))
                self.assertEqual(preflight.configured_nodes(root, candidate), nodes)
                with self.assertRaisesRegex(ValueError, 'generation pins differ'):
                    preflight.configured_nodes(root, dict(candidate, tb1Generation=None))
                nodes[-1]['argv'][7] = '0'*64
                path.write_text(json.dumps(topology))
                with self.assertRaisesRegex(ValueError, 'node argv'):
                    preflight.configured_nodes(root, candidate)

    def test_configured_nodes_requires_one_identical_role_release_pin(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t).resolve()
            nodes=self.nodes(root,4)
            genesis='01'*64
            descriptor=root/'role-v2.json'
            descriptor.write_text(json.dumps(dict(genesis=genesis, prior_params_id='2'*64,
                                                  prior_schedule_id='3'*64, activation_daa=41)))
            pin=dict(path=str(descriptor),sha256=preflight.sha256_file(descriptor))
            profile=['devnet-1', str(root/'base'), '4'*64, str(root/'economics')]
            for row in nodes:
                row['argv'][:0]=['--paid-devnet-node', *profile, '--common-role-release-v2', pin['path'], pin['sha256']]
            path=root/'local-nodes.json'
            topology=dict(node=nodes,profile=profile,roleReleaseV2=pin)
            candidate=dict(profile=profile,genesis=genesis,roleReleaseV2=pin)
            path.write_text(json.dumps(topology))
            self.assertEqual(preflight.configured_nodes(root,candidate),nodes)
            with self.assertRaisesRegex(ValueError,'topology ROLE release pins differ'):
                preflight.configured_nodes(root,dict(candidate,roleReleaseV2=None))
            for replacement in ('0'*64,None):
                with self.subTest(replacement=replacement):
                    top=json.loads(json.dumps(topology))
                    argv=top['node'][-1]['argv']
                    argv[5:8]=[] if replacement is None else [*argv[5:7], replacement]
                    path.write_text(json.dumps(top))
                    with self.assertRaisesRegex(ValueError,'node argv omits or changes'):
                        preflight.configured_nodes(root,candidate)

    def test_archive_paths_and_database_observation_cover_four_and_eight_nodes(self):
        for count,pairs in ((4,2),(8,1)):
            with self.subTest(count=count),tempfile.TemporaryDirectory() as t:
                root=Path(t);nodes=self.nodes(root,count,pairs)
                (root/'local-nodes.json').write_text(json.dumps(dict(node=nodes)))
                self.assertEqual(preflight.configured_nodes(root),nodes)
                jobs=[dict(reservedBytes=5),dict(reservedBytes=7)]
                budget=preflight.managed_archive_budget(nodes,'01'*64,jobs)
                self.assertEqual(len(budget),16)
                self.assertEqual(sum(budget.values()),112)
                measured=preflight.database_usage(nodes)
                self.assertEqual(len(measured),count)
                self.assertEqual(measured[-1]['logicalBytes'],count)
                file=preflight.node_path(nodes[-1],'palw-tb1-custody-dir')/'managed-court-archives-v1.json'
                bad=json.loads(file.read_text())
                if count==4:
                    incomplete=dict(bad,pairs=bad['pairs'][:1])
                    file.write_text(json.dumps(incomplete))
                    with self.assertRaisesRegex(ValueError,'scope is too small'):
                        preflight.managed_archive_budget(nodes,'01'*64,jobs)
                    file.write_text(json.dumps(bad))
                bad['pairs'][0]['directory']=str(next(iter(budget)))
                file.write_text(json.dumps(bad))
                with self.assertRaisesRegex(ValueError,'alias or overlap'):
                    preflight.managed_archive_budget(nodes,'01'*64,jobs)
                file.unlink()
                with self.assertRaises(FileNotFoundError):
                    preflight.managed_archive_budget(nodes,'01'*64,jobs)

    def test_aliasing_database_custody_and_nested_backups_are_refused(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t);nodes=self.nodes(root,8)
            nodes[-1]['argv'][0]=nodes[0]['argv'][0]
            (root/'local-nodes.json').write_text(json.dumps(dict(node=nodes)))
            with self.assertRaisesRegex(ValueError,'node database paths alias'):
                preflight.configured_nodes(root)
            with self.assertRaisesRegex(ValueError,'Court paths alias or overlap'):
                preflight.distinct_paths([root/'archive',root/'archive/backup'],'Court')

    def test_eighth_candidate_storage_must_fit_the_same_physical_floor(self):
        from collections import namedtuple
        from unittest.mock import patch
        usage=namedtuple('usage','total used free')
        with tempfile.TemporaryDirectory() as t:
            root=Path(t);nodes=self.nodes(root,8)
            artifact=root/'model';artifact.write_bytes(b'model')
            (root/'two-fresh-job-inputs.json').write_text(json.dumps(dict(genesis='01'*64,artifact=str(artifact),
                sha256=preflight.sha256_file(artifact))))
            (root/'smol-devnet-candidate.json').write_text(json.dumps(dict(classId='class',inventoryRoot='inventory')))
            acq=root/'model-acquisition-preparation';acq.mkdir()
            (acq/'policy.json').write_text(json.dumps(dict(whole_container=True,max_file_bytes=5,cache_dir=str(root/'cache'))))
            (root/'functional-clock-settings.json').write_text(json.dumps(dict(freeFloorBytes=preflight.FLOOR)))
            inputs=dict(jobs=[dict(reservedBytes=5),dict(reservedBytes=7)])
            need=preflight.FLOOR+112+10+12
            with patch.object(preflight.shutil,'disk_usage',return_value=usage(need,0,need)):
                report=preflight.disk_report(root,inputs,nodes)
                self.assertEqual(len(report['candidateDatabases']),8)
                self.assertEqual(sum(row['projectedBytes'] for row in report['volumes'].values()),134)
                self.assertEqual(report['panelProviderArchive']['projectedBytes'],12)
            (acq/'policy.json').unlink()
            fixed_need=preflight.FLOOR+112+12
            with patch.object(preflight.shutil,'disk_usage',return_value=usage(fixed_need,0,fixed_need)):
                report=preflight.disk_report(root,inputs,nodes)
                self.assertEqual(sum(row['projectedBytes'] for row in report['volumes'].values()),124)
                self.assertEqual(report['panelProviderArchive']['projectedBytes'],12)
            (acq/'policy.json').write_text(json.dumps(dict(whole_container=True,max_file_bytes=5,cache_dir=str(root/'cache'))))
            with patch.object(preflight.shutil,'disk_usage',return_value=usage(need,1,need-1)):
                with self.assertRaisesRegex(ValueError,'insufficient model/Court/retention space'):
                    preflight.disk_report(root,inputs,nodes)

    def holder_fixture(self, root, count):
        import hashlib
        nodes=self.nodes(root,count)
        candidate=dict(genesis='01'*64,params='params',schedule='schedule')
        if count==8:
            plan=dict(genesis=candidate['genesis'],manifestSha256='manifest',consensusParams='params',
                      consensusSchedule='schedule',feeLimits=dict(successorPerFeeRoot=1))
            path=root/'unsigned-next-stage-authorization-plan.json'
            path.write_text(json.dumps(plan))
            candidate.update(profile=['devnet','file','manifest'],approvedPlanSha256=hashlib.sha256(path.read_bytes()).hexdigest())
        pins={};sources={};scopes=[]
        for index,node in enumerate(nodes):
            custody=preflight.node_path(node,'palw-tb1-custody-dir')
            points=[dict(transactionId=f'{8000+index:0128x}',index=i) for i in range(26 if count==8 else 1)]
            duty=dict(genesis=candidate['genesis'],profile=candidate['genesis'],consensus_params='params',consensus_schedule='schedule',
                owner=f'{100+index*2:0128x}',worker=f'{101+index*2:0128x}',channels=[f'{1000+index*3+j:0128x}' for j in range(3)],
                maximum_bindings=1,maximum_successor_generations=1,not_before_daa=1,expires_daa=2,drain_until_daa=3)
            payer=dict(genesis=candidate['genesis'],authorized_sources=points,maximum_actions=len(points),not_before_daa=1,expires_daa=2,drain_until_daa=3,
                maximum_fee_per_action_sompi=1,maximum_total_fees_sompi=2,maximum_reserved_input_sompi=10,
                service_income=None,confirmed_change=None)
            scope=dict(bond=dict(transactionId=f'{9000+index:0128x}',index=0),input_sompi=10,duty=duty,payer=payer)
            path=custody/'pending-successor-scope-v1.json';path.write_text(json.dumps(scope))
            pins[str(index+1)]={'MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B':hashlib.blake2b(path.read_bytes()).hexdigest()}
            for i,point in enumerate(points):
                sources[(point['transactionId'],i)]=dict(label=f'holder2.node{index+1}.action{i}',amountSompi=10)
            for name in ['resident-duty-owner-87.seed','ready-fee.seed','common-87-keys/common-signing-87.seed',
                         *('common-87-keys/common-channel-'+p+'-87.seed' for p in ('EXEC','PANEL','ROLE'))]:
                file=custody/name;file.parent.mkdir(exist_ok=True);file.write_bytes(b'0'*32)
            scopes.append(scope)
        endpoints={channel:f'127.0.0.1:{50000+i}' for i,scope in enumerate(scopes) for channel in scope['duty']['channels']}
        for index,node in enumerate(nodes):
            (preflight.node_path(node,'palw-tb1-custody-dir')/'successor-peers.json').write_text(json.dumps(
                dict(listen=f'127.0.0.1:{50000+index}',endpoints=endpoints)))
        pinfile=root/'holder-worker-preparation/successor/deferred-node-environment.json'
        pinfile.parent.mkdir(parents=True);pinfile.write_text(json.dumps(pins))
        return nodes,candidate,sources,pinfile

    def test_fresh_successor_expires_at_selected_or_candidate_daa_even_during_drain(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            nodes,candidate,sources,_=self.holder_fixture(root,8)
            grants=preflight.holder_scopes(root,candidate,sources,nodes)
            jobs=dict(jobs=[dict(selector='a'*128),dict(selector=dict(successor_of_initial_duty='a'*128))])
            fleet=dict(nodes=[dict(virtualDaa=1) for _ in nodes])
            pin=dict(checkpoint=dict(daa=1),nodes=[dict(virtualDaa=1) for _ in range(4)])
            check=lambda:preflight.fresh_successor_at_cut(jobs,grants,fleet,pin)
            self.assertEqual(check()['earliestExpiryDaa'],2)
            for row,key,index in [(pin['checkpoint'],'daa',1),(pin['nodes'][-1],'virtualDaa',1),
                                  (fleet['nodes'][-1],'virtualDaa',8)]:
                with self.subTest(key=key,index=index):
                    row[key]=2
                    with self.assertRaisesRegex(ValueError,f'candidate {index} fresh successor authority expired'):
                        check()
                    row[key]=1

    def test_future_successor_and_existing_duty_keep_original_authority(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            nodes,candidate,sources,_=self.holder_fixture(root,4)
            grants=preflight.holder_scopes(root,candidate,sources,nodes)
            jobs=dict(jobs=[dict(selector='a'*128),dict(selector=dict(successor_of_initial_duty='a'*128))])
            fleet=dict(nodes=[dict(virtualDaa=0) for _ in nodes])
            pin=dict(checkpoint=dict(daa=0),nodes=fleet['nodes'])
            self.assertEqual(preflight.fresh_successor_at_cut(jobs,grants,fleet,pin)['selectedMaxDaa'],0)
            jobs['jobs'][1]['selector']='b'*128
            pin['checkpoint']['daa']=2
            self.assertIsNone(preflight.fresh_successor_at_cut(jobs,grants,fleet,pin))

    def test_all_candidate_scopes_keys_and_routes_are_required(self):
        for count in (4,8):
            with self.subTest(count=count),tempfile.TemporaryDirectory() as t:
                root=Path(t);nodes,candidate,sources,pinfile=self.holder_fixture(root,count)
                result=preflight.holder_scopes(root,candidate,sources,nodes)
                self.assertEqual(result['candidates'],count)
                self.assertEqual(result['holderInputs'],208 if count==8 else count)
                last=preflight.node_path(nodes[-1],'palw-tb1-custody-dir')
                missing=last/'common-87-keys/common-channel-ROLE-87.seed';missing.unlink()
                with self.assertRaisesRegex(ValueError,'key material is incomplete'):
                    preflight.holder_scopes(root,candidate,sources,nodes)
                missing.write_bytes(b'0'*32)
                routefile=preflight.node_path(nodes[0],'palw-tb1-custody-dir')/'successor-peers.json'
                route=json.loads(routefile.read_text());route['endpoints'].pop(f'{1000+(count-1)*3:0128x}')
                routefile.write_text(json.dumps(route))
                with self.assertRaisesRegex(ValueError,'every selectable peer channel'):
                    preflight.holder_scopes(root,candidate,sources,nodes)
                pins=json.loads(pinfile.read_text());pins.pop(str(count));pinfile.write_text(json.dumps(pins))
                with self.assertRaisesRegex(ValueError,'every configured candidate'):
                    preflight.holder_scopes(root,candidate,sources,nodes)


def native_ordinary_boundary():
    """Rust's normal serializer feeds its real report to this cross-language boundary."""
    envelope=json.load(sys.stdin)
    capacity=envelope['capacity']
    check=preflight.ordinary_capacity(capacity,envelope['checkpoint'],2)
    if not check['conditional'] or check['fullSeriesAdmissionProven'] or check['reservationsCreated']!=0:
        raise ValueError('native conditional observation was promoted to an actual reservation')
    # Change the selected commitment only on the consumer side; the same serialized
    # native quote must not authorize another branch.
    altered=dict(envelope['checkpoint'],parentStateRoot='stale')
    try:
        preflight.ordinary_capacity(capacity,altered,2)
    except ValueError:
        return
    raise ValueError('ordinary quote accepted a different selected root')


if __name__=='__main__':
    if sys.argv[1:]==['--native-ordinary-boundary']:
        native_ordinary_boundary()
    else:
        unittest.main()
