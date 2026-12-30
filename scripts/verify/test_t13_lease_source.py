"""Offline vectors for the unsigned native-lease input boundary."""
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import t13_lease_source as cli
else:
    import t13_lease_source as cli


def ident(i):
    return bytes([i] * 64).hex()


def fixture():
    # Same synthetic native preview as scripts/drills/tb1_independent_lease.py.
    path = Path(__file__).resolve().parents[1] / "drills/tests/auction_capacity_synthetic.json"
    minimal = json.loads(path.read_bytes())["release"]["minimal"]
    profile = minimal["profile"]
    pid = ("f26d25abaacdeacf967aa61019c8816b6cbce909760b4e1f4a1cdb1300d9ed89"
           "c9ef1fe98841716f08ffac8f664abbba2fd35e63f27a160b79d02b7f78a3acc4")
    clock = profile["origin_ms"] + 98 * 600_000
    role = dict(epoch="1", assignment=ident(33), authority=ident(34), capacityPolicy=ident(20),
                activatedAt=ident(21), keyAcceptanceBlocks=[ident(22)] * 4,
                operationalKeyIds=[ident(50+i) for i in range(4)],
                operationalKeyCommitments=[ident(10+i) for i in range(4)])
    source = dict(source_anchor=ident(35), source_daa_score=120, source_cycle_sequence=98,
                  role_assignment=ident(33), role_epoch=1, operational_keys=role["operationalKeyCommitments"][:],
                  original_service_until_exclusive_daa=500, original_evidence_until_exclusive_daa=600)
    state = dict(currentRole=role, ownerKeyIds=[ident(40+i) for i in range(4)], profileId=pid,
                 profile=profile, source=source, inclusionClockMs=str(clock))
    view = dict(version=1, kind="minimal-resident-lease-source-v2", selectedBlock=ident(35),
                selectedDaa="120", selectedBlue="112", nativePostStateRoot=ident(36),
                acceptedTimestampMs=str(clock), importEpoch="0", genesis=minimal["genesis"],
                consensusParamsId=minimal["prior_params_id"], consensusScheduleId=minimal["prior_schedule_id"],
                nativeMinimalActivation=ident(37), configuredMinimalActivation=ident(37),
                rateClockElapsedMs=str(98 * 600_000 - 1), rateClockAbsoluteMs=str(clock - 1),
                readOnly=True, found=True, reason=None, state=state)
    policy = dict(version=2, genesis=view["genesis"], consensus_params=view["consensusParamsId"],
                  consensus_schedule=view["consensusScheduleId"], profile=pid,
                  initial_assignment=ident(33), initial_authority=ident(34), initial_source_anchor=ident(35),
                  maximum_successor_generations=1, not_before_daa=100, expires_daa=500, drain_until_daa=600,
                  first_sequence=102, end_sequence_exclusive=104, cycles_per_lease=2, maximum_leases=1,
                  maximum_exchange_attempts_per_peer=2, maximum_exchange_bytes=1_000_000,
                  per_seat_exposure_sompi=100, maximum_total_exposure_sompi=100,
                  resources=[100_000] * 5 + [4_000_000],
                  phases=dict(lead_ms=1_200_000, exchange_end_ms=180_000, complaints_end_ms=360_000,
                              reveals_end_ms=540_000, consistent_end_ms=720_000, ready_end_ms=900_000),
                  coverage_until_ms=profile["origin_ms"] + 200_000_000,
                  maximum_service_until_daa=500, maximum_evidence_until_daa=600)
    return view, [dict(policy, owner=ident(40+i), worker=ident(50+i)) for i in range(4)]


class LeaseSourceTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.out = root / "unsigned"
        self.views = [root / f"view-{i}" for i in range(4)]
        self.policies = [root / f"policy-{i}" for i in range(4)]
        self.v, self.p = fixture()
        for i, path in enumerate(self.views):
            path.write_text(json.dumps(dict(self.v, importEpoch=str(i))))
            self.policies[i].write_text(json.dumps(self.p[i]))

    def refused(self):
        with self.assertRaises(ValueError):
            cli.generate(self.views, self.policies, self.out)
        self.assertFalse(self.out.exists())

    def resident(self):
        state = self.v["state"]
        state.update(initialRecoveryBlock=ident(41), leaseVersion=3)
        state["currentRole"]["activatedAt"] = state["currentRole"]["keyAcceptanceBlocks"][-1]
        for i, path in enumerate(self.views):
            path.write_text(json.dumps(dict(self.v, importEpoch=str(i))))
            self.p[i]["version"] = 3
            self.policies[i].write_text(json.dumps(self.p[i]))

    def direct(self):
        state = self.v["state"]
        state.update(directStartBlock=ident(35), leaseVersion=3, jobIntakeAuthorized=False)
        state["currentRole"].update(activatedAt=ident(35), keyAcceptanceBlocks=[ident(i) for i in range(22, 26)])
        for i, path in enumerate(self.policies):
            self.p[i]["version"] = 3
            path.write_text(json.dumps(self.p[i]))

    def test_direct_source_is_the_selected_start_even_after_a_later_cycle(self):
        self.direct()
        self.assertIs(cli.common_view([self.v]*4, direct=ident(35)), self.v)
        clock = int(self.v["acceptedTimestampMs"])+600_000
        later = dict(self.v, selectedBlock=ident(38), selectedDaa="121", selectedBlue="115",
                     rateClockElapsedMs=str(99*600_000), rateClockAbsoluteMs=str(clock),
                     acceptedTimestampMs=str(clock))
        for i, path in enumerate(self.views):
            path.write_text(json.dumps(dict(later, importEpoch=str(i))))
        self.refused()
        with self.assertRaises(ValueError):
            cli.generate(self.views, self.policies, self.out, initial=ident(35))
        cli.main(["--direct-start-block", ident(35), "--views", *map(str, self.views),
                  "--policies", *map(str, self.policies), "--out", str(self.out)])
        for i in range(4):
            doc = json.loads((self.out/f"seat-{i}.json").read_bytes())
            self.assertEqual(doc["policy"], self.p[i])
            self.assertEqual(doc["source"]["source_anchor"], ident(35))
            self.assertEqual(doc["source"]["source_cycle_sequence"], 98)

    def test_direct_start_rejects_wrong_anchors_keys_authority_and_origin(self):
        self.direct()
        state = self.v["state"]
        role = state["currentRole"]
        for patch in [dict(initialRecoveryBlock=ident(41)), dict(leaseVersion=2),
                      dict(jobIntakeAuthorized=True), dict(directStartBlock=ident(39)),
                      dict(currentRole=dict(role, activatedAt=ident(25))),
                      dict(currentRole=dict(role, keyAcceptanceBlocks=[ident(22)]*4)),
                      dict(currentRole=dict(role, authority=None)),
                      dict(currentRole=dict(role, epoch="2")),
                      dict(source=dict(state["source"], source_anchor=ident(38)))]:
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                cli.common_view([dict(self.v, state=dict(state, **patch))]*4, direct=ident(35))
        with self.assertRaises(ValueError):
            cli.common_view([self.v]*4, initial=ident(35), direct=ident(35))
        for patch in (dict(selectedDaa="119"), dict(selectedDaa="500"), dict(selectedDaa="120")):
            # The original tip prefix is one millisecond before inclusion.
            # A descendant must have folded at least the source clock.
            with self.assertRaises(ValueError):
                cli.common_view([dict(self.v, selectedBlock=ident(38), **patch)]*4, direct=ident(35))

    def test_initial_requires_an_explicit_selected_recovery(self):
        self.resident()
        self.refused()
        with self.assertRaises(ValueError):
            cli.generate(self.views, self.policies, self.out, initial=ident(42))
        cli.main(["--initial-recovery-block", ident(41), "--views", *map(str, self.views),
                  "--policies", *map(str, self.policies), "--out", str(self.out)])
        for i in range(4):
            doc = json.loads((self.out/f"seat-{i}.json").read_bytes())
            self.assertEqual(doc["policy"], self.p[i])
            self.assertEqual(doc["source"], self.v["state"]["source"])

    def test_initial_rejects_mixed_versions_and_incomplete_pair_coverage(self):
        self.resident()
        for patch in [dict(version=2), dict(end_sequence_exclusive=102),
                      dict(coverage_until_ms=self.v["state"]["profile"]["origin_ms"]+103*600_000+21_600_000-1),
                      dict(phases=dict(self.p[0]["phases"], ready_end_ms=899_999))]:
            for i, path in enumerate(self.policies):
                path.write_text(json.dumps(dict(self.p[i], **patch)))
            with self.assertRaises(ValueError):
                cli.generate(self.views, self.policies, self.out, initial=ident(41))
            self.assertFalse(self.out.exists())
        self.resident()
        self.policies[1].write_text(json.dumps(dict(self.p[1], version=4)))
        with self.assertRaises(ValueError):
            cli.generate(self.views, self.policies, self.out, initial=ident(41))

    def test_initial_cannot_reuse_later_role_or_unselected_key(self):
        self.resident()
        role = self.v["state"]["currentRole"]
        for patch in [dict(epoch="2"), dict(activatedAt=ident(31)), dict(capacityPolicy=None)]:
            v = dict(self.v, state=dict(self.v["state"], currentRole=dict(role, **patch)))
            with self.assertRaises(ValueError):
                cli.common_view([v]*4, ident(41))

    def test_cli_emits_only_native_preview_inputs(self):
        cli.main(["--views", *map(str, self.views), "--policies", *map(str, self.policies), "--out", str(self.out)])
        self.assertEqual(sorted(f.name for f in self.out.iterdir()), [f"seat-{i}.json" for i in range(4)])
        for i in range(4):
            data = json.loads((self.out / f"seat-{i}.json").read_bytes())
            self.assertEqual(data, dict(profile=self.v["state"]["profile"], source=self.v["state"]["source"],
                                        policy=self.p[i]))
        with self.assertRaises(FileExistsError):
            cli.generate(self.views, self.policies, self.out)

    def test_one_node_disagrees(self):
        for patch in (dict(selectedBlue="111"), dict(nativePostStateRoot=ident(70)),
                      dict(state=dict(self.v["state"], profileId=ident(71))), dict(version=True)):
            self.views[3].write_text(json.dumps(dict(self.v, **patch)))
            self.refused()

    def test_identical_invalid_views(self):
        for patch in (dict(found=False, reason="importing"), dict(readOnly=1), dict(importActive=True),
                      dict(importEpoch="01"), dict(importEpoch=str(1 << 64)), dict(kind="minimal-resident-state-v1"),
                      dict(nativeMinimalActivation=None, configuredMinimalActivation=None),
                      dict(configuredMinimalActivation=ident(77)), dict(selectedDaa=120), dict(selectedDaa="121"),
                      dict(rateClockElapsedMs="0"), dict(acceptedTimestampMs="0")):
            with self.subTest(patch=patch):
                for path in self.views:
                    path.write_text(json.dumps(dict(self.v, **patch)))
                self.refused()

    def test_rollback_across_cycle_boundary_uses_selected_cursor(self):
        # A lower header does not rewind the same prefix. A different
        # prefix one millisecond behind must not reuse cycle 98.
        boundary = int(self.v["acceptedTimestampMs"])
        previous = boundary - 1
        state = self.v["state"]
        lower = dict(self.v, acceptedTimestampMs=str(previous),
                     rateClockElapsedMs=str(98 * 600_000), rateClockAbsoluteMs=str(boundary))
        self.assertEqual(cli.common_view([lower] * 4)["state"]["source"]["source_cycle_sequence"], 98)
        rolled = dict(self.v, acceptedTimestampMs=str(previous),
                      state=dict(state, inclusionClockMs=str(previous)))
        with self.assertRaisesRegex(ValueError, "source clock mismatch"):
            cli.common_view([rolled] * 4)
        rolled["state"]["source"] = dict(state["source"], source_cycle_sequence=97)
        self.assertEqual(cli.common_view([rolled] * 4)["state"]["source"]["source_cycle_sequence"], 97)

    def test_stale_policy_after_role_handover(self):
        state = self.v["state"]
        role = dict(state["currentRole"], assignment=ident(78), epoch="2", authority=ident(79))
        source = dict(state["source"], role_assignment=role["assignment"], role_epoch=2)
        updated = dict(self.v, state=dict(state, currentRole=role, source=source))
        for view in self.views:
            view.write_text(json.dumps(updated))
        with self.assertRaisesRegex(ValueError, "policy binding mismatch"):
            cli.generate(self.views, self.policies, self.out)
        self.assertFalse(self.out.exists())

    def test_numeric_identity_and_noncanonical_json(self):
        field = '"not_before_daa": 100'
        raw = self.policies[0].read_text()
        self.assertIn(field, raw)
        for literal in ("1e2", "100.0", '"100"', "true", "18446744073709551616"):
            with self.subTest(literal=literal):
                self.policies[0].write_text(raw.replace(field, '"not_before_daa": ' + literal))
                self.refused()
        self.assertEqual(cli.decimal("9007199254740993"), (1 << 53) + 1)

    def test_source_and_role_mismatch(self):
        st = self.v["state"]
        for patch in (dict(source_anchor=ident(1)), dict(role_epoch=True), dict(role_assignment=ident(1)),
                      dict(operational_keys=st["currentRole"]["operationalKeyIds"]), dict(source_cycle_sequence=97),
                      dict(original_service_until_exclusive_daa=120), dict(original_evidence_until_exclusive_daa=601)):
            state = dict(st, source=dict(st["source"], **patch))
            for path in self.views:
                path.write_text(json.dumps(dict(self.v, state=state)))
            self.refused()

    def test_seat_policy_mismatch(self):
        for patch in (dict(version=1), dict(owner=ident(41)), dict(worker=ident(11)), dict(profile=ident(1)),
                      dict(initial_authority=ident(1)), dict(initial_assignment=ident(1)), dict(genesis=ident(1)),
                      dict(initial_source_anchor=ident(2)), dict(consensus_schedule="11"*32), dict(expires_daa=120),
                      dict(maximum_service_until_daa=499), dict(maximum_evidence_until_daa=599),
                      dict(resources=[1]*6), dict(first_sequence=101), dict(coverage_until_ms=1),
                      dict(maximum_leases=True), dict(maximum_exchange_bytes=1 << 64), dict(signature_hex=""),
                      dict(maximum_leases=0), dict(end_sequence_exclusive=101), dict(cycles_per_lease=0)):
            with self.subTest(patch=patch):
                self.policies[3].write_text(json.dumps(dict(self.p[3], **patch)))
                self.refused()

    def test_duplicate_or_malformed_inputs(self):
        raw = self.views[3].read_text()
        for text in ('{"version":1,' + raw[1:], raw.replace('"version": 1', '"version": 1.0'),
                     raw.replace('"version": 1', '"version": NaN'), raw + " " * cli.LIMIT):
            self.views[3].write_text(text)
            self.refused()
        self.views[3].unlink()
        os.link(self.views[0], self.views[3])
        self.refused()


if __name__ == "__main__":
    unittest.main()
