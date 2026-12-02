"""Review historical testnet-12 dedicated-holder recovery statements (TB1RCV01).

New public plans use tb1_common_recovery_request.py and ML-DSA-87.

All digests are canonical lowercase hex. Supply the stable native anchor and
the canonical public successor plan. No keys are needed.
"""
import argparse
import hashlib
import json
from fractions import Fraction
from pathlib import Path
import subprocess
import tempfile
import struct

GENESIS = 'a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23'
PREDECESSOR = 'd352aa5b91b37314bc090e4eae41d2e40c346a1223af980df986cd4cb5d5b5fa7393f018c7b0e4d6c87b5c05a80accc16da30b84abe4f15c85b18924b0e0999f'
DOMAIN = 'MISAKA/TB1/testnet12/rebootstrap/v1'
COMMON_RECOVERY_CONTEXT = 'MISAKA/TB1/testnet12/common-duty-rebootstrap/v2'
HOLDER_CONTEXT = 'MISAKA/TB1/testnet12/successor-holder/v1'


def digest(value, size):
    raw = bytes.fromhex(value)
    if len(raw) != size or raw.hex() != value or not any(raw):
        raise ValueError(f'expected a nonzero {size}-byte lowercase hex digest')
    return raw


def statement(genesis, ruleset, anchor, successor, rounds, valid_from, deadline):
    if successor == PREDECESSOR or not 0 <= valid_from < deadline < 2**64:
        raise ValueError('invalid successor or exclusive DAA interval')
    return b''.join((digest(genesis, 64), digest(ruleset, 32), bytes.fromhex(PREDECESSOR),
                     struct.pack('<Q', 1), digest(anchor, 64), digest(successor, 64),
                     digest(rounds, 64), struct.pack('<QQ', valid_from, deadline)))


def read_lease_terms(terms):
    if len(terms) != 2500:
        raise ValueError('expected canonical 2500-byte public lease terms')
    return (terms[:76], terms[140:2092],
            [terms[i:i + 64] for i in range(2092, 2284, 64)],
            [terms[i:i + 64] for i in range(2284, 2476, 64)],
            struct.unpack_from('<3Q', terms, 2476))


def lease_digest(terms):
    return hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-lease/v1' + terms).digest()


def public_plan(path, valid_from, deadline):
    """Encode public terms in native Borsh order; never read holder signing keys."""
    config = json.loads(path.read_bytes())
    if set(config) != {'suite', 'leaseTerms', 'rounds'} or not isinstance(config['leaseTerms'], list) or len(config['leaseTerms']) != 4:
        raise ValueError('expected suite, four ordered leaseTerms paths, and rounds')
    if set(config['rounds']) != {'EXEC', 'PANEL', 'ROLE'}:
        raise ValueError('expected EXEC, PANEL and ROLE schedules')
    rows = bytearray()
    earliest_release = 2**64
    last_deadline = 0
    for purpose in ('EXEC', 'PANEL', 'ROLE'):
        row = config['rounds'][purpose]
        if set(row) != {'vssAndFreezeBlue', 'releaseFromDaa', 'deadlineExclusiveDaa', 'freezePolicy'}:
            raise ValueError(f'incomplete or unknown {purpose} schedule fields')
        blue = row['vssAndFreezeBlue']
        start, end = row['releaseFromDaa'], row['deadlineExclusiveDaa']
        if len(blue) != 6 or any(type(n) is not int or not 0 <= n < 2**64 for n in [*blue, start, end]):
            raise ValueError(f'invalid {purpose} schedule coordinates')
        rows.extend(struct.pack('<8Q', *blue, start, end))
        rows.extend(digest(row['freezePolicy'], 64))
        earliest_release = min(earliest_release, start)
        last_deadline = max(last_deadline, end)
    opening = bytearray()
    lots, reservations = set(), set()
    canonical_terms = {}
    begin, stop = valid_from, min(deadline, earliest_release)
    for name in config['leaseTerms']:
        terms = (path.parent / name).read_bytes()
        lot, key, channels, seats, (amount, start, end) = read_lease_terms(terms)
        if (lot in lots or not any(lot[68:]) or not amount or start >= end or end < last_deadline
                or not all(map(any, channels + seats)) or len(set(channels)) != 3
                or len(set(seats)) != 3 or reservations.intersection(seats)):
            raise ValueError('lease collateral, period, communication keys or capacity reservations are incompatible')
        lots.add(lot)
        reservations.update(seats)
        begin, stop = max(begin, start), min(stop, end)
        lease = lease_digest(terms)
        canonical_terms[lease] = terms
        opening.extend(lease)
        opening.extend(key)
    if generation['commonRolesActivationDaa'] is not None:
        stop = min(stop, generation['commonRolesActivationDaa'])
    if begin >= stop:
        raise ValueError('no common inclusion DAA for certificate, leases and future releases')
    roster = hashlib.sha3_512(b'MISAKA/TB1/testnet12/successor-roster/v1' + opening).digest()
    return digest(config['suite'], 64) + roster + rows, bytes(opening), canonical_terms


def observe_timing(rpc, anchor=None):
    """Read a pinned selected-parent window; every interval uses header DAA and blue."""
    dag = rpc.call('getBlockDagInfo')
    if dag['network'] != 'testnet-12':
        raise ValueError('expected the public testnet-12 RPC')
    tip = cursor = anchor or dag['sink']
    rows = []
    for _ in range(193):
        block = rpc.call('getBlock', {'hash': cursor, 'includeTransactions': False})['block']
        h, v = block['header'], block['verboseData']
        if h['hash'] != cursor or v['hash'] != cursor or not v['isChainBlock']:
            raise ValueError('timing sample left the selected chain')
        rows.append((cursor, int(h['blueScore']), int(h['daaScore']), int(h['timestamp'])))
        cursor = v['selectedParentHash']
    # A tip advance is fine when the original tip is still selected.
    if not rpc.call('getBlock', {'hash': tip, 'includeTransactions': False})['block']['verboseData']['isChainBlock']:
        raise ValueError('timing anchor left the selected chain during sampling')
    if any(a[1] <= b[1] or a[2] < b[2] for a, b in zip(rows, rows[1:])):
        raise ValueError('nonmonotone timing sample')
    return rows


def review_recovery_generation(rpc, tip, tip_blue, tip_daa):
    response = rpc.call('getPalwFenceSchedule', {'view': 'tb1-committee', 'key': ''})
    if not response.get('available') or not response.get('found'):
        raise ValueError('TB1 committee state unavailable for recovery review')
    committee = json.loads(response['viewJson'])
    required = {'network', 'selectedTip', 'selectedTipBlueScore', 'nowDaa', 'initialRecovery', 'bootstrapPreparation', 'commonRolesActivationDaa'}
    missing = required.difference(committee)
    if missing:
        raise ValueError(f'committee RPC lacks recovery review fields: {", ".join(sorted(missing))}')
    if (committee['network'] != 'testnet-12' or committee['selectedTip'] != tip
            or int(committee['selectedTipBlueScore']) != tip_blue
            or int(committee['nowDaa']) != tip_daa or int(response['nowDaa']) != tip_daa):
        raise ValueError('committee and lease reviews require the same selected testnet-12 tip')
    if committee.get('tb1BootstrapPlanId') != PREDECESSOR:
        raise ValueError('original TB1 plan is not active at the lease review tip')
    for field in ('bootstrapPreparation', 'initialRecovery'):
        status = committee.get(field, {}).get('state')
        if status != 'absent':
            raise ValueError(f'{field} must be absent before first recovery, observed {status!r}')
    cut = committee['commonRolesActivationDaa']
    if cut is not None and (type(cut) is not int or not 0 <= cut < 2**64):
        raise ValueError('invalid common role activation DAA')
    return dict(predecessor=PREDECESSOR, preparation='absent', initialRecovery='absent', commonRolesActivationDaa=cut)


def review_stable_anchor(rpc, tip, tip_daa, anchor):
    response = rpc.call('getPalwFenceSchedule', {'view': 'tb1-recovery-anchor', 'key': f'{tip}/{anchor}'})
    if not response.get('available') or not response.get('found') or int(response['nowDaa']) != tip_daa:
        raise ValueError('no recovery anchor observation at the selected DAA')
    row = json.loads(response['viewJson'])
    if row.get('point') != tip or row.get('anchor') != anchor or row.get('stable') is not True:
        raise ValueError('signed anchor is not confirmed by the selected parent finality point')
    digest(row['parentFinalityPoint'], 64)
    return row


def review_registered_leases(rpc, leases, keys, schedules, valid_from, deadline, canonical_terms, anchor):
    dag = rpc.call('getBlockDagInfo')
    if dag['network'] != 'testnet-12':
        raise ValueError('expected the public testnet-12 RPC')
    tip = dag['sink']
    block = rpc.call('getBlock', {'hash': tip, 'includeTransactions': False})['block']
    header = block['header']
    if header['hash'] != tip or not block['verboseData']['isChainBlock']:
        raise ValueError('lease review tip is no longer selected')
    tip_blue, tip_daa = int(header['blueScore']), int(header['daaScore'])
    generation = review_recovery_generation(rpc, tip, tip_blue, tip_daa)
    anchor_review = review_stable_anchor(rpc, tip, tip_daa, anchor)
    # Inclusion must precede every exchange cut, and the candidate's blue
    # score is strictly greater than the selected parent's.
    if any(s['vssAndFreezeBlue'][0] <= tip_blue + 1 for s in schedules.values()):
        raise ValueError('no remaining inclusion block before all three exchange cuts')
    required_end = max(s['deadlineExclusiveDaa'] for s in schedules.values())
    stop = min(deadline, *(s['releaseFromDaa'] for s in schedules.values()))
    begin = valid_from
    reservations = set()
    lots = set()
    rows = []
    for slot, lease in enumerate(leases):
        lease_id = lease.hex()
        response = rpc.call('getPalwFenceSchedule', {'view': 'tb1-holder-lease', 'key': f'{tip}/{lease_id}'})
        if not response.get('available') or not response.get('found'):
            raise ValueError(f'selected ledger has no available registered lease for slot {slot} at {tip}')
        report = json.loads(response['viewJson'])
        row = report['lease']
        if (report['point'] != tip or int(response['nowDaa']) != tip_daa or row['id'] != lease_id or row['collateralBacked'] is not True
                or int(row['untilExclusiveDaa']) < required_end):
            raise ValueError(f'lease backing or coverage unavailable for slot {slot} at {tip}')
        terms = digest(row['leaseTermsHex'], 2500) if 'leaseTermsHex' in row else canonical_terms.get(lease)
        if terms is None:
            raise ValueError(f'lease terms unavailable at slot {slot}; supply --public-plan with the public lease files')
        lot, holder_key, channels, ordered, quantities = read_lease_terms(terms)
        if lot in lots or len(set(channels)) != 3 or any(not any(channel) for channel in channels):
            raise ValueError(f'duplicate lot or invalid communication keys at slot {slot}')
        lots.add(lot)
        reported = [digest(value, 64) for value in row['controlReservationIds']]
        if (lease_digest(terms) != lease or holder_key != keys[slot] or ordered != reported
                or quantities != tuple(int(row[field]) for field in ('amountSompi', 'fromDaa', 'untilExclusiveDaa'))):
            raise ValueError(f'lease preimage, holder key, ordered reservations or quantities differ at slot {slot}')
        ids = set(ordered)
        if len(ids) != 3 or any(not any(value) for value in ids) or ids & reservations:
            raise ValueError(f'conflicting control reservation IDs at slot {slot}')
        reservations.update(ids)
        begin = max(begin, int(response['nowDaa']), int(row['fromDaa']))
        rows.append(row)
    if generation['commonRolesActivationDaa'] is not None:
        stop = min(stop, generation['commonRolesActivationDaa'])
    if begin >= stop:
        raise ValueError('registered leases have no remaining common recovery interval')
    if rpc.call('getBlockDagInfo')['sink'] != tip:
        raise ValueError('selected tip advanced during lease review; repeat against current funding UTXOs')
    return dict(point=tip, blueScore=tip_blue, daa=tip_daa, recoveryGeneration=generation, stableAnchorReview=anchor_review,
                earliestCommonDaa=begin, untilExclusiveDaa=stop, leases=rows)


TESTNET12_BLOCK_MASS = 500_000
TRANSIENT_MASS_PER_BYTE = 4


# Stock testnet-12, one ML-DSA-87 input and one change output. The recorded
# 19,374-byte binding carrier had compute 37,575 and transient 107,460.
# MassCalculator charges 1 compute and 4 transient per added payload byte.
def carrier_load(count, size):
    compute_each = 18_201 + size
    transient_each = 29_964 + TRANSIENT_MASS_PER_BYTE * size
    per_block = min(TESTNET12_BLOCK_MASS // compute_each, TESTNET12_BLOCK_MASS // transient_each)
    return dict(records=count, payloadBytesPerRecord=size, computeMass=count * compute_each,
                transientMass=count * transient_each, minimumOtherwiseEmptyBlocks=(
                    (count + per_block - 1) // per_block if per_block else (0 if count == 0 else None)))


def peak_interval_load(windows):
    """Peak mandatory-window density for each resource separately.

    All intervals are [start, end); a stage contributes only when its entire
    signed inclusion window is contained. No guessed DAA/blue conversion.
    """
    peaks = {}
    for start in sorted({w['start'] for w in windows}):
        for end in sorted({w['end'] for w in windows if w['end'] > start}):
            inside = [w for w in windows if start <= w['start'] and w['end'] <= end]
            if not inside:
                continue
            for bound in ('minimum', 'maximum'):
                for dimension in ('computeMass', 'transientMass'):
                    mass = sum(w[bound][dimension] for w in inside)
                    density = Fraction(mass, end - start)
                    key = (bound, dimension)
                    if key not in peaks or density > peaks[key][0]:
                        peaks[key] = (density, dict(startInclusive=start, endExclusive=end,
                            totalMass=mass, ceilMassPerScore=-(-mass // (end - start)),
                            stages=[(w['purpose'], w['stage']) for w in inside]))
    return {bound: {dim: peaks[bound, dim][1] for dim in ('computeMass', 'transientMass')}
            for bound in ('minimum', 'maximum')}


def public_capacity_review(schedules, *, signature_bytes):
    """Count distinct public VSS records for the initial 4-holder, f=1 suite.

    Blue windows are (start, end]. Count each stage independently: a revealed
    seat cannot also attest consistency for the same dealer. These are bounds
    on canonical payloads, not transport retries or reserved block capacity.
    """
    n, field = 4, 66
    envelope = 8 + 64 + 64 + 4 + 4 + 1 + signature_bytes
    stages = (
        ('complaint', n * n * (n - 1), envelope + 4 + 2 * field),
        ('correction', n * n, envelope + 4 + 4 * field),
        ('consistent', n * n, envelope),
        ('ready', n * n, 8 + 4 + 64 + 4 + 4 + 64 + 64 + signature_bytes),
    )
    windows = []
    for purpose, schedule in schedules.items():
        cuts = schedule['vssAndFreezeBlue']
        for i, (stage, count, size) in enumerate(stages):
            windows.append(dict(purpose=purpose, stage=stage, afterBlue=cuts[i], throughBlue=cuts[i + 1],
                                maxDistinctRecords=count, payloadBytesPerRecord=size))
    # For every pair of signed boundaries, add all stage envelopes whose
    # entire inclusion window lies inside it. This accounts for competing
    # EXEC/PANEL/ROLE windows without spreading each load uniformly.
    peaks = []
    for start in sorted({w['afterBlue'] for w in windows}):
        for end in sorted({w['throughBlue'] for w in windows if w['throughBlue'] > start}):
            inside = [w for w in windows if start <= w['afterBlue'] and w['throughBlue'] <= end]
            if not inside:
                continue
            amount = sum(w['maxDistinctRecords'] * w['payloadBytesPerRecord'] for w in inside)
            peaks.append((amount, end - start, start, end, inside))
    amount, span, start, end, inside = max(peaks, key=lambda item: Fraction(item[0], item[1]))
    # TB1REL02: tag/count, then length-prefixed release messages and signatures.
    def batch_bytes(holders, dealers):
        message = 4 + 64 + 64 + 64 + 4 + 4 + dealers * (4 + field)
        return 8 + 4 + holders * (4 + message + signature_bytes)
    for window in windows:
        window['carrierLoadAtStageMinimum'] = carrier_load(9 if window['stage'] == 'ready' else 0, window['payloadBytesPerRecord'])
        window['carrierLoadAtStageMaximum'] = carrier_load(window['maxDistinctRecords'], window['payloadBytesPerRecord'])
    return dict(publicVssStageEnvelopes=windows,
                peakCombinedStageEnvelope=dict(afterBlue=start, throughBlue=end, payloadBytes=amount,
                    ceilBytesPerBlue=(amount + span - 1) // span,
                    stages=[(w['purpose'], w['stage']) for w in inside]),
                execOrPanelReleaseBatchPayloadBytes=dict(threeHoldersThreeDealers=batch_bytes(3, 3),
                                                        fourHoldersFourDealers=batch_bytes(4, 4)),
                minimumReadyCarrierLoadPerPurpose=carrier_load(3 * 3, stages[-1][2]),
                releaseBatchCarrierLoad=dict(threeHoldersThreeDealers=carrier_load(1, batch_bytes(3, 3)),
                                             fourHoldersFourDealers=carrier_load(1, batch_bytes(4, 4))),
                certificateReferencePayloadBytes=8 + 64 + 64,
                carrierLoadScope='one lifecycle payload per single-input single-change ML-DSA-87 transaction; '
                                 'stock testnet-12 compute and transient mass only; block counts are lower bounds, '
                                 'before other transactions, storage mass and protected Court capacity',
                scope='independent stage maxima may not be jointly reachable; public canonical payload sizes only; '
                      'excludes transaction overhead, private exchange, '
                      'retries, work, I/O, retained material and journal; blue scores may skip')


def publication_depths(rpc, tip):
    reply = rpc.call('getPalwFenceSchedule', {'view': 'pruned-storage', 'key': ''})
    if not reply.get('available') or not reply.get('found'):
        raise ValueError('selected node did not report its finality depth')
    view = json.loads(reply['viewJson'])
    depth = view.get('finalityDepth')
    if view.get('kind') != 'palwPrunedStorage' or type(depth) is not int or depth <= 0:
        raise ValueError('invalid finality depth in pruned-storage view')
    pruning_depth = view.get('pruningDepth')
    if type(pruning_depth) is not int or pruning_depth <= 0:
        raise ValueError('invalid pruning depth in pruned-storage view')
    def header(block):
        result = rpc.call('getBlock', {'hash': block, 'includeTransactions': False})['block']['header']
        if result['hash'] != block:
            raise ValueError('wrong header in pruning point observation')
        return result
    head = header(tip[0])
    pruning = header(head['pruningPoint'])
    blue, daa = int(pruning['blueScore']), int(pruning['daaScore'])
    if not 0 <= blue <= tip[1] or not 0 <= daa <= tip[2]:
        raise ValueError('pruning point exceeds its referencing header')
    return dict(finalityDepth=depth, pruningDepth=pruning_depth, tip=tip[0], pruningPoint=pruning['hash'],
                pruningBlue=blue, pruningDaa=daa, observedBlueLag=tip[1] - blue, observedDaaLag=tip[2] - daa)


def nonempty_panel_timing(tip, exec_freeze, panel_freeze, release_daa, lag, slow_rate):
    from fractions import Fraction
    from math import ceil
    # The selected observation parent precedes the release batch, its
    # certificate, the admitted Original and finally the PANEL close.
    # Scores can skip, so four blue steps bound only these inclusion events.
    observation_blue = exec_freeze + lag
    release_distance = max(0, release_daa - tip[2])
    # At a zero observed DAA rate there is no finite extrapolation for a
    # future DAA boundary. Keep the pruning-only margin visible in that case.
    release_blue = tip[1] if release_distance == 0 else (
        tip[1] + ceil(Fraction(release_distance, 1) / slow_rate) if slow_rate > 0 else None)
    panel_estimate = None if release_blue is None else max(observation_blue + 1, release_blue) + 3
    return dict(
        execFreezeBlue=exec_freeze, panelFreezeBlue=panel_freeze,
        blueStepsAfterPruningCatchupBeforePanel=panel_freeze - observation_blue,
        minimumSubsequentInclusions=4, estimatedExecReleaseOpeningBlue=release_blue,
        estimatedEarliestNonemptyPanelBlue=panel_estimate,
        estimatedExtraBlueForDeliveryInferenceAndInclusion=None if panel_estimate is None else panel_freeze - panel_estimate,
    )


def timing_windows(rows):
    stride = (len(rows) - 1) // 3
    windows = []
    for i in range(0, 3 * stride, stride):
        newer, older = rows[i], rows[i + stride]
        blue, daa = newer[1] - older[1], newer[2] - older[2]
        windows.append(dict(first=older[0], last=newer[0], deltaBlue=blue, deltaDaa=daa,
                            headerTimeDeltaMs=newer[3] - older[3]))
    return windows


def timing_review(rows, schedules, depths):
    finality_depth = depths['finalityDepth']
    from fractions import Fraction
    from math import ceil
    tip, oldest = rows[0], rows[-1]
    windows = timing_windows(rows)
    rates = [Fraction(w['deltaDaa'], w['deltaBlue']) for w in windows]
    projections = {}
    for purpose, schedule in schedules.items():
        phases = {}
        names = ('exchange', 'complaint', 'reveal', 'consistent', 'ready', 'freeze')
        if len(schedule['vssAndFreezeBlue']) != len(names):
            raise ValueError('expected six TB1 blue cuts')
        for phase, blue in zip(names, schedule['vssAndFreezeBlue']):
            distance = blue - tip[1]
            estimate = tip[2] + ceil(distance * max(rates)) if distance >= 0 else None
            phases[phase] = dict(blue=blue, estimatedDaa=estimate)
        estimate = phases['freeze']['estimatedDaa']
        # The exchange worker waits for the authorization block itself to be
        # finalized. This nominal margin starts at the observation tip. Later
        # inclusion, virtual-vs-tip blue differences and transport consume or
        # shift the available window. Only the native ancestry check opens it.
        margin = phases['exchange']['blue'] - tip[1] - finality_depth
        projections[purpose] = dict(phases=phases, exchangeBlueMarginAfterOneFinalityDepthFromTip=margin,
                                    releaseFromDaa=schedule['releaseFromDaa'],
                                    daaBeforeRelease=schedule['releaseFromDaa'] - estimate if estimate is not None else None)
        # The existing EXEC/PANEL verifier checks the close against the batch
        # parent's pruning point and then checks its settlement snapshot.
        if purpose in ('EXEC', 'PANEL') and estimate is not None:
            lag = max(depths['pruningDepth'], depths['observedBlueLag'])
            elapsed_blue = phases['freeze']['blue'] - tip[1] + lag
            pruning_daa = tip[2] + ceil(elapsed_blue * max(rates))
            publication_daa = max(pruning_daa, schedule['releaseFromDaa'])
            projections[purpose]['pruningCatchupEstimateDaa'] = pruning_daa
            projections[purpose]['estimatedRemainingDaaForBatchAndCertificate'] = schedule['deadlineExclusiveDaa'] - publication_daa
    original_window = nonempty_panel_timing(tip, schedules['EXEC']['vssAndFreezeBlue'][5],
        schedules['PANEL']['vssAndFreezeBlue'][5], schedules['EXEC']['releaseFromDaa'],
        max(depths['pruningDepth'], depths['observedBlueLag']), min(rates))
    return dict(tip=tip[0], blue=tip[1], daa=tip[2], intervals=len(rows) - 1,
                skippedBlueScores=tip[1] - oldest[1] - len(rows) + 1,
                windows=windows, execToNonemptyPanel=original_window, observedPublicationDepths=depths, holderExchangeFinalityDepth=finality_depth, estimateUsingHighestObservedDaaPerBlue=projections)


KEY_BOUND_RECOVERY_CONTEXT = 'MISAKA/TB1/testnet12/common-duty-rebootstrap/v3'


def verify_detached(openssl, key, signature, message, context):
    """Check a reviewed seat's pure ML-DSA signature with its protocol context."""
    # DER SubjectPublicKeyInfo for ML-DSA-65/87, with absent parameters.
    formats = {HOLDER_CONTEXT: (1952, 3309, '308207b2300b0609608648016503040312038207a100'),
               DOMAIN: (2592, 4627, '30820a32300b060960864801650304031303820a2100')}
    formats[COMMON_RECOVERY_CONTEXT] = formats[DOMAIN]
    formats[KEY_BOUND_RECOVERY_CONTEXT] = formats[DOMAIN]
    key_size, sig_size, prefix = formats[context]
    if len(key) != key_size or len(signature) != sig_size:
        raise ValueError('invalid ML-DSA public key or signature length')
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        (tmp / 'key.der').write_bytes(bytes.fromhex(prefix) + key)
        (tmp / 'signature').write_bytes(signature)
        (tmp / 'message').write_bytes(message)
        result = subprocess.run([openssl, 'pkeyutl', '-verify', '-rawin', '-pubin', '-keyform', 'DER',
                                 '-inkey', 'key.der', '-sigfile', 'signature', '-in', 'message',
                                 '-pkeyopt', 'context-string:' + context], cwd=tmp, capture_output=True)
        if result.returncode:
            raise ValueError('ML-DSA signature verification failed (requires OpenSSL with ML-DSA and context-string)')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path, help='published old committee manifest')
    for name in ('ruleset', 'anchor'):
        parser.add_argument('--' + name, required=True)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--public-plan', type=Path, help='JSON with suite, four ordered leaseTerms paths relative to the JSON, and rounds keyed by EXEC/PANEL/ROLE using the review output field names')
    source.add_argument('--plan', type=Path, help='512-byte canonical successor plan')
    parser.add_argument('--roster', type=Path, help='four ordered lease digest and ML-DSA-65 key pairs')
    parser.add_argument('--holder-proofs', type=Path, help='four detached ML-DSA-65 signatures in seat order')
    parser.add_argument('--valid-from', type=int, required=True)
    parser.add_argument('--deadline', type=int, required=True)
    parser.add_argument('--signature', action='append', default=[], metavar='SEAT=FILE',
                        help='detached ML-DSA-87 signature for this statement, seats 0 through 3')
    parser.add_argument('--signing-packet-out', type=Path,
                        help='export packet bound to --lease-rpc-port selected tip; include --holder-proofs for original seat authorization')
    parser.add_argument('--openssl', default='openssl', help='OpenSSL with ML-DSA-65/87 for detached signature verification')
    parser.add_argument('--carrier-out', type=Path, help='assemble signed lifecycle payload in a new file')
    parser.add_argument('--timing-rpc-port', type=int,
                        help='sample a local testnet-12 wRPC JSON listener (or SSH forward) for the unsigned timing review')
    parser.add_argument('--lease-rpc-port', type=int,
                        help='verify all four registered lease IDs, bond lots and funding UTXOs at the same testnet-12 tip')
    args = parser.parse_args()
    if bool(args.signature) != bool(args.carrier_out):
        parser.error('--signature and --carrier-out must be supplied together')
    manifest = json.loads(args.manifest.read_bytes())
    plan = bytes.fromhex(manifest['planBorshHex'])
    actual = hashlib.sha3_512(b'MISAKA/private/TB1/isolated-bootstrap/v1' + plan).hexdigest()
    if len(plan) != 10520 or actual != PREDECESSOR or manifest['planId'] != actual:
        parser.error('manifest differs from the testnet-12 recovery predecessor')
    # Five VSS blue cuts precede the two bootstrap round triples. Native
    # verification requires the certificate interval to start after preparation.
    old_exec_release, = struct.unpack_from('<Q', plan, 64 + 4 * 2592 + 5 * 8 + 8)
    if args.valid_from < old_exec_release:
        parser.error('recovery interval opens before original EXEC preparation expires')
    if bool(args.plan) != bool(args.roster):
        parser.error('--plan requires --roster; --public-plan derives its own roster')
    canonical_terms = {}
    if args.public_plan:
        try:
            successor_plan, opening, canonical_terms = public_plan(args.public_plan, args.valid_from, args.deadline)
        except (ValueError, TypeError, OSError) as error:
            parser.error(str(error))
    else:
        successor_plan, opening = args.plan.read_bytes(), args.roster.read_bytes()
    if len(successor_plan) != 512:
        parser.error('expected suite and roster roots, followed by EXEC, PANEL and ROLE rows')
    suite, roster = successor_plan[:64], successor_plan[64:128]
    rows = successor_plan[128:]
    if not any(suite) or not any(roster):
        parser.error('missing suite or roster')
    if len(opening) != 8064 or hashlib.sha3_512(b'MISAKA/TB1/testnet12/successor-roster/v1' + opening).digest() != roster:
        parser.error('successor roster opening differs from plan')
    leases, keys = [], []
    for offset in range(0, len(opening), 2016):
        lease, key = opening[offset:offset + 64], opening[offset + 64:offset + 2016]
        if not any(lease) or not any(key) or lease in leases or key in keys:
            parser.error('invalid or duplicate successor seat')
        leases.append(lease)
        keys.append(key)
    review = {}
    for index, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        blue_and_daa = struct.unpack_from('<8Q', rows, index * 128)
        policy = rows[index * 128 + 64:(index + 1) * 128]
        blue = blue_and_daa[:6]
        start, end = blue_and_daa[6:]
        if not any(policy) or any(a >= b for a, b in zip(blue, blue[1:])) or start >= end:
            parser.error(f'invalid {purpose} schedule')
        review[purpose] = dict(vssAndFreezeBlue=blue, releaseFromDaa=start,
                               deadlineExclusiveDaa=end, freezePolicy=policy.hex())
    if (review['EXEC']['vssAndFreezeBlue'][-1] >= review['PANEL']['vssAndFreezeBlue'][-1]
            or review['EXEC']['releaseFromDaa'] >= review['PANEL']['releaseFromDaa']):
        parser.error('PANEL must follow EXEC freeze and release opening')
    panel_policy = hashlib.sha3_512(b'MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1'
                                    + struct.pack('>I', 1)).hexdigest()
    if review['PANEL']['freezePolicy'] != panel_policy:
        parser.error(f'PANEL freezePolicy must commit the one-seat G14 replay policy: {panel_policy}')
    if args.valid_from >= min(round_['releaseFromDaa'] for round_ in review.values()):
        parser.error('no recovery inclusion DAA before all three release openings')
    last_ready = max(review[purpose]['vssAndFreezeBlue'][4] for purpose in ('EXEC', 'PANEL'))
    if review['EXEC']['vssAndFreezeBlue'][5] - last_ready < 2:
        parser.error('no joint preparation block between both Ready cuts and EXEC freeze')
    successor = hashlib.sha3_512(b'MISAKA/TB1/testnet12/successor/v1' + successor_plan).hexdigest()
    rounds = hashlib.sha3_512(b'MISAKA/TB1/testnet12/rounds/v1' + rows).hexdigest()
    body = statement(GENESIS, args.ruleset, args.anchor, successor, rounds,
                     args.valid_from, args.deadline)
    round_refs = {}
    for logical_round, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        name = purpose.encode('ascii')
        preimage = b''.join((b'MISAKA/TB1/testnet12/successor-round/v1',
                             bytes.fromhex(GENESIS), digest(args.ruleset, 32), suite,
                             struct.pack('<QB', 1, len(name)), name, struct.pack('<Q', logical_round),
                             roster, bytes.fromhex(successor)))
        round_refs[purpose] = hashlib.sha3_512(preimage).hexdigest()
    timing = None
    if args.timing_rpc_port is not None:
        from misaka_wrpc_json import WsRpc
        rpc = WsRpc(port=args.timing_rpc_port, timeout=10)
        try:
            samples = observe_timing(rpc)
            timing = timing_review(samples, review, publication_depths(rpc, samples[0]))
        finally:
            rpc.close()
    registered = None
    if args.lease_rpc_port is not None:
        from misaka_wrpc_json import WsRpc
        rpc = WsRpc(port=args.lease_rpc_port, timeout=10)
        try:
            registered = review_registered_leases(rpc, leases, keys, review, args.valid_from, args.deadline, canonical_terms, args.anchor)
        finally:
            rpc.close()
    if args.carrier_out and (args.holder_proofs is None or args.signing_packet_out):
        parser.error('--carrier-out requires --holder-proofs and is separate from packet export')
    if args.signing_packet_out and registered is None:
        parser.error('--signing-packet-out requires --lease-rpc-port')
    proofs = b''
    if args.holder_proofs:
        proofs = args.holder_proofs.read_bytes()
        if len(proofs) != 4 * 3309:
            parser.error('expected four detached ML-DSA-65 signatures')
        for slot, key in enumerate(keys):
            try:
                verify_detached(args.openssl, key, proofs[slot*3309:(slot+1)*3309], body + bytes([slot]), HOLDER_CONTEXT)
            except (ValueError, OSError) as error:
                parser.error(f'successor holder {slot}: {error}')
    if args.signing_packet_out:
        with args.signing_packet_out.open('xb') as output:
            output.write(bytes.fromhex(registered['point']) + body + successor_plan + plan + opening + proofs)
    if args.carrier_out:
        votes = {}
        for item in args.signature:
            seat, separator, path = item.partition('=')
            if not separator or seat not in ('0', '1', '2', '3') or seat in votes:
                parser.error('expected distinct seat numbers 0 through 3, as SEAT=FILE')
            signature = Path(path).read_bytes()
            if len(signature) != 4627:
                parser.error(f'invalid signature length for seat {seat}')
            offset = 64 + int(seat) * 2592
            try:
                verify_detached(args.openssl, plan[offset:offset+2592], signature, body, DOMAIN)
            except (ValueError, OSError) as error:
                parser.error(f'original seat {seat}: {error}')
            votes[seat] = bytes([int(seat)]) + signature
        if len(votes) < 3:
            parser.error('at least three detached signatures are required')
        payload = b'TB1RCV01' + body + successor_plan + plan + opening + proofs + b''.join(votes[k] for k in sorted(votes))
        with args.carrier_out.open('xb') as output:
            output.write(payload)
    print(json.dumps(dict(context=DOMAIN, genesis=GENESIS, ruleset=args.ruleset, stableAnchor=args.anchor,
                          validFromDaa=args.valid_from, deadlineExclusiveDaa=args.deadline,
                          predecessor=PREDECESSOR, generation=1, requiredRecoverySignatures=3,
                          recoveryKeySha3_512=[hashlib.sha3_512(plan[64+i*2592:64+(i+1)*2592]).hexdigest() for i in range(4)],
                          suite=suite.hex(), roster=roster.hex(),
                          successor=successor, roundsCommitment=rounds, rounds=review, roundRefs=round_refs,
                          selectedChainTimingReview=timing, selectedLeaseReview=registered,
                          publicCapacityReview=public_capacity_review(review, signature_bytes=3309),
                          holderContext=HOLDER_CONTEXT,
                          holders=[dict(slot=i, lease=lease.hex(), keySha3_512=hashlib.sha3_512(keys[i]).hexdigest(),
                                        messageHex=(body + bytes([i])).hex()) for i, lease in enumerate(leases)],
                          jointReadyPayloadHex=(b'TB1JRD01' + bytes.fromhex(successor)).hex(),
                          unsignedStatementHex=body.hex(),
                          sha3_512=hashlib.sha3_512(body).hexdigest()), indent=2))


if __name__ == '__main__':
    main()
