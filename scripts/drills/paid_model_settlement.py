"""Read-only reward inspection of a named paid Devnet award pair per model.

Call at a stable four-peer point. The existing native inspector authenticates
signed jobs and selected receipts. The award report nominates claim IDs only.
A matched settlement cannot attest to other jobs or to unattended operation.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
import os
import selectors
import time
from pathlib import Path
import subprocess

from misaka_wrpc_json import PaidPeerRpc
from paid_autonomous_four import checked_file, journal_digest, prepare, publish_review, read, required_pairs
from paid_model_admission_fleet import BASE, TipMoved, pin
from palw_fleet_pin import selected
from protected_claim_observation import hash64, require, unsigned


# A single live receipt must fit in the existing observation budget.
OBSERVATION_LIMIT = 16 << 20


class ReceiptTooLarge(ValueError):
    pass


class NativeReadFailed(ValueError):
    pass


class RewardTipMoved(TipMoved):
    """Only the native final selected-tip check may trigger the existing short retry."""


class RewardProfileMismatch(NativeReadFailed):
    pass


class RewardAuthorityMismatch(NativeReadFailed):
    pass


class RewardPeerMismatch(NativeReadFailed):
    pass


# Exact CLI errors only. Never return or record stderr, command lines or arbitrary
# exception text. Mixed/oversized diagnostics and other exit codes stay generic.
def native_failure(status, diagnostic):
    if status == 1:
        for message, category in (
            ('selected tip changed during paid reward confirmation', RewardTipMoved),
            ('paid reward endpoint differs from the reviewed observer', RewardPeerMismatch),
            ('node has no UTXO index (start it with --utxoindex)', RewardProfileMismatch),
            ('paid operation requires a synchronized node', RewardProfileMismatch),
            ('reward inspection differs from the retained miner series authority', RewardAuthorityMismatch),
            ('paid reward view differs from the authorized genesis', RewardProfileMismatch),
            ('running node and paid operation use different consensus profiles; check --override-params-file',
             RewardProfileMismatch),
            ('running node and paid operation use different isolated GC2 profiles; check --gc2-isolated-profile',
             RewardProfileMismatch),
        ):
            doc = dict(ok=False, error=message, exitCode=1)
            if diagnostic == f'error: {message}\n'.encode():
                return category
            for sort in (False, True):
                if diagnostic == (json.dumps(doc, sort_keys=sort, separators=(',', ':')) + '\n').encode():
                    return category
    return NativeReadFailed


def receipt_bytes(proc, *, limit=OBSERVATION_LIMIT, timeout=120):
    """Read a child pipe without buffering unlimited output or waiting past EOF forever."""
    end = time.monotonic() + timeout
    result = bytearray()
    diagnostic = bytearray()
    try:
        with selectors.DefaultSelector() as ready:
            ready.register(proc.stdout, selectors.EVENT_READ)
            if proc.stderr is not None:
                ready.register(proc.stderr, selectors.EVENT_READ)
            while ready.get_map():
                remaining = end - time.monotonic()
                if remaining <= 0 or not (events := ready.select(remaining)):
                    raise TimeoutError('reward observation timed out')
                for key, _ in events:
                    chunk = os.read(key.fd, 65536)
                    if not chunk:
                        ready.unregister(key.fd)
                    elif key.fileobj is proc.stderr:
                        # Drain even after overflow so a noisy child cannot block stdout.
                        if diagnostic is not None:
                            if len(diagnostic) + len(chunk) > 4096:
                                diagnostic = None
                            else:
                                diagnostic.extend(chunk)
                    elif len(result) + len(chunk) > limit:
                        raise ReceiptTooLarge('reward observation exceeds recording budget')
                    else:
                        result.extend(chunk)
        try:
            status = proc.wait(timeout=max(0, end-time.monotonic()))
        except subprocess.TimeoutExpired:
            raise TimeoutError('reward observation timed out') from None
        if status != 0:
            failure = native_failure(status, diagnostic) if not result else NativeReadFailed
            raise failure('native reward inspection failed')
        return result
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        proc.stdout.close()
        if proc.stderr is not None:
            proc.stderr.close()


def inspect_bytes(argv):
    return receipt_bytes(subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                          stderr=subprocess.PIPE))


def amount(raw, bits=128):
    require(isinstance(raw, str) and 0 < len(raw) <= 39 and raw.isascii() and raw.isdecimal()
            and str(int(raw)) == raw, 'expected canonical decimal amount')
    return unsigned(int(raw), bits)


def individual_assignments(series, jobs):
    entries = json.loads(series)['assignments']
    require(isinstance(entries, list) and len(entries) == len(jobs), 'different series length')
    result = set()
    for index, (entry, job) in enumerate(zip(entries, jobs, strict=True)):
        shared = entry.get('shared_exec', False)
        require(type(shared) is bool and unsigned(job['index']) == index, 'invalid EXEC sharing mode or order')
        if not shared and 'claim' in job:
            result.add(hash64(job['claim']))
    return result


def check_claim_status(job, claim, parent_daa):
    """Shared by the live series observation and the stopped pair replay."""
    status = job['status']
    require(status in ('awaitingOriginal', 'awaitingAward', 'awarded', 'unawardedReservationReleased'),
            'unknown native Claim status')
    if status != 'awarded':
        require(not any(k in claim for k in ('awardBlock', 'awardSompi', 'gc2Reward', 'gc2Settlement')),
                'unawarded Claim carries award data')
    if status == 'unawardedReservationReleased':
        require(hash64(claim.get('reservation')) == hash64(job.get('reservation'))
                and amount(claim.get('expiresAt'), 64) <= parent_daa,
                'unawarded release differs from reservation or selected parent DAA')
        amount(claim.get('releasedSompi'), 64)
    else:
        require('releasedSompi' not in claim and 'expiresAt' not in claim,
                'unexpected release for pending or awarded Claim')


def compare_award(job, claim, award, parent_daa, *, seen, individual=True):
    """Check continuity through economic maturity, preserving pending statuses."""
    record_award(seen, award)
    key = hash64(award['claim'])
    require(job['claim'] == claim['claim'] == key and job['status'] == claim['status'],
            'selected Claim or worker status differs')
    require(unsigned(job['slot']) == unsigned(award['slot']) and all(
        hash64(job[a]) == hash64(award[b]) for a, b in (
            ('close', 'execClose'), ('reservation', 'reservation'), ('certificate', 'execCertificate'))),
        'different selected EXEC, slot, certificate or reservation')
    # The stopped two-job Individual review and the live inspector both
    # compare full carrier transaction hashes (not txids or slot guards).
    # A shared EXEC may instead rewrap the miner's signed slot.
    if individual:
        require(hash64(job.get('registrationTxHash')) == hash64(award.get('registrationTx')),
                'different Individual EXEC registration transaction')
    check_claim_status(job, claim, parent_daa)
    if claim['status'] != 'awarded':
        return dict(claim=key, status=claim['status'], settled=False)
    execution = claim['gc2Execution']
    require(isinstance(execution, dict) and hash64(claim['originalBlock']) == hash64(award['original'])
            and hash64(claim['awardBlock']) == hash64(award['award'])
            and amount(execution['finalDaa'], 64) == unsigned(award['finalDaa'])
            and all(hash64(execution[a]) == hash64(award[b]) for a, b in (
                ('modelClass', 'model'), ('canonicalAttempt', 'canonicalAttempt'), ('workKey', 'work'),
                ('g14Block', 'approval'),
                ('finalMarker', 'finalMarker'), ('modelRoot', 'inventory'), ('decoder', 'descriptor'))),
            'award differs from the original GC2 model, attempt, G14 or Final')
    hash64(execution['executionContext'])
    reward = claim['gc2Reward']
    status = reward['status']
    report = dict(claim=key, status=status, settled=False, final=execution['finalMarker'],
                  original=claim['originalBlock'], award=claim['awardBlock'])
    if status != 'marketFilled':
        return report
    settlement = claim['gc2Settlement']
    require(settlement['ticketConsumed'] is True and hash64(settlement['sourceBlock']) == hash64(award['source'])
            and hash64(settlement['marketTerminalBlock']) == hash64(claim['marketTerminal'])
            and unsigned(award['awardDaa']) <= amount(settlement['maturityDaa'], 64) <= parent_daa
            and amount(claim['awardSompi'], 64) == unsigned(award['economics']['coinbase']) > 0,
            'missing consumption or inconsistent maturity, source or award')
    # CertificationSubject binds the Original, canonical attempt and work.
    # Different awards cannot share a selected certificate, even across series.
    certificate = hash64(reward['certificateId'])
    certificates = seen.setdefault('certificate', set())
    require(certificate not in certificates, 'duplicate GC2 reward certificate')
    certificates.add(certificate)
    require(reward.get('workerBurnedSompi') is None, 'filled reward also records a forfeiture')
    hash64(settlement['maturityBlock'])
    economics = award['economics']
    # Mirror AwardReceipt::check_conservation for this single-model source.
    # The miner leg receives the integer residue of the nominal budget.
    coinbase, purchase, lp_cash, panel, bft = (
        unsigned(economics.get(k)) for k in ('coinbase', 'purchase', 'lpCash', 'panelSompi', 'bftSompi'))
    market = purchase + lp_cash
    require(0 < lp_cash == coinbase // 5 and purchase >= lp_cash and panel == bft == coinbase // 20
            and market + panel + bft == coinbase, 'unbalanced nominal award source')
    require(amount(settlement['marketReserveDebitSompi'], 64) == market,
            'reserve debit differs from selected market legs')
    # marketFilled here is deferred custody. The original LockedAward
    # reserves the output remainder and always pays the Panel share. The
    # overlap-time bftPaid flag cannot predict the later service plan.
    custody = economics.get('custody')
    require(isinstance(custody, dict) and unsigned(custody.get('fundedRewardSompi')) == coinbase
            and coinbase + unsigned(custody.get('outputRemainderSompi')) == unsigned(award.get('sourceValue')),
            'issued source differs from original custody')
    debit = settlement['serviceDebitSompi']
    service = 0 if debit is None else amount(debit, 64)
    require((debit is None or service > 0) and service in (panel, panel + bft),
            'service debit differs from original source allocation')
    position = settlement['position']
    atoms, lp, gross = (amount(settlement[k]) for k in ('minerAtoms', 'lpAtoms', 'grossAtoms'))
    require(atoms == amount(claim['positionAtoms']) > 0 and atoms + lp == gross
            and lp == gross * lp_cash // purchase > 0, 'POSITION allocation differs from selected credit')
    # The native custody reader verifies the original service plan and
    # debits. An observed balance may include earlier credits and later trades.
    if position is not None:
        require(amount(position['ownerAtoms']) <= amount(position['holderAtoms'])
                and amount(position['issuedAtoms']) == sum(amount(position[k]) for k in
                                                           ('inventoryAtoms', 'holderAtoms', 'retiredAtoms')),
                'current POSITION supply differs')
    return dict(report, settled=True, certificate=certificate, settlement=settlement,
                currentHoldings='OBSERVED' if position is not None else 'UNOBSERVED',
                payout=claim['payout'], positionAtoms=atoms)


def checked_parent_daa(checkpoint, quote):
    # The selected child commits the parent's state. Equal DAA scores are legal.
    parent = unsigned(checkpoint['parentDaa'])
    require(parent <= unsigned(checkpoint['daa']) and amount(quote['stateParentDaa'], 64) == parent,
            'reward parent DAA differs from selected carriage')
    return parent


def checked_series(snapshot, runs):
    """runs contains (journal digest, authorized model sequence, four native quotes)."""
    cp = snapshot['checkpoint']
    peers = {n['peer'] for n in snapshot['nodes']}
    require(len(peers) == len(snapshot['nodes']) == 4 and all(isinstance(p, str) and p for p in peers) and runs,
            'expected four observers and miner series')
    retained, manifests = {}, set()
    for digest, models, quotes in runs:
        require(hash64(digest) not in manifests and len(quotes) == 4
                and len({json.dumps(q, sort_keys=True, allow_nan=False) for q in quotes}) == 1,
                'repeated series or different four-peer reward views')
        manifests.add(digest)
        q = quotes[0]
        require(q['profileChecked'] is True and q['seriesAuthorityPresent'] is True and q['seriesManifest'] == digest
                and all(hash64(q[a]) == hash64(cp[b]) for a, b in (
                    ('genesis', 'genesis'), ('sink', 'block'), ('stateRoot', 'palwCommitment'),
                    ('innerStateRoot', 'parentStateRoot'), ('stateParent', 'parent'))),
                'reward read differs from pinned state or series')
        parent_daa = checked_parent_daa(cp, q)
        require(len(q['seriesJobs']) == len(models), 'incomplete series job inventory')
        by_id = {hash64(c['claim']): c for c in q['claims']}
        require(len(by_id) == len(q['claims']), 'duplicate Claim within one series')
        for index, job in enumerate(q['seriesJobs']):
            require(unsigned(job['index']) == index, 'missing or reordered series job')
            if 'claim' not in job:
                require(job['status'] in ('missingOriginal', 'missRecorded', 'expiryRecorded'), 'missing series Claim')
                continue
            key = hash64(job['claim'])
            require(key in by_id and key not in retained, 'repeated or missing authorized Claim')
            claim = by_id.pop(key)
            require(job['status'] == claim['status'], 'selected Claim status differs from series job')
            check_claim_status(job, claim, parent_daa)
            execution = claim.get('gc2Execution')
            if execution is not None:
                require(hash64(execution['modelClass']) == models[index], 'claim belongs to another model')
            retained[key] = models[index], job, claim, parent_daa
        require(not by_id, 'unassigned Claim in reward view')
    return cp, peers, retained


def observe_series(snapshot, runs):
    # One loss makes an award pair impossible. Preserve the live native
    # receipts for every authorized job without attesting to a settlement.
    cp, peers, retained = checked_series(snapshot, runs)
    models = {hash64(model) for _, series, _ in runs for model in series}
    require(len(models) == 1 and BASE not in models, 'expected one paid model')
    # A mixed run never reaches the two-award reviewer. Keep its selected
    # results in job order. The native miss/expiry labels describe local
    # files only, and missingOriginal is not evidence of a draw.
    counts = dict.fromkeys(('missingOriginal', 'missRecorded', 'expiryRecorded', 'awaitingOriginal',
                            'awaitingAward', 'unawardedReservationReleased', 'awarded'), 0)
    outcomes = []
    reservations = set()
    for series, _, quotes in runs:
        for job in quotes[0]['seriesJobs']:
            status = job['status']
            counts[status] += 1
            row = dict(series=series, index=job['index'], status=status)
            if 'claim' in job:
                claim = retained[job['claim']][2]
                reservation = hash64(job['reservation'])
                require(reservation not in reservations, 'repeated reservation in series observations')
                reservations.add(reservation)
                row.update(claim=job['claim'], reservation=reservation, slot=unsigned(job['slot']))
                if status != 'awaitingOriginal':
                    row['originalBlock'] = hash64(claim['originalBlock'])
                if status == 'awarded':
                    row.update(awardBlock=hash64(claim['awardBlock']), awardSompi=claim['awardSompi'],
                               rewardStatus=(claim.get('gc2Reward') or {}).get('status'))
                    amount(row['awardSompi'], 64)
                elif status == 'unawardedReservationReleased':
                    row.update(expiresAt=claim['expiresAt'], releasedSompi=claim['releasedSompi'])
            outcomes.append(row)
    return dict(scope='SINGLE_MODEL_SERIES_OBSERVATION_ONLY', qualification=False, checkpoint=cp,
                peerIds=sorted(peers), authorizedModel=models.pop(), observedClaims=sorted(retained),
                jobOutcomes=outcomes, jobStatusCounts=counts,
                awardReview='NOT_CHECKED', settlement='NOT_CHECKED', unattended='NOT_CHECKED')


def record_award(seen, award):
    """Reject repeated funding or work across all pairs in one review."""
    for field in ('claim', 'canonicalAttempt', 'reservation', 'work', 'source', 'award', 'outpoint'):
        value = award[field]
        identity = ((hash64(value['transactionId']), unsigned(value['index'], 32))
                    if field == 'outpoint' else hash64(value))
        values = seen.setdefault(field, set())
        require(identity not in values, f'duplicate award {field}')
        values.add(identity)


def reconcile(snapshot, runs, reviews, *, same_session=False, individual_jobs=()):
    require(reviews and BASE not in reviews, 'expected named paid models')
    cp, peers, retained = checked_series(snapshot, runs)
    if same_session and len(runs) == len(reviews) == 1:
        jobs = runs[0][2][0]['seriesJobs']
        if len(jobs) == 2:
            pair = next(iter(reviews.values()))['evidence']
            require([j.get('claim') for j in jobs] == [pair[k]['claim'] for k in ('first', 'second')],
                    'award order differs from authorized job sequence')
    result, review_peers = {}, {}
    # Mirror continuous_awards::capture. Ticket consumption belongs to the
    # reservation, attempt and work. The numeric draw alone is not its ID.
    seen = {}
    for model, review in reviews.items():
        e = review['evidence']
        prior = {p['node'] for p in review['peers']}
        require(review['outcome'] == 'four_node_award_overlap' and e['genesis'] == cp['genesis']
                and len(review['peers']) == len(prior) == 4 and all(isinstance(k, str) and k for k in prior),
                'award review belongs to another ledger or lacks four distinct observers')
        require(not same_session or prior == peers, 'award and settlement observers differ during the live session')
        review_peers[model] = dict(peerIds=sorted(prior), samePeerSet=prior == peers)
        pair = []
        for name in ('first', 'second'):
            a = e[name]
            key = hash64(a['claim'])
            require(key in retained and retained[key][0] == a['model'] == hash64(model),
                    'award not bound to a distinct authorized job of this model')
            _, job, claim, parent_daa = retained[key]
            pair.append(compare_award(job, claim, a, parent_daa, seen=seen, individual=key in individual_jobs))
        require(e['first']['execClose'] != e['second']['execClose']
                and unsigned(e['first']['awardBlue']) < unsigned(e['second']['awardBlue']),
                'expected successive award blocks and distinct EXECs')
        result[model] = pair
    return dict(scope='REVIEWED_GC2_AWARD_SETTLEMENTS_ONLY', qualification=False, checkpoint=cp,
                peerIds=sorted(peers), awardObservers=review_peers, models=result, recoveryOnly=BASE,
                settledClaims=sum(c['settled'] for pair in result.values() for c in pair),
                additionalClaims=sorted(retained.keys()-seen['claim']), unattended='NOT_CHECKED', utxoSpendability='NOT_CHECKED')


def inspect(manifest, report, block):
    profile, nodes, _, commands, _, _ = prepare(manifest)
    # Historical reviews may precede a restart. Keep both sets of peer IDs.
    return inspect_prepared(manifest, report, block, profile, nodes, commands, same_session=False)


def inspect_prepared(manifest, report, block, profile, nodes, commands, *, same_session=True, session=None):
    """Reuse the launcher's prepared commands without repeating key-authority inspection."""
    models = required_pairs(profile)
    require(models, 'settlement requires explicit modelIds')
    reviews = {}
    if report is None:
        require(len(models) == 1, 'series-only recording requires one paid model')
    else:
        reviews = report['reviews'] if 'reviews' in report else {report['evidence']['first']['model']: report}
        require(models == set(reviews), 'missing or foreign model award pair')
    observers = [nodes[i] for i in profile['observationNodes']]
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc('127.0.0.1', n['ports']['json'], timeout=10))) for n in observers]
        # Only parallelize independent JSON sockets. Keep one native child,
        # its output budget and the common tip and import checks on both sides.
        pool = stack.enter_context(ThreadPoolExecutor(max_workers=4))
        before = pin(peers, block, profile, include_parent_daa=True, map_peers=pool.map)
        if session is not None:
            require(same_session, 'live reviews require matching observers')
            session.check_start(peers, before, report)
        checkpoint = str(before['checkpoint']['daa']) + ':' + block
        for r in reviews.values():
            e = r['evidence']
            require(all(selected(peer, hash64(e['tip']))['palwCommitment'] == hash64(e['tipRoot']) for peer in peers),
                    'award review checkpoint left selected branch')
            for name in ('first', 'second'):
                award = e[name]
                headers = [selected(peer, hash64(award['award'])) for peer in peers]
                require(all(h == headers[0] and h['parent'] == hash64(award['source'])
                            and unsigned(h['blue']) == unsigned(award['awardBlue'])
                            and unsigned(h['daa']) == unsigned(award['awardDaa']) for h in headers),
                        'award source, blue score or DAA differs from selected header')
        runs, individual_jobs = [], set()
        for worker, cmd in zip(manifest['workers'], commands, strict=True):
            if worker['command'] != 'mine-paid-series':
                continue
            source = checked_file(worker['manifest'])
            series = source.read_bytes()
            digest = journal_digest(series)
            quotes = []
            for n, node in zip(observers, before['nodes'], strict=True):
                argv = list(cmd)
                argv[argv.index('--rpc')+1] = f"127.0.0.1:{n['ports']['borsh']}"
                argv += ['--inspect-rewards', '--expected-reward-peer', node['peer'], '--checkpoint', checkpoint]
                raw = (session.read_only(argv) if session is not None else
                       inspect_bytes(argv))
                quote = json.loads(raw)
                del raw
                if quote['sink'] != block:
                    # A new sink is not evidence of a move by itself. Only a
                    # fresh four-peer pin may classify this as TipMoved.
                    pin(peers, block, profile, include_parent_daa=True, map_peers=pool.map)
                    raise ValueError('reward read differs from pinned state or series')
                quotes.append(quote)
            if same_session and report is not None:
                # Use only the launch-pinned manifest checked against all
                # four series digests below. Historical diagnostics do not
                # assert that the carrier itself was individually signed.
                individual_jobs.update(individual_assignments(series, quotes[0]['seriesJobs']))
            runs.append((digest, worker['modelIds'], quotes))
        after = pin(peers, block, profile, include_parent_daa=True, map_peers=pool.map)
        require(before['nodes'] == after['nodes'] and before['checkpoint'] == after['checkpoint'],
                'selected point changed during settlement review')
        result = (observe_series(before, runs) if report is None else
                  reconcile(before, runs, reviews, same_session=same_session, individual_jobs=individual_jobs))
        result['nativeReadings'] = [dict(series=digest, quote=quotes[0]) for digest, _, quotes in runs]
        return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path)
    parser.add_argument('awards', type=Path, nargs='?')
    parser.add_argument('--series-only', action='store_true', help='save diagnostic four-peer job readings without an award pair')
    parser.add_argument('--block', required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    if args.series_only != (args.awards is None):
        parser.error('provide either the awards file or --series-only')
    report = None if args.series_only else read(args.awards)
    if not args.series_only and not isinstance(report, dict):
        parser.error('expected an award report object')
    result = inspect(read(args.manifest), report, hash64(args.block))
    publish_review(args.output, result)
    if args.series_only:
        print(json.dumps({k: result[k] for k in ('scope', 'observedClaims', 'jobStatusCounts', 'qualification')}))
        raise SystemExit(2)  # a diagnostic never returns the success status for a verified pair
    print(json.dumps({k: result[k] for k in ('scope', 'settledClaims', 'qualification')}))
    raise SystemExit(0 if result['settledClaims'] == 2 * len(result['models']) else 2)
