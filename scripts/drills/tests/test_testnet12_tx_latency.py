"""Synthetic boundary cases. None of these fixtures qualifies a network."""
import copy
import random
import json
import tempfile
from pathlib import Path
from struct import pack
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_tx_latency import SECOND as S, attach_logs, evaluate, trade_amounts


def h(i):
    return f'{i:0128x}'


def fixture():
    common = dict(startNs=100*S, endNs=120*S)
    run = dict(**common, run=h(11), genesis=h(12), params='f'*64, profile=h(13), anchor=h(1), through=h(3),
               evidenceEndNs=701*S, clock='same-host-monotonic-ns', accelerated=False, manual=False,
               forcedTicket=False, dummyBlocks=False,
               generated=[dict(block=h(4), ns=105*S, algo=10, kind='execTx', work='a'*124+'0000', slot=7, round=2, permitIndex=0),
                          dict(block=h(2), ns=109*S, algo=6, kind='palw'),
                          dict(block=h(5), ns=119*S, algo=10, kind='execTx', work='a'*124+'0001', slot=8, round=3, permitIndex=0),
                          dict(block=h(3), ns=120*S, algo=6, kind='palw')],
               orders=[dict(tx=h(7+i), side=side, owner=h(22), model=h(23), submittedNs=(100+10*i)*S,
                            filledAtoms=4, reserveDelta=9400) for i, side in enumerate(('buy', 'sell'))],
               withdrawals=[dict(request=h(35), source=h(36), lockTx=h(109), destination='dedicated', sompi=100, submittedNs=100*S,
                                 protection={str(i): dict(prefix=h(82), sourceProtectedNs=99*S, requestProtectedNs=690*S,
                                                          safetyFault=False, openHolds=[]) for i in range(4)})],
               payments=[dict(payment=h(38), index=1, request=h(35), source=h(36), destination='dedicated', sompi=100,
                              kind='lmcPaid', prefix=h(82), paidNs=699*S)],
               models=[dict(model=h(i), **common) for i in (23, 24)],
               duties=[dict(duty=h(40+i), kind=k, originalDeadlineDaa=17, completedDaa=17, **common)
                       for i, k in enumerate(('gc2', 'court'))],
               audit=dict(unexplainedOutflowSompi=0, doublePayments=0, prematurePayouts=0, deadlineViolations=0,
                          recoveryMarketBlocks=0, unauthorizedPermits=0))
    roots = dict(utxo=h(51), market=h(52), evm=h(53))
    run['faults'] = dict(reorg=dict(oldTip=h(60), newTip=h(82), orphanPayments=[], replayedRoots=roots.copy(), canonicalRoots=roots),
                         doubleSpend=dict(sourceTx=h(64), sourceIndex=0, attempts=[h(65), h(66)], accepted=[h(65)], payments=[h(68)]),
                         exhausted=dict(available=0, consumed=0, recoveryCredits=0, marketSubstitution=False,
                                        startNs=121*S, resumeNs=161*S, emptyTip=h(81), reservedTip=h(82),
                                        resumedTip=h(83), newClaim=h(85)))
    prefix = b'MOE3AM01'+bytes.fromhex(h(12)+h(23))+pack('<BQ', 0, 20)
    trace = dict(run=h(11), history=[dict(block=h(i), daa=i, algo=6, role='palw', blockKind='REAL') for i in (1, 2, 3)],
                 accepted=[dict(acceptingBlockHash=h(i), acceptedTransactionIds=[h(i+5)]) for i in (2, 3)],
                 heads={h(i): [dict(block=h(i+2), kind='execTx', round=i, permitIndex=0)] for i in (2, 3)},
                 orderSources={h(7): h(4), h(8): h(5)},
                 orders={h(7): (prefix+pack('<BQ', 0, 10000)+bytes(20)).hex(),
                         h(8): (prefix+pack('<BQQQ', 1, 4, 0, 8836)).hex()})
    trace['schedule'] = {str(7+i): dict(generation=1, round=1, state=dict(
        scheduleId=h(100), freezeBlock=h(101), creditSet=h(102), reservation=h(103), allocationPolicy=h(104),
        firstSlot=7, endSlotExclusive=9, eligible=True, assignment=['a'*124+f'{i:04x}', 'Transactions'])) for i in range(2)}
    trace['history'].extend(dict(block=h(i), daa=i, algo=6, role='palw', blockKind='REAL') for i in (81, 82, 83))
    trace['history'].append(dict(block=h(87), daa=87, algo=6, role='palw', blockKind='REAL'))
    trace['accepted'].extend(dict(acceptingBlockHash=h(n), acceptedTransactionIds=ids) for n, ids in
                             [(81, [h(65), h(68)]), (82, [h(109)]), (83, []), (87, [h(38)])])
    trace['destinationOutputs'] = {'dedicated': [dict(tx=h(38), index=1, block=h(87), sompi=100)]}
    trace['branchChanges'] = {h(60): dict(removed=[h(60)], added=[h(82), h(83), h(87)])}
    trace['conflictInput'] = dict(transactionId=h(64), index=0)
    trace['conflictSpends'] = [dict(tx=h(65), block=h(81))]
    trace['heads'][h(83)] = [dict(block=h(84), kind='execTx', round=4, permitIndex=0)]
    reports = []
    for i in range(4):
        samples = []
        for block, at in ((1, 99), (2, 110), (3, 120), (3, 690), (3, 700), (3, 701)):
            budget = dict(budget='a'*124+'ffff', finalId=h(20), issued=100, issuedDaa=1, expiryDaa=20, provisional=True,
                          consumed=block-1, reserved=3-block, unreserved=98, invalidated=0, expired=0)
            position = dict(model=h(23), owner=h(22), root=h(70+block), balanceAtoms=4 if block == 2 else 0,
                            seedFloorSompi=100, realSompi=9500 if block == 2 else 100, virtualSompi=234900,
                            inventoryAtoms=100 if block == 2 else 104, holderAtoms=4 if block == 2 else 0,
                            issuedAtoms=104, retiredAtoms=0, nextNonce=0, creator='registered',
                            tradingAuthorized=True, payeesAdmitted=True)
            out = dict(outpoint=dict(transactionId=h(38), index=1), utxoEntry=dict(amount=100, isCoinbase=False),
                       address='dedicated')
            samples.append(dict(node=str(i), epoch=1, tip=h(block), daa=block, budgets={h(19): budget}, position=position,
                                readStartedNs=at*S-1, observedMonotonicNs=at*S, missing={}, genesis=h(12), params=run['params'],
                                destinations={'dedicated': [out] if at >= 700 else []},
                                settlement=dict(profile=h(13), status='provisional', settled=dict(block=h(82), root=h(39)) if at >= 690 else None)))
        for sample in samples[:3]:
            sample['inventory'] = dict(point=sample['tip'], profile=h(13), claims=[h(19)])
        suffix = []
        for tip, at in [(81, 121), (82, 150), (83, 161)]:
            sample = copy.deepcopy(samples[2])
            sample.update(tip=h(tip), daa=tip, readStartedNs=at*S-1, observedMonotonicNs=at*S,
                          inventory=dict(point=h(tip), profile=h(13), claims=[h(85)] if tip >= 82 else []))
            sample['budgets'][h(19)].update(unreserved=0, expired=98)
            if tip >= 82:
                sample['budgets'][h(85)] = dict(budget='b'*124+'ffff', finalId=h(86), issued=100,
                    issuedDaa=82, expiryDaa=102, provisional=True, consumed=tip-82, reserved=83-tip,
                    unreserved=99, invalidated=0, expired=0)
            suffix.append(sample)
        for sample in samples[3:]:
            sample.update(tip=h(83), daa=83, inventory=suffix[-1]['inventory'], budgets=suffix[-1]['budgets'])
        for sample in samples[-2:]:
            sample.update(tip=h(87), daa=87, inventory=dict(point=h(87), profile=h(13), claims=[h(85)]))
        orphan = copy.deepcopy(suffix[0])
        orphan.update(tip=h(60), readStartedNs=130*S-1, observedMonotonicNs=130*S)
        orphan['inventory']['point'] = h(60)
        samples[3:3] = [suffix[0], orphan, *suffix[1:]]
        reports.append(dict(samples=samples, latency=copy.deepcopy(trace), start=h(1), tip=h(87)))
    return run, reports


class LatencyTests(unittest.TestCase):
    def test_four_observers_require_an_unmixed_complete_capture(self):
        from testnet12_tx_observations import collect_four
        from threading import Barrier
        run, reports = fixture()
        ready = Barrier(4, timeout=5)
        def observe(i):
            ready.wait()
            return reports[i]
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp) / 'capture'
            self.assertEqual(collect_four(range(4), d, observe)['qualifyingRuns'], 0)
            saved = [json.loads((d / f'node{i}.json').read_bytes()) for i in range(4)]
            self.assertFalse(evaluate(run, saved)['errors'])
            with self.assertRaises(FileExistsError):
                collect_four(range(4), d, observe)
            reports[3] = reports[0]
            with self.assertRaises(ValueError):
                collect_four(range(4), d / 'duplicate', observe)
            self.assertFalse((d / 'duplicate' / 'captured.json').exists())

    def test_selected_retained_assignments(self):
        from testnet12_tx_observations import retained_assignments
        _, reports = fixture()
        schedule = reports[0]['latency']['schedule']
        last = reports[0]['samples'][-1]
        class Rpc:
            def call(self, method, request):
                point, generation, rnd, slot = request['key'].split('/')
                doc = dict(point=point, slot=int(slot), **schedule[slot])
                return dict(available=True, found=True, nowDaa=last['daa'], viewJson=json.dumps(doc))
        plan = [dict(generation=1, round=1, slot=i) for i in (7, 8)]
        self.assertEqual(retained_assignments(Rpc(), last, plan), schedule)
        for bad in (plan*2, [dict(plan[0], generation=2)], [dict(plan[0], round=2)]):
            with self.assertRaises(ValueError):
                retained_assignments(Rpc(), last, bad)

    def test_raw_producer_and_cli_logs_take_first_attempt(self):
        run, reports = fixture()
        lines = ['[INFO ] TX09_GENERATED ' + json.dumps(r) for r in run.pop('generated')]
        for phase, tx, ns in [('request', None, 100*S), ('lock', h(109), 101*S), ('payout', h(38), 699*S)]:
            lines.append('TX09_PAYOUT ' + json.dumps(dict(request=h(35), source=h(36), phase=phase, tx=tx, ns=ns,
                                                        genesis=run['genesis'], sompi='100')))
        for order in run['orders']:
            ns = order.pop('submittedNs')
            for t in (ns+1, ns):
                lines.append('TX09_ORDER ' + json.dumps(dict(tx=order['tx'], submittedNs=t)))
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'session.log'
            path.write_text('\n'.join(lines))
            result = evaluate(attach_logs(run, [path]), reports)
            self.assertEqual(result['elapsedNs']['buy'], 10*S)
            self.assertEqual(result['errors'], {})
            self.assertEqual(result['tradeQuotes'][h(8)], dict(atoms=4, grossSompi=9400, burnSompi=470,
                                                               registrantSompi=94, netSompi=8836))
            with self.assertRaises(ValueError):
                attach_logs(run, [path, path])
            for bad in (lines + [lines[4]], [l for l in lines if '"phase": "request"' not in l],
                        [l.replace('"sompi": "100"', '"sompi": "101"') for l in lines]):
                path.write_text('\n'.join(bad))
                with self.assertRaises(ValueError):
                    attach_logs(run, [path])
            path.write_text('\n'.join(lines[:-2]))
            with self.assertRaises(ValueError):
                attach_logs(run, [path])

    def test_child_permit_and_producer_kind(self):
        for bad in (dict(work='a'*124+'0000'), dict(work='a'*124+'0064'), dict(round=2), dict(slot=7), dict(permitIndex=1),
                    dict(algo=6), dict(kind='heartbeat')):
            run, reports = fixture()
            run['generated'][2].update(bad)
            self.assertIn('generation', evaluate(run, reports)['errors'], bad)
        run, reports = fixture()
        for report in reports:
            report['latency']['schedule']['7']['state']['assignment'][1] = 'Slice'
        self.assertIn('generation', evaluate(run, reports)['errors'])
        for kind in ('FALLBACK', 'LEGACY_FLOOR', ''):
            run, reports = fixture()
            for report in reports:
                report['latency']['history'][1]['blockKind'] = kind
            with self.assertRaises(ValueError):
                evaluate(run, reports)

    def test_inclusive_boundaries_and_no_automatic_release(self):
        result = evaluate(*fixture())
        self.assertEqual(result['errors'], {})
        self.assertEqual(result['orderPhases'][h(7)], dict(carrier=h(4), acceptedIn=h(2),
                         submissionToGenerationNs=5*S, generationToFirstReadNs=5*S, firstToLastReadNs=0))
        self.assertEqual(result['elapsedNs'], dict(generation=10*S, buy=10*S, sell=10*S, withdrawal=600*S))
        self.assertEqual(result['limitsNs'], dict(generation=10*S, buy=10*S, sell=10*S, withdrawal=600*S))
        self.assertEqual(result['withdrawalPhases'][h(35)], dict(requestToProtectedNs=590*S, protectedToPaymentNs=9*S,
                         paymentToLastReadNs=S, totalNs=600*S))
        self.assertEqual(result['exceeded'], [])
        self.assertEqual(result['recoveryNs'], 40*S)
        self.assertEqual(result['recoveryPhases'], dict(totalNs=40*S, exhaustionToReservationNs=29*S,
                                                       reservationToFirstUseNs=11*S))
        self.assertEqual(result['qualifyingRuns'], 0)

    def test_position_rejects_paid_gross_as_net_and_unbalanced_inventory(self):
        for field, value in [('minimum', 8837), ('inventoryAtoms', 99), ('holderAtoms', 5),
                             ('creator', 'genesis'), ('virtualSompi', 200000), ('payeesAdmitted', False)]:
            run, reports = fixture()
            for report in reports:
                if field == 'minimum':
                    orders = report['latency']['orders']
                    orders[h(8)] = orders[h(8)][:-16] + pack('<Q', value).hex()
                else:
                    for row in report['samples']:
                        if row['tip'] == h(2) or field in ('creator', 'virtualSompi', 'payeesAdmitted'):
                            row['position'][field] = value
            self.assertIn('position', evaluate(run, reports)['errors'], field)

    def test_fill_conservation_over_deterministic_rounding_boundaries(self):
        rng = random.Random(34002)
        for creator in ('genesis', 'registered'):
            for amount in (99, 100, 101, *[rng.randrange(100, 10**8) for _ in range(64)]):
                before = dict(inventoryAtoms=10**10, balanceAtoms=0, holderAtoms=0,
                              issuedAtoms=10**10, retiredAtoms=0, virtualSompi=1000,
                              seedFloorSompi=1, realSompi=10**8, creator=creator, nextNonce=0,
                              tradingAuthorized=True, payeesAdmitted=True)
                # Compute post-fill inventory from ceil(k / new_reserve).
                reserve = before['realSompi'] + before['virtualSompi']
                added = amount - amount // 20 - (amount // 100 if creator == 'registered' else 0)
                left = -(-(reserve * before['inventoryAtoms']) // (reserve + added))
                held = before['issuedAtoms'] - left
                after = dict(before, inventoryAtoms=left, balanceAtoms=held, holderAtoms=held,
                             realSompi=before['realSompi'] + added)
                wire = bytes(146) + pack('<Q', amount) + held.to_bytes(16, 'little')
                result = trade_amounts(before, after, wire, 'buy')
                self.assertEqual(result['burnSompi'] + result['registrantSompi'] + result['netSompi'], amount)
                self.assertEqual(result['atoms'], held)
                with self.assertRaises(ValueError):
                    trade_amounts(before, dict(after, realSompi=after['realSompi']+1), wire, 'buy')

    def test_protection_and_release_latency_have_independent_results(self):
        for offset, target in ((0, 'WITHIN_TARGET'), (1, 'EXCEEDED')):
            run, reports = fixture()
            reports[2]['samples'][-2]['observedMonotonicNs'] += offset
            result = evaluate(run, reports)
            self.assertEqual(result['withdrawalTargetStatus'], target)
            self.assertEqual(result['tx09EvidenceStatus'], 'PENDING_INDEPENDENT_REVIEW')
            self.assertEqual(result['status'] == 'BLOCKED', bool(offset))
            run['withdrawals'][0]['protection']['1']['openHolds'] = ['court']
            blocked = evaluate(run, reports)
            self.assertEqual(blocked['withdrawalTargetStatus'], 'UNOBSERVED')
            self.assertEqual(blocked['tx09EvidenceStatus'], 'BLOCKED')
            self.assertEqual(blocked['qualifyingRuns'], 0)

    def test_one_ns_over_maximum_and_slowest_node(self):
        run, reports = fixture()
        run['generated'][2]['ns'] += 1
        run['orders'][1]['submittedNs'] -= 1
        reports[3]['samples'][1]['observedMonotonicNs'] += 1
        reports[2]['samples'][-2]['observedMonotonicNs'] += 1
        result = evaluate(run, reports)
        self.assertEqual(set(result['exceeded']), {'generation', 'buy', 'sell', 'withdrawal'})
        self.assertEqual(result['elapsedNs']['withdrawal'], 600*S+1)
        run, reports = fixture()
        reports[2]['samples'][-2]['observedMonotonicNs'] += 1
        result = evaluate(run, reports)
        self.assertEqual((result['errors'], result['exceeded']), ({}, ['withdrawal']))
        self.assertEqual(result['status'], 'BLOCKED')
        self.assertEqual(result['elapsedNs']['withdrawal'], 600*S+1)

    def test_selected_payout_must_follow_a_protected_lock_on_every_node(self):
        for case in ('absent', 'beforeLock', 'atPayment', 'futureTip', 'orphanTip', 'differentLock',
                     'duplicateLock', 'duplicatePayment', 'missingAcceptance', 'missingLock'):
            with self.subTest(case=case):
                run, reports = fixture()
                trace = reports[-1]['latency']
                accepted = trace['accepted']
                if case in ('absent', 'beforeLock', 'atPayment'):
                    prefix = h(dict(absent=37, beforeLock=81, atPayment=87)[case])
                    run['payments'][0]['prefix'] = prefix
                    for proof in run['withdrawals'][0]['protection'].values():
                        proof['prefix'] = prefix
                    for report in reports:
                        for sample in report['samples'][-3:]:
                            sample['settlement']['settled']['block'] = prefix
                elif case in ('futureTip', 'orphanTip'):
                    reports[-1]['samples'][-3]['tip'] = h(87 if case == 'futureTip' else 60)
                elif case == 'differentLock':
                    accepted[2]['acceptedTransactionIds'].append(accepted[3]['acceptedTransactionIds'].pop())
                elif case == 'duplicateLock':
                    accepted[3]['acceptedTransactionIds'].append(h(109))
                elif case == 'duplicatePayment':
                    accepted[-1]['acceptedTransactionIds'].append(h(38))
                elif case == 'missingAcceptance':
                    accepted.pop(4)
                else:
                    del run['withdrawals'][0]['lockTx']
                result = evaluate(run, reports)
                self.assertIn('withdrawal', result['errors'])
                self.assertEqual(result['tx09EvidenceStatus'], 'BLOCKED')

    def test_lost_protection_cannot_use_an_earlier_good_read(self):
        run, reports = fixture()
        sample = copy.deepcopy(reports[1]['samples'][-3])
        sample.update(readStartedNs=695*S-1, observedMonotonicNs=695*S)
        sample['settlement']['settled'] = None
        reports[1]['samples'].insert(-2, sample)
        self.assertIn('withdrawal', evaluate(run, reports)['errors'])

    def test_receipt_is_not_payment_and_output_is_unique(self):
        for change in ('receipt', 'duplicate', 'missing', 'held', 'early', 'mismatch', 'root'):
            run, reports = fixture()
            outputs = reports[3]['samples'][-1]['destinations']['dedicated']
            if change == 'root':
                reports[1]['samples'][-3]['settlement']['settled']['root'] = h(77)
            if change == 'receipt':
                run['payments'][0]['kind'] = 'isolatedReceipt'
            if change == 'duplicate':
                outputs.append(outputs[0])
            if change == 'missing':
                outputs.clear()
            if change == 'held':
                run['withdrawals'][0]['protection']['1']['openHolds'] = ['court']
            if change == 'early':
                run['payments'][0]['paidNs'] = 689*S
            if change == 'mismatch':
                outputs[0]['utxoEntry']['amount'] += 1
            self.assertIn('withdrawal', evaluate(run, reports)['errors'], change)

    def test_exhaustion_requires_observed_zero_and_new_selected_consumption(self):
        for change in ('omitted', 'notEmpty', 'stale', 'noUse', 'noCarrier', 'wrongClock'):
            run, reports = fixture()
            report = reports[-1]
            a, _, b, c = report['samples'][3:7]
            if change == 'omitted':
                a['inventory']['claims'] = [h(99)]
            if change == 'notEmpty':
                a['budgets'][h(19)].update(reserved=1, expired=97)
            if change == 'stale':
                b['budgets'][h(85)]['finalId'] = h(20)
            if change == 'noUse':
                c['budgets'][h(85)].update(consumed=0, reserved=1)
            if change == 'noCarrier':
                report['latency']['heads'][h(83)] = []
            if change == 'wrongClock':
                run['faults']['exhausted']['resumeNs'] -= 1
            self.assertIn('safety', evaluate(run, reports)['errors'], change)

    def test_selected_suffix_finds_transient_payout_and_unreported_spend(self):
        for field, section in [('conflictSpends', 'safety'), ('destinationOutputs', 'withdrawal')]:
            run, reports = fixture()
            for report in reports:
                rows = report['latency'][field]
                if section == 'withdrawal':
                    rows = rows['dedicated']
                rows.append(dict(rows[0], tx=h(66)))
            self.assertIn(section, evaluate(run, reports)['errors'])

    def test_workload_during_idle_gap_does_not_cover_a_fill(self):
        run, reports = fixture()
        run['duties'][0].update(startNs=106*S, endNs=119*S)
        self.assertIn('safety', evaluate(run, reports)['errors'])

    def test_reorg_report_without_observed_disconnection_is_incomplete(self):
        run, reports = fixture()
        for report in reports:
            report['latency']['branchChanges'].clear()
        self.assertIn('safety', evaluate(run, reports)['errors'])

    def test_safety_and_competition(self):
        run, reports = fixture()
        run['faults']['reorg']['orphanPayments'] = [h(88)]
        run['faults']['doubleSpend']['accepted'] = [h(65), h(66)]
        run['audit'].update(doublePayments=1, deadlineViolations=1)
        result = evaluate(run, reports)
        self.assertEqual(result['status'], 'BLOCKED')
        self.assertEqual(set(result['faultErrors']), {'auditAndLoad', 'reorg', 'doubleSpend'})
        self.assertIn('deadlineViolations', result['errors']['safety'])
        self.assertEqual(result['recoveryNs'], 40*S)
        for change in ('reorg', 'conflict', 'recovery', 'deadline', 'model', 'loss'):
            run, reports = fixture()
            if change == 'reorg':
                run['faults']['reorg']['replayedRoots']['market'] = h(88)
            if change == 'conflict':
                run['faults']['doubleSpend']['accepted'].append(h(66))
            if change == 'recovery':
                run['faults']['exhausted']['recoveryCredits'] = 1
            if change == 'deadline':
                run['duties'][1]['completedDaa'] += 1
            if change == 'model':
                run['models'][1]['startNs'] = 121*S
            if change == 'loss':
                run['audit']['unexplainedOutflowSompi'] = 1
            self.assertIn('safety', evaluate(run, reports)['errors'], change)

    def test_excludes_recovery_stale_budget_and_unbound_orders(self):
        for change in ('slice', 'final', 'unfilled', 'side', 'wrongSource', 'missing'):
            run, reports = fixture()
            if change == 'final':
                run['generated'][0]['work'] = h(77)
            if change == 'unfilled':
                run['orders'][1]['filledAtoms'] = 1
            for report in reports:
                if change == 'slice':
                    report['latency']['heads'][h(2)][0]['kind'] = 'slice'
                if change == 'side':
                    report['latency']['orders'][h(7)] = report['latency']['orders'][h(8)]
                if change == 'wrongSource':
                    report['latency']['orderSources'][h(7)] = h(5)
                if change == 'missing':
                    report['latency']['accepted'][0]['acceptedTransactionIds'] = []
            self.assertEqual(evaluate(run, reports)['status'], 'BLOCKED', change)

    def test_rejects_clock_and_incomplete_observations(self):
        for change in ('clock', 'duplicate', 'gap', 'heartbeat', 'base', 'reused', 'safetyStop'):
            run, reports = fixture()
            if change == 'clock':
                run['accelerated'] = True
            if change == 'duplicate':
                reports[-1] = reports[0]
            if change == 'gap':
                reports[0]['samples'].pop(1)
            if change in ('heartbeat', 'base'):
                reports[0]['latency']['history'][1].update(role=change, algo=8 if change == 'heartbeat' else 1)
            if change == 'reused':
                reports[0]['samples'][1]['budgets'][h(19)]['consumed'] += 1
            if change == 'safetyStop':
                reports[0]['samples'][1]['settlement']['status'] = change
            with self.assertRaises(ValueError, msg=change):
                evaluate(run, reports)
