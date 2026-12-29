import copy
import unittest

from t13_claim_roles import compare, quorum, selected


def h(n):
    return f"{n:0128x}"


def fixture():
    peer = {"a": "first", "b": "second", "c": "third"}
    actors = {"first": "A", "second": "A", "third": "B", h(1): "G14", h(2): "Miner", h(3): "Public", h(4): "Public"}
    plan = dict(session="one", genesis=h(6), params="a"*64, claim=h(7), peers=peer, controls=actors,
                watches={h(8): dict(actor=h(3), peer="a"), h(9): dict(actor=h(4), peer="b")})
    seat = dict(claim=h(7), originalBlock=h(11), stateParent=h(12), selectedActor=h(1), excludedMiner=h(2),
                selectedVerifierCount=1, assignment=h(13))
    duty = dict(claim=h(7), originalBlock=h(11), stateParent=h(12), stateRoot=h(14), reviewSeat=seat)
    job = dict(claim=h(7), originalBlock=h(11), close=h(15), slot=0, assignmentReconciled=True,
               containerAttempt="c"*64, claimDuties=duty)
    contract = dict(originalBlock=h(11), stateRoot=h(16), retainedDecision=None)
    execution = dict(executionContract=contract, ticket="1"*64, modelClass=h(17), modelRoot=h(18),
                     decoder=h(19), originalRoots=[h(i) for i in range(20,24)], originalCounts=["2","3","96","5"])
    reward = dict(claim=h(7), originalBlock=h(11), gc2Execution=execution)
    rows = [dict(observerPeer=p, genesis=h(6), profileChecked=True, importEpoch=str(n), virtualGeneration="22",
                 stateParent=h(12), stateRoot=h(14), innerStateRoot=h(16), sink=h(24), claims=[copy.deepcopy(reward)],
                 seriesJobs=[copy.deepcopy(job)]) for n,p in enumerate(peer)]
    series = dict(kind="paid-series-three-peer-v1", readOnly=True, spendingAuthorized=False,
                  comparison=dict(status="sameSnapshot"), observers=rows)
    source = selected(rows[0],plan)
    source.pop("quorum")
    body = source.pop("submitted")
    reports = {label: dict(source, observationId=label, peer=p["peer"], importEpoch=str(i), params=plan["params"],
                           readOnly=True, approval=False, kind="paid-original-observation-v1",
                           comparison=dict(submitted=body, replayed=copy.deepcopy(body), countsValid=True, matches=True))
               for i,(label,p) in enumerate(plan["watches"].items())}
    return plan,series,reports


class Roles(unittest.TestCase):
    def test_three_nodes_two_controllers_one_watcher_group_and_no_inferred_vote(self):
        plan,series,reports=fixture()
        result=compare(plan,series,reports)
        self.assertEqual([result[k] for k in ("pinnedNodeCount","nodeControlGroups","observationCount",
                                            "observedExternalWatcherGroups","selectedVerifierCount")],[3,2,2,1,1])
        self.assertIsNone(result["retainedModelQuorum"])
        plan["controls"][h(3)] = plan["controls"][h(4)] = "Miner"
        self.assertEqual(compare(plan,series,reports)["observedExternalWatcherGroups"],0)
        plan["watches"]={}
        self.assertIsNone(compare(plan,series,{})["observedExternalWatcherGroups"])

    def test_missing_stale_and_mismatching_watches_are_distinct(self):
        plan,series,reports=fixture()
        with self.assertRaises(ValueError):
            compare(plan,series,{})
        for name, value in [("importEpoch","1"),("claim",h(31)),("stateParent",h(32)),("approval",True)]:
            changed=copy.deepcopy(reports)
            changed[h(8)][name]=value
            with self.assertRaises(ValueError):
                compare(plan,series,changed)
        info=reports[h(8)]["comparison"]
        info["replayed"]["roots"][3]=h(88)
        with self.assertRaises(ValueError):
            compare(plan,series,reports)
        info["matches"]=False
        self.assertEqual(compare(plan,series,reports)["differingReplays"],[h(8)])
        series["observers"][1]["claims"][0]["gc2Execution"]["ticket"]="e"*64
        with self.assertRaises(ValueError):
            compare(plan,series,reports)

    def test_quorum_is_bound_to_the_retained_decision(self):
        q=dict(seats=7,required=5,signed=5,decision=h(1),anchor=h(2),marker=h(3),authority=h(4),rosterMarker=h(5),yes=True)
        evidence=dict(quorum=q, action="MODEL_ADMISSION",quorumMarker=h(3),openingAuthority=dict(block=h(4),marker=h(5)))
        contract=dict(retainedDecision=dict(block=h(1),anchor=h(2),yes=True,admissionEvidence=evidence))
        self.assertEqual(quorum(contract),q)
        for key,value in [("signed",4),("required",4),("authority",h(6)),("yes",False)]:
            change=copy.deepcopy(contract)
            change["retainedDecision"]["admissionEvidence"]["quorum"][key]=value
            with self.assertRaises(ValueError):
                quorum(change)
