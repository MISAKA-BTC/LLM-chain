"""Offline synthetic service captures only. Never open any ledger or key."""
from copy import deepcopy
from hashlib import sha256
import unittest
from unittest.mock import patch
from uuid import UUID

import testnet12_tb1_g1_fence as fence


def capture(daa=35942):
    block, parent = '01'*64, '02'*64
    point = dict(block=block, parent=parent, blue=138774, daa=daa, virtualDaa=daa+1, nowDaa=daa+1,
                 palwCommitment='03'*64, utxoCommitment='04'*64)
    committee = dict(kind='palwTb1Committee', version=1, network='testnet-12',
                     selectedTip=block, selectedTipBlueScore=point['blue'], nowDaa=daa,
                     tb1BootstrapPlanId=fence.g1.tb.PREDECESSOR, commonRolesActivationDaa=24618,
                     committeeSize=4, faultToleranceF=1, initialRecovery=dict(state='absent'),
                     bootstrapPreparation=dict(state='absent', block=None))
    shared = dict(version=1, nowDaa=daa+1, tipBlock=block, fence=24618)
    state = dict(point=point, parents=[block], committee=committee,
                 model=dict(kind='palwMad2Admission', selectedBlock=block, selectedDaa=daa, version=1, nowDaa=daa+1),
                 budget=dict(kind='palwModelAllocation', **shared),
                 assignment=dict(kind='palwCapitalAssignment', **shared))
    obs = [[dict(fence.g1.PRIOR, peer=str(UUID(int=i+1)), importEpoch=i), deepcopy(point), [block]]
           for i in range(4)]
    return dict(obs=obs, obs2=deepcopy(obs), states=[[deepcopy(o[0]), deepcopy(state)] for o in obs])


class FenceReview(unittest.TestCase):
    def test_v1_wire_and_selected_not_virtual(self):
        snapshot = capture()
        result = fence.review(snapshot)
        self.assertTrue(fence.validate(snapshot, result, expected_rule_id=result['successorRule']))
        self.assertEqual(result['activationDaa'], 36042)
        self.assertEqual(result['successorRule'],
                         'cb7c31a2a56941a6de7cef2e92ed7af67a126946ece5323dede97f6058c24a88'
                         'fddee50e99024fc822c9c8cdc82d1d4656daa80f99331831325ef201426fcb17')
        delta = result['overrideDelta']
        self.assertEqual(set(delta), {'palw_tb1_generation'})
        rule = delta[fence.KEY]
        self.assertEqual(set(rule), {'prior_params', 'prior_schedule', 'genesis', 'activation_daa',
                                     'blue_after_result', 'daa_after_start', 'max_shift'})
        self.assertEqual(rule['activation_daa'], 36042)
        self.assertEqual(rule['blue_after_result'][2], [350,404,422,438,454,625])
        self.assertEqual(rule['daa_after_start'], [[136,143], [144,152], [284,316]])
        self.assertEqual(rule['max_shift'], 15)
        self.assertTrue(result['diagnosticOnly'])
        for flag in ('activationConfirmed', 'signingAuthorized', 'deploymentAuthorized', 'nativeValidationConfirmed',
                     'fenceVerified', 'reservationVerified', 'liveAnchorVerified'):
            self.assertIs(result[flag], False)

    def test_neither_an_input_daa_nor_a_self_consistent_forgery(self):
        with self.assertRaises(TypeError):
            fence.review(capture(), activation_daa=36043)
        report = fence.review(capture())
        rule = report['overrideDelta'][fence.KEY]
        report['activationDaa'] = rule['activation_daa'] = 36043
        report['successorRule'] = fence.g1.tb.generation_rule_id(rule)
        with self.assertRaises(ValueError):
            fence.validate(capture(), report)
        with self.assertRaises(ValueError):
            fence.review(capture(), expected_rule_id=report['successorRule'])

    def test_rule_id_independent_comparison(self):
        with patch.object(fence.g1.tb, 'generation_rule_id', return_value='10'*64), self.assertRaises(ValueError):
            fence.review(capture())

    def test_old_or_foreign_identity(self):
        for key in ('genesis', 'params', 'schedule', 'importEpoch'):
            data = capture()
            for group in data.values():
                for row in group:
                    row[0][key] = False if key == 'importEpoch' else '12'*32
            with self.subTest(key=key), self.assertRaises(ValueError):
                fence.review(data)

    def test_independent_peers_and_stable_epochs(self):
        data = capture()
        for rows in data.values():
            rows[3] = deepcopy(rows[2])
        with self.assertRaises(ValueError):
            fence.review(data)
        data = capture()
        data['obs2'][0][0]['importEpoch'] = 1
        with self.assertRaises(ValueError):
            fence.review(data)
        for rows in capture().values():
            self.assertEqual(len(rows), 4)
        data = capture()
        data['states'].pop()
        with self.assertRaises(ValueError):
            fence.review(data)

    def test_changed_root_or_parent_set(self):
        for key in ('utxoCommitment', 'palwCommitment', 'block', 'blue', 'parent'):
            data = capture()
            for group in (data['obs'], data['obs2']):
                group[0][1][key] = '05'*64
            data['states'][0][1]['point'][key] = '05'*64
            with self.subTest(key=key), self.assertRaises(ValueError):
                fence.review(data)
        data = capture()
        data['states'][0][1]['parents'].append('05'*64)
        with self.assertRaises(ValueError):
            fence.review(data)

    def test_invalid_activation_and_collision(self):
        for daa in (32100, fence.MAX-100, fence.MAX-101):
            with self.subTest(daa=daa), self.assertRaises(ValueError):
                fence.review(capture(daa))
        for opts in (dict(fence_schedule=[*fence.RC3_FENCES, 36042]), dict(annual_catalog=[36042]),
                     dict(fence_schedule=[]), dict(fence_schedule=[True]), dict(annual_catalog=[36041])):
            with self.subTest(opts=opts), self.assertRaises(ValueError):
                fence.review(capture(), **opts)

    def test_recovery_in_use_or_unsupported_committee(self):
        for key, value in (('initialRecovery', dict(state='authorized')), ('currentGeneration', {}),
                           ('network', 'devnet-1'), ('bootstrapPreparation', dict(state='started')),
                           ('tb1BootstrapPlanId', 'aa'*64), ('faultToleranceF', True)):
            data = capture()
            for _, state in data['states']:
                state['committee'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                fence.review(data)

    def test_both_native_inputs_pinned(self):
        for arg in ('profile', 'release'):
            with self.subTest(arg=arg), self.assertRaises(ValueError):
                fence.review(capture(), **{arg: b'{}'})
        # A pin alone cannot authorize a second generation override.
        old = b'{"palw_common_duty":{},"palw_mad2_first":{},"palw_tb1_generation":{}}'
        with patch.object(fence, 'PROFILE', sha256(old).hexdigest()), self.assertRaises(ValueError):
            fence.review(capture(), profile=old)

    def test_same_daa_different_capture_not_reusable(self):
        data = capture()
        report = fence.review(data)
        for rows in data.values():
            rows[0][0]['importEpoch'] += 1
        with self.assertRaises(ValueError):
            fence.validate(data, report)
        report = fence.review(data)
        report['signingAuthorized'] = True
        with self.assertRaises(ValueError):
            fence.validate(data, report)

    def test_malformed_service_data(self):
        data = capture()
        data['states'][0][1]['model']['selectedDaa'] = False
        for malformed in ({}, None, data, {'obs': [], 'obs2': [], 'states': []}):
            with self.assertRaises(ValueError):
                fence.review(malformed)


if __name__ == '__main__':
    unittest.main()
