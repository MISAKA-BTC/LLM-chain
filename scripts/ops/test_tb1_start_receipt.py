"""Synthetic kernel-aux openings. No network, keys, or model work."""
from copy import deepcopy
from hashlib import blake2b, sha3_512
from itertools import product
from struct import pack
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_isolated_publication as publication
import testnet12_tb1_start_receipt as restart
from tb1_common_recovery_request import generation_rule_id


def word(i):
    return bytes([i])*64


def digest(domain, data):
    return sha3_512(domain+data).digest()


def index(*keys):
    return pack('<I', len(keys))+b''.join(sorted(keys))


def proof(key, rows):
    aux = blake2b(key=b'misaka-palw/kernel-route/aux-root/v1')
    aux.update(pack('<Q', len(rows)))
    data = []
    for k, v in sorted(rows.items()):
        tagged = pack('<BI', 212, len(k))+k
        data.append(dict(key=tagged.hex(), value=v.hex()))
        aux.update(tagged+pack('<I', len(v))+v)
    state = b'kernel-route/v1'+bytes(64)+aux.digest()
    root = blake2b(state, key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
    return dict(available=True, blockHash=key, header=dict(palwStateRoot=root), statePreimage=state.hex(),
                rows=data, collection='kernel-aux-v32')


class Boundaries(TestCase):
    def test_exact_half_open_windows_and_gaps(self):
        for a, b, c in product(range(6), repeat=3):
            for tick in range(4, 12):
                valid = 0 < a <= b < c
                if valid and (tick in range(5, 5+a) or tick in range(5+b, 5+c)):
                    self.assertEqual(restart.classify(5, (a,b,c), tick), 'normal' if tick < 5+a else 'recovery')
                else:
                    with self.assertRaises(ValueError):
                        restart.classify(5, (a,b,c), tick)

    def test_overflow_and_bool(self):
        for args in [(True, (1,2,3), 1), (0, (True,2,3), 0), (1, (1,2,3), True),
                     (2**64-3, (1,1,3), 2**64-3), (1, (1,2,3), 2**64)]:
            with self.assertRaises(ValueError):
                restart.classify(*args)


class SelectedStart(TestCase):
    def setUp(self):
        fixture = publication.SuccessorTest()
        fixture.setUp()
        self.native, self.current = fixture.installed, fixture.generation
        self.prior, self.records = fixture.history['predecessor'], fixture.history['records']
        self.prior['authority'] = word(8).hex()
        self.owner = word(8)
        self.source, self.target = word(51), word(68)
        self.new_round = bytes.fromhex(self.current['roleRound'])
        self.info = self.prior['successor']
        rules = dict(prior_params='01'*32, prior_schedule='02'*32, genesis=self.native['genesis'],
                     activation_daa=141, blue_after_result=[[10,20,30,40,50,60], [10,20,30,40,50,70],
                     [21,32,43,54,65,83]], daa_after_start=[[192,200],[200,208],[312,320]],
                     max_shift=15, receipt_calendar=True)
        calendar = bytes.fromhex(generation_rule_id(rules))
        rules.update(restart=dict(normal_until_offset=4, from_offset=8, until_offset=10))
        self.native['tb1Generation'] = dict(id=generation_rule_id(rules), rules=rules)
        cert, start = self.records[-2:]
        self.cert_id, self.start_id = (bytes.fromhex(row['selectedBlock']) for row in (cert,start))
        opening = bytes.fromhex(start['payload'])[72:][:320]+bytes(64)+pack('<QQ', 0, 368)
        packet = b'TB1HCR01'+opening+b''.join(bytes([i])+bytes([i+1])*4627 for i in (0,1,3))
        cert['payload'] = packet.hex()
        old_round = bytes.fromhex(self.prior['roleRound'])
        start.update(payload=(b'TB1CHO01'+old_round+opening).hex(), daa=517)
        schedule = digest(b'MISAKA/TB1/common-role/rolling-schedule/v1', opening)
        self.policy = bytes.fromhex(self.native['capacityPolicy'])
        keys, seats = [], []
        for i, r in enumerate(self.records[:4]):
            registration = bytes.fromhex(r['payload'])
            signing = bytes([i+9])*2592
            channels = word(20+i)+word(30+i)+word(40+i)
            r['payload'] = (registration[:269]+signing+channels+registration[3053:]).hex()
            seat = registration[136:268]
            seats.append(seat)
            keys.append(digest(b'MISAKA/TB1/successor-duty-keys/v1',
                               registration[8:72]+bytes([i])+seat+signing+channels))
        epoch = pack('<Q', 2)
        role = word(12)
        stmt = (word(17)+self.policy+self.owner+self.source+old_round+self.target+role+epoch+
                b''.join(keys)+word(13)+schedule+pack('<Q',485))
        auth = digest(b'MISAKA/TB1/common-duty/cohort-identity/v1', stmt)
        self.info.update(derivedSchedule=schedule.hex(), certificateBlock=self.cert_id.hex(),
                         authority=auth.hex(), commitment=generation_rule_id(rules))
        self.current.update(authority=auth.hex())
        self.proposal = fixture.proposal()
        once = digest(b'MISAKA/TB1/selected-generation/start-once/v1', word(17)+self.source+role+epoch)
        self.key = b'TB1RST01'+once
        self.prefix = self.target+auth+self.cert_id+calendar+pack('<5QB', 4,8,10,509,461,11)
        self.capacity = restart.CAPACITY+self.target
        self.receipt = restart.HANDOVER+self.new_round
        self.certificate = b'TB1CCP01'+self.target
        before = {restart.ACTIVE:index(self.source), b'TB1COA01'+self.source:self.owner}
        held = {**before, self.key:self.prefix+bytes(72), self.certificate:pack('<I',len(stmt+packet))+stmt+packet,
                b'TB1COA01'+self.target:auth, b'TB1CES01'+self.owner:self.target+auth+self.cert_id}
        roster = digest(b'MISAKA/TB1/common-role/selected-roster/v1', b''.join(seats))
        plan = word(23)+roster+opening[:320]+word(33)
        spent = {**held, self.key:self.prefix+self.start_id+pack('<Q',517),
                 restart.ACTIVE:index(self.target), restart.CURRENT:self.new_round,
                 self.capacity:self.target+self.policy+pack('<QQ',1019,517)+bytes(1728),
                 self.receipt:epoch+self.start_id+word(24)+old_round+self.target+plan+b''.join(seats)+opening}
        self.states = [before, held, held.copy(), spent]
        self.cuts = [dict(sink=self.cert_id.hex(), blue=923, daa=461, parent=word(21).hex()),
                     dict(sink=word(22).hex(), blue=924, daa=462, parent=self.cert_id.hex()),
                     dict(sink=self.start_id.hex(), blue=1019, daa=517, parent=word(24).hex()),
                     dict(sink=word(25).hex(), blue=1022, daa=519, parent=self.start_id.hex())]

    def observe(self, bad_peer=None):
        cuts = {row['sink']: row for row in self.cuts}
        proofs = {row['sink']: proof(row['sink'], state) for row,state in zip(self.cuts,self.states)}
        calls = []
        def reply(i, method, args):
            if method == 'getBlock':
                key = args['hash']
                cut = cuts[key]
                return dict(block=dict(header=dict(hash=key, blueScore=cut['blue'], daaScore=cut['daa'],
                                                  **proofs[key]['header']),
                                       verboseData=dict(hash=key, isChainBlock=True, selectedParentHash=cut['parent'])))
            self.assertEqual(method,'getPalwStateProof')
            key = args['blockHash']
            result = proofs[key]
            calls.append((i,key))
            if i == bad_peer and key == self.cuts[-1]['sink']:
                result = deepcopy(result)
                result['rows'][0]['value'] = 'aabb'
            return result
        def inspect(fn):
            return [fn(SimpleNamespace(call=lambda *args: reply(i,*args))) for i in range(8)]
        fleet = SimpleNamespace(after=self.native, ids=list(range(8)), _all=inspect,
                                fleet=lambda synced:self.cuts[-1])
        result = restart.capture(fleet,self.prior,self.current,self.records,*self.cuts[1:])
        self.assertEqual(len(set(calls)),8*len(cuts))
        return result

    def test_exchange_closes_before_the_new_start_and_requires_two_blue_of_lead(self):
        packet = bytes.fromhex(self.records[-2]['payload'])
        limits = restart.activation_limits(self.prior, (4,8,10), packet)
        self.assertEqual(limits['latestStartBlue'], 1069)
        self.assertEqual(limits['firstReleaseDaa'], 701)
        for blue, daa, valid in [(1069,509,True), (1070,509,False), (1069,513,False),
                                 (1069,517,True), (1069,519,False)]:
            with self.subTest(blue=blue, daa=daa):
                self.assertIs(restart.activation_clock(limits, dict(blue=blue, daa=daa))['clocksMatch'], valid)
        for old_end in [484, True, None]:
            prior = dict(self.prior, exchangeUntilExclusiveDaa=old_end)
            if old_end is None:
                del prior['exchangeUntilExclusiveDaa']
            with self.assertRaises(ValueError):
                restart.activation_limits(prior, (4,8,10), packet)
        self.prior['exchangeUntilExclusiveDaa'] = 518
        with self.assertRaisesRegex(ValueError, 'unfinished duty'):
            self.observe()

    def test_recovery_at_lower_bound_delayed_child(self):
        result = self.observe()
        self.assertEqual((result['window'],result['matchingPeers'],result['consumedAt']), ('recovery',8,517))
        self.assertEqual(result['consumptionKey'],self.key[8:].hex())
        self.assertEqual(result['recoveryUntilExclusive'],519)
        self.assertFalse(result['signingAuthorized'])

    def test_normal_uses_same_right(self):
        self.records[-1]['daa'] = self.cuts[2]['daa'] = 512
        spent = self.states[3]
        spent[self.key] = self.prefix+self.start_id+pack('<Q',512)
        spent[self.capacity] = self.target+self.policy+pack('<QQ',1019,512)+bytes(1728)
        result = self.observe()
        self.assertEqual(result['window'],'normal')
        self.assertEqual(result['consumptionKey'],self.key[8:].hex())

    def test_adjacent_certificate_and_opening(self):
        self.cuts[2]['parent'] = self.cert_id.hex()
        self.cuts[1] = self.cuts[2].copy()
        raw = self.states[3][self.receipt]
        self.states[3][self.receipt] = raw[:72]+self.cert_id+raw[136:]
        self.assertEqual(self.observe()['window'],'recovery')

    def test_eighth_peer_wrong_proof_and_different_parent(self):
        with self.assertRaises(ValueError):
            self.observe(bad_peer=7)
        self.cuts[1]['parent'] = self.source.hex()
        with self.assertRaises(ValueError):
            self.observe()

    def test_invalid_or_repeated_start(self):
        for n,k,v in [(0,self.key,self.prefix+bytes(72)), (1,self.key,self.states[3][self.key]),
                      (2,self.key,self.prefix+bytes(71)), (2,b'TB1RST01'+word(99),self.states[1][self.key]),
                      (2,restart.CURRENT,word(33)), (2,self.capacity,self.states[3][self.capacity]),
                      (3,self.key,self.states[1][self.key]), (3,self.key,self.prefix+self.cert_id+pack('<Q',517)),
                      (3,restart.ACTIVE,index(self.target,self.target)), (3,restart.ACTIVE,index(self.source)),
                      (3,restart.CURRENT,word(33)), (3,self.receipt,self.states[3][self.receipt][:-1]),
                      (3,self.capacity,self.states[3][self.capacity][:136]+bytes(1736)),
                      (3,self.certificate,self.states[1][self.certificate][:-1])]:
            with self.subTest(n=n,k=k[:8]), patch.dict(self.states[n],{k:v}), self.assertRaises(ValueError):
                self.observe()

    def test_replaced_binding_or_certificate(self):
        for i,pos in [(0,269),(1,268),(4,408),(4,409),(5,72)]:
            raw = bytearray.fromhex(self.records[i]['payload'])
            raw[pos] ^= 1
            with self.subTest(i=i), patch.dict(self.records[i],payload=raw.hex()), self.assertRaises(ValueError):
                self.observe()
