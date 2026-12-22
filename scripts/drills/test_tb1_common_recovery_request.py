import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest

import tb1_common_recovery_request as r


def proposal():
    rounds = {}
    for i, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        policy = hashlib.sha3_512(b'MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1\0\0\0\1').hexdigest()
        rounds[purpose] = dict(vssAndFreezeBlue=[100, 104, 108, 112, 116, 120 + i],
                               releaseFromDaa=250 + i, deadlineExclusiveDaa=275,
                               freezePolicy=policy if purpose == 'PANEL' else 'fe' * 64)
    return dict(ruleset=dict(baseConsensusParamsId='cc' * 32, initialRecoveryActivationDaa=150,
                             commonRolesActivationDaa=150, stagePolicyId='ab' * 64), stableAnchor='aa' * 64, validFromDaa=200, deadlineExclusiveDaa=210,
                suite='dc' * 64, serviceFromDaa=220, serviceUntilExclusive=300, evidenceUntilExclusive=310,
                exposureSompi=10, maxCandidates=8, rounds=rounds,
                seats=[dict(operator=('%02x' % i) * 64, transactionId='af' * 64, index=i) for i in range(1, 5)])


def continuation(plan, blue_stride=200, daa_stride=100, role_placeholder=bytes(64), complaint_width=48, close_gap=10, common_expiry=None, release_gap=5,
                 *, next_suite='dc'*64, next_exec=None):
    opening = bytearray()
    for i, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        freeze = role_placeholder if purpose == 'ROLE' else bytes.fromhex(plan['rounds'][purpose]['freezePolicy'])
        if purpose == 'EXEC' and next_exec is not None:
            freeze = bytes.fromhex(next_exec)
        opening.extend(struct.pack('<8Q', 600, 600 + complaint_width, 670, 690, 720, 740 + close_gap*i, 350 + release_gap*i, common_expiry or 355 + release_gap*i) + freeze)
    opening.extend(struct.pack('<QQ', blue_stride, daa_stride))
    schedule = r.hash_bytes('MISAKA/TB1/common-role/rolling-schedule/v1', opening)
    terms = dict(next_suite=next_suite, next_schedule=schedule.hex(), service_from_daa=300,
                 service_until_exclusive=400, evidence_until_exclusive=415, exposure_sompi=10, max_candidates=8)
    raw = bytes.fromhex(terms['next_suite']) + schedule + struct.pack('<4QI', 300, 400, 415, 10, 8)
    plan['rounds']['ROLE']['freezePolicy'] = r.hash_bytes('MISAKA/TB1/common-role/terms/v1', raw).hex()
    return terms, bytes(opening)


class CommonRecoveryTest(unittest.TestCase):
    def test_selected_t12_dense_bounds_preserve_general_projection(self):
        rounds = proposal()['rounds']
        for name, start in (('EXEC', 457), ('PANEL', 136), ('ROLE', 818)):
            rounds[name]['vssAndFreezeBlue'] = [start + x for x in (0, 80, 108, 136, 164)] + [675 if name == 'PANEL' else start+188]
        report = r.public_capacity_review(rounds, signature_bytes=r.COMMON_SIGNATURE_BYTES)
        selected = r.joint_ready_replay_bounds(rounds, report, validated_t12=True)
        original = r.joint_ready_replay_bounds(rounds, report)
        self.assertEqual(original['jointReadyHistoryReadBounds']['transactionVectorBorshBytesPerBody'], 242178)
        self.assertEqual(original['jointReadySignatureChecksPerHistoryReplay']['upperBound'], 8200)
        history = selected['jointReadyHistoryReadBounds']
        self.assertEqual(history['transactionVectorBorshBytesPerBody'], 202272)
        self.assertEqual(history['totalSelectedBodies'], 328)
        self.assertEqual(history['coinbaseOutputLimit'], 482)
        self.assertEqual(selected['jointReadySignatureChecksPerHistoryReplay']['upperBound'], 7872)
        self.assertEqual(selected['rolePublicationReplay']['signatureChecksUpperBound'], 3940)
        self.assertEqual(selected['rolePublicationReplay']['projectedReadBytes'], 33388072)
        rounds['ROLE']['vssAndFreezeBlue'][0] -= 1
        with self.assertRaisesRegex(ValueError, 'exact common-duty'):
            r.joint_ready_replay_bounds(rounds, report, validated_t12=True)
        report = r.public_capacity_review(rounds, signature_bytes=r.COMMON_SIGNATURE_BYTES)
        over = r.joint_ready_replay_bounds(rounds, report, validated_t12=True)
        self.assertGreater(over['rolePublicationReplay']['projectedReadBytes'], 32 * 1024**2)

    def test_other_ruleset_cannot_claim_public_body_limits(self):
        plan = proposal()
        terms, opening = continuation(plan)
        with self.assertRaisesRegex(ValueError, 'public recovery ruleset'):
            r.review_role_continuation(plan, terms, opening, validated_t12=True)

    def test_paid_final_window_includes_last_funded_daa(self):
        duty = dict(court_clock=dict(notice=3799), post_final=dict(notice_width_daa=3783))
        rounds = dict(EXEC=dict(releaseFromDaa=252), PANEL=dict(releaseFromDaa=267))
        self.assertEqual(r.paid_final_window(rounds, duty)['latestPossibleFinalDaa'], 267)
        for release in (268, 295):
            with self.subTest(release=release), self.assertRaisesRegex(ValueError, 'precedes PANEL release'):
                r.paid_final_window(dict(rounds, PANEL=dict(releaseFromDaa=release)), duty)

    def test_public_initial_and_rolling_funded_final(self):
        plan = proposal()
        rules = dict(baseConsensusParamsId='4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e',
                     initialRecoveryActivationDaa=24618, commonRolesActivationDaa=24618,
                     stagePolicyId=r.ADOPTED_STAGE_POLICY_ID)
        self.assertIsNone(r.public_paid_duty(plan['ruleset']))
        plan['ruleset'] = rules
        terms, opening = continuation(plan)
        review = r.review_role_continuation(plan, terms, opening)
        self.assertEqual(review['initialFinalWindow']['latestPossibleFinalDaa'], 265)
        self.assertEqual(review['rollingFinalWindow']['latestPossibleFinalDaa'], 365)
        plan['rounds']['PANEL']['releaseFromDaa'] = 266
        with self.assertRaisesRegex(ValueError, 'precedes PANEL release'):
            r.review_role_continuation(plan, terms, opening)
        plan['rounds']['PANEL']['releaseFromDaa'] = 265
        terms, opening = continuation(plan, release_gap=16)
        with self.assertRaisesRegex(ValueError, 'precedes PANEL release'):
            r.review_role_continuation(plan, terms, opening)

    def test_native_preview_binds_exact_packet_assignment_ruleset_and_tip(self):
        from unittest.mock import Mock
        body, manifest = bytes(range(256)) * 6 + bytes(172), bytes(10520)
        assignment = r.hash_bytes(r.KEY_BOUND_RECOVERY_CONTEXT, body).hex()
        expected = dict(point='tip', assignment=assignment, commonRecoveryRuleset=body[64:96].hex())
        dag = dict(network='testnet-12', sink='tip')
        for changed, end_tip in (({}, 'tip'), ({'assignment': 'other'}, 'tip'),
                                 ({'commonRecoveryRuleset': 'other'}, 'tip'), ({}, 'other')):
            rpc = Mock()
            rpc.call.side_effect = [dag, {'genesisHash': r.GENESIS}, {'isSynced': True}, {'block': {'header': {'hash': 'tip', 'daaScore': '123'}}},
                                    dict(available=True, found=True, nowDaa=123, viewJson=json.dumps(expected | changed)),
                                    dict(dag, sink=end_tip)]
            if changed or end_tip != 'tip':
                with self.assertRaisesRegex(ValueError, 'differs'):
                    r.review_selected_assignment(rpc, body, manifest, b'')
            else:
                self.assertEqual(r.review_selected_assignment(rpc, body, manifest, b''), dict(expected, daa=123))
            self.assertEqual(rpc.call.call_args_list[4].args, ('getPalwFenceSchedule', {
                'view': 'tb1-common-recovery-preview', 'key': 'tip/' + (body + manifest).hex(),
            }))

    def test_immediate_preview_checks_template_clock_and_parent_commitment(self):
        from unittest.mock import Mock
        body, manifest = bytes(1708), bytes(10520)
        dag = dict(network='testnet-12', sink='tip', virtualParentHashes=['tip'], virtualDaaScore=12)
        root = 'ab' * 64
        parent = dict(hash='tip', daaScore=12, blueScore=17)
        candidate = dict(daaScore=12, blueScore=20, parentsByLevel=[['tip']], palwStateRoot=root)
        review = dict(point='tip', assignment=r.hash_bytes(r.KEY_BOUND_RECOVERY_CONTEXT, body).hex(),
                      commonRecoveryRuleset=body[64:96].hex(), candidateClock=[12, 20], committedRoot=root)
        for template_change, reply_change in [
                ({}, {}), ({'parentsByLevel': [['other']]}, {}),
                ({'blueScore': 17}, {}), ({'daaScore': 11}, {}),
                ({}, {'committedRoot': 'cd'*64}), ({}, {'candidateClock': [12, 18]})]:
            with self.subTest(template=template_change, reply=reply_change):
                rpc = Mock()
                rpc.call.side_effect = [dag, {'genesisHash': r.GENESIS}, {'isSynced': True},
                                        {'block': {'header': parent}},
                                        {'isSynced': True, 'block': {'header': candidate | template_change,
                                          'transactions': [{'subnetworkId': '01'+'00'*19}]}},
                                        dict(available=True, found=True, nowDaa=12, viewJson=json.dumps(review | reply_change)),
                                        {'isSynced': True, 'block': {'header': candidate,
                                          'transactions': [{'subnetworkId': '01'+'00'*19}]}}, dag]
                if template_change or reply_change:
                    with self.assertRaisesRegex(ValueError, 'differs'):
                        r.review_selected_assignment(rpc, body, manifest, b'', 'address')
                else:
                    self.assertEqual(r.review_selected_assignment(rpc, body, manifest, b'', 'address')['committedRoot'], root)
                    self.assertTrue(rpc.call.call_args_list[5].args[1]['key'].endswith('/12/20'))

    def test_template_slots_exclude_competitors_and_allow_payments(self):
        coin = dict(subnetworkId="01"+"00"*19)
        pay = dict(subnetworkId="00"*20)
        r.check_recovery_template_slots(dict(transactions=[coin, pay]))
        for rows in ([], [pay], [coin, coin], [coin, {}], [coin, dict(subnetworkId="xx"*20)],
                     [coin, pay, dict(subnetworkId="4b"+"00"*19)]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                r.check_recovery_template_slots(dict(transactions=rows))

    def test_native_preview_rejects_wrong_genesis_and_unsynced_peer(self):
        from unittest.mock import Mock
        dag = dict(network='testnet-12', sink='tip')
        for replies, reason in [([dag, {'genesisHash': '00' * 64}], 'genesis'),
                                ([dag, {'genesisHash': r.GENESIS}, {'isSynced': False}], 'synchronized')]:
            with self.subTest(reason=reason):
                rpc = Mock()
                rpc.call.side_effect = replies
                with self.assertRaisesRegex(ValueError, reason):
                    r.review_selected_assignment(rpc, bytes(1708), bytes(10520), b'')
                self.assertEqual(rpc.call.call_count, len(replies))

    def test_role_continuation_opens_both_signed_commitments(self):
        plan = proposal()
        terms, schedule = continuation(plan)
        reviewed = r.review_role_continuation(plan, terms, schedule)
        self.assertEqual(reviewed['earliestHandoverDaa'], 300)
        self.assertEqual(reviewed['lastHandoverBlue'], 598)
        with self.assertRaisesRegex(ValueError, 'ROLE freeze policy'):
            r.review_role_continuation(plan, dict(terms, exposure_sompi=12), schedule)
        with self.assertRaisesRegex(ValueError, 'rolling schedule'):
            r.review_role_continuation(plan, terms, schedule[:-1] + b'1')

    def test_committed_but_unusable_role_openings_are_refused(self):
        for options, reason in [({'daa_stride': 99}, 'cannot roll forward'),
                                ({'blue_stride': 160}, 'cannot roll forward'),
                                ({'role_placeholder': bytes([1])*64}, 'ROLE schedule opening')]:
            with self.subTest(options=options):
                plan = proposal()
                terms, opening = continuation(plan, **options)
                with self.assertRaisesRegex(ValueError, reason):
                    r.review_role_continuation(plan, terms, opening)

    def test_role_freeze_leaves_space_for_authenticated_handover_in_both_generations(self):
        from unittest.mock import patch
        profile = dict(publicationPolicy='TB1HCR01', maxOpenAssignments=4, partition=[100]*6,
                       phases={p: [[1]*6 for _ in range(9)] for p in proposal()['rounds']})
        with patch.object(r, 'check_public_carriers'):
            for initial, rolling in ((13, 14), (14, 13), (14, 14)):
                plan = proposal()
                plan['rounds']['ROLE']['vssAndFreezeBlue'][5] = 600 - initial
                terms, opening = continuation(plan, blue_stride=160 + rolling)
                if min(initial, rolling) == 13:
                    transition = 'initial' if initial == 13 else 'rolling'
                    with self.assertRaisesRegex(ValueError, f'{transition} ROLE handover'):
                        r.review_role_continuation(plan, terms, opening, profile)
                else:
                    result = r.review_role_continuation(plan, terms, opening, profile)
                    self.assertEqual(result['roleHandoverBlueGaps'], dict(initial=14, rolling=14, minimum=14))

    def test_cli_needs_visibility_after_role_and_certificate_in_both_generations(self):
        from unittest.mock import patch
        profile = dict(publicationPolicy='TB1HCR01', maxOpenAssignments=4, partition=[100]*6,
                       phases={p: [[1]*6 for _ in range(9)] for p in proposal()['rounds']})
        with patch.object(r, 'check_public_carriers'):
            for initial, rolling in ((14, 16), (15, 16), (16, 14), (16, 15), (16, 16)):
                plan = proposal()
                plan['rounds']['ROLE']['vssAndFreezeBlue'][5] = 600 - initial
                terms, opening = continuation(plan, blue_stride=160 + rolling)
                # A native opening can meet the original 14-position lower bound.
                native = r.review_role_continuation(plan, terms, opening, profile)
                self.assertEqual(native['roleHandoverBlueGaps']['minimum'], 14)
                if min(initial, rolling) < 16:
                    which = 'initial' if initial < 16 else 'rolling'
                    with self.assertRaisesRegex(ValueError, f'{which} ROLE handover needs at least 16'):
                        r.review_role_continuation(plan, terms, opening, profile, parent_carriage=True)
                else:
                    cli = r.review_role_continuation(plan, terms, opening, profile, parent_carriage=True)
                    self.assertEqual(cli['roleHandoverBlueGaps'], dict(initial=16, rolling=16, minimum=16))

    def test_rolling_capacity_can_exceed_initial_handover_capacity(self):
        from unittest.mock import patch
        plan = proposal()
        for purpose in ('EXEC', 'PANEL'):
            plan['rounds'][purpose]['deadlineExclusiveDaa'] = 270
        terms, opening = continuation(plan, common_expiry=370)
        phases = {purpose: [[1]*6 for _ in range(9)] for purpose in plan['rounds']}
        for stages in phases.values():
            stages[8][5] = 10
        profile = dict(publicationPolicy='TB1HCR01', phases=phases, partition=[100]*6, maxOpenAssignments=2)
        # Isolate calendar capacity from the independent carrier size check.
        with patch.object(r, 'check_public_carriers'):
            report = r.review_role_continuation(plan, terms, opening, profile)
            self.assertEqual(report['certificateOverlapLowerBound']['required'][5], 65)
            self.assertEqual(report['rollingCertificateOverlapLowerBound']['required'][5], 69)
            profile['partition'][5] = 68
            with self.assertRaisesRegex(ValueError, 'calendar needs 69'):
                r.review_role_continuation(plan, terms, opening, profile)

    def test_initial_retention_at_second_handover_uses_exclusive_deadline(self):
        from unittest.mock import patch
        plan = proposal()
        terms, opening = continuation(plan, common_expiry=370)
        phases = {p: [[1]*6 for _ in range(9)] for p in plan['rounds']}
        profile = dict(publicationPolicy='TB1HCR01', phases=phases, partition=[100]*6, maxOpenAssignments=2)
        with patch.object(r, 'check_public_carriers'):
            plan['evidenceUntilExclusive'] = 369   # latest possible certificate DAA
            review = r.review_role_continuation(plan, terms, opening, profile)['rollingCertificateOverlapLowerBound']
            self.assertEqual(review['minimumOpenAssignments'], 2)
            self.assertFalse(review['withInitialAndPredecessorCasesStillOpen']['fits'])
            plan['evidenceUntilExclusive'] = 370
            with self.assertRaisesRegex(ValueError, 'needs 3 open assignments'):
                r.review_role_continuation(plan, terms, opening, profile)
            profile['maxOpenAssignments'] = 3
            overlap = r.review_role_continuation(plan, terms, opening, profile)['rollingCertificateOverlapLowerBound']
            self.assertEqual(overlap['minimumOpenAssignments'], 3)
            self.assertEqual(overlap['required'][5], review['required'][5] + 3)

    def test_rolling_retention_across_many_generations(self):
        rounds = proposal()['rounds']
        phases = {p: [[1]*6 for _ in range(9)] for p in rounds}
        profile = dict(phases=phases, partition=[20]*6, maxOpenAssignments=5)
        # Latest certificate at 274. At exactly 574 the third older
        # generation has expired; one DAA later it is still mandatory.
        for expiry, count in [(574, 4), (575, 5)]:
            result = r.rolling_retention_floor(profile, rounds, expiry, 100, 200)
            self.assertEqual(result['minimumOpenAssignments'], count)
            self.assertEqual(result['minimumPhase8Resources'], [3 * count]*6)
            self.assertEqual(result['minimumCombinedResources'], [3 * count + 2 + 3]*6)
        with self.assertRaisesRegex(ValueError, 'certification with retained generations needs 20 in column 1'):
            r.rolling_retention_floor(dict(profile, partition=[20, 19, 20, 20, 20, 20]), rounds, 575, 100, 200)
        with self.assertRaisesRegex(ValueError, '5 open assignments'):
            r.rolling_retention_floor(dict(profile, maxOpenAssignments=4), rounds, 575, 100, 200)
        with self.assertRaisesRegex(ValueError, '15 in column 5'):
            r.rolling_retention_floor(dict(profile, partition=[15]*5 + [14]), rounds, 575, 100, 200)

    def test_public_candidate_preserves_court_mass_and_three_generation_retention(self):
        policy_path = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/testnet12-tb1-stage-policy-candidate.json'
        profile = json.loads(policy_path.read_text())
        policy_id = '3838ad85b86b662e01d89207413b757dfbe84c4687f960a3e87b6e513b913173bd5949f730e36ea0ed808b796a3d6296251898bfb6c991060d97f2aac2d210cb'
        r.reviewed_stage_policy(profile, policy_id)
        def generation(index):
            blue, daa = 360 * index, 180 * index
            rounds = {}
            for purpose, start, close, release, expiry in [('EXEC', 114, 220, 110, 116), ('PANEL', 10, 236, 118, 124),
                                                             ('ROLE', 220, 326, 170, 176)]:
                rounds[purpose] = dict(vssAndFreezeBlue=[blue + start + d for d in (0, 50, 68, 86, 104)] + [blue + close],
                                       releaseFromDaa=daa + release, deadlineExclusiveDaa=daa + expiry)
            return dict(rounds=rounds, validFromDaa=daa, serviceUntilExclusive=daa + 180, evidenceUntilExclusive=daa + 320)
        initial, prior, successor = map(generation, range(3))
        r.check_public_carriers(profile, initial)
        room = r.external_mass_review(profile, [90199, 226596])
        self.assertEqual(room['margin'], dict(computeMass=309801, transientMass=13404))
        open_cases = r.certificate_overlap_capacity(profile, prior, successor, initial=initial)['withInitialAndPredecessorCasesStillOpen']
        self.assertTrue(open_cases['fits'])
        self.assertEqual(open_cases['required'], [94407, 249108, 640, 5242880, 3276800, 9437184])
        self.assertEqual(open_cases['minimumOpenAssignments'], 3)

        replay_profile = json.loads(policy_path.with_name('testnet12-tb1-stage-policy-ready-replay-candidate.json').read_text())
        r.reviewed_stage_policy(replay_profile, r.ADOPTED_STAGE_POLICY_ID)
        r.check_public_carriers(replay_profile, initial)
        report = r.joint_ready_replay_bounds(initial['rounds'], r.public_capacity_review(initial['rounds'], signature_bytes=r.COMMON_SIGNATURE_BYTES))
        self.assertEqual(report['roleReadyReplay'], dict(selectedBodies=104, projectedReadBytes=104*(242178+80)+8,
                                                        signatureChecksUpperBound=2600))
        publication = report['rolePublicationReplay']
        self.assertEqual(publication, dict(selectedBodies=105, projectedReadBytes=25194840 + 242178 + 64,
                                          signatureChecksUpperBound=2604, maxReleaseBatchBytes=20472,
                                          maxRecoveryMatrixCells=80, maxFieldMulAddCalls=360, maxFieldInverseCalls=16))
        self.assertGreaterEqual(replay_profile['phases']['ROLE'][7][3], publication['projectedReadBytes'])
        for phase in (5, 7):
            work, io = replay_profile['phases']['ROLE'][phase][2:4]
            self.assertGreaterEqual(work, report['roleReadyReplay']['signatureChecksUpperBound'])
            self.assertGreaterEqual(io, report['roleReadyReplay']['projectedReadBytes'])
        checked = r.certificate_overlap_capacity(replay_profile, prior, successor, initial=initial)['withInitialAndPredecessorCasesStillOpen']
        self.assertTrue(checked['fits'])
        self.assertEqual(checked['required'], [94407, 249108, 12672, 103809024, 3276800, 9437184])
        self.assertEqual(r.external_mass_review(replay_profile, [90199, 226596])['margin'], room['margin'])

    def test_old_case_headroom_counts_assignments_and_all_retained_columns(self):
        rounds = proposal()['rounds']
        stages = [[[1]*6 for _ in range(8)] + [[0, 0, 0, 2, 0, 3]] for _ in rounds]
        profile = dict(phases=dict(zip(rounds, stages)), partition=[100]*6, maxOpenAssignments=9)
        # Five ordinary generations; combined IO=35 and stock=50.
        profile['partition'][3] = 47
        profile['partition'][5] = 70
        report = r.rolling_retention_floor(profile, rounds, 575, 100, 200)['expiredAssignmentsWithOpenCases']
        self.assertEqual(report['perAssignmentResources'], [0, 0, 0, 6, 0, 9])
        self.assertEqual(report['upperBoundAdditionalAssignments'], 2)
        self.assertEqual(report['limiting'], ['ioBytes', 'retainedBytes'])
        profile['maxOpenAssignments'] = 5
        report = r.rolling_retention_floor(profile, rounds, 575, 100, 200)['expiredAssignmentsWithOpenCases']
        self.assertEqual(report['upperBoundAdditionalAssignments'], 0)
        self.assertEqual(report['limiting'], ['openAssignments'])

    def test_handover_certificate_needs_simultaneous_retention(self):
        old = proposal()
        new = proposal()
        for schedule in new['rounds'].values():
            schedule.update(vssAndFreezeBlue=[600, 660, 720, 780, 840, 900],
                            releaseFromDaa=350, deadlineExclusiveDaa=360)
        new.update(validFromDaa=300, evidenceUntilExclusive=415)
        phases = {purpose: [[1]*6 for _ in range(9)] for purpose in old['rounds']}
        for stages in phases.values():
            stages[8][5] = 10
        profile = dict(phases=phases, partition=[100]*6, maxOpenAssignments=2)
        overlap = r.certificate_overlap_capacity(profile, old, new)
        # At DAA 274 the old three releases and certificates still reserve six
        # units alongside 60 retained units. Three new blue slices add three.
        self.assertEqual(overlap['required'][5], 69)
        profile['partition'][5] = 68
        for plan in (old, new):
            r.single_assignment_capacity(profile, plan)
        with self.assertRaisesRegex(ValueError, 'column 5'):
            r.certificate_overlap_capacity(profile, old, new)
        # Only ROLE is still publishing at handover. An unresolved old case
        # carries all three retention slices through the successor's releases.
        for purpose in ('EXEC', 'PANEL'):
            old['rounds'][purpose]['deadlineExclusiveDaa'] = 270
        profile['partition'][5] = 65
        review = r.certificate_overlap_capacity(profile, old, new)
        self.assertEqual(review['required'][5], 65)
        held = review['withPredecessorCaseStillOpen']
        self.assertEqual(held['required'][5], 69)
        self.assertEqual(held['additionalPartitionNeeded'], [0, 0, 0, 0, 0, 4])
        self.assertFalse(held['fits'])
        profile.update(maxOpenAssignments=1, partition=[100]*6)
        with self.assertRaisesRegex(ValueError, 'two simultaneous'):
            r.certificate_overlap_capacity(profile, old, new)

    def test_signing_artifacts_require_explicit_policy(self):
        script = Path(r.__file__).resolve()
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / 'out'
            for option in ('--review-out', '--body-out', '--carrier-out'):
                result = subprocess.run([os.sys.executable, script, 'manifest', 'proposal', option, target],
                                        capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('--stage-policy is required', result.stderr)
                self.assertFalse(target.exists())

    def test_key_bound_review_matches_signed_seat_order(self):
        from contextlib import redirect_stderr, redirect_stdout
        from io import StringIO
        from unittest.mock import patch

        manifest = bytes(10520)
        predecessor = r.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', manifest).hex()
        plan = proposal()
        plan['ruleset']['baseConsensusParamsId'] = '4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e'
        plan['ruleset']['commonRolesActivationDaa'] = plan['ruleset']['initialRecoveryActivationDaa']
        rows = [[499999]*5 + [9<<20]] + [[1]*6 for _ in range(27)]
        for i, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
            stages = rows[1+9*i:10+9*i]
            for row in stages[1:8]:
                row[:2] = [50000, 115000]
                row[4] = 21000
            for row in stages[1:6]:
                row[1] = 51000
            stages[8][5] = 607067
            schedule = plan['rounds'][purpose]
            schedule.update(vssAndFreezeBlue=[100, 180, 240, 300, 360, 380+9*i],
                            releaseFromDaa=250+5*i, deadlineExclusiveDaa=255+5*i)
        terms, opening = continuation(plan)
        profile = dict(partition=rows[0], phases=dict(EXEC=rows[1:10], PANEL=rows[10:19], ROLE=rows[19:]),
                       maxOpenAssignments=2, publicationPolicy='TB1HCR01')
        wire = b''.join(struct.pack('<6Q', *row) for row in rows) + struct.pack('<H', 2)
        plan['ruleset']['stagePolicyId'] = r.hash_bytes('MISAKA/TB1/stage-capacity-policy/authenticated-handover/v1', wire).hex()
        with tempfile.TemporaryDirectory() as tmp, patch.object(r, 'PREDECESSOR', predecessor):
            root = Path(tmp)
            def save(name, value):
                path = root / name
                path.write_text(json.dumps(value))
                return str(path)
            args = ['review', save('manifest', dict(planBorshHex=manifest.hex(), planId=predecessor)), save('proposal', plan)]
            out = StringIO()
            with patch('sys.argv', args), redirect_stdout(out):
                r.main()
            self.assertIsNone(json.loads(out.getvalue())['assignment'])
            keyfiles = []
            for seat in range(4):
                keys = [bytes([1 + seat*4 + k]) * 2592 for k in range(4)]
                hashes = [r.hash_bytes('MISAKA/TB1/common-role/channel-key/v2', key).hex() for key in keys]
                keyfiles.append(save(str(seat), dict(algorithm='ML-DSA-87', signingKeyHex=keys[0].hex(), endpointKey=hashes[0],
                    channels=[dict(purpose=p, publicKeyHex=k.hex(), commitment=h)
                              for p,k,h in zip(('EXEC','PANEL','ROLE'),keys[1:],hashes[1:])])))
            packet = root / 'packet'
            args += ['--stage-policy', save('policy', profile), '--review-out', str(packet), '--successor-public-keys', *keyfiles]
            errors = StringIO()
            with patch('sys.argv', args + ['--protected-block-mass', '1', '1']), redirect_stderr(errors), self.assertRaises(SystemExit):
                r.main()
            self.assertIn('authenticated stage capacity table', errors.getvalue())
            self.assertFalse(packet.exists())
            policy_patch = patch.object(r, 'ADOPTED_STAGE_POLICY_ID', plan['ruleset']['stagePolicyId'])
            policy_patch.start()
            self.addCleanup(policy_patch.stop)
            from palw_fleet_pin import recovery_boundary
            lead_patch = patch('palw_fleet_pin.RECOVERY_LEAD_DAA', 16)
            lead_patch.start()
            self.addCleanup(lead_patch.stop)
            identity = dict(genesis=r.GENESIS, params=plan['ruleset']['baseConsensusParamsId'], schedule='ff'*32)
            fleet = dict(checkpoint=dict(daa=130, **identity),
                         nodes=[dict(peer=str(i), virtualDaa=131+i, **identity) for i in range(4)])
            fleet['initialRecoveryBoundary'] = recovery_boundary(fleet)
            args += ['--fleet-boundary', save('fleet', fleet)]
            mismatch = json.loads(json.dumps(plan))
            mismatch['ruleset']['initialRecoveryActivationDaa'] += 1
            mismatch['ruleset']['commonRolesActivationDaa'] += 1
            errors = StringIO()
            with patch('sys.argv', [*args[:2], save('other-plan', mismatch), *args[3:], '--protected-block-mass', '1', '1']), redirect_stderr(errors), self.assertRaises(SystemExit):
                r.main()
            self.assertIn('differs from the fixed fleet boundary', errors.getvalue())
            self.assertFalse(packet.exists())
            errors = StringIO()
            with patch('sys.argv', args + ['--protected-block-mass', '2', '2']), redirect_stderr(errors), self.assertRaises(SystemExit):
                r.main()
            self.assertIn('only 1 remain outside TB1', errors.getvalue())
            self.assertFalse(packet.exists())
            errors = StringIO()
            for protection in ([], ['--protected-block-mass', '0', '1'], ['--protected-block-mass', '1', '0']):
                errors = StringIO()
                with patch('sys.argv', args + protection), redirect_stderr(errors), self.assertRaises(SystemExit):
                    r.main()
                self.assertIn('export requires --protected-block-mass', errors.getvalue())
                self.assertFalse(packet.exists())
            args += ['--protected-block-mass', '1', '1']
            expired = [('tip', 99, plan['deadlineExclusiveDaa'], 1000), ('parent', 98, 209, 0)]
            with patch('sys.argv', args + ['--timing-rpc-port', '1']), patch('misaka_wrpc_json.WsRpc'), \
                    patch.object(r, 'observe_timing', return_value=expired), redirect_stderr(errors), self.assertRaises(SystemExit):
                r.main()
            self.assertIn('parent-state visibility and four CLI key registrations', errors.getvalue())
            self.assertFalse(packet.exists())
            with patch('sys.argv', args), redirect_stderr(errors), self.assertRaises(SystemExit):
                r.main()
            self.assertIn('requires --role-continuation', errors.getvalue())
            self.assertFalse(packet.exists())
            opening_path = root / 'opening.borsh'
            for suite, execution in ((r.PREVIEW_SUITE, r.PREVIEW_EXEC), (r.G1_SUITE, r.G1_EXEC),
                                     (r.RC3_VECTOR_SUITE, r.RC3_VECTOR_EXEC)):
                for field in ('suite', 'exec', 'next_suite', 'next_exec'):
                    candidate = json.loads(json.dumps(plan))
                    if field == 'suite':
                        candidate['suite'] = suite
                    if field == 'exec':
                        candidate['rounds']['EXEC']['freezePolicy'] = execution
                    next_terms, next_opening = continuation(candidate,
                        next_suite=suite if field == 'next_suite' else plan['suite'],
                        next_exec=execution if field == 'next_exec' else plan['rounds']['EXEC']['freezePolicy'])
                    opening_path.write_bytes(next_opening)
                    candidate_args = args.copy()
                    candidate_args[2] = save('unsigned-plan', candidate)
                    candidate_args += ['--role-continuation', save('unsigned-terms', next_terms), str(opening_path)]
                    for option in ('--review-out', '--body-out', '--carrier-out'):
                        errors = StringIO()
                        command = [option if arg == '--review-out' else arg for arg in candidate_args]
                        with self.subTest(field=field, option=option, suite=suite), patch('sys.argv', command), \
                                redirect_stderr(errors), self.assertRaises(SystemExit):
                            r.main()
                        self.assertIn('unsigned preview or G1 policies', errors.getvalue())
                        self.assertFalse(packet.exists())
            for gap in (7, 8, 9):
                candidate = json.loads(json.dumps(plan))
                candidate_terms, candidate_opening = continuation(candidate, close_gap=gap)
                opening_path.write_bytes(candidate_opening)
                candidate_args = args.copy()
                candidate_args[2] = save('rolling-plan', candidate)
                candidate_args += ['--role-continuation', save('rolling-terms', candidate_terms), str(opening_path)]
                if gap < 9:
                    with patch('sys.argv', candidate_args), redirect_stderr(errors), self.assertRaises(SystemExit):
                        r.main()
                    self.assertIn('successor rolling schedule cannot include a paid Original', errors.getvalue())
                    self.assertFalse(packet.exists())
                else:
                    with patch('sys.argv', candidate_args), redirect_stdout(StringIO()):
                        r.main()
                    packet.unlink()
            opening_path.write_bytes(opening)
            args += ['--role-continuation', save('terms.json', terms), str(opening_path)]
            out = StringIO()
            with patch('sys.argv', args), redirect_stdout(out):
                r.main()
            report = json.loads(out.getvalue())
            initial = report['reviewedStagePolicy']['jointReadyReservation']
            rolling = report['roleContinuation']['jointReadyReservation']
            for bound in (initial, rolling):
                self.assertEqual(bound['reservedReadBytes'], profile['phases']['EXEC'][5][3])
                self.assertEqual(bound['additionalBytesForProjectedBound'], bound['projectedReadBytes'] - bound['reservedReadBytes'])
                self.assertEqual(bound['reservedWorkUnits'], profile['phases']['EXEC'][5][2])
            calendar = report['roleContinuation']['projectedIoCalendar']
            self.assertEqual(calendar['execPhase5Bytes'], initial['projectedReadBytes'])
            self.assertGreater(calendar['peakReservedReadBytes'], calendar['execPhase5Bytes'])
            self.assertEqual(calendar['additionalPartitionBytes'], calendar['peakReservedReadBytes'] - profile['partition'][3])
            combined = report['roleContinuation']['projectedReplayCalendar']
            self.assertGreaterEqual(combined['peakReadBytes'], calendar['peakReservedReadBytes'])
            self.assertEqual(combined['additionalPartitionBytes'], combined['peakReadBytes'] - profile['partition'][3])
            stages = combined['stages']
            self.assertEqual(stages['jointReadyReservation']['additionalReadBytes'], initial['additionalBytesForProjectedBound'])
            for key, phase in (('roleReadyReplay', 5), ('rolePublicationReplay', 7)):
                stage = stages[key]
                work, io = profile['phases']['ROLE'][phase][2:4]
                self.assertEqual((stage['phase'], stage['reservedWorkUnits'], stage['reservedReadBytes']), (phase, work, io))
                bounds = [r.joint_ready_replay_bounds(plan['rounds'], r.public_capacity_review(
                    plan['rounds'], signature_bytes=r.COMMON_SIGNATURE_BYTES))[key], report['roleContinuation'][key]]
                self.assertEqual(stage['additionalReadBytes'], max(io, *(x['projectedReadBytes'] for x in bounds))-io)
                self.assertEqual(stage['additionalSignatureChecks'], max(work, *(x['signatureChecksUpperBound'] for x in bounds))-work)
            self.assertGreater(initial['projectedReadBytes'], rolling['projectedReadBytes'])
            self.assertGreater(initial['signatureChecksUpperBound'], rolling['signatureChecksUpperBound'])
            self.assertIn('required', report['roleContinuation']['singleAssignmentCapacity'])
            self.assertIn('required', report['roleContinuation']['certificateOverlapLowerBound'])
            narrow_plan = json.loads(json.dumps(plan))
            narrow_terms, narrow_schedule = continuation(narrow_plan, complaint_width=30)
            with self.assertRaisesRegex(ValueError, 'EXEC complaint must fit 2 complete carrier'):
                r.review_role_continuation(narrow_plan, narrow_terms, narrow_schedule, profile)
            body = packet.read_bytes()[:-len(manifest)]
            self.assertEqual(len(body), 1708)
            self.assertEqual(report['assignment'], r.hash_bytes(r.KEY_BOUND_RECOVERY_CONTEXT, body).hex())
            for i, seat in enumerate(plan['seats']):
                self.assertEqual(report['successorKeyBindings'][i],
                                 dict(seat=i, **seat, keyCommitment=body[1452+64*i:1516+64*i].hex()))

    def test_external_mass_is_outside_the_whole_partition(self):
        profile = dict(partition=[80000, 198984, 1, 1, 1, 1])
        review = r.external_mass_review(profile, None)
        self.assertIsNone(review['protectedRequirements'])
        self.assertEqual(review['outsideTb1Partition'], dict(computeMass=420000, transientMass=301016))
        self.assertEqual(r.external_mass_review(profile, [420000, 301016])['margin'], dict(computeMass=0, transientMass=0))
        for needs in ([420001, 301016], [420000, 301017], [0, -1]):
            with self.assertRaises(ValueError):
                r.external_mass_review(profile, needs)

        for column in (0, 1):
            partition = list(profile['partition'])
            partition[column] = 500000
            with self.assertRaisesRegex(ValueError, 'leaves no block Mass'):
                r.external_mass_review(dict(partition=partition, publicationPolicy='TB1HCR01'), None)

    def test_preparation_widths_beside_role_publication_and_protected_traffic(self):
        report = r.public_capacity_review(proposal()['rounds'], signature_bytes=r.COMMON_SIGNATURE_BYTES)
        for protected, capacities, widths in [
            ((71201, 196284), [2, 2, 2, 2], [24, 8, 8, 8]),
            ((90199, 226596), [1, 1, 1, 1], [48, 16, 16, 16]),
            ((0, 500000), [0]*4, [None]*4),
        ]:
            room = r.public_preparation_room(report, protected)
            for purpose in proposal()['rounds']:
                rows = [w for w in room['stages'] if w['purpose'] == purpose]
                self.assertEqual([w['maximumCarriersPerBlock'] for w in rows], capacities)
                self.assertEqual([w['minimumWidthBlue'] for w in rows], widths)
                self.assertFalse(any(w['fitsIndividually'] for w in rows))

    def test_projection_distinguishes_missing_anchor_from_missing_transport_slot(self):
        rounds = {p: dict(vssAndFreezeBlue=[1, 49, 65, 81, 97, 100]) for p in ('EXEC', 'PANEL', 'ROLE')}
        phases = {p: [[0]*6 for _ in range(9)] for p in rounds}
        for w in r.public_capacity_review(rounds, signature_bytes=4627)['publicVssStageEnvelopes']:
            stage = ['complaint','correction','consistent','ready'].index(w['stage'])+1
            size = w['payloadBytesPerRecord']
            load = r.carrier_load(1, size)
            phases[w['purpose']][stage] = [load['computeMass'], load['transientMass'], 0, 0, size, 0]
        for omitted, counts in [(None,(1,1,1)), (1,(0,1,0)), (2,(1,0,0)), (49,(0,0,0))]:
            samples = [(None, blue, 0, 0) for blue in range(97,-1,-1) if blue != omitted]
            result = r.vss_inclusion_windows(rounds, 0, samples, phases)
            self.assertEqual(result['complete'], 1)
            self.assertEqual(tuple(result[k] for k in ('exactVssAnchors','fullStageTransportRoom','both')), counts)
        self.assertEqual(r.vss_inclusion_windows(rounds, 0, samples[1:], phases)['complete'], 0)
        # One extra slot in the last phase gives enough capacity without an exact Ready.
        for row in rounds.values():
            row['vssAndFreezeBlue'][4] = 98
        samples = [(None, blue, 0, 0) for blue in range(99, -1, -1) if blue != 98]
        result = r.vss_inclusion_windows(rounds, 0, samples, phases)
        self.assertEqual(result['fullStageTransportRoom'], 2)
        self.assertEqual(result['exactVssAnchors'], 1)
        self.assertEqual(result['both'], 1)

    def test_joint_ready_checks_exact_cuts_open_interval_and_exclusive_daa(self):
        rounds = dict(EXEC=dict(vssAndFreezeBlue=[0, 0, 0, 0, 4, 6], releaseFromDaa=103),
                      PANEL=dict(vssAndFreezeBlue=[0, 0, 0, 0, 2, 12]))
        for omitted, delta, expected in [(None, 2, (0,0,0,1)), (None, 3, (0,0,1,0)),
                                          (2, 2, (1,0,0,0)), (4, 2, (1,0,0,0)), (5, 2, (0,1,0,0))]:
            samples = [(None, i, 50+(delta if i>=5 else 0), 0) for i in range(6,-1,-1) if i != omitted]
            result = r.joint_ready_projection(rounds, 0, 100, samples)
            self.assertEqual(result['complete'], 1)
            self.assertEqual(tuple(result[k] for k in ('missingReadyCut','noCandidateBeforeClose',
                                                       'reachedReleaseDaa','candidateBeforeRelease')), expected)
            self.assertEqual(result['minimumReleaseDaaOffsetCoveringEligibleSample'], delta+1 if omitted is None else None)

    def test_exec_close_requires_exact_blue_strictly_before_release(self):
        rounds = dict(EXEC=dict(vssAndFreezeBlue=[0, 0, 0, 0, 4, 6], releaseFromDaa=103),
                      PANEL=dict(vssAndFreezeBlue=[0, 0, 0, 0, 2, 12]))
        for close_delta, expected in [(None, (1, 0, 0)), (3, (0, 1, 0)), (2, (0, 0, 1))]:
            samples = [(None, i, 50 + (3 if i == 7 else close_delta if i == 6 else 0), 0)
                       for i in (7, 6, 5, 4, 2, 0) if i != 6 or close_delta is not None]
            review = r.joint_ready_projection(rounds, 0, 100, samples)
            self.assertEqual(review['candidateBeforeRelease'], 1)
            close = review['execCloseAfterTimelyReady']
            self.assertEqual(tuple(close[k] for k in ('missingCloseBlue', 'reachedReleaseDaa', 'withinScoreWindow')), expected)

    def test_original_room_waits_for_certificate_daa_and_separate_original(self):
        rows = [(None, i, i // 2, 1000 * i) for i in range(13)]
        # The selected head first reaches release at 6. Freeze at 7, batch
        # at 8, certificate at 9, observation at 10, Original at 11.
        self.assertEqual(r.earliest_publication(rows, 0, 3, 5, len(rows)), 9)
        self.assertIsNone(r.earliest_publication(rows, 0, 3, 5, 9))
        self.assertEqual(r.original_intake_room(rows, 0, 12, 3, 5), 1000)
        self.assertIsNone(r.original_intake_room(rows, 0, 11, 3, 5))
        self.assertIsNone(r.original_intake_room(rows, 0, 12, 3, 4))

    def test_publication_requires_selected_release_before_vote_and_room_before_expiry(self):
        rows = [(None, i, i, 1000 * i) for i in range(10)]
        # A freeze at height 6 would fit a deadline of 9 only if the holder
        # could vote before its selected head reaches 6.
        self.assertIsNone(r.earliest_publication(rows, 0, 6, 9, 10))
        self.assertEqual(r.earliest_publication(rows, 0, 6, 10, 10), 9)
        # If release is already visible, only the three-edge depth applies.
        self.assertEqual(r.earliest_publication(rows, 0, 3, 7, 10), 6)

    def test_original_waits_for_authenticated_child_even_when_blue_jumps(self):
        rows = [(None, i * 3, i, 1000 * i) for i in range(10)]
        self.assertIsNone(r.original_intake_room(rows, 0, 8, 1, 7))
        self.assertEqual(r.original_intake_room(rows, 0, 9, 1, 7), 1000)
        rows[7] = (None, 21, 7, 7950)
        self.assertEqual(r.original_intake_room(rows, 0, 9, 1, 7), 50)

    def test_local_packets_require_distinct_clear_exec_and_original_slots(self):
        rows = [(None, i * 3, i, 1000 * i) for i in range(11)]

        def room(*busy):
            return r.original_intake_room(rows, 0, 10, 1, 7, occupied=busy, local_packets=True)

        self.assertIsNone(room(0))
        self.assertEqual(room(7), 2000)  # The observing child is not a submission.
        self.assertEqual(room(9), 1000)
        self.assertIsNone(room(8, 9))
        self.assertEqual(r.original_intake_room(rows, 0, 10, 1, 7, occupied=(0, 8, 9)), 2000)

    def test_cli_final_waits_for_both_observing_children(self):
        rows = [(None, i, 32, 100*i) for i in range(10)]
        self.assertIsNone(r.earliest_paid_final(rows[:6], 2))
        self.assertEqual(r.earliest_paid_final(rows[:7], 2), 6)
        self.assertEqual(r.earliest_paid_final(rows, 2, occupied={3, 5}), 6)
        self.assertEqual(r.earliest_paid_final(rows, 2, occupied={4, 7}), 8)
        self.assertEqual(r.earliest_paid_final(rows, 2, replay_ms=101), 7)
        self.assertIsNone(r.earliest_paid_final(rows, 2, occupied={6, 7, 8, 9}))
        self.assertIsNone(r.earliest_paid_final(rows, None))
        with self.assertRaises(ValueError):
            r.earliest_paid_final(rows, 2, replay_ms=-1)

    def test_cli_final_matches_exhaustive_packet_schedules(self):
        # Enumerate both choices independently, including repeated DAA and
        # occupancy at the two observing headers. No time credit before read.
        rows = [(None, i, i // 2, 10*i) for i in range(10)]
        for mask in range(1 << 8):
            busy = {i for i in range(2, 10) if mask & (1 << (i - 2))}
            for replay in (0, 10, 11, 31):
                feasible = [final for approval in range(3, 10) for final in range(approval+2, 10)
                            if approval not in busy and final not in busy
                            and rows[approval][3] - rows[2][3] >= replay]
                self.assertEqual(r.earliest_paid_final(rows, 1, occupied=busy, replay_ms=replay),
                                 min(feasible, default=None))

    def test_panel_publication_after_original_slot(self):
        rows = [(None, i, i // 2, 1000 * i) for i in range(23)]
        rounds = dict(EXEC=dict(vssAndFreezeBlue=[0, 0, 0, 0, 2, 4], releaseFromDaa=3, deadlineExclusiveDaa=8),
                      PANEL=dict(vssAndFreezeBlue=[0, 0, 0, 0, 1, 16], releaseFromDaa=9, deadlineExclusiveDaa=12))
        def review():
            return r.joint_ready_projection(rounds, 0, 0, rows[::-1])['panelAfterIntakeSlot']
        self.assertEqual(review()['publishedInWindow'], 1)
        # PANEL at 22, visible at 23. Two seconds to approval 25, observed at 26, Final at 27.
        def project(count):
            history = [(None, i, i // 2, 1000 * i) for i in reversed(range(count))]
            return r.joint_ready_projection(rounds, 0, 0, history, panel_replay_ms=2000)['postFinalTiming']
        self.assertEqual(project(27)['complete'], 0)
        self.assertEqual(project(28)['minExecCloseToFinalDaa'], 27 // 2 - 4 // 2)
        self.assertGreater(review()['insufficientSuffix'], 0)
        # EXEC certificate at 10, observation at 11, last Original at 15.
        history = [(None, i, i // 2, 1000 * i) for i in reversed(range(28))]
        def with_miner(ms):
            return r.joint_ready_projection(rounds, 0, 0, history, panel_replay_ms=2000,
                                            miner_execution_ms=ms)['postFinalTiming']
        self.assertEqual(with_miner(4000)['complete'], 1)
        self.assertEqual(with_miner(4001)['complete'], 0)
        self.assertGreater(with_miner(4001)['insufficientMinerRoom'], 0)
        rounds['PANEL']['deadlineExclusiveDaa'] = 11
        self.assertGreater(review()['expired'], 0)
        rounds['PANEL']['releaseFromDaa'] = 8
        self.assertGreater(review()['closeReachedReleaseDaa'], 0)

    def test_initial_ledger_values_use_stored_binding_and_original_vote_count(self):
        plan = proposal()
        self.assertNotIn('initialLedgerWrites', r.capacity_review(plan))
        writes = r.capacity_review(plan, short_freeze=True, authenticated_handover=True)['initialLedgerWrites']
        self.assertEqual(writes['fourVotes']['certificate'] + 4 * 64 + 64, r.INITIAL_PROOF_STOCK)
        self.assertEqual(writes['threeVotes']['certificate'], 26125)
        self.assertEqual(writes['eachBindingValueBytes'], 3045 + 72)
        self.assertEqual(writes['threeVotes']['throughFourBindingsValueBytes'], 45065)
        self.assertEqual(writes['fourVotes']['throughFourBindingsValueBytes'], 49693)

    def test_joint_ready_reserves_its_entire_slice_until_exec_freeze(self):
        plan = proposal()
        plan.update(serviceUntilExclusive=420, evidenceUntilExclusive=430)
        rounds = plan['rounds']
        for purpose, start, close, release in [('PANEL', 10, 212, 350), ('EXEC', 106, 204, 300), ('ROLE', 204, 302, 400)]:
            rounds[purpose].update(vssAndFreezeBlue=[start+x for x in [0, 48, 64, 80, 96]]+[close],
                                   releaseFromDaa=release, deadlineExclusiveDaa=release+10)
        def review():
            return r.capacity_review(plan, short_freeze=True, authenticated_handover=True,
                                     protected_mass=(90199, 226596))['publicTransportCalendar']
        result = review()
        self.assertEqual(result['computeMass']['required'], 94407)
        transient = result['transientMass']
        self.assertEqual((transient['required'], transient['headroom']), (249108, 24296))
        self.assertEqual(transient['daaPeak']['stages'], ['ROLE/releaseBatch', 'ROLE/certificate'])
        # Keep the same EXEC/PANEL close and DAA order; exchange only preparation order.
        exe, panel = (rounds[p]['vssAndFreezeBlue'] for p in ('EXEC', 'PANEL'))
        exe[:5], panel[:5] = panel[:5], exe[:5]
        transient = review()['transientMass']
        self.assertEqual(transient['headroom'], -5956)
        self.assertCountEqual(transient['bluePeak']['stages'], ['EXEC/jointReady', 'PANEL/correction'])

    def test_court_and_standard_payments_at_full_partition(self):
        profile = dict(publicationPolicy='TB1HCR01', partition=[94407, 249108, 1, 1, 1, 1])
        report = r.external_mass_review(profile, None)
        self.assertIsNone(report['protectedRequirements'])
        example = report['courtAndPaymentExample']
        self.assertEqual(example['paymentMass'], dict(computeMass=18998, transientMass=30312))
        self.assertEqual(example['courtMass'], dict(computeMass=52203, transientMass=165972))
        self.assertTrue(example['fitsCourt'])
        self.assertEqual(example['paymentsBesideCourt'], 2)
        for column, threshold in ((0, 500000-52203-18998), (1, 500000-165972-30312)):
            candidate = dict(profile, partition=list(profile['partition']))
            candidate['partition'][column] = threshold
            self.assertEqual(r.external_mass_review(candidate, None)['courtAndPaymentExample']['paymentsBesideCourt'], 1)
            candidate['partition'][column] += 1
            self.assertEqual(r.external_mass_review(candidate, None)['courtAndPaymentExample']['paymentsBesideCourt'], 0)
        profile['partition'][1] = 500000-165972+1
        self.assertFalse(r.external_mass_review(profile, None)['courtAndPaymentExample']['fitsCourt'])

    def test_single_assignment_reserves_overlapping_phases_and_retained_storage(self):
        plan = proposal()
        phases = {p:[[1]*6 for _ in range(9)] for p in plan['rounds']}
        profile = dict(partition=[12]*6, phases=phases, maxOpenAssignments=1)
        exact = r.single_assignment_capacity(profile, plan)
        self.assertEqual(exact['bluePeak'], [3]*6)
        self.assertEqual(exact['daaPeak'], [9]*6)
        self.assertEqual(exact['partitionRemaining'], [0]*6)
        profile['partition'][5] -= 1
        with self.assertRaisesRegex(ValueError, 'needs 12'):
            r.single_assignment_capacity(profile, plan)
        for i, schedule in enumerate(plan['rounds'].values()):
            schedule.update(releaseFromDaa=250+5*i, deadlineExclusiveDaa=255+5*i)
        self.assertEqual(r.single_assignment_capacity(profile, plan)['daaPeak'], [5]*6)
        phases['EXEC'][8][5] = 0
        with self.assertRaisesRegex(ValueError, 'retained storage'):
            r.single_assignment_capacity(profile, plan)

    def test_assignment_matches_native_window_boundaries(self):
        plan = proposal()
        profile = dict(maxOpenAssignments=1, phases={p: [[1]*6 for _ in range(9)] for p in plan['rounds']})
        plan['evidenceUntilExclusive'] = 275
        r.assignment_windows(profile, plan, 99, 249)
        for blue, daa, reason in ((100, 249, 'preparation'), (99, 250, 'release window')):
            with self.subTest(blue=blue, daa=daa), self.assertRaisesRegex(ValueError, reason):
                r.assignment_windows(profile, plan, blue, daa)
        plan['rounds']['ROLE']['deadlineExclusiveDaa'] = 276
        with self.assertRaisesRegex(ValueError, 'ROLE release window'):
            r.assignment_windows(profile, plan, 99, 249)

    def test_reviewed_stage_policy_binds_every_slice(self):
        from hashlib import sha3_512
        from struct import pack
        values = list(range(168))
        wanted = sha3_512(b'MISAKA/TB1/stage-capacity-policy/v1' + pack('<168QH', *values, 3)).hexdigest()
        rows = [values[i:i+6] for i in range(0, 168, 6)]
        phases = dict(ROLE=rows[19:], EXEC=rows[1:10], PANEL=rows[10:19])
        profile = dict(partition=rows[0], phases=phases, maxOpenAssignments=3)
        self.assertEqual(r.reviewed_stage_policy(profile, wanted)['encodedBytes'], 1346)
        phases['ROLE'][-1][-1] += 1
        with self.assertRaisesRegex(ValueError, 'differs'):
            r.reviewed_stage_policy(profile, wanted)
        phases['ROLE'].pop()
        with self.assertRaisesRegex(ValueError, 'nine'):
            r.reviewed_stage_policy(profile, wanted)

    def test_short_certificate_slices_and_policy_binding(self):
        load = r.carrier_load(1, 14277)
        self.assertEqual((load['computeMass'], load['transientMass']), (32478, 87072))
        rows = [[32478, 87072, 0, 0, 14277, 0] for _ in range(28)]
        profile = dict(partition=rows[0], phases=dict(EXEC=rows[1:10], PANEL=rows[10:19], ROLE=rows[19:]),
                       maxOpenAssignments=1, publicationPolicy='TB1SFR01')
        def expected():
            wire = b''.join(struct.pack('<6Q', *row) for row in rows) + struct.pack('<H', 1)
            return r.hash_bytes('MISAKA/TB1/stage-capacity-policy/short-freeze/v1', wire).hex()
        r.reviewed_stage_policy(profile, expected())
        with self.assertRaisesRegex(ValueError, 'differs'):
            r.reviewed_stage_policy({k:v for k,v in profile.items() if k != 'publicationPolicy'}, expected())
        for stages in profile['phases'].values():
            for column in (0, 1, 4):
                stages[7][column] -= 1
                with self.assertRaisesRegex(ValueError, 'cannot carry'):
                    r.reviewed_stage_policy(profile, expected())
                stages[7][column] += 1
        review = r.capacity_review(proposal(), short_freeze=True)
        legacy = r.capacity_review(proposal())
        field = 'logicalBytesPerSeatExcludingCache'
        self.assertEqual(review['releasedCustody'][field] - legacy['releasedCustody'][field], 8 + 3*(457 + 4*4628 + 14277))
        self.assertEqual(review['shortFreezeVoteExchange']['logicalBytesThreeRounds'], 169128)
        self.assertNotIn('shortFreezeVoteExchange', legacy)
        self.assertEqual([w['minimum'] for w in review['daaWindows'] if w['stage'] == 'shortFreezeCertificate'], [load]*3)

    def test_handover_window_uses_all_blue_cuts_and_exclusive_daa(self):
        plan = proposal()
        plan['rounds']['ROLE']['vssAndFreezeBlue'][0] = 99
        # From the tip (93, 199), one observed next edge fits (94, 200);
        # the other jumps straight past the ROLE ceiling.
        samples = [('tip', 93, 199, 2), ('b', 92, 198, 1), ('a', 89, 197, 0)]
        report = r.initial_recovery_window(plan, samples)
        self.assertEqual(report['latestInclusionBlueByPurpose']['ROLE'], 94)
        self.assertEqual(report['latestRecoveryBlueForFreshCustody'], 94)
        for tip, impossible in [(93, False), (94, True)]:
            view = r.initial_recovery_window(plan, [('tip', tip, 200, 0)])
            self.assertEqual(view['freshCustodyUnreachableFromTip'], impossible)
        self.assertEqual(report['historicalSuffixes'], dict(withPossibleNextInclusion=1, passedWindow=1, incomplete=0))
        for blue, daa, closed in [(93, 209, False), (94, 209, True), (95, 209, True), (93, 210, True)]:
            self.assertEqual(r.initial_recovery_window(plan, [('tip', blue, daa, 0)])['windowClosedAtObservedTip'], closed)
        self.assertEqual(r.initial_recovery_window(plan, [('b', 90, 190, 1), ('a', 89, 189, 0)])
                         ['historicalSuffixes']['incomplete'], 1)

    def test_owner_cli_waits_for_the_header_committing_the_recovery_duty(self):
        plan = proposal()
        for row in plan['rounds'].values():
            row['vssAndFreezeBlue'][0] = 100
        def report(tip_blue):
            samples = [(str(i), tip_blue - i, 200, 6 - i) for i in range(7)]
            return r.initial_recovery_window(plan, samples, parent_carriage=True)
        self.assertEqual(report(93)['selectedIntervalsFromRecoveryToFourthBinding'], 5)
        self.assertEqual(report(93)['freshCustodySuffixes']['withFourRegistrationBlocks'], 1)
        self.assertTrue(report(94)['freshCustodyUnreachableFromTip'])
        self.assertFalse(r.initial_recovery_window(plan, [('t', 94, 200, 6)])['freshCustodyUnreachableFromTip'])

    def test_four_binding_blocks_must_all_precede_first_exchange(self):
        plan = proposal()
        for schedule in plan['rounds'].values():
            schedule['vssAndFreezeBlue'][0] = 100
        def review(scores):
            samples = [('block', score, 200, i) for i, score in enumerate(scores)]
            return r.initial_recovery_window(plan, samples[::-1])['freshCustodySuffixes']
        fits = review([89, 90, 91, 92, 93, 94])
        self.assertEqual((fits['withFourRegistrationBlocks'], fits['incomplete']), (1, 4))
        # Same tip; a two-blue jump in the four registration blocks reaches the cut.
        jumps = review([88, 89, 91, 92, 93, 94])
        self.assertEqual((jumps['withFourRegistrationBlocks'], jumps['missedWindow']), (0, 2))

    def test_fourth_binding_requires_unexpired_duty_on_its_selected_block(self):
        plan = proposal()
        for origin, fits in [(101, 1), (100, 0)]:
            with self.subTest(origin=origin):
                # Replay the suffix from the tip at DAA 200. Recovery fits at 201
                # in both cases. The fourth binding lands at DAA 299 or 300.
                daas = [origin, origin + 1, origin + 2, origin + 3, origin + 4, 200]
                samples = [(str(i), i, daa, i) for i, daa in enumerate(daas)]
                report = r.initial_recovery_window(plan, samples[::-1])
                self.assertEqual(report['freshCustodySuffixes']['withFourRegistrationBlocks'], fits)

    def test_registered_keys_can_arrive_after_a_purpose_stops_private_exchange(self):
        plan = proposal()
        for origin, expected in [(151, [1, 1, 1]), (150, [0, 1, 1]), (149, [0, 0, 1]), (148, [0, 0, 0])]:
            with self.subTest(origin=origin):
                # The fourth key arrives at DAA 249..252 while the duty is still valid.
                daas = [origin, origin + 1, origin + 2, origin + 3, origin + 4, 200]
                samples = [(str(i), i, daa, i) for i, daa in enumerate(daas)]
                start = r.initial_recovery_window(plan, samples[::-1])['freshVssStart']
                self.assertEqual(start['evaluatedRegistrationWindows'], 1)
                self.assertEqual(start['openByPurpose'], dict(zip(('EXEC', 'PANEL', 'ROLE'), expected)))
                self.assertEqual(start['withAllPurposesOpen'], int(all(expected)))

    def test_transport_after_fourth_binding_ends_at_first_blue_or_daa_cut(self):
        plan = proposal()
        # At the first suffix's fourth binding, projected blue=12 and DAA=207.
        samples = [(str(i), i, 195+i, i) for i in reversed(range(8))]
        for purpose, blue, daa in [('EXEC', 14, 250), ('PANEL', 99, 208), ('ROLE', 99, 207)]:
            plan['rounds'][purpose].update(vssAndFreezeBlue=list(range(blue, blue+6)), releaseFromDaa=daa)
        report = r.initial_recovery_window(plan, samples, 11)['privateTransportAfterBindings']
        self.assertEqual(report['EXEC'], dict(complete=1, incomplete=2, alreadyClosed=0,
                         minimumIntervals=2, bytesPerSelectedIntervalAtShortestWindow=6))
        self.assertEqual(report['PANEL']['minimumIntervals'], 1)
        self.assertEqual(report['ROLE']['alreadyClosed'], 3)
        self.assertIsNone(report['ROLE']['bytesPerSelectedIntervalAtShortestWindow'])

    def test_short_freeze_plan_needs_room_for_a_winning_original(self):
        plan = proposal()
        start = plan['rounds']['EXEC']['vssAndFreezeBlue'][5]
        for gap, fits in [(7, False), (8, False), (9, True)]:
            plan['rounds']['PANEL']['vssAndFreezeBlue'][5] = start + gap
            review = r.capacity_review(plan, short_freeze=True)['paidOriginalWindow']
            self.assertEqual(review, dict(closeBlueGap=gap, minimumBlueGap=9, fitsEarliestOriginal=fits))
        self.assertEqual(r.capacity_review(plan)['paidOriginalWindow']['minimumBlueGap'], 5)

    def test_short_depth_replay_waits_for_daa_and_an_extra_carrier_edge(self):
        samples = [(str(i), 2*i, int(i >= 4), i*1000) for i in reversed(range(6))]
        review = r.short_freeze_timing(samples)
        self.assertEqual(review['withOneInclusionEdge'], dict(samples=2, minMs=4000, medianMs=4500, maxMs=5000))
        self.assertEqual(review['incompleteAtTip'], 4)

    def test_paired_close_uses_the_next_observed_daa_advance(self):
        rows = [(str(i), i, int(i >= 3) + int(i >= 10), i * 60000) for i in range(13)]
        pair = r.short_freeze_timing(rows[::-1])['consecutiveExecPanel']
        self.assertEqual(pair['headerTime'], dict(samples=3, minMs=540000, medianMs=600000, maxMs=660000))
        self.assertEqual((pair['withinTenMinutes'], pair['incompleteAtTip']), (2, 10))

    def test_reversed_header_times_do_not_count_as_fast_publications(self):
        rows = [(str(i), i, i, (12 - i) * 1000) for i in range(13)]
        timing = r.short_freeze_timing(rows[::-1])
        pair = timing['consecutiveExecPanel']
        self.assertEqual((pair['withinTenMinutes'], pair['reversedHeaderTimes'], pair['incompleteAtTip']), (0, 5, 8))
        report = timing['publicationSlots']
        self.assertEqual((report['pairedWithinTenMinutes'], report['pairedReversedHeaderTimes'], report['pairedIncompleteAtTip']), (0, 1, 12))
        self.assertIsNone(report['pairedHeaderTime'])
        self.assertEqual(report['exclusiveDaaOffsetCoveringSample'], 7)

    def test_publication_requires_separate_certificate_batch_and_reference_slots(self):
        rows = [(str(i), i, i, i * 60000) for i in range(13)]
        review = r.short_freeze_timing(rows[::-1])['publicationSlots']
        self.assertEqual(review['closeToPublication']['samples'], 7)
        self.assertEqual(review['closeToPublication']['minMs'], 360000)
        self.assertEqual(review['pairedHeaderTime'], dict(samples=1, minMs=720000, medianMs=720000, maxMs=720000))
        self.assertEqual((review['pairedWithinTenMinutes'], review['pairedIncompleteAtTip']), (0, 12))
        jumped = [(h, 3 * b, d // 2, t) for h, b, d, t in rows]
        offsets = r.short_freeze_timing(jumped[::-1])['publicationSlots']
        self.assertEqual(offsets['observedDaaDeltaRange'], [3, 3])
        self.assertEqual(offsets['observedBlueDeltaRange'], [18, 18])
        self.assertEqual(offsets['exclusiveDaaOffsetCoveringSample'], 4)
        incomplete = r.short_freeze_timing(rows[:5][::-1])['publicationSlots']
        self.assertIsNone(incomplete['closeToPublication'])
        self.assertIsNone(incomplete['exclusiveDaaOffsetCoveringSample'])

    def test_authenticated_handover_clock_includes_all_four_bindings_and_certificate(self):
        rows = [(str(i), i, i // 2, i * 1000) for i in range(12)]
        self.assertNotIn('ordinaryHandover', r.short_freeze_timing(rows[::-1]))
        def handover(rows):
            return r.short_freeze_timing(rows[::-1], authenticated_handover=True)['ordinaryHandover']
        report = handover(rows)
        self.assertEqual(report['roleFreezeToCertificate'], dict(samples=1, minMs=11000, medianMs=11000, maxMs=11000))
        self.assertEqual(report['assignmentToCertificate']['minMs'], 5000)
        self.assertEqual(report['exclusiveDaaOffsetFromAssignment'], 3)
        self.assertEqual(report['exclusiveDaaOffsetFromFreeze'], 6)
        self.assertEqual(report['incompleteAtTip'], 11)
        incomplete = handover(rows[:-1])
        self.assertIsNone(incomplete['exclusiveDaaOffsetFromFreeze'])
        self.assertIsNone(incomplete['assignmentToCertificate'])

    def test_cli_certificate_needs_one_more_visible_child(self):
        rows = [(str(i), i, i // 2, i * 1000) for i in range(13)]
        def review(sample):
            return r.short_freeze_timing(sample[::-1], authenticated_handover=True,
                                         parent_carriage=True)['ordinaryHandover']
        self.assertIsNone(review(rows[:-1])['assignmentToCertificate'])
        report = review(rows)
        self.assertEqual(report['assignmentToCertificate']['minMs'], 6000)
        self.assertEqual(report['minimumActivationEdgesFromAssignment'], 8)
        self.assertEqual(report['exclusiveDaaOffsetFromAssignment'], 4)
        self.assertEqual(report['exclusiveDaaOffsetFromFreeze'], 7)

    def test_key_material_binds_seat_and_all_three_channels(self):
        materials = []
        for seat in range(4):
            keys = [bytes([1 + 4*seat + n]) * 2592 for n in range(4)]
            ids = [r.hash_bytes('MISAKA/TB1/common-role/channel-key/v2', key).hex() for key in keys]
            materials.append(dict(algorithm='ML-DSA-87', signingKeyHex=keys[0].hex(), endpointKey=ids[0],
                channels=[dict(purpose=p, publicKeyHex=k.hex(), commitment=h)
                          for p, k, h in zip(('EXEC', 'PANEL', 'ROLE'), keys[1:], ids[1:])]))
        seats = proposal()['seats']
        expected = r.bound_successor_keys(seats, materials)
        self.assertEqual(len(expected), 256)
        bindings = r.successor_key_bindings(seats, materials)
        self.assertEqual(b''.join(bytes.fromhex(row['keyCommitment']) for row in bindings), expected)
        self.assertEqual([row['seat'] for row in bindings], list(range(4)))
        local = r.paid_devnet_successor_key_bindings(seats, materials, 'ab' * 64)
        self.assertTrue(all(a['keyCommitment'] != b['keyCommitment'] for a, b in zip(local, bindings)))
        with self.assertRaisesRegex(ValueError, 'public testnet'):
            r.paid_devnet_successor_key_bindings(seats, materials, r.GENESIS)
        with self.assertRaisesRegex(ValueError, 'noncanonical'):
            r.successor_key_bindings(seats[::-1], materials)
        with self.assertRaisesRegex(ValueError, 'repeated bond'):
            r.successor_key_bindings([*seats[:3], dict(seats[3], index=seats[0]['index'])], materials)
        self.assertNotEqual(expected, r.bound_successor_keys(seats[::-1], materials))
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            r.bound_successor_keys(seats, [materials[0]]*4)
        materials[1]['channels'][2]['commitment'] = materials[1]['endpointKey']
        with self.assertRaisesRegex(ValueError, 'mismatched'):
            r.bound_successor_keys(seats, materials)

    def test_handover_has_a_separate_carrier_and_retained_proof_budget(self):
        profile = dict(publicationPolicy='TB1HCR01', partition=[100000]*6,
                       phases={p:[[100000]*6 for _ in range(9)] for p in ('EXEC','PANEL','ROLE')},
                       maxOpenAssignments=2)
        def expected():
            rows = [profile['partition']] + sum(profile['phases'].values(), [])
            wire = b''.join(struct.pack('<6Q', *row) for row in rows) + struct.pack('<H', 2)
            return r.hash_bytes('MISAKA/TB1/stage-capacity-policy/authenticated-handover/v1', wire).hex()
        for stages in profile['phases'].values():
            stages[8][5] = 607067
        profile['partition'][5] = 3 * 607067
        r.reviewed_stage_policy(profile, expected())
        report = r.capacity_review(proposal(), short_freeze=True, authenticated_handover=True)
        self.assertEqual([w['purpose'] for w in report['daaWindows'] if w['stage']=='successorAuthorization'], ['ROLE'])
        widths = [25, 24, 26, 25]
        def replay_bound(purpose):
            cuts = proposal()['rounds'][purpose]['vssAndFreezeBlue']
            return sum((cuts[i+1] - cuts[i]) * width for i, width in enumerate(widths))
        bounds = {p: replay_bound(p) for p in ('EXEC', 'PANEL')}
        blocks = {}
        for purpose in ('EXEC', 'PANEL'):
            cuts = proposal()['rounds'][purpose]['vssAndFreezeBlue']
            blocks[purpose] = sum(cuts[i+1] - cuts[i] for i in range(4))
        plan = proposal()['rounds']
        links = sum(blocks.values()) + max(0, plan['EXEC']['vssAndFreezeBlue'][5] - 2
                                           - min(plan[p]['vssAndFreezeBlue'][4] for p in blocks))
        self.assertEqual(report['jointReadyHistoryReadBounds'],
                         dict(selectedBodiesByPurpose=blocks, totalSelectedBodies=sum(blocks.values()),
                              maxParentLinks=links, maxBlueScores=links + 3 + sum(blocks.values()),
                              ancestryProjectedBytes=72 * links + 24 + 8 * sum(blocks.values()),
                              nonCoinbaseMassAccountedBytesPerBody=125000,
                              totalNonCoinbaseMassAccountedBytes=sum(blocks.values()) * 125000,
                              coinbaseOutputLimit=482, coinbasePayloadLimit=792, coinbaseEstimatedBytesPerBody=81862,
                              totalTransactionEstimatedBytes=sum(blocks.values()) * 206862,
                              transactionVectorBorshBytesPerBody=242178,
                              totalTransactionVectorBorshBytes=sum(blocks.values()) * 242178))
        self.assertEqual(report['jointReadySignatureChecksPerHistoryReplay'],
                         dict(byPurpose=bounds, upperBound=sum(bounds.values())))
        for purpose in profile['phases']:
            for phase in (0, 1, 2, 3, 4, 6, 7):
                row = profile['phases'][purpose][phase]
                row[2] = 0
                with self.subTest(purpose=purpose, phase=phase), self.assertRaisesRegex(ValueError, 'verifier work'):
                    r.reviewed_stage_policy(profile, expected())
                row[2] = 100000
        profile['phases']['EXEC'][5][2] = 0
        with self.assertRaisesRegex(ValueError, 'joint Ready needs verifier work'):
            r.reviewed_stage_policy(profile, expected())
        profile['phases']['EXEC'][5][2] = 100000
        profile['partition'][2] = 0
        with self.assertRaisesRegex(ValueError, 'verifier work'):
            r.reviewed_stage_policy(profile, expected())
        profile['partition'][2] = 100000
        for purpose in ('EXEC', 'PANEL', 'ROLE'):
            minimum = {'EXEC': 506637, 'PANEL': 504885, 'ROLE': 606539}[purpose]
            profile['phases'][purpose][8][5] = minimum - 1
            with self.subTest(purpose=purpose), self.assertRaisesRegex(ValueError, 'retention'):
                r.reviewed_stage_policy(profile, expected())
            profile['phases'][purpose][8][5] = minimum
            r.reviewed_stage_policy(profile, expected())

        with self.assertRaisesRegex(ValueError, 'ROLE retention'):
            r.reviewed_stage_policy(profile, expected(), max_candidates=5)
        total = sum(stages[8][5] for stages in profile['phases'].values())
        profile['partition'][5] = total
        r.reviewed_stage_policy(profile, expected())
        profile['partition'][5] -= 1
        with self.assertRaisesRegex(ValueError, 'retention partition'):
            r.reviewed_stage_policy(profile, expected())

    def test_role_retention_for_twenty_five_candidates(self):
        self.assertEqual(r.public_evidence_bytes(25), {'EXEC': 506637, 'PANEL': 504885, 'ROLE': 609311})

    def test_wire(self):
        body = r.body_for(proposal(), 200)
        self.assertEqual(len(body), 1452)
        self.assertEqual(struct.unpack_from('<QQ', body, 232), (200, 210))
        self.assertEqual(struct.unpack_from('<QQQQI', body, 888), (220, 300, 310, 10, 8))
        seats = body[924:]
        self.assertEqual(body[312:376], hashlib.sha3_512(b'MISAKA/TB1/common-duty/first-cohort/v2' + seats).digest())
        self.assertEqual(body[824:888], hashlib.sha3_512(b'MISAKA/TB1/common-duty/first-schedule/v2' + body[248:760]).digest())
        self.assertEqual(body[376:440], struct.pack('<8Q', 100, 104, 108, 112, 116, 120, 250, 275))

    def test_signed_ruleset_binds_both_cuts_and_stage_policy(self):
        legacy = dict(proposal()['ruleset'], commonRolesActivationDaa=123)
        self.assertEqual(r.recovery_ruleset(legacy).hex(), 'bec8fb0a4474dac9c9e3fdf707f39c5129fc2ec318e4f74224cf0f75ec72981d')
        expected = '65da830e0f47c860424dedd11534222c257cb82418141e087e49e271dd302b53'
        self.assertEqual(r.body_for(proposal(), 200)[64:96].hex(), expected)
        for change in (dict(initialRecoveryActivationDaa=151, commonRolesActivationDaa=151),
                       dict(baseConsensusParamsId='cd' * 32), dict(stagePolicyId='ab' * 63 + '01')):
            item = proposal()
            item['ruleset'].update(change)
            self.assertNotEqual(r.body_for(item, 200)[64:96].hex(), expected)
        for config in ('cc' * 32, dict(proposal()['ruleset'], initialRecoveryActivationDaa=201)):
            with self.assertRaises(ValueError):
                r.body_for(dict(proposal(), ruleset=config), 200)

    def test_common_roles_must_cover_the_first_recovery_boundary(self):
        plan = proposal()
        cut = plan['ruleset']['initialRecoveryActivationDaa']
        plan['ruleset']['commonRolesActivationDaa'] = cut
        r.body_for(plan, 200)
        for other_cut in (cut - 1, cut + 1):
            plan['ruleset']['commonRolesActivationDaa'] = other_cut
            with self.subTest(other_cut=other_cut), self.assertRaisesRegex(ValueError, 'same activation DAA'):
                r.body_for(plan, 200)

    def test_initial_carriers_require_separate_blocks_and_available_mass(self):
        def bounds(compute, transient):
            report = r.capacity_review(proposal(), authenticated_handover=True, protected_mass=(compute, transient))
            return report['initialCarrierPacking']['minimumBlocks']

        self.assertEqual(bounds(0, 0), dict(threeSignatures=5, fourSignatures=5))
        baseline = r.capacity_review(proposal(), authenticated_handover=True)['initialCarrierPacking']
        self.assertEqual(baseline['feesSompi'], dict(
            recovery=dict(threeSignatures=554025, fourSignatures=611875),
            perKeyBinding=652062, keyBindings=4, total=dict(threeSignatures=3162273, fourSignatures=3220123)))
        self.assertFalse(baseline['protectedMassApplied'])
        exact = r.capacity_review(proposal(), authenticated_handover=True, protected_mass=(447835, 334180))
        packing = exact['initialCarrierPacking']
        self.assertEqual(packing['headroomAfterLargestCarrier']['threeSignatures'], dict(computeMass=0, transientMass=0))
        self.assertEqual(packing['minimumBlocks']['threeSignatures'], 5)
        # Even two bindings that fit by Mass cannot share a selected block.
        self.assertEqual(bounds(0, 500000 - 2 * 165820), dict(threeSignatures=5, fourSignatures=5))
        self.assertEqual(bounds(0, 500000 - 165819), dict(threeSignatures=None, fourSignatures=None))
        self.assertEqual(bounds(500000 - 52164, 0), dict(threeSignatures=None, fourSignatures=None))

    def test_short_freeze_mining_publication_fees_count_once_per_control(self):
        report = r.capacity_review(proposal(), short_freeze=True, authenticated_handover=True)
        fees = report['miningPublicationFees']['byQualifiedDealerCount']
        for seats, count, total in [(3, 25, 7_579_650), (4, 39, 11_744_774)]:
            budget = fees[str(seats)]
            self.assertEqual((budget['transactions'], budget['totalSompi']), (count, total))
            self.assertEqual(budget['stages']['jointReady']['transactions'], 1)
            self.assertNotIn('consistent', budget['stages'])
            self.assertEqual(budget['stages']['ready']['transactions'], 2 * seats * seats)
            for stage in ('releaseBatch', 'shortFreezeCertificate', 'certificateReference'):
                self.assertEqual(budget['stages'][stage]['transactions'], 2)
        self.assertNotIn('miningPublicationFees', r.capacity_review(proposal()))

    def test_stage_mass_and_overlapping_windows(self):
        self.assertEqual(r.carrier_load(1, 19374)['computeMass'], 37575)
        self.assertEqual(r.carrier_load(1, 19374)['transientMass'], 107460)
        report = r.capacity_review(proposal())
        ready = [w for w in report['blueWindows'] if w['stage'] == 'ready']
        self.assertEqual(len(ready), 3)
        self.assertTrue(all(w['minimum']['records'] == 9 and w['maximum']['records'] == 16 for w in ready))
        peak = r.peak_interval_load(ready)['minimum']['transientMass']
        self.assertEqual((peak['startInclusive'], peak['endExclusive']), (113, 117))
        self.assertEqual(peak['totalMass'], sum(w['minimum']['transientMass'] for w in ready))
        # Separate release deadlines are not rescaled into blue-score windows.
        releases = [w for w in report['daaWindows'] if w['stage'] == 'releaseBatch']
        self.assertEqual(len(releases), 3)
        self.assertTrue(all(w['minimum']['computeMass'] < w['maximum']['computeMass'] for w in releases))
        freeze, = [w for w in report['blueWindows'] if w['stage'] == 'candidateFreeze']
        self.assertEqual(freeze['minimum'], freeze['maximum'])
        self.assertEqual(freeze['maximum']['payloadBytesPerRecord'], 236)
        self.assertEqual(report['signatureAlgorithm'], 'ML-DSA-87')
        exec_vss = {w['stage']: w['maximum']['payloadBytesPerRecord'] for w in report['blueWindows']
                    if w['purpose'] == 'EXEC'}
        self.assertEqual(exec_vss, dict(complaint=4908, correction=5040, consistent=4772, ready=4839))
        self.assertEqual(report['fourOperationalKeyBindings'], r.carrier_load(4, 33964))
        self.assertEqual(releases[0]['minimum'], r.carrier_load(1, 15147))
        self.assertEqual(releases[0]['maximum'], r.carrier_load(1, 20472))
        ledger = report['reservationLedger']
        self.assertEqual(ledger['assignmentValueBytes'], 1872)  # Rust stage_capacity::WIRE_BYTES.
        self.assertEqual(ledger['assignmentKeyBytes'] + ledger['assignmentValueBytes'], 1958)
        self.assertEqual(ledger['activeIndexLengthPrefixBytes'] + 2 * ledger['activeIndexBytesPerOpenAssignment'], 132)
        exchange = report['privateExchange']
        self.assertEqual((exchange['bytesPerDealerExchange'], exchange['bytesPerCrossCheck']), (11874, 11742))
        self.assertEqual(exchange['logicalBytesThreeRounds'], 3 * (12*11874 + 48*11742))
        self.assertEqual(report['minimumBlockSliceForStageMaximum']['EXEC']['ready'], r.carrier_load(4, 4839))
        short = proposal()
        short['rounds']['EXEC']['vssAndFreezeBlue'][4] = 115
        floors = r.capacity_review(short)['minimumBlockSliceForStageMaximum']['EXEC']
        self.assertEqual(floors['ready'], r.carrier_load(6, 4839))
        self.assertEqual(floors['releaseBatch']['records'], 1)
        self.assertEqual(report['minimumBlockSliceForStageMaximum']['EXEC']['jointReady'], r.carrier_load(1, 72))
        self.assertEqual(report['minimumBlockSliceForStageMaximum']['ROLE']['candidateFreeze'], r.carrier_load(1, 236))
        custody = report['privateCustody']
        self.assertEqual(custody['logicalBytesPerSeatPerRound'], 4*312 + 12*180 + 4*114 + 4*(212+4839))
        self.assertEqual(custody['logicalBytesFourSeatsThreeRounds'], 12 * custody['logicalBytesPerSeatPerRound'])

    def test_retention_after_publication(self):
        retained = r.capacity_review(proposal())['releasedCustody']
        rows = retained['filesPerSeatPerRound']
        self.assertEqual(rows['signedRelease']['bytesPerFile'], 5111)
        self.assertEqual(rows['exposureJournal']['bytesPerFile'], 412)
        # Three independent purposes, but only EXEC and PANEL need request files.
        self.assertEqual(retained['logicalBytesPerSeatExcludingCache'],
                         3 * (24068 + 412 + 5111) + 64 + 2785 + 128 + 3045)
        self.assertEqual(retained['logicalBytesPerSeatWithColdCache'] - retained['logicalBytesPerSeatExcludingCache'], 12*2592)

    def test_short_freeze_requires_one_prepared_cohort_for_all_three_duties(self):
        samples = [(str(i), i, i // 2, i * 1000) for i in range(96, 35, -1)]
        depths = dict(finalityDepth=10, pruningDepth=100, observedBlueLag=150)
        plan = proposal()
        plan['rounds']['ROLE']['deadlineExclusiveDaa'] = 278
        report = r.review_short_timing(plan, samples, depths)
        cohort = report['cohortPreparation']
        self.assertEqual(cohort['observedFourBindingDaaRange'], [2, 2])
        self.assertEqual(cohort['projectedLastKeyDaa'], 202)
        self.assertEqual(cohort['projectedMaturityDaa'], [277, 277])
        self.assertEqual(cohort['rounds']['EXEC']['windowsWithTimeRemaining'], 0)
        self.assertEqual(cohort['rounds']['PANEL']['maxRemainingDaa'], -2)
        self.assertEqual(cohort['rounds']['ROLE']['windowsWithTimeRemaining'], 3)
        self.assertTrue(report['withOneInclusionEdge']['samples'])

    def test_role_and_mining_release_wait_for_observed_pruning_lag(self):
        samples = [(str(i), i, i // 2, i * 1000) for i in range(96, 35, -1)]
        depths = dict(finalityDepth=10, pruningDepth=200, observedBlueLag=400)
        plan = proposal()
        plan['rounds']['ROLE'].update(releaseFromDaa=251, deadlineExclusiveDaa=252)
        review = r.review_public_timing(plan, samples, depths)
        estimates = review['estimateUsingHighestObservedDaaPerBlue']
        self.assertEqual(review['onePruningCatchupEstimate']['minimumHeaderMs'], 400000)
        self.assertEqual(estimates['ROLE']['releaseReview'], 'no projected publication window')
        self.assertGreater(estimates['EXEC']['estimatedRemainingDaaAfterStability'], 0)
        self.assertEqual(review['paidClaimSchedule']['projection'], 'conflict')
        self.assertIn('PANEL closes before the projected first Original', review['paidClaimSchedule']['conflicts'])

    def test_public_packet_for_node_review(self):
        body = r.body_for(proposal(), 200)
        manifest = bytes(10520)
        witness = b''
        with self.assertRaisesRegex(ValueError, 'successor key commitments'):
            r.review_packet(body, manifest, witness)
        body += bytes(range(256))
        self.assertEqual(r.review_packet(body, manifest, witness), body + manifest)
        with self.assertRaises(ValueError):
            r.review_packet(body, manifest, witness + b'x')

    def test_noncanonical_proposals(self):
        for mutate in (lambda p: p['seats'].reverse(),
                       lambda p: p['rounds']['PANEL'].update(freezePolicy='cd' * 64),
                       lambda p: p['rounds']['PANEL'].update(vssAndFreezeBlue=[1, 2, 3, 4, 119, 125]),
                       lambda p: p.update(serviceUntilExclusive=270)):
            p = proposal()
            mutate(p)
            with self.assertRaises(ValueError):
                r.body_for(p, 200)

    def test_detached_signatures_from_separate_reviewed_seats(self):
        openssl = os.environ.get('OPENSSL') or shutil.which('openssl')
        if not openssl or b'ML-DSA-87' not in subprocess.check_output([openssl, 'list', '-signature-algorithms']):
            self.skipTest('requires OpenSSL with ML-DSA-87')
        body = r.body_for(proposal(), 200)
        assignment = r.hash_bytes(r.COMMON_RECOVERY_CONTEXT, body).hex()
        bound_body = body + b''.join(bytes([i]) * 64 for i in range(1, 5))
        approval = r.hash_bytes(r.KEY_BOUND_RECOVERY_CONTEXT, bound_body).hex()
        manifest, votes, bound_votes = bytearray(10520), {}, {}
        with tempfile.TemporaryDirectory() as path:
            directory = Path(path)
            def run(*args):
                return subprocess.check_output([openssl, *args], cwd=directory, stderr=subprocess.PIPE)
            for seat in (3, 0, 2, 1):
                run('genpkey', '-algorithm', 'ML-DSA-87', '-out', 'test.pem')
                key = run('pkey', '-in', 'test.pem', '-pubout', '-outform', 'DER')[-2592:]
                off = 64 + seat * 2592
                manifest[off:off+2592] = key
                def sign(context):
                    return run('pkeyutl', '-sign', '-rawin', '-inkey', 'test.pem', '-in', 'body',
                               '-pkeyopt', 'context-string:' + context)
                (directory / 'body').write_bytes(bound_body)
                bound_votes[seat] = sign(r.KEY_BOUND_RECOVERY_CONTEXT)
                (directory / 'body').write_bytes(body)
                votes[seat] = sign(r.COMMON_RECOVERY_CONTEXT)
            for count in (1, 2):
                partial = dict(list(bound_votes.items())[:count])
                checked = r.verified_votes(bound_body, manifest, partial, b'', approval, openssl)
                self.assertEqual(checked, sorted(partial.items()))
                with self.assertRaisesRegex(ValueError, 'three or four'):
                    r.assemble(bound_body, manifest, partial, b'', approval, openssl)
            bound_carrier = r.assemble(bound_body, manifest, {s: bound_votes[s] for s in (3, 0, 2)}, b'', approval, openssl)
            prefix = b'TB1RCV03' + bound_body + manifest
            self.assertEqual(bound_carrier[:len(prefix)], prefix)
            expected_votes = b''.join(bytes([seat]) + bound_votes[seat] for seat in (0, 2, 3))
            self.assertEqual(bound_carrier[len(prefix):], bytes([3]) + expected_votes)
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                r.verified_votes(bound_body, manifest, {0: bound_votes[2]}, b'', approval, openssl)
            funded = r.assemble(bound_body, manifest, bound_votes, b'', approval, openssl, quorum_only=True)
            self.assertEqual(funded, prefix + bytes([3]) + b''.join(bytes([s]) + bound_votes[s] for s in (0, 1, 2)))
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                r.assemble(bound_body, manifest, {**bound_votes, 3: bound_votes[0]}, b'', approval, openssl, quorum_only=True)
            changed = bound_body[:-1] + b'X'
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                r.assemble(changed, manifest, bound_votes, b'', r.hash_bytes(r.KEY_BOUND_RECOVERY_CONTEXT, changed).hex(), openssl)
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                r.assemble(bound_body, manifest, votes, b'', approval, openssl)
            with self.assertRaisesRegex(ValueError, 'successor key commitments'):
                r.assemble(body, manifest, votes, b'', assignment, openssl)
            with self.assertRaisesRegex(ValueError, 'assignment'):
                r.assemble(bound_body, manifest, bound_votes, b'', '0' * 128, openssl)


if __name__ == '__main__':
    unittest.main()
