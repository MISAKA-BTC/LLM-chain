"""T12 first capital assignment: distinguish receipt, selected epoch and available room."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_assignment_follow as f


class AssignmentFollow(TestCase):
    def setUp(self):
        self.term = f.capital.terms()
        self.vector = [dict(model=f.c.CLASS, amountSompi=self.term["assignmentSompi"])]
        self.accepted = dict(acceptingDaa=31999)
        self.cp = dict(daa=32799, virtualDaa=32799, nowDaa=32800, block="11"*64)
        self.row = dict(kind="palwCapitalAssignment", tipBlock=self.cp["block"], nowDaa=32800,
                        bond=f.c.REGISTRANT_BOND, bondActive=True, assigned=True, sequence=1,
                        pendingSinceEpoch=18, pendingPromotionEpoch=20, pendingPromotionDaa=32800,
                        effective=[], pending=self.vector, fence=dict(status="active", fromDaa=18400,
                        allocationFromDaa=18400, allocationEpoch=20))
        self.model = dict(model=f.c.CLASS, activeContainerRegistrantBond=f.c.REGISTRANT_BOND, stopped=False,
                          burnPaused=False, selectedAllocationEpoch=19, nextAllocationBoundaryDaa=32800,
                          selectedEpochAllocation=None)
        self.record = dict(transactionId="12"*64, signedHash="13"*64, feeSompi=287337)
        points = [self.term["input"],self.record["transactionId"]+":0",f.c.REGISTRANT_BOND]
        self.view = dict(available=True,sink=self.cp["block"],virtualDaa=32799,reserveBalances=[],outpoints=[
            dict(outpoint=points[0],present=False),
            dict(outpoint=points[1],present=True,amount=2775930814,scriptVersion=0,scriptHex=f.c.SCRIPT[4:]),
            dict(outpoint=points[2],present=True,amount=93906221001040)])

    def state(self):
        return f.assignment_state(self.cp,self.row,self.model,self.accepted,self.term)

    def test_virtual_epoch_does_not_promote_selected_state(self):
        self.assertEqual(self.state()["phase"],"pending")
        with patch.dict(self.row, pending=None, effective=self.vector):
            self.assertRaises(ValueError,self.state)
        for key,value in (("sequence", True),("sequence",2),("pendingSinceEpoch",19),
                          ("pendingPromotionEpoch",21),("pendingPromotionDaa",32799),("assigned",False)):
            with patch.dict(self.row,{key:value}):
                self.assertRaises(ValueError,self.state)

    def test_promotion_and_zero_budget_are_distinct(self):
        self.cp.update(daa=32800,virtualDaa=32800,nowDaa=32801)
        self.row.update(nowDaa=32801)
        self.model.update(selectedAllocationEpoch=20,nextAllocationBoundaryDaa=33520)
        self.assertRaises(ValueError,self.state)
        self.row.update(effective=self.vector,pending=None,pendingPromotionDaa=None,pendingPromotionEpoch=None)
        self.assertEqual(self.state()["phase"],"effective")
        self.model["selectedEpochAllocation"]=dict(epoch=20,epochStartDaa=32800,availableSompi=0,availableBlockUnits=0)
        self.assertFalse(self.state()["workerVerified"])
        self.model["selectedEpochAllocation"]["epoch"]=19
        self.assertRaises(ValueError,self.state)

    def test_acceptance_at_next_epoch_moves_promotion_by_one_epoch(self):
        self.accepted["acceptingDaa"]=32080
        self.assertRaises(ValueError,self.state)
        self.row.update(pendingSinceEpoch=19,pendingPromotionDaa=33520,pendingPromotionEpoch=21)
        self.assertEqual(self.state()["promotionDaa"],33520)

    def test_unchanged_bond_without_a_receipt_is_not_confirmation(self):
        self.accepted=None
        self.assertRaises(ValueError,self.state)
        self.row.update(assigned=False,sequence=None,pendingSinceEpoch=None,pendingPromotionDaa=None,
                        pendingPromotionEpoch=None,pending=None,effective=None)
        self.assertEqual(self.state()["phase"],"notObserved")

    def test_input_and_change_cannot_both_exist_or_disappear(self):
        peer=Mock()
        peer.call.return_value=self.view
        def read():
            return f.balances(peer,self.cp,self.term,self.record,True)
        self.assertEqual(read()["value"],2775930814)
        fee,change,bond=self.view["outpoints"]
        with patch.dict(self.record,feeSompi=287336), patch.dict(change,amount=2775930815):
            self.assertEqual(read()["value"],2775930815)
        for target,field,value in ((fee,"present",True),(change,"present",False),(bond,"present",False),
                                   (change,"amount",2775930813),(change,"scriptHex","11"),(self.view,"virtualDaa",32800)):
            with patch.dict(target,{field:value}):
                self.assertRaises(ValueError,read)

    def test_four_readers_recover_acceptance_without_an_issuer_response(self):
        tmp=TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        db=Path(tmp.name).resolve()/"fees"
        db.touch()
        peers=[Mock() for _ in range(4)]
        for peer in peers:
            peer.call.return_value=deepcopy(self.view)
        nodes=[dict(peer=i,importEpoch=4) for i in range(4)]
        current=dict(candidateMiningAuthorized=True, marketExists=True,
                     marketMigrationPending=False, marketMigrationWaitingClaim=None, selectedTip=self.cp["block"], matchingPeers=4,
                     descriptor="34"*64, decisionBlock="35"*64, decisionMarker="36"*64,
                     modelViewSha256=f.capital.model_digest(self.model))
        live=dict(before=dict(checkpoint=dict(self.cp,**f.gate.IDENTITY),nodes=nodes),
                  serviceObservations={},history={},models={})
        req=dict(current,tip="10"*64,daa=31998,profile=f.gate.IDENTITY)
        self.enterContext(patch.object(f,"original",return_value=(req,self.record,False)))
        self.enterContext(patch("smol_fee_budget.check_unreserved"))
        self.enterContext(patch.object(f.capital,"decision",return_value=current))
        self.enterContext(patch.object(f,"receipt",return_value=self.accepted))
        parents = [[self.cp["block"], "aa"*64] for _ in peers]
        parents[1].reverse()
        self.enterContext(patch.object(f.capital,"_pin",side_effect=lambda peer,profile:
                                     (nodes[peers.index(peer)],self.cp,parents[peers.index(peer)])))
        admission = dict(kind="palwMad2Admission", selectedBlock=self.cp["block"], selectedDaa=self.cp["daa"],
                         nowDaa=self.cp["nowDaa"], authorityEnrolled=True, model=self.model)
        self.enterContext(patch.object(f.capital,"_view",side_effect=lambda p,v,k:
                                     self.row if v=="capital-assignment" else admission))
        def run():
            return f.collect(SimpleNamespace(db=db),peers,observe=lambda:deepcopy(live))
        result=run()
        self.assertTrue(result["acceptanceVerified"])
        self.assertFalse(result["cliAcknowledged"] or result["resendAuthorized"])
        self.assertEqual(result["state"]["phase"],"pending")
        for change in (dict(selectedBlock="cd"*64), dict(selectedDaa=32798), dict(nowDaa=32801),
                       dict(authorityEnrolled=False)):
            with self.subTest(change=change), patch.dict(admission, change):
                self.assertRaisesRegex(ValueError, "admission", run)
        for other in ([], [self.cp["block"]]*2, [self.cp["block"], "bb"*64]):
            parents[-1] = other
            with self.subTest(parents=other):
                self.assertRaisesRegex(ValueError, "assignment readers|virtual parents", run)
        parents[-1] = parents[0]
        def review():
            return f.collect(SimpleNamespace(db=db),peers,observe=lambda:deepcopy(live),inspect_producer=True)
        sample = dict(jobVerified=False, producerHold="still held")
        with patch.object(f, "sample", return_value=sample) as probe:
            self.assertEqual(review()["state"]["producer"], sample)
            self.assertEqual(probe.call_count, 4)
        with patch.object(f, "sample", side_effect=lambda peer, *_: dict(sample, index=peers.index(peer))):
            self.assertRaisesRegex(ValueError, "different assignment readers", review)
        peers[-1].call.return_value["outpoints"][2]["amount"] -= 1
        self.assertRaisesRegex(ValueError,"different assignment readers",run)
