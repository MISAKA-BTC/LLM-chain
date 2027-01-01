"""Selected RPC, original accounting and GC2 history. No node is started."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import devnet_genesis_service as direct
import paid_direct_genesis as paid
import tb1_control_history as control
import tb1_selected_series as series
from test_tb1_selected_series import h, direct_history
from palw_fleet_pin import identity


class Chain:
    def __init__(self, name, scope, body):
        self.name, self.scope, self.body = name, scope, body
        self.path = [scope['genesis'],h(998),h(999),*body['blocks']]
        self.calls = []
        self.controls = {h(999):'registration',h(1000):'start',h(1002):'lease',
                         h(1005):'execFreeze',h(1006):'execCertificate',h(1008):'panelCertificate'}
        self.modified = {}

    def call(self, method, args=None):
        scope, body = self.scope, self.body
        if method == 'getInfo':
            return dict(isSynced=True,p2pId=self.name)
        if method == 'getPalwNodeStatus':
            return dict(importSessionAvailable=True,pruningImportStable=True,importSessionPhase='idle',
                        consensusParamsId=scope['params'],consensusScheduleId=scope['schedule'],
                        genesisHash=scope['genesis'],importSessionEpoch=1)
        if method == 'getBlockDagInfo':
            return dict(sink=self.path[-1])
        if method == 'getVirtualChainFromBlock':
            i = self.path.index(args['startHash'])
            return dict(addedChainBlockHashes=self.path[i+1:i+5],removedChainBlockHashes=[])
        if method == 'getBlock':
            block = args['hash']
            i = self.path.index(block)
            n = max(0,int(block,16)%1000) if i>=3 else 0
            extra_blue = 5 if block in (h(2007),h(2015)) else 0
            gc2 = dict(securityParent=self.path[i-1],contractId=h(800))
            txs = [h(57)] if block == h(1000) else [h(900+i)]
            if self.controls.get(block) == 'execFreeze':
                txs.append(h(810))
            return dict(block=dict(header=dict(version=3,hash=block,daaScore=n,blueScore=10*n+extra_blue,
                        timestamp=10000+i*scope['carriage']['intervalMs']+10,powAlgoId=11 if block in self.controls else 8,
                        gc2Extension=gc2,palwStateRoot=h(500+n),utxoCommitment=h(99)),
                        verboseData=dict(hash=block,selectedParentHash=self.path[i-1],isChainBlock=True,
                                         isHeaderOnly=False,transactionIds=[h(600+i),*txs])))
        assert method == 'getPalwFenceSchedule'
        tip,subject,*sequence = args['key'].split('/')
        if args['view'] == control.VIEW:
            self.calls.append(subject)
            i = self.path.index(subject)-1
            carrier = self.path[i]
            purpose = self.controls[carrier]
            original = self.call('getBlock',dict(hash=carrier))['block']
            child = self.call('getBlock',dict(hash=subject))['block']['header']
            header = original['header']
            first = 0 if i<=3 else 4 if i==5 else 6
            seat = (i-first)%4
            stamp = header['timestamp']
            state = dict(rulesId=scope['carriage']['rulesId'],carrier=carrier,parent=self.path[i-1],
                         accepting=subject,parentStateRoot=header['palwStateRoot'],daa=header['daaScore'],
                         blue=header['blueScore'],acceptingBlue=child['blueScore'],acceptingDaa=child['daaScore'],
                         acceptingClockMs=stamp+5,term=h(1),authority=h(51 if i<=3 else 71 if i==5 else 90),
                         reservation=h(56 if i<=5 else 72),
                         transactions=original['verboseData']['transactionIds'][1:],purpose=purpose,
                         original=h(3000+i),fees=h(4000+i),validationReceipt=h(5000+i),
                         slot=i,firstSlot=first,endSlot=5000,stampMs=stamp,operator=h(101+seat),
                         seat=seat,activeMask=15,deadlineDaa=80,deadlineMs=90000,
                         round=None if purpose in control.INITIAL else h(207 if purpose=='panelCertificate' else 205),
                         timeVotes=[dict(seat=k,timeMs=stamp+1) for k in range(3)],
                         spent=dict(feeSompi=20,computeMass=200,transientMass=300,signatures=14 if purpose=='claim' else 13,
                                    verification=14 if purpose=='claim' else 13,
                                    io=70100,transport=70000,retained=18543,storageMass=0))
            state.update(self.modified.get(carrier,{}))
            extra = dict(accepting=subject)
        else:
            state = body['cycles'][int(sequence[0])-5] if sequence else body['claims'][subject]
            n = int(tip,16)-1000
            extra = dict(selectedBlue=str(10*n),selectedDaa=str(n),nativePostStateRoot=h(77+n),
                         nativeMinimalActivation=h(95),configuredMinimalActivation=h(95),
                         consensusParamsId=scope['params'],consensusScheduleId=scope['schedule'])
        doc = dict(kind=args['view'],state=state,selectedBlock=tip,found=True,readOnly=True,version=1,
                   importEpoch='1',genesis=scope['genesis'],**extra)
        return dict(available=True,found=True,nowDaa=int(tip,16)-1000,viewJson=json.dumps(doc))


class ControlHistory(TestCase):
    def test_selected_absolute_slots_are_bound_to_job_and_round(self):
        origin = 10003
        cycle = dict(sequence='1',cycleStartMs=str(origin+600000),
                     offers=[dict(id=h(8),accepted=dict(block=h(7)))],
                     ready=dict(rounds=[dict(round=h(23)),dict(round=h(24))]))
        def receipt(s, elapsed, after, owner=None, added=None):
            return dict(state=dict(carrier=h(7),stampMs=origin+(after+1)*1000,round=h(23),
               purpose='job' if added else 'execShares',controlCalendar=dict(originMs=origin,turn=s,
                 elapsedMs=elapsed,nextTimestampMs=origin+(after+1)*1000,owner=owner,added=added,acceptingRound=None)))
        rows = [receipt(480,480000,488,added=dict(offer=h(8),cycleStartSlot=600,slots=[604,844])),
                receipt(600,603999,604),receipt(604,605000,608,h(8)),receipt(664,669000,672)]
        control.check_control_calendar(6,rows,[cycle])
        control.check_control_calendar(5,[dict(state={})],[])
        with self.assertRaises(ValueError):
            control.check_control_calendar(5,rows,[cycle])
        for i,change in [(0,dict(added=None)),(1,dict(elapsedMs=604000)),(2,dict(owner=h(9))),
                         (2,dict(turn=600)), (3,dict(turn=668)),(3,dict(originMs=origin+1))]:
            bad = deepcopy(rows)
            bad[i]['state']['controlCalendar'].update(change)
            with self.assertRaises(ValueError):
                control.check_control_calendar(6,bad,[cycle])
        for slots in ([484],[604,604],[604,668],[844,604],[608],[612,844]):
            bad = deepcopy(rows)
            bad[0]['state']['controlCalendar']['added']['slots']=slots
            with self.assertRaises(ValueError):
                control.check_control_calendar(6,bad,[cycle])

    def setUp(self):
        self.start,self.resident,self.history = direct_history(dict(genesis=h(5),ledgerSha256='1'*64,launchSha256='2'*64))
        self.scope = self.history['scope']
        self.body = self.history['selected']
        self.seats = [h(101+i) for i in range(4)]
        self.suffix = paid.carriage_wire(dict(version=1,originMs=10000,intervalMs=1000,slotLimit=5000,
            order=[0,1,2,3],faults=1,quorum=3,skewMs=10,signatureMs=50,propagationMs=100,verificationMs=50))
        wire = b'MSKPDW11'+bytes(paid.WIRE_SIZE-8)+self.suffix
        self.rule = control.contract(wire,sha256(wire).hexdigest(),h(800),0,self.seats)
        self.scope['carriage'] = self.rule
        self.resident['resident']['initialAuthority'] = h(71)
        for cycle in self.body['cycles']:
            cycle['lease'].update(coverageUntilMs='30000000',capacityReservation=h(72))
        self.peers = [Chain(p,self.scope,self.body) for p in self.scope['peers']]
        self.peer = self.peers[0]
        self.pin = identity(self.peer)
        self.reader = control.Reader(self.pin,self.rule)

    def capture(self):
        return self.reader.collect(self.peer,self.pin,self.peer.path[-1],self.peer.path,lambda:None,activations=(h(1000),h(1002)))

    def verify(self, trace):
        self.body['carriage'] = trace
        for record in self.history['observers'].values():
            record['selectedSha256'] = direct.native_digest(self.body)
        return direct.native_series(self.history,self.start,self.resident,self.scope,self.scope['peers'],2)

    def test_no_w11_by_launch_override(self):
        raw = b'MSKPDW10'+bytes(paid.WIRE_SIZE-8)
        self.assertIsNone(control.contract(raw,sha256(raw).hexdigest(),h(800),0,self.seats))
        with self.assertRaises(ValueError):
            control.contract(raw,'0'*64,h(800),0,self.seats)
        with self.assertRaises(ValueError):
            direct.native_series(self.history,self.start,self.resident,self.scope,self.scope['peers'],2)

    def test_eight_paged_reads_and_both_finals_share_a_native_grant(self):
        from palw_fleet_pin import selected
        def observe(peer):
            return series._resident_read(peer,self.scope,selected(peer,h(1019)),5,2,h(1000),
                            lambda:None,control.Reader(identity(peer),self.rule))
        rows = [observe(p) for p in self.peers]
        self.history.update(selected=rows[0][2],observers={key:r for key,r,_ in rows})
        self.assertEqual(len(rows[0][2]['carriage']['controls']),6)
        self.assertEqual(len(direct.native_series(self.history,self.start,self.resident,self.scope,self.scope['peers'],2)),2)
        self.peers[-1].modified[h(999)] = dict(fees=h(456))
        self.history['observers']['7'] = observe(self.peers[-1])[1]
        with self.assertRaisesRegex(ValueError,'inconsistent observer'):
            direct.native_series(self.history,self.start,self.resident,self.scope,self.scope['peers'],2)

    def test_pair_observer_persists_and_reopens_both_eight_peer_reads(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/'direct').mkdir()
            for name,value in ((direct.START,self.start),(direct.RESIDENT,self.resident)):
                (root/name).write_text(json.dumps(value))
            runtime = {k:v for k,v in self.scope.items() if k not in ('lease','initialEnd')}
            series._resident_pair(self.peers,root,runtime.copy(),lambda:None,lambda:None)
            def read(name, limit=4<<20, *, expected=None):
                data = (root/name).read_bytes()
                self.assertLessEqual(len(data),limit)
                if expected:
                    self.assertEqual(sha256(data).hexdigest(),expected)
                return json.loads(data)
            first, pair = read('first-selected.json'), read('selected-pair.json')
            self.assertEqual(len(direct.checked_snapshots(read,runtime,self.scope['peers'],first,pair)),2)
            self.assertEqual([len(p.calls) for p in self.peers],[6]*8)
            for name in ('first-paid-final/report.json',direct.HISTORY):
                report = read(name)
                self.assertEqual(len(report['selected']['carriage']['controls']),6)
                self.assertEqual(len(report['observers']),8)
                self.assertNotIn('signingAuthorized',report)

    def test_w12_and_paid_w13_publish_each_milestone_before_the_next_becomes_available(self):
        from tb1_short_plan import _publish
        for i,n in enumerate((7,15)):
            claim = self.body['claims'][h(210+100*i)]
            offer = claim['offer']
            claim['originalPayment'] = dict(claim=claim['claim'],offer=offer['id'],transaction=offer['originalFeePaid'],
                transactionHash=h(850+i),source=dict(block=h(1000+n),blue=str(10*n),daa=str(n)),
                accepted=dict(block=h(2000+n),blue=str(10*n+5),daa=str(n)),acceptedClockMs=str(4240000+600000*i),
                feeSompi='10',maximumFeeSompi='20')
        class Live(Chain):
            def __init__(self,*args):
                super().__init__(*args)
                if self.scope['carriage']['version'] in paid.PAID_VERSIONS:
                    for n in (4,12):
                        self.controls[h(1000+n)] = 'job'
                        self.controls[h(1003+n)] = 'claim'
                        j = 200 if n==4 else 300
                        self.controls[h(1005+n)] = 'g14'
                        self.controls[h(1006+n)] = 'final'
                        self.modified[h(1005+n)] = dict(round=h(j+7),nativeClaim=h(j+10),replayApproval=h(j+19))
                        self.modified[h(1006+n)] = dict(round=h(j+7),nativeClaim=h(j+10))
                        self.modified[h(1000+n)] = dict(round=h(205 if n==4 else 305))
                        self.modified[h(1003+n)] = dict(round=h(205 if n==4 else 305))
                for n in (7,15):
                    self.path.insert(self.path.index(h(1000+n))+1,h(2000+n))

            def call(self,method,args=None):
                if method=='getBlockDagInfo':
                    return dict(sink=h(1000+height))
                reply = super().call(method,args)
                if method=='getBlock' and self.controls.get(args['hash'])=='final':
                    base = 7300 if args['hash']==h(1010) else 7400
                    reply['block']['verboseData']['transactionIds'].extend([h(base), h(base+1)])
                if method=='getBlock' and args['hash'] in (h(1007),h(1015)):
                    second = args['hash']==h(1015)
                    if self.scope['carriage']['version'] in paid.PAID_VERSIONS:
                        base = 7200 if second else 7100
                        reply['block']['verboseData']['transactionIds'].extend(h(base+i) for i in range(3))
                    else:
                        reply['block']['header']['powAlgoId'] = 9 if second else 6
                    reply['block']['verboseData']['transactionIds'][1] = h(304 if second else 204)
                return reply

        for version in (2,3,4,5):
            for step in (1000,2000):
                with self.subTest(version=version,step=step), TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    (root/'direct').mkdir()
                    for name,value in ((direct.START,self.start),(direct.RESIDENT,self.resident)):
                        (root/name).write_text(json.dumps(value))
                    suffix = paid.carriage_wire(dict(version=version,originMs=10000,intervalMs=step,slotLimit=5000,
                        order=[0,1,2,3],faults=1,quorum=3,skewMs=10,signatureMs=50,propagationMs=100,verificationMs=50))
                    wire = paid.CARRIAGE_MAGIC[version]+bytes(paid.WIRE_SIZE-8)+suffix
                    self.scope['carriage'] = control.contract(wire,sha256(wire).hexdigest(),h(800),0,self.seats)
                    runtime = {k:v for k,v in self.scope.items() if k not in ('lease','initialEnd')}
                    body = deepcopy(self.body)
                    height = 11
                    del body['claims'][h(310)]
                    cycle = body['cycles'][1]
                    cycle.update(offers=[],ready=None,exec=None,certificates=[],queue=None)
                    peers = [Live(p,self.scope,body) for p in self.scope['peers']]
                    def publish(path,raw,review):
                        nonlocal height
                        _publish(path,raw,review)
                        if path.name=='first-selected.json':
                            self.assertEqual(height,11)
                            self.assertEqual(json.loads(raw)['claim'],h(210))
                            height = 13
                            cycle.update(deepcopy(self.body['cycles'][1]))
                            cycle.update(exec=None,certificates=[],queue=None)
                            cycle['offers'][0].update(phase=dict(kind='queued'),originalFeePaid=None)
                        elif path==root/direct.INTAKE:
                            self.assertEqual(height,13)
                            self.assertNotIn(h(310),json.loads(raw)['selected']['claims'])
                            height = 19
                            body.update(deepcopy(self.body))
                    import time
                    stop = time.monotonic()+5
                    with patch('tb1_short_plan._publish',publish):
                        series._resident_pair(peers,root,runtime.copy(),lambda:self.assertLess(time.monotonic(),stop),lambda:None)
                    def read(name,limit=4<<20,*,expected=None):
                        data = (root/name).read_bytes()
                        self.assertLessEqual(len(data),limit)
                        if expected:
                            self.assertEqual(sha256(data).hexdigest(),expected)
                        return json.loads(data)
                    mark,pair = read('first-selected.json'),read('selected-pair.json')
                    observed = direct.checked_snapshots(read,runtime,self.scope['peers'],mark,pair)
                    self.assertEqual([o['claim'] for o in observed],[h(210),h(310)])
                    self.assertEqual([o['originalPayment']['transaction'] for o in observed],[h(204),h(304)])
                    if version in paid.PAID_VERSIONS:
                        for block,change in [(1015,dict(purpose='job')),(1015,dict(round=h(205))),
                                (1015,dict(authority=h(1))),(1015,dict(transactions=[h(304)])),
                                (1017,dict(replayApproval=h(320))),(1017,dict(nativeClaim=h(210))),
                                (1018,dict(nativeClaim=h(210))),(1018,dict(round=h(305))),
                                (1018,dict(purpose='supply'))]:
                            hist = read(direct.HISTORY)
                            trace = hist['selected']['carriage']
                            row = next(r for r in trace['controls'] if r['state']['carrier']==h(block))
                            row['state'].update(change)
                            for source in hist['observers'].values():
                                source.update(selectedSha256=direct.native_digest(hist['selected']))
                            with self.assertRaises(ValueError):
                                direct.native_series(hist,self.start,self.resident,hist['scope'],self.scope['peers'],2)
                    for algo in (1,2,3,8,6 if version in paid.PAID_VERSIONS else 11):
                        hist = read(direct.HISTORY)
                        trace = hist['selected']['carriage']
                        trace['algorithms'][trace['prefix'].index(h(1015))-1] = algo
                        for source in hist['observers'].values():
                            source.update(selectedSha256=direct.native_digest(hist['selected']))
                        with self.assertRaisesRegex(ValueError,'W12 Original debit|control receipt'):
                            direct.native_series(hist,self.start,self.resident,hist['scope'],self.scope['peers'],2)
                    for change in (dict(acceptedClockMs='4840001'),dict(acceptedClockMs='4809999'),
                                   dict(transaction=h(204)),dict(feeSompi='21'),
                                   dict(accepted=dict(block=h(2015),blue='156',daa='15')),
                                   dict(accepted=dict(block=h(1015),blue='150',daa='15'))):
                        hist = read(direct.HISTORY)
                        hist['selected']['claims'][h(310)]['originalPayment'].update(change)
                        for source in hist['observers'].values():
                            source.update(selectedSha256=direct.native_digest(hist['selected']))
                        with self.assertRaisesRegex(ValueError,'W12 Original debit'):
                            direct.native_series(hist,self.start,self.resident,hist['scope'],self.scope['peers'],2)
                    self.assertEqual([read(f)['selected']['tip']['daa'] for f in
                                      ('first-paid-final/report.json',direct.INTAKE,direct.HISTORY)],[11,13,19])

    def test_w12_original_must_occur_once_after_coinbase(self):
        for algo,ids in ((8,[h(1),h(204)]),(6,[h(204),h(2)]),(9,[h(1),h(204),h(204)]),(6,[h(1),h(2)])):
            reply = self.peer.call('getBlock',dict(hash=h(1007)))
            reply['block']['header']['powAlgoId'] = algo
            reply['block']['verboseData']['transactionIds'] = ids
            with patch.object(self.peer,'call',return_value=reply), self.assertRaisesRegex(ValueError,'W12 Original transaction'):
                control._header(self.peer,h(1007),h(1006),self.rule,original=h(204))

    def test_new_child_reloads_its_parent_receipt_on_reorg(self):
        self.capture()
        self.peer.calls.clear()
        self.capture()
        self.assertEqual(self.peer.calls,[])
        self.peer.path[4] = h(2001)
        new = self.capture()
        self.assertEqual(self.peer.calls[0],h(2001))
        self.assertEqual(new['controls'][1]['state']['accepting'],h(2001))
        with self.assertRaisesRegex(ValueError,'import epoch'):
            self.reader.collect(self.peer,dict(self.pin,importEpoch=2),self.peer.path[-1],self.peer.path,lambda:None)

    def test_checked_path_and_tip_carrier_without_child(self):
        self.peer.controls[h(1019)] = 'execShares'
        self.assertEqual(len(self.capture()['controls']),6)
        for page in ([],[h(5)]):
            with patch.object(self.peer,'call',return_value=dict(addedChainBlockHashes=page,removedChainBlockHashes=[])):
                with self.assertRaises(ValueError):
                    control.path(self.peer,h(5),h(1019),lambda:None)

    def test_rotation_starts_after_selected_activation_even_on_ordinary_blocks(self):
        self.peer.controls.pop(h(1000))
        self.peer.controls.pop(h(1002))
        trace = self.capture()
        self.assertEqual(trace['activationStamps'],{h(1000):13010,h(1002):15010})
        self.assertEqual(len(self.verify(trace)),2)
        trace['activationStamps'][h(1002)] = 14010
        with self.assertRaisesRegex(ValueError,'rotation'):
            self.verify(trace)
        self.assertEqual(control._after_activation(self.rule,9999),0)
        self.assertEqual(control._after_activation(self.rule,10000),1)
        self.assertEqual(control._after_activation(self.rule,10999),1)
        self.assertEqual(control._after_activation(self.rule,11000),2)

    def test_matching_rotation_modulo_four_cannot_reauthorize_a_different_interval(self):
        for index,change in [(0,dict(authority=h(70))),(1,dict(activeMask=14)),
                (2,dict(firstSlot=0)),(2,dict(authority=h(72))),(2,dict(reservation=h(78))),
                (3,dict(firstSlot=2)),(3,dict(endSlot=4999)),(4,dict(authority=h(91))),
                (5,dict(reservation=h(73)))]:
            trace = deepcopy(self.capture())
            trace['controls'][index]['state'].update(change)
            with self.subTest(index=index,change=change),self.assertRaises(ValueError):
                self.verify(trace)

    def test_control_is_bound_to_native_certificate_and_round(self):
        for index,change in [(3,dict(round=h(207))), (4,dict(round=h(305))),
                             (4,dict(purpose='panelCertificate')), (5,dict(term=h(875))),
                             (2,dict(activeMask=7)), (2,dict(spent=dict(self.capture()['controls'][2]['state']['spent'],
                                                                    signatures=12,verification=12)))]:
            trace = deepcopy(self.capture())
            trace['controls'][index]['state'].update(change)
            with self.subTest(change=change),self.assertRaises(ValueError):
                self.verify(trace)

    def test_repeated_uses_or_changed_deadlines_do_not_survive_digest_recalculation(self):
        original = self.capture()
        self.assertEqual(len(self.verify(original)),2)
        first = original['controls'][0]['state']
        for change in [dict(slot=first['slot']),dict(term=h(89)),dict(accepting=h(33)),dict(activeMask=3),dict(reservation=h(111)),
                       dict(deadlineDaa=1),dict(deadlineMs=13015),dict(timeVotes=[]),
                       *[{k:first[k]} for k in ('original','validationReceipt','fees')]]:
            modified = deepcopy(original)
            modified['controls'][1]['state'].update(change)
            with self.subTest(change=change),self.assertRaises(ValueError):
                self.verify(modified)
        for key in ('controls','algorithms','prefix'):
            modified = deepcopy(original)
            modified[key].pop()
            with self.assertRaises(ValueError):
                self.verify(modified)
