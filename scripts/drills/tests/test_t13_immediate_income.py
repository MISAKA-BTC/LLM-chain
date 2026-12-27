"""Synthetic Minimal v2 paid roles, selected source plans and direct Job spends."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest

from test_t13_payment_reuse import MODEL, RUN, ServiceObserver, example, fixtures, h, receipt_bytes, reuse
from test_tb1_service_payments import proof
import test_t13_reinvestment as worker
from t13_market_rewards import settlement


def key(i):
    return bytes.fromhex(h(i))


def opened(aux):
    pre, books = proof({}, aux)
    digest = hashlib.blake2b(pre, key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
    return digest, dict(statePreimage=pre.hex(), rows=[dict(key=k.hex(), value=v.hex())
                                                      for k, v in books['kernel-aux-v32']])


class Immediate(ServiceObserver):
    def __init__(self, index, recipient=h(300), *, paid=1, seats=None, policy=False, backlog=False):
        super().__init__(index, recipient)
        self.first, self.later, self.award, _ = example(paid)
        self.backlog = backlog
        seats = seats or [recipient]
        period = 7 if policy else 0
        link = b'BMR1/QF1/1/'
        bind = link + b'\x0f' + key(130)
        plan = (link + b'\x0a' + key(61) if policy else b'MOE3f') + period.to_bytes(8, 'big')
        data = key(44) + key(22) + struct.pack('<QI', period, len(seats)) + b''.join(map(bytes.fromhex, seats))
        before = {plan: data}
        after = dict(before)
        if policy:
            after[bind] = key(61) + struct.pack('<Q', period)
        root, prior = opened(before)
        post, later = opened(after)
        self.child = h(35) if backlog else h(9020)
        self.roots = {h(901): root, self.child: post}
        self.openings = {h(901): prior, self.child: later}
        self.first['state']['retainedSourceConfirmation'].update(parentRoot=root, profile=h(302))
        self.award['receipt'].update(bftAuthority=h(44), serviceDisposition='allocatedToPayout',
                                      consumedExecSlot=dict(claim=h(130), reservation=h(138)))
        self.award['fundingOutput'].update(sourceDaa='34')
        self.change = hashlib.sha3_512(b'MISAKA/MOE3/service-remainder/v2'+key(1001)+bytes(4)+key(130)).hexdigest()
        self.award['serviceFunding']['remainder'].update(transactionId=self.change, index=0)
        self.award['marketReserveFunding'].update(sourceTransactionId=self.change, sourceIndex=0)
        self.income.update(awardBlock=h(901), allocationRoot=post)
        self.set_share(4)

    def set_share(self, amount):
        body = receipt_bytes(37, False, self.recipient).replace(key(900), key(901))
        body = body.replace(key(700), bytes.fromhex(self.income['allocationRoot']))
        # Replace only the fixed output value and final event value, never bytes inside an id.
        offset = 6*64 + 4
        self.raw = body[:offset] + struct.pack('<Q',amount) + body[offset+8:-8] + struct.pack('<Q',amount)
        part = dict(claim=h(130), work=h(141), awardBlock=h(901), fundingTransactionId=h(1001),
                    fundingIndex=0, serviceSompi=str(amount))
        self.income.update(serviceSompi=str(amount), outputSompi=str(amount), contributions=[part],
                           incomeJournalSha256=hashlib.sha256(self.raw).hexdigest(),
                           incomeId=hashlib.sha3_512(b'MISAKA/autonomous/native-service-income/v1'+self.raw).hexdigest())

    def call(self, method, params=None):
        if method == 'getPalwFenceSchedule' and params['view'] == 'moe3-award':
            assert params['key'] == h(130)
            return dict(available=True, found=True, nowDaa=self.height+1,
                        viewJson=json.dumps(dict(self.award,selectedBlock=h(self.height))))
        if method == 'getPalwStateProof':
            block = params['blockHash']
            assert params['collection'] == 'kernel-aux-v32'
            return dict(**params, available=True, header=dict(hash=block, palwStateRoot=self.roots[block]),
                        **self.openings[block])
        if method == 'getVirtualChainFromBlock':
            assert self.backlog and params['startHash'] == h(901)
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.child,h(9020)])
        result = super().call(method, params)
        if method == 'getBlock':
            block = params['hash']
            header, meta = result['block']['header'], result['block']['verboseData']
            if block == h(902):
                header.update(daaScore=34, blueScore=33)
            if block == h(901):
                meta['selectedParentHash'] = h(902)
            if block == self.child:
                meta['selectedParentHash'] = h(901)
            if block in self.roots:
                header['palwStateRoot'] = self.roots[block]
        return result


def collect(peers):
    return reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=peers[0].recipient)


class Issued(unittest.TestCase):
    def test_first_and_second_cut(self):
        peers = [Immediate(i) for i in range(4)]
        settled = [deepcopy(p.award) for p in peers]
        for p in peers:
            p.award['receipt'].update(marketTerminal=None, grossAtoms='0', lpAtoms='0', minerAtoms='0')
            p.award['marketReserveFunding'] = None
        with self.assertRaises(ValueError):
            settlement(peers[0].first['state'], peers[0].award, MODEL)
        prior = collect(peers)
        origin = prior['observation']['origin']
        self.assertEqual((origin['earnedSompi'],origin['reimbursementSompi']), ('4','1'))
        for peer, award in zip(peers, settled):
            peer.award = award
            settlement(peer.first['state'], award, MODEL)
            peer.height = 100
        with tempfile.TemporaryDirectory() as tmp:
            packet = Path(tmp)/f'resident-job-{h(93)}-2.signed'
            packet.write_bytes(fixtures.PACKET)
            journal = packet.with_name(f'autonomous-income-{h(94)}-1')
            journal.write_bytes(peers[0].raw)
            spent = reuse.collect(peers, RUN, MODEL, h(130), h(2), recipient=h(300), successor=h(230),
                                  previous=prior, packet=packet, income_journal=journal)
        self.assertEqual(spent['observation']['origin'],origin)
        self.assertEqual(spent['observation']['receipt']['directSpend']['offer'],h(231))

    def test_ordered_seats_and_delayed_drain(self):
        peers = [Immediate(i, policy=True, backlog=True, paid=0, seats=[h(300), h(302), h(300)]) for i in range(8)]
        for p in peers:
            p.set_share(3)
        origin = collect(peers)['observation']['origin']
        plan = origin['plan']
        self.assertEqual((plan['policy'], plan['period'], origin['authority']), (h(61), 7, h(44)))
        self.assertEqual([seat['sompi'] for seat in plan['bft']], [2, 1, 1])
        self.assertEqual(plan['acceptingChild']['block'], h(35))
        self.assertEqual((origin['earnedSompi'], origin['reimbursementSompi']), ('3', '0'))

    def test_refund_cap_does_not_increase_earned_income(self):
        for paid in (0, 1, 4, 9):
            with self.subTest(paid=paid):
                origin = collect([Immediate(i, paid=paid) for i in range(4)])['observation']['origin']
                self.assertEqual((origin['earnedSompi'], origin['reimbursementSompi']), ('4', str(min(paid, 4))))

    def test_rehashed_receipts_with_wrong_beneficiary_or_amount(self):
        for seats, value in (([h(300)], 5), ([h(301)], 4), ([h(301), h(300), h(300)], 3)):
            with self.subTest(seats=seats, value=value):
                peers = [Immediate(i, seats=seats) for i in range(4)]
                for peer in peers:
                    peer.set_share(value)
                with self.assertRaisesRegex(ValueError, 'exact earned'):
                    collect(peers)

    def test_unanimous_wrong_origin(self):
        for mutate in (
            lambda p: p.award.update(deferredCustody=p.custody),
            lambda p: p.award.update(fundingEvidence='authenticatedDeferredCustody'),
            lambda p: p.award['receipt'].update(bftAuthority=h(40)),
            lambda p: p.award['receipt'].update(bftPaid=False),
            lambda p: p.award['receipt']['consumedExecSlot'].update(claim=h(131)),
            lambda p: p.award['serviceFunding'].update(applied=False),
            lambda p: p.award['serviceFunding'].update(amountSompi='4'),
            lambda p: p.award['serviceFunding']['remainder'].update(transactionId=h(501)),
            lambda p: p.award['fundingOutput'].update(sourceDaa='33'),
            lambda p: p.first['state']['retainedSourceConfirmation'].update(profile=h(404)),
            lambda p: p.first['state']['retainedSourceConfirmation'].update(parentRoot=h(404)),
        ):
            with self.subTest(line=mutate.__code__.co_firstlineno):
                peers = [Immediate(i, policy=True) for i in range(4)]
                for p in peers:
                    mutate(p)
                with self.assertRaises(ValueError):
                    collect(peers)

    def test_one_peer_lost_source_or_first_child(self):
        for child in (False, True):
            with self.subTest(child=child):
                peers = [Immediate(i, policy=True, backlog=True) for i in range(8)]
                last = peers[-1]
                if child:
                    last.orphan = last.child
                else:
                    last.openings[h(901)]['rows'][0]['value'] = '00'
                with self.assertRaises(ValueError):
                    collect(peers)


class IssuedWorker(worker.WorkerFixture):
    observers = 8
    observer = Immediate

    def income_bytes(self, payer):
        return self.peers[0].raw

    def test_service_output_in_worker_journal(self):
        result = self.verify()
        scope = result['workerRecord']['signedScope']
        self.assertEqual((scope['incomeSompi'], scope['incomeOutputs']), ('8', 2))
        self.assertTrue(scope['pinnedAtBothCheckpoints'])
        self.assertFalse(scope['spendingAuthorized'])
        self.assertEqual(result['unattended'], 'not_checked')
