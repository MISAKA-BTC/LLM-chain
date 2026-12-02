import unittest

from tb1_common_recovery_request import capacity_review, carrier_load
from test_tb1_common_recovery_request import proposal


class HandoverVoteCapacityTest(unittest.TestCase):
    def test_four_seat_forwarding_and_persisted_quorum(self):
        prior = capacity_review(proposal(), short_freeze=True)
        report = capacity_review(proposal(), short_freeze=True, authenticated_handover=True)
        self.assertNotIn('handoverVoteExchange', prior)
        exchange = report['handoverVoteExchange']
        self.assertEqual(exchange['bytesPerSuccessfulPush'], 4698)
        self.assertEqual(exchange['directedRoutesFourSeats'], 12)
        self.assertEqual(exchange['logicalBytesOnePushPerDirectedRoute'], 56376)
        self.assertEqual(report['privateExchange'], prior['privateExchange'])

        custody = report['releasedCustody']
        files = custody['sharedFilesPerSeat']
        self.assertEqual(files['handoverVoteJournal'], dict(count=1, bytesPerFile=920))
        self.assertEqual(files['handoverVotes'], dict(count=4, bytesPerFile=4628))
        self.assertEqual(files['handoverPacket'], dict(count=1, bytesPerFile=14292))
        for field in ('logicalBytesPerSeatExcludingCache', 'logicalBytesPerSeatWithColdCache'):
            self.assertEqual(custody[field] - prior['releasedCustody'][field], 33724)
        self.assertEqual(custody['filesPerSeatPerRound'], prior['releasedCustody']['filesPerSeatPerRound'])

    def test_recovery_payload_binds_keys_only_for_authenticated_handover(self):
        for authenticated, body_bytes in ((False, 1452), (True, 1708)):
            review = capacity_review(proposal(), short_freeze=True, authenticated_handover=authenticated)
            recovery, = (w for w in review['daaWindows'] if w['stage'] == 'recovery')
            fixed = 8 + body_bytes + 10520 + 1
            self.assertEqual(recovery['minimum'], carrier_load(1, fixed + 3 * 4628))
            self.assertEqual(recovery['maximum'], carrier_load(1, fixed + 4 * 4628))


if __name__ == '__main__':
    unittest.main()
