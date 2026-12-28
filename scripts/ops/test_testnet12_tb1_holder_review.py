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
        self.profile = dict(genesis=tb.GENESIS, params="01"*32, schedule="03"*32)
        self.expected = [dict(peer=f"peer{i}", importEpoch=1, **self.profile) for i in holder.TUNNEL_BONDS]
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
        self.assertTrue(all(len(r["missing"]) == (6 if r["splitOwner"] else 7) for r in result["seats"]))
        self.assertFalse(result["signingAuthorized"] or result["paymentAuthorized"] or result["nativeAdmissionConfirmed"])

    def test_all_missing_files_and_split_owner_are_reported_before_inspection(self):
        terms = "55"*32
        def run():
            return authority.inventory_preflight(self.inventory, self.expected, self.profile, dict(roleTermsSha256=terms))

        with patch.object(authority, "inspect", side_effect=AssertionError("inspection must wait for documents")):
            report = run()
        self.assertEqual((report["missingConfigCount"], report["missingKeyMetadataCount"]), (20, 7))
        self.assertEqual(set(report["inventoryHeldBonds"]), set(holder.TUNNEL_BONDS))
        self.assertFalse(report["authorityDocumentsChecked"] or report["runtimeConfigurationInstalled"])
        for seat in report["seats"]:
            self.assertEqual(set(seat["missingConfigs"]), set(authority.DOCS.values()) | {"initial-role-terms.borsh"})
            self.assertEqual(set(seat["missingKeyMetadata"]), set(local.KEYS[1:] if seat["splitOwner"] else local.KEYS))
            snap = next(row["snapshot"] for row in self.rows if row["bond"] == seat["bond"])
            snap["configs"].update({key: terms for key in seat["missingConfigs"]})
            snap["keys"].update({key: "metadataOnly" for key in seat["missingKeyMetadata"]})
        report = run()
        self.assertEqual(report["inventoryHeldBonds"], [6])
        split, = (s for s in report["seats"] if s["splitOwner"])
        self.assertEqual((split["seat"], split["ownerCustodian"], split["roleCustodian"]), (3, "seat7", "Host95"))
        self.assertEqual(split["initialPossessionTransfer"], "TB1KPF01")
        self.assertIn("splitCustodyPairUnverified", split["inventoryHolds"])
        self.assertFalse(report["localKeysVerified"] or report["archivePathsVerified"] or report["selectedSourcesVerified"])
        with patch.dict(self.expected[1], schedule="31"*32), self.assertRaises(ValueError):
            run()

    def test_split_owner_seed_must_not_be_moved_to_worker(self):
        self.rows[-1]["snapshot"]["keys"][local.KEYS[0]] = "metadataOnly"
        with self.assertRaisesRegex(ValueError, "owner material at split worker"):
            holder.review(self.inventory, self.expected)

    def test_split_pair_bound_to_inspected_native_authority(self):
        from hashlib import sha256

        policy_id = "ab"*64
        mode = sha256(bytes.fromhex(policy_id)).hexdigest()
        raw = b'{"terms":{"version":3}}'
        digest = sha256(raw).hexdigest()
        for row in self.rows:
            snap = row["snapshot"]
            for key in local.KEYS:
                if key != local.KEYS[0] or row["bond"] != 6:
                    snap["keys"][key] = "metadataOnly"
            snap["configs"].update({name: digest for name in local.CONFIGS if snap["configs"][name] == "missing"})
        seat, = (s for s in holder.review(self.inventory, self.expected)["seats"] if s["splitOwner"])
        sample = dict(schema=1, version=3, modeSha256=mode, exchangeSha256=mode,
                      policySha256=digest, retainedAuthoritySha256="missing", freshExchange=True,
                      keyMetadataOnly=True, signingAuthorized=False)
        record = dict(ownerCustodian=seat["ownerCustodian"], roleCustodian=seat["roleCustodian"],
                      owner=dict(sample, role="owner"), worker=dict(sample, role="worker"))
        copies = {b: {"duty-keys":raw} for b in holder.TUNNEL_BONDS}

        def inspect(cli, snapshot, documents, identity, bond, trial, daa):
            return dict(bond=bond, dutyAuthorityId=policy_id, authorizedSources=[str(bond)+":0"])

        def run(bundle):
            with patch.object(authority, "reconcile", side_effect=inspect):
                return authority.fleet(None, self.inventory, self.expected, copies, self.profile,
                                       dict(roleTermsSha256=digest), 1, split_inventories=bundle)

        result = run({"6":record})
        self.assertEqual(result["inventoryHeldBonds"], [6])
        checked, = (s for s in result["seats"] if s["splitOwner"])
        self.assertEqual(checked["inventoryHolds"], ["splitRelayAndPossessionUnverified"])
        self.assertTrue(checked["splitReview"]["splitCustodyLayoutVerified"])
        self.assertFalse(checked["splitReview"]["relayVerified"] or result["localKeysVerified"]
                         or result["signingAuthorized"] or result["paymentAuthorized"])
        for bundle in ({}, {"5":record}, {"6":dict(record, ownerCustodian=seat["roleCustodian"])},
                       {"6":dict(record, worker=record["owner"])},
                       {"6":dict(record, owner=dict(record["owner"], policySha256="01"*32))}):
            with self.assertRaises(ValueError):
                run(bundle)
        policy_id = "13"*64
        with self.assertRaises(ValueError):
            run({"6":record})

    def test_missing_inventory_reports_all_seats_without_cli_or_copies(self):
        from contextlib import redirect_stdout
        from io import StringIO
        import testnet12_tb1_rc3 as rc
        trial = dict.fromkeys(("initialScheduleId", "ruleId", "blueAfterResult", "daaAfterStart", "maxShift",
                               "blueStride", "daaStride", "serviceSpanDaa", "initialFeeEstimate", "initialFunding"), None)
        trial.update(roleTermsSha256="55"*32, isolatedAlternatingClock={}, adopted=False, status="UNADOPTED_CANDIDATE")
        with TemporaryDirectory() as tmp, patch.object(rc, "pins", return_value=(self.profile, dict(activation_daa=1))), \
                patch.object(holder.candidate, "preflight", return_value=trial), \
                patch.object(authority.subprocess, "check_output", side_effect=AssertionError("unexpected CLI")):
            args = ["--daa", "2"]
            for name, value in dict(original={}, profile=dict(palw_common_duty={}), release={}, trial=dict(activation=2),
                                    peers=dict(peers=self.expected), holders=self.inventory).items():
                path = Path(tmp)/name
                path.write_bytes(holder.canonical(value))
                args.extend(["--"+name, str(path)])
            output = StringIO()
            with redirect_stdout(output):
                authority.main([*args, "--inventory-only"])
            result = authority.document(output.getvalue().encode())
            self.assertEqual(result["missingConfigCount"], 20)
            with redirect_stdout(StringIO()), self.assertRaises(SystemExit) as stopped:
                authority.main(args)
            self.assertEqual(stopped.exception.code, 2)

    def test_initial_and_named_fee_sources_cannot_be_reused(self):
        payer = dict(authorized_sources=[dict(transactionId="33"*64, index=5)], service_income=None)
        fees = dict(entries=[authority.role_scope("ab"*64), dict(outpoint="14"*64+":1")])
        initial = {"24"*64+":1"}
        self.assertEqual(authority.fee_sources(payer, fees, initial), (["33"*64+":5"], ["14"*64+":1"]))
        for source in ("24"*64+":1", "33"*64+":05"):
            with patch.dict(fees["entries"][1], outpoint=source), self.assertRaises(ValueError):
                authority.fee_sources(payer, fees, initial)
        with patch.dict(payer, service_income={}), self.assertRaises(ValueError):
            authority.fee_sources(payer, fees, initial)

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
                authority.fleet(None, self.inventory, self.expected, copies, self.profile, dict(roleTermsSha256="55"*32), 1)

    def test_selected_fee_check_cannot_clear_custody_holds(self):
        import testnet12_tb1_selected_funding as selected
        payers = {b:f"{b+1:02x}"*64 for b in holder.TUNNEL_BONDS}
        copies = {b:{"operation-policy":holder.canonical({"terms":{"payer":payer}})} for b,payer in payers.items()}
        def inspected(cli, snapshot, documents, identity, bond, trial, daa):
            return dict(bond=bond, authorizedSources=[payers[bond]+":0"], selectedSourcesVerified=False,
                        admissionFrom=1, admissionUntilExclusive=10)
        point = dict(daa=1, virtualDaa=2)
        trial = dict(roleTermsSha256="55"*32, deadlineExclusiveDaa=3)
        def check():
            return authority.fleet(None, self.inventory, self.expected, copies, self.profile,
                                   trial, 1, clients=[object() for _ in range(4)])
        with patch.object(authority, "reconcile", side_effect=inspected), patch.object(
                selected, "observe", return_value=dict(selectedSourcesVerified=True, openingInputsVerified=True, point=point)) as observe:
            report = check()
            for changes in (dict(daa=2), dict(virtualDaa=3)):
                with patch.dict(point, changes), self.assertRaisesRegex(ValueError, "reviewed recovery window"):
                    check()
            with patch.dict(trial, deadlineExclusiveDaa=20), patch.dict(point, virtualDaa=10), self.assertRaises(ValueError):
                check()
        self.assertTrue(observe.call_args.kwargs["include_opening"])
        self.assertEqual(len(observe.call_args.args[3]), 4)
        for payer, points in observe.call_args.args[3]:
            self.assertEqual(points, [payer+":0"])
        self.assertTrue(report["selectedSourcesVerified"])
        self.assertEqual(set(report["inventoryHeldBonds"]), set(holder.TUNNEL_BONDS))
        self.assertFalse(report["paymentAuthorized"] or report["signingAuthorized"])

    def test_unsigned_and_bounded_archive(self):
        pairs = [dict(directory="claims", backup="backup")]
        settings = authority.unsigned_settings("01"*64, 700_000, pairs, 4, 2, 4096)
        entry = settings["common-fees"]["entries"][0]
        self.assertEqual(entry, dict(packet=authority.TOKEN, assignment="01"*64, outpoint="ordinary-policy"))
        for path in ("claims", "claims/backup", "../base", "/claims"):
            with self.assertRaises(ValueError):
                authority.unsigned_settings("01"*64, 700_000, [dict(directory="claims", backup=path)], 4, 2, 4096)
        with self.assertRaises(ValueError):
            authority.unsigned_settings("00"*64, 700_000, pairs, 4, 2, 4096)
        with self.assertRaisesRegex(ValueError, "floor"):
            authority.unsigned_settings("01"*64, tb.CONTROL_FLOOR-1, pairs, 4, 2, 4096)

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
                     dutyAssignment="24"*64, keyBoundAssignment="25"*64, validFromDaa=100, deadlineExclusiveDaa=116,
                     initialFeeEstimate=dict(feesSompi=dict(perKeyBinding=652_062)),
                     exposureSompi=1000, generationSevenServiceEnd=2676, generationSevenEvidenceEnd=2820,
                     roleTermsSha256="10"*32)
        material = authority.document((holder.PUBLIC/"bond-0.json").read_bytes())
        duty = dict(domain, version=3, profile=tb.ADOPTED_STAGE_POLICY_ID, initial_assignment=trial["dutyAssignment"],
                    initial_authority=trial["keyBoundAssignment"], channels=[c["commitment"] for c in material["channels"]],
                    maximum_successor_generations=6, maximum_bindings=6, maximum_role_exposure_sompi=1000,
                    maximum_service_until_daa=2676, maximum_evidence_until_daa=2820)
        payer = dict(domain, network=authority.network_domain(tb.GENESIS), gc2_profile=None, fast_final_profile=None,
                     fee_plan="11"*64, authorized_sources=[tx], maximum_fee_per_action_sompi=800_000,
                     maximum_reserved_input_sompi=1_000_000)
        entries = authority.unsigned_settings("12"*64, 700_000, [dict(directory="a",backup="b")], 4, 2, 4096)
        entries.update({"duty-keys": duty, "operation-policy": payer})
        source = dict(owner_key_hex="ab"*2592, worker_key_hex=material["signingKeyHex"])
        payer_source = dict(verification_key_hex="cd"*2592)
        payer_address = authority.blake2b(bytes.fromhex(payer_source["verification_key_hex"]),
                                          key=b"kaspa-pq-v2/address/mldsa87").hexdigest()
        payer.update(payer=payer_address, change_recipient=payer_address, service_income=None)
        duty.update(owner=authority.blake2b(bytes.fromhex(source["owner_key_hex"])).hexdigest(),
                    worker=authority.blake2b(bytes.fromhex(source["worker_key_hex"])).hexdigest())
        copies = {kind:holder.canonical({"duty-keys":source, "operation-policy":payer_source}.get(kind, {})) for kind in entries}
        files = {authority.DOCS[k]:holder.fingerprint(raw) for k,raw in copies.items()}
        files["initial-role-terms.borsh"] = trial["roleTermsSha256"]
        manifest, roster, fees, owners = holder.candidate.review.sources()
        owner = next(s for s in owners["candidates"] if s["bondIndex"] == 0)
        owner["ownerKeySha256"] = holder.fingerprint(bytes.fromhex(source["owner_key_hex"]))
        owner["ownerAddressPayload"] = authority.blake2b(bytes.fromhex(source["owner_key_hex"]),
                                                        key=b"kaspa-pq-v2/address/mldsa87").hexdigest()

        def inspect(cli, kind, raw):
            return dict(terms=entries[kind], authorityId=("12" if kind=="duty-keys" else "11")*64)

        def review():
            return authority.reconcile(None, dict(configs=files), copies, identity, 0, trial, 110)

        with patch.object(holder.candidate.review, "sources", return_value=(manifest,roster,fees,owners)), \
                patch.object(authority, "inspect", side_effect=inspect):
            self.assertEqual(review()["maximumFeePerAction"], 700_000)
            remote = next(row for row in owners["candidates"] if row["ownerCustodian"] != owner["roleCustodian"])
            with patch.dict(remote, ownerAddressPayload=payer_address):
                with self.assertRaisesRegex(ValueError, "remote bond custodian"):
                    review()
            role = authority.role_scope("12"*64)
            for obj, field, value in [(owner, "ownerKeySha256", "99"*32), (owner, "bondTransactionId", "66"*64),
                                      (payer, "payer", "33"*64), (payer, "change_recipient", "31"*64),
                                      (duty, "owner", duty["worker"]), (duty, "worker", duty["owner"]),
                                      (entries["managed-archives"], "pairs", [dict(directory="a", backup="a/b")]),
                                      (entries["common-fees"], "entries", [role, authority.role_scope("21"*64)]),
                                      (entries["common-fees"], "entries", [role, dict(role, packet="isolated-role-split-v4.packet")]),
                                      (entries["common-fees"], "entries", [role, dict(role, packet="x", outpoint=fees["transactions"][0]["outpoint"])]),
                                      (payer, "expires_daa", 110), (payer,"fee_plan","00"*64),
                                      (trial, "deadlineExclusiveDaa", 110),
                                      (payer, "maximum_reserved_input_sompi", 652_062),
                                      (payer, "maximum_fee_per_action_sompi", 652_061),
                                      (payer, "maximum_fee_per_action_sompi", tb.CONTROL_FLOOR-1),
                                      (entries["common-fees"], "maximum_fee_sompi", tb.CONTROL_FLOOR-1),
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
                         rolePolicy=tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex(),
                         blueStride=0, daaStride=316, exposureSompi=terms["exposure_sompi"],
                         generationSevenServiceEnd=2312, generationSevenEvidenceEnd=2456)
            files["initial-role-terms.borsh"] = trial["roleTermsSha256"]
            duty.update(maximum_service_until_daa=2312, maximum_evidence_until_daa=2456,
                        maximum_role_exposure_sompi=terms["exposure_sompi"], expires_daa=2312)
            payer.update(expires_daa=2312)
            self.assertEqual(review()["serviceUntilExclusive"], 2312)
            for obj, field, value in [(trial, "rolePolicy", "5b"*64), (trial, "ruleId", "2a"*64), (trial, "blueStride", 1),
                                      (trial, "daaStride", 368), (trial, "serviceSpanDaa", 315),
                                      (duty, "maximum_evidence_until_daa", 2455),
                                      (payer, "maximum_fee_per_action_sompi", 0), (payer, "expires_daa", 2311)]:
                with patch.dict(obj, {field:value}), self.assertRaises(ValueError):
                    review()

    def test_public_edge_and_legacy_same_span_are_not_interchangeable(self):
        import testnet12_tb1_edge_fence as edge
        at, start = 36000, 36001
        rules = edge.descriptor(at)
        rule = edge.rule_id(rules)
        def basis(pair):
            terms, raw = pair
            return dict(validFromDaa=start, ruleId=rule, roleTermsSha256=holder.fingerprint(raw),
                        rolePolicy=tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex(),
                        exposureSompi=terms["exposure_sompi"], serviceSpanDaa=316,
                        daaStride=316, blueStride=0)
        modern = basis(edge.role_terms(start, rules))
        original = basis(holder.candidate.role_terms(start, 316, rule))
        check = authority.check_role_commitment
        check(modern, edge_rules=rules)
        check(original)
        with self.assertRaises(ValueError):
            check(original, edge_rules=rules)
        with self.assertRaises(ValueError):
            check(modern)
        with self.assertRaises(ValueError):
            check(modern, edge_rules=edge.descriptor(at - 1))
        for field, value in (("ruleId", "01"*64), ("validFromDaa", at - 1),
                             ("rolePolicy", original["rolePolicy"]), ("blueStride", 1),
                             ("roleTermsSha256", original["roleTermsSha256"]),
                             ("exposureSompi", 0), ("serviceSpanDaa", 315), ("daaStride", 315)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                check(dict(modern, **{field:value}), edge_rules=rules)

    def test_ordinary_payer_custody_matrix(self):
        _, roster, _, owners = holder.candidate.review.sources()
        for order in (roster["seats"], list(reversed(roster["seats"]))):
            mapping = dict(roster, seats=order)
            for target in owners["candidates"]:
                bond = target["bondIndex"]
                # Unrelated payer requires separate native possession and fee checks.
                authority.check_payer_custody(mapping, owners, bond, "ab"*64)
                for other in owners["candidates"]:
                    with self.subTest(worker=bond, principal=other["bondIndex"]):
                        args = (mapping, owners, bond, other["ownerAddressPayload"])
                        if target["roleCustodian"] == other["ownerCustodian"]:
                            authority.check_payer_custody(*args)
                        else:
                            with self.assertRaisesRegex(ValueError, "remote bond custodian"):
                                authority.check_payer_custody(*args)

    def test_custody_checks_entire_owner_set(self):
        _, roster, _, owners = holder.candidate.review.sources()
        candidates = owners["candidates"]
        local = next(row for row in candidates if row["bondIndex"] == 0)
        address = local["ownerAddressPayload"]
        for rows in (candidates[:-1], candidates[:-1]+[candidates[0]],
                     [dict(row, ownerAddressPayload=address) if row != local else row for row in candidates],
                     [dict(row, ownerAddressPayload="00"*64) if row != local else row for row in candidates]):
            with self.assertRaises(ValueError):
                authority.check_payer_custody(roster, dict(owners, candidates=rows), 0, address)
        for value in ("00"*64, address.upper(), address[:-2]):
            with self.assertRaises(ValueError):
                authority.check_payer_custody(roster, owners, 0, value)
