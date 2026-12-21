from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch
from contextlib import ExitStack
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import json

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from t12_smol_order_series import order_cash_flow, order_delta, selected_orders, order_creator_fees, order_fee_payments, sale_payment, service_accrual, service_payments


class SelectedOrdersTests(unittest.TestCase):
    def smol_winner(self):
        import t12_smol_order_series as series
        candidate = series.pinned_candidate(series.REPO / 'docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json')
        return dict(model=candidate['classId'], **{k:candidate[k] for k in ('descriptor', 'inventoryRoot', 'tokenizerId')})

    def test_registered_model_requires_the_pinned_descriptor_inventory_and_tokenizer(self):
        import t12_smol_order_series as series
        winner = self.smol_winner()
        for key in winner:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, key):
                series.check_smol_winner(dict(winner, **{key:'00'*64}))

    def test_distribution_before_any_market_orders(self):
        self.distribution(False)

    def test_distribution_pins_the_same_override_for_final_position_and_market(self):
        self.distribution(True)

    def test_final_and_distribution_require_the_same_fleet(self):
        for field in ('params', 'schedule', 'genesis', 'importEpoch', 'peer', 'order', 'boolEpoch'):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, 'observer'):
                self.distribution(False, field)

    def distribution(self, override, drift=None):
        import t12_smol_order_series as series
        final, source, award, child = 'final', 'source', 'award', 'child'
        claim = dict(claim='claim', attempt='attempt', winner=self.smol_winner(), finalBlock=final,
                     payout='payer', minerBond=dict(transactionId='bond', index=3), close='close', slot=1, reservation='res')
        fleet = dict(checkpoint=dict(genesis='network', params='params', schedule='schedule', parent=award, parentStateRoot='root', palwCommitment='commit'),
                     nodes=[dict(peer=str(i), importEpoch=2) for i in range(4)])
        position = dict(claim='claim', attempt='attempt', model=series.SMOL, creator='registered', bondPayout='payer',
                        minerBondTx='bond', minerBondIndex=3, reservation='res', awardSource=source, awardBlock=award,
                        marketTerminal=award, committedRoot='commit', coinbaseSompi=100, rewardAtoms='12')
        funding = dict(block=award, sourceDaa=15, subsidySompi=100, txid='coinbase',
                       **{k:claim[k] for k in ('claim','attempt','close','slot','reservation')})
        def interval(peer, start, end, ids, maximum):
            if ids:
                self.assertEqual((start, end, ids), (award, child, ['coinbase']))
                return [award, child], {'coinbase':child}
            return [final, source, award, child], {}
        with TemporaryDirectory() as root, ExitStack() as stack:
            args = SimpleNamespace(distribution_only=True, final_child=source, claim='claim', marker='marker',
                                   attempt='attempt', fixture=Path(__file__), output=Path(root)/'result',
                                   end=child, funding_block=[], max_blocks=4)
            def stub(name, **kw):
                return stack.enter_context(patch.object(series, name, **kw))
            if override:
                args.profile = Path(root)/'deployed.json'
                args.profile.write_bytes(b'{}')
            def verify_final(*fields):
                profile = fields[-1]
                if override:
                    args.profile.write_bytes(b'changed after Final')
                    self.assertEqual(profile.read_bytes(), b'{}')
                else:
                    self.assertIsNone(profile)
                earlier = dict(checkpoint=dict(fleet['checkpoint'], parent=final),
                               nodes=[dict(n) for n in fleet['nodes']])
                if drift in ('params', 'schedule', 'genesis'):
                    earlier['checkpoint'][drift] = 'other'
                if drift == 'importEpoch':
                    earlier['nodes'][1]['importEpoch'] += 1
                if drift == 'peer':
                    earlier['nodes'][1]['peer'] = 'new'
                if drift == 'order':
                    earlier['nodes'].reverse()
                if drift == 'boolEpoch':
                    earlier['nodes'][1]['importEpoch'] = True
                return dict(final=claim, fleet=earlier)
            final_reader = stub('collect_final', side_effect=verify_final)
            stub('observe', return_value=fleet)
            stub('pinned_carriage', return_value=dict(parent=award, root='root'))
            stub('selected_orders', side_effect=interval)
            state_reader = stub('read_committed_state', side_effect=[(dict(parent=source), {}), (dict(parent=award), {})])
            stub('check_trade', return_value={'minerAtoms':'12'})
            stub('block_read', return_value=dict(header=dict(hash=source, daaScore=15)))
            reader = stack.enter_context(patch.object(series.subprocess, 'check_output',
                                                      side_effect=[json.dumps(position), json.dumps(funding)]))
            result = series.collect(args, [Mock() for _ in range(4)])
            self.assertEqual(result['awardFunding']['acceptingBlock'], child)
            self.assertEqual(reader.call_count, 2)
            snapshot = final_reader.call_args.args[-1]
            config = str(snapshot) if override else '-'
            self.assertEqual([call.args[0][2] for call in reader.call_args_list], [config]*2)
            self.assertEqual([call.args[1] for call in state_reader.call_args_list], [config]*2)
            if override:
                self.assertFalse(snapshot.exists())
            self.assertEqual(json.loads((args.output/'position-distribution.json').read_text()), result)
            self.assertFalse((args.output/'order-series.json').exists())

    def check(self, blocks, rows):
        rpc = Mock()
        rpc.call.return_value = {'removedChainBlockHashes':[], 'addedChainBlockHashes':blocks,
                                 'acceptedTransactionIds':[
                                     {'acceptingBlockHash':block,'acceptedTransactionIds':ids} for block,ids in rows]}
        return selected_orders(rpc,'final','end',['buy','sell'],4)

    def test_service_leg_uses_source_plan_and_accepted_aggregate_coinbase(self):
        row = dict(payload='p', amount=5)
        award = dict(bftPaid=True, panelSompi=5, bftSompi=5)
        plan = dict(bftPaid=True, panel=[row], bft=[row])
        before = dict(rows=[dict(row, amount=7, scheduled=False)])
        after = dict(rows=[dict(row, amount=17, scheduled=True)])
        credits = service_accrual(award, plan, before, after)
        self.assertEqual(credits, {'p':10})
        cut = dict(parent='award')
        opened = dict(rows=[dict(after['rows'][0], output=dict(block='pay', txid='cb', index=2))])
        accepted = Mock()
        args = (['award','pay','child'], 'award', credits, after, Mock(return_value=(cut, after)))
        result = service_payments(*args, Mock(return_value=(cut, opened)), accepted)
        self.assertEqual((result['p']['outputSompi'], result['p']['awardSompi']), (17, 10))
        accepted.assert_called_once_with('pay', 'child', 'cb')
        with self.assertRaisesRegex(ValueError, 'ends before'):
            service_payments(['award','pay'], *args[1:], Mock(), Mock())
        with self.assertRaisesRegex(ValueError, 'queue delta'):
            service_accrual(award, plan, before, dict(rows=[dict(row, amount=10)]))
        with self.assertRaisesRegex(ValueError, 'BFT service'):
            service_accrual(dict(award, bftPaid=False), plan, before, after)
        self.assertEqual(service_accrual(dict(award, bftPaid=False), dict(plan, bftPaid=False, bft=[]),
                         dict(rows=[dict(row, scheduled=True)]), dict(rows=[row])), {'p':5})

    def test_sale_fee_reconciles_registered_recipients_and_pool(self):
        terms = dict(owner='registrant', contributor='author', contributorPermille=250, poolPermille=100)
        prior = dict(terms=terms, poolPhiIn='19', owner=dict(key='o', row=None), contributor=dict(key='c', row=None))
        after = dict(terms=terms, poolPhiIn='26', owner=dict(key='o', row=dict(amount=69, payload='registrant')),
                     contributor=dict(key='c', row=dict(amount=25, payload='author')))
        verified = order_creator_fees(prior, after, 101)
        self.assertEqual((verified['queuedSompi'], verified['poolSompi'], verified['untracedSompi']), (94, 7, 0))
        for changed in [dict(poolPhiIn='25'), dict(owner=dict(key='o', row=dict(amount=69, payload='other'))),
                        dict(contributor=dict(key='c', row=None))]:
            with self.assertRaises(ValueError):
                order_creator_fees(prior, dict(after, **changed), 101)
        self.assertEqual(order_creator_fees(prior, prior, 0)['queuedSompi'], 0)
        absent = dict(prior, terms=None)
        self.assertEqual(order_creator_fees(absent, absent, 0)['queuedSompi'], 0)
        with self.assertRaises(ValueError):
            order_creator_fees(absent, absent, 1)

    def test_order_cash_flow_includes_both_network_fees_and_requires_funding_evidence(self):
        orders = {side: dict(networkFeeSompi=fee, unresolvedFeeInputs=[]) for side, fee in [('buy','3'), ('sell','0')]}
        moves = dict(buy=dict(quote=dict(grossSompi=101, atoms='86')), sell=dict(quote=dict(netSompi=46, atoms='42')))
        result = order_cash_flow(orders, moves)
        self.assertEqual((result['netCashChangeSompi'], result['netPositionChangeAtoms']), (-58, '44'))
        for change in [dict(networkFeeSompi=None), dict(unresolvedFeeInputs=[dict(transactionId='tx', index=1)])]:
            with self.assertRaisesRegex(ValueError, 'sell network fee unresolved'):
                order_cash_flow(dict(orders, sell=dict(orders['sell'], **change)), moves)

    def test_burn_only_registered_purchase_and_sale_at_the_acceptance_boundary(self):
        from t12_smol_order_series import burn_only_purchase
        start = dict(burnOnly=False, stateDaa=99, realCash=1000, virtualCash=0, seedFloor=10, inventory=1000,
                     holders=20, minerPosition=5, retired=0, issued=1020, marketPayouts={'old': ['owner', 1]}, poolPhiIn='5')
        after = dict(start, burnOnly=True, stateDaa=100, realCash=1950, inventory=513,
                     holders=507, minerPosition=492, marketPayouts={})
        buy = dict(side='buy', deadline=101, maxWindowDaa=4000, terms=dict(grossSompi=1000, minAtoms='487'))
        self.assertEqual(order_delta(start, after, buy),
                         dict(atoms='487', grossSompi=1000, netSompi=950, burnSompi=50, creatorSompi=0))
        self.assertEqual(burn_only_purchase(start, after)['queuedSompi'], 0)
        for bad in (dict(marketPayouts={'new': ['owner', 1]}), dict(poolPhiIn='6'), dict(marketPayouts=None)):
            with self.assertRaises(ValueError):
                burn_only_purchase(start, dict(after, **bad))
        for flag in (False, 1, None):
            with self.assertRaises(ValueError):
                order_delta(start, dict(after, burnOnly=flag), buy)
        sold = dict(start, burnOnly=True, stateDaa=101, realCash=1001)
        sell = dict(side='sell', deadline=101, maxWindowDaa=4000, terms=dict(atoms='487', minNetSompi=902))
        self.assertEqual(order_delta(after, sold, sell),
                         dict(atoms='487', grossSompi=949, netSompi=902, burnSompi=47, creatorSompi=0))

    def test_registered_order_deltas_and_refusal(self):
        before = dict(burnOnly=False, stateDaa=100, realCash=1000, virtualCash=0, seedFloor=10, inventory=1000,
                      holders=20, minerPosition=5, retired=0, issued=1020)
        buy = dict(side='buy', deadline=101, maxWindowDaa=4000, terms=dict(grossSompi=101, minAtoms='86'))
        after = dict(before, stateDaa=101, realCash=1095, inventory=914, holders=106, minerPosition=91)
        self.assertEqual(order_delta(before, after, buy),
                         dict(atoms='86', grossSompi=101, netSompi=95, burnSompi=5, creatorSompi=1))
        sell = dict(side='sell', deadline=101, maxWindowDaa=4000, terms=dict(atoms='86', minNetSompi=90))
        sold = dict(before, stateDaa=101, realCash=1001)
        self.assertEqual(order_delta(after, sold, sell)['netSompi'], 90)
        for prior, following, order in [(before, before, buy), (after, after, sell),
                                        (after, sold, dict(side='sell', deadline=101, maxWindowDaa=4000, terms=dict(atoms='86', minNetSompi=91)))]:
            with self.assertRaises(ValueError):
                order_delta(prior, following, order)

    def test_signed_window_at_acceptance_including_both_boundaries(self):
        before = dict(burnOnly=False, stateDaa=98, realCash=1000, virtualCash=0, seedFloor=10, inventory=1000,
                      holders=20, minerPosition=5, retired=0, issued=1020)
        after = dict(before, stateDaa=100, realCash=1095, inventory=914, holders=106, minerPosition=91)
        buy = dict(side='buy', maxWindowDaa=4000, terms=dict(grossSompi=101, minAtoms='86'))
        for deadline in (100, 4100):
            self.assertEqual(order_delta(before, after, dict(buy, deadline=deadline))['atoms'], '86')
        for deadline in (99, 4101):
            with self.assertRaisesRegex(ValueError, 'acceptance window'):
                order_delta(before, after, dict(buy, deadline=deadline))

    def test_orders_are_bound_to_accepting_blocks_before_end(self):
        chain, events = self.check(['a','b','end','new'],[('a',['buy']),('b',['sell']),('new',['buy'])])
        self.assertEqual(chain,['final','a','b','end'])
        self.assertEqual(events,{'buy':'a','sell':'b'})

    def test_rejects_repeated_or_late_order(self):
        with self.assertRaises(ValueError):
            self.check(['a','b','end'],[('a',['buy']),('b',['buy','sell'])])
        with self.assertRaises(ValueError):
            self.check(['a','end','new'],[('a',['buy']),('new',['sell'])])


class SalePaymentTests(unittest.TestCase):
    def setUp(self):
        self.chain = ['orderSource', 'sale', 'wait', 'payment', 'accept']
        row = dict(payload='seller', amount=90)
        self.cuts = {b: dict(parent=a) for a, b in zip(self.chain, self.chain[1:])}
        self.views = {b: dict(row=row if b in ('wait', 'payment') else None, key='order-key',
                              scheduled=b == 'payment') for b in self.cuts}
        self.output = dict(block='payment', txid='coinbase', index=2, amount=90)
        self.acceptance = Mock()

    def collect(self):
        def read(block):
            return self.cuts[block], self.views[block]
        def open_output(block):
            return self.cuts[block], dict(self.views[block], output=self.output)
        return sale_payment(self.chain, 'sale', 'seller', 90, read, open_output, self.acceptance)

    def test_creator_legs_paid_in_different_blocks_even_with_same_payee(self):
        chain = ['sale', 'a', 'b', 'c']
        rows = {role: dict(key=role, row=dict(payload='same', amount=4)) for role in ('owner', 'contributor')}
        sale = dict(outpoint='cb-a:0', creatorFees=dict(rows=rows))
        def queue(block, role):
            idx = chain.index(block)
            due = 1 if role == 'owner' else 2
            return dict(parent=chain[idx-1]), dict(key=role, row=rows[role]['row'] if 0 < idx <= due else None,
                                                  scheduled=idx == due)
        def output(block, role):
            cut, view = queue(block, role)
            return cut, dict(view, output=dict(block=block, txid='cb-'+block, index=1, amount=4))
        paid = order_fee_payments(chain, 'sale', sale['creatorFees'], queue, output, self.acceptance, {sale['outpoint']})
        self.assertEqual([paid[r]['outpoint'] for r in rows], ['cb-a:1', 'cb-b:1'])
        self.assertEqual(self.acceptance.call_args_list, [unittest.mock.call('a','b','cb-a'), unittest.mock.call('b','c','cb-b')])
        with self.assertRaisesRegex(ValueError, 'repeats a paid outpoint'):
            order_fee_payments(chain, 'sale', sale['creatorFees'], queue, output, self.acceptance, {'cb-a:1'})

    def test_buy_and_sale_cannot_count_the_same_creator_output(self):
        used = set()
        fee = dict(rows=dict(owner=dict(key='order-key', row=dict(payload='seller', amount=90))))
        def queue(block, role):
            return self.cuts[block], self.views[block]
        def output(block, role):
            return self.cuts[block], dict(self.views[block], output=self.output)
        order_fee_payments(self.chain, 'sale', fee, queue, output, self.acceptance, used)
        with self.assertRaisesRegex(ValueError, 'repeats a paid outpoint'):
            order_fee_payments(self.chain, 'sale', fee, queue, output, self.acceptance, used)

    def test_order_row_persists_until_scheduled_then_drains(self):
        evidence = self.collect()
        self.assertEqual(evidence['outpoint'], 'coinbase:2')
        self.assertEqual(evidence['afterOrder']['parent'], 'sale')
        self.acceptance.assert_called_once_with('payment', 'accept', 'coinbase')

    def test_matching_amount_without_order_row_or_wrong_recipient_is_insufficient(self):
        for row in (None, dict(payload='other', amount=90), dict(payload='seller', amount=89)):
            self.views['wait']['row'] = row
            with self.assertRaisesRegex(ValueError, 'sale-net row'):
                self.collect()

    def test_duplicate_prior_row_and_missing_drain_are_rejected(self):
        self.views['sale']['row'] = self.views['wait']['row']
        with self.assertRaisesRegex(ValueError, 'already present'):
            self.collect()
        self.views['sale']['row'] = None
        self.views['accept']['row'] = self.views['wait']['row']
        with self.assertRaisesRegex(ValueError, 'did not drain'):
            self.collect()

    def test_maturity_or_acceptance_outside_interval_is_pending(self):
        self.chain.pop()
        with self.assertRaisesRegex(ValueError, 'later selected acceptance'):
            self.collect()
        self.views['payment']['scheduled'] = False
        with self.assertRaisesRegex(ValueError, 'not been scheduled'):
            self.collect()


if __name__ == '__main__':
    unittest.main()
