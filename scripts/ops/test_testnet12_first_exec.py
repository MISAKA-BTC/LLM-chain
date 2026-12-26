"""Selected T12 first paid EXEC observations, with four in-memory RPC readers."""
from copy import deepcopy
import json
from unittest import TestCase
from unittest.mock import patch

from testnet12_first_lead import observe_first_exec
from testnet12_first_lead_history import RC3
from testnet12_mad2_producer import EXEC_PRICE, FIRST_PRICE, UNIT, allocation, exec_reward_room

MODEL = "83"*64
BLOCK = "12"*64
STATE_PARENT = "21"*64
PROFILE = dict(RC3, params="14"*32, schedule="15"*32)


class Reader:
    def __init__(self, index, allocation_view, status):
        self.pin = dict(PROFILE, peer=str(index), importEpoch=7)
        self.view = allocation_view
        self.status = status
        self.reads = 0
        self.parent_daa = 34240

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId=self.pin["peer"])
        if method == "getPalwNodeStatus":
            return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                        consensusParamsId=self.pin["params"], consensusScheduleId=self.pin["schedule"],
                        genesisHash=self.pin["genesis"], importSessionEpoch=self.pin["importEpoch"])
        if method == "getBlockDagInfo":
            self.reads += 1
            return dict(network="testnet-12", sink=BLOCK, virtualParentHashes=[BLOCK], virtualDaaScore=34240)
        if method == "getBlock":
            if params["hash"] == STATE_PARENT:
                return dict(block=dict(header=dict(hash=STATE_PARENT, daaScore=self.parent_daa, blueScore=132000,
                                                   palwStateRoot="86"*64, utxoCommitment="87"*64),
                                       verboseData=dict(hash=STATE_PARENT, isChainBlock=True, selectedParentHash="22"*64)))
            return dict(block=dict(header=dict(hash=BLOCK, daaScore=34240, blueScore=132001,
                                               palwStateRoot="88"*64, utxoCommitment="89"*64),
                                   verboseData=dict(hash=BLOCK, isChainBlock=True, selectedParentHash=STATE_PARENT)))
        if method == "getPalwFenceSchedule":
            doc = {("mad2-admission", MODEL): self.status, ("model-allocation", ""): self.view}[params["view"], params["key"]]
            return dict(available=True, found=True, nowDaa=34241, viewJson=json.dumps(doc))
        raise AssertionError(method)


class FirstExec(TestCase):
    def setUp(self):
        self.cp = dict(block=BLOCK, daa=34240, virtualDaa=34240, nowDaa=34241)
        self.grant = dict(model=MODEL, status="reserved", rewardSompi=EXEC_PRICE, fundedSompi=EXEC_PRICE,
                          expiresExclusiveEpoch=23, budgetReady=True, requiresSignedQuoteAndServiceChecks=True)
        self.pool = dict(epoch=22, standbySompi=0, deductedSompi=0, refundedSompi=0, ordinaryAccruedSompi=100,
                         count=1, truncated=False, models=[self.grant], planned=[])
        self.view = dict(kind="palwModelAllocation", version=1, engine=True, allocationRollPending=False,
                         tipBlock=BLOCK, nowDaa=34241, blockUnitsPerBlock=UNIT,
                         fence=dict(status="active", fromDaa=18400, allocationFromDaa=18400, allocationEpoch=22),
                         truncated=False, modelCount=0, models=[], nextAllocationEpochDaa=34960,
                         epoch=dict(index=22, startDaa=34240, sumA="0", accruedSompi=100), firstExecPool=self.pool)
        self.model = dict(model=MODEL, authorized=True, miningAuthorized=True, stopped=False, burnPaused=False,
                          marketExists=True, marketMigrationPending=False, marketMigrationWaitingClaim=None,
                          effectiveAdmissionYes=True, selectedEpochAllocation=None, selectedAllocationEpoch=22,
                          nextAllocationBoundaryDaa=34960)
        self.status = dict(kind="palwMad2Admission", selectedBlock=BLOCK, selectedDaa=34240, nowDaa=34241,
                           authorityEnrolled=True, commonAdmissionActive=True, model=self.model,
                           authority=dict(version=1, block="11"*64, rosterMarker="bb"*64, policy="cc"*64))
        self.clients = [Reader(i, self.view, self.status) for i in range(4)]
        self.preview = dict(status="native-unsigned-admission-quote", point=STATE_PARENT, freezeParent=BLOCK,
                            candidateBlue=132002, candidateDaa=34240, ticketQualifiedPanel=True, signatures=0,
                            privateKeyReads=0, fundsCommitted=False,
                            fundingAtParent=dict(block=STATE_PARENT, evaluatedAtDaa=34240,
                            allocationEpoch=22, firstExecDebit=True, rewardSompi=EXEC_PRICE,
                            minimumLiabilitySompi=str(4*EXEC_PRICE), bondCollateralSompi=5*EXEC_PRICE))
        self.preview["class"] = MODEL

    def check(self):
        return allocation(self.cp, self.model, self.view, class_id=MODEL)

    def observe(self, registration=None):
        return observe_first_exec(self.clients, [r.pin for r in self.clients], PROFILE, MODEL, registration=registration)

    def test_previously_funded_without_ordinary_weight_or_assignment(self):
        observed = self.observe(self.preview)
        self.assertEqual([r.reads for r in self.clients], [2]*4)
        self.assertTrue(observed["fundingPreviewMatched"])
        self.assertEqual(observed["stateParent"]["block"], STATE_PARENT)
        self.assertEqual(observed["point"]["block"], BLOCK)
        self.assertFalse(observed["signingAuthorized"] or observed["jobVerified"] or observed["lifetimeNonUseConfirmed"])
        self.assertIsNone(observed["room"]["oneLeadBlockFits"])
        funds = observed["execRewardRoom"]
        self.assertIsNone(funds["selectedModelRewardFits"])
        self.assertTrue(funds["selectedExecRewardFits"] and funds["requiresSignedQuoteAndServiceChecks"])
        self.assertEqual(funds["status"], "firstExecReserved")

    def test_native_quote_binds_both_parents_and_the_actual_candidate(self):
        # Same DAA, distinct blocks. A tip-based funding preview cannot replace
        # the carried parent state, even when both copies agree with each other.
        for change in (dict(freezeParent=STATE_PARENT), dict(point=BLOCK),
                       dict(point=BLOCK, fundingAtParent=dict(self.preview["fundingAtParent"], block=BLOCK)),
                       dict(candidateBlue=132001), dict(candidateBlue=132002.0),
                       dict(candidateDaa=34241, fundingAtParent=dict(self.preview["fundingAtParent"], evaluatedAtDaa=34241)),
                       dict(privateKeyReads=1), dict(signatures=1), dict(fundsCommitted=True)):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "registration preview"):
                self.observe(dict(self.preview, **change))
        for status in ("retained-registration-requires-normal-resume", "awaiting-selected-allocation"):
            with self.subTest(status=status), self.assertRaisesRegex(ValueError, "unsigned first EXEC"):
                self.observe(dict(status=status))

    def test_quote_cannot_roll_the_carried_book_at_the_first_new_epoch_block(self):
        for client in self.clients:
            client.parent_daa = 34239
        self.assertTrue(self.observe()["execRewardRoom"]["firstExecBudgetReady"])
        with self.assertRaisesRegex(ValueError, "state parent or allocation epoch"):
            self.observe(self.preview)

    def test_deduct_only_current_carve_no_change_to_ordinary_block_units(self):
        self.view["epoch"].update(accruedSompi=EXEC_PRICE+100, sumA="1")
        self.pool.update(standbySompi=EXEC_PRICE, deductedSompi=EXEC_PRICE)
        selected = dict(epoch=22, epochStartDaa=34240, weight="1", availableSompi=90, availableBlockUnits=UNIT)
        self.model["selectedEpochAllocation"] = selected
        row = dict(model=MODEL, epoch=22, capitalSompi="1", weight="1", availableSompi=90, reservedSompi=10,
                   cPermille=1000, coefficientSource="commonAdmissionEpoch", availableBlockUnits=2*UNIT,
                   firstExec={k:v for k,v in self.grant.items() if k != "model"})
        self.view.update(models=[row], modelCount=1)
        room = self.check()
        self.assertEqual((room["selectedRewardRoomSompi"], room["candidateBlockUnits"]), (90, 2*UNIT))
        funds = self.observe()["execRewardRoom"]
        self.assertFalse(funds["selectedModelRewardFits"])
        self.assertTrue(funds["selectedExecRewardFits"])
        with patch.dict(row["firstExec"], budgetReady=False), self.assertRaises(ValueError):
            self.check()
        with patch.dict(row, availableSompi=90+EXEC_PRICE), self.assertRaises(ValueError):
            self.check()

    def test_stale_ordinary_row_does_not_block_a_fresh_exec_grant(self):
        self.view.update(modelCount=2, models=[
            dict(model=MODEL, epoch=21, reservedSompi=950, availableSompi=0, availableBlockUnits=0,
                 firstExec={k: v for k, v in self.grant.items() if k != "model"}),
            dict(model="34"*64, epoch=22, weight="1", capitalSompi="1", reservedSompi=0, availableSompi=100,
                 availableBlockUnits=UNIT, cPermille=1000, coefficientSource="commonAdmissionEpoch")])
        self.view["epoch"]["sumA"] = "1"
        result = self.observe()
        self.assertFalse(result["room"]["oneLeadBlockFits"])
        self.assertTrue(result["execRewardRoom"]["firstExecBudgetReady"])
        self.assertIsNone(result["execRewardRoom"]["selectedModelRewardFits"])
        with self.assertRaisesRegex(ValueError, "different first EXEC target"):
            exec_reward_room(PROFILE, self.check(), self.view, expected_profile=PROFILE, class_id="34"*64)

    def test_missing_waiting_spent_expired_and_other_model_are_not_usable(self):
        for status in ("funding", "waitingForJointReady", "queued", "expired", "used"):
            active = status in ("funding", "waitingForJointReady")
            with self.subTest(status=status), patch.dict(self.grant, status=status, budgetReady=False,
                    rewardSompi=EXEC_PRICE if active else None, expiresExclusiveEpoch=None,
                    fundedSompi=(12 if status == "funding" else EXEC_PRICE) if active else None):
                self.assertFalse(self.observe()["execRewardRoom"]["firstExecBudgetReady"])
                with self.assertRaises(ValueError):
                    self.observe(self.preview)
        with patch.dict(self.grant, model="33"*64):
            self.assertFalse(self.observe()["execRewardRoom"]["firstExecBudgetReady"])
        with patch.dict(self.pool, models=[], count=0):
            self.assertFalse(self.observe()["execRewardRoom"]["firstExecBudgetReady"])

    def test_wrong_epoch_and_partial_budget_rejected(self):
        for doc, changes in ((self.grant, dict(rewardSompi=FIRST_PRICE)), (self.grant, dict(fundedSompi=EXEC_PRICE-1)),
                             (self.grant, dict(expiresExclusiveEpoch=22)), (self.grant, dict(expiresExclusiveEpoch=25)),
                             (self.grant, dict(requiresSignedQuoteAndServiceChecks=False)), (self.grant, dict(budgetReady=1)),
                             (self.grant, dict(status="waitingForJointReady")), (self.pool, dict(ordinaryAccruedSompi=99)),
                             (self.pool, dict(deductedSompi=101)), (self.pool, dict(epoch=21)), (self.pool, dict(count=0)),
                             (self.pool, dict(truncated=True)), (self.pool, dict(count=2, models=[self.grant]*2)),
                             (self.pool, dict(standbySompi=EXEC_PRICE+1)), (self.view, dict(firstLeadPool={}))):
            with self.subTest(changes=changes), patch.dict(doc, changes), self.assertRaises(ValueError):
                self.check()
        with patch.dict(self.view["epoch"], accruedSompi=7*EXEC_PRICE+101), patch.dict(self.pool, deductedSompi=7*EXEC_PRICE+1):
            self.assertRaises(ValueError, self.check)
        self.cp.update(daa=34959, virtualDaa=34959, nowDaa=34960)
        self.view.update(nowDaa=34960, allocationRollPending=True)
        self.view["fence"]["allocationEpoch"] = 23
        self.assertRaises(ValueError, self.check)
        self.grant["budgetReady"] = False
        self.assertEqual(self.check()["mode"], "rollPending")

    def test_planned_funds_never_become_a_usable_first_exec(self):
        self.model.update(authorized=False, miningAuthorized=False, marketExists=False, effectiveAdmissionYes=None)
        plan = dict(model=MODEL, anchor="aa"*64, deadlineExclusiveDaa=34242, fundedSompi=EXEC_PRICE)
        self.pool.update(planned=[plan], models=[], count=0)
        room = self.check()
        funds = exec_reward_room(PROFILE, room, self.view, class_id=MODEL, expected_profile=PROFILE)
        self.assertEqual(funds["firstExecPlan"], plan)
        self.assertIsNone(room["firstExec"])
        self.assertEqual(room["ordinaryAccruedSompi"], 100)
        self.assertEqual(funds["status"], "firstExecPlanned")
        self.assertFalse(funds["firstExecBudgetReady"] or funds["selectedExecRewardFits"])
        with patch.dict(self.model, marketExists=True), self.assertRaises(ValueError):
            self.check()

    def test_invalid_plans_and_gross_carve_are_rejected(self):
        plans = [dict(model=f"{i:02x}"*64, anchor=f"{i+20:02x}"*64, deadlineExclusiveDaa=34990, fundedSompi=0)
                 for i in range(1, 9)]
        with patch.dict(self.pool, planned=plans[:7]):
            self.assertTrue(self.check()["firstExec"]["budgetReady"])
        first, second = plans[:2]
        invalid = [None, {}, plans, [second, first], [first, first], [first, dict(second, anchor=first["anchor"])],
                   [dict(first, model=MODEL)], [dict(first, incomplete=True)], [{}]]
        invalid += [[dict(first, **change)] for change in (
            dict(anchor="AB"*64), dict(model="12"*32), dict(anchor="00"*64), dict(deadlineExclusiveDaa=True),
            dict(deadlineExclusiveDaa=1 << 64), dict(fundedSompi=-1), dict(fundedSompi=EXEC_PRICE+1), dict(fundedSompi=False))]
        for value in invalid:
            with self.subTest(value=value), patch.dict(self.pool, planned=value), self.assertRaises(ValueError):
                self.check()
        for field in ("planned", "refundedSompi"):
            with patch.dict(self.pool), self.assertRaises(ValueError):
                del self.pool[field]
                self.check()
        for value in (True, -1, 7*EXEC_PRICE):
            with patch.dict(self.pool, deductedSompi=1, ordinaryAccruedSompi=99, refundedSompi=value), self.assertRaises(ValueError):
                self.check()

    def test_unverified_reader_profile_and_registration_do_not_confirm_first_exec(self):
        for profile in (None, RC3, dict(PROFILE, schedule="45"*32)):
            result = exec_reward_room(PROFILE, self.check(), self.view, expected_profile=profile, class_id=MODEL)
            self.assertEqual(result["status"], "unknownProfile")
        self.assertEqual(exec_reward_room(RC3, self.check(), self.view)["status"], "inconsistentProfile")
        for change in (dict(firstExecDebit=False), dict(allocationEpoch=2**64-1), dict(block="31"*64),
                       dict(rewardSompi=FIRST_PRICE), dict(minimumLiabilitySompi="1"), dict(bondCollateralSompi=1)):
            with self.subTest(change=change), patch.dict(self.preview["fundingAtParent"], change), self.assertRaises(ValueError):
                self.observe(self.preview)
        with patch.dict(self.model, miningAuthorized=False), self.assertRaises(ValueError):
            self.observe()
        self.clients[2].view = deepcopy(self.view)
        self.clients[2].view["firstExecPool"]["standbySompi"] = 50
        with self.assertRaisesRegex(ValueError, "different first EXEC observations"):
            self.observe()
