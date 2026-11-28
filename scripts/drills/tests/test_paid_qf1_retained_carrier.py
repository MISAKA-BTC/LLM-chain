import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_qf1_run import retained_carrier_id


class RetainedCarrierTests(unittest.TestCase):
    def setUp(self):
        self.signed = dict(version=0, lockTime=0, subnetworkId='ab', gas=0, payload='01', mass=1,
                           inputs=[dict(previousOutpoint=dict(transactionId='a', index=0),
                                        signatureScript='02', sequence=0, sigOpCount=1, verboseData=None)],
                           outputs=[dict(value=2, scriptPublicKey='03', verboseData=None)], verboseData=None)
        self.observed = copy.deepcopy(self.signed)
        self.observed['verboseData'] = dict(transactionId='id')
        self.observed['outputs'][0]['verboseData'] = dict(scriptPublicKeyAddress='address')

    def test_verbose_rpc_decoration_preserves_signed_identity(self):
        self.assertEqual(retained_carrier_id(self.signed, [self.observed]), 'id')

    def test_missing_payload_may_be_resubmitted(self):
        self.assertIsNone(retained_carrier_id(self.signed, [dict(payload='04')]))

    def test_same_payload_requires_the_signed_input_and_change(self):
        for group, key, value in [('inputs', 'signatureScript', '05'), ('outputs', 'value', 1)]:
            with self.subTest(group=group):
                changed = copy.deepcopy(self.observed)
                changed[group][0][key] = value
                with self.assertRaisesRegex(ValueError, 'differs from signed'):
                    retained_carrier_id(self.signed, [changed])

    def test_ambiguous_payload_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'differs from signed'):
            retained_carrier_id(self.signed, [self.observed, self.observed])
