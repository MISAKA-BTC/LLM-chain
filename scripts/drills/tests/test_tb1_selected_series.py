"""Synthetic selected-branch and worker journal checks, no live session."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_selected_series as series
from paid_autonomous_four import job_directory, job_selector


def h(n):
    return f'{n:0128x}'


def receipt(i):
    return dict(final=dict(genesis=h(1), claim=h(i+10), reservation=h(i+20), close=h(i+30),
                           finalBlock=h(i+40), attempt=f'{i:064x}', slot=i-1,
                           cohort=dict(generation=i, assignment=h(i+50), authority=h(i+60),
                                       predecessor=h(i+59) if i > 1 else None),
                           winner=dict(accepted=h(2), model=h(3), registration=h(i+70))))


def history(n):
    report = receipt(n)
    report['final']['cohort']['ancestry'] = [
        dict(generation=i, assignment=h(i+50), authority=h(i+60), predecessor=h(i+59),
             parentAssignment=h(i+49), block=h(i+500))
        for i in range(n, max(1, n-64), -1)]
    return report


class SelectedSeries(unittest.TestCase):
    def test_eligible_selector_and_directory(self):
        raw = dict(eligible_after=h(61), accepted=h(2), max_hops=6)
        selector = f'eligible-after:{h(61)}:{h(2)}:6'
        self.assertEqual(job_selector(raw), selector)
        self.assertEqual(job_selector(selector), selector)
        self.assertEqual(job_directory(selector), f'eligible-after-{h(61)}-6')
        for bad in (dict(raw, eligible_after=h(0)), dict(raw, accepted='old'), dict(raw, extra=True),
                    *[dict(raw, max_hops=n) for n in (0, 65, True, 2.0, '2')],
                    *[selector[:-1]+s for s in ('', '0', '01', '+1', '65', '1:2', '2\n')]):
            with self.subTest(selector=bad), self.assertRaises(ValueError):
                job_selector(bad)

    def test_eligible_after_requires_selected_same_origin_and_decision(self):
        first, later = history(1), history(5)
        selector = f'eligible-after:{h(61)}:{h(2)}:4'
        self.assertEqual(series.ordered(first, later, selector=selector), [h(i) for i in (505,504,503,502)])
        for bad in (None, 'successor-of:' + h(61), selector[:-1]+'3', selector.replace(h(61), h(60)),
                    selector.replace(h(2), h(9))):
            with self.subTest(selector=bad), self.assertRaises(ValueError):
                series.ordered(first, later, selector=bad)
        for field in ('accepted', 'model'):
            changed = deepcopy(later)
            changed['final']['winner'][field] = h(99)
            with self.assertRaises(ValueError):
                series.ordered(first, changed, selector=selector)
        self.assertEqual(len(series.ordered(first, history(65), selector=selector[:-1]+'64')), 64)
        with self.assertRaises(ValueError):
            series.ordered(first, history(66), selector=selector[:-1]+'64')

    def test_disconnected_reordered_or_reused_handover_is_not_a_successor(self):
        first, later = history(2), history(5)
        selector = f'eligible-after:{h(62)}:{h(2)}:6'
        self.assertEqual(series.ordered(first, later, selector=selector), [h(505), h(504), h(503)])
        edges = later['final']['cohort']['ancestry']
        for wrong in (None, edges[1:], edges[:-1], edges[::-1], edges + [edges[-1]],
                      [*edges[:-1], dict(edges[-1], block=h(999))],
                      *[[edges[0], dict(edges[1], **change), *edges[2:]] for change in (
                          dict(block=h(505)), dict(block=h(0)), dict(assignment=h(12)), dict(authority=h(99)),
                          dict(parentAssignment=h(55)), dict(predecessor=h(60)), dict(generation=True),
                          dict(generation=3), dict(extra=1))]):
            changed = deepcopy(later)
            changed['final']['cohort']['ancestry'] = wrong
            with self.subTest(edges=wrong), self.assertRaises(ValueError):
                series.ordered(first, changed, selector=selector)

    def test_distinct_selected_successor_only(self):
        first, second = receipt(1), receipt(2)
        series.ordered(first, second)
        for key in ('claim', 'reservation', 'close', 'finalBlock', 'attempt', 'cohort', 'winner'):
            changed = deepcopy(second)
            changed['final'][key] = first['final'][key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                series.ordered(first, changed)
        for key, value in [('predecessor', h(4)), ('generation', 3), ('assignment', h(51))]:
            changed = deepcopy(second)
            changed['final']['cohort'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                series.ordered(first, changed)

    def test_wait_for_selected_g14_and_bind_native_receipt(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            miner, panel, other = (root/name for name in ('miner','panel','other'))
            for d in (miner, panel, other):
                d.mkdir()
            binding = root/'binding'
            binding.write_text(json.dumps(dict(genesis=h(1), assignment=h(52), authority=h(62), predecessor=h(61))))
            row = dict(slot=1, decision=h(2), panels=[str(panel), str(other)], miner=str(miner),
                       binding=str(binding), journal=str(root/'journal'), predecessor=h(61))
            def find():
                return series.worker_pair(row, h(1))
            self.assertIsNone(find())

            def write(path, **header):
                path.write_text(json.dumps(dict(header, attempt='a'*64))+'\n{}\n'+json.dumps(dict(claim=h(12)))+'\n')

            write(miner/f'original-{h(12)}.jsonl', slot=1)
            self.assertIsNone(find())
            replay = panel/f'g14-{h(9)}.jsonl'
            write(replay, claim=h(12), duty=h(9))
            with self.assertRaisesRegex(ValueError, 'authority'):
                find()
            (root/'journal').touch()
            evidence = find()
            final = receipt(2)['final']
            bound = series.bind_receipt(evidence, final)
            self.assertEqual((bound['registration'], bound['reservation']), (h(72), h(22)))
            for changed in (dict(final, slot=2), dict(final, genesis=h(2)), dict(final, cohort=receipt(1)['final']['cohort']),
                            dict(final, winner=dict(final['winner'], accepted=h(1)))):
                with self.assertRaises(ValueError):
                    series.bind_receipt(evidence, changed)
            write(other/replay.name, claim=h(12), duty=h(9))
            with self.assertRaisesRegex(ValueError, 'ambiguous'):
                find()
            (other/replay.name).unlink()
            with self.assertRaisesRegex(ValueError, 'predecessor'):
                series.worker_pair(dict(row, predecessor=h(99)), h(1))
            row['selector'] = f'eligible-after:{h(61)}:{h(2)}:6'
            with self.assertRaises(ValueError):
                find()
            pinned = dict(genesis=h(1), assignment=h(52), authority=h(62), predecessor=h(61),
                          accepted=h(2), max_hops=6)
            binding.write_text(json.dumps(pinned))
            self.assertEqual(find(), evidence)
            for change in (dict(predecessor=h(12)), dict(accepted=h(3)), dict(max_hops=5),
                           dict(max_hops=6.0), dict(other=True)):
                binding.write_text(json.dumps(dict(pinned, **change)))
                with self.subTest(change=change), self.assertRaises(ValueError):
                    find()


def direct_history(binding):
    """Synthetic independent rounds, real observer schema. No node or worker authority."""
    import devnet_genesis_service as direct
    peers = [str(i) for i in range(8)]
    head = dict(assignment=h(1),configuration=h(51),parent=h(1000),child=h(1001),root=h(501),
                paymentAuthority=h(55),reservations=h(56),startTransaction=h(57),mode='direct',
                startConsumed=True,legacyRecoveryUsed=False,registrations=[h(i) for i in range(81,85)])
    start = dict(binding,peers={peer:dict(head) for peer in peers})
    scope = dict(binding,params='1'*64,schedule='2'*64,lease=h(90),profile=h(91),model=h(92),decision=h(93),
                 slots=2,initialEnd=7,otherDecisions={},continuationSha256=None,baseline=head['child'],residentSha256='f'*64,peers=peers)
    resident = dict(binding,resident=dict(kind='resident-ready',planSha256='f'*64,assignment=h(1),lease=h(90),
                    template=h(94),order=dict(template=h(94),stopAfterPair=True,genesis=binding['genesis']),
                    firstSequence=5,endSequenceExclusive=7,leaseEndSequenceExclusive=7,initialSourceAnchor=head['parent']))
    lease = dict(id=h(90),profile=h(91),originMs='1000000',cycleMs='600000',leaseVersion=3,sourceAnchor=head['parent'],
                 roleEpoch='1',roleAssignment=h(1),firstSequence='5',endSequenceExclusive='7',
                 acceptedBlock=h(1002),acceptedDaa='2')
    def point(n):
        return dict(block=h(1000+n),blue=str(10*n),daa=str(n))
    def header(n):
        return dict(block=h(1000+n),parent=h(999+n),blue=10*n,daa=n,palwCommitment=h(500+n))
    body = dict(blocks=[h(1000+i) for i in range(20)],tip=header(19),points=[header(i) for i in range(1,20)],
                cycles=[],claims={},activation=h(95),nativePostStateRoot=h(96))
    for i in range(2):
        n = 3+8*i
        tag = lambda x:h(200+100*i+x)
        seq = str(5+i)
        phase = dict(kind='exec-bound',close=h(1002+n),reservation=tag(1),slot='0')
        offer = dict(id=tag(2),version=2,minimalReview=True,lease=h(90),sequence=seq,profile=h(91),job=h(77),
                     model=h(93),accepted=point(n+1),acceptedClockMs=str(3950000+i*600000),phase=phase,
                     rewardReservation=tag(3),reservedRewardSompi='55',originalFeePaid=tag(4),feePayer=tag(45))
        offer['class'] = h(92)
        cert = dict(purposeIndex=0,accepted=point(n+3),close=phase['close'],round=tag(5),freeze=tag(6))
        panel = dict(purposeIndex=1,accepted=point(n+5),round=tag(7),freeze=tag(8))
        ready = dict(id=tag(9),accepted=dict(point(n),clockMs=str(3300000+i*600000)),
                     rounds=[dict(round=tag(5)),dict(round=tag(7))])
        execution = dict(accepted=point(n+2),round=tag(5),freeze=tag(6),ready=tag(9),
                         slots=[dict(offer=tag(2),slot='0',claim=tag(10))])
        body['cycles'].append(dict(lease=lease,sequence=seq,cycleStartMs=str(4000000+i*600000),
                                  intakeCutMs=str(3970000+i*600000),offersComplete=True,offers=[offer],
                                  preparation=dict(version=3),queue=dict(offers=[tag(2)]),ready=ready,
                                  exec=execution,certificates=[cert,panel],directStartBlock=head['parent']))
        reviews = []
        for k,role in enumerate(('G14','GateC')):
            random = dict(candidateSet=tag(11),role=role,accepted=point(n+5),
                          certificate=point(n+5)['block'] if k==0 else tag(36),commitment=tag(8+k),round=tag(7+k))
            reviews.append(dict(role=role,randomness=random,acceptedReplayRowPresent=True,
                                allocation=dict(id=tag(12+k),randomness=random,candidateSet=tag(11),selectedCandidate=tag(40+k)),
                                selectedReviewer=dict(operator=tag(14+k),panel=tag(40+k),controlGroup=tag(42+k))))
        original = dict(executionAnchor=phase['close'],work=tag(16),block=point(n+4)['block'],execSlot='0',
                        reservation=tag(1),minerOperator=tag(17),model=h(92),ccu='11',jobMaximumCcu='128',
                        fourRoots=[tag(60+k) for k in range(4)])
        approval = dict(work=tag(16),accepted=point(n+6),allocations=[tag(12),tag(13)],id=tag(18),
                        approvalIds=[tag(19),tag(20)],operators=[tag(17),tag(14),tag(15)],ccu='11')
        body['claims'][tag(10)] = dict(claim=tag(10),lease=lease,offer=offer,candidateSet=dict(id=tag(11)),
                original=original,reviews=reviews,dualApproval=approval,ownerWorkAdmissionPending=False,
                failedReview=None,workFaultId=None,publicWindow=None,
                nativeFinal=dict(id=tag(21),block=point(n+7)['block'],claim=tag(10),work=tag(16)))
    observers = {p:dict(importEpoch=1,selectedSha256=direct.native_digest(body)) for p in peers}
    return start,resident,dict(binding,scope=scope,selected=body,observers=observers)


class DirectSeries(unittest.TestCase):
    def setUp(self):
        import devnet_genesis_service as direct
        self.d = direct
        self.start,self.resident,self.history = direct_history(dict(genesis=h(5),ledgerSha256='1'*64,launchSha256='2'*64))

    def read(self):
        scope = self.history['scope']
        return self.d.native_series(self.history,self.start,self.resident,scope,scope['peers'],2)

    def test_same_term_requires_selected_intake_after_final(self):
        a,b = self.read()
        self.assertEqual(a['assignment'],b['assignment'])
        self.assertEqual(b['previousFinal'],a['finalBlock'])
        for field in ('job','claim','execFreeze','panelFreeze','execRelease','panelRelease','execRound','panelRound',
                      'sequence','reservation','work','jobBlock','finalBlock'):
            with self.subTest(field=field),self.assertRaises(ValueError):
                self.d.direct_order([a,dict(b,**{field:a[field]})],self.history['selected']['blocks'],a['assignment'])
        with self.assertRaises(ValueError):
            self.d.direct_order([a,dict(b,jobBlock=a['finalBlock'])],self.history['selected']['blocks'],a['assignment'])

    def test_paid_job_cannot_be_selected_on_the_first_final_committing_child(self):
        a,b = self.read()
        blocks = self.history['selected']['blocks']
        with self.assertRaises(ValueError):
            self.d.direct_order([a,dict(b,jobBlock=a['committingChild'])],blocks,a['assignment'])
        with self.assertRaises(ValueError):
            self.d.direct_order([dict(a,committingChild=b['jobBlock']),b],blocks,a['assignment'])

    def test_only_explicit_continuation_may_leave_the_initial_pair_open(self):
        self.resident['resident']['order']['stopAfterPair']=False
        with self.assertRaises(ValueError):
            self.read()
        self.resident['resident']['endSequenceExclusive'] = 16
        self.history['scope'].update(slots=11,continuationSha256='f'*64)
        self.assertEqual(len(self.read()),2)
        self.resident['resident']['order']['stopAfterPair']=True
        with self.assertRaises(ValueError):
            self.read()

    def test_other_authorized_paid_models_do_not_supply_or_obstruct_the_pair(self):
        scope = self.history['scope']
        scope['otherDecisions'] = {h(99):h(98)}
        body = self.history['selected']
        scope.update(slots=3,initialEnd=8)
        self.resident['resident'].update(endSequenceExclusive=8,leaseEndSequenceExclusive=8)
        cycle = body['cycles'][1]
        cycle['lease']['endSequenceExclusive']='8'
        other = deepcopy(cycle)
        other['offers'][0].update(id=h(87),model=h(98),**{'class':h(99)})
        other['exec']['slots']=[dict(slot='0',offer=h(87),claim=h(88))]
        body['cycles'].insert(1,other)
        cycle.update(sequence='7',cycleStartMs='5200000',intakeCutMs='5170000')
        cycle['offers'][0].update(sequence='7',acceptedClockMs='5150000')
        for row in self.history['observers'].values():
            row.update(selectedSha256=self.d.native_digest(body))
        self.assertEqual(self.read()[1]['claim'],h(310))
        scope['otherDecisions'].clear()
        with self.assertRaises(ValueError):
            self.read()

    def test_start_maps_labels_to_distinct_live_identities(self):
        labels = self.history['scope']['peers']
        mapping = {p:'node-'+p for p in labels}
        ids = list(mapping.values())
        self.history['observers'] = {mapping[p]:row for p,row in self.history['observers'].items()}
        def replay():
            return self.d.native_series(self.history,self.start,self.resident,self.history['scope'],ids[::-1],2)
        for wrong in (None,dict(mapping,extra='unexpected'),dict(mapping,**{'2':ids[3]}),
                      dict(mapping,**{'0':'foreign'}),{p:mapping[p] for p in labels[1:]}):
            self.start['peerIds'] = wrong
            with self.assertRaises(ValueError):
                replay()
        del self.start['peerIds']
        with self.assertRaises(ValueError):
            replay()
        self.start['peerIds'] = mapping
        self.assertEqual(set(replay()[0]['peers']),set(ids))
        self.d.bound_observers(self.start,ids,labels,live=True)
        with self.assertRaises(ValueError):
            self.d.bound_observers(self.start,ids[::-1],labels,live=True)

    def test_all_selected_observers_required(self):
        del self.history['observers']['7']
        with self.assertRaises(ValueError):
            self.read()

    def test_fork_differing_approval_missing_final_and_early_job_are_rejected(self):
        original = self.history
        for change in (lambda d:d['claims'][h(310)]['reviews'][0].update(acceptedReplayRowPresent=False),
                       lambda d:d['claims'][h(310)].update(nativeFinal=None),
                       lambda d:d['cycles'][1]['lease'].update(roleEpoch='2'),
                       lambda d:d['cycles'][1]['offers'][0].update(accepted=dict(block=h(1009),blue='90',daa='9')),
                       lambda d:d['blocks'].pop(7)):
            self.history=deepcopy(original)
            change(self.history['selected'])
            for row in self.history['observers'].values():
                row.update(selectedSha256=self.d.native_digest(self.history['selected']))
            with self.assertRaises(ValueError):
                self.read()

    def test_second_intake_is_independent_of_later_original_fee_and_final(self):
        first,second = self.read()
        body = self.history['selected']
        expected = self.d.second_intake(self.history,first)
        cycle = body['cycles'][1]
        offer = cycle['offers'][0]
        offer.update(phase=dict(kind='queued'),originalFeePaid=None)
        cycle.update(exec=None,certificates=[])
        del body['claims'][second['claim']]
        for record in self.history['observers'].values():
            record.update(selectedSha256=self.d.native_digest(body))
        scope = self.history['scope']
        self.assertEqual(self.d.native_series(self.history,self.start,self.resident,scope,scope['peers'],1),[first])
        self.assertEqual(self.d.second_intake(self.history,first),expected)
        self.assertEqual(expected['job'],second['job'])
        for key,bad in [('rewardReservation',first['reservation']),('feePayer',h(0)),
                        ('accepted',dict(offer['accepted'],block=first['committingChild']))]:
            old = offer[key]
            offer[key] = bad
            with self.assertRaises(ValueError):
                self.d.second_intake(self.history,first)
            offer[key] = old
        cycle['ready']['rounds'][1]['round'] = first['execRound']
        with self.assertRaises(ValueError):
            self.d.second_intake(self.history,first)

    def test_rpc_pair_is_published_then_rechecked_at_shutdown(self):
        from hashlib import sha256
        from tb1_paid_watch import FirstFinal
        from unittest.mock import patch
        child = self
        body = self.history['selected']
        scope = self.history['scope']
        class Peer:
            def __init__(self,name):
                self.name=name

            def call(self,method,args=None):
                if method=='getInfo':
                    return dict(isSynced=True,p2pId=self.name)
                if method=='getPalwNodeStatus':
                    return dict(importSessionAvailable=True,pruningImportStable=True,importSessionPhase='idle',
                                consensusParamsId=scope['params'],consensusScheduleId=scope['schedule'],
                                genesisHash=scope['genesis'],importSessionEpoch=1)
                if method=='getBlockDagInfo':
                    return dict(sink=body['tip']['block'])
                if method=='getVirtualChainFromBlock':
                    child.assertEqual(args['startHash'],body['blocks'][0])
                    return dict(addedChainBlockHashes=body['blocks'][1:],removedChainBlockHashes=[])
                if method=='getBlock':
                    n = int(args['hash'],16)-1000
                    return dict(block=dict(header=dict(hash=h(1000+n),daaScore=n,blueScore=10*n,
                                                       palwStateRoot=h(500+n),utxoCommitment=h(99)),
                                       verboseData=dict(hash=h(1000+n),selectedParentHash=h(999+n),isChainBlock=True)))
                child.assertEqual(method,'getPalwFenceSchedule')
                tip,subject,*sequence = args['key'].split('/')
                child.assertEqual(tip,body['tip']['block'])
                state = body['cycles'][int(sequence[0])-5] if sequence else body['claims'][subject]
                doc = dict(kind=args['view'],state=state,selectedBlock=tip,selectedBlue='190',selectedDaa='19',
                           found=True,readOnly=True,version=1,importEpoch='1',nativePostStateRoot=h(96),
                           nativeMinimalActivation=h(95),configuredMinimalActivation=h(95),genesis=scope['genesis'],
                           consensusParamsId=scope['params'],consensusScheduleId=scope['schedule'])
                return dict(available=True,found=True,nowDaa=19,viewJson=json.dumps(doc))

        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            (root/'direct').mkdir()
            ledger = root/'ledger.json'
            ledger.write_bytes(b'{}')
            for item in (self.start,self.resident,scope):
                item['ledgerSha256']=sha256(ledger.read_bytes()).hexdigest()
            self.start['peerIds'] = {p:'node-'+p for p in scope['peers']}
            ids = list(self.start['peerIds'].values())
            for name,item in ((self.d.START,self.start),(self.d.RESIDENT,self.resident)):
                (root/name).write_text(json.dumps(item))
            runtime = {k:v for k,v in scope.items() if k not in ('lease','initialEnd')}
            series._resident_pair([Peer(i) for i in ids],root,runtime,lambda:None,lambda:None)
            observer = FirstFinal.__new__(FirstFinal)
            observer.ledger,observer.digest = ledger,scope['launchSha256']
            observer.direct,observer.plan,observer.check_inputs = True,{},lambda:None
            observer.opening_digest = scope['ledgerSha256']
            observer.baseline,observer.live_peers = scope['baseline'],ids[::-1]
            observer.series = {k:v for k,v in scope.items() if k not in ('lease','initialEnd','launchSha256','ledgerSha256','baseline')}
            observer.observe_first()
            self.assertEqual(observer.live_claim,h(210))
            self.assertNotIn(h(310),json.loads((root/'first-paid-final/report.json').read_bytes())['selected']['claims'])
            observer.observe_intake()
            intake = root/self.d.INTAKE
            raw = intake.read_bytes()
            self.assertEqual(observer.intake_sha256,sha256(raw).hexdigest())
            self.assertNotIn(h(310),json.loads(raw)['selected']['claims'])
            with patch.object(series,'targets',return_value=observer.series):
                observer.check_pair()
                intake.write_bytes(b'{}')
                with self.assertRaises(ValueError):
                    observer.check_pair()
                intake.write_bytes(raw)
                self.assertEqual(observer.pair_sha256,sha256((root/'selected-pair.json').read_bytes()).hexdigest())
                (root/self.d.HISTORY).write_bytes(b'{}')
                with self.assertRaises(ValueError):
                    observer.check_pair()
