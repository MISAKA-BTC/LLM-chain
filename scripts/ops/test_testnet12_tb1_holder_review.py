from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_holder_authority as authority
import testnet12_tb1_holder_inventory as local
import testnet12_tb1_holder_review as holder

tb = holder.candidate.tb


class InventoryTests(TestCase):
    def setUp(self):
        self.expected = [dict(peer=f"peer{i}", genesis=tb.GENESIS) for i in holder.TUNNEL_BONDS]
        endpoints = {i:f"192.0.2.{i+1}:28446" for i in holder.TUNNEL_BONDS}
        routes = holder.configuration(endpoints)
        rows = []
        for bond in holder.TUNNEL_BONDS:
            keys = {k:"metadataOnly" for k in local.COMMON}
            keys.update({k:"missing" for k in local.KEYS})
            files = {k:"missing" for k in local.CONFIGS}
            files["public.json"] = holder.fingerprint((holder.PUBLIC/f"bond-{bond}.json").read_bytes())
            files["successor-peers.json"] = holder.fingerprint(holder.canonical(routes[bond]))
            snap = dict(schema=1, keys=keys, configs=files, freeBytes=1000, conflicts=[])
            rows.append(dict(bond=bond, peer=f"peer{bond}", endpoint=endpoints[bond], snapshot=snap))
        self.rows = rows
        self.inventory = dict(seats=rows)

    def test_inventory_stat_only_and_reject_links(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            keys = root/"common-87-keys"
            keys.mkdir(mode=0o700)
            secret = keys/"storage.key"
            secret.touch(mode=0o600)
            secret.write_bytes(b"x"*32)
            (root/"ready-fee.seed").symlink_to(secret)
            with patch.object(local.os, "fdopen", side_effect=AssertionError("unexpected key read")):
                result = local.inventory(root)
            self.assertEqual(result["keys"]["storage.key"], "metadataOnly")
            self.assertEqual(result["keys"]["ready-fee.seed"], "unsafe")
            secret.chmod(0o644)
            self.assertEqual(local.inventory(root)["keys"]["storage.key"], "unsafe")

    def test_no_custody_inferred_from_routing(self):
        result = holder.review(self.inventory, self.expected)
        self.assertEqual(result["routingMatches"], 4)
        self.assertEqual([r["bond"] for r in result["seats"] if r["splitOwner"]], [6])
        self.assertTrue(all(len(r["missing"]) == 7 for r in result["seats"]))
        self.assertFalse(result["signingAuthorized"] or result["paymentAuthorized"] or result["nativeAdmissionConfirmed"])

    def test_changed_peer_or_endpoint(self):
        self.rows[0]["endpoint"] = self.rows[1]["endpoint"]
        with self.assertRaises(ValueError):
            holder.review(self.inventory, self.expected)
        self.rows.reverse()
        with self.assertRaisesRegex(ValueError, "pinned custodian"):
            holder.review(self.inventory, self.expected)

    def test_conflicts_and_unsafe_key_block_review(self):
        s = self.rows[0]["snapshot"]
        s["conflicts"].append("ready-fees.json")
        with self.assertRaisesRegex(ValueError, "conflicting"):
            holder.review(self.inventory, self.expected)
        s["conflicts"].clear()
        s["keys"][local.COMMON[1]] = "unsafe"
        with self.assertRaisesRegex(ValueError, "unsafe"):
            holder.review(self.inventory, self.expected)

    def test_reject_changed_terms_and_public_key(self):
        files = self.rows[2]["snapshot"]["configs"]
        files["initial-role-terms.borsh"] = "ab"*32
        with self.assertRaisesRegex(ValueError, "ROLE terms"):
            holder.review(self.inventory, self.expected, terms_sha256="aa"*32)
        files["public.json"] = "00"*32
        with self.assertRaisesRegex(ValueError, "different key"):
            holder.review(self.inventory, self.expected)

    def test_duplicate_payer_inputs_never_fund_two_seats(self):
        copies = {b:{} for b in holder.TUNNEL_BONDS}
        with patch.object(authority, "reconcile", side_effect=lambda *args: dict(authorizedSources=["same:1"])):
            with self.assertRaisesRegex(ValueError, "reused"):
                authority.fleet(None, self.inventory, self.expected, copies, {}, dict(roleTermsSha256="55"*32), 1)

    def test_unsigned_and_bounded_archive(self):
        pairs = [dict(directory="claims", backup="backup")]
        settings = authority.unsigned_settings("01"*64, 1000, pairs, 4, 2, 4096)
        entry = settings["common-fees"]["entries"][0]
        self.assertEqual(entry, dict(packet=authority.TOKEN, assignment="01"*64, outpoint="ordinary-policy"))
        for path in ("claims", "claims/backup", "../base", "/claims"):
            with self.assertRaises(ValueError):
                authority.unsigned_settings("01"*64, 1000, [dict(directory="claims", backup=path)], 4, 2, 4096)
        with self.assertRaises(ValueError):
            authority.unsigned_settings("00"*64, 1000, pairs, 4, 2, 4096)

    def test_unsigned_fee_config_cannot_impersonate_duty(self):
        info = dict(version=1, kind="common-fees", signaturesVerified=False, authorityId="01"*64,
                    nativeAdmissionConfirmed=False, runtimeConfigurationInstalled=False, terms={})
        with patch.object(authority.subprocess, "check_output", return_value=holder.canonical(info)):
            with self.assertRaisesRegex(ValueError, "wrong inspected"):
                authority.inspect("cli", "duty-keys", b"{}")

    def test_seventh_generation_mandate_cross_checks(self):
        # Synthetic native inspection receipts, never usable as signatures.
        tx = dict(transactionId="31"*64, index=1)
        domain = dict(genesis=tb.GENESIS, consensus_params="01"*32, consensus_schedule="03"*32,
                      not_before_daa=100, expires_daa=2676)
        identity = dict(genesis=tb.GENESIS, params=domain["consensus_params"], schedule=domain["consensus_schedule"])
        trial = dict(status="UNADOPTED_CANDIDATE", signingAuthorized=False, submitted=False,
                     dutyAssignment="24"*64, keyBoundAssignment="25"*64, validFromDaa=100,
                     exposureSompi=1000, generationSevenServiceEnd=2676, generationSevenEvidenceEnd=2820,
                     roleTermsSha256="10"*32)
        material = authority.document((holder.PUBLIC/"bond-0.json").read_bytes())
        duty = dict(domain, version=3, profile=tb.ADOPTED_STAGE_POLICY_ID, initial_assignment=trial["dutyAssignment"],
                    initial_authority=trial["keyBoundAssignment"], channels=[c["commitment"] for c in material["channels"]],
                    maximum_successor_generations=6, maximum_bindings=6, maximum_role_exposure_sompi=1000,
                    maximum_service_until_daa=2676, maximum_evidence_until_daa=2820)
        payer = dict(domain, network=authority.network_domain(tb.GENESIS), gc2_profile=None, fast_final_profile=None,
                     fee_plan="11"*64, authorized_sources=[tx], maximum_fee_per_action_sompi=2000)
        entries = authority.unsigned_settings("12"*64, 1000, [dict(directory="a",backup="b")], 4, 2, 4096)
        entries.update({"duty-keys": duty, "operation-policy": payer})
        source = dict(owner_key_hex="ab"*2592, worker_key_hex=material["signingKeyHex"])
        copies = {kind:holder.canonical(source if kind=="duty-keys" else {}) for kind in entries}
        files = {authority.DOCS[k]:holder.fingerprint(raw) for k,raw in copies.items()}
        files["initial-role-terms.borsh"] = trial["roleTermsSha256"]
        manifest, roster, fees, owners = holder.candidate.review.sources()
        owner = next(s for s in owners["candidates"] if s["bondIndex"] == 0)
        owner["ownerAddressPayload"] = authority.blake2b(bytes.fromhex(source["owner_key_hex"]),
                                                        key=b"kaspa-pq-v2/address/mldsa87").hexdigest()

        def inspect(cli, kind, raw):
            return dict(terms=entries[kind], authorityId=("12" if kind=="duty-keys" else "11")*64)

        def review():
            return authority.reconcile(None, dict(configs=files), copies, identity, 0, trial, 110)

        with patch.object(holder.candidate.review, "sources", return_value=(manifest,roster,fees,owners)), \
                patch.object(authority, "inspect", side_effect=inspect):
            self.assertEqual(review()["maximumFeePerAction"], 1000)
            for obj, field, value in [(payer, "expires_daa", 110), (payer,"fee_plan","00"*64),
                                      (duty,"version",2), (duty,"maximum_bindings",5),
                                      (duty,"maximum_successor_generations",5),
                                      (duty,"maximum_service_until_daa",2675),
                                      (payer,"expires_daa",2675), (duty,"expires_daa",2675),
                                      (trial,"generationSevenServiceEnd",1572),
                                      (trial,"generationSevenEvidenceEnd",1716),
                                      (duty,"maximum_evidence_until_daa",2819),
                                      (duty,"initial_authority",trial["dutyAssignment"]),
                                      (payer,"authorized_sources",[tx,tx])]:
                with patch.dict(obj, {field:value}), self.assertRaises(ValueError):
                    review()
            # Recompute the exact span from the same ROLE terms the snapshot commits.
            rule = "1a"*64
            terms, raw = holder.candidate.role_terms(100, 316, rule)
            trial.update(ruleId=rule, roleTermsSha256=holder.fingerprint(raw), serviceSpanDaa=316,
                         blueStride=0, daaStride=316, exposureSompi=terms["exposure_sompi"],
                         generationSevenServiceEnd=2312, generationSevenEvidenceEnd=2456)
            files["initial-role-terms.borsh"] = trial["roleTermsSha256"]
            duty.update(maximum_service_until_daa=2312, maximum_evidence_until_daa=2456,
                        maximum_role_exposure_sompi=terms["exposure_sompi"], expires_daa=2312)
            payer.update(expires_daa=2312)
            self.assertEqual(review()["serviceUntilExclusive"], 2312)
            for obj, field, value in [(trial, "ruleId", "2a"*64), (trial, "blueStride", 1),
                                      (trial, "daaStride", 368), (trial, "serviceSpanDaa", 315),
                                      (duty, "maximum_evidence_until_daa", 2455),
                                      (payer, "maximum_fee_per_action_sompi", 0), (payer, "expires_daa", 2311)]:
                with patch.dict(obj, {field:value}), self.assertRaises(ValueError):
                    review()
