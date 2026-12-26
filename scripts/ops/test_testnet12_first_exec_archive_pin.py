"""The child, not the tip, commits the archive's retained state."""
from unittest import TestCase

from testnet12_first_exec_archive_pin import RC3, capture


def h(n):
    return f"{n:0128x}"


class Peer:
    def __init__(self, i):
        self.node = dict(RC3, peer=str(i), importEpoch=3)
        self.pages = [[h(3)], [h(3)]]
        self.removed = []
        self.child_parent = h(2)
        self.roots = {h(2): h(10), h(3): h(11)}
        self.change_import = False
        self.off_chain = False

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId=self.node["peer"])
        if method == "getPalwNodeStatus":
            return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                        genesisHash=RC3["genesis"], consensusParamsId=RC3["params"], consensusScheduleId=RC3["schedule"],
                        importSessionEpoch=4 if not self.pages and self.change_import else 3)
        if method == "getVirtualChainFromBlock":
            assert params["startHash"] == h(2)
            return dict(removedChainBlockHashes=self.removed, addedChainBlockHashes=self.pages.pop(0))
        if method == "getBlockDagInfo":
            return dict(sink=h(4), virtualDaaScore=33523)
        if method in ("getBlock", "getPalwStateCarriage"):
            key = params.get("hash") or params["blockHash"]
            child = key == h(3)
            parent = self.child_parent if child else h(1)
            header = dict(hash=key, daaScore=33520, blueScore=101 if child else 100,
                          palwStateRoot=h(11 if child else 10), utxoCommitment=h(20 if child else 19))
            if method == "getBlock":
                return dict(block=dict(header=header, verboseData=dict(hash=key, selectedParentHash=parent,
                                       isChainBlock=not (self.off_chain and not self.pages))))
            return dict(available=True, offset=0, totalBytes=2, header=header,
                        parentHeader=dict(hash=parent, daaScore=33520 if child else 33519), stateRoot=self.roots[key])
        raise AssertionError(method)


class ArchivePin(TestCase):
    def read(self, peers):
        return capture(peers, [p.node for p in peers], h(2))

    def test_same_daa_child_commits_post_state(self):
        result = self.read([Peer(i) for i in range(4)])
        self.assertEqual(result["pin"], dict(RC3, block=h(2), parent=h(1), daa=33520, blue=100,
                                             utxoCommitment=h(19), parentStateRoot=h(10), vestingStateRoot=h(11)))
        self.assertFalse(result["archiveMatched"] or result["lifetimeNonUseConfirmed"]
                         or result["signingAuthorized"] or result["deploymentAuthorized"])

    def test_changed_or_ambiguous_witness(self):
        for change in (dict(pages=[[]]), dict(pages=[[h(5)]]), dict(pages=[[h(3)], [h(4)]]),
                       dict(removed=[h(1)]), dict(off_chain=True), dict(change_import=True),
                       dict(roots={h(2): h(10), h(3): h(12)})):
            peers = [Peer(i) for i in range(4)]
            vars(peers[2]).update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.read(peers)

    def test_matching_bad_ancestry_or_wrong_root_is_still_invalid(self):
        for change in (dict(child_parent=h(1)), dict(roots={h(2): h(11), h(3): h(11)})):
            peers = [Peer(i) for i in range(4)]
            for p in peers:
                vars(p).update(change)
            with self.assertRaises(ValueError):
                self.read(peers)
