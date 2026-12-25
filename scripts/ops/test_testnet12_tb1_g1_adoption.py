import unittest,copy,struct
from unittest.mock import patch
import testnet12_tb1_g1_adoption as g

class StaticReview(unittest.TestCase):
    def setUp(self):
        self.p=g.policy()
        with patch.object(g.candidate.gen, 'prepare_review', wraps=g.candidate.gen.prepare_review) as fn:
            self.test_report=g.candidate.unsigned_trial(g.PRIOR,40000,'04'*64,150000,40000,self.p['initial'],
                self.p['successor'],self.p['windows'],indexed=True,service=316,successor_windows=self.p['windows'])
            self.args=copy.deepcopy(fn.call_args.args)

    def test_profile(self):
        r=g.review(*self.args)
        self.assertFalse(any(v for v in r.values() if type(v) is bool))
        self.assertNotEqual(r['firstSchedule'],r['successorRule'])
        self.assertEqual(r['remainingRoleBytes'],6084)
        self.assertFalse(r['referenceFees']['fourSignaturesFit'])
        self.assertEqual(r['referenceFees']['totalCapSompi'],3162273)

    def test_first(self):
        for field,value in [('deadlineExclusiveDaa',40017),('maxCandidates',3352),('suite',g.tb.PREVIEW_SUITE),
                            ('suite',g.tb.RC3_VECTOR_SUITE),('exposureSompi',100000001),('serviceUntilExclusive',40315)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                g.review(dict(self.args[0],**{field:value}),*self.args[1:])

    def test_successor(self):
        for field,value in [('activation_daa',40001),('max_shift',14),('receipt_calendar',True),
                            ('edge_commitments',[]),('prior_params','03'*32),('follow_plan',None)]:
            args=copy.deepcopy(self.args)
            args[2][field]=value
            with self.subTest(field=field),self.assertRaises(ValueError):
                g.review(*args)

    def test_duty(self):
        for field in ('service_from_daa','service_until_exclusive','evidence_until_exclusive','exposure_sompi','max_candidates'):
            args=copy.deepcopy(self.args)
            args[1][field]+=1
            with self.subTest(field=field), self.assertRaises(ValueError):
                g.review(*args)

    def test_initial_phases(self):
        for purpose in ('EXEC','PANEL','ROLE'):
            for field in ('deadlineExclusiveDaa','releaseFromDaa','vssAndFreezeBlue','freezePolicy'):
                args=copy.deepcopy(self.args)
                lane=args[0]['rounds'][purpose]
                if field=='vssAndFreezeBlue':lane[field][1]+=1
                elif field=='freezePolicy':lane[field]='11'*64
                else:lane[field]+=1
                with self.subTest(field=field),self.assertRaises(ValueError):
                    g.review(*args)

    def test_no_fictitious_opening(self):
        with self.assertRaises(ValueError):
            g.review(*self.args,opening=(bytes(400),150600,0))

    def test_separate_domains(self):
        with patch.object(g.candidate,'EXEC',g.tb.RC3_VECTOR_EXEC),self.assertRaises(ValueError):
            g.policy()
