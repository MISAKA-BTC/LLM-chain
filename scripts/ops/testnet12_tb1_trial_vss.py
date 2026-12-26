"""Offline RFC-0006 isolated VSS diagnostics for one selected duty.

Pass report() the local log iterators keyed by node ID, the verified
currentGeneration and its proposal. Optionally provide a selected PANEL
snapshot with selected, blue, cuts (Blue to selected hash) and views
(observer ID to raw tb1-successor-ready PANEL/selected response).
For other rounds call ready_snapshot() separately at each purpose's cut.
The caller supplies verified identities, schedule and selected cut history.

Exchange elapsed_ms measures begin_assignment to the last transfer. Window
elapsed_ms measures begin_assignment to the first observed closure, an upper
bound on time to the actual cutoff in whole milliseconds. No observation at
or beyond the cutoff gives the exact closure time or the slack available.
A completion header at or beyond either bound establishes only
what the worker observed. Missing records do not establish a timeout. Local
durations cannot establish qualification, causality or public timing.
"""
from collections import Counter, defaultdict
import re

import palw_holder_metrics as metrics
import testnet12_tb1_isolated_publication as publication
from testnet12_public_fence_preflight import require

tb = publication.tb
START = 'selected common duty prepared'
END = 'VSS exchange complete'
WINDOW = 'VSS window observed'
NO_HEADER = 'VSS completion header unavailable'
FIELDS = {
    START: 'generation assignment activation seat tip import',
    END: ('assignment seat purpose exchange_tip exchange_blue exchange_daa elapsed_ms start_tip '
          'start_import_epoch exchange_import_epoch completion_tip completion_blue completion_daa '
          'exchange_cut_blue release_from_daa sample_usable transfers_contiguous'),
    NO_HEADER: 'assignment seat purpose completion_tip',
    WINDOW: ('assignment seat purpose tip blue daa import elapsed_ms exchange_cut_blue release_from_daa '
             'completed attempted timeouts missing_rows interrupted'),
}


def _record(line):
    message = line.strip().partition('[palw-tb1-holder] ')[2]
    for event, fields in FIELDS.items():
        if not message.startswith(event + ' '):
            continue
        row = {}
        for pair in message[len(event):].split():
            key, _, value = pair.partition('=')
            require(key not in row and value, 'invalid or repeated Holder log field')
            if key in ('assignment', 'activation', 'tip') or key.endswith('_tip'):
                tb.digest(value, 64)
            elif key == 'purpose':
                require(value in publication.PURPOSES, 'unknown VSS purpose')
            elif key in ('sample_usable', 'transfers_contiguous', 'interrupted'):
                require(value in ('true', 'false'), 'invalid VSS flag')
                value = value == 'true'
            else:
                require(re.fullmatch('0|[1-9][0-9]*', value), 'invalid Holder counter')
                value = tb.uint(int(value), 128 if key == 'elapsed_ms' else 64)
            row[key] = value
        require(set(row) == set(fields.split()) and row['seat'] < 4, 'invalid Holder log schema')
        if event == WINDOW:
            require(list(row) == fields.split() and row['completed'] <= 30 and row['timeouts'] <= row['attempted'],
                    'invalid VSS window record')
            require(row['blue'] >= row['exchange_cut_blue'] or row['daa'] >= row['release_from_daa'],
                    'VSS window is still open')
        return event, row
    return None


def ready_snapshot(generation, proposal, purpose, snapshot):
    """Check one purpose's selected Ready response, independently of Holder logs.

    Supply selected, blue, cuts and views as for report(panel=...). Use a
    snapshot from the selected branch at or after this purpose's Ready cut.
    A different purpose may have a different tip and cut history. Even three
    successful observations cannot establish joint preparation.
    """
    require(purpose in publication.PURPOSES, 'unknown Ready purpose')
    if snapshot is None or len(snapshot['views']) < 4:
        return dict(purpose=purpose, state='Unknown', readyHolders=None, qualifiedDealers=None,
                    dealerQuorumMet=None, jointPreparationConfirmed=False)
    views = snapshot['views']
    require(isinstance(views, dict) and len(views) <= 8 and all(isinstance(k, str) and k for k in views),
            f'expected distinct isolated {purpose} observers')
    require(tb.uint(generation['generation']) > 0, 'invalid selected duty generation')
    scores = [tb.uint(x) for x in proposal['rounds'][purpose]['vssAndFreezeBlue']]
    require(len(scores) == 6 and scores == sorted(set(scores)) and scores[0], 'invalid assigned window')
    require(tb.uint(snapshot['blue']) >= scores[4], f'{purpose} Ready cut not reached')
    rows = list(views.values())
    require(all(publication.isolated.canonical(row) == publication.isolated.canonical(rows[0]) for row in rows),
            f'different selected {purpose} observations')
    require(all(type(k) is int or isinstance(k, str) and re.fullmatch('0|[1-9][0-9]*', k)
                for k in snapshot['cuts']), f'invalid {purpose} cut coordinate')
    cuts = {tb.uint(int(k)): v for k, v in snapshot['cuts'].items()}
    require(len(cuts) == len(snapshot['cuts']), f'ambiguous {purpose} cut')
    # The existing four-peer verifier recounts each dealer's actual Ready
    # seats and binds the reported round to the assignment and both cuts.
    result = publication._check_ready(rows[:4], generation, proposal, purpose, snapshot['selected'], cuts)
    return dict(result, state='QuorumMet' if result['dealerQuorumMet'] else 'InsufficientQualifiedDealers',
                selected=snapshot['selected'], blue=snapshot['blue'], matchingPeers=len(rows), readyCut=rows[0]['readyCut'])


def _panel(panel, generation, proposal):
    result = ready_snapshot(generation, proposal, 'PANEL', panel)
    if result['state'] == 'Unknown':
        # Preserve the original report schema for readers of older logs.
        return dict(state='Unknown', qualifiedDealers=None, dealerQuorumMet=None)
    return result


def _measure(row, start, ends, intervals):
    if not ends:
        return dict(row, observation='MissingCompletion' if start else 'MissingStartAndCompletion')
    if len(ends) != 1:
        return dict(row, observation='AmbiguousCompletion')
    node, index, event, end, line = ends[0]
    if event == NO_HEADER:
        return dict(row, observation='CompletionHeaderUnavailable', completion_tip=end['completion_tip'])
    require(row['exchange_cut_blue'] == end['exchange_cut_blue'] and row['release_from_daa'] == end['release_from_daa'],
            'logged VSS window differs from assigned schedule')
    if start is None:
        return dict(row, observation='MissingStart')
    source, first, opening = start
    require(node == source and index > first and opening['tip'] == end['start_tip']
            and opening['import'] == end['start_import_epoch'], 'different local VSS start')
    require(end['exchange_blue'] < end['exchange_cut_blue'] and end['exchange_daa'] < end['release_from_daa'],
            'exchange was not opened within the assigned window')
    limits = [name for name, cut in [('completion_blue', 'exchange_cut_blue'), ('completion_daa', 'release_from_daa')]
              if end[name] >= end[cut]]
    if end['sample_usable']:
        require(not limits and end['transfers_contiguous'] and end['start_import_epoch'] == end['exchange_import_epoch']
                and end['exchange_blue'] <= end['completion_blue'] and end['exchange_daa'] <= end['completion_daa'],
                'contradictory usable VSS sample')
    metrics.observe(line, intervals, Counter())
    return dict(row, **end, observation='Complete', limitsReached=limits,
                timing='CutReachedAtCompletion' if limits else ('WithinWindow' if end['sample_usable'] else 'Unknown'))


def _window(sample, starts, windows, ends):
    """Account separately for closure and completion, even on older log streams."""
    result = dict(deadlineUpperBoundMs=None, remainingAtObservation=None)
    if not windows:
        return dict(result, observation='MissingWindow')
    if len(windows) != 1:
        return dict(result, observation='AmbiguousWindow')
    node, index, row = windows[0]
    require(all(row[k] == sample[k] for k in ('exchange_cut_blue', 'release_from_daa')),
            'logged VSS closure differs from assigned schedule')
    result.update(row, node=node)
    if len(starts) != 1:
        return dict(result, observation='AmbiguousStart' if starts else 'MissingStart')
    source, first, opening = starts[0]
    require(node == source and index > first, 'unmatched local VSS window')
    if row['interrupted']:
        return dict(result, observation='Interrupted')
    require(opening['import'] == row['import'], 'changed VSS window import')
    if sample['observation'] == 'Complete':
        # One uninterrupted local worker reports its 30th transfer once.
        # Keep a conflicting closure out of the bounds, without substituting
        # its elapsed time or counters into the original completion metrics.
        if ends[0][1] >= index or row['completed'] != 30 or row['elapsed_ms'] < sample['elapsed_ms']:
            return dict(result, observation='ConflictingCompletion')
    # Only outbound calls count toward attempted and timeouts. A recipient
    # can complete all 30 transfers without initiating an outbound call.
    return dict(result, observation='Observed', deadlineUpperBoundMs=row['elapsed_ms'],
                remainingAtObservation=30-row['completed'],
                limitsReached=[name for name, cut in [('blue', 'exchange_cut_blue'), ('daa', 'release_from_daa')]
                               if row[name] >= row[cut]])


def report(logs, generation, proposal, *, panel=None):
    """Return all 4 × 3 expected observations, even when no log lines survived.

    Example using previously collected isolated records::

        result = report(logs_by_node, committee['currentGeneration'], proposal,
                        panel=dict(selected=committee['selectedTip'], blue=committee['selectedTipBlueScore'],
                                   cuts=selected_cuts, views=panel_views_by_peer))

    Check observationsComplete, allSamplesWithinWindow, windowObservationsComplete
    and panel.state independently. A single view leaves panel.state Unknown.
    In each window, attempted and timeouts count outbound calls only, and
    missing_rows counts deferrals, including repeated waits for the same row.
    """
    assignment = generation['assignment']
    tb.digest(assignment, 64)
    number = tb.uint(generation['generation'])
    require(number > 0 and tb.uint(generation['keysRegistered']) <= 4, 'invalid selected duty')
    starts, ends, windows = defaultdict(list), defaultdict(list), defaultdict(list)
    for node, lines in logs.items():
        require(isinstance(node, str) and node and not isinstance(lines, str), 'expected one log stream per node')
        for index, line in enumerate(lines):
            record = _record(line)
            if record is None or record[1]['assignment'] != assignment:
                continue
            event, fields = record
            seat = fields['seat']
            if event == START:
                require(fields['generation'] == number, 'different selected duty generation')
                starts[seat].append((node, index, fields))
            elif event == WINDOW:
                windows[seat, fields['purpose']].append((node, index, fields))
            else:
                ends[seat, fields['purpose']].append((node, index, event, fields, line.strip()))

    # For the initial duty activation is the last selected key block. Later
    # generations activate at handover. Never substitute the first startBlock.
    openings = [rows[0] for rows in starts.values() if len(rows) == 1]
    require(not openings or generation['keysRegistered'] == 4, 'prepared duty without all registered keys')
    require(len({node for node, _, _ in openings}) == len(openings)
            and len({r['activation'] for _, _, r in openings}) <= 1, 'inconsistent local duty starts')
    if number > 1 and openings:
        require(openings[0][2]['activation'] == generation['startBlock'], 'different handover block')

    samples, summary, bounds = [], {}, {}
    for purpose in publication.PURPOSES:
        schedule = proposal['rounds'][purpose]
        scores = [tb.uint(x) for x in schedule['vssAndFreezeBlue']]
        release = tb.uint(schedule['releaseFromDaa'])
        require(len(scores) == 6 and scores == sorted(set(scores)) and scores[0] and release, 'invalid assigned window')
        intervals = defaultdict(list)
        upper_bounds = []
        for seat in range(4):
            start = starts[seat][0] if len(starts[seat]) == 1 else None
            row = dict(seat=seat, purpose=purpose, node=start[0] if start else None, start=start[2] if start else None,
                       exchange_cut_blue=scores[0], release_from_daa=release, elapsed_ms=None, timing='Unknown')
            if len(starts[seat]) > 1:
                sample = dict(row, observation='AmbiguousStart')
            else:
                sample = _measure(row, start, ends[seat, purpose], intervals)
            window = _window(sample, starts[seat], windows[seat, purpose], ends[seat, purpose])
            samples.append(dict(sample, window=window))
            if window['deadlineUpperBoundMs'] is not None:
                upper_bounds.append(window['deadlineUpperBoundMs'])
        bounds[purpose] = metrics.describe(upper_bounds)
        summary[purpose] = metrics.describe(intervals['vss_ms'])
    complete = all(row['observation'] == 'Complete' for row in samples)
    return dict(scope='isolated VSS diagnostic only', generation=number, assignment=assignment, samples=samples,
                usableElapsedMs=summary, observationsComplete=complete,
                windowObservationsComplete=all(row['window']['observation'] == 'Observed' for row in samples),
                deadlineUpperBoundMs=bounds,
                windowScope=('First observed closure gives only an upper bound on time to cutoff. '
                             'Transfer counts at observation cannot establish timely completion.'),
                allSamplesWithinWindow=complete and all(row['timing'] == 'WithinWindow' for row in samples),
                panel=_panel(panel, generation, proposal), jointPreparationConfirmed=False, publicTimingConfirmed=False)
