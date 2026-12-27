"""Prepare the independent, read-only Final replay with two interrupted receivers."""
import argparse
import json
import os
from pathlib import Path

from devnet_verification import audit, create
from testnet12_tb1_fork_plan import checkpoint_profile
from testnet12_tb1_restore_fleet import digest, store

RESTORED = (0, 1, 4, 5)
CONTROL = (2, 3)
RESTART = (6, 7)
ALL = range(8)
LIMITS = dict(heartbeat=0, seconds=300, fees=0, signers=0, workers=0, paidJobs=0, awards=0)


def pins():
    return {'darwin':digest(Path(__file__).with_name('palw_macos_node_samples.py'))} | {name: digest(Path(__file__).with_name('testnet12_tb1_'+name+'.py'))
            for name in ('replay', 'replay_plan', 'replay_metrics', 'fork_fleet', 'restore_fleet', 'trial_local')}


def plan(session, profile):
    data = create(session)
    data['profile'] = json.dumps(profile, ensure_ascii=False, sort_keys=True)
    for row in data['cases']:
        row['plan'] = (row['criterion'] + '。隔離8台の停止Final複製4台と空DB4台で比較。'
                       '選択履歴・21入力・Court・報酬をreplay/に保存。新規署名・支出・時計更新は行わず、'
                       '必要な前提と再開条件を個別記録。')
        if row['id'] == 'B13':
            if profile.get('interruptResolution'):
                row['plan'] += ('全本文取得後の選択状態反映中に停止。孤立再起動後にP2P再接続前の全本文と'
                                '受理履歴・Court・支払先入力を検査し、本文の再取得を認めない。')
                continue
            row['plan'] += 'PrunedとArchival各1台を本文同期中に通常停止。再接続前の保存済み本文、再開時の不足数と最終履歴を検査。'
        if row['id'] == 'B14':
            row['plan'] += '中断なしの対照2台と再開2台のプロセス別処理数、経過、通信、資源使用量を測る。'
    return data


def prepare(checkpoint, pin, node_sha, out, resolution=False):
    profile = checkpoint_profile(checkpoint.parent, checkpoint, pin, node_sha, out)
    driver = Path(__file__).with_name('testnet12_tb1_replay.py')
    profile.update(profile='停止Finalからの初期同期の中断・復元。原本不変、時計固定、署名・送信作業なし。',
                   driver=str(driver), scriptPin=digest(driver), scripts=pins(), ports=[45500],
                   limits=LIMITS, interruptResolution=resolution, controls=list(CONTROL), restart=list(RESTART), restored=list(RESTORED))
    data = plan(out.name, profile)
    out.mkdir(mode=0o700)
    for name, content in [('source',profile), ('plan',data), ('verification',data)]:
        store(out/(name+'.json'), content)
    store(out/'ready.json', audit(out/'verification.json', ready=True))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--digest', required=True)
    parser.add_argument('--node-sha256', required=True)
    parser.add_argument('--interrupt-resolution', action='store_true',
                        help='interrupt after all bodies arrive, before virtual resolution finishes')
    args = parser.parse_args()
    os.umask(0o077)
    prepare(args.checkpoint, args.digest, args.node_sha256, args.output, args.interrupt_resolution)
