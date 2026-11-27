"""Seal one cleanly stopped, in-place pre-replay cut of the real paid rehearsal."""
import hashlib
import json
import os
from pathlib import Path

from paid_moe3_source import publish
from protected_claim_observation import require

RETAINED = ('close-block.json', 'original-block.json', 'close-submitted.json', 'original-submitted.json')


def digest(path):
    with path.open('rb') as stream:
        before = os.fstat(stream.fileno())
        h = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024*1024), b''):
            h.update(chunk)
        after = path.stat()
        require(os.path.samestat(before, after) and before.st_size == after.st_size and before.st_mtime_ns == after.st_mtime_ns,
                'checkpoint input changed while being hashed')
        return h.hexdigest()


def journal_cut(root):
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
    for name in ('clock/clock.json','paid-bootstrap.json'):
        files[name] = digest(root/name)
    for name in RETAINED:
        path = root/'paid-final'/name
        files[str(path.relative_to(root))] = digest(path)
    return files


def job_terms(job):
    fields = ('decode_limit','max_leaves','deadline_exclusive','quote_deadline','limits','price_limits','fee_cap')
    return dict(launchAward=bool(job.get('launch_award')), terms={k:job[k] for k in fields}, job=digest(Path(job['job'])), tokenizer=digest(Path(job['tokenizer'])),
                artifact=str(Path(job['artifact']).resolve()), artifactSha256=digest(Path(job['artifact'])))


def seal(paid, result):
    root = paid.work
    checkpoint = dict(version=1, root=str(root), terms=job_terms(paid.job), journals=journal_cut(root),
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
    require(not paid.job.get('stop_at_mature'), 'resume must continue past the sealed boundary')
    require(manifest['journals'] == journal_cut(root), 'retained evidence or signing journals changed since the clean stop')
    return manifest
