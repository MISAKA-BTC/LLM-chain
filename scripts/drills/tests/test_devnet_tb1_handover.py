"""Synthetic branch fixtures. Never counted as an isolated trial."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from devnet_tb1_handover import departures, review, snapshot


def h(i):
    return f"{i:0128x}"


def view(n, daa, *, certified=False, exhausted=False):
    seats = [dict(seat=i, operator=h(i+1), bond={"transactionId":h(63),"index":i}, state="NotSelected") for i in range(4)]
    for i in range(n):
        seats[i].update(state="SelectedAccepted", block=h(20+i), commitment=h(40+i), blueScore=i)
    hold = dict(state="NoActiveHold")
    if exhausted:
        hold.update(state="Exhausted", remainingEdges=0, insufficientForPending=True)
    proof = dict(requiredKeys=4, requiredPredecessorVotes=3, seats=seats, missingSeats=list(range(n,4)), intentLocked=True,
                 certificateSelected=certified, certificateDeadlineExclusiveDaa=50, selectedIntake=hold,
                 certificateWindowExpired=not certified and daa >= 50)
    successor = dict(assignment=h(10), resultBlock=h(9), keysRegistered=n, keyRegistration=proof,
                     certificateDeadlineExclusiveDaa=50)
    stage = "AwaitingCertificate" if n == 4 else "AwaitingSuccessorKeys"
    if certified:
        proof.update(predecessorVoters=[0,2,3])
        successor.update(certificateBlock=h(11), authority=h(12))
        stage = "WaitingForService"
    elif daa >= 50:
        stage = "CertificateExpired"
    current = dict(assignment=h(7), roleRound=h(8), successor=successor, stage=stage, signingAuthorized=False,
                   candidateIntentRequired=True, roleDeadlineExclusiveDaa=55, roleProtection=dict(
                       candidateIntentRequired=True, fundedControlsActive=True, keyIntakeEnabled=True, activationDaa=5))
    return dict(kind="palwTb1Committee", selectedTip=h(100+daa), nowDaa=daa, selectedTipBlueScore=daa,
                network="devnet-1", currentGeneration=current)


def fixture():
    cases = {
        "oneKey":dict(before=view(1,40), after=view(1,50), newStarts=0, obligationsRetained=True),
        "threeKeys":dict(before=view(3,40), after=view(3,50), newStarts=0, obligationsRetained=True),
        "signedRelay":dict(before=view(3,40), after=view(4,49), seat=3, originalCommitment=h(43), signedTx=h(72),
                           selectedReceipt=dict(assignment=h(10), seat=3, block=h(23), transactionId=h(72)),
                           relayedTx=h(72), ownerSignatures=1, selectedPayments=1),
        "startReplica":dict(before=view(4,44,certified=True), after=view(4,49,certified=True),
                            normalStarts=0, recoveryStarts=1, started=dict(assignment=h(10), startBlock=h(13), authority=h(12)),
                            reorg=h(13), restart=h(13), ibd=h(13)),
        "congestion":dict(before=view(3,40,exhausted=True), after=view(3,50), lateRejected=True, templateSlots=0, validationSlots=0),
    }
    for name, case in cases.items():
        case.update(scenario=name, failureObserved=True)
    index = dict(kind="tb1HandoverV1", observations={k:k+".json" for k in cases}, final="final.json")
    cases["final"] = dict(claim=h(80), block=h(81), fullReplay=True, g14Claim=h(80),
                          nodes={str(i):dict(claim=h(80), block=h(81)) for i in range(4)})
    return index, {k+".json":v for k,v in cases.items()}


class Evidence(unittest.TestCase):
    def test_departure_requires_two_consistent_observations(self):
        old, new = view(4,41), view(3,42)
        self.assertEqual(departures(old, new), [3])
        new["currentGeneration"]["successor"]["assignment"] = h(90)
        with self.assertRaises(ValueError):
            departures(old, new)
        new = view(3,42)
        new["currentGeneration"]["stage"] = "HistoryUnavailable"
        with self.assertRaises(ValueError):
            departures(old, new)

    def test_protection_and_partial_seats(self):
        row = view(1,41)
        proof = row["currentGeneration"]["successor"]["keyRegistration"]
        proof["selectedIntake"] = dict(state="Protected", edge=4, remainingEdges=2, insufficientForPending=True)
        self.assertTrue(snapshot(row)["insufficient"])
        proof["selectedIntake"]["remainingEdges"] = 3
        with self.assertRaises(ValueError):
            snapshot(row)
        with self.assertRaises(ValueError):
            snapshot(view(3,41,certified=True))

    def test_duplicate_election_or_inconsistent_selected_receipt(self):
        for field in ("bond", "operator"):
            row = view(3,41)
            seats = row["currentGeneration"]["successor"]["keyRegistration"]["seats"]
            seats[1][field] = seats[0][field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                snapshot(row)
        for field, value in (("transactionId",h(74)), ("block",h(22)), ("assignment",h(8)), ("seat",2)):
            index, cases = fixture()
            cases["signedRelay.json"]["selectedReceipt"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                review(index, cases.__getitem__)

    def test_same_certificate_retains_its_authority_voters_and_key_points(self):
        for field in ("authority", "voters", "blue"):
            index, cases = fixture()
            nxt = cases["startReplica.json"]["before"]["currentGeneration"]["successor"]
            if field == "authority":
                nxt["authority"] = h(92)
            elif field == "voters":
                nxt["keyRegistration"]["predecessorVoters"] = [0,1,3]
            else:
                nxt["keyRegistration"]["seats"][2]["blueScore"] += 1
            with self.subTest(field=field), self.assertRaises(ValueError):
                review(index, cases.__getitem__)

    def test_reject_each_unsafe_branch(self):
        index, cases = fixture()
        self.assertEqual(review(index, cases.__getitem__)["scenarios"], 5)
        for name, change in [
            ("threeKeys",dict(newStarts=1)), ("oneKey",dict(obligationsRetained=False)),
            ("signedRelay",dict(relayedTx=h(73))), ("signedRelay",dict(selectedPayments=True)),
            ("signedRelay",dict(after=view(4,50))), ("startReplica",dict(normalStarts=1)),
            ("startReplica",dict(ibd=h(70))), ("congestion",dict(lateRejected=False)),
            ("congestion",dict(validationSlots=1)), ("final",dict(g14Claim=h(50))),
        ]:
            with self.subTest(name=name), self.assertRaises(ValueError):
                index, cases = fixture()
                cases[name+".json"].update(change)
                review(index, cases.__getitem__)
