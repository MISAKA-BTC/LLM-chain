#!/usr/bin/env python3
"""Synthetic public fixtures only. No RPC, real clock, node, authority, or key operations."""
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import controller_preparation_v1 as prep
import pace_minimal_resident_v1 as pace
import resident_permit_v1 as route
import runtime_clock_ack_v1 as ack

HERE=Path(__file__).resolve().parent
H=lambda c:c*128
PUB={"profile":H("b"),"configurationId":H("c")}
def envelope(**changes):
    value={"version":2,"genesis":H("a"),"profile":H("b"),"payerPolicy":H("c"),
           "groupId":H("d"),"selectedParent":H("e"),"deadlineExclusive":20,
           "stage":{"kind":"original","offer":H("f")},"transactions":[{"synthetic":True}]}
    value.update(changes);return value
def decide(value,daa=10):return route.resident_decision(value,PUB,H("a"),H("e"),daa)
def templates(blue=11,daa=6):
    return [{"header":{"blueScore":blue,"daaScore":daa},"transactions":[{"subnetworkId":pace.COINBASE}]} for _ in range(4)]

def ack_fixture(directory,old_prefix=b""):
    launch=directory/"synthetic-launch.json";launch.write_text("{}")
    line=b"[test-clock] isolated simulated wall clock starts at 2000;\n"
    rows=[]
    for seat in range(1,5):
        path=directory/("node-"+str(seat)+".log");path.write_bytes(old_prefix+line);stat=path.stat()
        rows.append({"seat":seat,"pid":100+seat,"logPath":str(path),"device":stat.st_dev,"inode":stat.st_ino,
            "startOffset":len(old_prefix),"processStart":"Thu Dec 10 09:00:00 2026",
            "nativeStartupFence":{"offsetEnd":len(old_prefix+line),"lineSha256":hashlib.sha256(line).hexdigest(),"kind":"clock-start"}})
    return {"launchReceipt":prep.reference(launch),"nodes":rows}

def retained_clock_parser():
    path=prep.ROOT/"t12-candidate-88501446/clock_acknowledgements.py"
    assert prep.sha(path)==prep.DEPENDENCIES[str(path)]
    spec=importlib.util.spec_from_file_location("synthetic_test_retained_clock_parser",path)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module

class PublicEnvelope(unittest.TestCase):
    def test_absent_stale_expired_use_ordinary_edge(self):
        for value in (None,envelope(selectedParent=H("f")),envelope(deadlineExclusive=10)):
            self.assertEqual(decide(value)["permit"],{"sink":H("e"),"daa":10})
    def test_current_requests_native_local_packet_without_claiming_acceptance(self):
        result=decide(envelope())
        self.assertIs(result["permit"]["requireLocalPaidPacket"],True)
        self.assertIs(result["nativeAcceptanceInferred"],False)
    def test_current_same_parent_publication_promotes_an_ordinary_route(self):
        self.assertNotIn("requireLocalPaidPacket",decide(None)["permit"])
        self.assertIs(decide(envelope())["permit"]["requireLocalPaidPacket"],True)
        self.assertIs(decide(envelope(stage={"kind":"native_semantics_remain_authoritative"}))["permit"]["requireLocalPaidPacket"],True)
    def test_bound_genesis_profile_and_payer_cannot_change(self):
        for name in ("genesis","profile","payerPolicy"):
            with self.subTest(name=name),self.assertRaises(RuntimeError):decide(envelope(**{name:H("9")}))
    def test_unknown_duplicate_or_invalid_finite_envelopes_fail_closed(self):
        bad=[envelope(version=2.0),envelope(deadlineExclusive=True),
             envelope(deadlineExclusive=(1<<64)-1),envelope(deadlineExclusive=0),
             envelope(selectedParent="0"*128),envelope(transactions=[]),
             envelope(stage="original"),envelope(extra=True)]
        missing=envelope();missing.pop("payerPolicy");bad.append(missing)
        for value in bad:
            with self.subTest(value=value),self.assertRaises(RuntimeError):decide(value)
    def test_native_template_deadline_and_virtual_permit_are_distinct(self):
        inputs={"publisher":{"packetPath":"/synthetic/public.json",**PUB},"metadataAfter":{"genesis":H("a")}}
        with patch.object(pace,"read_public_packet",return_value=(envelope(deadlineExclusive=12),None)):
            value=pace.route([],inputs,"resident",H("e"),9,12)
        self.assertEqual(value["permit"],{"sink":H("e"),"daa":9})
        self.assertEqual(value["nativeTemplateDaa"],12)
    def test_public_reader_rejects_duplicate_json_and_symbolic_path(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            p=Path(td)/"public.json";p.write_text('{"version":2,"version":1}')
            with self.assertRaises(RuntimeError):route.read_public_packet(p)
            p.unlink();target=Path(td)/"target.json";target.write_text("{}");p.symlink_to(target)
            with self.assertRaises(OSError):route.read_public_packet(p)
    def test_missing_public_packet_does_not_create_any_file(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            p=Path(td)/"absent.json"
            self.assertEqual(route.read_public_packet(p),(None,None));self.assertFalse(p.exists())

class InitialSetup(unittest.TestCase):
    def test_only_current_local_packet_conflicts(self):
        self.assertFalse(route.bootstrap_packet_conflict(None,H("e"),10))
        self.assertFalse(route.bootstrap_packet_conflict(envelope(selectedParent=H("f")),H("e"),10))
        self.assertFalse(route.bootstrap_packet_conflict(envelope(deadlineExclusive=10),H("e"),10))
        self.assertTrue(route.bootstrap_packet_conflict(envelope(),H("e"),10))
    def test_known_legacy_parent_fields_remain_read_only_conflicts(self):
        paid={"pinned_block":H("e"),"source_parent":H("f")}
        self.assertTrue(route.bootstrap_packet_conflict(paid,H("e"),10))
        paid["pinned_block"]=H("d");self.assertFalse(route.bootstrap_packet_conflict(paid,H("e"),10))
        self.assertTrue(route.bootstrap_packet_conflict({"templateParent":H("e"),"selectedParent":H("f")},H("e"),10))
        self.assertFalse(route.bootstrap_packet_conflict({"templateParent":H("e"),"deadlineExclusive":10},H("e"),10))
    def test_unknown_or_ambiguous_local_packet_is_not_discarded(self):
        bad=[{},{"pinned_block":H("e"),"source_parent":H("f"),"selectedParent":H("e")},
             {"templateParent":"","selectedParent":H("e")},envelope(version=2.0)]
        for value in bad:
            with self.subTest(value=value),self.assertRaises(RuntimeError):
                route.bootstrap_packet_conflict(value,H("e"),10)
    def test_bootstrap_rejects_current_pool_without_inspecting_all_claims(self):
        peer=SimpleNamespace(call=lambda *_:{"mempoolEntries":[{"syntheticOrdinaryLease":True}]})
        with self.assertRaises(RuntimeError):
            pace.route([peer]*4,{"localPacketPaths":[]},"activation",H("e"),9,10)
    def test_lease_setup_does_not_require_pool_or_old_obligations_zero(self):
        def no_unnecessary_state_query(*_):raise AssertionError("ordinary setup must not impose empty state")
        peer=SimpleNamespace(call=no_unnecessary_state_query)
        result=pace.route([peer]*4,{"localPacketPaths":[]},"lease-setup",H("e"),9,10)
        self.assertEqual(result["permit"],{"sink":H("e"),"daa":9})
        self.assertNotIn("requireLocalPaidPacket",result["permit"])
    def test_setup_still_holds_a_current_local_publication(self):
        with patch.object(pace,"read_public_packet",return_value=(envelope(),None)):
            with self.assertRaises(RuntimeError):
                pace.route([],{"localPacketPaths":["/synthetic/public.json"]},"lease-setup",H("e"),9,10)
    def test_adoption_body_must_remain_empty(self):
        pace.empty_body(templates()[0])
        with self.assertRaises(RuntimeError):
            pace.empty_body({"transactions":[{"subnetworkId":pace.COINBASE},{"subnetworkId":"other"}]})

class NativeBounds(unittest.TestCase):
    def test_next_native_child_and_exclusive_bounds(self):
        limit={"beforeBlue":20,"beforeDaa":10};head={"blue":10,"daa":5}
        self.assertEqual(pace.native_bound(limit,head,templates()),[{"blue":11,"daa":6}]*4)
        bad=[templates(12,6),templates(11,4),templates(11,10),templates()[:3]]
        mixed=templates();mixed[-1]["header"]["daaScore"]=7;bad.append(mixed)
        for value in bad:
            with self.subTest(value=value),self.assertRaises(RuntimeError):pace.native_bound(limit,head,value)
        with self.assertRaises(RuntimeError):pace.native_bound({"beforeBlue":11,"beforeDaa":10},head,templates())
    def test_retained_clock_step_slot_and_wall_ceiling(self):
        self.assertEqual(pace.clock_target(1000,100000,1000,500000),121000)
        self.assertEqual(pace.clock_target(1000,100000,1000,1100),1101)
        self.assertEqual(pace.clock_target(1000,1001,1000,500000),1100)
        with self.assertRaises(RuntimeError):pace.clock_target(1000,1001,999,1000)
    def test_topology_keeps_same_four_and_single_existing_producer(self):
        topo={"node":[{"seat":i,"ports":{"json":38119+i},
                       "argv":["--palw-heartbeat-miner-address=synthetic"] if i==1 else []} for i in range(1,5)]}
        self.assertEqual(prep.topology_address(topo),"synthetic")
        for kind in ("extra-miner","wrong-port","missing-seat"):
            t=copy.deepcopy(topo)
            if kind=="extra-miner":t["node"][1]["argv"]=["--palw-heartbeat-miner-address=other"]
            if kind=="wrong-port":t["node"][1]["ports"]["json"]=1
            if kind=="missing-seat":t["node"].pop()
            with self.subTest(kind=kind),self.assertRaises(RuntimeError):prep.topology_address(t)

class PermitOwnership(unittest.TestCase):
    def test_foreign_initial_or_changed_permit_is_preserved(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            d=Path(td);p=d/"permit.json";p.write_bytes(b"foreign")
            with self.assertRaises(RuntimeError):pace.OwnedPermit(p,d)
            self.assertEqual(p.read_bytes(),b"foreign");p.unlink()
            owner=pace.OwnedPermit(p,d);owner.put({"sink":H("e"),"daa":10});p.write_bytes(b"foreign")
            with self.assertRaises(RuntimeError):owner.park("synthetic")
            self.assertEqual(p.read_bytes(),b"foreign")
    def test_own_ordinary_promotes_and_finally_parks_only_owned_bytes(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            d=Path(td);p=d/"permit.json";owner=pace.OwnedPermit(p,d)
            owner.put({"sink":H("e"),"daa":10})
            owner.put({"sink":H("e"),"daa":10,"requireLocalPaidPacket":True})
            self.assertTrue(json.loads(p.read_bytes())["requireLocalPaidPacket"])
            ref=owner.park("synthetic");self.assertFalse(p.exists())
            self.assertTrue(json.loads(Path(ref["path"]).read_bytes())["requireLocalPaidPacket"])
    def test_interruption_after_atomic_install_still_has_owned_cleanup(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            d=Path(td);p=d/"permit.json";owner=pace.OwnedPermit(p,d);original=pace.atomic
            def interrupted_after_install(path,raw):original(path,raw);raise RuntimeError("synthetic interruption")
            with patch.object(pace,"atomic",side_effect=interrupted_after_install):
                with self.assertRaises(RuntimeError):owner.put({"sink":H("e"),"daa":10})
            self.assertTrue(p.exists());owner.park("synthetic");self.assertFalse(p.exists())
    def test_foreign_temporary_file_is_not_deleted(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            d=Path(td);p=d/"permit.json";tmp=d/("."+p.name+"."+str(os.getpid())+".tmp")
            tmp.write_bytes(b"foreign")
            with self.assertRaises(FileExistsError):pace.atomic(p,b"synthetic")
            self.assertEqual(tmp.read_bytes(),b"foreign");self.assertFalse(p.exists())

class AuthenticatedInputs(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(dir=HERE);self.addCleanup(self.temp.cleanup)
        d=Path(self.temp.name);clock=d/"variable-clock";clock.mkdir();origin=clock/"origin.json";origin.write_text("1000")
        binary=d/"synthetic-node";binary.write_text("not an executable")
        topology=d/"topology.json"
        topology.write_text(json.dumps({"node":[{"seat":i,"ports":{"json":38119+i},
            "argv":["--palw-heartbeat-miner-address=synthetic"] if i==1 else []} for i in range(1,5)]}))
        self.patch=patch.object(prep,"CLOCK_ROOT",clock);self.patch.start();self.addCleanup(self.patch.stop)
        self.inputs={"initialParent":{"block":H("e"),"blue":10,"daa":5},
            "metadataAfter":{"genesis":H("a"),"params":"b"*64,"schedule":"c"*64},
            "nodeBinary":prep.reference(binary),"topology":prep.reference(topology),
            "clockLineage":{"origin":prep.reference(origin),"runRoot":str(clock)},
            "nativeValidationLock":str(prep.NATIVE_LOCK),"fleetLock":str(prep.FLEET_LOCK),
            "beforeBlue":20,"beforeDaa":50,"maxWallSeconds":30,"allowedChildren":2,
            "allowLocalPaidPacket":False,"localPacketPaths":[]}
        receipt=d/"synthetic-public-receipt.json";receipt.write_text("{}");self.receipt=prep.reference(receipt)
        self.inputs["clockAcknowledgements"]=ack_fixture(d)
    def test_adoption_input_cannot_grant_publication_or_extra_edges(self):
        prep.validate_inputs(self.inputs,"activation")
        for field,value in (("allowLocalPaidPacket",True),("allowedChildren",3),
                            ("beforeBlue",12),("maxWallSeconds",0)):
            v=copy.deepcopy(self.inputs);v[field]=value
            with self.subTest(field=field),self.assertRaises(RuntimeError):prep.validate_inputs(v,"activation")
    def test_origin_lineage_or_unbounded_native_scope_is_rejected(self):
        for mutate in (lambda v:v["clockLineage"].update(runRoot="/synthetic/other"),
                       lambda v:v.update(allowedChildren=0),
                       lambda v:v.update(beforeDaa=(1<<64)-1)):
            v=copy.deepcopy(self.inputs);mutate(v)
            with self.assertRaises(RuntimeError):prep.validate_inputs(v,"lease-setup")
    def test_initial_context_cannot_be_promoted_to_ready(self):
        initial={"schema":"same-four-minimal-runtime-context-v1","readyForResidentMining":False,"workerRuntime":None}
        reader=SimpleNamespace(load_context=lambda _:initial)
        with patch.object(prep,"reader",return_value=reader):
            self.assertIsNone(prep.load_input({},{},"resident")[1])
            initial["readyForResidentMining"]=True
            with self.assertRaises(RuntimeError):prep.load_input({},{},"resident")
    def test_verified_ordinary_setup_does_not_impersonate_full_ready(self):
        value={"schema":"same-four-minimal-lease-setup-controller-inputs-v1",
               "readyForResidentMining":False,"workerRuntime":None,"setupOnly":True,
               "setupRuntime":self.receipt,"controllerInputs":self.inputs}
        reader=SimpleNamespace(load_lease_setup_controller=lambda _:value,verify_controller_runtime=lambda _:None)
        with patch.object(prep,"reader",return_value=reader):
            self.assertEqual(prep.load_input({},{},"lease-setup")[1],self.inputs)
            value["readyForResidentMining"]=True
            with self.assertRaises(RuntimeError):prep.load_input({},{},"lease-setup")
    def test_resident_publication_requires_exact_installation_binding(self):
        value={"schema":"same-four-minimal-resident-controller-inputs-v1","readyForResidentMining":True,
               "workerRuntime":self.receipt,"controllerInputs":{"publisher":{"installationReceipt":{"path":"other","sha256":"f"*64}}}}
        with patch.object(prep,"reader",return_value=SimpleNamespace(load_resident_controller=lambda _:value)):
            with self.assertRaises(RuntimeError):prep.load_input({},{},"resident")

    def canonical_input(self):
        value=copy.deepcopy(self.inputs);d=Path(self.temp.name)
        packet=d/"synthetic-canonical.json"
        packet.write_text(json.dumps({"genesis":H("a"),"pinned_block":H("e"),"source_parent":H("f"),
            "model_admission":{"synthetic":True},"transactions":[{"synthetic":i} for i in range(3)]}))
        value.update(allowLocalPaidPacket=True,localPacketPaths=[str(packet)])
        value["canonicalPacket"]={"packet":prep.reference(packet),"nativeInspection":self.receipt,"miningParent":H("e")}
        return value
    def test_canonical_setup_is_exact_initial_packet_then_ordinary(self):
        inputs=self.canonical_input();prep.validate_inputs(inputs,"canonical-setup")
        first=pace.route([],inputs,"canonical-setup",H("e"),9,10)
        self.assertIs(first["permit"]["requireLocalPaidPacket"],True)
        self.assertIs(first["nativeCanonicalAdmissionInferred"],False)
        later=pace.route([],inputs,"canonical-setup",H("f"),11,12)
        self.assertEqual(later["permit"],{"sink":H("f"),"daa":11})
        self.assertTrue(Path(inputs["canonicalPacket"]["packet"]["path"]).exists())
    def test_canonical_setup_cannot_follow_a_changed_packet_or_general_publisher(self):
        inputs=self.canonical_input()
        bad=copy.deepcopy(inputs);bad["publisher"]={"unknown":True}
        with self.assertRaises(RuntimeError):prep.validate_inputs(bad,"canonical-setup")
        p=Path(inputs["canonicalPacket"]["packet"]["path"]);p.write_text(json.dumps(envelope()))
        with self.assertRaises(RuntimeError):pace.route([],inputs,"canonical-setup",H("e"),9,10)
        with self.assertRaises(RuntimeError):prep.validate_inputs(inputs,"canonical-setup")
    def test_canonical_setup_requires_its_typed_authenticated_reader_and_runtime_hook(self):
        inputs=self.canonical_input()
        value={"schema":"same-four-minimal-canonical-setup-controller-inputs-v1","setupOnly":True,
            "readyForResidentMining":False,"workerRuntime":None,"setupRuntime":self.receipt,"controllerInputs":inputs}
        reader=SimpleNamespace(load_canonical_setup_controller=lambda _:value,verify_controller_runtime=lambda _:None)
        with patch.object(prep,"reader",return_value=reader):
            self.assertEqual(prep.load_input({},{},"canonical-setup")[1],inputs)
            del reader.verify_controller_runtime
            with self.assertRaises(RuntimeError):prep.load_input({},{},"canonical-setup")

class CurrentProcessClockAcknowledgements(unittest.TestCase):
    def test_old_process_prefix_is_not_a_current_ack(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            projection=ack_fixture(Path(td),b"[test-clock] isolated simulated wall clock starts at 1000;\n")
            with patch.object(ack,"current_processes",return_value=[{"syntheticCurrent":True}]*4):
                guard=ack.BoundClockAcknowledgements(retained_clock_parser(),projection)
                self.assertFalse(guard.at(1000));self.assertTrue(guard.at(2000))
                self.assertIs(guard.last_evidence["allFourAcknowledged"],True)
                for row in projection["nodes"]:
                    with Path(row["logPath"]).open("ab") as f:f.write(b"[private-historical-clock] requested_ms=3000 observed_ms=3001\n")
                self.assertTrue(guard.at(3000))
    def test_log_rotation_or_truncation_does_not_reuse_the_previous_ack(self):
        for failure in ("rotation","truncation"):
            with self.subTest(failure=failure),tempfile.TemporaryDirectory(dir=HERE) as td:
                projection=ack_fixture(Path(td))
                with patch.object(ack,"current_processes",return_value=[]):
                    guard=ack.BoundClockAcknowledgements(retained_clock_parser(),projection);self.assertTrue(guard.at(2000))
                    p=Path(projection["nodes"][0]["logPath"])
                    if failure=="rotation":
                        replacement=p.with_suffix(".new");replacement.write_bytes(p.read_bytes());replacement.replace(p)
                    else:p.write_bytes(b"")
                    with self.assertRaises(RuntimeError):guard.at(2000)
    def test_startup_fence_requires_the_exact_current_complete_native_line(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            projection=ack_fixture(Path(td));projection["nodes"][0]["nativeStartupFence"]["lineSha256"]="0"*64
            with patch.object(ack,"current_processes",return_value=[]):
                with self.assertRaises(RuntimeError):ack.BoundClockAcknowledgements(retained_clock_parser(),projection)
    def test_pid_restart_or_missing_pid_cannot_ack(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            rows=ack_fixture(Path(td))["nodes"]
            good="\n".join(str(r["pid"])+" "+r["processStart"] for r in rows)
            with patch.object(ack.subprocess,"run",return_value=SimpleNamespace(returncode=0,stdout=good)):
                self.assertEqual(len(ack.current_processes(rows)),4)
            for bad in (good.replace("09:00:00","09:00:01"),"\n".join(good.splitlines()[:3])):
                with patch.object(ack.subprocess,"run",return_value=SimpleNamespace(returncode=0,stdout=bad)):
                    with self.assertRaises(RuntimeError):ack.current_processes(rows)
    def test_runtime_hook_must_return_the_exact_actual_launch_ack_projection(self):
        with tempfile.TemporaryDirectory(dir=HERE) as td:
            projection=ack_fixture(Path(td));ref=projection["launchReceipt"]
            proof={"schema":"same-four-minimal-running-runtime-verification-v1","status":"PASS",
                   "nodeOperations":0,"clockAcknowledgements":copy.deepcopy(projection),
                   "runtimeOperation":ref,"launchReceipt":ref,"processProof":ref}
            reader=SimpleNamespace(verify_activation_runtime=lambda _:proof)
            self.assertEqual(pace.verify_runtime({"mode":"activation","input":{}},reader,
                {"clockAcknowledgements":projection}),proof)
            proof["clockAcknowledgements"]["nodes"][0]["pid"]+=1000
            with self.assertRaises(RuntimeError):
                pace.verify_runtime({"mode":"activation","input":{}},reader,{"clockAcknowledgements":projection})

if __name__=="__main__":unittest.main(verbosity=2)
