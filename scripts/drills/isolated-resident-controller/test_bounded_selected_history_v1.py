import unittest

from bounded_selected_history_v1 import CONTINUATIONS, METHOD, selected_history


def page(*blocks):
    return {"addedChainBlockHashes": list(blocks), "removedChainBlockHashes": [],
            "acceptedTransactionIds": [{"acceptingBlockHash": b, "acceptedTransactionIds": [b + "-tx"]}
                                       for b in blocks]}


def failure(message):
    return RuntimeError(f"{METHOD}: " + repr({"code": 0, "message": message, "data": None}))


class Rpc:
    def __init__(self, replies, sinks=None):
        self.replies = iter(replies)
        self.sinks = iter(sinks) if sinks else None
        self.cursors = []

    def call(self, method, params=None):
        if method == "getBlockDagInfo":
            return {"sink": next(self.sinks) if self.sinks else "h"}
        assert method == METHOD and set(params) == {"startHash", "includeAcceptedTransactionIds"}
        assert params["includeAcceptedTransactionIds"] is True
        self.cursors.append(params["startHash"])
        value = next(self.replies)
        if isinstance(value, BaseException):
            raise value
        return value


class BoundedHistoryTest(unittest.TestCase):
    def test_native_slices_and_pages(self):
        peer = Rpc([*(failure(e) for e in sorted(CONTINUATIONS)), page("a", "b"), page("h")])
        self.assertEqual(selected_history(peer.call, "s", "h", delay=0), page("a", "b", "h"))
        self.assertEqual(peer.cursors, ["s", "s", "s", "b"])

    def test_faults_are_not_retried(self):
        for fault in (failure("I/O"), RuntimeError("different method"), TimeoutError()):
            peer = Rpc([fault])
            with self.subTest(fault=fault), self.assertRaises(type(fault)):
                selected_history(peer.call, "s", "h")
            self.assertEqual(peer.cursors, ["s"])

    def test_retry_checks_sink_and_has_a_limit(self):
        error = failure(sorted(CONTINUATIONS)[0])
        with self.assertRaisesRegex(RuntimeError, "sink changed"):
            selected_history(Rpc([error], ["h", "x"]).call, "s", "h", delay=0)
        with self.assertRaisesRegex(RuntimeError, "budget"):
            selected_history(Rpc([error, error]).call, "s", "h", max_calls=2, delay=0)
        with self.assertRaisesRegex(RuntimeError, "sink changed"):
            selected_history(Rpc([page("h")], ["h", "x"]).call, "s", "h")

    def test_chain_and_acceptance_integrity(self):
        removed = dict(page("h"), removedChainBlockHashes=["s"])
        missing = dict(page("h"), acceptedTransactionIds=[])
        wrong = dict(page("h"), acceptedTransactionIds=page("x")["acceptedTransactionIds"])
        dupe = page("h")
        dupe["acceptedTransactionIds"][0]["acceptedTransactionIds"] *= 2
        for replies in ([page()], [page("a"), page("a", "h")], [page("h", "x")],
                        [page("h", "h")], [removed], [missing], [wrong], [dupe]):
            with self.subTest(replies=replies), self.assertRaises(RuntimeError):
                selected_history(Rpc(replies).call, "s", "h")

    def test_empty_range_requires_real_native_response(self):
        peer = Rpc([page()])
        self.assertEqual(selected_history(peer.call, "h", "h"), page())
        self.assertEqual(peer.cursors, ["h"])


if __name__ == "__main__":
    unittest.main()
