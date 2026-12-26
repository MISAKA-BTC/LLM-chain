"""Non-authoritative isolated ROLE delivery telemetry. No message bodies."""
import os
import stat
from hashlib import blake2b

from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_continuous_audit import sponsor

CONTROLS = ('TB1CRF01', 'TB1SFR01', 'TB1REL03', 'TB1CRA01')


def packet_seats(root, holder, assignment, round_id, freeze, *, own=None):
    require(type(holder) is int and holder in range(8)
            and all(digest64(s) for s in (assignment, round_id, freeze)), 'invalid packet scope')
    path = root/f'holder-{holder}'/f'common-tb1-{assignment}'
    require(path.resolve(strict=True) == path, 'redirected packet directory')
    fd = os.open(path, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        seats = []
        for seat in (range(4) if own is None else (own,)):
            key = blake2b(f'common-role-release-{round_id}-{freeze}-{seat}'.encode()).hexdigest()
            try:
                info = os.stat('release-packet-'+key, dir_fd=fd, follow_symlinks=False)
            except FileNotFoundError:
                continue
            require(stat.S_ISREG(info.st_mode) and info.st_size > 0 and info.st_nlink == 1,
                    'invalid packet file')
            seats.append(seat)
        require(os.path.samestat(os.fstat(fd), path.lstat()), 'packet directory replaced')
        return seats
    finally:
        os.close(fd)


def presence(own, files):
    """Presence hints only. A null observation is never evidence of loss."""
    return dict(localFileBySeat=own, localOnlySeats=None if files is None else
                [i for i, present in enumerate(own) if present is True and i not in files])


def sample(root, proposal, seat, assignment, rnd, freeze):
    holders = [item['index'] for item in proposal['seats']]
    require(len(holders) == len(set(holders)) == 4, 'invalid holder assignment')
    own = [None] * 4
    files = None
    # Read the collector once, and at most one directory entry per other
    # producer. Only inspect names and stat data. The scan is not atomic.
    for i, holder in enumerate(holders):
        try:
            found = packet_seats(root, holder, assignment, rnd, freeze, own=None if i == seat else i)
        except (OSError, ValueError, RuntimeError):
            continue
        own[i] = i in found
        if i == seat:
            files = found
    return holders[seat], files, own


class DeliveryObservation:
    """After each confirmed child, sample local availability and delivery.

    Never hold an empty parent, ask for another heartbeat or delay the next
    send. Report changes and receipts only. No eligibility depends on I/O.
    """
    def __init__(self, root, emit):
        self.root, self.emit = root, emit
        self.scope = self.last = None
        self.errors = 0

    def observe(self, current, proposal, parent, child, accepted, now):
        tags = [tag for tag in accepted if tag in CONTROLS]
        if 'TB1CRF01' in tags:
            self.scope = current['assignment'], current['roleRound'], parent['sink'], now
            self.last = None
        if not self.scope:
            return
        assignment, rnd, freeze, started = self.scope
        if (assignment, rnd) != (current['assignment'], current['roleRound']):
            self.scope = None
            return
        try:
            seat = sponsor(current, list(range(4)), 2)
            holder, files, own = sample(self.root, proposal, seat, assignment, rnd, freeze)
            remaining = current['roleDeadlineExclusiveDaa'] - child['virtual']
            marker = (files, own, remaining <= 0)
            if tags or marker != self.last:
                self.emit(f"role-delivery-{child['blue']}.json", dict(
                    generation=current['generation'], assignment=assignment, roleRound=rnd,
                    freeze=freeze, parent=parent['sink'], acceptingChild=child['sink'],
                    acceptedControls=tags, daa=child['daa'], nextCandidateDaa=child['virtual'],
                    deadlineExclusiveDaa=current['roleDeadlineExclusiveDaa'],
                    elapsedSinceFreezeReceiptMs=int((now-started)*1000), batchSeat=seat,
                    batchHolder=holder, releaseFileSeats=files, priorLogErrors=self.errors,
                    remainingDaaAtNextCandidate=max(0, remaining), **presence(own, files),
                    verifiedShareContents=False, signingAuthorized=False, qualification=False))
                self.last = marker
        except (OSError, ValueError, KeyError, IndexError, TypeError):
            # This observer has no role in securing the authoritative journal.
            self.errors += 1
        if 'TB1CRA01' in tags:
            self.scope = None
