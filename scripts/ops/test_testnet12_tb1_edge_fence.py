"""The public descriptor never imports a devnet identity or paid authority."""
from copy import deepcopy
import unittest

from test_testnet12_tb1_g1_fence import capture
import testnet12_tb1_edge_fence as edge


class EdgeFence(unittest.TestCase):
    def test_reference_agrees_with_native(self):
        result = edge.review(capture(39980))
        self.assertEqual(result['activationDaa'], 40000)
        self.assertEqual(result['successorRule'], 'cc921c23887bb1c6cac43e71e49ebb875a6ade1858ba6c699ee2f9109cc46e7d4494c098962a3e4c20353e5532f17557cb88d439a6bbe67305ba321d40b2eb94')
        rule = result['overrideDelta'][edge.legacy.KEY]
        terms, raw = edge.role_terms(41000, rule)
        self.assertEqual(terms['max_candidates'], 3246)
        self.assertEqual(edge.tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', raw).hex(),
                         'dbaa8effd8474219dbf06b73ac6717f9fd58d05a779fd8684e55c4297243816dc453555d50063f2b1e82d187831b06187db53b31c2825494ee7caecdd9f05761')
        self.assertFalse(any(result[k] for k in ('signingAuthorized','deploymentAuthorized','activationConfirmed')))
        self.assertEqual(edge.legacy.review(capture(39980))['activationDaa'],40080)
        with self.assertRaises(ValueError):
            edge.role_terms(39999,rule)

    def test_never_reuse_an_activation_or_mixed_tip(self):
        first = edge.review(capture())
        with self.assertRaises(ValueError):
            edge.review(capture(35943), expected_rule_id=first['successorRule'])
        snap = capture()
        snap['obs2'][3][0]['importEpoch'] += 1
        with self.assertRaises(ValueError):
            edge.review(snap)

    def test_virtual_template_must_be_strictly_before_fence(self):
        for lead in (19, 20, 21):
            snap = capture()
            for a,b,(_,state) in zip(snap['obs'],snap['obs2'],snap['states']):
                for point in (a[1],b[1],state['point']):
                    point['virtualDaa'] = point['nowDaa'] = point['daa']+lead
                for name in ('model','assignment','budget'):
                    state[name]['nowDaa'] = state['point']['nowDaa']
            if lead < 20:
                self.assertEqual(edge.review(snap)['activationDaa'],35962)
            else:
                with self.assertRaises(ValueError):
                    edge.review(snap)

    def test_exact_signed_policy_only(self):
        original = edge.descriptor(40000)
        for field, bad in [('prior_params','00'*32), ('genesis','ab'*64), ('restart',None),
                           ('receipt_calendar',1), ('follow_plan',None), ('max_shift',14),
                           ('edge_commitments',list(reversed(original['edge_commitments']))),
                           ('daa_after_start',[[156,162],[162,170],[284,316]])]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                edge.rule_id(dict(deepcopy(original), **{field:bad}))
        with self.assertRaises(ValueError):
            edge.rule_id(edge.legacy.review(capture())['overrideDelta'][edge.legacy.KEY])

    def test_worker_requires_matching_successor_and_original_daa(self):
        from testnet12_tb1_edge_worker.worker_path import selectors
        assignment, authority, tip = '11'*64, '22'*64, '33'*64
        current = dict(assignment=assignment,authority=authority,startBlock='44'*64,generation=5,
                       keysRegistered=4,stage='AwaitingRoleFreeze',signingAuthorized=False,
                       execWindow=dict(freezeBlue=3046,releaseFromDaa=1561),roleDeadlineExclusiveDaa=1721)
        committee = dict(currentGeneration=current,selectedTip=tip,selectedTipBlueScore=3048,nowDaa=1522)
        cut = dict(sink=tip,blue=3048,daa=1522,virtual=1523)
        rounds = dict(EXEC=dict(vssAndFreezeBlue=[2921,2973,2993,3011,3027,3046],releaseFromDaa=1561),
                      ROLE=dict(deadlineExclusiveDaa=1721))
        args = (committee,cut,dict(rounds=rounds),{b'TB1COA01'+bytes.fromhex(assignment):bytes.fromhex(authority)})
        self.assertEqual(selectors(*args,selected_edges=True)[0],assignment)
        with self.assertRaises(ValueError):
            selectors(*args)
        current['generation']=1
        with self.assertRaises(ValueError):
            selectors(*args,selected_edges=True)
        current['generation']=5
        cut['virtual']=1561
        with self.assertRaises(ValueError):
            selectors(*args,selected_edges=True)
