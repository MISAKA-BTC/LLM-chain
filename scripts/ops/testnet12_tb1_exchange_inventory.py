"""Private devnet diagnostics. Count expected sealed files without reading their contents.

No registry, signing, transfer acknowledgement, eligibility or consensus decision.
The native role exchange remains the only verifier of each delivery.
"""
import os
import stat
from hashlib import blake2b

from testnet12_public_fence_preflight import digest64, require


def name(round_id, kind, dealer, holder, peer):
    # Same input encoding as successor_dealer/inbox/common.rs::entry.
    return blake2b(b'MISAKA/TB1/common-duty/custody/v2' + bytes.fromhex(round_id)
                   + kind + bytes((dealer, holder, peer))).hexdigest()


def inventory(root, round_id):
    require(digest64(round_id) and root.is_absolute() and root.resolve(strict=True)==root, 'wrong custody scope')
    seats = range(4)
    found = set()
    rows = crosses = 0
    complete = [0]*4
    for index in range(8):
        directory = root/f'holder-{index}'/f'edge-vss-{round_id}'
        if not os.path.lexists(directory):
            continue
        require(directory.resolve(strict=True)==directory, 'redirected exchange directory')
        fd = os.open(directory, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
        try:
            def present(kind, d, h, peer):
                try:
                    record = os.stat(name(round_id,kind,d,h,peer),dir_fd=fd,follow_symlinks=False)
                except FileNotFoundError:
                    return False
                return stat.S_ISREG(record.st_mode) and record.st_size>0
            holders = [h for h in seats if present(b'coeff',h,h,h)]
            require(len(holders)==1 and holders[0] not in found, 'ambiguous exchange seat')
            h = holders[0]
            found.add(h)
            for d in seats:
                row = d==h or present(b'row',d,h,d)
                rows += int(d!=h and row)
                count = sum(present(b'cross',d,h,p) for p in seats if p!=h)
                crosses += count
                complete[d] += int(row and count==3)
            require(os.path.samestat(os.fstat(fd),directory.lstat()), 'exchange directory changed')
        finally:
            os.close(fd)
    return dict(seats=len(found),rows=rows,crosses=crosses,completeByDealer=complete,
                signingAuthorized=False,qualification=False)


class ExchangeObservation:
    """Use only the unspent part of the existing isolated opening allowance."""
    def __init__(self, root, emit):
        self.root = root
        self.emit = emit
        self.opened = set()
        self.closed = set()

    def observe(self, observed, point, until, *, clock, sleep, guard, pending):
        if observed is None or observed[0]!=point['sink']:
            return
        _, assignment, lane = observed
        key = assignment,lane['round']
        closed = lane['phases'][0] is not None
        seen = self.closed if closed else self.opened
        if key in seen:
            return
        seen.add(key)
        begin = clock()
        before = inventory(self.root,key[1])
        # Keep the parent stable during early exchange, never after closure.
        # Only an empty isolated pass can wait. Signed arrivals take precedence.
        # Counts are diagnostic and never a prerequisite for advancing the chain.
        if not closed and key not in self.closed:
            while clock()<until:
                guard()
                if pending():
                    break
                sleep(max(0,min(.5,until-clock())))
        guard()
        after = inventory(self.root,key[1])
        label = 'close' if closed else 'open'
        self.emit(f'role-exchange-{label}-{key[1]}.json',dict(assignment=assignment,round=key[1],
                  parent=point['sink'],blue=point['blue'],daa=point['daa'],firstCut=lane['phases'][0],
                  elapsedMs=int((clock()-begin)*1000),before=before,after=after))
