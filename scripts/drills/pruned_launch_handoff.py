"""Prepare a stopped v9 paid consensus DB for the Step 4 TCP restore fixture.

Step 3 can produce the raw manifest with the settled local archival peer:
  tfo3-consumed-receipt --compare-virtual-utxos --paid-archive-handoff \
      CONFIG SALT CLAIM AWARD TIP STOPPED_ARCHIVAL_DB
The Step 5 --paid-handoff variant also compares two replicas and emits an
envelope. Both refer to the selected tip's applied PALW state root. Paths may
be relative to the manifest. The wire fixture independently reopens the
isolated copy and verifies the award, native tip, root and pruning data.
"""
import fcntl
import json
import os
from pathlib import Path
import shutil
import stat

from palw_devnet_volume import volume_free_bytes


from paid_profiles import PAID_PROFILES


def check_late_opening(opening, held, tip):
    from protected_claim_observation import hash64, require
    require(held['retentionOwed'] is True and opening['tip'] == hash64(tip)
            and all(opening[key] == hash64(held[key]) for key in ('claim', 'jobPin', 'traceRoot')),
            'late opening differs from the retained claim or selected tip')
    require(type(opening['negotiatedProtocol']) is int and opening['negotiatedProtocol'] >= 105,
            'late reader did not negotiate signed interval retrieval')
    require(type(held['bytes']) is int and held['bytes'] > 0, 'retained material length is missing')
    if held['bytes'] <= 16 << 20:
        require(opening['evidenceKind'] == 'signed-fpc1-interval-v1' and opening['answerBytes'] == held['bytes']
                and hash64(opening['answerSha3_512']) == hash64(held['sha3_512']),
                'received capture differs from the original retained material')
    else:
        require(opening['evidenceKind'] == 'signed-fpa1-interval-v1' and opening['answerBytes'] <= 16 << 20,
                'oversized capture did not use the bounded answer envelope')
    require(opening['producerBond'] == held['producerBond'] and opening['readerDistinctFromProducer'] is True
            and isinstance(opening['requesterBond'], str) and opening['requesterBond']
            and opening['requesterBond'] != held['producerBond'],
            'late opening lacks a distinct bonded requester')
    require(type(opening['interval']) is int and opening['interval'] == 0
            and all(type(opening[key]) is int and opening[key] > 0 for key in ('answerBytes', 'openingBytes', 'requestedDaa')),
            'late opening lacks the answer payload, interval payload or request DAA')


def prepare_handoff(path, scratch, resources, minimum_free, *, read_free=volume_free_bytes):
    if path.stat().st_size > 65536:
        raise ValueError('launch handoff exceeds 64 KiB')
    manifest = json.loads(path.read_text())
    if isinstance(manifest, dict) and 'handoff' in manifest:
        envelope = manifest
        manifest = envelope['handoff']
        if (not isinstance(manifest, dict) or envelope.get('matchingPeers') != 3
                or type(envelope.get('utxoRows')) is not int or envelope['utxoRows'] <= 0
                or envelope.get('selectedTip') != manifest.get('tip')):
            raise ValueError('three-peer handoff report has missing or inconsistent tip/UTXO evidence')
    fields = {'version', 'profile', 'salt', 'tb1Directory', 'archiveDb', 'genesis',
              'consensusParamsId', 'tip', 'stateRoot', 'claim', 'awardBlock'}
    if not isinstance(manifest, dict) or set(manifest) != fields:
        raise ValueError(f'launch handoff requires exactly {sorted(fields)}')
    if manifest['version'] != 1 or manifest['profile'] not in PAID_PROFILES:
        raise ValueError('expected a settled v9 private paid QF1 archival handoff')
    def referenced(key):
        return (path.parent / manifest[key]).resolve(strict=True)
    source = referenced('archiveDb')
    config = referenced('tb1Directory')
    if source.stat().st_dev != scratch.stat().st_dev or scratch.is_relative_to(source):
        raise ValueError('use a separate scratch directory on the stopped DB volume')
    if not config.is_dir():
        raise ValueError('missing public TB1 bootstrap directory')
    for name in ('CURRENT', 'LOCK'):
        if not stat.S_ISREG((source / name).lstat().st_mode):
            raise ValueError(f'expected {name} in an existing RocksDB directory')
    # RocksDB uses POSIX fcntl write locking. Keep a conflicting read lock
    # while holding links to the stopped archival generation.
    lock = resources.enter_context((source / 'LOCK').open('rb'))
    fcntl.lockf(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
    target = scratch / 'stopped-input'
    target.mkdir(mode=0o700)
    linked = mutable = 0
    for member in source.iterdir():
        name = member.name
        immutable = member.suffix in ('.sst', '.ldb', '.blob')
        metadata = name in ('CURRENT', 'IDENTITY') or name.startswith(('MANIFEST-', 'OPTIONS-'))
        wal = member.suffix == '.log' and member.stem.isdigit()
        if not (immutable or metadata or wal):
            continue
        info = member.lstat()
        if not stat.S_ISREG(info.st_mode):
            raise ValueError(f'unexpected member in RocksDB: {name}')
        destination = target / name
        if immutable:
            os.link(member, destination, follow_symlinks=False)
            linked += info.st_size
        else:
            if read_free(scratch) - info.st_size <= minimum_free:
                raise ValueError('copy of mutable RocksDB metadata/WAL would exhaust the run budget')
            with member.open('rb') as reader, destination.open('xb') as writer:
                shutil.copyfileobj(reader, writer, length=1 << 20)
            mutable += info.st_size
    if read_free(scratch) <= minimum_free:
        raise ValueError('stopped DB preparation exhausted the run budget')
    del manifest['archiveDb']
    manifest['tb1Directory'] = str(config)
    (scratch / 'launch-input.json').write_text(json.dumps(manifest))
    return dict(profile=manifest['profile'], archiveDb=str(source), linkedImmutableLogicalBytes=linked, copiedMutableLogicalBytes=mutable,
                sourceTip=manifest['tip'], sourceRoot=manifest['stateRoot'], claim=manifest['claim'],
                awardBlock=manifest['awardBlock'], genesis=manifest['genesis'], consensusParamsId=manifest['consensusParamsId'])
