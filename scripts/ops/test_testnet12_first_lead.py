"""Migration census fixtures. These never sign or install a profile."""
from copy import deepcopy
from unittest import TestCase

from testnet12_first_lead import candidate


class Census(TestCase):
    def setUp(self):
        self.prior = dict(genesis="55"*64, params="44"*32, schedule="33"*32)
        self.roster = [f"{n:02x}"*64 for n in range(1, 8)]
        self.snapshot = dict(
            point=dict(block="aa"*64, daa=33099, blue=132997, virtualDaa=33099, nowDaa=33100),
            budget=dict(tipBlock="aa"*64, epoch=dict(index=20, startDaa=32800, sumA="0", accruedSompi=0),
                        kind="palwModelAllocation", version=1, engine=True, allocationRollPending=False,
                        blockUnitsPerBlock=1000000, truncated=False, modelCount=0, models=[], nowDaa=33100,
                        fence=dict(status="active", fromDaa=18400, allocationFromDaa=18400, allocationEpoch=20),
                        nextAllocationEpochDaa=33520),
            allocation=dict(tipBlock="aa"*64, assigned=True, bondActive=True, effective=[], sequence=1,
                            pendingSinceEpoch=19, pendingPromotionEpoch=21, pendingPromotionDaa=33520,
                            pending=[dict(model=self.roster[1], amountSompi=12345)]),
            models={m: dict(marketExists=i < 2, effectiveAdmissionYes=i < 2, miningAuthorized=i < 2,
                            selectedEpochAllocation=None, selectedAllocationEpoch=20, nextAllocationBoundaryDaa=33520) for i, m in enumerate(self.roster)},
            opening=[dict(model=m, block=f"{20-i:02x}"*64, daa=32500-i, blue=131799-i, generation=1,
                          tags=["4d41443251433033"]) for i, m in enumerate(self.roster[:2])])

    def observations(self):
        return [(dict(self.prior, peer=str(i), importEpoch=1), deepcopy(self.snapshot)) for i in range(4)]

    def test_order_is_selected_history_not_roster(self):
        rule = candidate(self.observations(), self.roster, self.prior)
        self.assertEqual(rule['activation_daa'], 33199)
        self.assertEqual(rule['openings'], [[131798, '13'*64], [131799, '14'*64]] + [None]*5)
        self.snapshot['opening'].reverse()
        self.assertEqual(rule, candidate(self.observations(), self.roster, self.prior))

    def test_no_forecast_on_unconfirmed_or_changed_history(self):
        for key, value in [('sequence', 2), ('effective', [1]), ('pendingPromotionDaa', 33519)]:
            snap = deepcopy(self.snapshot)
            snap['allocation'][key] = value
            with self.assertRaises(ValueError):
                candidate([(p, snap) for p, _ in self.observations()], self.roster, self.prior)
        obs = self.observations()
        obs[0][1]['point']['block'] = 'bb'*64
        with self.assertRaises(ValueError):
            candidate(obs, self.roster, self.prior)
        for field in ('late', 'missing', 'duplicate'):
            sample = self.observations()
            for _, s in sample:
                if field == 'late':
                    s['point']['daa'] = 33420
                elif field == 'missing':
                    s['opening'].pop()
                else:
                    s['opening'][0]['block'] = s['opening'][1]['block']
            with self.assertRaises(ValueError):
                candidate(sample, self.roster, self.prior)

    def test_four_matching_invalid_censuses_are_rejected(self):
        for fault in ("generation", "tags", "order", "same_block", "duplicate_part"):
            with self.subTest(fault=fault):
                snap = deepcopy(self.snapshot)
                late, early = snap["opening"]
                if fault == "generation":
                    early["generation"] = True
                elif fault == "tags":
                    early["tags"] = "prefix4d41443251433033"
                elif fault == "order":
                    late["daa"] = early["daa"] - 1
                elif fault == "same_block":
                    late.update(blue=early["blue"], block=early["block"])
                else:
                    snap["allocation"]["pending"] *= 2
                with self.assertRaises(ValueError):
                    candidate([(p, snap) for p, _ in self.observations()], self.roster, self.prior)

    def test_fleet_pins_and_selected_openings(self):
        from unittest.mock import Mock, patch
        from testnet12_first_lead import observe_fleet
        from testnet12_mad2_follow import model_digest
        from smol_admission_carriers import REGISTRANT_BOND

        snap = self.snapshot
        cp = dict(snap["point"], virtualDaa=33099, nowDaa=33100)
        peers = [p for p, _ in self.observations()]
        clients = [Mock() for _ in peers]
        terms = {r["model"]: dict(model=r["model"], effectiveAdmissionBlock=r["block"],
                                  effectiveAdmissionOpening=dict(generation=1)) for r in snap["opening"]}
        blocks = {r["block"]: dict(header=dict(hash=r["block"], blueScore=r["blue"], daaScore=r["daa"]),
                                   verboseData=dict(hash=r["block"], isChainBlock=True),
                                   transactions=[{}, dict(payload=r["tags"][0])]) for r in snap["opening"]}

        def view(peer, name, key):
            if name == "mad2-admission":
                return dict(model=terms[key], selectedBlock=cp["block"], selectedDaa=cp["daa"], nowDaa=33100)
            if name == "capital-assignment":
                return dict(snap["allocation"], bond=REGISTRANT_BOND, nowDaa=33100)
            return dict(snap["budget"], nowDaa=33100)

        for peer, who in zip(clients, peers):
            peer.pin = who, cp, []
            peer.call.side_effect = lambda method, args: dict(block=blocks[args["hash"]])
        for model, data in terms.items():
            snap["models"][model]["modelViewSha256"] = model_digest(data)

        def observe():
            return observe_fleet(clients, peers, self.roster, self.prior)

        with patch("testnet12_paid_producer._pin", side_effect=lambda peer, _: peer.pin), \
             patch("testnet12_paid_producer._view", side_effect=view), \
             patch("testnet12_mad2_follow.model_status",
                   side_effect=lambda peer, key, *_: ({"epoch": 1}, snap["models"][key])):
            rule, reads = observe()
            self.assertEqual(rule, candidate(reads, self.roster, self.prior))
            self.assertEqual(rule["activation_daa"], 33199)
            with patch.dict(next(iter(blocks.values()))["verboseData"], isChainBlock=False):
                with self.assertRaisesRegex(ValueError, "outside selected history"):
                    observe()
            with patch.dict(next(iter(terms.values())), effectiveAdmissionBlock="bb"*64):
                with self.assertRaisesRegex(ValueError, "changed admission receipt"):
                    observe()
            with patch("testnet12_paid_producer._pin",
                       side_effect=lambda peer, _: (peer.pin if peer is not clients[0] else next(changing))):
                changing = iter([clients[0].pin, (peers[0], dict(cp, block="bb"*64), [])])
                with self.assertRaisesRegex(ValueError, "chain changed"):
                    observe()

    def test_unrelated_model_must_match_both_budget_axes(self):
        other = self.roster[-1]
        budget = self.snapshot["budget"]
        budget["epoch"].update(sumA="2", accruedSompi=100)
        budget.update(modelCount=1, models=[dict(model=other, epoch=20, weight="2", capitalSompi="2",
                      cPermille=1000, coefficientSource="commonAdmissionEpoch", reservedSompi=5,
                      availableSompi=95, availableBlockUnits=1500000)])
        selected = dict(epoch=20, epochStartDaa=32800, weight="2", availableSompi=95, availableBlockUnits=500000)
        self.snapshot["models"][other]["selectedEpochAllocation"] = selected
        candidate(self.observations(), self.roster, self.prior)
        for field in ("availableSompi", "availableBlockUnits"):
            with self.subTest(field=field):
                selected[field] += 1
                with self.assertRaises(ValueError):
                    candidate(self.observations(), self.roster, self.prior)
                selected[field] -= 1

    def test_legacy_roll_cannot_authorize_a_late_grant(self):
        from testnet12_first_lead import audit_legacy_roll
        model = self.roster[1]
        self.snapshot["allocation"]["bond"] = "same-bond"
        before = self.observations()
        s = self.snapshot
        block = "bb"*64
        s["point"].update(block=block, daa=33520, blue=133500, nowDaa=33521, virtualDaa=33520)
        a = s["allocation"]
        a.update(tipBlock=block, nowDaa=33521, effective=a["pending"], pending=None,
                 pendingPromotionDaa=None, pendingPromotionEpoch=None)
        b = s["budget"]
        b["fence"]["allocationEpoch"] = 21
        b["epoch"].update(index=21, startDaa=33520, sumA="1", accruedSompi=100)
        b.update(tipBlock=block, nowDaa=33521, nextAllocationEpochDaa=34240, modelCount=1,
                 models=[dict(model=model, epoch=21, weight="1", capitalSompi="1", reservedSompi=0,
                              availableSompi=100, availableBlockUnits=2000000, cPermille=1000,
                              coefficientSource="commonAdmissionEpoch")])
        for row in s["models"].values():
            row.update(selectedAllocationEpoch=21, nextAllocationBoundaryDaa=34240)
        s["models"][model]["selectedEpochAllocation"] = dict(
            epoch=21, epochStartDaa=33520, weight="1", availableSompi=100, availableBlockUnits=1000000)
        def audit():
            return audit_legacy_roll(before, self.observations(), self.roster, self.prior)
        report = audit()
        self.assertFalse(report["migrationAuthorized"] or report["lifetimeNonUseConfirmed"])
        self.assertNotIn("activation_daa", report)
        self.assertEqual(report["evidence"][0]["blockUnitDeficit"], 0)
        b["models"][0]["availableBlockUnits"] -= 1
        s["models"][model]["selectedEpochAllocation"]["availableBlockUnits"] -= 1
        self.assertEqual(audit()["evidence"][0]["blockUnitDeficit"], 1)
        a["sequence"] = 2
        with self.assertRaisesRegex(ValueError, "assignment"):
            audit()

    def test_rc3_overlay_rechecks_all_peers_after_slowest_response(self):
        import json
        from unittest.mock import patch
        from testnet12_first_lead import prepare_rc3_overlay
        from testnet12_mad2_models import REFERENCE
        ids = sorted(row["classId"] for row in json.loads(REFERENCE.read_bytes())["classes"])
        obs = self.observations()
        for _, snap in obs:
            snap["parents"] = ["cc"*64]
        peers = [p for p, _ in obs]
        rule = candidate(obs, self.roster, self.prior)
        def pin(i, _):
            peer, snap = obs[i]
            return peer, snap["point"], snap["parents"]
        profile = b'{"palw_mad2_first":{"activation_daa":32101}}'
        with patch("testnet12_tb1_rc3.pins", return_value=(self.prior, {})), \
             patch("testnet12_first_lead.observe_fleet", return_value=(rule, obs)) as reader, \
             patch("testnet12_paid_producer._pin", side_effect=pin) as verify:
            def run():
                return prepare_rc3_overlay(range(4), peers, b"", profile, b"")
            raw, record = run()
            reader.assert_called_once_with(range(4), peers, ids, self.prior)
            self.assertEqual(verify.call_count, 4)
            self.assertEqual(json.loads(raw), dict(json.loads(profile), palw_first_lead_t12=rule))
            self.assertFalse(record["deploymentAuthorized"] or record["signingAuthorized"])
            verify.side_effect = lambda i, p: (*pin(i, p)[:2], [] if i == 0 else obs[i][1]["parents"])
            with self.assertRaisesRegex(ValueError, "changed after census"):
                run()
            obs[0][1]["point"]["nowDaa"] = rule["activation_daa"]
            with self.assertRaisesRegex(ValueError, "already at Fence"):
                run()
