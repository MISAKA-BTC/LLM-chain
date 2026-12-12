"""Synthetic parser fixtures only. No native evidence or qualification."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_dag_parallel as dag


def h(i):
    return f'{i:0128x}'


def cohort(size=2):
    identity = dict(run='fixture', genesis=h(1), profile=h(2), tip=h(103+size), daa=103+size)
    view = dict(start=h(99), stateRoot=h(60), effectiveOrderRoot=h(61), certifiedIndexRoot=h(62), path=[dict(block=h(i), securityParent=h(i-1), daa=i, merged=[])
                                   for i in range(100, 104+size)], rows=[])
    data = dict(**identity, schema='testnet12-dag-parallel-v1', sourceCommit='a'*40, size=size,
                forced=False, manual=False, clockMode='accelerated', collectorBootId='collector',
                claims=[], starts=[], nodes=[])
    for i in range(size):
        common = dict(claim=h(200+i), modelRoot=h(300+i%2), workKey=h(400+i), canonicalAttempt=h(500+i),
                      executionAnchor=h(99), target='00'+'f'*64, snapshot=h(700))
        c = dict(**common, classId=h(600+i%2), run='fixture', miner=h(800), job=h(900+i), submittedNs=100+i, completedNs=200+i,
                 decoder=h(1000), containerAttempt=f'{i+1:064x}', counts=[1, 2, 1, 3],
                 roots=[h(1100+4*i+j) for j in range(4)], forced=False, collectorBootId='collector')
        c['containerAttempt'] = hashlib.sha3_256(b'MISAKA/PALW/GC2/container-attempt-label/v1'
                                               + bytes.fromhex(c['canonicalAttempt'])).hexdigest()
        c['ticket'] = common['ticket'] = dag.work_ticket(c)
        data['claims'].append(c)
        data['starts'].append(dict(job=c['job'], miner=c['miner'], bootId='miner-boot', run='fixture',
                                   firstInferenceStartNs=1+600_000_000_000*i, clock='CLOCK_MONOTONIC'))
        original = h(1300+i) if i else h(100)
        if i:
            view['path'][0]['merged'].append(original)
        final = dict(finalId=h(1400+i), finalMarker=h(1500+i), sourceBlock=h(101+i), finalBlock=h(101+i), g14Block=h(100), finalDaa=101+i)
        budget = dict(budget=f'{i+1:0124x}ffff', finalId=final['finalId'], provisional=True,
                      issued=100, issuedDaa=101+i, expiryDaa=201+i, reserved=3, consumed=2, unreserved=95, expired=0, invalidated=0)
        confirmation = dict(receipt=h(1700+i), workKey=c['workKey'], finalId=final['finalId'], block=h(102+size))
        credit = dict(receipt=confirmation['receipt'], workKey=c['workKey'], executionAnchor=h(99), block=h(103+size))
        view['rows'].append(dict(**common, point=h(103+size), admission='accepted',
                                 original=dict(originalBlock=original, acceptingBlock=h(100)),
                                 final=final, award=None, budget=budget, confirmation=confirmation, credit=credit,
                                 court=[dict(id=h(1800+i), block=h(101), bytes=200)]))
    view['rows'][0]['award'] = dict(awardBlock=h(103), finalId=h(1400), ticket=data['claims'][0]['ticket'],
                                    outcome='palw_awarded', coinbase=4500, rewardCustody=dict(
                                        custody='locked', spendable=False, awardDaa=103, fundedRewardSompi=4500))
    data['nodes'] = [dict(**identity, node=f'peer-{i}', complete=True, view=deepcopy(view)) for i in range(4)]
    return data


def published_view(data, generation=1):
    record = dict(version=1, readOnly=True, tip=data['tip'], genesis=data['genesis'], daa=data['daa'],
                  profile=data['profile'], effectiveOrderRoot=h(61), certifiedIndexRoot=h(62),
                  secureHead=h(99), confirmedHead=None, publication=str(generation))
    return dict(available=True, found=True, nowDaa=data['daa'], viewJson=json.dumps(record))


def retained_target(data):
    target = bytes.fromhex('ff'*32)
    for i, c in enumerate(data['claims']):
        ids = [h(1), h(2), h(3), c['classId'], h(5), h(6), c['snapshot'], h(8)]
        terms = (b'\x01\x00'+bytes.fromhex(''.join(ids))
                 + b''.join(n.to_bytes(16, 'little') for n in (3, 6, 4))+target*3
                 + (3).to_bytes(16, 'little')+(7).to_bytes(8, 'little')+(9).to_bytes(8, 'little'))
        c['canonicalEconomicsHex'] = terms.hex()
        c['economicsId'] = hashlib.sha3_512(b'MISAKA/MinimalGC2/frozen-job-economics/v1'+terms).hexdigest()
    return dict(version=1, selectedBlock=data['tip'], selectedDaa=data['daa'],
                state=dict(version=1, retainedSnapshot=True, snapshot=h(700), profile=h(2),
                           acceptedDaa=91, acceptedBlock=h(91), globalTarget=list(target)))


def native_claim(data, i):
    c = data['claims'][i]
    view = data['nodes'][0]['view']
    row = view['rows'][i]
    claim = c['claim']
    original = row['original']['originalBlock']
    work = c['workKey']
    def point(blue):
        return dict(block=h(100), daa='100', blue=str(blue))

    base = 10_000 + 100 * i
    candidate_set = h(base)
    reviews = []
    for j, role in enumerate(('G14', 'GateC')):
        draw = dict(role=role, candidateSet=candidate_set, round=h(base+10+j), certificate=h(base+12+j),
                    commitment=h(base+14+j), accepted=point(20+j))
        allocation = dict(id=h(base+20+j), candidateSet=candidate_set, selectedCandidate=h(40+j),
                          originalDeadlineMs='99000', originalDeadlineDaa='120', accepted=point(30+j),
                          randomness=deepcopy(draw))
        reviewer = dict(operator=h(42+j), panel=h(40+j), controlGroup=h(44+j))
        reviews.append(dict(role=role, acceptedReplayRowPresent=True, selectedReviewer=reviewer,
                            allocation=allocation, randomness=draw))
    body = dict(claim=claim, ownerWorkAdmissionPending=False,
                offer=dict(job=c['job'], profile=h(2), minimalReview=True, **{'class': c['classId']},
                           phase=dict(kind='exec-bound', slot=str(i+1), reservation=h(49+i), close=c['executionAnchor'])),
                original=dict(block=original, model=c['classId'], minerOperator=h(800), work=work, reservation=h(49+i), execSlot=str(i+1), registration=h(45),
                              executionAnchor=c['executionAnchor'], fourRoots=c['roots']),
                candidateSet=dict(id=candidate_set), reviews=reviews,
                dualApproval=dict(id=h(base+30), work=work, accepted=point(40), operators=[h(800), h(42), h(43)],
                                  allocations=[h(base+20), h(base+21)], approvalIds=[h(base+31), h(base+32)]),
                nativeFinal=dict(claim=claim, id=row['final']['finalId'], block=row['final']['finalBlock'], work=work,
                                 subject=row['final']['finalMarker'], acceptedMs='5555'),
                actualIssuance=None, retainedSourceConfirmation=None, ownCertification=dict(original=claim, originalBlock=original,
                    attempt=c['canonicalAttempt'], executionAnchor=c['executionAnchor'], certificate=row['credit']['receipt'],
                    acceptedBlock=row['credit']['block'], weightLittleEndianHex='01'+'00'*63))
    body.update(court=dict(profile=h(2), terminal=True, noticed=False, unresolved=False, selectedMs=8000),
                courtTerminal=dict(version=2, claim=claim, profile=h(2), block=h(104),
                                   kind='ClosedVerified', closedMs=7800),
                publicWindow=dict(claim=claim, originalBlock=original, openedMs='1', closedMs='7800'))
    if row['award']:
        weight = '01'+'00'*63
        refs = [dict(work=h(8000+j), attempt=h(8500+j), executionAnchor=h(102),
                     acceptedBlock=h(103), weightLittleEndianHex=weight) for j in range(2)]
        body.update(actualIssuance=dict(block=row['award']['awardBlock'], source=h(104), work=work, reservation=h(49+i),
                                        quote=dict(claim=claim, nominal_sompi=4500, issued_sompi=4400, unissued_sompi=100,
                                                   panel_budget_sompi=225, paid_service_sompi=125, reimbursement_sompi=125)),
                    retainedSourceConfirmation=dict(monetaryConsumptionChecked=True, complete=True,
                        profile=data['profile'], claim=claim, issuanceDaa='105', selectedParent=h(104),
                        finalId=row['final']['finalId'], finalBlock=row['final']['finalBlock'], ownWork=work,
                        ownCertificate=row['credit']['receipt'], count=2, depth=1, confirmations=refs,
                        totalWorkLittleEndianHex='02'+'00'*63))
    return dict(version=1, kind='minimal-resident-claim-v1', readOnly=True, genesis=data['genesis'],
                consensusParamsId='a'*64, selectedBlock=data['tip'], selectedDaa=str(data['daa']),
                nativePostStateRoot=view['stateRoot'], found=True, state=body)


class DagEvidence(unittest.TestCase):
    def test_profile_follows_all_indexed_leases_under_one_publication(self):
        from unittest.mock import Mock, patch
        import testnet12_tx_observations as native
        data = cohort()
        index = [dict(id=h(80+i), lease=h(70+i)) for i in range(2)]
        records = {}
        for i, entry in enumerate(index):
            owner, offer = entry['lease'], entry['id']
            lease = dict(id=owner, profile=h(72), firstSequence='1', endSequenceExclusive='3', maxJobsPerCycle='8')
            phase = dict(kind='exec-bound', reservation=h(90+i), close=h(100+i), slot='0')
            row = dict(id=offer, lease=owner, job=h(83+i), sequence='1', profile=h(72), minimalReview=True,
                       phase=phase, **{'class': h(85+i)})
            slot = dict(offer=offer, slot=0, claim=h(200+i))
            cycle = dict(lease=lease, sequence='1', cycle=h(73+i), offersComplete=True, rowLimit=64, offers=[row],
                         profileOffers=deepcopy(index), queue=dict(offers=[offer]), ready=dict(id=h(94+i)),
                         exec=dict(accepted=dict(block=h(100+i)), ready=h(94+i), slots=[slot]))
            records[owner] = dict(version=1, kind='minimal-resident-cycle-v1', readOnly=True, genesis=data['genesis'],
                                  consensusParamsId='a'*64, selectedBlock=data['tip'], selectedDaa=str(data['daa']),
                                  nativePostStateRoot=h(60), found=True, state=cycle)
        rpc = Mock()
        def reply(method, request=None):
            if method == 'getInfo':
                return dict(p2pId='peer-0')
            if request['view'] == 'gc2-dag-selection-v1':
                return published_view(data)
            tip, owner, seq = request['key'].split('/')
            self.assertEqual((tip, seq), (data['tip'], '1'))
            return dict(available=True, found=True, nowDaa=data['daa'], viewJson=json.dumps(records[owner]))
        rpc.call.side_effect = reply
        stamp = ((), data['tip'], data['genesis'], 'a'*64)
        with patch.object(native, 'read_generation', return_value=stamp):
            def read():
                return dag.capture_cycle(rpc, h(71), 1, profile_wide=True)
            report = read()
            self.assertEqual([c['lease'] for c in report['cycles']], [h(70), h(71)])
            self.assertEqual((report['offers'], report['execSlots'], report['originals'], report['unusedJobSlots']), (2, 2, 2, 6))
            self.assertEqual(len(report['modelClasses']), 2)
            first = records[h(70)]['state']
            first['exec']['accepted']['block'] = first['offers'][0]['phase']['close'] = h(101)
            with self.assertRaisesRegex(ValueError, 'reused EXEC'):
                read()
            first['exec']['accepted']['block'] = first['offers'][0]['phase']['close'] = h(100)
            for obj, key, wrong in [(first, 'cycle', h(74)), (records[h(70)], 'nativePostStateRoot', h(61)),
                                    (first['exec']['slots'][0], 'claim', h(201)),
                                    (first['offers'][0]['phase'], 'reservation', h(91)),
                                    (first, 'profileOffers', index[:1]), (records[h(71)]['state'], 'profileOffers', None)]:
                before = obj[key]
                obj[key] = wrong
                with self.assertRaises(ValueError):
                    read()
                obj[key] = before

    def test_cycle_uses_one_signed_cap_and_every_slot_even_without_original(self):
        from unittest.mock import Mock, patch
        import testnet12_tx_observations as native
        data = cohort()
        lease = dict(id=h(70), profile=h(72), firstSequence='1', endSequenceExclusive='3', maxJobsPerCycle='8')
        offers = [dict(id=h(80+i), lease=h(70), sequence='1', job=h(83+i), profile=h(72),
                       minimalReview=True, phase=dict(kind='exec-bound', reservation=h(90+i), close=h(99),
                                                     slot=str(i)), **{'class': h(85+i)}) for i in range(2)]
        slots = [dict(offer=o['id'], slot=i, claim=None if i else h(200)) for i, o in enumerate(offers)]
        cycle = dict(lease=lease, sequence='1', cycle=h(73), offersComplete=True, rowLimit=64, offers=offers,
                     queue=dict(offers=[o['id'] for o in offers]), ready=dict(id=h(94)),
                     exec=dict(accepted=dict(block=h(99)), ready=h(94), slots=slots))
        record = dict(version=1, kind='minimal-resident-cycle-v1', readOnly=True, genesis=data['genesis'],
                      consensusParamsId='a'*64, selectedBlock=data['tip'], selectedDaa=str(data['daa']),
                      nativePostStateRoot=h(60), found=True, state=cycle)
        rpc = Mock()
        def reply(method, request=None):
            if method == 'getInfo':
                return dict(p2pId='peer-0')
            if request['view'] == 'gc2-dag-selection-v1':
                return published_view(data)
            self.assertEqual(request, dict(view=record['kind'], key=data['tip']+'/'+h(70)+'/1'))
            return dict(available=True, found=True, nowDaa=data['daa'], viewJson=json.dumps(record))
        rpc.call.side_effect = reply
        stamp = ((), data['tip'], data['genesis'], 'a'*64)
        with patch.object(native, 'read_generation', return_value=stamp):
            result = dag.capture_cycle(rpc, h(70), 1)
            self.assertEqual(result['sizesAboveContractLimit'], [16, 32])
            self.assertIsNone(result['profileOccupancy'])
            local = [dict(id=o['id'], lease=lease['id']) for o in offers]
            other = [dict(id=h(300+i), lease=h(77)) for i in range(5)]
            cycle['profileOffers'] = local + other
            used = dag.capture_cycle(rpc, h(70), 1)['profileOccupancy']
            self.assertEqual((used['used'], used['otherLeases'], used['unusedJobSlots']), (7, 5, 1))
            self.assertEqual(used['additionalSizesAboveRemaining'], [2, 4, 8, 16, 32])
            self.assertFalse(used['admissionGuaranteed'])
            for wrong in [local[:-1]+other, local+other+other[:1], other+local,
                          local+other+[dict(id=h(400+i), lease=h(77)) for i in range(2)]]:
                cycle['profileOffers'] = wrong
                with self.assertRaises(ValueError):
                    dag.capture_cycle(rpc, h(70), 1)
            cycle['profileOffers'] = local+other
            self.assertEqual((result['originals'], result['slotCountWithoutOriginal']), (1, 1))
            for part, key, wrong in [(slots[1], 'claim', h(200)), (lease, 'maxJobsPerCycle', '1'),
                                     (cycle, 'offersComplete', False), (cycle['queue'], 'offers', [h(80)]),
                                     (offers[1]['phase'], 'reservation', h(90)), (offers[1], 'id', h(80)),
                                     (cycle['exec'], 'slots', slots[::-1]), (record, 'selectedDaa', '1')]:
                previous, part[key] = part[key], wrong
                with self.assertRaises(ValueError):
                    dag.capture_cycle(rpc, h(70), 1)
                part[key] = previous
        offers[1]['job'] = offers[0]['job']
        self.assertEqual(dag.cycle_inventory(cycle, h(70), 1)['offers'], 2)
        cycle.update(exec=None, queue=None, ready=None)
        for offer in offers:
            offer['phase'] = dict(kind='queued')
        waiting = dag.cycle_inventory(cycle, h(70), 1)
        self.assertIsNone(waiting['executionAnchor'])
        self.assertEqual(waiting['slots'], [])

    def test_frozen_job_terms_match_retained_snapshot_and_integer_reservation(self):
        data = cohort()
        state = retained_target(data)['state']
        c = data['claims'][0]
        dag.frozen_target(c, state)
        for offset in (0, 514, 562, 626, 658, 682):
            bad = bytearray.fromhex(c['canonicalEconomicsHex'])
            if offset == 658:
                bad[offset] = 4  # A lower unit would still saturate at the cap.
            else:
                bad[offset] ^= 1
            identifier = hashlib.sha3_512(b'MISAKA/MinimalGC2/frozen-job-economics/v1'+bad).hexdigest()
            with self.assertRaises(ValueError):
                dag.frozen_target(dict(c, economicsId=identifier, canonicalEconomicsHex=bad.hex()), state)
        with self.assertRaises(ValueError):
            dag.frozen_target(c, dict(state, globalTarget=[1]*32))

    def test_multiple_roots_cannot_turn_one_class_into_a_multi_model_run(self):
        data = cohort(4)
        for claim in data['claims']:
            claim['classId'] = h(600)
        with self.assertRaisesRegex(ValueError, 'conflicting roots'):
            dag.measure(data)

    def test_same_job_request_is_bound_to_distinct_reservations(self):
        data = cohort()
        for i in range(2):
            for record in (data['starts'][i], data['claims'][i]):
                record.update(job=h(900), reservation=h(49+i))
        self.assertEqual(dag.measure(data)['finals'], 2)
        data['starts'][1]['reservation'] = h(49)
        with self.assertRaises(ValueError):
            dag.measure(data)

    def test_sizes_are_diagnostics(self):
        for size in dag.SIZES:
            report = dag.measure(cohort(size))
            self.assertFalse(report['qualification'])
            self.assertEqual(report['finals'], size)
            self.assertEqual(report['effectiveSideMerges'], size-1)
            self.assertEqual(report['awards'], 1)
            self.assertEqual(report['lockedAtAwardSompi'], 4500)
            self.assertEqual(report['execTxSlots']['consumed'], 2*size)
            self.assertEqual(report['creditedWeightByAnchor'], {h(99): size})
            self.assertEqual(report['courtBytes'], 200*size)
            self.assertTrue(report['oneBudgetPerFinal'])
            self.assertTrue(report['cadence']['jobIntervalsWithin600Seconds'])
            self.assertIsNone(report['cadence']['within600Seconds'])
            self.assertEqual(report['authenticatedWorkUtilization'], 1)

    def test_peer_read_requires_real_side_ids_and_stable_selection(self):
        data = cohort()
        view = data['nodes'][0]['view']
        ids = [h(i) for i in range(730, 734)]
        c = data['claims'][1]
        wire = b''.join(v.to_bytes(8, 'little') for v in c['counts']) + bytes.fromhex(''.join(c['roots'])+c['ticket'])
        annex = (b'MSKGC2O1'+bytes.fromhex('0100'+h(33)+c['canonicalAttempt']+c['workKey']+c['claim'])
                 + hashlib.sha3_512(b'MISAKA/PALW/GC2/original-body/v1'+wire).digest()+bytes(4627))
        ref = b'MOE2REF1'+bytes.fromhex(c['claim']+c['containerAttempt']+h(99)+'0000000000000002'+h(50))
        def duty(role):
            tag, inner = [(b'FCMSMIN1', b'FOW1PR01'+bytes([1])*(68+4627)),
                          (b'FCMSSUP1', b'G14SUP02'+bytes([1])*(100+4627+185))][role]
            terms = (bytes.fromhex('0100'+h(1)+h(2)+h(3)+h(45)+c['claim']) + bytes([role])
                     + bytes([1])*(64+68+16)
                     + hashlib.sha3_512(b'MISAKA/PALW/FastCourt/native-carrier/v1'+inner).digest()
                     + (21_600_000).to_bytes(8, 'little') + bytes([1]))
            return tag+len(inner).to_bytes(4, 'little')+inner+terms+bytes(4627)
        payloads = [b'TB1ORG01'+wire+bytes(4627)+annex, ref, duty(0), duty(1)]
        group = [dict(verboseData=dict(transactionId=txid), subnetworkId='4b'+'00'*19, payload=p.hex())
                 for txid, p in zip(ids, payloads)]
        for peer in data['nodes']:
            peer['view']['rows'][1]['original']['carrierTxIds'] = ids
            peer['view']['rows'][0]['credit']['block'] = h(104)
        from unittest.mock import Mock, patch
        import testnet12_tx_observations as native
        rpc = Mock()
        for peer in data['nodes']:
            peer['view']['rows'][0]['award'].update(awardBlock=h(105),
                rewardCustody=dict(custody='minimal-issued', issuedSompi=4400, awardDaa=105))
        # Fixed-width Borsh fields from the two separate native Final origins.
        for i, c in enumerate(data['claims']):
            fields = [h(200+i), h(2), h(1300+i) if i else h(100), h(45), h(10_030+i*100),
                      h(400+i), h(500+i), h(101+i), h(1500+i)]
            fid = hashlib.sha3_512(b'MISAKA/PALW/MinimalGC2/native-final-origin/v1'
                                  + bytes.fromhex(''.join(fields)) + (5555).to_bytes(8, 'little')).hexdigest()
            for peer in data['nodes']:
                for part in ('final', 'award', 'budget', 'confirmation'):
                    item = peer['view']['rows'][i][part]
                    if item:
                        item['finalId'] = fid
        measured = dag.measure(data)
        self.assertEqual((measured['minimalIssuedSompi'], measured['lockedAtAwardSompi']), (4400, 0))
        snapshot = retained_target(data)
        native_rows = {c['claim']: native_claim(data, i) for i, c in enumerate(data['claims'])}

        def reply(method, request=None):
            if method == 'getInfo':
                return dict(p2pId='peer-0')
            if request['view'] == 'gc2-dag-selection-v1':
                self.assertEqual(request['key'], data['tip'])
                return published_view(data)
            record = (snapshot if request['view'] == 'natural-target-v1'
                      else native_rows[request['key'].split('/')[1]])
            return dict(available=True, found=True, nowDaa=data['daa'], viewJson=json.dumps(record))
        rpc.call.side_effect = reply
        stamp = ((), data['tip'], data['genesis'], 'a'*64)
        receipts = [dict(acceptingBlockHash=r['block'], acceptedTransactionIds=ids if i == 0 else [])
                    for i, r in enumerate(view['path'])]

        origins = {h(1301)}

        def block(_, key, transactions=False):
            if transactions:
                return dict(transactions=[{}]+(group if key in origins else []))
            if key in (h(99), h(1301)):
                return dict(header=dict(version=2, parentsByLevel=[[h(98)]]))
            row = next(r for r in view['path'] if r['block'] == key)
            return dict(header=dict(version=3, daaScore=row['daa'], palwStateRoot=h(777),
                                    parentsByLevel=[[row['securityParent'], *row['merged']]], gc2Extension=dict(
                securityParent=row['securityParent'], contractId=data['profile'], orderedAcceptanceRoot=h(61))))

        def stock(_, tip, daa, claim):
            return next(r['budget'] for r in view['rows'] if r['claim'] == claim)

        with patch.object(native, 'read_generation', return_value=stamp) as generation, \
                patch.object(native, 'budget', side_effect=stock), \
                patch.object(native, 'selected_acceptance', return_value=receipts), \
                patch.object(native, 'block_read', side_effect=block):
            result = dag.check_peer(data, rpc)
            self.assertEqual((result['checkedSideTransactions'], result['checkedDualApprovals'],
                              result['checkedReplayAllocations']), (4, 2, 4))
            # The selected cycle also has an empty slot. No user-provided
            # Claim list, proof of a natural win or side transaction attribution.
            lease = dict(id=h(71), profile=h(2), firstSequence='1', endSequenceExclusive='2', maxJobsPerCycle='4')
            offers = [dict(id=h(80), job=h(88), profile=h(2), minimalReview=True,
                           phase=dict(kind='exec-bound', slot='0', reservation=h(48), close=h(99)),
                           **{'class': h(600)})]
            for i, key in enumerate((h(200), h(201)), 1):
                b = native_rows[key]['state']
                b['lease'] = lease
                b['offer']['id'] = h(80+i)
                offers.append(b['offer'])
            for offer in offers:
                offer.update(lease=h(71), sequence='1')
            slots = [dict(slot=i, offer=o['id'], claim=h(199+i) if i else None) for i, o in enumerate(offers)]
            cycle = dict(lease=lease, sequence='1', cycle=h(73), offersComplete=True, rowLimit=64, offers=offers,
                         queue=dict(offers=[o['id'] for o in offers]), ready=dict(id=h(94)),
                         exec=dict(accepted=dict(block=h(99)), ready=h(94), slots=slots))
            record = dict(native_rows[h(200)], kind='minimal-resident-cycle-v1', state=cycle)
            def with_cycle(method, request=None):
                if request and request.get('view') == record['kind']:
                    return dict(available=True, found=True, nowDaa=data['daa'], viewJson=json.dumps(record))
                return reply(method, request)
            rpc.call.side_effect = with_cycle
            def collect():
                return dag.capture_cycle(rpc, h(71), 1, outcomes=True)['outcomes']
            found = collect()
            cycle['profileOffers'] = [dict(id=o['id'], lease=h(71)) for o in offers]
            grouped = dag.capture_cycle(rpc, h(71), 1, outcomes=True, profile_wide=True)
            self.assertEqual(grouped['certifiedWeightByAnchor'], {h(99): found['certifiedWeightAtAnchor']})
            self.assertEqual(grouped['execTxSlots'], found['execTxSlots'])
            self.assertEqual(grouped['issuedSompi'], found['issuedSompi'])
            del cycle['profileOffers']
            previous = dict(dag.capture_cycle(rpc, h(71), 1, outcomes=True), diagnosticOnly=True, qualification=False)
            same = dag.capture_cycle(rpc, h(71), 1, outcomes=True, previous=previous)
            self.assertEqual(same['outcomes']['recarriage']['matchedSignedGroups'], [])
            previous['cycle'] = h(9000)
            with self.assertRaisesRegex(ValueError, 'another cycle'):
                dag.capture_cycle(rpc, h(71), 1, outcomes=True, previous=previous)
            self.assertIsNone(found['slots'][0]['claim'])
            self.assertEqual((found['finals'], found['certifiedWorks'], found['certifiedWeightAtAnchor']), (2, 2, 2))
            self.assertEqual((found['issuances'], found['issuedSompi'], found['sideReferences']), (1, 4400, 1))
            self.assertEqual((found['courtVerified'], found['courtUnresolved']), (2, 0))
            self.assertEqual((found['budgets'], found['execTxSlots']['consumed']), (2, 4))
            for obj, field, bad in ((native_rows[h(201)]['state']['original'], 'reservation', h(49)),
                                    (native_rows[h(201)]['state']['dualApproval'], 'work', h(400)),
                                    (native_rows[h(201)]['state']['ownCertification'], 'certificate',
                                     native_rows[h(200)]['state']['ownCertification']['certificate']),
                                    (native_rows[h(200)], 'nativePostStateRoot', h(991)),
                                    (native_rows[h(200)]['state']['courtTerminal'], 'kind', 'ClosedRefuted'),
                                    (native_rows[h(201)]['state']['courtTerminal'], 'closedMs', 7799),
                                    (native_rows[h(200)]['state']['courtTerminal'], 'block', h(105)),
                                    (native_rows[h(201)]['state'], 'nativeFinal', None)):
                old, obj[field] = obj[field], bad
                with self.assertRaises(ValueError):
                    collect()
                obj[field] = old
            rpc.call.side_effect = reply
            first, second = [native_rows[h(i)]['state'] for i in (200, 201)]
            old = second['dualApproval']['approvalIds']
            second['dualApproval']['approvalIds'] = first['dualApproval']['approvalIds']
            with self.assertRaisesRegex(ValueError, 'reused across Claims'):
                dag.check_peer(data, rpc)
            second['dualApproval']['approvalIds'] = old
            for owner, field in ((second['original'], 'execSlot'), (second['offer']['phase'], 'slot')):
                owner[field] = first['original']['execSlot']
            with self.assertRaisesRegex(ValueError, 'slot or reservation reused'):
                dag.check_peer(data, rpc)
            second['original']['execSlot'] = second['offer']['phase']['slot'] = '2'
            # Normal Minimal production carries the prompt and the registration.
            group[0]['payload'] = (payloads[0].replace(b'MSKGC2O1', b'MSKGC2O2') + bytes.fromhex('0100000001000000')).hex()
            group[1]['payload'] = (b'MOE2REF2'+ref[8:]+bytes(64)).hex()
            self.assertEqual(dag.check_peer(data, rpc)['checkedSideTransactions'], 4)
            for i in (0, 1):
                group[i]['payload'] = payloads[i].hex()
            for i, offset in [(0, 40), (0, 327), (0, 8+320+4627+74), (1, 8), (2, 0), (3, 0), (2, 24), (3, -4629), (2, -4628)]:
                changed = bytearray(payloads[i])
                changed[offset] ^= 1
                group[i]['payload'] = changed.hex()
                with self.assertRaises(ValueError):
                    dag.check_peer(data, rpc)
                group[i]['payload'] = payloads[i].hex()
            view['certifiedIndexRoot'] = h(666)
            with self.assertRaisesRegex(ValueError, 'published GC2 roots'):
                dag.check_peer(data, rpc)
            view['certifiedIndexRoot'] = h(62)
            receipts[0]['acceptedTransactionIds'] = ids[::-1]
            with self.assertRaisesRegex(ValueError, 'wrong side acceptance order'):
                dag.check_peer(data, rpc)
            receipts[0]['acceptedTransactionIds'] = ids
            row = native_rows[h(200)]
            for part, field in ((row, 'nativePostStateRoot'), (row['state']['nativeFinal'], 'id'),
                                (row['state']['actualIssuance']['quote'], 'issued_sompi'),
                                (row['state']['actualIssuance']['quote'], 'unissued_sompi'),
                                (row['state']['reviews'][0], 'acceptedReplayRowPresent'),
                                (row['state']['reviews'][0]['allocation'], 'selectedCandidate'),
                                (row['state']['reviews'][1]['selectedReviewer'], 'operator'),
                                (row['state']['reviews'][0]['allocation'], 'originalDeadlineDaa'),
                                (row['state']['reviews'][1]['randomness'], 'candidateSet'),
                                (row['state']['original'], 'model'),
                                (row['state']['dualApproval']['accepted'], 'block'),
                                (row['state']['nativeFinal'], 'subject'),
                                (row['state']['nativeFinal'], 'acceptedMs'),
                                (row['state']['offer']['phase'], 'slot'),
                                (row['state']['ownCertification'], 'weightLittleEndianHex'),
                                (row['state']['retainedSourceConfirmation'], 'monetaryConsumptionChecked')):
                previous, part[field] = part[field], False
                with self.assertRaises(ValueError):
                    dag.check_peer(data, rpc)
                part[field] = previous
            proof = row['state']['retainedSourceConfirmation']
            proof['depth'] = 2
            with self.assertRaisesRegex(ValueError, 'inflated depth'):
                dag.check_peer(data, rpc)
            proof['depth'] = 1
            origins.add(h(99))
            with self.assertRaisesRegex(ValueError, 'ambiguous carrier'):
                dag.check_peer(data, rpc)
            origins.clear()
            with self.assertRaisesRegex(ValueError, 'missing source'):
                dag.check_peer(data, rpc)
            origins.add(h(1301))
            receipts[0]['acceptedTransactionIds'] = []
            with self.assertRaises(ValueError):
                dag.check_peer(data, rpc)
            receipts[0]['acceptedTransactionIds'] = ids
            generation.side_effect = [stamp, ((), h(4), data['genesis'], 'a'*64)]
            with self.assertRaises(ValueError):
                dag.check_peer(data, rpc)

    def test_recarriage_rejects_replaced_signature_even_for_equal_txid(self):
        data = cohort()
        ids = [h(830+i) for i in range(3)]
        claim = data['claims'][0]
        origin = dict(execSlot='258', reservation=h(50))
        for peer in data['nodes']:
            final = peer['view']['rows'][0]['final']
            final['recarriage'] = dict(previousBlock=h(6000), carrierTxIds=ids)
        report = dag.measure(data)
        self.assertEqual((report['reportedRecarriedFinals'], report['effectiveFinalSideMerges']), (1, 0))
        reference = (b'MOE2REF1'.hex()+claim['claim']+claim['containerAttempt']+claim['executionAnchor']
                     +'0000000000000102'+origin['reservation'])
        payloads = [b'FOW1FN01'.hex(), reference, b'TB1QFW01'.hex()+'01']
        bodies = {}
        for key, parent in ((h(6000), h(6001)), (h(101), h(100))):
            group = [dict(verboseData=dict(blockHash=key, transactionId=ids[i], hash=h(880+i)),
                          inputs=[dict(signatureScript='aa')], outputs=[dict(value=10)], version=1,
                          lockTime=0, subnetworkId='4b'+'00'*19, gas=0, payload=payload, mass=123)
                     for i, payload in enumerate(payloads)]
            bodies[key] = dict(header=dict(version=3, parentsByLevel=[[parent]],
                               gc2Extension=dict(contractId=h(2), securityParent=parent)), transactions=[{}, *group])
        def check(used):
            dag.check_recarriage(bodies.get, final, h(2), h(102), {h(102): set(ids)}, used, claim, origin)
        # Identical unrelated signed groups on both forks must fail too.
        for index, field, value in [(1, 'subnetworkId', '00'*20), (1, 'payload', 'ab'),
                                    (2, 'payload', reference.replace(claim['claim'], h(201))),
                                    (3, 'payload', b'TB1QFW01'.hex())]:
            for body in bodies.values():
                body['transactions'][index][field] = value
            with self.assertRaises(ValueError):
                check(set())
            for body in bodies.values():
                body['transactions'][index][field] = payloads[index-1] if field == 'payload' else '4b'+'00'*19
        origin['execSlot'] = '513'
        with self.assertRaises(ValueError):
            check(set())
        origin['execSlot'] = '258'
        tx = group[0]
        used = set()
        check(used)
        with self.assertRaises(ValueError):
            check(used)
        slot = dict(slot=258, claim=claim['claim'], reservation=h(50))
        inventory = dict(executionAnchor=claim['executionAnchor'], slots=[slot])
        current = dict(slot, work=h(5), approval=h(6), registration=h(7), originalBlock=h(8),
                       finalId=h(9), finalBlock=h(101), attemptLabel=claim['containerAttempt'])
        old = dict(current, finalId=h(10), finalBlock=h(6000))
        prev = dict(profile=h(2), outcomes=dict(slots=[old]))
        path = [dict(block=h(101)), dict(block=h(102), securityParent=h(101), merged=[])]
        def compare(steps=path, accepted=ids):
            return dag.compare_carriers(bodies.get, inventory, [current], prev, steps, {h(102): accepted})
        self.assertEqual(compare()['matchedSignedGroups'][0]['carrierTxIds'], ids)
        self.assertFalse(compare()['previousSelectionVerified'])
        measured = deepcopy(bodies[h(101)])
        path[0]['securityParent'] = h(100)
        def mass(steps=path):
            return dag.selected_final_mass(lambda b: measured, inventory, [current], steps, {h(102): ids})
        self.assertEqual(mass(path[:1])['awaitingChild'], [claim['claim']])
        for i, t in enumerate(measured['transactions'][1:]):
            if i == 2:
                t['payload'] += '000000'
            t['inputs'][0].update(signatureScript='aa'*7226, sigOpCount=1,
                                  previousOutpoint=dict(transactionId=h(44), index=i))
            t['outputs'][0]['scriptPublicKey'] = '000076c440' + '33'*64 + '88a6'
            t['verboseData']['computeMass'] = 18201 + len(t['payload'])//2
        observation = mass()['groups'][0]
        self.assertEqual((observation['jobTokens'], observation['computeMass'], observation['transientMass'],
                          observation['declaredStorageMass']), (1, 54863, 90932, 369))
        path[1]['merged'] = [h(6000)]
        with self.assertRaisesRegex(ValueError, 'ambiguous accepted'):
            mass()
        path[1]['merged'] = []
        t['verboseData']['computeMass'] += 1
        with self.assertRaisesRegex(ValueError, 'RPC compute'):
            mass()
        t['verboseData']['computeMass'] -= 1
        t['inputs'][0]['previousOutpoint']['index'] = 0
        with self.assertRaisesRegex(ValueError, 'duplicate Final fee source'):
            mass()
        self.assertEqual(compare(path[:1])['awaitingChild'], [claim['claim']])
        for bad in (ids[:2], ids[::-1], ids+ids):
            with self.assertRaisesRegex(ValueError, 'unordered carrier'):
                compare(accepted=bad)
        path[1]['merged'] = [h(6000)]
        with self.assertRaisesRegex(ValueError, 'ambiguous accepted'):
            compare()
        measured['transactions'][-1]['inputs'][0]['previousOutpoint']['index'] = 2
        proof = {h(102): {tx['verboseData']['transactionId']: (h(101), tx['verboseData']['hash'])
                          for tx in measured['transactions'][1:]}}
        def attributed():
            return dag.compare_carriers(bodies.get, inventory, [current], prev, path, {h(102): ids}, proof)
        self.assertEqual(len(attributed()['matchedSignedGroups']), 1)
        self.assertEqual(dag.selected_final_mass(lambda _: measured, inventory, [current], path,
                         {h(102): ids}, proof)['groups'][0], observation)
        proof[h(102)][ids[0]] = (h(6000), proof[h(102)][ids[0]][1])
        with self.assertRaisesRegex(ValueError, 'another source'):
            attributed()
        with self.assertRaisesRegex(ValueError, 'another source'):
            dag.selected_final_mass(lambda _: measured, inventory, [current], path, {h(102): ids}, proof)
        path[1]['merged'] = []
        old['approval'] = h(91)
        with self.assertRaisesRegex(ValueError, 'approved work'):
            compare()
        old['approval'] = current['approval']
        tx['inputs'][0]['signatureScript'] = 'bb'
        with self.assertRaises(ValueError):
            check(set())
        with self.assertRaisesRegex(ValueError, 'replaced signed'):
            compare()

    def test_ordered_source_pages_keep_empty_groups_and_resolve_duplicate_copies(self):
        from testnet12_dag_sources import merge_sources
        from unittest.mock import Mock
        def tx(block, key):
            return dict(verboseData=dict(transactionId=h(key), hash=h(800+key), blockHash=h(block)))
        def record(block, txs):
            return dict(chainBlockHeader=dict(hash=h(block)), acceptedTransactions=txs)
        steps = [dict(block=h(i), securityParent=h(i-1), merged=[h(i+10), h(i+20)]) for i in (2, 3)]
        bodies = {h(k): dict(transactions=[tx(k, t) for t in ids]) for k, ids in
                  [(1, [10, 11]), (12, [13, 11, 14]), (2, [20]), (23, [23, 24])]}
        entries = [record(2, [tx(1, 10), tx(1, 11), tx(12, 14)]), record(3, [tx(2, 20), tx(23, 24)])]
        ids = {h(2): [h(10), h(11), h(14)], h(3): [h(20), h(24)]}
        def page(items):
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=[r['chainBlockHeader']['hash'] for r in items],
                        chainBlockAcceptedTransactions=items)
        def run(*pages):
            rpc, owners = Mock(), {}
            rpc.call.side_effect = pages
            outcome = merge_sources(rpc, steps, ids, bodies.__getitem__, owners)
            self.assertEqual(rpc.call.call_count, len(pages))
            self.assertEqual(owners[h(2)][h(11)], (h(1), h(811)))
            return outcome
        combined = run(page(entries))
        self.assertEqual(combined, run(page(entries[:1]), page(entries[1:])))
        self.assertEqual((combined['sideGroups'], combined['emptySideGroups'], combined['acceptedSideTransactions']),
                         (4, 2, 2))
        for key, value in [('blockHash', h(3)), ('transactionId', h(40)), ('hash', h(50))]:
            bad = deepcopy(entries)
            bad[0]['acceptedTransactions'][1]['verboseData'][key] = value
            with self.assertRaises(ValueError):
                run(page(bad))
        for bad in [page([]), page(entries[::-1]), dict(page(entries), removedChainBlockHashes=[h(60)])]:
            with self.assertRaises(ValueError):
                run(bad)
        entries[0]['acceptedTransactions'][2] = tx(12, 13)
        ids[h(2)][2] = h(13)
        with self.assertRaisesRegex(ValueError, 'side coinbase'):
            run(page(entries))

    def test_merge_walk_requires_complete_reachable_canonical_order(self):
        def check(order, parents):
            row = dict(securityParent=h(1), block=h(10), merged=list(map(h, order)))
            graph = {h(b): dict(parentsByLevel=[list(map(h, p))]) for b, p in parents.items()}
            dag.verify_merge_order(row, dict(parentsByLevel=[[h(1), h(2), h(3)]]), {h(1)}, graph.get)

        graph = {2: [4], 3: [1], 4: [1]}
        check([3, 4, 2], graph)
        for order in ([2, 3, 4], [4, 3, 2], [3, 4], [3, 4, 2, 5], [3, 4, 2, 4]):
            with self.assertRaises(ValueError):
                check(order, graph)
        with self.assertRaises(ValueError):
            check([3, 4, 2], {**graph, 4: [2]})

    def test_capture_path_folds_same_history_from_distinct_peers_without_granting_credit(self):
        from unittest.mock import patch
        import testnet12_tx_observations as native
        import misaka_wrpc_json
        data = cohort()
        view = data['nodes'][0]['view']
        stamp = ((), data['tip'], data['genesis'], 'a'*64)
        ports = [1001, 1002, 1003, 1004]
        class Peer:
            def __init__(self, host, port):
                self.port = port
            def call(self, method, request=None):
                if method == 'getPalwFenceSchedule':
                    return published_view(data, self.port)
                return dict(p2pId='node-'+str(self.port))
            def close(self):
                pass

        def get_block(_, key):
            if key in (h(99), h(1301)):
                return dict(header=dict(version=2, parentsByLevel=[[h(98)]]))
            row = next(r for r in view['path'] if r['block'] == key)
            return dict(header=dict(version=3, daaScore=row['daa'],
                                    parentsByLevel=[[*row['merged'], row['securityParent']]],
                                    gc2Extension=dict(securityParent=row['securityParent'],
                                                      contractId=data['profile'], orderedAcceptanceRoot=h(61))))

        def receipt(peer, path, *, preserve_order):
            self.assertTrue(preserve_order)
            ids = [h(712), h(711)]
            if peer.port == reverse:
                ids.reverse()
            return [dict(acceptingBlockHash=b, acceptedTransactionIds=ids if i == 0 else [])
                    for i, b in enumerate(path[1:])]
        reverse = None
        with patch.object(misaka_wrpc_json, 'WsRpc', Peer), patch.object(native, 'read_generation', return_value=stamp), \
                patch.object(native, 'selected_acceptance', side_effect=receipt), patch.object(native, 'block_read', side_effect=get_block):
            result = dag.capture_local_paths(view['start'], ports)
            self.assertEqual(result['path'], view['path'])
            self.assertFalse(result['qualification'])
            self.assertIsNone(result['confirmedHead'])
            self.assertEqual(result['certifiedIndexRoot'], h(62))
            with self.assertRaises(ValueError):
                dag.capture_local_paths(view['start'], [*ports[:-1], ports[0]])
            reverse = ports[-1]
            with self.assertRaisesRegex(ValueError, 'divergent native'):
                dag.capture_local_paths(view['start'], ports)

    def test_final_merge_needs_effective_source(self):
        data = cohort()
        for peer in data['nodes']:
            view = peer['view']
            view['path'][2]['merged'].append(h(5001))
            view['rows'][1]['final']['sourceBlock'] = h(5001)
        report = dag.measure(data)
        self.assertEqual(report['effectiveFinalSideMerges'], 1)
        self.assertEqual(report['finalMergePerFinal'], .5)
        for peer in data['nodes']:
            peer['view']['path'][2]['merged'] = []
        with self.assertRaises(ValueError):
            dag.measure(data)

    def test_capacity_and_unobserved(self):
        data = cohort()
        for peer in data['nodes']:
            for i, row in enumerate(peer['view']['rows']):
                row.update(admission='NoCapacity' if i else 'unobserved', capacityReceipt=h(45),
                           original=None, final=None, confirmation=None, credit=None, award=None, budget=None, court=[])
        report = dag.measure(data)
        self.assertEqual(report['capacityRejected'], [h(201)])
        self.assertEqual(report['unobserved'], [h(200)])
        for key in ('finalPerAccepted', 'authenticatedWorkUtilization', 'oneBudgetPerFinal'):
            self.assertIsNone(report[key])

    def test_distinct_exec_starts_do_not_count_parallel_slots_as_successors(self):
        data = cohort()
        starts = data['starts']
        starts[1]['firstInferenceStartNs'] = 1
        self.assertIsNone(dag.measure(data)['cadence']['within600Seconds'])
        starts.append(dict(starts[0], job=h(8101), firstInferenceStartNs=600_000_000_001))
        self.assertIsNone(dag.measure(data)['cadence']['within600Seconds'])
        starts[2]['executionAnchor'] = h(102)
        self.assertTrue(dag.measure(data)['cadence']['within600Seconds'])
        starts[1]['firstInferenceStartNs'] = 200
        starts[2]['firstInferenceStartNs'] += 1
        timing = dag.measure(data)['cadence']
        self.assertTrue(timing['jobIntervalsWithin600Seconds'])
        self.assertFalse(timing['within600Seconds'])
        starts[0]['executionAnchor'] = h(102)
        with self.assertRaisesRegex(ValueError, 'another EXEC'):
            dag.measure(data)

    def test_partial_and_slow(self):
        data = cohort()
        data['starts'][1]['firstInferenceStartNs'] += 1
        for peer in data['nodes']:
            peer['view']['rows'][1].update(budget=None, credit=None)
        report = dag.measure(data)
        self.assertFalse(report['cadence']['jobIntervalsWithin600Seconds'])
        self.assertIsNone(report['cadence']['within600Seconds'])
        self.assertFalse(report['oneBudgetPerFinal'])
        self.assertEqual(report['missingBudget'], [h(201)])
        self.assertEqual(report['authenticatedWorkUtilization'], .5)

    def test_reject_mixed_evidence(self):
        for change in (lambda d: d.update(forced=True),
                       lambda d: d['claims'][0].update(target='00'+d['claims'][0]['ticket']),
                       lambda d: d['claims'][0].update(containerAttempt='a'*64),
                       lambda d: d['claims'][1].update(roots=[h(3)]*4),
                       lambda d: d['claims'][1].update(workKey=h(400)),
                       lambda d: d['claims'][1].update(submittedNs=200),
                       lambda d: d['claims'][1].update(executionAnchor=h(3)),
                       lambda d: d['nodes'][1].update(tip=h(45)),
                       lambda d: d['nodes'][1]['view'].update(stateRoot=h(1)),
                       lambda d: d['nodes'][1]['view']['rows'].pop(),
                       lambda d: d['starts'][1].update(bootId='reboot')):
            data = cohort()
            change(data)
            with self.assertRaises(ValueError):
                dag.measure(data)
        with self.assertRaises(ValueError):
            json.loads('{"a":1,"a":2}', object_pairs_hook=dag.distinct)

    def test_reject_even_if_all_peers_agree(self):
        for change in (lambda v: v['path'][0].update(merged=[]),
                       lambda v: v['path'][1].update(securityParent=h(8)),
                       lambda v: v['rows'][1].update(confirmation=None),
                       lambda v: v['rows'][0]['award']['rewardCustody'].update(spendable=True),
                       lambda v: v['rows'][1]['final'].update(sourceBlock=h(101)),
                       lambda v: v['rows'][1]['budget'].update(budget=v['rows'][0]['budget']['budget']),
                       lambda v: v['rows'][1]['budget'].update(consumed=1),
                       lambda v: v['rows'][1]['final'].update(finalId=h(1400)),
                       lambda v: v['rows'][1]['court'][0].update(id=h(1800))):
            data = cohort()
            for peer in data['nodes']:
                change(peer['view'])
            with self.assertRaises(ValueError):
                dag.measure(data)


if __name__ == '__main__':
    unittest.main()
