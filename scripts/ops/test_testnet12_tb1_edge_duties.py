from hashlib import blake2b
from struct import pack
import unittest

import testnet12_tb1_edge_booking as booking
import testnet12_tb1_edge_duties as duties
from testnet12_tb1_edge_float import CAP, FLOAT


def quote(installed, review, n, seat):
    spec,_ = review
    slots = duties.derive(installed,review)['generations'][str(n)]
    owner,other,payer = ('a1'*64,'c4'*64,'23'*64)
    gen = installed['genesis']
    network = blake2b(pack('<Q',8)+b'devnet-1'+bytes.fromhex(gen),
                      key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
    count = 13 if n in (5,6) else 5
    roots = [dict(transactionId='07'*64,index=i) for i in range(count)]
    policy = dict(genesis=gen,network=network,consensus_params=installed['consensusParamsId'],
                  consensus_schedule=installed['consensusScheduleId'],payer=payer,change_recipient=payer,
                  authorized_sources=roots,maximum_actions=count,maximum_fee_per_action_sompi=CAP,
                  maximum_total_fees_sompi=CAP*count,maximum_reserved_input_sompi=FLOAT*count)
    coins = [dict(outpoint=p,utxoEntry=dict(amount=FLOAT,scriptPublicKey='000076c440'+payer+'88a6')) for p in roots]
    exec_lane,panel,role = spec['services']
    resident = [booking.consistency(2,i,seat) for i in range(4)]
    paid = [booking.consistency(p,i,seat) for p in range(2) for i in range(4)]
    return dict(installed=installed,policy=policy,coins=coins,occupied=[],role=role,
                funding=(owner,resident,slots['role']),total_cap=(count-1)*CAP,
                edge_review=review,slot_origin='accepted_handover_v1',
                paid=(exec_lane,panel,(other,paid,slots['paid'])) if count==13 else None)


class Duties(unittest.TestCase):
    def setUp(self):
        from test_testnet12_tb1_edge_booking import fixture
        from test_testnet12_tb1_isolated_rules import IsolatedRuleTest
        import testnet12_tb1_isolated_rules as iso
        from hashlib import sha256
        args = fixture()
        trial = IsolatedRuleTest()
        trial.setUp()
        lanes = [dict(args['role'],first_freeze=28+i,max_edges=32+i) for i in range(3)]
        load = [[0,1,2,3,4,5,6,7,0]]*4+[[1,2,3,4,5,6,7,8,0]]
        windows = [v for n in (269,285,288) for v in (n,n+3,2,1,*([0]*8))]
        spec = dict(services=lanes,restart=dict(normal_until_offset=4,from_offset=8,until_offset=10),
                    follow_plan=pack('<8s37Q',b'TB1FPL01',7,*windows).hex())
        preview = dict(follow_plan=spec['follow_plan'],demand=[load]*3,
                       edge_commitments=[booking.service_commitment(i,lane,load) for i,lane in enumerate(lanes)])
        rules = iso.descriptor(trial.summary,'03'*32,trial.trial,141,restart=spec['restart'],
                               edge=booking.verified_edge(spec,preview))
        self.review = spec,preview
        self.installed = dict(args['installed'],genesis=rules['genesis'],
                              tb1Generation=dict(rules=rules,id=iso.isolated_id(rules),
                                                 inputSha256=sha256(iso.canonical(rules)).hexdigest()))

    def test_paid_booking_capacity_keeps_prior_owners_and_grants(self):
        from testnet12_tb1_isolated_holders import trial_booking_budget
        from testnet12_tb1_generation_candidate import storage
        budget = trial_booking_budget(self.installed, 6)
        self.assertEqual(budget['maxCandidates'], 3246)
        evidence = budget['bookingStorage']
        self.assertEqual(evidence['chargesG2ThroughG7'], [2313, 3442, 4571, 9165, 12655, 12680])
        self.assertEqual(evidence['restartBytes'], 450)
        self.assertEqual(evidence['remainingBytes'], 82)
        self.assertFalse(evidence['admissionVerified'])
        # The original frame fits ROLE alone at G5 without an index. The
        # joint G5 frame does not. A single extra candidate fails at G7.
        self.assertEqual(storage(3300)['free'] - 450 - 5700, 141)
        self.assertEqual(storage(3300)['free'] - 450 - 9165, -3324)
        self.assertEqual(storage(3247)['indexedFree'] - 450 - 12680, -50)
        self.assertEqual(storage(3246)['indexedFree'] - 450 - 12680, 82)

    def test_private_budget_refuses_other_scopes(self):
        from testnet12_tb1_isolated_holders import trial_booking_budget
        for n in [5, 7]:
            with self.assertRaises(ValueError):
                trial_booking_budget(self.installed, n)
        for change in [dict(network='testnet-12'), dict(build=dict(privateIntegrationConfig=False))]:
            with self.assertRaises(ValueError):
                trial_booking_budget(dict(self.installed, **change), 6)
        from unittest.mock import patch
        for change in [dict(restart=None),dict(follow_plan=None),dict(edge_commitments=[])]:
            with patch.dict(self.installed['tb1Generation']['rules'],change), self.assertRaises(ValueError):
                trial_booking_budget(self.installed, 6)

    def test_all_seats_and_generations(self):
        for seat in range(4):
            for n in range(2,8):
                args = quote(self.installed,self.review,n,seat)
                duties.check_actual(args,n)
                self.assertEqual(args['funding'][2][0][:2],[1,35])
                if n in (5,6):
                    self.assertEqual(args['paid'][2][2],[[1,294,[0]*8+[88]]])

    def test_wrong_scope(self):
        args = quote(self.installed,self.review,5,0)
        with self.assertRaises(ValueError):
            duties.check_actual(args,4)
        args['funding'][2][0][2][8]-=1
        with self.assertRaises(ValueError):
            duties.check_actual(args,5)

    def test_different_preview(self):
        self.review[1]['demand'][0][0][2]+=1
        with self.assertRaises(ValueError):
            duties.derive(self.installed,self.review)
