import unittest

from tb1_public_carrier_capacity import check_public_carriers


class PublicCarrierCapacityTest(unittest.TestCase):
    def setUp(self):
        self.purposes = ('EXEC', 'PANEL', 'ROLE')
        self.profile = {'partition': [500_000] * 6,
                        'phases': {p: [[500_000] * 6 for _ in range(9)] for p in self.purposes}}
        self.proposal = {'rounds': {p: {'vssAndFreezeBlue': [100, 105, 113, 129, 145, 155],
                                        'releaseFromDaa': 600, 'deadlineExclusiveDaa': 680}
                                    for p in self.purposes}}

    def test_every_stage_at_mass_and_transport_boundaries(self):
        self.profile["publicationPolicy"] = "TB1HCR01"
        # One qualifying blue window of width five needs ten complaints in one
        # block (48 distinct records). Correction, consistency and Ready use 16.
        payloads = [(1, 10, 4908), (2, 2, 5040), (3, 1, 4772), (4, 1, 4839),
                    (6, 1, 20472), (7, 1, 136)]
        stages = [(p, *stage) for p in self.purposes for stage in payloads]
        stages += [('EXEC', 5, 1, 72), ('ROLE', 5, 1, 236)]
        for purpose, phase, records, size in stages:
            row = self.profile['phases'][purpose][phase]
            row[4] = records * size
            row[:2] = [records * (18201 + size), records * (29964 + 4 * size)]
        # The PANEL freeze has no dedicated carrier in this check.
        self.profile['phases']['PANEL'][5][:2] = [0, 0]
        check_public_carriers(self.profile, self.proposal)
        for purpose, phase, _, _ in stages:
            for column in (0, 1, 4):
                with self.subTest(purpose=purpose, phase=phase, column=column):
                    row = self.profile['phases'][purpose][phase]
                    row[column] -= 1
                    with self.assertRaisesRegex(ValueError, purpose):
                        check_public_carriers(self.profile, self.proposal)
                    row[column] += 1

    def test_prior_profiles_keep_original_public_carrier_checks(self):
        self.profile['phases']['EXEC'][1][4] = 0
        for policy in (None, 'TB1SFR01'):
            self.profile['publicationPolicy'] = policy
            check_public_carriers(self.profile, self.proposal)

    def test_zero_width_is_rejected_before_mass_estimation(self):
        cuts = self.proposal['rounds']['PANEL']['vssAndFreezeBlue']
        cuts[1] = cuts[0]
        with self.assertRaisesRegex(ValueError, 'PANEL'):
            check_public_carriers(self.profile, self.proposal)

    def test_block_mass_applies_only_to_partition_mass_columns(self):
        self.profile['partition'][5] = 1_000_000
        check_public_carriers(self.profile, self.proposal)
        for column in range(2):
            self.profile['partition'][column] += 1
            with self.assertRaisesRegex(ValueError, 'partition'):
                check_public_carriers(self.profile, self.proposal)
            self.profile['partition'][column] -= 1


if __name__ == '__main__':
    unittest.main()
