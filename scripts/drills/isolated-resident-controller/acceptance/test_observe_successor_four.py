#!/usr/bin/env python3
"""Synthetic predicate tests only. These fixtures are not native acceptance evidence."""
import copy
import importlib.util
import hashlib
from pathlib import Path
import tempfile
import types
import unittest
from unittest import mock

P = Path(__file__).with_name("observe_successor_four.py")
spec = importlib.util.spec_from_file_location("observer_under_test", P)
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)

def h(n):
    return format(n, "0128x")

def w(n):
    return n.to_bytes(64, "little").hex()

MESSAGE = b"synthetic-native-codec-message"
PACKET = MESSAGE + b"synthetic-native-verified-signatures"

def point(n, blue):
    return dict(block=h(n), daa=str(blue), blue=str(blue))

def role(epoch):
    k = epoch * 100
    return dict(epoch=str(epoch), assignment=h(k+1), authority=h(k+2), activatedAt=h(k+3),
                keyAcceptanceBlocks=[h(k+i) for i in range(4,8)],
                operationalKeyIds=[h(k+i) for i in range(8,12)],
                operationalKeyCommitments=[h(k+i) for i in range(88,92)], capacityPolicy=h(12))

def lease(epoch):
    k = epoch * 100
    r = role(epoch)
    return dict(id=h(k+20), profile=h(13), sourceAnchor=h(k+21),
                roleAssignment=r["assignment"], roleEpoch=str(epoch),
                firstSequence=str(epoch*10), endSequenceExclusive=str(epoch*10+10),
                acceptedBlock=h(k+22), acceptedDaa=str(epoch*10+2), acceptedClockMs="100",
                coverageUntilMs="100000000", operationalKeys=r["operationalKeyCommitments"],
                fundingIntent=h(k+23), capacityReservation=h(k+24), maxJobsPerCycle="1",
                originMs="0", cycleMs="600000", releasedSeats=[False]*4, closed=False)

def claim(epoch):
    k = epoch * 100
    cid = h(k+30)
    offer = dict(id=h(k+31), version=2, lease=lease(epoch)["id"], sequence=str(epoch*10),
                 profile=h(13), sourceAnchor=h(k+32), job=h(k+33), model=h(14), **{"class":h(15)},
                 ownerKeyId=h(16), minimalReview=True, accepted=point(k+34,epoch*20+1),
                 acceptedClockMs="500", rewardReservation=h(k+35), reservedRewardSompi="100",
                 signingMessageBytes=str(len(MESSAGE)), signingMessageSha256=hashlib.sha256(MESSAGE).hexdigest(),
                 feePayer=h(17), originalFeePaid=h(k+36), originalFeeReleased=False,
                 phase=dict(kind="exec-bound", close=h(k+37), slot="0", reservation=h(k+38)))
    original = dict(block=h(k+39), accepted=point(k+90,epoch*20+10), admission=h(k+40),
                    executionAnchor=h(k+37), execSlot="0", reservation=h(k+38), work=h(k+41),
                    model=h(14), registration=h(k+42), minerOperator=h(k+43),
                    executionContract=h(18), fourRoots=[h(k+i) for i in range(44,48)],
                    resultCommitment=h(k+48), ccu="100", jobMaximumCcu="100")
    reviews = []
    for i, name in enumerate(("G14","GateC")):
        q = k+50+i*10
        random = dict(role=name, candidateSet=h(k+49), round=h(q), certificate=h(q+1),
                      commitment=h(q+2), accepted=point(q+3,epoch*20+3))
        allocation = dict(id=h(q+4), accepted=point(q+5,epoch*20+4), candidateSet=h(k+49),
                          position=0, selectedCandidate=h(q+6), randomness=copy.deepcopy(random),
                          originalDeadlineMs="90000000", originalDeadlineDaa="9000")
        reviewer = dict(candidate=h(q+7), panel=h(q+6), operator=h(q+8),
                        controlGroup=h(q+9), signingKeyId=h(q+10))
        reviews.append(dict(role=name, randomness=random, allocation=allocation,
                            selectedReviewer=reviewer, acceptedReplayRowPresent=True))
    dual = dict(id=h(k+72), accepted=point(k+73,epoch*20+5),
                allocations=[r["allocation"]["id"] for r in reviews],
                approvalIds=[h(k+74),h(k+75)], operators=[original["minerOperator"]]+[r["selectedReviewer"]["operator"] for r in reviews],
                work=original["work"], ccu="100")
    window = dict(id=h(k+76), claim=cid, originalBlock=original["block"], approval=dual["id"],
                  supply=h(k+77), opened=point(k+78,epoch*20+6), openedMs="1000",
                  closedMs="21601000", clockPolicy=h(19))
    cert = dict(original=cid, originalBlock=original["block"], acceptedBlock=h(k+87),
                attempt=h(k+79), selection=h(k+80), certificate=h(k+81),
                executionAnchor=original["executionAnchor"], weightLittleEndianHex=w(13 if epoch==2 else 7))
    final = dict(id=h(k+82), claim=cid, block=h(k+83), subject=h(k+84),
                 work=original["work"], acceptedMs="1500")
    return dict(claim=cid, offer=offer, lease=lease(epoch), original=original,
                ownerWorkAdmissionPending=False, candidateSet=dict(id=h(k+49), frozenAt=point(k+85,epoch*20+3),
                policy=h(20), count=2), reviews=reviews, dualApproval=dual, publicWindow=window,
                courtTerminal=dict(version=2,claim=cid,profile=h(13),block=h(k+86),
                                   closedMs=21601000,kind="ClosedVerified"),
                payloadPins={name:False for name in m.PINS}, nativeFinal=final,
                ownCertification=cert, retainedSourceConfirmation=None, actualIssuance=None,
                feeFinalization=dict(id=h(k+92),offer=offer["id"],lease=offer["lease"],
                    point=point(k+88,epoch*20+18),cutoffDaa="99",paidServiceSompi="1",paymentRoot=h(k+93)))

def fixture():
    origin, successor = claim(1), claim(2)
    cert = successor["ownCertification"]
    original_work = origin["original"]["work"]
    final = origin["nativeFinal"]
    origin["actualIssuance"] = dict(block=h(901),source=h(902),work=original_work,reservation=h(138),quote={"issued_sompi":"1"})
    origin["retainedSourceConfirmation"] = dict(version=1,profile=h(903),claim=origin["claim"],
        finalId=final["id"],finalBlock=final["block"],finalSubject=final["subject"],ownWork=original_work,
        ownCertificate=origin["ownCertification"]["certificate"],selectedParent=h(902),parentRoot=h(904),
        issuanceDaa="99",totalWorkLittleEndianHex=w(13),depth=1,count=1,
        confirmations=[dict(cert,work=successor["original"]["work"],acceptedDaa="90")],
        complete=True,monetaryConsumptionChecked=True)
    cycle = dict(lease=copy.deepcopy(successor["lease"]),sequence=successor["offer"]["sequence"],
        cycle=h(905),cycleStartMs="12000000",offers=[copy.deepcopy(successor["offer"])],offersComplete=True,
        queue=dict(acceptedBlock=h(906),offers=[successor["offer"]["id"]]),
        preparation=dict(version=1,initialized=point(907,43),cuts=[]),
        ready=dict(id=h(908),accepted=point(909,43),rounds=[dict(round=h(910)),dict(round=h(911))]),
        certificates=[dict(round=h(910+i),purposeIndex=i,close=h(237 if i==0 else 913),freeze=h(914+i),
                           accepted=point(916+i,45+i),parent=h(918+i),releaseRoot=h(920+i)) for i in range(2)],
        exec=dict(accepted=point(237,44),round=h(910),ready=h(908),freeze=h(914),
                  parent=h(922),clockMs="13000000",slots=[dict(slot=0,offer=successor["offer"]["id"],
                                                            claim=successor["claim"])]))
    old,new = role(1),role(2)
    handover = dict(round=h(923),block=new["activatedAt"],parent=h(924),sourceRound=h(925),
                    assignment=new["assignment"],epoch=new["epoch"],predecessor=old,
                    nativeSuccessorEdge=[new["assignment"],new["authority"],h(926)])
    transition = m.validate_handover(old,new,handover)
    transition.update(observedAtBlock=h(927),nativePostStateRoot=h(928))
    baseline = dict(block=h(929),daa="10",blue="10",nativePostStateRoot=h(930),role=old,
                    leases=[origin["lease"]["id"]])
    state = dict(currentRole=new,currentHandover=handover,activeLeases=[successor["lease"]],
                 activeLeasesComplete=True,historicalLeasesEnumerated=False,rowLimit=64)
    net = dict(name="devnet-1",genesis=h(1),minimalActivation=h(2),params="1"*64,schedule="2"*64)
    def view(kind, body):
        return dict(version=1,kind=kind,selectedBlock=h(931),selectedDaa="100",selectedBlue="100",
                    nativePostStateRoot=h(932),genesis=net["genesis"],consensusParamsId=net["params"],
                    consensusScheduleId=net["schedule"],configuredMinimalActivation=net["minimalActivation"],
                    nativeMinimalActivation=net["minimalActivation"],rateClockElapsedMs="30000000",
                    rateClockAbsoluteMs="30000000",acceptedTimestampMs="30000000",importEpoch="0",
                    found=True,state=body,reason=None,readOnly=True)
    views = [view("minimal-resident-state-v1",state),view("minimal-resident-claim-v1",origin),
             view("minimal-resident-claim-v1",successor),view("minimal-resident-cycle-v1",cycle)]
    journal = dict(offer=successor["offer"]["id"],node="node1",firstSeenRound=1,
                   nativeOffer=successor["offer"]["id"], signingMessageBytes=len(MESSAGE),
                   signingMessageSha256=hashlib.sha256(MESSAGE).hexdigest())
    cfg = dict(network=net,singleJobSource="node1",
               acceptance=dict(originClaim=None,minimumGenerationTransitions=1,requireSynced=True,
                               requireMatchingWorkerJournal=True))
    return baseline,[transition],views,origin["claim"],successor["claim"],{journal["offer"]:journal},cfg

class AcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.args = fixture()

    def evaluate(self):
        return m.evaluate_pair(*self.args)

    def test_fixture_only_complete_native_join_passes(self):
        value = self.evaluate()
        self.assertEqual(value["successorEpoch"],2)
        self.assertEqual(value["confirmingWork"],self.args[2][2]["state"]["original"]["work"])

    def test_initial_reward_reservation_may_differ_after_real_exec_transfer(self):
        self.assertNotEqual(self.args[2][2]["state"]["offer"]["rewardReservation"],
                            self.args[2][2]["state"]["original"]["reservation"])
        self.evaluate()

    def test_missing_confirmed_work_is_pending(self):
        self.args[2][2]["state"]["ownCertification"] = None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_six_hour_window_not_elapsed_is_pending(self):
        for v in self.args[2]:
            v["rateClockAbsoluteMs"]="2000"
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_unresolved_supply_obligation_is_pending(self):
        self.args[2][2]["state"]["payloadPins"]["unresolvedCaseOrSupply"]=True
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_journal_alone_never_grants_native_acceptance(self):
        self.args[2][2]["found"]=False
        self.args[2][2]["state"]=None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_same_generation_does_not_satisfy_handover(self):
        self.args[2][2]["state"]["lease"]["roleEpoch"]="1"
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_self_work_is_not_confirmation(self):
        self.args[2][2]["state"]["original"]["work"]=self.args[2][1]["state"]["original"]["work"]
        with self.assertRaises((m.Refusal,m.Unobserved)):
            self.evaluate()

    def test_false_native_successor_authority_edge_is_rejected(self):
        old,new = role(1),role(2)
        handover=copy.deepcopy(self.args[1][0]["handover"])
        handover["nativeSuccessorEdge"][1]=h(999)
        with self.assertRaises(m.Refusal):
            m.validate_handover(old,new,handover)

    def test_mixed_selected_roots_are_rejected(self):
        self.args[2][3]["nativePostStateRoot"]=h(999)
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_four_replica_disagreement_is_rejected(self):
        views=[copy.deepcopy(self.args[2][0]) for _ in range(4)]
        views[3]["nativePostStateRoot"]=h(999)
        with self.assertRaises(m.Refusal):
            m.common_view(views)

    def test_legacy_profile_cannot_pass(self):
        self.args[2][2]["state"]["offer"]["version"]=1
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_initial_preexisting_journal_does_not_prove_new_trial(self):
        next(iter(self.args[5].values()))["firstSeenRound"]=0
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_journal_for_other_native_offer_is_rejected(self):
        next(iter(self.args[5].values()))["nativeOffer"]=h(999)
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_retained_source_must_count_actual_successor(self):
        self.args[2][1]["state"]["retainedSourceConfirmation"]["confirmations"][0]["work"]=h(999)
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_duplicate_confirmation_is_rejected(self):
        p=self.args[2][1]["state"]["retainedSourceConfirmation"]
        p["confirmations"].append(copy.deepcopy(p["confirmations"][0]));p["count"]=2
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_missing_native_schema_is_explicit_refusal(self):
        view=self.args[2][0]
        response=dict(available=True,found=True,nowDaa="100",viewJson=m.canonical(view).decode())
        response["viewJson"]="{}"
        with self.assertRaises(m.Refusal):
            m.checked_view(response,view["kind"],view["selectedBlock"],self.args[6])

    def test_other_activation_cannot_pass_schema_check(self):
        view=copy.deepcopy(self.args[2][0]);view["nativeMinimalActivation"]=h(999)
        response=dict(available=True,found=True,nowDaa="100",viewJson=m.canonical(view).decode())
        with self.assertRaises(m.Refusal):
            m.checked_view(response,view["kind"],view["selectedBlock"],self.args[6])

    def test_duplicate_json_keys_are_refused(self):
        with self.assertRaises(m.Refusal):
            m.strict_json('{"found":false,"found":true}')

    def test_native_codec_message_matches_public_bytes_without_borsh_decoding(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"job.signed";path.write_bytes(PACKET)
            row=dict(node="node1",firstSeenRound=1,signedFile=str(path),
                     signedSha256=hashlib.sha256(PACKET).hexdigest(),journalId="native-template-and-ordinal",
                     signedDevice=path.stat().st_dev,signedInode=path.stat().st_ino)
            cfg=dict(self.args[6],bounds={"maxJournalFileBytes":1024})
            value=m.match_worker_journal(self.args[2][2]["state"]["offer"],{"journal":row},cfg)
            self.assertEqual(value["nativeOffer"],self.args[2][2]["state"]["offer"]["id"])
            changed=dict(self.args[2][2]["state"]["offer"],signingMessageSha256="f"*64)
            with self.assertRaises(m.Unobserved):
                m.match_worker_journal(changed,{"journal":row},cfg)

    def test_zero_work_cannot_pass(self):
        self.args[2][2]["state"]["ownCertification"]["weightLittleEndianHex"]="0"*128
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_old_lease_present_at_start_is_rejected(self):
        self.args[0]["leases"].append(self.args[2][2]["state"]["lease"]["id"])
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_required_generation_count_binds_the_confirming_work(self):
        self.args[6]["acceptance"]["minimumGenerationTransitions"]=2
        self.args[1].append(copy.deepcopy(self.args[1][0]))
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_cycle_exec_slot_cannot_be_swapped(self):
        self.args[2][3]["state"]["exec"]["slots"][0]["claim"]=h(999)
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_unpaid_original_receipt_is_pending(self):
        self.args[2][2]["state"]["offer"]["originalFeePaid"]=None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_discovery_follows_native_handover_cycles_and_confirmation_references(self):
        cfg=copy.deepcopy(self.args[6])
        cfg["bounds"]=dict(maxTrackedClaims=8,maxTrackedLeases=8,maxTrackedCycles=64,
                           cyclesPerRound=2,claimsPerRound=2)
        d=m.Discovery(cfg)
        first=copy.deepcopy(self.args[2][0])
        first["state"]["currentRole"]=role(1)
        first["state"]["currentHandover"]=None
        first["state"]["activeLeases"]=[lease(1)]
        d.ingest_state(first)
        self.assertIsNone(d.candidate())
        d.ingest_state(self.args[2][0])
        d.ingest_cycle((lease(2)["id"],20),self.args[2][3])
        self.assertIn(self.args[4],d.known_claims)
        d.add_claim(self.args[3]);d.ingest_claim(self.args[3],self.args[2][1])
        self.assertIsNone(d.candidate())
        d.ingest_claim(self.args[4],self.args[2][2])
        self.assertEqual(d.candidate(),(self.args[3],self.args[4]))
        self.assertEqual(len(d.transitions),1)

    def test_key_id_cannot_be_relabelled_as_lease_owner_commitment(self):
        lease=self.args[2][2]["state"]["lease"]
        lease["operationalKeys"]=role(2)["operationalKeyIds"]
        self.args[2][3]["state"]["lease"]["operationalKeys"]=role(2)["operationalKeyIds"]
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_native_role_requires_both_key_id_and_commitment_domains(self):
        r=role(2);del r["operationalKeyCommitments"]
        with self.assertRaises((m.Refusal,KeyError)):
            m.role_identity(r)


    def test_native_three_operator_order_cannot_be_shortened(self):
        self.args[2][2]["state"]["dualApproval"]["operators"].pop(0)
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_exec_release_must_follow_close(self):
        self.args[2][3]["state"]["certificates"][0]["accepted"]["blue"]="44"
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_unused_cycle_panel_release_is_not_a_replay_substitute(self):
        self.args[2][3]["state"]["certificates"]=self.args[2][3]["state"]["certificates"][:1]
        self.evaluate()
        self.args[2][2]["state"]["reviews"][1]["randomness"]=None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_moving_native_heads_do_not_invalidate_immutable_join(self):
        for i,view in enumerate(self.args[2]):
            view.update(selectedBlock=h(2000+i),selectedBlue=str(100+i),
                        selectedDaa=str(100+i),nativePostStateRoot=h(2100+i))
        self.evaluate()

    def test_native_monetary_consumption_check_is_required(self):
        del self.args[2][1]["state"]["retainedSourceConfirmation"]["monetaryConsumptionChecked"]
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_actual_work_acceptance_point_is_required(self):
        self.args[2][1]["state"]["retainedSourceConfirmation"]["confirmations"][0]["acceptedBlock"]=None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_confirmation_extra_dated_field_is_not_confused_with_own_receipt(self):
        self.assertNotIn("acceptedDaa",self.args[2][2]["state"]["ownCertification"])
        self.assertIn("acceptedDaa",self.args[2][1]["state"]["retainedSourceConfirmation"]["confirmations"][0])
        self.evaluate()

    def test_early_final_does_not_fake_or_preclude_later_court_closure(self):
        self.assertLess(int(self.args[2][2]["state"]["nativeFinal"]["acceptedMs"]),
                        int(self.args[2][2]["state"]["publicWindow"]["closedMs"]))
        self.evaluate()
        self.args[2][2]["state"]["courtTerminal"]=None
        with self.assertRaises(m.Unobserved):
            self.evaluate()

    def test_zero_native_issuance_cannot_count_as_positive_confirmation(self):
        self.args[2][1]["state"]["actualIssuance"]["quote"]["issued_sompi"]="0"
        with self.assertRaises(m.Refusal):
            self.evaluate()

    def test_missing_owner_work_facts_are_pending_before_original_access(self):
        body=dict(claim=self.args[4],ownerWorkAdmissionPending=True)
        with self.assertRaises(m.Unobserved):
            m.checked_claim(body,self.args[4],30000000)

    def test_failed_before_admission_or_work_fault_cannot_be_pending_or_final(self):
        for field in ("failedReview", "workFaultId"):
            for body in (dict(claim=self.args[4],ownerWorkAdmissionPending=True), claim(2)):
                body[field] = h(931)
                with self.assertRaisesRegex(m.Refusal, "failed review"):
                    m.checked_claim(body,self.args[4],30000000)

    def test_every_actual_acceptance_event_is_in_complete_witness_set(self):
        views=self.args[2]
        events=m.witness_blocks(self.args[0],self.args[1],views[1]["state"],views[2]["state"],views[3]["state"])
        for body in (views[1]["state"],views[2]["state"]):
            for block in (body["offer"]["accepted"]["block"],body["original"]["accepted"]["block"],
                          body["feeFinalization"]["point"]["block"],body["ownCertification"]["acceptedBlock"]):
                self.assertIn(block,events)
        self.assertIn(views[1]["state"]["retainedSourceConfirmation"]["confirmations"][0]["acceptedBlock"],events)

    def test_restart_peer_change_requires_recorded_preserved_process_transition(self):
        cfg={"nodes":[]};local=m.LocalProvenance(cfg)
        node={"name":"node1","p2pId":"old","serverVersion":"fixture"}
        with self.assertRaises(m.Unobserved):
            local.rpc_identity(node,{"p2pId":"other","serverVersion":"fixture"})
        local.restarts["node1"]=[{"afterPeer":None,"authorization":{"expectedAfterPeer":"new"}}]
        local.rpc_identity(node,{"p2pId":"new","serverVersion":"fixture"})
        self.assertEqual(local.restarts["node1"][0]["afterPeer"],"new")
        with self.assertRaises(m.Unobserved):
            local.rpc_identity(node,{"p2pId":"third","serverVersion":"fixture"})

    def test_restart_same_peer_does_not_leave_unlimited_identity_exception(self):
        local=m.LocalProvenance({"nodes":[]})
        node={"name":"node1","p2pId":"old","serverVersion":"fixture"}
        local.restarts["node1"]=[{"afterPeer":None,"authorization":{"expectedAfterPeer":"old"}}]
        local.rpc_identity(node,{"p2pId":"old","serverVersion":"fixture"})
        with self.assertRaises(m.Unobserved):
            local.rpc_identity(node,{"p2pId":"unobserved","serverVersion":"fixture"})

    def test_restart_native_clock_must_not_regress(self):
        local=m.LocalProvenance({"nodes":[]});node={"name":"node1"}
        before=copy.deepcopy(self.args[2][0]);after=copy.deepcopy(before)
        local.restarts["node1"]=[{"beforeView":before,"afterView":None}]
        after["rateClockAbsoluteMs"]="29999999"
        with self.assertRaises(m.Refusal):
            local.native_view(node,after)

    def test_missing_native_job_message_schema_is_explicit_refusal(self):
        del self.args[2][2]["state"]["offer"]["signingMessageSha256"]
        with self.assertRaises(m.Refusal):
            self.evaluate()

class MovingRoundTests(unittest.TestCase):
    def setup_run(self,directory,wrong_root=False,missing_packet=False,synced=True):
        args=fixture()
        cfg=copy.deepcopy(args[6])
        cfg["nodes"]=[dict(name="node"+str(i+1),p2pId="peer"+str(i+1),serverVersion="fixture-only")
                      for i in range(4)]
        cfg["bounds"]=dict(maxRoundCalls=1024,retries=2,maxFrameBytes=2097152,maxJournalFileBytes=4096)
        path=Path(directory)/"resident-job-fixture.signed";path.write_bytes(PACKET)
        journal=dict(node="node1",firstSeenRound=1,signedFile=str(path),
                     signedSha256=hashlib.sha256(PACKET).hexdigest(),journalId="fixture-template-0",
                     signedDevice=path.stat().st_dev,signedInode=path.stat().st_ino)
        local=types.SimpleNamespace(processes={},restarts={},job_provenance={"fixture":journal},round_number=1,
            rpc_identity=lambda n,i:None,native_view=lambda n,v:None,check=lambda *a,**k:{},
            require_restart_complete=lambda:[])
        discovery=types.SimpleNamespace(baseline=args[0],transitions=args[1])
        events=m.witness_blocks(args[0],args[1],args[2][1]["state"],args[2][2]["state"],args[2][3]["state"])
        header_cache={}
        for block,event in events.items():
            blue=event["expectedBlue"] if event["expectedBlue"] is not None else 60
            daa=event["expectedDaa"] if event["expectedDaa"] is not None else blue
            header_cache[block]=dict(hash=block,blueScore=str(blue),daaScore=str(daa))
        # Proof's source acceptance is at DAA99; its actual source parent has an
        # independently pinned native inner root. Head views keep advancing.
        header_cache[h(902)]=dict(hash=h(902),blueScore="98",daaScore="98")
        count=[200]
        roots={h(902):h(904)}
        calls=[]
        class FakeRpc:
            def __init__(self,node):self.node=node;self.closed=False
            def close(self):self.closed=True
            def call(self,method,params=None):
                params=params or {}
                calls.append((self.node["name"],method))
                if method=="getInfo":
                    return dict(p2pId=self.node["p2pId"],serverVersion="fixture-only",isSynced=synced)
                if method=="getPalwNodeStatus":
                    return dict(genesisHash=cfg["network"]["genesis"],consensusParamsId=cfg["network"]["params"],
                        consensusScheduleId=cfg["network"]["schedule"],importSessionAvailable=True,
                        pruningImportStable=True,importSessionPhase="idle",importSessionEpoch="0")
                if method=="getBlockDagInfo":
                    count[0]+=1;block=h(10000+count[0])
                    header_cache[block]=dict(hash=block,blueScore=str(count[0]),daaScore=str(count[0]))
                    roots[block]=h(20000+count[0])
                    return dict(network="devnet-1",sink=block)
                if method=="getPalwFenceSchedule":
                    parts=params["key"].split("/");block=parts[0]
                    if params["view"]=="minimal-resident-state-v1":idx=0
                    elif params["view"]=="minimal-resident-cycle-v1":idx=3
                    else:idx=1 if parts[1]==args[3] else 2
                    view=copy.deepcopy(args[2][idx]);head=header_cache[block]
                    view.update(selectedBlock=block,selectedBlue=head["blueScore"],selectedDaa=head["daaScore"],
                                nativePostStateRoot=roots[block])
                    return dict(available=True,found=True,nowDaa=view["selectedDaa"],viewJson=m.canonical(view).decode())
                if method=="getBlock":
                    block=params["hash"];header=header_cache[block]
                    result=dict(header=header,verboseData=dict(hash=block,isChainBlock=True,isHeaderOnly=False,
                                                             selectedParentHash=h(999)))
                    if params.get("includeTransactions"):
                        result["transactions"]=[dict(payload=(b"different" if missing_packet else PACKET).hex())]
                    return dict(block=result)
                if method=="getPalwForkChoiceOpening":
                    block=params["blockHashes"][0]
                    root=h(8888) if wrong_root and self.node["name"]=="node4" else roots[block]
                    return dict(available=True,entries=[dict(available=True,blockHash=block,
                        header=header_cache[block],innerRoot=root,committedRoot=h(7777))])
                raise AssertionError(method)
        return cfg,FakeRpc,discovery,local,(args[3],args[4]),calls

    def test_complete_observation_can_pass_while_every_live_head_advances(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,calls=self.setup_run(directory)
            result=m.acceptance_round(cfg,rpc,d,local,pair)
            self.assertEqual(result["nativeAcceptance"]["successorEpoch"],2)
            self.assertTrue(result["nativeAcceptance"]["commonCheckpoint"]["coversEveryProofEvent"])
            self.assertTrue(all(method in m.READ_METHODS for _,method in calls))
            self.assertEqual(len(result["nativeAcceptance"]["actualAcceptedWorkerPackets"]),4)

    def test_disagreeing_common_inner_root_cannot_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory,wrong_root=True)
            with self.assertRaises(m.Refusal):
                m.acceptance_round(cfg,rpc,d,local,pair)

    def test_journal_packet_not_in_actual_accepted_block_cannot_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory,missing_packet=True)
            with self.assertRaises(m.Refusal):
                m.acceptance_round(cfg,rpc,d,local,pair)

    def test_false_is_synced_is_not_excused_as_a_clock_flag(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory,synced=False)
            with self.assertRaises(m.Unobserved):
                m.acceptance_round(cfg,rpc,d,local,pair)

    def test_complete_native_join_cannot_hide_an_unobserved_planned_restart(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory)
            def pending():
                raise m.Unobserved("planned restart not observed on all four nodes")
            local.require_restart_complete=pending
            with self.assertRaisesRegex(m.Unobserved,"planned restart not observed"):
                m.acceptance_round(cfg,rpc,d,local,pair)

    def restart_endpoints(self,local,after_blue):
        before=dict(selectedBlock=h(929),selectedBlue="10",selectedDaa="10")
        after=dict(before) if after_blue==10 else dict(selectedBlock=h(902),selectedBlue="98",selectedDaa="98")
        local.restarts={"node"+str(n):[dict(beforeView=before,afterView=after,
            authorization=dict(actionId="reopen-01",checkpoint=dict(block=h(929),blue=10,daa=10)))]
            for n in range(1,5)}
        local.require_restart_complete=lambda:[dict(actionId="reopen-01",observedNodes=sorted(local.restarts))]

    def test_completed_planned_restart_still_needs_new_native_worker_acceptance(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory)
            self.restart_endpoints(local,98)
            with self.assertRaisesRegex(m.Unobserved,"no actual worker acceptance after"):
                m.acceptance_round(cfg,rpc,d,local,pair)

    def test_completed_planned_restart_and_later_native_work_join_can_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,rpc,d,local,pair,_=self.setup_run(directory)
            self.restart_endpoints(local,10)
            result=m.acceptance_round(cfg,rpc,d,local,pair)
            self.assertEqual(result["nativeAcceptance"]["completedPlannedRestarts"][0]["actionId"],"reopen-01")
            self.assertEqual(len(result["nativeAcceptance"]["restarts"]),4)




def restart_fixture(directory):
    root=Path(directory).resolve()
    def save(path,value):
        path.write_bytes(m.canonical(value)+b"\n")
        return dict(path=str(path),sha256=hashlib.sha256(path.read_bytes()).hexdigest())
    def ref(path):return dict(path=str(path),sha256=hashlib.sha256(path.read_bytes()).hexdigest())
    helper=root/"reviewed-helper.py";helper.write_text("# synthetic fixture; never executed\n")
    binary=root/"reviewed-node";binary.write_bytes(b"synthetic non-executable binary")
    helper_ref=ref(helper);binary_ref=ref(binary)
    nodes=[];old={};new={};journals={};protected={}
    for n in range(1,5):
        custody=root/f"node{n}"/"journal";custody.mkdir(parents=True)
        database=custody.parent/"db";database.mkdir()
        lock=database/"LOCK";lock.write_bytes(b"")
        policy=custody/"resident-duty-key-policy-v1.json";policy.write_bytes(b'{"publicFixture":true}\n')
        journal=custody/"resident-duty-key-authority-v1";journal.write_bytes(b"public-native-authority-fixture")
        pins=[dict(name=policy.name,sha256=ref(policy)["sha256"])]
        node=dict(name=f"node{n}",pid=100+n,p2pId=f"old-peer-{n}",port=38119+n,host="127.0.0.1",
                  custodyRoot=str(custody),databaseLockFile=str(lock),binary=dict(binary_ref,fullCommit="a"*40),
                  serverVersion="fixture-only",configPins=pins)
        nodes.append(node)
        st=lock.stat();cs=custody.stat();bs=binary.stat()
        old[node["name"]]=dict(pid=100+n,started=f"old-start-{n}",parentPid=90,processGroup=90,
            process=f"old-start-{n} {binary}",binary=str(binary),executableDevice=bs.st_dev,executableInode=bs.st_ino,
            databaseLock=dict(path=str(lock),device=st.st_dev,inode=st.st_ino),
            custody=dict(path=str(custody),device=cs.st_dev,inode=cs.st_ino))
        new[node["name"]]=dict(old[node["name"]],pid=200+n,started=f"new-start-{n}",
                              parentPid=190,processGroup=190,process=f"new-start-{n} {binary}")
        record=m.read_file(journal,4096)
        journals[(node["name"],journal.name)]=m.current_journal_record(None,record,0)
        protected[str(custody)]={p.name:dict(bytes=p.stat().st_size,sha256=ref(p)["sha256"]) for p in (policy,journal)}
    context=dict(path=str(root/"existing-context.json"),sha256="c"*64)
    opdir=root/"planned-reopen-01"
    plan=dict(schema="same-claim-runtime-context-plan-v1",operation="reopen",context=context,
        parent=dict(block=h(929),blue=10,daa=10),operationDirectory=str(opdir),
        keyReceipt=None,keyPlan=None,feeStage=None,runtimeReview=None,boundsEvidence=[],
        beforeBlue=100,beforeDaa=100,maxReopenSeconds=120)
    plan_ref=save(root/"actual-plan.json",plan)
    source={"fixtureSourceOnly":True}
    review=dict(schema="same-claim-runtime-context-review-v1",helper=helper_ref,plan=plan_ref,
                sourceProvenance=source,runtimeOperations=0)
    review_ref=save(root/"actual-review.json",review)
    action=dict(actionId="reopen-01",operationPlan=plan_ref,operationReview=review_ref,
                helper=helper_ref,operationReceiptPath=str(opdir/"operation.json"))
    cfg=dict(source={"fullCommit":"a"*40},nodes=nodes,singleJobSource="node1",plannedRestarts=[action],
             bounds=dict(maxDirectoryEntries=16,maxJournalFiles=16,maxJournalFileBytes=4096))
    def process_rows(identities):
        out=[]
        for node in nodes:
            ident=identities[node["name"]]
            out.append(dict(node=int(node["name"][4:]),pid=ident["pid"],started=ident["started"],
                            ppid=ident["parentPid"],pgid=ident["processGroup"],port=node["port"],
                            mappedExecutable=node["binary"]["path"],binarySha256=node["binary"]["sha256"]))
        return out
    def publish(mutator=None,extra_journal=False):
        opdir.mkdir()
        before=dict(checkpoint=plan["parent"],origin=dict(path="/fixture-origin",sha256="d"*64),
            clockSha256="e"*64,permitAbsent=True,protected=copy.deepcopy(protected),
            processes={"nodes":process_rows(old)},
            nodes=[dict(node=n,peerId=f"old-peer-{n}",isSynced=True) for n in range(1,5)])
        after=copy.deepcopy(before);after["processes"]["nodes"]=process_rows(new)
        after["nodes"]=[dict(node=n,peerId=f"new-peer-{n}",isSynced=True) for n in range(1,5)]
        if extra_journal:
            after["protected"][nodes[0]["custodyRoot"]]["new-worker-public-row"]=dict(bytes=1,sha256="f"*64)
        operation=dict(schema="same-claim-runtime-context-operation-v1",operation="reopen",
            contextKind="same-profile-reopen",status="PASS",plan=plan_ref,review=review_ref,helper=helper_ref,
            predecessorContext=context,sourceProvenance=source,files=[],authorizedAdditions={},
            helperClockWrites=0,permitWrites=0,helperSignatures=0,helperSubmissions=0,blocksProduced=0,
            databaseCopies=0,existingSourceBindingsRewritten=False)
        if mutator:mutator(operation,before,after)
        operation["before"]=save(opdir/"before.json",before)
        operation["after"]=save(opdir/"after.json",after)
        operation["launch"]=save(opdir/"launch.json",dict(sourceCommit="a"*40))
        save(opdir/"operation.json",operation)
        return operation
    return cfg,old,new,journals,publish

class RestartReceiptTests(unittest.TestCase):
    def test_empty_plan_list_forbids_same_root_process_change(self):
        authority=m.RestartAuthority({"plannedRestarts":[]})
        with self.assertRaises(m.Refusal):
            authority.authorize({"name":"node1"},{},{},None,{})
        self.assertEqual(authority.require_complete(),[])

    def test_future_receipt_hash_or_pid_is_not_an_allowed_plan_field(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,*_=restart_fixture(directory)
            cfg["plannedRestarts"][0]["futurePid"]=9999
            with self.assertRaises(m.Refusal):m.validate_restart_config(cfg["plannedRestarts"])

    def test_missing_planned_restart_never_satisfies_completion(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,*_=restart_fixture(directory);authority=m.RestartAuthority(cfg)
            with self.assertRaises(m.Unobserved):authority.require_complete()

    def test_pid_change_waits_for_completed_create_new_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,_=restart_fixture(directory);authority=m.RestartAuthority(cfg);node=cfg["nodes"][0]
            with self.assertRaises(m.Unobserved):
                authority.authorize(node,old["node1"],new["node1"],node["p2pId"],journals)
            self.assertEqual(authority.actions[0]["seen"],{})

    def test_preexisting_operation_receipt_is_refused_at_start(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,_,_,_,publish=restart_fixture(directory);publish()
            with self.assertRaises(m.Refusal):m.RestartAuthority(cfg)

    def test_actual_receipt_binds_all_four_pid_start_peer_and_public_provenance(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg)
            publish(extra_journal=True)
            for node in cfg["nodes"]:
                name=node["name"]
                authorized=authority.authorize(node,old[name],new[name],node["p2pId"],journals)
                self.assertEqual(authorized["expectedAfterPeer"],"new-peer-"+name[4:])
                self.assertEqual(authorized["actionId"],"reopen-01")
                if name!="node4":
                    with self.assertRaises(m.Unobserved):authority.require_complete()
            complete=authority.require_complete()
            self.assertEqual(complete[0]["observedNodes"],["node1","node2","node3","node4"])
            authority.recheck()

    def test_receipt_for_different_review_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg)
            publish(lambda op,b,a:op.update(review=dict(path="/other-review",sha256="f"*64)))
            with self.assertRaises(m.Refusal):
                authority.authorize(cfg["nodes"][0],old["node1"],new["node1"],"old-peer-1",journals)

    def test_same_pid_with_wrong_actual_start_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg);publish()
            wrong=dict(new["node1"],started="not-the-observed-start")
            with self.assertRaises(m.Refusal):
                authority.authorize(cfg["nodes"][0],old["node1"],wrong,"old-peer-1",journals)

    def test_second_unplanned_restart_cannot_reuse_first_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg);publish()
            node=cfg["nodes"][0];authority.authorize(node,old["node1"],new["node1"],"old-peer-1",journals)
            with self.assertRaises(m.Refusal):
                authority.authorize(node,new["node1"],dict(new["node1"],pid=999),"new-peer-1",journals)

    def test_same_bytes_receipt_inode_replacement_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg);publish()
            authority.authorize(cfg["nodes"][0],old["node1"],new["node1"],"old-peer-1",journals)
            path=Path(cfg["plannedRestarts"][0]["operationReceiptPath"]);tmp=path.with_name("replacement.json")
            tmp.write_bytes(path.read_bytes());tmp.replace(path)
            with self.assertRaises(m.Refusal):authority.recheck()

    def test_observed_public_journal_missing_from_operation_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,new,journals,publish=restart_fixture(directory);authority=m.RestartAuthority(cfg)
            def mutate(op,b,a):
                b["protected"][cfg["nodes"][0]["custodyRoot"]].pop("resident-duty-key-authority-v1")
                a["protected"][cfg["nodes"][0]["custodyRoot"]].pop("resident-duty-key-authority-v1")
            publish(mutate)
            with self.assertRaises(m.Refusal):
                authority.authorize(cfg["nodes"][0],old["node1"],new["node1"],"old-peer-1",journals)

    def test_receipt_p2p_uuid_must_match_actual_restart_peer(self):
        local=m.LocalProvenance({"plannedRestarts":[],"nodes":[]})
        node={"name":"node1","p2pId":"old","serverVersion":"fixture"}
        local.restarts["node1"]=[{"afterPeer":None,"authorization":{"expectedAfterPeer":"actual-after"}}]
        with self.assertRaises(m.Refusal):
            local.rpc_identity(node,{"p2pId":"other-after","serverVersion":"fixture"})

class CurrentJournalTests(unittest.TestCase):
    def test_payment_journals_are_append_only_and_do_not_create_jobs(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,_,_,_=restart_fixture(directory)
            cfg["plannedRestarts"]=[]
            root=Path(cfg["nodes"][0]["custodyRoot"])
            local=m.LocalProvenance(cfg)
            names=[f"autonomous-{kind}-{h(1)}-0" for kind in ("income","reservation","commit-v1")]
            names.extend([f"autonomous-policy-{h(1)}", f"autonomous-reinvested-{h(2)}",
                          f"funded-action-{h(3)}.intent", f"funded-action-{h(3)}.signed"])
            with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                local.check(0)
                for name in names:
                    (root/name).write_bytes(b"fixture")
                local.check(1)
                current=local.check(2)["node1"]["currentImmutableJournals"]
                for name in names:
                    self.assertEqual((current[name]["firstSeenRound"],current[name]["lastSeenRound"]),(1,2))
                self.assertFalse(local.job_provenance)
                (root/names[0]).unlink()
                with self.assertRaisesRegex(m.Refusal,"disappeared"):
                    local.check(3)

    def test_identical_payment_reservation_replaced_after_observation(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,_,_,_=restart_fixture(directory)
            cfg["plannedRestarts"]=[]
            local=m.LocalProvenance(cfg)
            path=Path(cfg["nodes"][0]["custodyRoot"])/f"autonomous-reservation-{h(3)}-12"
            path.write_bytes(b"fixture")
            with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                local.check(0)
                tmp=path.with_name("replacement")
                tmp.write_bytes(path.read_bytes())
                tmp.replace(path)
                with self.assertRaisesRegex(m.Refusal,"inode changed"):
                    local.check(1)

    def test_restart_receipt_must_keep_income_on_both_sides(self):
        for missing in ("before","after",None):
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory:
                cfg,old,new,_,publish=restart_fixture(directory)
                node=cfg["nodes"][0]
                name=f"autonomous-income-{h(7)}-0"
                path=Path(node["custodyRoot"])/name
                path.write_bytes(b"fixture")
                local=m.LocalProvenance(cfg)
                with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                    local.check(0)
                def record(op,before,after):
                    for stage,doc in (("before",before),("after",after)):
                        if stage!=missing:
                            doc["protected"][node["custodyRoot"]][name]=dict(bytes=7,sha256=hashlib.sha256(b"fixture").hexdigest())
                publish(record)
                def authorize():
                    return local.restart_authority.authorize(node,old["node1"],new["node1"],"old-peer-1",local.immutable)
                if missing:
                    with self.assertRaises(m.Refusal):
                        authorize()
                else:
                    self.assertEqual(authorize()["actionId"],"reopen-01")

    def test_payment_observer_does_not_expand_to_private_or_mutable_files(self):
        for name in (f"autonomous-income-{h(1)}-00", f"autonomous-income-{h(1)}-0.tmp",
                     f"funded-action-{h(2)}.seed", f"funded-action-{h(2)}.signed.tmp",
                     ".autonomous-reservations.lock","autonomous-operation-policy-v1.json"):
            self.assertIsNone(m.IMMUTABLE_JOURNAL.fullmatch(name))

    def test_peer_consent_journal_covers_both_names_and_only_four_seats(self):
        prefix = "resident-cycle-lease-peer-"
        for scope in (h(1), "v2"):
            for seat in range(4):
                self.assertIsNotNone(m.IMMUTABLE_JOURNAL.fullmatch(f"{prefix}{scope}-{h(2)}-{seat}"))
        for suffix in (f"v2-{h(2)}-4", f"v2-{h(2)}-0.tmp", f"v2-{h(2)}-1.seed",
                       f"v2-{h(2)[:-1]}-1", f"v2-{h(1)}-{h(2)}-0", f"v3-{h(2)}-2"):
            self.assertIsNone(m.IMMUTABLE_JOURNAL.fullmatch(prefix + suffix))

    def test_actual_current_inode_and_digest_are_retained(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"resident-duty-key-authority-v1";path.write_bytes(b"public-only")
            first=m.current_journal_record(None,m.read_file(path,4096),0)
            current=m.current_journal_record(first,m.read_file(path,4096),7)
            self.assertEqual(current["inode"],path.stat().st_ino)
            self.assertEqual(current["device"],path.stat().st_dev)
            self.assertEqual(current["firstSeenRound"],0)
            self.assertEqual(current["lastSeenRound"],7)

    def test_same_bytes_new_journal_inode_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/"journal";path.write_bytes(b"same-public-bytes")
            first=m.current_journal_record(None,m.read_file(path,4096),0)
            replacement=path.with_name("replacement");replacement.write_bytes(path.read_bytes());replacement.replace(path)
            self.assertNotEqual(first["inode"],path.stat().st_ino)
            with self.assertRaises(m.Refusal):
                m.current_journal_record(first,m.read_file(path,4096),1)

    def test_duty_key_public_policy_and_journals_are_covered(self):
        self.assertIn("resident-duty-key-policy-v1.json",m.SETTINGS)
        for name in ("resident-duty-key-authority-v1",f"resident-duty-key-{h(1)}-0.intent",
                     f"resident-duty-key-{h(1)}-17.packet"):
            self.assertIsNotNone(m.IMMUTABLE_JOURNAL.fullmatch(name))
        self.assertIsNone(m.IMMUTABLE_JOURNAL.fullmatch("resident-duty-key-secret.seed"))

    def test_local_provenance_records_current_inode_and_rejects_unpinned_duty_policy(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,_,_,_=restart_fixture(directory);cfg["plannedRestarts"]=[]
            local=m.LocalProvenance(cfg)
            with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                value=local.check(0)
                name="resident-duty-key-authority-v1"
                rec=value["node1"]["currentImmutableJournals"][name]
                self.assertEqual(rec["inode"],(Path(cfg["nodes"][0]["custodyRoot"])/name).stat().st_ino)
                cfg["nodes"][0]["configPins"]=[]
                with self.assertRaises(m.Refusal):local.check(1)

    def test_local_provenance_rejects_duty_policy_byte_change(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,_,_,_=restart_fixture(directory);cfg["plannedRestarts"]=[]
            local=m.LocalProvenance(cfg)
            with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                local.check(0)
                (Path(cfg["nodes"][0]["custodyRoot"])/"resident-duty-key-policy-v1.json").write_bytes(b"changed")
                with self.assertRaises(m.Refusal):local.check(1)

    def test_local_provenance_rejects_same_bytes_journal_replacement(self):
        with tempfile.TemporaryDirectory() as directory:
            cfg,old,_,_,_=restart_fixture(directory);cfg["plannedRestarts"]=[]
            local=m.LocalProvenance(cfg)
            with mock.patch.object(m,"process_identity",side_effect=lambda n:old[n["name"]]):
                local.check(0);path=Path(cfg["nodes"][0]["custodyRoot"])/"resident-duty-key-authority-v1"
                replacement=path.with_name("replacement");replacement.write_bytes(path.read_bytes());replacement.replace(path)
                with self.assertRaises(m.Refusal):local.check(1)



if __name__=="__main__":
    unittest.main(verbosity=2)
