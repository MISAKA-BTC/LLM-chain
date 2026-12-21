"""Synthetic negative and wire-level tests. No captures, signing or network access."""
from copy import deepcopy
from hashlib import sha256, blake2b, sha3_512
from pathlib import Path
import json
import struct
import tempfile
import unittest
from unittest.mock import patch

import testnet12_tb1_continuous_audit as audit


def h(n):
    return bytes([n]).hex()*64


def sample():
    source = dict(transactionId=h(8), index=3)
    tx = dict(verboseData=dict(transactionId=h(9)), subnetworkId=audit.LIFECYCLE, payload='abcd',
              inputs=[dict(previousOutpoint=source)])
    blocks = []
    for i, blue in enumerate((5, 7, 9), 1):
        ids = [h(10+i)] + ([h(9)] if i == 2 else [])
        blocks.append(dict(header=dict(hash=h(i), daaScore=4, blueScore=blue),
                           verboseData=dict(hash=h(i), selectedParentHash=h(i-1), isChainBlock=True,
                                            transactionIds=ids), transactions=[{}]+([tx] if i == 2 else [])))
    accepted = [dict(acceptingBlockHash=h(i), acceptedTransactionIds=[h(9)] if i == 3 else [])
                for i in (2, 3)]
    return dict(blocks=blocks, acceptedTransactionIds=accepted)


def grant():
    parent = dict(genesis=h(1), payer=h(2), not_before_daa=3, expires_daa=9, maximum_actions=7,
                  maximum_reserved_input_sompi=200)
    child = dict(version=1, genesis=h(1), payer=h(2), operation_policy=h(3), duty_policy=h(4),
                 not_before_daa=4, expires_daa=8, maximum_pending_actions=4,
                 maximum_pending_input_sompi=70, protected_input_sompi=20)
    def signed(terms):
        return dict(terms=terms, verification_key_hex='01'*2592, signature_hex='03'*4627)
    return dict(parent=signed(parent), continuation=signed(child))


def journal(prefix):
    raw = struct.pack('<64s64sI64sIBQQQ64sQQ', bytes.fromhex(h(5)), bytes.fromhex(h(7)),
                      1, bytes.fromhex(h(8)), 3, 0, 2, 20, 600, bytes.fromhex(h(1)), 1, 4)
    pin = struct.pack('<64s64sIQ', bytes.fromhex(h(5)), bytes.fromhex(h(8)), 3, 20)
    return dict(rawHex=raw.hex(), sourcePinHex=pin.hex(), assignment=h(6), childHex=prefix+h(6)+h(5), txid=h(9))


def handover(*, immediate):
    """A selected four-key history with the certificate on the final eligible DAA."""
    from test_testnet12_tb1_isolated_publication import SuccessorTest
    sample = SuccessorTest()
    sample.setUp()
    previous = sample.history['predecessor']
    records = sample.history['records']
    cert, start = records[-2:]
    cert.update(blue=1017, daa=508)
    previous['roleDeadlineExclusiveDaa'] = 509
    opening = bytearray.fromhex(start['payload'])[72:]
    opening[320:384] = bytes(64)
    votes = b''.join(bytes([seat])+bytes([seat+1])*4627 for seat in (0, 1, 3))
    cert['payload'] = (b'TB1HCR01'+opening+votes).hex()
    start['payload'] = start['payload'][:144]+opening.hex()
    previous['successor'].update(
        certificateBlock=cert['selectedBlock'], authority=sample.generation['authority'], resultBlock=h(1),
        evidenceUntilExclusive=1000,
        derivedSchedule=sha3_512(b'MISAKA/TB1/common-role/rolling-schedule/v1'+opening).hexdigest())
    rounds = sample.proposal()['rounds']
    sample.installed['tb1Generation']['rules'].update(
        max_shift=0, blue_after_result=[[x-910 for x in rounds[p]['vssAndFreezeBlue']] for p in audit.pub.PURPOSES],
        daa_after_start=[[rounds[p][k]-509 for k in ('releaseFromDaa', 'deadlineExclusiveDaa')]
                         for p in audit.pub.PURPOSES])
    blocks, groups = [], []

    def append(block, blue, daa, record=None):
        parent = blocks[-1]['header']['hash'] if blocks else h(2)
        if blocks:
            groups.append(dict(acceptingBlockHash=block,
                               acceptedTransactionIds=blocks[-1]['verboseData']['transactionIds'][1:]))
        txs, ids = [{}], [h(90+len(blocks))]
        if record:
            ids.append(record['txid'])
            txs.append(dict(verboseData=dict(transactionId=record['txid']), inputs=[],
                            subnetworkId=audit.LIFECYCLE, payload=record['payload']))
        blocks.append(dict(header=dict(hash=block, blueScore=blue, daaScore=daa),
                           verboseData=dict(hash=block, isChainBlock=True, selectedParentHash=parent, transactionIds=ids),
                           transactions=txs))
        return dict(sink=block, parent=parent, blue=blue, daa=daa, transactions=len(txs))

    append(h(1), 910, 455)
    for r in records[:5]:
        append(r['selectedBlock'], r['blue'], r['daa'], r)
    if not immediate:
        recheck = append(h(4), 1018, 509)
    opened = append(start['selectedBlock'], start['blue'], start['daa'], start)
    append(h(5), 1020, 510)
    return sample, dict(blocks=blocks, acceptedTransactionIds=groups), opened if immediate else recheck


class ContinuousAuditTest(unittest.TestCase):
    def test_certificate_at_predecessor_tip_is_confirmed_by_its_direct_child(self):
        for immediate in (True, False):
            sample, ledger, acceptance = handover(immediate=immediate)
            records = sample.history['records']
            cert, start = records[-2:]
            previous = sample.history['predecessor']

            def inspect(before=cert['selectedBlock'], through=h(5), accepted_at=acceptance):
                return audit.successor(audit.Selected(ledger), sample.manifest, sample.installed,
                                       sample.generation, previous, records, set(), before, through,
                                       accepted_at=accepted_at)

            self.assertEqual(inspect(), sample.proposal())
            if not immediate:
                self.assertEqual(inspect(before=acceptance['sink'], accepted_at=None), sample.proposal())
            for field, bad in (('sink', h(8)), ('parent', h(8)), ('daa', 508), ('blue', 1017), ('transactions', 3)):
                with patch.dict(acceptance, {field: bad}), self.assertRaisesRegex(ValueError, 'acceptance point'):
                    inspect()
            with self.assertRaises(audit.Missing):
                inspect(before=records[3]['selectedBlock'])
            with self.assertRaises(audit.Missing):
                inspect(through=start['selectedBlock'])
            with patch.dict(previous, roleDeadlineExclusiveDaa=508), self.assertRaisesRegex(ValueError, 'deadline'):
                inspect()
            groups = ledger['acceptedTransactionIds']
            with patch.dict(groups[5], acceptedTransactionIds=[]):
                with self.assertRaises(audit.Missing):
                    inspect()
                with patch.dict(groups[6], acceptedTransactionIds=[cert['txid']]), self.assertRaisesRegex(
                        ValueError, 'direct selected child'):
                    inspect()
            altered = cert['payload'][:-9254]+'00'*4627
            with patch.dict(cert, payload=altered), patch.dict(ledger['blocks'][5]['transactions'][1], payload=altered), \
                    self.assertRaisesRegex(ValueError, 'predecessor vote'):
                inspect()

    def test_direct_selected_acceptance_must_be_visible_at_the_observation(self):
        view = sample()
        chain = audit.Selected(view)
        with self.assertRaisesRegex(audit.Missing, 'after observation'):
            chain.carrier(h(9), through=h(2))
        self.assertEqual(chain.carrier(h(9), through=h(3))[0], h(2))
        view['acceptedTransactionIds'][1]['acceptedTransactionIds'] = []
        view['acceptedTransactionIds'][0]['acceptedTransactionIds'] = [h(9)]
        with self.assertRaisesRegex(ValueError, 'direct selected child'):
            audit.Selected(view)

    def test_selected_ledger_rechecks_body_and_acceptance_commitments(self):
        from test_testnet12_tb1_ledger_capture import Capture
        capture = Capture()
        capture.setUp()
        _, ledger = capture.capture()
        audit.check_selected_ledger(ledger)
        with patch.dict(ledger['blocks'][1]['transactions'][0], payload='abcd'), self.assertRaises(ValueError):
            audit.check_selected_ledger(ledger)
        with patch.dict(ledger['acceptedTransactionIds'][0], acceptedTransactionIds=[h(99)]), self.assertRaises(ValueError):
            audit.check_selected_ledger(ledger)

    def test_six_generations_need_eight_complete_observers(self):
        installed = dict(genesis=h(1), consensusParamsId=h(2), consensusScheduleId=h(3))
        fleet = [dict(info=dict(p2pId=str(i), isSynced=True), dag=dict(sink=h(3)),
                      status=dict(genesisHash=h(1), consensusParamsId=h(2), consensusScheduleId=h(3),
                                  importSessionAvailable=True, pruningImportStable=True),
                      ledger=sample(), generations=[{}]*6) for i in range(8)]
        for n in (4, 5):
            with patch.dict(fleet[-1], generations=[{}]*n), self.assertRaisesRegex(audit.Missing, '1 through 6'):
                audit.generations(b'', installed, {}, fleet)
        with self.assertRaisesRegex(audit.Missing, 'eight observers'):
            audit.generations(b'', installed, {}, fleet[:7])
        with patch.dict(fleet[-1]['ledger'], acceptedTransactionIds=[]), self.assertRaisesRegex(ValueError, 'ledger'):
            audit.generations(b'', installed, {}, fleet)

        with patch.dict(fleet[-1]['ledger']['blocks'][0]['verboseData'], isChainBlock=1), \
                self.assertRaisesRegex(ValueError, 'ledger'):
            audit.generations(b'', installed, {}, fleet)
        row = dict(ready=dict(EXEC=dict(readyHolders=[0, 1, 2])))
        self.assertTrue(audit.same_observation(row, deepcopy(row)))
        self.assertFalse(audit.same_observation(row, dict(ready=dict(EXEC=dict(readyHolders=[0, True, 2])))))

    def test_handover_orders_keys_by_selected_blocks_without_reordering_controls(self):
        chain = audit.Selected(sample())
        chain.blocks.update({h(i): dict(header=dict(blueScore=3+2*i)) for i in (4, 5, 6)})
        ordered = [dict(selectedBlock=h(i)) for i in range(1, 7)]
        keys = [ordered[i] for i in (1, 3, 2, 0)]
        row = dict(records=keys+ordered[4:])
        self.assertEqual(audit.ordered_generation(chain, row)['records'], ordered)
        row['records'] = keys + ordered[4:][::-1]
        self.assertNotEqual(audit.ordered_generation(chain, row)['records'], ordered)
        row['records'].pop()
        with self.assertRaises(audit.Missing):
            audit.ordered_generation(chain, row)

    def test_role_freeze_must_match_the_ready_cut_terms_and_original_deadline(self):
        view = sample()
        terms = bytes.fromhex(h(4)+h(5))+struct.pack('<4QI', 6, 10, 12, 50, 8)
        view['blocks'][1]['transactions'][1]['payload'] = b'TB1CRF01'.hex()+h(1)+terms.hex()
        chain = audit.Selected(view)
        paid = set()
        audit.role_freeze(chain, h(2), h(1), terms, 5, h(3), paid)
        self.assertEqual(paid, {h(9)})
        for cut, data, deadline in ((h(3), terms, 5), (h(1), terms[:-1], 5), (h(1), terms, 4)):
            with self.assertRaisesRegex(ValueError, 'ROLE freeze'):
                audit.role_freeze(chain, h(2), cut, data, deadline, h(3), set())
        with self.assertRaises(audit.Missing):
            audit.role_freeze(chain, h(1), h(1), terms, 5, h(3), set())

    def test_split_ready_matches_every_reported_pair_in_all_three_rounds(self):
        for purpose in audit.pub.PURPOSES:
            view = sample()
            # Three dealers with three holders meet the actual quorum. The
            # evidence can span blocks at a repeated DAA and need not be 4x4.
            dealers = [dict(dealer=d, readyHolders=list(range(3)) if d < 3 else [],
                            vssEnd=dict(transcriptRoot=h(40+d), anchor=h(10))) for d in range(4)]
            ready = dict(purpose=purpose, dealers=dealers, roundRef=h(12))
            for block, group in zip(view['blocks'], view['acceptedTransactionIds']):
                block['transactions'] = [{}]
                block['verboseData']['transactionIds'] = [h(80)]
                group['acceptedTransactionIds'] = []
            for i in range(9):
                d, seat = divmod(i, 3)
                tid = h(50+i)
                raw = (b'TB1RDY03'+struct.pack('>I', 64)+bytes.fromhex(h(12))+struct.pack('>II', d, seat)
                       +bytes.fromhex(h(40+d)+h(10))+b'\x01'*4627)
                block = view['blocks'][i%2]
                block['transactions'].append(dict(verboseData=dict(transactionId=tid), subnetworkId=audit.LIFECYCLE,
                                                  payload=raw.hex(), inputs=[]))
                block['verboseData']['transactionIds'].append(tid)
                view['acceptedTransactionIds'][i%2]['acceptedTransactionIds'].append(tid)
            proposal = dict(seats=[dict(index=b) for b in (7, 3, 5, 1)],
                            rounds={p: dict(vssAndFreezeBlue=[1, 2, 3, 4, 7, 9], releaseFromDaa=5)
                                    for p in audit.pub.PURPOSES})
            chain = audit.Selected(view)
            paid = set()
            payers = audit.ready_payments(chain, proposal, ready, h(3), paid)
            self.assertEqual(payers, {h(50+i): (7, 3, 5)[i % 3] for i in range(9)})
            self.assertEqual(paid, {h(50+i) for i in range(9)})
            with patch.dict(proposal['rounds'][purpose], releaseFromDaa=4), self.assertRaisesRegex(ValueError, 'window'):
                audit.ready_payments(chain, proposal, ready, h(3), set())
            with patch.dict(dealers[0]['vssEnd'], transcriptRoot=h(90)), self.assertRaisesRegex(ValueError, 'transcript'):
                audit.ready_payments(chain, proposal, ready, h(3), set())
            chain.accepted.pop(h(53))
            with self.assertRaisesRegex(audit.Missing, 'Ready payment'):
                audit.ready_payments(chain, proposal, ready, h(3), set())

    def test_ready_requires_acceptance_by_its_own_snapshot(self):
        view = sample()
        current = dict(assignment=h(6), keysRegistered=4, startBlock=h(1))
        ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes.fromhex(h(6))+bytes(8)).hexdigest()
        dealers = [dict(dealer=i, readyHolders=[0, 1, 2] if i < 3 else [],
                        vssEnd=dict(transcriptRoot=h(40+i), anchor=h(1))) for i in range(4)]
        ready = dict(selectedTip=h(2), purpose='EXEC', readyCut=h(2), roundRef=ref, dealers=dealers,
                     qualifiedDealers=[0, 1, 2], dealerQuorumMet=True)
        row = dict(committee=dict(currentGeneration=current, selectedTip=h(3)), ready=dict(EXEC=ready))
        proposal = dict(rounds=dict(EXEC=dict(vssAndFreezeBlue=[1, 2, 3, 5, 7, 9], releaseFromDaa=5)))
        view['blocks'][1]['transactions'][1]['payload'] = (
            b'TB1RDY03'+struct.pack('>I', 64)+bytes.fromhex(ref)+struct.pack('>II', 0, 0)
            +bytes.fromhex(h(40)+h(1))+b'\x01'*4627).hex()
        chain = audit.Selected(view)
        # This packet is accepted at the committee tip, after the Ready snapshot.
        with self.assertRaisesRegex(audit.Missing, 'after observation'):
            audit.publication(chain, proposal, [row]*8, 'EXEC', set(), b'')
        with patch.dict(ready, selectedTip=h(3)), self.assertRaisesRegex(audit.Missing, 'missing selected Ready'):
            audit.publication(chain, proposal, [row]*8, 'EXEC', set(), b'')

    def test_continuation_sponsors_and_selected_balance(self):
        seats = [7, 3, 5, 1]
        for number, sponsors in ((1, [7, 3, 5, 1]), (5, [7, 3, 5, 1]), (6, [3, 5, 1, 7]), (7, [5, 1, 7, 3])):
            self.assertEqual([audit.sponsor(dict(generation=number), seats, stage) for stage in range(4)], sponsors)
        view = sample()
        view['blocks'][1]['transactions'][1].update(payload=b'TB1JRD02'.hex()+h(6),
                                                    outputs=[dict(value=18, scriptPublicKey='script')])
        holder = grant()
        roots = [dict(transactionId=h(8), index=i) for i in range(6)]
        holder['parent']['terms'].update(authorized_sources=roots, maximum_fee_per_action_sompi=3,
                                         maximum_total_fees_sompi=5, maximum_signed_bytes=600,
                                         confirmed_change=dict(maximum_outputs=1, maximum_total_sompi=18, maximum_depth=1))
        grant_prefix = audit.mandate(holder, h(1))[2]
        coins = [dict(outpoint=q, utxoEntry=dict(amount=20, scriptPublicKey='script')) for q in roots]
        cycle = dict(assignment=h(6), selectedTip=h(3), configSha256='ab'*32, seat=0, starts=1,
                     interventions=[], retainedBytes=1, unreservedNativeSompi=100, unreservedChangeSompi=18,
                     exposure=dict(pendingActions=0, pendingInputSompi=0, oldestPendingDaa=None,
                                   confirmedFeesSompi=2, remainingLifetimeFeesSompi=3))
        fee_plan = dict(maximum_fee_sompi=3)
        holder['inspected'] = {'common-fees': dict(terms=fee_plan)}
        holder.update(bond=7, initialCoins=coins, selectedUtxos=coins[:3]+coins[4:]+[
            dict(outpoint=dict(transactionId=h(9), index=0), utxoEntry=dict(amount=18, scriptPublicKey='script'))],
            reservations=[journal(grant_prefix)], configSha256=cycle['configSha256'], cycles=[cycle], storageLimitBytes=1)
        duty = dict(assignment=h(6), seats=seats, result=h(1), tip=h(3), keys={}, joint=h(9), payers={h(9): 7},
                    nextKey=(h(12), 3, h(13), h(3)))

        def check():
            return audit.payments(audit.Selected(view), [duty], holder, h(1), set(), set(), {})

        self.assertEqual(check(), 0)
        with patch.dict(fee_plan, maximum_fee_sompi=1), self.assertRaisesRegex(ValueError, 'fee limit'):
            check()
        with patch.dict(duty, payers={h(9): 3}), self.assertRaisesRegex(ValueError, 'joint payment'):
            check()
        with patch.dict(holder, selectedUtxos=coins), self.assertRaisesRegex(ValueError, 'consumed input'):
            check()
        with patch.dict(holder['reservations'][0], assignment=h(13), childHex=grant_prefix+h(13)+h(5)), \
                patch.dict(duty, nextKey=(h(12), 3, h(13), h(1))), self.assertRaisesRegex(ValueError, 'different assignment'):
            check()

    def test_no_public_or_self_declared_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'index.json'
            for index, status in ((dict(unattended=False), 'REJECTED'),
                                  (dict(unattended=True, success=True), 'INCOMPLETE'),
                                  (dict(synthetic=True, success=True), 'REJECTED'),
                                  (dict(schema='tb1-continuous-audit-v1', unattended=True), 'INCOMPLETE')):
                raw = json.dumps(index).encode()
                path.write_bytes(raw)
                result = audit.audit(path, sha256(raw).hexdigest())
                self.assertEqual(result['status'], status)
                self.assertFalse(any(result[k] for k in ('publicAccepted', 'activated', 'signingAuthorized')))
            self.assertEqual(audit.audit(path, '01'*32)['status'], 'REJECTED')
            with patch.object(audit, 'review', return_value=dict(generations=6)):
                result = audit.audit(path, sha256(raw).hexdigest())
                self.assertEqual(result['status'], 'ISOLATED_CONSISTENCY_ONLY')
                self.assertFalse(result['publicAccepted'])

    def test_ambiguous_json_and_escape(self):
        for raw in ('{"a":1,"a":2}', '{"a":1.5}', '{"a":NaN}'):
            with self.assertRaises(ValueError):
                audit.json_bytes(raw)
        with self.assertRaises(ValueError):
            audit.pinned(Path.cwd(), dict(file='../manual', sha256='01'*32))

    def test_blue_gap_daa_plateau_and_pending(self):
        chain = audit.Selected(sample())
        self.assertEqual(chain.carrier(h(9)), (h(2), b'\xab\xcd'))
        prefix = audit.mandate(grant(), h(1))[2]
        record = audit.reservation(journal(prefix), prefix)
        self.assertEqual(record['source'], (h(8), 3))
        before = audit.exposure([record], chain, 7, 10)
        after = audit.exposure([record], chain, 9, 10)
        self.assertEqual(before, dict(pendingActions=1, pendingInputSompi=20, oldestPendingDaa=4,
                                     confirmedFeesSompi=0, remainingLifetimeFeesSompi=8))
        self.assertEqual(after, dict(pendingActions=0, pendingInputSompi=0, oldestPendingDaa=None,
                                    confirmedFeesSompi=2, remainingLifetimeFeesSompi=8))

    def test_source_pin_requires_original_action_outpoint_and_amount(self):
        prefix = audit.mandate(grant(), h(1))[2]
        row = journal(prefix)
        pin = bytearray.fromhex(row.pop('sourcePinHex'))
        with self.assertRaisesRegex(audit.Missing, 'source pin'):
            audit.reservation(row, prefix)
        for index in (0, 64, 128, 132):
            changed = pin.copy()
            changed[index] ^= 1
            with self.assertRaisesRegex(ValueError, 'source pin'):
                audit.reservation(dict(row, sourcePinHex=changed.hex()), prefix)

    def test_double_spend_and_missing_scans(self):
        view = sample()
        body = view['blocks'][1]
        other = deepcopy(body['transactions'][1])
        other['verboseData']['transactionId'] = h(20)
        body['transactions'].append(other)
        body['verboseData']['transactionIds'].append(h(20))
        view['acceptedTransactionIds'][1]['acceptedTransactionIds'].append(h(20))
        with self.assertRaisesRegex(ValueError, 'double spend'):
            audit.Selected(view)
        view = sample()
        view['acceptedTransactionIds'].pop()
        with self.assertRaises(audit.Missing):
            audit.Selected(view)
        view = sample()
        view['blocks'][2]['verboseData']['selectedParentHash'] = h(1)
        with self.assertRaisesRegex(ValueError, 'gap'):
            audit.Selected(view)

    def test_continuation_borsh_and_parent(self):
        holder = grant()
        _, _, prefix = audit.mandate(holder, h(1))
        body = bytes.fromhex('0100'+h(1)+h(2)+h(3)+h(4))+struct.pack('<QQIQQ', 4, 8, 4, 70, 20)
        self.assertEqual(prefix, blake2b(b'MISAKA/TB1/isolated/continuation/v1'+body).hexdigest()+h(3)+h(4))
        with self.assertRaisesRegex(ValueError, 'scope'):
            audit.reservation(dict(journal(prefix), assignment=h(7)), prefix)
        for change in (dict(not_before_daa=2), dict(expires_daa=10), dict(expires_daa=4),
                       dict(maximum_pending_actions=8), dict(protected_input_sompi=70), dict(payer=h(5))):
            with patch.dict(holder['continuation']['terms'], change), self.assertRaises(ValueError):
                audit.mandate(holder, h(1))

    def test_authority_ids_commit_original_horizon_and_sources(self):
        core = dict(genesis=h(1), consensus_params='ab'*32, consensus_schedule='cd'*32,
                    not_before_daa=10, expires_daa=50, drain_until_daa=80)
        duty = dict(core, version=4, profile=h(2), initial_assignment=h(3), initial_authority=h(4),
                    owner=h(5), worker=h(6), channels=[h(7), h(8), h(9)], maximum_successor_generations=6,
                    maximum_bindings=6, maximum_signed_bytes=10**6, maximum_retained_bytes=10**7,
                    maximum_role_exposure_sompi=400, maximum_service_until_daa=50, maximum_evidence_until_daa=80)
        parent = dict(core, version=1, network=h(10), gc2_profile=None, fast_final_profile=None, payer=h(11),
                      change_recipient=h(11), fee_plan=h(12), maximum_actions=40, maximum_fee_per_action_sompi=5,
                      maximum_total_fees_sompi=200, maximum_reserved_input_sompi=1000,
                      maximum_signed_bytes=10**6, maximum_retry_bytes=5*10**6, service_income=None,
                      authorized_sources=[dict(transactionId=h(13), index=i) for i in range(3)],
                      confirmed_change=dict(maximum_depth=12, maximum_outputs=18, maximum_total_sompi=600))
        original = audit.authority_ids(duty, parent)
        self.assertNotEqual(audit.authority_ids(dict(duty, maximum_evidence_until_daa=81), parent), original)
        self.assertNotEqual(audit.authority_ids(duty, dict(parent, expires_daa=51)), original)
        parent['authorized_sources'].reverse()
        self.assertNotEqual(audit.authority_ids(duty, parent), original)

    def test_successor_key_must_match_paying_holder_and_channel_openings(self):
        worker = bytes([9])*2592
        keys = [bytes([i])*2592 for i in (10, 11, 12)]
        channels = [sha3_512(b'MISAKA/TB1/common-role/channel-key/v2'+key).digest() for key in keys]
        duty = dict(worker=blake2b(worker).hexdigest(), channels=[c.hex() for c in channels])
        network = blake2b(struct.pack('<Q', 8)+b'devnet-1'+bytes.fromhex(h(1)),
                          key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
        raw = (b'TB1KEY02'+network+bytes.fromhex(h(7)+h(3)+h(4))+struct.pack('<IB', 2, 1)
               +worker+b''.join(channels)+bytes(2*4627)+b''.join(key+bytes(4627) for key in keys))
        self.assertEqual(len(raw), 33964)
        audit.check_successor_key(raw, h(1), h(7), 2, duty)
        for offset in (8, 72, 264, 269, 2861, 12307, 19526, 26745):
            changed = bytearray(raw)
            changed[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                audit.check_successor_key(bytes(changed), h(1), h(7), 2, duty)
        with patch.dict(duty, channels=duty['channels'][::-1]), self.assertRaises(ValueError):
            audit.check_successor_key(raw, h(1), h(7), 2, duty)

    def test_repetition_needs_longer_and_bounded_replay(self):
        trace = [dict(assignment=h(i)) for i in range(1, 7)]
        trace[-1]['nextKey'] = (h(32), 2, h(7), h(31))
        limits = {i: grant()['continuation']['terms'] for i in range(8)}
        rows = [dict(assignment=h(i), generation=i, releasableCount=0,
                     pendingByBond=[dict(actions=1, sompi=10) for _ in range(8)]) for i in range(1, 8)]
        audit.repetitions([rows[:6], rows], trace, limits)
        with self.assertRaises(audit.Missing):
            audit.repetitions([rows, rows], trace, limits)
        with patch.dict(rows[-1], assignment=h(8)), self.assertRaises(ValueError):
            audit.repetitions([rows[:6], rows], trace, limits)
        with patch.dict(rows[-1], releasableCount=1), self.assertRaises(ValueError):
            audit.repetitions([rows[:6], rows], trace, limits)
        with patch.dict(rows[-1]['pendingByBond'][7], actions=5), self.assertRaises(ValueError):
            audit.repetitions([rows[:6], rows], trace, limits)

    def test_expiry_and_restart_keep_original(self):
        holder = grant()
        prefix = audit.mandate(holder, h(1))[2]
        raw = journal(prefix)
        holder.update(reservations=[raw], configSha256='a1'*32)
        step = dict(reservation=raw, configSha256='a1'*32, newSignatures=[], releasedInputs=[],
                    selectedTip=h(1), stateRoot=h(8), daa=4, importEpoch=1, bootId='a', isSynced=True,
                    signedSha256='b2'*32, sentTxids=[])
        event = dict(txid=h(9), p2pId='a', genesis=h(1), before=step, during=dict(step, isSynced=False),
                     after=dict(step, bootId='b'))
        def run(kind):
            audit.incident(kind, event, audit.Selected(sample()), [], {'a': holder},
                           {h(9): audit.reservation(raw, prefix)})
        run('restart')
        for change in (dict(bootId='a'), dict(stateRoot=h(7)), dict(releasedInputs=['r']),
                       dict(newSignatures=['s']), dict(signedSha256='c3'*32)):
            with patch.dict(event['after'], change), self.assertRaises(ValueError):
                run('restart')
        for name in ('during', 'after'):
            event[name].update(daa=8, error='PolicyExpired')
        run('expired')
        with patch.dict(event['during'], daa=7), self.assertRaises(ValueError):
            run('expired')

    def test_release_and_certificate_quorums(self):
        def batch(seats):
            data = b'TB1REL03'+struct.pack('>I', len(seats))
            for seat in seats:
                message = struct.pack('>I', 64)+bytes.fromhex(h(1)+h(2)+h(3))+struct.pack('>II', seat, 3)
                message += b''.join(struct.pack('>I', i)+bytes(66) for i in range(3))
                data += struct.pack('>I', len(message))+message+b'\x01'*4627
            return data
        audit.check_batch(batch([0, 1, 2]), h(1))
        for seats in ([0, 1], [0, 1, 1], [0, 2, 4]):
            with self.assertRaises(ValueError):
                audit.check_batch(batch(seats), h(1))
        cert = b'TB1HCR01'+bytes(400)+b''.join(bytes([i])+b'\x01'*4627 for i in (0, 2, 3))
        audit.check_votes(cert)
        with self.assertRaises(ValueError):
            audit.check_votes(cert[:-4628]+cert[-9256:-4628])


class DeliveryTest(unittest.TestCase):
    def test_successor_lanes_survive_change(self):
        for n in range(3, 65):
            for lane in range(n):
                expected = 0 if lane < n//2 else 2 if lane >= n-max(1, n//8) else 1
                for i, tag in enumerate([b'TB1VSP03', b'TB1HCR01', b'TB1KEY02']):
                    if i == expected:
                        audit.check_lane(tag, lane, n)
                    else:
                        with self.assertRaises(ValueError):
                            audit.check_lane(tag, lane, n)

    def test_restart_preserves_send_prefix_and_expiry_stops_retries(self):
        raw = b'fixture bytes'
        send = blake2b(raw).hexdigest()
        def step(times, sent):
            return dict(signedBorshHex=raw.hex(), signedSha256=sha256(raw).hexdigest(), sendId=send,
                        sentTxids=[h(1)] if sent else [], sendJournal=[
                            dict(id=send, index=i, leHex=struct.pack('<Q', at).hex()) for i, at in enumerate(times)])
        event = dict(kind='restart', before=step([100], True), during=step([100], False),
                     after=step([100, 1100], True))
        audit.check_delivery(event, raw)
        for times in ([], [100], [100, 1099], [101, 1101], [100, 1100, 3099], [100,1100,3100,7100,15100,31100]):
            with patch.dict(event, after=step(times, True)), self.assertRaises(ValueError):
                audit.check_delivery(event, raw)
        with patch.dict(event['during'], signedBorshHex='dead'), self.assertRaises(ValueError):
            audit.check_delivery(event, raw)
        with self.assertRaises(ValueError):
            audit.check_delivery(event, raw+b'foreign')
        event['kind'] = 'expired'
        with self.assertRaises(ValueError):
            audit.check_delivery(event, raw)
        event['after'] = step([100], False)
        audit.check_delivery(event, raw)


if __name__ == '__main__':
    unittest.main()
