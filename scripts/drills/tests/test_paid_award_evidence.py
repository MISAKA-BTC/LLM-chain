from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from collect_paid_launch_evidence import check_paid_award_link


class PaidAwardEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.final = dict(claim='claim', work='work', attempt='attempt', genesis='genesis',
                          close='close', slot=4, state=dict(workOwner='claim', attemptOwner='claim'))
        self.packet = dict(result=dict(claim='claim', work='work'), close='close', attempt='attempt',
                           reservation='reservation')
        self.observation = dict(
            award=dict(claim='claim', work='work', attempt='attempt', genesisHash='genesis',
                       reservation='reservation', source='source', awardBlock='award', coinbaseSompi=20),
            funding=dict(close='close', slot=4, sourceBlock='source', awardBlock='award', allocatedSompi=20),
        )

    def test_matching_funding_reference(self):
        check_paid_award_link(self.final, self.packet, self.observation)

    def test_other_final_work(self):
        self.packet['result']['work'] = 'other-work'
        with self.assertRaisesRegex(ValueError, 'Final rights'):
            check_paid_award_link(self.final, self.packet, self.observation)

    def test_spliced_funding_evidence(self):
        for field, wrong in [('close', 'other-close'), ('slot', 5), ('sourceBlock', 'other-source'),
                             ('awardBlock', 'other-award'), ('allocatedSompi', 19)]:
            with self.subTest(field=field):
                observation = deepcopy(self.observation)
                observation['funding'][field] = wrong
                with self.assertRaisesRegex(ValueError, 'funded award reference'):
                    check_paid_award_link(self.final, self.packet, observation)
