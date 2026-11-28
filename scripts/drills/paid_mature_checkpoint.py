"""Seal one cleanly stopped, in-place pre-replay cut of the real paid rehearsal."""
from paid_profiles import PAID_V9, paid_profile
import hashlib
import json
import os
from pathlib import Path

from paid_moe3_source import publish
from protected_claim_observation import require

RETAINED = ('close-block.json', 'original-block.json', 'close-submitted.json', 'original-submitted.json')


def digest(path, *, retain_mtime=False):
    with path.open('rb') as stream:
        before = os.fstat(stream.fileno())
        h = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024*1024), b''):
            h.update(chunk)
        after = path.stat()
        require(os.path.samestat(before, after) and before.st_size == after.st_size and before.st_mtime_ns == after.st_mtime_ns,
                'checkpoint input changed while being hashed')
        if retain_mtime:
            return dict(sha256=h.hexdigest(), mtimeNs=before.st_mtime_ns)
        return h.hexdigest()


def journal_cut(root, evidence):
    roots = [root/'config']
    for n in range(3):
        peers = list((root/f'db-{n}').glob('*/palw-panel'))
        require(len(peers) == 1, f'missing peer {n} panel signing history')
        roots.extend(peers)
    files = {}
    for directory in roots:
        require(directory.is_dir() and not directory.is_symlink(), 'invalid custody directory')
        for path in sorted(directory.rglob('*')):
            require(not path.is_symlink(), 'unexpected link in retained custody')
            if path.is_file():
                files[str(path.relative_to(root))] = digest(path)
    # The GC fixture depends on the age of the original capture. Replacing
    # its bytes with an identical, newly dated file changes the stopped cut.
    captures = root / 'paid-freeprompt'
    require(not captures.is_symlink(), 'unexpected link in canonical captures')
    if captures.exists():
        require(captures.is_dir(), 'invalid capture directory')
        for path in sorted(captures.rglob('*')):
            require(not path.is_symlink(), 'unexpected link in canonical captures')
            if path.is_file():
                files[str(path.relative_to(root))] = digest(path, retain_mtime=path.suffix == '.material')
    for name in ('clock/clock.json','paid-bootstrap.json'):
        files[name] = digest(evidence/name)
    for name in RETAINED:
        path = evidence/'paid-final'/name
        files[str(path.relative_to(evidence))] = digest(path)
    return files


def job_terms(job):
    fields = ('decode_limit','max_leaves','deadline_exclusive','quote_deadline','limits','price_limits','fee_cap')
    # Preserve the serialized terms of historical v9 jobs. Fast cuts bind their explicit profile.
    profile = paid_profile(job)
    return dict(**({'profile': profile} if profile != PAID_V9 else {}), launchAward=bool(job.get('launch_award')), terms={k:job[k] for k in fields}, job=digest(Path(job['job'])), tokenizer=digest(Path(job['tokenizer'])),
                artifact=str(Path(job['artifact']).resolve()), artifactSha256=digest(Path(job['artifact'])))


def launch_terms(job):
    duties = []
    for duty in job.get('legacy_duties', []):
        request = duty['request']
        if isinstance(request, str):
            path = Path(request)
            require(path.is_absolute() and path.stat().st_size <= 65536, 'invalid retained duty request file')
            request = json.loads(path.read_bytes())
        duties.append(dict(duty, request=request))
    return dict(duties=duties, market=job.get('legacy_market_seed_cap_sompi'), retirement=job.get('legacy_retirement'))


def check_launch_terms(root, genesis, terms, job, sealed=None):
    current = launch_terms(job)
    binding = root/'paid-launch-terms.json'
    if binding.is_file():
        require(json.loads(binding.read_bytes()) == dict(genesis=genesis, terms=terms, launch=current),
                'retained launch duties differ from the original job')
    elif sealed is None:
        require(current == launch_terms({}), 'historical checkpoint has no binding for optional launch duties')
    if sealed is not None:
        require(current == sealed, 'retained launch duties differ from the sealed job')


def seal(paid, result):
    root = paid.work
    checkpoint = dict(version=1, root=str(root), dataRoot=str(paid.data_root), terms=job_terms(paid.job), launch=launch_terms(paid.job), journals=journal_cut(paid.data_root,root),
                      bootstrap=result['bootstrap'], state=result['matureState'], meta=result['nodeMeta'],
                      clockMs=result['clockMs'], initialTip=result['matureState']['tip'])
    publish(root/'paid-mature-checkpoint.json', checkpoint)


def open_checkpoint(paid, source):
    root = source.resolve(strict=True)
    manifest = json.loads((root/'paid-mature-checkpoint.json').read_text())
    require(manifest['version'] == 1 and manifest['root'] == str(root) and root != paid.work,
            'resume needs the original sealed DB and custody directories with a fresh report directory')
    require(root.stat().st_dev == paid.work.parent.stat().st_dev, 'checkpoint and report must share the reserved host volume')
    recorded_clock = json.loads((root/'clock/clock.json').read_text())
    require(recorded_clock['genesis'] == manifest['state']['genesis'] and recorded_clock['timestampMs'] == manifest['clockMs'],
            'retained clock differs from stopped ledger')
    require(manifest['bootstrap'] == json.loads((root/'paid-bootstrap.json').read_text()), 'retained paid bootstrap receipt changed')
    require(manifest['terms'] == job_terms(paid.job), 'signed paid job terms, tokenizer, or input differ')
    check_launch_terms(root, manifest['state']['genesis'], manifest['terms'], paid.job, manifest.get('launch'))
    require(not paid.job.get('stop_at_mature'), 'resume must continue past the sealed boundary')
    data_root = Path(manifest.get('dataRoot',str(root))).resolve(strict=True)
    require(data_root.stat().st_dev == root.stat().st_dev, 'original DB outside reserved volume')
    require(manifest['journals'] == journal_cut(data_root,root), 'retained evidence or signing journals changed since the clean stop')
    return manifest


def retained_publications(trial, genesis, close, original, inherited=None):
    """Collect immutable pre-broadcast journals from this report and earlier retries."""
    inherited = inherited or {}
    require(not set(inherited) - {'replay', 'final'}, 'unknown paid publication stage')
    marker = trial / 'publication-version.json'
    modern = marker.is_file()
    if modern:
        require(json.loads(marker.read_text()) == dict(version=1, genesis=genesis, close=close),
                'publication journal belongs to another genesis or close')
    stages = {}
    for stage in ('replay', 'final'):
        current = trial / (stage + '-publication.json')
        old = Path(inherited[stage]) if stage in inherited else None
        signed = current if current.is_file() else old
        request = trial / (stage + '-request.json')
        submitted = trial / (stage + '-submitted.json')
        block = trial / (stage + '-block.json')
        if signed is None:
            require(not (submitted.exists() or block.exists() or (request.exists() and not modern)),
                    'cannot recover an unknown paid publication: ' + stage)
            continue
        require(original and (stage == 'replay' or 'replay' in stages), 'missing earlier signed stage')
        require(not signed.is_symlink() and signed.name == current.name, 'invalid retained publication path')
        entry = json.loads(signed.read_text())
        packet = entry['packet']
        require(entry['stage'] == stage and entry['genesis'] == genesis and entry['close'] == close
                and packet['close'] == close and packet['attempt'] == original['attempt']
                and packet['result']['claim'] == original['result']['claim'] and packet['result']['transactions'],
                'signed publication differs from Original or network')
        if old and current.is_file():
            require(json.loads(old.read_text()) == entry, 'signed publication changed between runs')
        if submitted.is_file():
            require(json.loads(submitted.read_text())['packet'] == packet, 'submitted publication differs from signed packet')
        stages[stage] = str(signed.resolve(strict=True))
    return stages


def retained_original(trial, close, previous=None, *, initial=False, check_terminal=True):
    """Recover exactly the packet journaled before publication, or stay before Original."""
    if check_terminal:
        require(not (trial/'result.json').exists(), 'run already has a terminal result')
    for stage in ('replay', 'final'):
        if (trial/(stage+'-request.json')).exists():
            require((trial/'publication-version.json').exists() or (trial/(stage+'-publication.json')).exists(),
                    'run advanced beyond Original without a publication journal')
    current = trial/'original-signed.json'
    signed = current if current.is_file() else None
    if signed is None and previous:
        signed = Path(previous)
    submitted = trial/'original-submitted.json'
    if signed is None:
        # Initial runs may predate the signed-packet journal. An old request
        # alone does not establish whether publication was attempted.
        require(not submitted.exists() and not (trial/'original-block.json').exists()
                and not (initial and (trial/'original-request.json').exists()), 'cannot recover an unknown signed Original')
        return None
    packet = json.loads(signed.read_text())
    require(packet['close'] == close and packet['result']['won'] and len(packet['result']['transactions']) == 3,
            'saved signed Original differs from paid close')
    if previous and signed != Path(previous):
        require(packet == json.loads(Path(previous).read_text()), 'signed Original changed between runs')
    if submitted.is_file():
        require(json.loads(submitted.read_text())['packet'] == packet, 'submitted Original differs from signed packet')
    return str(signed)


def carry_relay_evidence(trial, destination, job):
    """Carry the completed cuts as immutable, byte-identical evidence on the reserved volume."""
    import re
    from palw_devnet_snapshot import sync_path

    required = ['result.json', 'relay.json', 'funding-block.json', 'service-plan.json', 'award-packet.json',
                'award-staged.json', 'storage-at-final.json', 'certificates.json', 'pending-consumers.json',
                'final-consumers.json', 'replay-before.json', 'final-before.json',
                *[stage + suffix for stage in ('close', 'original', 'replay', 'final')
                  for suffix in ('-submitted.json', '-block.json')]]
    for duty in job.get('legacy_duties', []):
        if duty['phase'] == 'before_service':
            require(re.fullmatch('[A-Za-z0-9_-]{1,48}', duty['name']), 'invalid retained duty name')
            required.extend('legacy-' + duty['name'] + suffix for suffix in ('-request.json', '-result.json', '.jsonl'))
    optional = ['publication-version.json', 'original-signed.json', 'replay-publication.json', 'final-publication.json',
                *[stage+'-request.json' for stage in ('close','original','replay','final')]]
    destination.mkdir(mode=0o700)
    # Only these artifacts were finalized before the first relay. Payment and
    # post-award duty evidence has separate restart reconciliation.
    for name in required + [name for name in optional if (trial/name).exists()]:
        source = trial/name
        require(source.is_file() and not source.is_symlink(), 'missing original relay evidence: ' + name)
        os.link(source, destination/name)
    sync_path(destination)
    sync_path(destination.parent)


def retained_relay(trial, genesis, close, slot, original, journals):
    """Authenticate the Original through the durable first-relay receipt without resubmission."""
    from collect_paid_launch_evidence import check_paid_consumer_cuts
    from paid_qf1_run import published_ids, signed_carrier

    def read(name):
        path = trial / name
        require(path.is_file() and not path.is_symlink(), 'missing retained launch evidence: ' + name)
        return json.loads(path.read_bytes())

    final = read('result.json')
    require(original and set(journals) == {'replay', 'final'} and final['genesis'] == genesis
            and final['close'] == close and final['slot'] == slot
            and final['claim'] == original['result']['claim'] and final['attempt'] == original['attempt']
            and final['state']['workOwner'] == final['state']['attemptOwner'] == final['claim'],
            'terminal Final differs from the signed Original')
    for stage in ('original', 'replay', 'final'):
        expected = original if stage == 'original' else json.loads(Path(journals[stage]).read_bytes())['packet']
        submitted = read(stage + '-submitted.json')
        block = read(stage + '-block.json')
        ids = published_ids(expected['result']['transactions'], block['transactions'])
        require(submitted['packet'] == expected and all(ids) and ids == submitted['transactionIds']
                and expected['reservation'] == original['reservation'], 'retained stage carriers differ: ' + stage)
    require(block['header']['hash'] == final['finalBlock'] and expected['result']['work'] == final['work'],
            'terminal work or accepted Final differs')
    certificates = read('certificates.json')
    require(certificates['certificates']['execCertificate'] == expected['certificate']
            and certificates['sink'] == final['selectedChild'] and certificates['execClose'] == close,
            'retained Final certificates differ')
    check_paid_consumer_cuts(final, read('replay-before.json'), certificates, read('pending-consumers.json'),
                             read('final-consumers.json'))
    relay, funding, service = read('relay.json'), read('funding-block.json'), read('service-plan.json')
    award, staged = read('award-packet.json'), read('award-staged.json')
    packet = award['result']
    require(award['attempt'] == staged['attempt'] == final['attempt'] and award['close'] == close
            and packet['claim'] == staged['claim'] == final['claim'] and packet['work'] == final['work']
            and packet['source'] == staged['source'] == relay['source'] == funding['header']['hash']
            and packet['sourceParent'] == service['selectedParent'] == funding['verboseData']['selectedParentHash']
            and service['firstDaa'] <= funding['header']['daaScore'] <= service['lastDaa']
            and packet['transactionIds'] == staged['transactionIds'] and len(set(staged['transactionIds'])) == 3,
            'funding or award belongs to another paid job')
    signed_path = trial.parent / 'clock/signed-award.json'
    require(signed_path.is_file() and not signed_path.is_symlink(), 'missing signed first award')
    signed = json.loads(signed_path.read_bytes())
    require(len(packet['transactions']) == 3 and all(
            sum(signed_carrier(row) == signed_carrier(tx) for row in signed['transactions']) == 1
            for tx in packet['transactions']), 'first award differs from staged carriers')
    storage = read('storage-at-final.json')
    require(len(storage['nodes']) == 3 and {node['peer'] for node in storage['nodes']} == set(relay['nodeIds'])
            and storage['tip'] == final['selectedChild'], 'first relay uses a different Final cut')
    require(signed['header']['hash'] == relay['awardBlock'] and relay['genesis'] == genesis
            and relay['report']['type'] == 'success' and len(relay['ports']) == len(set(relay['ports'])) == 3
            and len(relay['nodeIds']) == len(set(relay['nodeIds'])) == 3 and all(relay['nodeIds'])
            and relay['submittedPort'] == relay['ports'][0] and set(map(int, relay['selectedAfterMs'])) == set(relay['ports']),
            'incomplete first award relay')
    return final


def open_before_original(paid, source, generator):
    """Read the stopped live generation, from its accepted close, reusing any journaled signed Original."""
    import subprocess
    root = source.resolve(strict=True)
    require(root != paid.work and root.stat().st_dev == paid.work.parent.stat().st_dev, 'resume needs fresh report on the same volume')
    config, trial = root/'config', root/'paid-final'
    receipt = json.loads((root/'paid-bootstrap.json').read_text())
    stored = json.loads((config/'paid/close.json').read_text())
    submitted = json.loads((trial/'close-submitted.json').read_text())['packet']
    close = json.loads((trial/'close-block.json').read_text())['header']['hash']
    job = paid.job
    require(job['fee_cap'] == stored['close_funding']['fee_cap'], 'retained fee cap differs')
    for field in ('decode_limit','max_leaves','deadline_exclusive'):
        require(job[field] == stored[field], 'paid job differs in ' + field)
    for field in ('job','tokenizer','artifact'):
        require(Path(stored[field]).resolve(strict=True) == Path(job[field]), 'paid input differs in ' + field)
    require((job['limits'],job['price_limits'],job['quote_deadline']) ==
            (stored['quote']['limits'],stored['quote']['price_limits'],stored['quote']['deadline']), 'different signed quote terms')
    require(bool(job.get('launch_award')) == (config/'paid/award.json').is_file(), 'retained archival and funding configuration changed')
    terms = job_terms(job)
    require(receipt.get('terms', terms) == terms, 'retained job terms or input bytes differ')
    check_launch_terms(root, receipt['genesis'], terms, job)
    clock_dir = root / 'clock'
    lineage = root/'paid-pre-original-session.json'
    prior = json.loads(lineage.read_text()) if lineage.exists() else {}
    relay_paths = prior.get('relayReports', [])
    require(isinstance(relay_paths, list) and len(set(relay_paths)) == len(relay_paths), 'invalid first-relay lineage')
    relay = Path(relay_paths[0]) if relay_paths else None
    signed = retained_original(trial, close, initial=True, check_terminal=False)
    original = json.loads(Path(signed).read_text()) if signed else None
    journals = retained_publications(trial, receipt['genesis'], close, original)
    if lineage.exists():
        require(prior['close'] == close and prior.get('terms', terms) == terms, 'last run belongs to a different paid close or job')
        clock_dir = Path(prior['clock'])
        previous = prior.get('signedOriginal') or signed
        if signed and previous != signed:
            require(json.loads(Path(previous).read_text()) == json.loads(Path(signed).read_text()),
                    'signed Original changed between runs')
        latest = clock_dir.parent/'paid-final'
        signed = retained_original(latest, close, previous, check_terminal=False)
        original = json.loads(Path(signed).read_text()) if signed else None
        inherited = prior.get('stageJournals', {})
        for stage in journals.keys() & inherited.keys():
            require(json.loads(Path(inherited[stage]).read_text()) == json.loads(Path(journals[stage]).read_text()),
                    'signed publication changed between runs')
        journals = retained_publications(latest, receipt['genesis'], close, original, {**journals, **inherited})
    latest = clock_dir.parent/'paid-final'
    if relay is None:
        relay = next((p for p in (trial, latest) if (p/'result.json').exists() or (p/'relay.json').exists()), None)
    if relay is not None:
        require(job.get('launch_award') and not job.get('stop_at_mature'), 'terminal job requires award continuation')
        require(relay.name == 'paid-final' and relay.resolve(strict=True) == relay
                and relay.stat().st_dev == root.stat().st_dev, 'invalid original relay report')
        binding = relay.parent/'paid-launch-terms.json'
        require(binding.is_file() and json.loads(binding.read_bytes()) == dict(genesis=receipt['genesis'], terms=terms,
                launch=launch_terms(job)), 'cannot verify original launch job and duty configuration')
        require(json.loads((relay/'relay.json').read_bytes())['consensusParamsId'] == receipt['schedule']['consensusParamsId'],
                'first relay uses different consensus parameters')
        retained_relay(relay, receipt['genesis'], close, submitted['slot'], original, journals)
        if not relay_paths:
            relay_paths = [str(relay)]
        if str(latest) != relay_paths[-1]:
            require(str(latest) not in relay_paths, 'cyclic first-relay lineage')
            relay_paths.append(str(latest))
        for report in map(Path, relay_paths):
            require(report.is_absolute() and report.name == 'paid-final' and not report.is_symlink()
                    and report.parent.resolve(strict=True) == report.parent and report.parent.stat().st_dev == root.stat().st_dev,
                    'invalid prior relay report')
            for name in ('result.json','relay.json'):
                if (report/name).exists():
                    require((report/name).read_bytes() == (relay/name).read_bytes(), 'conflicting terminal or first relay receipt')
    clock = json.loads((clock_dir/'clock.json').read_text())
    require(clock['genesis'] == receipt['genesis'], 'retained clock belongs to another chain')
    # The last permit names an actual agreed parent. A validated successor may
    # also have landed before the controller stopped. Confirm ancestry on all
    # reopened nodes instead of adopting a sampled header as the head.
    last = clock_dir/'heartbeat-permit.json'
    if not last.exists() and not lineage.exists():
        raise ValueError('no retained agreed parent for the initial close run')
    anchor = json.loads(last.read_text())['sink'] if last.exists() else prior['tip']
    for i in range(3):
        require(len(list((root/f'db-{i}').glob('*/datadir/meta/CURRENT'))) == 1
                and len(list((root/f'db-{i}').glob('*/palw-panel'))) == 1, 'missing original node DB or signing state')
    fees = []
    for i in range(4):
        holder = config/f'holder-{i}'
        require((holder/'custody').is_dir() and (holder/'signing.seed').is_file(), 'missing retained TB1 custody')
        rows = json.loads((holder/'ready-fees.json').read_text())
        points = [p for group in rows['outpoints'] for p in group if p]
        if i == 0:
            points.extend([rows['preparation']['outpoint'], rows['panel_close']['outpoint'],
                           *rows['publication']['batch_outpoints'], *rows['publication']['certificate_outpoints']])
        parts = [p.rsplit(':',1) for p in points]
        require(len({tx for tx,_ in parts}) == 1, 'mixed fee split transaction identities')
        fees.append(f"{parts[0][0]}:{1+max(int(n) for _,n in parts)}")
    fees.append(receipt['feeSplit']+':19')
    seats = json.loads(subprocess.check_output([generator, '--paid-resume-seats', config, *fees], timeout=45))
    require([s['bond'] for s in seats] == receipt['verifierBonds'], 'retained verifier identities differ')
    original = json.loads((config/'paid/original.json').read_text())['operation']
    replay = json.loads((config/'paid/replay.json').read_text())['operation']
    meta = dict(**receipt['schedule'], paid=dict(prefix=receipt['schedule']['windows'][0][0]-17, floorSeats=seats,
                producerBond=original['producer_bond'], fundingBond=stored['quote']['funding_bond'],
                panelKeys=replay['panel_seeds'], split=json.loads((config/'paid/split.json').read_text())))
    return dict(bootstrap=receipt, meta=meta, terms=terms, dataRoot=str(root), clockMs=clock['timestampMs'], initialTip=anchor, state=dict(stage='before-original',
                tip=anchor, genesis=receipt['genesis'], close=close, slot=submitted['slot'], registrationKey=submitted['registrationKey'],
                freeze=submitted['freeze'], signedOriginal=signed, stageJournals=journals,
                **(dict(relayTrial=str(relay), relayReports=relay_paths) if relay is not None else {})))
