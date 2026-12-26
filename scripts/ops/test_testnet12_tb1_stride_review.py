"""Check fixed-stride observations separately from unsupported future claims."""
import struct
from unittest import TestCase

from testnet12_tb1_native_preview import E, read, inputs, recovery, _prepare, LATE_EXEC, MERGE_EXEC
from testnet12_tb1_stride_review import horizons, replay


class FixedStrideTests(TestCase):
    def test_stride_is_committed_before_first_role_not_a_runtime_setting(self):
        receipt = read(E/"tb1-native-preview-519.json")
        args = receipt["point"], receipt["candidate"], receipt["stableAnchor"], inputs()
        a, body_a, one = _prepare(LATE_EXEC, *args)
        b, body_b, two = _prepare(MERGE_EXEC, *args)
        self.assertEqual(a["initial"], b["initial"])
        self.assertEqual(a["original"], b["original"])
        self.assertNotEqual(body_a, body_b)
        self.assertNotEqual(a["firstSuccessor"], b["firstSuccessor"])
        self.assertEqual(len(one), 400)
        self.assertEqual(len(two), 400)
        self.assertEqual(struct.unpack_from("<QQ", two, 384), (744, 368))
        for offset in (0, 128, 256):
            for i in range(6):
                pos = offset + i*8
                self.assertEqual(struct.unpack_from("<Q", two, pos)[0], struct.unpack_from("<Q", one, pos)[0]+8)
            self.assertEqual(one[offset+48:offset+128], two[offset+48:offset+128])

    def test_four_peer_preview_matches_the_unsigned_stride_and_body(self):
        receipt = read(E/"tb1-native-preview-579.json")
        self.assertEqual(receipt["matchingPeers"], 4)
        self.assertTrue(receipt["previewOnly"])
        for flag in ("adopted", "signingAuthorized", "submitted", "protectedMassConfirmed"):
            self.assertIs(receipt[flag], False)
        trial, = receipt["trials"]
        native = trial.pop("native")
        expected, body, opening = _prepare(MERGE_EXEC, receipt["point"], receipt["candidate"],
                                           receipt["stableAnchor"], inputs())
        self.assertEqual(expected, trial)
        self.assertEqual(struct.unpack_from("<QQ", opening, 384), (744, 368))
        self.assertEqual(native["assignment"], recovery.hash_bytes(recovery.KEY_BOUND_RECOVERY_CONTEXT, body).hex())
        self.assertEqual(native["commonRecoveryRuleset"], body[64:96].hex())
        self.assertEqual(native["point"], receipt["point"]["block"])
        self.assertEqual(native["committedRoot"], receipt["candidate"]["palwStateRoot"])

    def test_disjoint_four_generation_strides_persist_in_the_later_interval(self):
        observed = replay()
        self.assertEqual(observed, read(E/"tb1-stride-review-581.json"))
        self.assertFalse(observed["adopted"] or observed["signingInput"])
        previous, later = (observed["reports"][k] for k in ("32213", "32235"))
        # More history changes the result even though no new extra Blue occurred.
        self.assertEqual(previous["overlap"][1]["sameSchedule"], 0)
        self.assertEqual(later["overlap"][1]["sameSchedule"], 35)
        for report, surviving in ((previous, 29), (later, 0)):
            wide, recent = report["overlap"][-1]["strideRanges"]
            self.assertLess(recent[1], wide[0])
            self.assertEqual(report["overlap"][-1]["sameSchedule"], 0)
            self.assertGreater(report["overlap"][-1]["samePair"], 0)
            windows = report["windows"]
            self.assertEqual(windows["2"]["trials"]["744"][-1]["continuing"], surviving)
            self.assertEqual(windows["94"]["trials"]["744"][1]["continuing"], 0)
            self.assertGreater(windows["94"]["trials"]["736"][-1]["continuing"], 0)
            self.assertEqual(windows["2"]["trials"]["736"][1]["continuing"], 0)

    def test_reject_partial_or_misaligned_traffic(self):
        data = read(E/"tb1-rc3-room-580.json")
        for flags in (data["occupied"][1:], [0]*len(data["selectedScores"])):
            self.assertRaises(ValueError, horizons, data["selectedScores"], flags, data["phases"], 16)
