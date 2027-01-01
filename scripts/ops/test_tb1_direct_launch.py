"""Synthetic W10 argument and inventory regressions. No running nodes or DBs."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from tb1_session import create
import mac_paid_devnet_genesis as base
import paid_direct_genesis as direct
from testnet12_tb1_edge_worker import direct_launch as w

sys.path.append(str(Path(__file__).resolve().parents[1]/"drills"/"tests"))
from test_paid_direct_genesis import plan, public


def h(i):
    return f"{i:0128x}"


def put(path, data):
    raw = data if type(data) is bytes else w.canonical(data)
    path.write_bytes(raw)
    return dict(path=str(path), sha256=sha256(raw).hexdigest())


class DirectLaunch(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        root = self.root = self.home/"session"
        root.mkdir(mode=0o700)
        terms = self.home/"g1.json"
        put(terms, dict(plan(),registrationVersion=1))
        with patch.object(base, "check_genesis_openssl", return_value="fixture"), patch.object(base, "_derive_public_key", public):
            base.prepare_direct(root, terms)
        put(root/"economics.json", w.local.ECONOMICS.read_bytes())
        commit = "a"*40
        native = json.loads((root/direct.SUMMARY).read_bytes())
        native.update(genesis=h(2), utxoCommitment=h(3), bondCount=8, premineTxid=h(4),
                      consensusParamsId="1"*64, consensusScheduleId="2"*64, consensusIdentityId="3"*64,
                      build=dict(sourceCommit=commit, privateIntegrationConfig=True), fullDaa=15,
                      capacityPolicy=direct.STAGE.hex())
        self.inputs = dict(native=native, source_commit=commit, port_base=32000)
        for role in ("node_binary", "cli_binary"):
            path = self.home/role
            self.inputs[role] = put(path, (role+" "+commit).encode())
            path.chmod(0o700)

    def test_w11_without_capacity_never_builds_predecessor_specs(self):
        root = self.home/"w11"
        root.mkdir(mode=0o700)
        terms = self.home/"w11.json"
        put(terms, dict(plan(), carriage=dict(version=1,originMs=10000,intervalMs=2000,slotLimit=48000,
            order=[2,0,1,3],faults=1,quorum=3,skewMs=10,signatureMs=35,propagationMs=50,verificationMs=20)))
        with patch.object(base,"check_genesis_openssl",return_value="fixture"), patch.object(base,"_derive_public_key",public):
            base.prepare_direct(root,terms)
        put(root/"economics.json",w.local.ECONOMICS.read_bytes())
        native = dict(self.inputs["native"], **json.loads((root/direct.SUMMARY).read_bytes()))
        native.update(directRegistration=direct.AUTH_DEPTH,deferredAwardProfile=True,shortCourtProfile=False,
                      v5Registration=dict(fromDaa=16,postFinalPolicy=dict(deferred_award={})))
        with patch.object(w,"fleet") as fleet, patch.object(w,"check_custody") as keys:
            with self.assertRaisesRegex(ValueError,"readback unavailable"):
                w.prepare(root,**dict(self.inputs,native=native))
            keys.assert_not_called()
            fleet.assert_not_called()

    def test_ordinary_first_eight_indexed_archives_and_one_treasury_heartbeat(self):
        result = w.prepare(self.root, **self.inputs)
        self.assertEqual(result["launch"]["clock"], {"mode": "wall"})
        self.assertEqual(len(result["specs"]), 8)
        self.assertEqual([link["node"] for link in result["links"]], list(range(1, 8)))
        ports = set()
        for i, (spec, topo) in enumerate(zip(result["specs"], result["topology"]["node"], strict=True)):
            self.assertEqual(spec["argv"][1:], topo["argv"])
            self.assertEqual(spec["argv"][1:6], ["--paid-devnet-node", *result["topology"]["profile"]])
            self.assertIn("--utxoindex", topo["argv"])
            self.assertIn("--archival", topo["argv"])
            self.assertEqual("--unsaferpc" in topo["argv"], i != 0)
            self.assertEqual(sum(a.startswith("--palw-heartbeat-miner-address=misakadev:") for a in topo["argv"]), int(i == 0))
            self.assertFalse(any("CLOCK" in k or k.startswith(("KASPAD_", "MISAKA_")) for k in spec["environment"]))
            for flag, key in zip(w.local.LISTENERS, w.PORTS, strict=True):
                value = topo["ports"][key]
                self.assertNotIn(value, ports)
                ports.add(value)
                self.assertIn(f"--{flag}=127.0.0.1:{value}", topo["argv"])
            self.assertFalse((Path(spec["cwd"])/"db").exists())
        self.assertEqual(len(ports), 40)
        self.assertFalse(result["launchAuthorized"])

    def test_foreign_build_reused_archive_ports_or_mixed_profile_rejected(self):
        for bad in (dict(port_base=65500), dict(port_base=True), dict(port_base=100),
                    dict(source_commit="b"*40), dict(cli_binary=self.inputs["node_binary"]),
                    dict(node_binary=dict(self.inputs["node_binary"], sha256="2"*64)),
                    dict(native=dict(self.inputs["native"], minimalGc2Activation={}))):
            with self.assertRaises(ValueError):
                w.prepare(self.root, **dict(self.inputs, **bad))
        (self.root/"node-8"/"db").mkdir()
        with self.assertRaises(ValueError):
            w.prepare(self.root, **self.inputs)

    def test_changed_custody_or_genesis_cannot_reuse_pins(self):
        (self.root/"node-8"/"keys"/"bond-7-owner.seed").chmod(0o644)
        with self.assertRaises(ValueError):
            w.prepare(self.root, **self.inputs)
        (self.root/"node-8"/"keys"/"bond-7-owner.seed").chmod(0o600)
        (self.root/"economics.json").write_bytes(b"{}")
        with self.assertRaises(ValueError):
            w.prepare(self.root, **self.inputs)

    def test_seal_requires_all_unstarted_cases_for_the_fixed_commit(self):
        doc = create("w10",self.inputs["source_commit"],self.inputs["node_binary"]["sha256"])
        doc["profile"] = self.inputs["source_commit"]
        for row in doc["cases"]+doc["tb1"]:
            row["plan"] = "observe in this session"
        ledger = self.root/"verification.json"
        put(ledger, dict(doc, cases=doc["cases"][:-1]))
        with self.assertRaises(ValueError):
            w.install(self.root, verification=ledger, **self.inputs)
        for bad in (dict(doc,tb1=doc["tb1"][:-1]),dict(doc,binarySha256="b"*64)):
            put(ledger,bad)
            with self.assertRaises(ValueError):
                w.install(self.root,verification=ledger,**self.inputs)
        put(ledger, doc)
        with patch.object(w, "space"), patch.object(w.local, "free_ports"):
            sealed = w.install(self.root, verification=ledger, **self.inputs)
        self.assertEqual(sealed["launch"]["verification"]["planSha256"], sha256(ledger.read_bytes()).hexdigest())
        self.assertEqual(w.pinned(sealed["launch"]["topology"]), self.root/"direct-predecessor-topology.json")

    def audit_fixture(self):
        root = self.root
        launch = w.prepare(root, **self.inputs)["launch"]
        point = dict(genesis=launch["genesis"], params=launch["consensusParamsId"], schedule=launch["consensusScheduleId"],
                     block=h(20), daa=5, blue=7)
        journals, sources = {}, []
        for i in range(1, 5):
            home = root/f"node-{i}"
            db, journal, archive = home/"db"/"consensus-001", home/"journal", home/"archive"
            db.mkdir(parents=True)
            journal.mkdir()
            archive.mkdir()
            put(db/"IDENTITY", str(i).encode())
            entry = put(journal/"scope", b"fixture")
            journals[str(i)] = [dict(path="scope", bytes=7, sha256=entry["sha256"])]
            sources.append(dict(consensusDb=str(db), journal=str(journal), archive=str(archive)))
        prior = put(root/"baseline.json", dict(checkpoint=point, verifiedPeers=4, journals=journals))
        inventory = put(root/"sources.json", dict(version=1, journalBaseline=prior["path"],
                        journalBaselineSha256=prior["sha256"], sources=sources))
        binary = b"MSKGC203"+bytes(512)
        pin = put(root/"p2.borsh", binary)
        row = dict(point=point["block"], daa=5, blue=7, palw=h(21), utxo=h(22), evm=h(0),
                   effectiveOrder=h(23), certifiedIndex=h(24), pendingLiabilities=h(25), retainedMaterial=h(26))
        checked = dict(self.inputs["native"], fourDbBootstrapInventory=[row.copy() for _ in range(4)],
                       isolatedGc2=dict(profileId=h(27), activationDaa=6, execAnnex=dict(activationDaa=10),
                                        bootstrapBlock=point["block"], bootstrapDaa=5, bootstrapBlue=7),
                       initialP2Candidate=dict(inputProfileId=h(27), profileId=h(27), matchesPinnedBootstrap=True,
                                               manifestHex=binary.hex(), activationAuthorized=False, sha256=pin["sha256"]))
        return launch, dict(sources=inventory, p2=pin, native=checked)

    def test_terms_only_in_inspection_and_never_without_work(self):
        launch, inputs = self.audit_fixture()
        terms = dict(version=2, genesis=launch["genesis"], activation_daa=6, exec_annex=dict(activation_daa=10),
                     bootstrap=dict(block=h(20), legacy_identity=launch["consensusIdentityId"],
                                    legacy_schedule=launch["consensusScheduleId"], daa_score=5, blue_score=7),
                     confirmation_depth=3, confirmation_work_le=[1]+[0]*63)
        path = self.root/"terms.json"
        argv = w.audit_argv(self.root, launch, sources=inputs["sources"], terms=put(path, terms))
        self.assertEqual(argv[1], "--print-paid-devnet-genesis")
        self.assertEqual(argv[6], "--initial-p2-terms")
        self.assertNotIn("--minimal-gc2-activation", argv)
        for change in (dict(confirmation_depth=0), dict(confirmation_work_le=[0]*64), dict(genesis=h(29))):
            with self.assertRaises(ValueError):
                w.audit_argv(self.root, launch, sources=inputs["sources"], terms=put(path, dict(terms, **change)))

    def test_prefix_only_replays_the_same_pinned_sink(self):
        launch, inputs = self.audit_fixture()
        path = self.root/'history.json'
        index = dict(genesis=launch['genesis'],sink=h(20),blocks=[dict(block=h(20))])
        pin = put(path,index)
        result = w.prefix(self.root,launch,port_base=34000,history=pin,**inputs)
        for spec in result['specs']:
            argv = spec['argv']
            start = argv.index('--prefix-history')
            self.assertEqual(argv[start+1:start+3],[str(path),pin['sha256']])
        for patch in (dict(genesis=h(4)),dict(sink=h(3)),dict(blocks=[]),dict(blocks=[dict(block=h(9))])):
            wrong = put(path,dict(index,**patch))
            for entry in (wrong,pin):
                with self.assertRaises(ValueError):
                    w.prefix(self.root,launch,port_base=34000,history=entry,**inputs)

    def test_prefix_clock_requires_w13_and_only_one_follow_receiver(self):
        launch, inputs = self.audit_fixture()
        history = put(self.root/'blocks.json',dict(genesis=launch['genesis'],sink=h(20),blocks=[dict(block=h(20))]))
        inputs['native']['tb1CarriageVersion']=5
        with self.assertRaisesRegex(ValueError,'W13 follow'):
            w.prefix(self.root,launch,port_base=34000,history=history,follow=True,**inputs)
        inputs['native']['tb1CarriageVersion']=6
        with self.assertRaisesRegex(ValueError,'W13 follow'):
            w.prefix(self.root,launch,port_base=34000,follow=True,**inputs)
        result=w.prefix(self.root,launch,port_base=34000,history=history,follow=True,**inputs)
        for i,(spec,node) in enumerate(zip(result['specs'],result['topology']['node'],strict=True)):
            self.assertEqual(spec['argv'][1:],node['argv'])
            self.assertEqual(spec['argv'].count('--prefix-follow'),int(i==0))
            self.assertNotIn('--unsaferpc',spec['argv'])

    def test_prefix_requires_second_native_audit_and_exclusive_empty_store(self):
        launch, inputs = self.audit_fixture()
        result = w.prefix(self.root, launch, port_base=34000, **inputs)
        self.assertEqual(result["prefixEndExclusive"], 10)
        for spec in result["specs"]:
            self.assertEqual(spec["argv"][1], "--stage-paid-p2-prefix")
            self.assertIn("--gc2-bootstrap-sources", spec["argv"])
            self.assertIn("--utxoindex", spec["argv"])
            self.assertIn("--appdir="+spec["cwd"]+"/p2-db", spec["argv"])
            self.assertFalse(any(a.startswith(("--unsaferpc", "--palw-", "--minimal-")) for a in spec["argv"]))
        for mutate in (lambda n: n["initialP2Candidate"].update(matchesPinnedBootstrap=False),
                       lambda n: n["initialP2Candidate"].update(inputProfileId=h(45)),
                       lambda n: n["fourDbBootstrapInventory"][2].update(palw=h(90))):
            altered = deepcopy(inputs)
            mutate(altered["native"])
            with self.assertRaises(ValueError):
                w.prefix(self.root, launch, port_base=34000, **altered)
        (self.root/"node-2"/"p2-db").mkdir()
        with self.assertRaises(ValueError):
            w.prefix(self.root, launch, port_base=34000, **inputs)

    def test_no_audit_of_copies_or_empty_journals(self):
        launch, inputs = self.audit_fixture()
        db = self.root/"node-2"/"db"/"consensus-001"/"IDENTITY"
        put(db, b"1")
        with self.assertRaises(ValueError):
            w.prefix(self.root, launch, port_base=34000, **inputs)
        put(db, b"2")
        (self.root/"node-3"/"journal"/"scope").unlink()
        with self.assertRaises(ValueError):
            w.prefix(self.root, launch, port_base=34000, **inputs)

    def minimal_fixture(self):
        launch, inputs = self.audit_fixture()
        native = inputs["native"]
        anchor = dict(block=h(29), palw_state=h(30), daa_score=9, blue_score=11)
        parents = [dict(peer=str(i), stopped=True, genesis=launch["genesis"], anchor=anchor,
                        params=native["consensusParamsId"], schedule=native["consensusScheduleId"]) for i in range(4)]
        minimal = dict(adoption_anchor=anchor, base_profile_id=h(27), activation_daa=10, genesis=launch["genesis"],
                       prior_params_id=native["consensusParamsId"], prior_schedule_id=native["consensusScheduleId"],
                       prior_identity_id=native["consensusIdentityId"])
        policy = put(self.root/"minimal.json", dict(release=dict(minimal=minimal, tx={"fixture": 1}), market={"fixture": 1}))
        return launch, inputs, policy, parents

    def test_minimal_requires_matching_real_prefix_parent_after_shutdown(self):
        launch, inputs, policy, parents = self.minimal_fixture()
        anchor = parents[0]["anchor"]
        argv = w.minimal_inspection(self.root, launch, policy=policy, parents=parents, **inputs)
        self.assertIn("--minimal-gc2-activation", argv)
        self.assertNotIn("--paid-devnet-node", argv)
        for change in (dict(stopped=False), dict(peer="0"), dict(anchor=dict(anchor, block=h(33)))):
            with self.assertRaises(ValueError):
                w.minimal_inspection(self.root, launch, policy=policy, parents=[*parents[:3], dict(parents[3], **change)], **inputs)

    def test_paid_profile_requires_one_native_installation_in_predecessor_order(self):
        launch, inputs, policy, parents = self.minimal_fixture()
        native = inputs["native"]
        rules = dict(prior_params="4"*64, prior_schedule="5"*64, genesis=launch["genesis"], activation_daa=18,
                     receipt_calendar=True, candidate_intent=True, bounded_role_controls=True, protected_key_intake=True,
                     shared_job_capacity=True, restart={"fixture": 1}, edge_commitments=[h(40), h(41), h(42)])
        generation = put(self.root/"generation.json", rules)
        minimal = dict(inputSha256=policy["sha256"], inputPath=policy["path"], genesis=launch["genesis"],
                       publicDeployment=False, baseProfileId=h(27), activationDaa=10, adoptionAnchor=parents[0]["anchor"],
                       priorParamsId=native["consensusParamsId"], priorScheduleId=native["consensusScheduleId"],
                       priorIdentityId=native["consensusIdentityId"], marketTrial=dict(paramsId="4"*64, scheduleId="5"*64))
        service = dict(native["tb1DirectService"], assignment=h(44), rolePolicy=h(45), generationDescriptor="12"*64)
        metadata = dict(rules=rules, id=h(43), inputSha256=generation["sha256"])
        installed = dict(native, consensusParamsId="6"*64, consensusScheduleId="7"*64, minimalGc2Activation=minimal,
                         tb1Generation=metadata, tb1DirectService=service)
        del installed["initialP2Candidate"]
        inputs.update(parents=parents, policy=policy, generation=generation)
        result = w.paid_profile(self.root, launch, installed=installed, **inputs)
        self.assertEqual(result["flags"][::3], ["--gc2-isolated-profile", "--gc2-bootstrap-sources",
                                                "--minimal-gc2-activation", "--tb1-generation-rules"])
        self.assertEqual(result["launch"]["consensusParamsId"], "6"*64)
        for key, pin in result["topology"].items():
            self.assertEqual(result["launch"][key], pin)
        for change in (dict(tb1Generation=dict(metadata, firstExecV4Daa=120)),
                       dict(minimalGc2Activation=dict(minimal, publicDeployment=True)),
                       dict(tb1DirectService=dict(service, generationDescriptor=h(9))),
                       dict(consensusIdentityId="8"*64), dict(commonRoleReleaseV2={})):
            with self.assertRaises(ValueError):
                w.paid_profile(self.root, launch, installed=dict(installed, **change), **inputs)

    def test_new_direct_readback_requires_the_signed_depth_and_award_profile(self):
        root = self.home/"new"
        root.mkdir(mode=0o700)
        terms = self.home/"v2.json"
        put(terms,dict(plan(),registrationVersion=2))
        with patch.object(base, "check_genesis_openssl", return_value="fixture"), patch.object(base, "_derive_public_key", public):
            base.prepare_direct(root, terms)
        wire = (root/direct.MANIFEST).read_bytes()
        native = dict(self.inputs["native"], **json.loads((root/direct.SUMMARY).read_bytes()))
        native.update(directRegistration=direct.AUTH_DEPTH, deferredAwardProfile=True, shortCourtProfile=False,
                      v5Registration=dict(fromDaa=16,postFinalPolicy=dict(deferred_award={"version": 1})))
        self.assertEqual(w.readback(native,wire)["registrationVersion"], 2)
        for delta in (dict(directRegistration=dict(direct.AUTH_DEPTH,selectedEdges=2)),
                      dict(v5Registration=dict(fromDaa=16,postFinalPolicy=dict(deferred_award=None))),
                      dict(deferredAwardProfile=False), dict(shortCourtProfile=True)):
            with self.assertRaises(ValueError):
                w.readback(dict(native,**delta),wire)

    def test_paid_nodes_keep_all_original_listeners_and_only_reopen_the_p2_stores(self):
        predecessor = w.prepare(self.root, **self.inputs)
        before = deepcopy(predecessor)
        for i in range(1,9):
            for name in ("db","p2-db"):
                (self.root/f"node-{i}"/name).mkdir()
        paid = dict(profile=predecessor["topology"]["profile"],flags=["--marker","path","pin"],topology={})
        topology = w.paid_nodes(self.root,predecessor,paid,2)
        self.assertEqual(before,predecessor)
        for i,node in enumerate(topology["node"]):
            self.assertEqual(node["ports"],before["topology"]["node"][i]["ports"])
            self.assertEqual(node["argv"][5:8],paid["flags"])
            self.assertEqual("--palw-produce" in node["argv"], i==2)
            self.assertEqual([a for a in node["argv"] if a.startswith("--appdir=")],
                             [f"--appdir={self.root}/node-{i+1}/p2-db"])
        with self.assertRaises(ValueError):
            w.paid_nodes(self.root,predecessor,paid,8)
        store = self.root/"node-4"/"p2-db"
        store.rmdir()
        store.symlink_to(store.parent/"db")
        with self.assertRaises(ValueError):
            w.paid_nodes(self.root,predecessor,paid,2)

    def test_paid_exec_identities_use_eight_genesis_owners_and_one_reserved_source(self):
        from paid_autonomous_four import source_fee_pin
        predecessor = w.prepare(self.root, **self.inputs)
        native = self.inputs["native"]
        topo = predecessor["topology"]
        topo["node"][2]["argv"].append("--palw-produce")
        wire = (self.root/direct.MANIFEST).read_bytes()
        addr = w.local.dev_address(wire[13236+5184*2:13236+5184*2+2592])
        point = dict(transactionId=h(119),index=3)
        fee = dict(address=addr,outpoint=point,utxoEntry=dict(amount=5_000_000))
        allocation = dict(otherReservationsSompi=dict(allocationsIncludingSplit=6_000_000,splitFees=1_000_000),
                          protected=[point],lanes=[])
        with patch.object(base,"check_genesis_openssl",return_value="fixture"),patch.object(base,"_derive_public_key",public):
            for entry,models in [(dict(fee,address="another"),{}),(fee,dict(one=dict(inputs=[point]))),
                                 (dict(fee,utxoEntry=dict(amount=5_000_001)),{})]:
                with self.assertRaises(ValueError):
                    w.production(self.root,topo,native,2,entry,h(82),allocation,models)
            w.production(self.root,topo,native,2,fee,h(82),allocation,{})
        for i,node in enumerate(topo["node"]):
            args = node["argv"]
            self.assertEqual(args.count("--paid-exec-realtime"),1)
            self.assertIn(f"--palw-producer-bond={native['premineTxid']}:{i}",args)
            self.assertIn(f"--palw-producer-key={self.root}/node-{i+1}/keys/bond-{i}-owner.seed",args)
            self.assertEqual(any(a.startswith("--palw-fee-outpoint=") for a in args),i==2)
        self.assertEqual(source_fee_pin(topo,topo["node"][2]["argv"]),(h(82),fee))
