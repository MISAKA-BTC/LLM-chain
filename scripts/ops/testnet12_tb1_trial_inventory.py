"""Post-run isolated TB1 VSS inventory. Only lstat metadata is inspected.

inventory(dirs, assignment, purpose) takes four unordered absolute paths to
the private common-tb1-{assignment} directories. Pass a quiescent snapshot.
The expected names come from common_round_ref and common::entry. A present
file does not establish its contents, receipt time, transfer completion,
authentication, dealer qualification or Ready acceptance.
"""
from collections import Counter
from hashlib import blake2b, sha3_512
import os
from pathlib import Path
import stat

from testnet12_public_fence_preflight import digest64, require

PURPOSES = ('EXEC', 'PANEL', 'ROLE')
SEATS = range(4)


def _round(assignment, purpose):
    require(digest64(assignment) and purpose in PURPOSES, 'InvalidAssignmentOrPurpose')
    return sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2' + bytes.fromhex(assignment)
                    + PURPOSES.index(purpose).to_bytes(8, 'little')).digest()


def _name(round_ref, kind, dealer, holder, peer):
    return blake2b(b'MISAKA/TB1/common-duty/custody/v2' + round_ref + kind
                   + bytes((dealer, holder, peer))).hexdigest()


def _metadata(path):
    try:
        return os.lstat(path)
    except FileNotFoundError:
        return None


def _scan(dirs, assignment, purpose):
    ref = _round(assignment, purpose)
    paths = [Path(d) for d in dirs]
    require(len(paths) == len(set(paths)) == 4, 'ExpectedFourDirectories')
    snapshots = {}
    names = Counter()

    def inspect(path):
        meta = _metadata(path)
        snapshots[path] = meta
        return meta

    def present(directory, kind, dealer, holder, peer):
        path = directory / _name(ref, kind, dealer, holder, peer)
        primary = inspect(path)
        # inbox/receipt.rs retains a second name only for inbound records.
        # A restored pair on separate inodes needs native authenticated reads.
        pin = inspect(path.with_suffix('.received')) if kind != b'coeff' else None
        if primary is None and pin is None:
            return False
        for meta in (primary, pin):
            if meta is not None:
                require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid()
                        and stat.S_IMODE(meta.st_mode) in (0o400, 0o600), 'UnsafeRecord')
                fields = 2 if kind == b'cross' else 4
                require(meta.st_size == 32 + fields*66 + 16, 'WrongRecordSize')
        if primary is not None and pin is not None:
            require(os.path.samestat(primary, pin), 'SeparateReceiptContentsUnconfirmed')
            require(primary.st_nlink == pin.st_nlink == 2, 'UnexpectedRecordLinks')
            names['linkedPair'] += 1
        else:
            require((primary or pin).st_nlink == 1, 'UnexpectedRecordLinks')
            if kind != b'coeff':
                names['primaryOnly' if primary is not None else 'receivedOnly'] += 1
        return True

    holders = {}
    for directory in paths:
        require(directory.is_absolute() and '..' not in directory.parts and directory.name == f'common-tb1-{assignment}',
                'WrongAssignmentDirectory')
        for parent in reversed(directory.parents):
            require(stat.S_ISDIR(os.lstat(parent).st_mode), 'UnsafeAncestor')
        meta = inspect(directory)
        require(meta is not None and stat.S_ISDIR(meta.st_mode) and meta.st_uid == os.geteuid()
                and stat.S_IMODE(meta.st_mode) in (0o500, 0o700), 'UnsafeDirectory')
        seats = [s for s in SEATS if present(directory, b'coeff', s, s, s)]
        require(len(seats) == 1 and seats[0] not in holders, 'MissingOrAmbiguousCoefficient')
        holders[seats[0]] = directory

    dealers = []
    for dealer in SEATS:
        rows = [h for h in SEATS if h != dealer and present(holders[h], b'row', dealer, h, dealer)]
        incoming = [[peer for peer in SEATS if peer != h and present(holders[h], b'cross', dealer, h, peer)]
                    for h in SEATS]
        # common::inputs derives the dealer's own pair from its coefficient.
        seats = [h for h in SEATS if (h == dealer or h in rows) and len(incoming[h]) == 3]
        dealers.append(dict(dealer=dealer, rowRecipients=rows, crossSendersBySeat=incoming, seatsWithAllInputs=seats))

    # Reject observed changes, including disappearance of a directory or
    # appearance of a previously missing record. This is no live snapshot lock.
    for path, before in snapshots.items():
        after = _metadata(path)
        require(before == after and (before is None or before.st_ctime_ns == after.st_ctime_ns), 'InventoryChanged')
    return dict(state='Observed', assignment=assignment, purpose=purpose, roundRef=ref.hex(),
                rows=sum(len(d['rowRecipients']) for d in dealers), expectedRows=12,
                crossChecks=sum(sum(map(len, d['crossSendersBySeat'])) for d in dealers), expectedCrossChecks=48,
                inboundNames=dict(names), dealers=dealers)


def inventory(dirs, assignment, purpose):
    """Return observed metadata counts or Unconfirmed with no partial totals."""
    try:
        result = _scan(dirs, assignment, purpose)
    except (OSError, ValueError, TypeError) as exc:
        reason = str(exc) if isinstance(exc, ValueError) else type(exc).__name__
        result = dict(state='Unconfirmed', reason=reason, rows=None, crossChecks=None, dealers=None)
    return dict(result, scope='post-run metadata only', timingConfirmed=False, authenticationConfirmed=False,
                qualificationConfirmed=False, completionConfirmed=False)
