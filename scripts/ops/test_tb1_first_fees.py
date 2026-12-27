from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/'drills'))
from testnet12_tb1_first_fees import GROUPS, LABELS, ORDER, calculate, reconcile


class JobFees(unittest.TestCase):
    def setUp(self):
        self.groups = {stage: [] for stage in ORDER}
        self.grants = {}
        self.limits = dict(job36NonResponseCarrierFeePerInput=500_000, maxProviderCloseFeeEach=310_000)
        for stage in ORDER:
            for label, tag in zip(LABELS[stage], GROUPS[stage], strict=True):
                i = len(self.grants)+1
                key = (f'{i:0128x}', 0)
                point = dict(transactionId=key[0], index=0)
                script = dict(version=0, script='78')
                out = dict(value=2_000_000, scriptPublicKey=script)
                self.grants[key] = dict(label=label if stage == 'PANEL' else 'owner6.'+label,
                                        point=point, output=out, fee_cap=500_000)
                item = dict(previousOutpoint=deepcopy(point), signatureScript='01'*7226, sigOpCount=1)
                self.groups[stage].insert(0, dict(inputs=[item], payload=tag.encode().hex(),
                    outputs=[dict(value=1_700_000, scriptPublicKey=deepcopy(script))],
                    verboseData=dict(transactionId=f'{i+100:0128x}')))
        for i in range(5):
            self.grants[(f'{i+30:0128x}', 0)] = dict(purpose='award' if i < 3 else 'supplierResponse')

    def calculate(self):
        return calculate(self.groups, self.grants, self.limits)

    def test_reordered_carriers_and_per_stage_totals(self):
        report = self.calculate()
        self.assertEqual(report['inputsUsed'], 16)
        self.assertEqual(report['totalSompi'], 4_800_000)
        self.assertEqual(report['feeSompi'], {'worker': 4_500_000, 'provider': 300_000})
        self.assertEqual(report['stageSompi']['EXEC'], 1_500_000)

    def test_equal_amount_and_tag_but_different_stage(self):
        a, b = self.groups['G14'][1], self.groups['Final'][1]
        a['inputs'], b['inputs'] = b['inputs'], a['inputs']
        with self.assertRaisesRegex(ValueError, 'stage'):
            self.calculate()

    def test_reused_input_same_count(self):
        a, b = self.groups['EXEC'][:2]
        b['inputs'] = a['inputs']
        with self.assertRaisesRegex(ValueError, 'reused'):
            self.calculate()

    def test_missing_or_additional_wire(self):
        stage = self.groups['PANEL']
        tx = stage.pop()
        with self.assertRaises(ValueError):
            self.calculate()
        stage.extend([tx, tx])
        with self.assertRaises(ValueError):
            self.calculate()

    def test_invalid_change_and_cap(self):
        dst = self.groups['PANEL'][0]['outputs'][0]
        for amount in (True, 0, 1_000_000, 1_689_999, 2_000_000, 2_000_001):
            with self.subTest(amount=amount), self.assertRaises(ValueError):
                dst['value'] = amount
                self.calculate()
        dst.update(value=1_700_000, scriptPublicKey=dict(version=0, script='79'))
        with self.assertRaises(ValueError):
            self.calculate()

    def test_setup_estimate_is_not_the_job_budget(self):
        change = [tx['outputs'][0] for stage, group in self.groups.items() if stage!='PANEL' for tx in group]
        for row in change[:3]:
            row['value'] -= 200_000
        change[3]['value'] -= 154_025
        self.assertEqual(self.calculate()['totalSompi'], 5_554_025)
        change[3]['value'] -= 1
        self.assertEqual(self.calculate()['totalSompi'], 5_554_026)
        self.limits['job36NonResponseCarrierFeePerInput'] = 499_999
        with self.assertRaisesRegex(ValueError, 'payer limit'):
            self.calculate()

    def test_unobserved_uses_are_not_claimed_as_outstanding(self):
        self.grants[(f'{30:0128x}', 0)]['purpose'] = 'supplierResponse'
        with self.assertRaisesRegex(ValueError, 'remaining'):
            self.calculate()

    def test_separate_supervisor_and_request_count(self):
        r = dict(self.calculate(), selected='tip', claim='one', genesis='gen')
        observed = dict(selected='tip', firstReceipt=dict(claim='one'), fees=r['feeSompi'], requests=0)
        summary = dict(observation=observed, genesis='gen', firstObservationComplete=True)
        self.assertTrue(reconcile(r, summary)['supervisorMatched'])
        for case in (dict(requests=False), dict(requests=4), dict(selected='other'),
                     dict(firstReceipt=dict(claim='two')), dict(fees=dict(worker=4_500_001, provider=299_999))):
            with self.subTest(case=case), self.assertRaises(ValueError):
                reconcile(r, dict(summary, observation=dict(observed, **case)))
        with self.assertRaises(ValueError):
            reconcile(r, dict(summary, genesis='other'))
