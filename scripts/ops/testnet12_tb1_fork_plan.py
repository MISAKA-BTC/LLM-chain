"""Prepare a new 46-row fork plan from a closed isolated session. Never start a node here."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import time

from devnet_verification import SOURCE, audit, create
from testnet12_tb1_restore_fleet import digest, inventory, load, local, require, source, store


def plan(name, profile):
    data = create(name)
    data['profile'] = json.dumps(profile, ensure_ascii=False, sort_keys=True)
    for row in data['cases']:
        if profile.get('nativeMerge'):
            row['plan'] = (row['criterion'] + '。通常の合流ブロックの両親・収録・選択履歴・21入力をfork/に保存。'
                           '試験からブロックを構築・再送しない。未実証の遷移と再開条件を個別に記録。')
            continue
        if 'forkSession' in profile:
            row['plan'] = (row['criterion'] + '。再編済みの停止DBから4台復元し、新規4台で初期同期。'
                           'sync/に先端・仮想親、選択履歴、Courtと21入力を保存。'
                           '署名・採掘・追加支払・時計操作を要する項目の前提と再開条件を記録。')
            if profile.get('relaySingleHeartbeat'):
                row['plan'] += (' 初期同期後30秒の先端を別記録し、短枝が全新規台で未到達の場合だけ'
                                '保存済みHeartbeatを新規1台へ1回再搬送して3台への伝播を追う。')
            continue
        row['plan'] = (row['criterion'] + '。本会期は停止DBの複製上で4台ずつ分断し、1対3のHeartbeatと再接続を観測。'
                       'fork/に選択枝、Court契約と21入力を保存。追加の署名や取引を要する工程は前提と再開条件を記録。')
        if row['id'] in ('A13', 'B13', 'C06'):
            row['plan'] += (' 各枝の親、短枝からの撤去・追加、全台の選択履歴、資産、受賞記録と期限を照合。'
                            '複数親を持つ新ブロック、受賞後の再編、長期同期は個別に実証する。')
    return data


def seal(folder):
    """Hash only local files. Never follow paths supplied in a checksum list."""
    lines = []
    for f in sorted(folder.rglob('*'), key=lambda p: p.as_posix().encode()):
        require(not f.is_symlink(), 'symlink in evidence')
        if f == folder/'files.sha256' or f.is_dir():
            continue
        require(f.is_file(), 'unexpected evidence entry')
        name = f.relative_to(folder)
        lines.append(f'{digest(f)}  ../evidence/{folder.name}/{name}\n')
    return hashlib.sha256(''.join(lines).encode()).hexdigest()


def sync_profile(folder, checksum, profile):
    root = folder/'fork'
    require(folder.resolve(strict=True) == folder and digest(folder/'files.sha256') == checksum
            and seal(folder) == checksum, 'different sealed fork session')
    require(audit(folder/'verification.json', close=True)['session'] == folder.name
            and load(folder/'source.json')['checkpointPin'] == profile['checkpointPin']
            and load(root/'stopped.json')['exits'] == [0]*8 and load(root/'stopped.json')['originalUnchanged']
            and (folder/'run.exit').read_text().strip() == '0', 'fork session incomplete')
    driver = Path(__file__).with_name('testnet12_tb1_fork_sync.py')
    observed = load(root/'observed.json')
    profile.update(profile='再編済みDBの再起動と初期同期。署名、採掘、時刻操作なし。',
                   forkSession=str(folder), forkPin=checksum, forkClock=digest(root/'run/clock'),
                   forkTip=observed.get('mergedTip') or observed['long'][-1], mergedHistory=observed['mergeBlock'], ports=[45400],
                   original=[inventory(root/f'node-{i}/db') for i in range(1, 9)],
                   limits=dict(profile['limits'], heartbeat=0, seconds=300),
                   driver=str(driver), scriptPin=digest(driver))


def checkpoint_profile(origin, checkpoint, pin, node_sha, out):
    require(origin.is_absolute() and origin == origin.resolve(strict=True) and checkpoint.parent == origin
            and out.parent == origin.parent and out == out.resolve() and not os.path.lexists(out),
            'expected new sibling of closed session')
    ledger = origin/'verification.json'
    require(audit(ledger, close=True)['session'] == origin.name, 'different closed session')
    old = json.loads(load(ledger)['profile'])
    session = Path(old['DB'])
    require(session.is_absolute() and session.resolve(strict=True) == session and not out.is_relative_to(session)
            and digest(SOURCE) == old['catalog'] and old['binaries'][local.NODE]['sha256'] == node_sha,
            'different source, binary or catalog')
    cfg, after, anchor, end, *_ = source(session, checkpoint, pin, node_sha)
    require(old['genesis'] == after['genesis'] and old['native'] == anchor['source']
            and all(old['binaries'][k] == v for k, v in cfg['build']['outputs'].items()), 'different native build or genesis')
    driver = Path(__file__).with_name('testnet12_tb1_fork_fleet.py')
    profile = {k:old[k] for k in ('native', 'features', 'catalog', 'genesis', 'binaries', 'manifest',
                                   'schedule', 'consensus')}
    profile.update(profile='停止DB複製の隔離再編。署名、支払、新規Jobなし。', OS=platform.platform(),
                   registered=time.strftime('%F %T %z'), DB=str(out), sourceDB=str(session),
                   sourceLedger=str(ledger), sourceLedgerSHA=digest(ledger), checkpoint=str(checkpoint),
                   checkpointPin=pin, nodeSHA=node_sha, driver=str(driver), scriptPin=digest(driver),
                   config=digest(session/'start.json'), clock=digest(session/'run/clock'), point=end['row'],
                   peers=[4, 4], ports=[45300],
                   limits=dict(heartbeat=4, seconds=600, fees=0, signers=0, workers=0, paidJobs=0, awards=0))
    return profile


def prepare(origin, checkpoint, pin, node_sha, out, fork=None, checksum=None, relay=False, merge=False):
    profile = checkpoint_profile(origin, checkpoint, pin, node_sha, out)
    require(not merge or not (fork or checksum or relay), 'merge is a creation mode only')
    if merge:
        profile.update(nativeMerge=True, limits=dict(profile['limits'], heartbeat=5))
    require(not relay or fork, 'relay requires a stopped fork')
    if fork or checksum:
        require(fork and checksum and fork.parent == out.parent and fork != origin, 'invalid fork source')
        sync_profile(fork, checksum, profile)
        require(not (profile['mergedHistory'] and relay), 'manual relay forbidden for merged history')
        profile['relaySingleHeartbeat'] = relay
    if merge or profile.get('mergedHistory'):
        profile['mergePin'] = digest(Path(__file__).with_name('testnet12_tb1_fork_merge.py'))
    data = plan(out.name, profile)
    out.mkdir(mode=0o700)
    store(out/'source.json', profile)
    store(out/'plan.json', data)
    store(out/'verification.json', data)
    store(out/'ready.json', audit(out/'verification.json', ready=True))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--digest', required=True)
    parser.add_argument('--node-sha256', required=True)
    parser.add_argument('--fork-session', type=Path)
    parser.add_argument('--fork-digest', help='SHA256 of files.sha256 for the stopped fork session')
    parser.add_argument('--relay-single-heartbeat', action='store_true',
                        help='after passive IBD, relay the retained side block once to one empty-start peer')
    parser.add_argument('--native-merge', action='store_true', help='require a fifth heartbeat that joins both branches')
    args = parser.parse_args()
    os.umask(0o077)
    prepare(args.checkpoint.parent, args.checkpoint, args.digest, args.node_sha256, args.output,
            args.fork_session, args.fork_digest, args.relay_single_heartbeat, args.native_merge)
