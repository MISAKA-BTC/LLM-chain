"""Private 316 flight control for a late TB1 transaction during an empty pass.

Only use with a paid devnet and the matching private miner. The exclusive
per-parent file is the arbitration point, even if a previous pass still has
the old permit open. Never remove it, including after a failed write.
"""
from contextlib import contextmanager
import os

from testnet12_tb1_trial_progress import (canonical, digest64, issue_once, private_directory, read,
                                          require, staged, sync_directory, uint)


class EmptyPass:
    def __init__(self, path, before):
        self.path = path
        self.parent = before['sink']
        self.daa = before['virtual']
        require(digest64(self.parent) and uint(self.daa) and path.suffix == '.json', 'invalid private parent or permit')
        private_directory(path.parent)
        self.record = path.with_suffix('.empty-' + self.parent)
        self.journal = path.with_suffix('.submitted-child')
        self.temp = path.with_suffix('.submitted-child.tmp')
        self.wire = canonical(dict(revocableCoinbaseOnlySink=self.parent, daa=self.daa))
        self.cancelled = False

    def _idle(self):
        require(not os.path.lexists(self.temp), 'reconcile partial submission')
        if os.path.lexists(self.journal):
            data = read(self.journal, private=True)
            require(len(data) == 128 and data[:64].hex() != self.parent, 'prior native submission requires reconciliation')
        require(not os.path.lexists(self.temp), 'reconcile pending submission')

    @contextmanager
    def active(self):
        """Caller holds the exclusive progress lease and journals its intent before entering."""
        self._idle()
        require(not os.path.lexists(self.record) and not self.cancelled, 'previous empty pass decision')
        with staged(self.path, self.wire) as src:
            identity = src.stat()
            os.link(src, self.path)
            try:
                src.unlink()
                sync_directory(self.path.parent)
                self.identity = identity
                yield self
            finally:
                self.identity = None
                require(os.path.samestat(identity, self.path.lstat()), 'private permit replaced')
                self.path.unlink()
                sync_directory(self.path.parent)

    def cancel(self):
        """False includes an unfinished native write. Await submission or stop in that case."""
        require(getattr(self, 'identity', None) is not None and not self.cancelled
                and os.path.samestat(self.identity, self.path.lstat())
                and read(self.path, private=True) == self.wire, 'not the active empty pass')
        try:
            issue_once(self.record, dict(cancelEmpty=self.parent, daa=self.daa))
        except FileExistsError:
            return False
        self._idle()
        self.cancelled = True
        return True

    def check_cancelled(self):
        """After revocation, still revalidate the selected parent, signed originals and all pools."""
        require(self.cancelled and not os.path.lexists(self.path)
                and read(self.record, private=True) == canonical(dict(cancelEmpty=self.parent, daa=self.daa)),
                'unconfirmed empty cancellation')
        self._idle()

    def check_submitted(self, child):
        require(not self.cancelled and not os.path.lexists(self.path) and not os.path.lexists(self.temp)
                and digest64(child) and read(self.record, private=True) == bytes.fromhex(child)
                and read(self.journal, private=True).hex() == self.parent + child
                and not os.path.lexists(self.temp), 'empty pass does not match the selected child')
