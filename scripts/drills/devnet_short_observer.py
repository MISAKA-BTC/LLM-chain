"""Close the selected two-Job diagnostic without granting a long-run verdict."""
from hashlib import sha256
import json

from devnet_mining_evidence import PAIR, a05, save_close
from devnet_suites import KIND
from devnet_verification import evidence_digest, require, unique
from paid_archive_file import read_public
from tb1_short_plan import _publish, _encode


def first_observation(root, observer):
    pins = []
    try:
        raw = read_public(root, 'first-selected.json', 8192)
        require(sha256(raw).hexdigest() == observer.first_sha256, 'changed first Final marker')
        mark = json.loads(raw, object_pairs_hook=unique)
        pins.append(dict(path='first-selected.json', sha256=observer.first_sha256))
        report = 'first-paid-final/report.json'
        if getattr(observer,'direct',False):
            from devnet_genesis_service import START,RESIDENT
            first, = observer.direct_records(mark)
            for name in (report,START,RESIDENT):
                pins.append(dict(path=name,sha256=evidence_digest(root,name)))
            return dict(status='PARTIAL',result='初代の有償Finalと独立承認を8台の選択履歴で確認',
                        claim=first['claim'],finalBlock=first['finalBlock'],sources=pins,
                        next='実推論・完全再実行の原本と無人性を同一会期で照合')
        raw = read_public(root, report, 4 << 20)
        require(sha256(raw).hexdigest() == mark['reportSha256'], 'changed first Final report')
        doc = json.loads(raw, object_pairs_hook=unique)
        pins.append(dict(path=report, sha256=mark['reportSha256']))
        state = 'first-paid-final/final-state.borsh'
        digest = evidence_digest(root, state)
        require(digest == doc['carriage']['sha256'], 'changed first Final state')
        pins.append(dict(path=state, sha256=digest))
        return dict(status='PARTIAL', result='4台で初回FinalとG14を観測。無人性は別途確認',
                    claim=mark['claim'], finalBlock=mark['finalBlock'], sources=pins,
                    next='通常運転の署名記録と手動介入の有無を同一会期で照合')
    except (ValueError, TypeError, OSError, KeyError) as exc:
        return dict(status='FAIL', result=f'初回Finalの保存状態が不一致 {exc}', sources=pins,
                    next='選択履歴と保存処理を点検し、新会期で再検証')


def close_series(observer, completed):
    root = observer.ledger.parent
    raw = read_public(root, observer.ledger.name, 4 << 20)
    data = json.loads(raw, object_pairs_hook=unique)
    save_close(observer.ledger, completed=completed, node_exits=observer.node_exits,
               worker_exits=observer.worker_exits, reader_exit=getattr(observer.child, 'returncode', None))
    pair = a05(root, data, observer.live_peers)
    pins = {p['path']: p['sha256'] for p in pair['sources']}
    if observer.pair_sha256 is not None and pins.get(PAIR) != observer.pair_sha256:
        pair.update(status='FAIL', result='運転終了時に連続Finalの原本が変化', next='原本と選択履歴を再確認')
    if getattr(observer,'intake_sha256',None) is not None:
        from devnet_genesis_service import INTAKE
        if pins.get(INTAKE) != observer.intake_sha256:
            pair.update(status='FAIL',result='運転終了時に後続Jobの受理記録が変化',next='原本と選択履歴を再確認')
    rows = {'A05': pair}
    if getattr(observer,'direct',False) and observer.first_sha256 is None and (root/'first-selected.json').exists():
        # Supervisor shutdown can race the next poll after the reader publishes.
        try:
            observer.observe_first()
        except (OSError, KeyError, TypeError, ValueError, IndexError, AttributeError) as exc:
            rows['A04'] = dict(status='FAIL',result=f'初回Finalの照合不一致 {exc}',sources=[],
                               next='初回Finalの保存原本を再確認')
    if observer.first_sha256 is not None:
        rows['A04'] = first_observation(root, observer)
    folder = root/'suites'
    folder.mkdir(mode=0o700, exist_ok=True)
    require(folder.resolve(strict=True) == folder, 'unexpected suite directory')
    common = {k: data[k] for k in ('session', 'profile', 'commit', 'binarySha256')}
    report = dict(common, kind=KIND, suite='mining', ledgerSha256=sha256(raw).hexdigest(),
                  genesis=observer.plan['genesis'], peers=observer.live_peers, observations=rows)
    if observer.clock.operation:
        report['activeMs'] = [observer.clock.operation['monotonicNs']//1_000_000,
                              observer.stopped_ns//1_000_000]
    _publish(folder/'mining.json', _encode(report), lambda _: None)
    return ('A04' in rows and pair.get('finals') is not None and all(r['status'] != 'FAIL' for r in rows.values())
            and rows['A04']['claim'] == pair['finals'][0]['claim'])
