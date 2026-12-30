"""Read two isolated miner turns without preselecting a Claim or future EXEC."""
from contextlib import ExitStack, closing
from hashlib import blake2b, sha256
import json
import os
from pathlib import Path
import sys
import time

from protected_claim_observation import hash64, require, unsigned
from t12_paid_profiles import pinned_json, _file
from t12_paid_replay import CANDIDATE, CANDIDATE_SHA, journal_pin, read_journal
from tb1_session import unique


def targets(plan, *, fresh=False, planning=False):
    from paid_autonomous_four import job_selector, checked_file, series_selectors
    spec = plan['firstPaidFinal']
    require(spec.get('selectedSeries') is True and set(spec) == {
        'selectedSeries', 'reader', 'preparationSeconds', 'sessionSeconds', 'dedicatedEstimateSompi'}
        and 'longRunLimits' not in plan and 'fleetRegistry' not in plan
        and plan['clock'] == {'mode': 'wall'}, 'expected isolated short series only')
    miner, = [w for w in plan['workers'] if w['command'] == 'mine-paid-series']
    manifest = checked_file(miner['manifest'])
    jobs = pinned_json(miner['manifest'])
    outbox = Path(miner['outbox']).resolve(strict=True)
    selectors = series_selectors(manifest, jobs, outbox)
    candidate = pinned_json(dict(path=CANDIDATE, sha256=CANDIDATE_SHA))
    require(len(selectors) == 2, 'expected two paid assignments')
    hash64(selectors[0])
    require(selectors[1].startswith('successor-of:') and jobs.get('follow_on') is None
            and not any(job.get('shared_exec') for job in jobs['assignments']),
            'expected selected first assignment and its successor')
    journal = outbox/'miner-series-authority.json'
    if fresh:
        require(not os.path.lexists(journal) and not os.path.lexists(outbox/'.follow-on-series.json'),
                'previous miner authority')
    elif journal.exists():
        from paid_autonomous_four import check_retained_jobs
        check_retained_jobs(manifest, jobs, journal)
        require(json.loads(_file(journal, 1 << 20), object_pairs_hook=unique).get('afterSelectedFinal') is True,
                'missing Final ordering in retained miner authority')
    require(jobs['genesis'] == plan['genesis'] and len(selectors) == 2
            and miner['modelIds'] == [candidate['classId']]*2, 'need two sequential SmolLM2 jobs')
    rows = []
    for entry, selector in zip(jobs['assignments'], selectors, strict=True):
        request = manifest.parent / entry['mine_request']
        raw = _file(request, 64 << 10)
        registration = _file(manifest.parent / entry['request'], 64 << 10)
        mine = json.loads(raw, object_pairs_hook=unique)
        opening = json.loads(registration, object_pairs_hook=unique)
        slot = unsigned(mine['slot'])
        require(mine['operation']['stage'] == 'mine', 'invalid Original authorization')
        directory = request.parent.resolve(strict=True)
        panels = set()
        for worker in plan['workers']:
            if worker['command'] != 'follow-paid-claim' or job_selector(worker['assignment']) != selector:
                continue
            grant = pinned_json(worker['request'])
            op = grant['operation']
            if op['stage'] == 'replay':
                require(unsigned(grant['slot']) == slot, 'different G14 slot')
                root = op.get('replay_directory') or checked_file(worker['request']).parent
                panels.add(Path(root).resolve(strict=True))
        require(panels and directory not in panels and all(p.is_dir() for p in panels),
                'missing separate G14 custody directories')
        job_dir = outbox / selector.replace(':', '-')
        if selector == selectors[0]:
            binding = None
        else:
            suffix = blake2b(b'registration.json').hexdigest()
            binding = job_dir/f'.palw-successor-{suffix}.json'
        if fresh:
            require(not os.path.lexists(job_dir) and not any(directory.glob('original-*.jsonl'))
                    and not any(next(p.glob(pattern), None) for p in panels for pattern in ('panel-*.jsonl','g14-*.jsonl')),
                    'previous paid assignment or worker journals')
        signer_pins = []
        if entry.get('panel_signers'):
            raw_signers = _file(manifest.parent / entry['panel_signers'], 1 << 20)
            signer_pins.append(sha256(raw_signers).hexdigest())
            for signer in json.loads(raw_signers, object_pairs_hook=unique):
                signer_pins.append(sha256(_file(signer['funding'], 64 << 10)).hexdigest())
        rows.append(dict(signerPins=signer_pins, miner=str(directory), panels=sorted(map(str, panels)), slot=slot,
                         decision=hash64(opening['accepted']), binding=str(binding) if binding else None, selector=selector,
                         predecessor=selector.split(':')[1] if binding else None,
                         firstAuthority=selectors[1].split(':')[1] if not binding else None, journal=str(journal),
                         mineDigest=sha256(raw).hexdigest(), requestDigest=sha256(registration).hexdigest()))
    require(rows[0]['miner'] != rows[1]['miner'] and rows[0]['decision'] == rows[1]['decision'],
            'use independent Original directories for the same approved decision')
    if not planning:
        require(plan.get('selectedInputsSha256') == target_digest(rows), 'changed short series inputs')
    return rows


def worker_pair(row, genesis):
    from t12_final_discovery import journal_target
    originals = list(Path(row['miner']).glob('original-*.jsonl'))
    require(len(originals) <= 1, 'ambiguous Original journals')
    if not originals:
        return None
    producer = originals[0]
    claim = hash64(producer.stem.removeprefix('original-'))
    matches = []
    for directory in row['panels']:
        for path in Path(directory).glob('g14-*.jsonl'):
            pin = journal_pin(path)
            header = read_journal(*pin)[0]
            if header['claim'] == claim:
                require(path.name == 'g14-' + hash64(header['duty']) + '.jsonl', 'wrong duty journal')
                matches.append(pin)
    require(len(matches) <= 1, 'ambiguous selected replay journals')
    if not matches:
        return None
    require(Path(row['journal']).is_file(), 'missing miner authority')
    if row['binding'] is None:
        binding = dict(assignment=row['selector'], authority=row['firstAuthority'], genesis=genesis)
    else:
        path = Path(row['binding'])
        require(path.parent.resolve(strict=True) == path.parent, 'unexpected miner outbox')
        binding = json.loads(_file(path, 2048), object_pairs_hook=unique)
        if row['predecessor'] is not None:
            require(binding.pop('predecessor') == row['predecessor'], 'wrong predecessor authority')
    require(set(binding) == {'assignment', 'genesis', 'authority'} and binding['genesis'] == genesis,
            'different miner binding')
    evidence = dict(producer=journal_pin(producer), replay=matches[0], slot=row['slot'],
                    selectedBinding=binding, decision=row['decision'])
    require(journal_target(evidence)[0] == claim, 'Original journal name differs from Claim')
    return evidence


def bind_receipt(evidence, receipt):
    binding, cohort = evidence['selectedBinding'], receipt['cohort']
    require(binding['genesis'] == receipt['genesis']
            and all(hash64(binding[k]) == cohort[k] for k in ('assignment', 'authority'))
            and receipt['winner']['accepted'] == evidence['decision']
            and unsigned(receipt['slot']) == evidence['slot'], 'different selected paid Job')
    return dict(evidence, registration=hash64(receipt['winner']['registration']),
                reservation=hash64(receipt['reservation']))


def ordered(first, second):
    a, b = first['final'], second['final']
    require(a['genesis'] == b['genesis'] and a['winner']['model'] == b['winner']['model']
            and a['winner']['accepted'] == b['winner']['accepted']
            and a['winner']['registration'] != b['winner']['registration']
            and all(a[k] != b[k] for k in ('claim', 'reservation', 'close', 'attempt', 'finalBlock'))
            and a['cohort']['authority'] == b['cohort']['predecessor']
            and a['cohort']['assignment'] != b['cohort']['assignment']
            and unsigned(a['cohort']['generation']) + 1 == unsigned(b['cohort']['generation']),
            'expected distinct consecutive selected Jobs')


def target_digest(rows):
    return sha256(json.dumps(rows, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def run(launch, digest, root, deadline, inputs_digest, baseline):
    from misaka_wrpc_json import WsRpc
    from paid_autonomous_four import checked_file
    from palw_fleet_pin import observe, selected
    from protected_registration_workflow import write_new
    from t12_paid_final import ordinary_profile, collect_discovered
    pin = dict(path=launch, sha256=digest)
    plan = pinned_json(pin)
    rows = targets(plan)
    require(target_digest(rows) == inputs_digest, 'different authorized series')
    reader = checked_file(plan['firstPaidFinal']['reader'])
    isolated, ports = ordinary_profile(launch)

    def check():
        require(time.monotonic() < deadline, 'paid series observation expired')

    def pins():
        check()
        require(pinned_json(pin) == plan and checked_file(plan['firstPaidFinal']['reader']) == reader
                and targets(plan) == rows, 'changed paid series')

    names = ('first-paid-final', 'second-paid-final')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=30))) for port in ports]
        reports = []
        previous = hash64(baseline)
        for row, name in zip(rows, names, strict=True):
            check()
            evidence = worker_pair(row, plan['genesis'])
            while evidence is None:
                check()
                time.sleep(min(1, max(0, deadline-time.monotonic())))
                evidence = worker_pair(row, plan['genesis'])
            report = collect_discovered(peers, evidence, reader, root/name, until=deadline,
                                        isolated=isolated, watch=check, check_pins=pins)
            final = report['final']
            if not reports:
                cohort = final['cohort']
                require(row['selector'] in (cohort['assignment'], 'successor-of:' + str(cohort['predecessor'])),
                        'first paid assignment differs from authorization')
            else:
                ordered(reports[0], report)
            for peer in peers:
                check()
                require(selected(peer, previous)['blue'] < selected(peer, final['close'])['blue'],
                        'EXEC did not follow the prior selected milestone')
            reports.append(report)
            previous = final['finalBlock']
        # The first Final could have left the selected chain during the second turn.
        def identities(fleet):
            return [(n['peer'], n['importEpoch']) for n in fleet['nodes']]

        digests = []
        for row, report, name in zip(rows, reports, names, strict=True):
            check()
            before = report['fleet']
            current = observe(peers, before['checkpoint']['block'], include_parent_daa=True, include_selected_daa=True)
            require(current['checkpoint'] == before['checkpoint'] and all(
                identities(r['fleet']) == identities(current) for r in reports),
                'selected Final or observer changed')
            evidence = worker_pair(row, plan['genesis'])
            bind_receipt(evidence, report['final'])
            require(all(evidence[key][1] == report['workerReplay'][label + 'JournalSha256']
                        for key, label in [('producer','producer'), ('replay','replay')]), 'journal changed after Final')
            raw = _file(root/name/'report.json', 4 << 20)
            require(json.loads(raw, object_pairs_hook=unique) == report, 'changed Final report')
            digests.append(sha256(raw).hexdigest())
        pins()
        write_new(root/'selected-pair.json', dict(scope='two isolated paid Finals', launchSha256=digest,
                  workerStart=baseline, claims=[r['final']['claim'] for r in reports],
                  reports=digests, qualification=False))


if __name__ == '__main__':
    _, launch, digest, root, until, inputs, baseline = sys.argv
    run(Path(launch), digest, Path(root), float(until), inputs, baseline)
