"""Read one pinned runtime-events session. No signing, submission or calendar selection."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re

from testnet12_tb1_continuous_audit import Missing, digest, json_bytes, need, require, u


def measure(events, claim, build):
    digest(claim)
    digest(build, 64)
    session = None
    phases = {}
    attempts = {}
    funded = {}
    templates = {}
    offer = None
    signature_set = None
    for seq, row in enumerate(events, 1):
        kind = row['kind']
        identity = tuple(row[k] for k in ('observer_session_id', 'run_id', 'node_id', 'monotonic_domain', 'config_sha256'))
        if session is None:
            require(kind == 'telemetry_session_started' and all(identity), 'missing session header')
            session = identity
        require(row['schema'] == 'palw-runtime-events-v1' and identity == session
                and row['source_build_sha256'] == build and row['observation_seq'] == str(seq)
                and row['dropped_before'] == '0' and row['timestamp_basis'] == 'occurrence'
                and not any(row.get(k) for k in ('synthetic', 'manual', 'fixture', 'simulated'))
                and kind != 'telemetry_stopped', 'mixed or incomplete telemetry')
        require(re.fullmatch('[0-9]{1,20}', row['monotonic_ns']), 'invalid elapsed time')
        ns = int(row['monotonic_ns'])
        if kind in ('job_started', 'original_sign_started'):
            key = (kind, row['attempt_id'])
            require(key not in attempts, 'repeated start')
            require(len(attempts) < 4096, 'too many open attempts')
            attempts[key] = row
            continue
        if kind in ('job_finished', 'original_sign_finished') and row.get('claim_id') != claim:
            attempts.pop((kind.replace('finished', 'started'), row['attempt_id']), None)
            continue
        if kind == 'four_carrier_template':
            detail = row['details']
            key = digest(detail['parent'])
            if key in funded:
                if detail['txids'] == funded[key]['details']['txids']:
                    require(detail == funded[key]['details'], 'template changed signed group')
                    templates.setdefault(key, ns)
            continue
        if row.get('claim_id') != claim or kind not in (
                'job_finished', 'original_sign_finished', 'original_funded', 'original_selected', 'original_window_open'):
            continue
        if offer is None:
            offer = digest(row['offer_id'])
        require(row['offer_id'] == offer, 'changed offer')
        detail = row['details']
        if kind in ('job_finished', 'original_sign_finished'):
            start = kind.replace('finished', 'started')
            prior = attempts.pop((start, row['attempt_id']), None)
            need(prior, 'missing numerical or signing start')
            require(prior['offer_id'] == offer and detail['outcome'] == 'ok' and kind not in phases,
                    'changed job, failed signing or repeated signature')
            phases[start] = int(prior['monotonic_ns'])
        elif kind == 'original_funded':
            parent = digest(detail['parent'])
            for key in ('txids', 'signed_hashes'):
                require(len(detail[key]) == len(set(map(digest, detail[key]))) == 4, 'incomplete carrier set')
            current = (detail['txids'], detail['signed_hashes'], u(detail['deadline_exclusive']))
            require(signature_set in (None, current), 'retry changed deadline, payment or signed hash')
            signature_set = current
            require(parent in funded or len(funded) < 5, 'retry journal exceeds five sends')
            funded.setdefault(parent, row)
            continue
        elif kind == 'original_selected':
            parent = digest(detail['parent'])
            need(parent in templates, 'missing matching template on selected parent')
            require(detail['signed_hashes'] == signature_set[1] and u(detail['daa']) < signature_set[2]
                    and kind not in phases, 'wrong or expired selected receipt')
            block, tip, daa = digest(detail['block']), digest(detail['selected_tip']), detail['daa']
            phases['original_funded'] = int(funded[parent]['monotonic_ns'])
            phases['template'] = templates[parent]
        else:
            need('original_selected' in phases, 'no receipt observation')
            remaining_ms = u(detail['review_end_ms']) - u(detail['native_clock_ms'])
            require(remaining_ms > 0 and u(detail['candidate_daa']) < u(detail['review_end_daa'])
                    and detail['block'] == block and detail['previous'] == tip and digest(detail['selected_tip']) != tip
                    and daa <= u(detail['candidate_daa']) < signature_set[2] and kind not in phases,
                    'no later eligible clock observation')
        phases[kind] = ns
    order = ('job_started', 'job_finished', 'original_sign_started', 'original_sign_finished',
             'original_funded', 'template', 'original_selected', 'original_window_open')
    need(all(k in phases for k in order), 'incomplete Original measurement')
    times = [phases[k] for k in order]
    require(all(a < b for a, b in zip(times, times[1:])), 'out of order occurrence clocks')
    elapsed = dict(zip(order[1:], [b-a for a, b in zip(times, times[1:])], strict=True))
    extra = phases['original_selected'] - phases['job_finished']
    total = phases['original_selected'] - phases['job_started']
    # Registration history only. Neither value is a live deadline.
    return dict(session=session[0], claim=claim, offer=offer, block=block, stageNs=elapsed,
                producerThroughReceiptNs=total, afterNumericalNs=extra, observedOpenAfterReceiptNs=elapsed[order[-1]],
                historicalExtraMarginNs=10_787_000_000-extra, historicalIntakeMarginNs=21_944_000_000-total,
                remainingNativeReviewMs=remaining_ms, selectedDaa=daa, deadlineExclusive=signature_set[2], signingAuthorized=False,
                publicTimingConfirmed=False, generationAcceptance=False)


def review(path, pin, claim, build):
    def records():
        checksum = sha256()
        with path.open('rb') as src:
            while line := src.readline(32769):
                require(len(line) <= 32768 and line.endswith(b'\n'), 'oversize or truncated event')
                checksum.update(line)
                yield json_bytes(line)
        require(checksum.hexdigest() == digest(pin, 64), 'wrong telemetry pin')
    return measure(records(), claim, build)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('events', type=Path)
    for key in ('sha256', 'claim', 'build'):
        parser.add_argument('--'+key, required=True)
    args = parser.parse_args()
    try:
        report = review(args.events, args.sha256, args.claim, args.build)
    except (Missing, KeyError, FileNotFoundError) as exc:
        print(json.dumps(dict(status='INCOMPLETE', reason=str(exc))))
        raise SystemExit(2)
    except (OSError, TypeError, ValueError, AttributeError) as exc:
        print(json.dumps(dict(status='REJECTED', reason=str(exc))))
        raise SystemExit(1)
    print(json.dumps(report, sort_keys=True))
