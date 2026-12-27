"""Read-only handoff regression. No child process, signing material or RPC."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, mock

from test_testnet12_tb1_edge_worker import fixture, c, w, h
from testnet12_tb1_edge_worker import fee_overlap as guard


class Handoff(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        args = fixture(Path(temp.name).resolve())
        bridge, owner = c.connection(**args)
        plan = bridge['static']['plan']
        plan['maximumRequestsTotal'] = 3
        single = self._testMethodName.startswith('test_single_')
        if single:
            from testnet12_tb1_edge_worker.scope import SINGLE
            plan.update(observation=SINGLE, jobs=plan['jobs'][:1], roles=dict(originalWindowBounds={'generation0':{}}))
            spare = []
            for name in ('panel','bindings'):
                for k,v in list(owner[name].items()):
                    if v[0]:
                        spare.append(k)
                        del owner[name][k]
            self.spare = spare
            bridge['static']['requirements']['protectedOutpoints'].extend(c.funding.out(*k) for k in spare)
        owner['plan_bytes'] = w.encode(plan)
        owner['candidate']['approvedPlanSha256'] = sha256(owner['plan_bytes']).hexdigest()
        p = args['funding_plan']
        fleet = SimpleNamespace(peers=[object() for _ in range(8)])
        fleet.source_turns=self._testMethodName.startswith('test_paired_')
        owner['funds'] = c.FeeViews(fleet, p, args['report'], args['report_pin'])
        self.point = dict(sink=h(900), blue=524, daa=261, virtual=262, parent=h(899))
        committee = dict(selectedTip=h(900), selectedTipBlueScore=524, nowDaa=261,
                         currentGeneration=dict(generation=1 if single else 5, assignment=h(2), authority=h(3)))
        rounds = SimpleNamespace(point=self.point, committee=committee, fleet=fleet)
        owners = {f'{h(10000+i)}:0': i//16 for i in range(128)}
        history = {'blocks': [{}]}
        self.peers = [dict(peer=peer, synced=True, stable=True, identity=p['identity'], sink=h(900),
                           virtual=262, epochBefore='0', epochAfter='0', prefixSha256=c.funding.pin(history),
                           locked=[], reserved=[], pendingInputs=[]) for peer in p['peers']]
        self.observe = mock.Mock(return_value=dict(peers=self.peers, history=history,
            aux={b'TB1COA01'+bytes.fromhex(h(2)): bytes.fromhex(h(3))}))
        self.enter_patch(guard, 'verify_selected_body', return_value={
            'verboseData': {'selectedParentHash': h(899)}, 'transactions': [{}]})
        self.g = guard.FeeGuard(bridge, owner, observe=self.observe, rounds=rounds, owners=owners)
        self.keys = tuple(sorted(self.g.coins))
        self.read = self.enter_patch(c.FeeViews, '__call__', side_effect=lambda pt, ks: {
            peer: [deepcopy(self.g.coins[k]) for k in ks] for peer in p['peers'][:4]})

    def enter_patch(self, obj, name, **kwargs):
        patch = mock.patch.object(obj, name, **kwargs)
        self.addCleanup(patch.stop)
        return patch.start()

    def phase(self, stage):
        return tuple(next(keys for keys, purpose in self.g.phases.items() if purpose == (0, stage)))

    def reject(self, keys, reason):
        with self.assertRaisesRegex(ValueError, reason):
            self.g(self.point, keys)
        with self.assertRaisesRegex(ValueError, 'sealed'):
            self.g(self.point, self.keys)

    def test_same_selection_fresh_reads_then_first_job_only(self):
        self.g(self.point, self.keys)
        self.assertFalse(self.g.bound)
        self.g(deepcopy(self.point), self.keys[::-1])
        self.assertTrue(self.g.bound)
        self.assertFalse(self.g.claimed)
        self.assertEqual((self.observe.call_count, self.read.call_count), (2, 2))
        for stage in guard.STAGES:
            keys = self.phase(stage)
            rows = self.g(self.point, keys)
            self.assertEqual(rows['id0'], [self.g.coins[k] for k in keys])
            if stage == 'EXEC':
                self.assertTrue(self.g.pairs[0].isdisjoint(self.g.claimed))
            if stage == 'Original':
                self.assertTrue(self.g.pairs[0] <= self.g.claimed)
        self.assertEqual(len(self.g.claimed), 18)
        self.assertTrue(self.g.pairs[1].isdisjoint(self.g.claimed))
        self.reject(self.phase('EXEC'), 'repeated payment')

    def ready_for_award(self):
        self.g(self.point, self.keys)
        self.g(self.point, self.keys)
        self.g.requests=lambda:1
        for stage in guard.STAGES:
            self.g(self.point, self.phase(stage))
        return self.phase('Award')

    def test_paired_late_reserved_award(self):
        payment=self.ready_for_award()
        self.peers[-1]['reserved']=[c.funding.out(*payment[-1])]
        self.reject(payment,'COMPETING_reserved')
        self.assertTrue(set(payment).isdisjoint(self.g.claimed))

    def test_paired_eighth_peer_locked_award(self):
        payment=self.ready_for_award()
        self.peers[-1]['locked']=[c.funding.out(*payment[0])]
        self.reject(payment,'COMPETING_locked')

    def test_paired_new_delegation_before_panel(self):
        for _ in range(2):
            self.g(self.point,self.keys)
        for stage in ('EXEC','Original'):
            self.g(self.point,self.phase(stage))
        payment=self.phase('PANEL')
        self.observe.return_value['aux'][guard._owner_key(payment[0])]=b'other'
        self.reject(payment,'SUPPLIER_ALREADY_ASSIGNED')

    def test_paired_exact_award_grants_after_final(self):
        payment=self.ready_for_award()
        self.assertEqual(len(payment),3)
        self.g.rounds.committee['currentGeneration']=dict(generation=7)
        self.observe.return_value['aux']={}
        self.g(self.point,payment)
        self.assertEqual(len(self.g.claimed),21)
        self.assertTrue(self.g.pairs[1].isdisjoint(self.g.claimed))
        self.reject(payment,'repeated payment')

    def test_paired_premature_award(self):
        self.g(self.point,self.keys)
        self.g(self.point,self.keys)
        self.g.requests=lambda:1
        self.reject(self.phase('Award'),'premature award payment')

    def test_paired_no_source(self):
        self.g(self.point,self.keys)
        self.g(self.point,self.keys)
        for stage in guard.STAGES:
            self.g(self.point,self.phase(stage))
        self.reject(self.phase('Award'),'premature award payment')

    def test_no_award_on_legacy_driver(self):
        self.assertNotIn((0,'Award'),self.g.phases.values())

    def test_reject_third_inventory(self):
        for _ in range(2):
            self.g(self.point, self.keys)
        self.reject(self.keys, 'wrong transaction group')

    def test_second_review_still_checks_eighth_peer_pending(self):
        self.g(self.point, self.keys)
        self.peers[-1]['pendingInputs'].append(c.funding.out(*self.keys[0]))
        self.reject(self.keys, 'COMPETING_pendingInputs')
        self.assertFalse(self.g.claimed)

    def test_reject_spend_instead_of_prelaunch_read(self):
        self.g(self.point, self.keys)
        self.reject(self.phase('EXEC'), 'missing initial')

    def test_reject_changed_selection(self):
        self.g(self.point, self.keys)
        self.point['virtual'] += 1
        self.reject(self.keys, 'different review selection')

    def test_reject_different_observed_coin(self):
        rows = self.g(self.point, self.keys)
        rows['id3'][0]['utxoEntry']['amount'] += 1
        self.read.side_effect = None
        self.read.return_value = rows
        self.reject(self.keys, 'unconfirmed delegated')

    def test_single_only_active_inputs_reach_worker(self):
        self.assertEqual(len(self.keys), 21)
        self.assertEqual(len(self.spare), 21)
        self.assertTrue(set(self.spare).isdisjoint(self.g.coins))
        self.g(self.point, self.keys)
        self.g(self.point, self.keys)
        for stage in guard.STAGES:
            self.g(self.point, self.phase(stage))
        self.assertEqual(len(self.g.claimed), 18)
        for call in self.read.call_args_list:
            self.assertTrue(set(self.spare).isdisjoint(call.args[1]))

    def test_single_no_spare_replacement_if_missing(self):
        self.g(self.point, self.keys)
        self.reject((*self.keys[:-1], self.spare[0]), 'missing initial')
        self.assertFalse(self.g.bound or self.g.claimed)

    def test_single_competition_between_reads_seals_without_spend(self):
        self.g(self.point, self.keys)
        self.peers[-1]['reserved'].append(c.funding.out(*next(iter(self.g.pairs[0]))))
        self.reject(self.keys, 'COMPETING_reserved')
        self.assertFalse(self.g.claimed or self.g.bound)
