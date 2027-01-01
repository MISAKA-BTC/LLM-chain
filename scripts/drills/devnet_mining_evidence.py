"""Read the selected-series observer's real Final pair after supervisor shutdown.

The short run does not yet capture per-claim fees or an intervention audit.
Keep the checked pair as partial evidence for A05, never as a qualification.
"""
from hashlib import sha256
import json
from pathlib import Path

from devnet_network_parity import digest
from devnet_suites import verify_live
from devnet_verification import require, text, unique
from paid_archive_file import read_public
from protected_claim_observation import hash64, unsigned
from tb1_paid_limits import _json, _save
from tb1_recovery_request import GENESIS
from tb1_selected_series import ordered, verify_fleets


PAIR = "selected-pair.json"
CLOSE = "mining-close.json"
KEYS = ("session", "profile", "commit", "binarySha256", "launchSha256")


def save_close(ledger, *, completed, node_exits, worker_exits, reader_exit):
    """Record actual exit codes, including incomplete runs. Never replace evidence."""
    ledger = Path(ledger)
    root = ledger.parent
    raw = read_public(root, ledger.name, 4 << 20)
    data = json.loads(raw, object_pairs_hook=unique)
    try:
        pair = sha256(read_public(root, PAIR, 128 << 10)).hexdigest()
    except FileNotFoundError:
        pair = None
    record = {key: data[key] for key in KEYS}
    if 'directGenesis' in data:
        from devnet_genesis_service import INTAKE
        try:
            record['intakeSha256'] = sha256(read_public(root, INTAKE, 32 << 20)).hexdigest()
        except FileNotFoundError:
            record['intakeSha256'] = None
    record.update(openingLedger=ledger.name, ledgerSha256=sha256(raw).hexdigest(),
                  selectedPairSha256=pair, completed=completed, nodeExits=node_exits,
                  workerExits=worker_exits, readerExit=reader_exit)
    _save(root / CLOSE, record)


def _final(report, claim, fleet, launch, peers):
    final, replay = report["final"], report["workerReplay"]
    point, carriage = fleet["checkpoint"], report["carriage"]
    require(_json(point) == _json(report["fleet"]["checkpoint"]), "different Final checkpoint")
    require(report["scope"] == "isolated paid Final only" and final["ordinaryPaidFinal"] is True
            and "restart" not in final and final["genesis"] == point["genesis"] == launch["genesis"]
            and final["params"] == point["params"] == launch["consensusParamsId"]
            and final["schedule"] == point["schedule"] == launch["consensusScheduleId"]
            and hash64(final["finalBlock"]) == final["point"] == point["parent"] == carriage["parent"]
            and hash64(final["committingChild"]) == point["block"]
            and hash64(point["palwCommitment"]) == final["committedRoot"]
            and hash64(point["parentStateRoot"]) == carriage["root"],
            "wrong Final state, parent or committing child")
    g14 = final["g14Approval"]
    require(hash64(claim) == final["claim"] == replay["claim"]
            and unsigned(replay["matchingPositions"]) > 0 and unsigned(replay["matchingRoots"]) == 4
            and all(digest(replay[k]) for k in ("producerJournalSha256", "replayJournalSha256"))
            and hash64(g14["actor"]) == replay["actor"] == final["actor"]
            and g14["actor"] not in (hash64(g14["producerActor"]), hash64(g14["executorActor"]))
            and hash64(g14["duty"]) == replay["duty"] == final["duty"]
            and hash64(g14["block"]) == replay["approvalBlock"] == final["approvalBlock"],
            "missing independent paid replay")
    daa, deadline = unsigned(final["finalDaa"]), unsigned(final["deadline"])
    require(daa == unsigned(point["parentDaa"]) == unsigned(final["daa"]) <= point["daa"]
            and unsigned(final["winner"]["closeDaa"]) <= unsigned(final["winner"]["originalDaa"])
            <= unsigned(g14["daa"]) <= daa and g14["daa"] < deadline, "invalid selected Court clock")
    if final["court"] == "PostFinalNotice":
        terms = final["postFinal"]
        require(daa + unsigned(terms["noticeWidthDaa"]) == unsigned(terms["noticeUntilDaa"]) > daa
                and unsigned(terms["minerLiabilitySompi"]) and unsigned(terms["panelLiabilitySompi"]),
                "different post-Final terms")
    else:
        require(final["court"] == "ReplayVerified" and "postFinal" not in final and daa >= deadline,
                "unconfirmed Court outcome")
    return dict(job=hash64(final["winner"]["registration"]), claim=claim, finalBlock=final["finalBlock"],
                g14Claim=replay["claim"], finalClaim=final["claim"], paid=True, inference=True, fullReplay=True,
                peers={peer: [claim, point["parent"]] for peer in peers},
                court=final["court"], deadline=deadline)


def a05(root, data, peers):
    """Return one mining observation. Retain source digests even for partial results."""
    root = Path(root)
    pins = []
    result = dict(case="A05", mode="live", sources=pins, **{k: data[k] for k in KEYS})

    def read(name, limit=4 << 20, *, expected=None, binary=False):
        raw = read_public(root, name, limit)
        pin = sha256(raw).hexdigest()
        pins.append(dict(path=name, sha256=pin))
        require(expected is None or pin == expected, "changed evidence " + name)
        return len(raw) if binary else json.loads(raw, object_pairs_hook=unique)

    try:
        close = read(CLOSE)
        checksum = close.pop("recordSha256")
        require(checksum == sha256(_json(close)).hexdigest()
                and all(close[k] == data[k] for k in KEYS), "changed shutdown record or run")
        ledger = close["openingLedger"]
        require(Path(ledger).name == ledger and digest(close["ledgerSha256"])
                and _json(read(ledger, expected=close["ledgerSha256"])) == _json(data), "different opening ledger")
        launch = read("launch.json", expected=data["launchSha256"])
        require(launch["clock"] == {"mode": "wall"} and launch["firstPaidFinal"]["selectedSeries"] is True
                and launch.get("network", "devnet-1") == "devnet-1" and hash64(launch["genesis"]) != GENESIS
                and launch["sourceCommit"] == data["commit"] and launch["nodeBinary"]["sha256"] == data["binarySha256"]
                and launch["session"] == data["session"], "different isolated launch")
        pair = None
        if close["selectedPairSha256"] is not None:
            require(digest(close["selectedPairSha256"]), "missing pair digest")
            pair = read(PAIR, 128 << 10, expected=close["selectedPairSha256"])
            require(isinstance(pair,dict), 'invalid Final pair')
        elif close.get('intakeSha256') is None:
            raise FileNotFoundError(PAIR)
        if 'directService' in launch or 'directGenesis' in data:
            from devnet_genesis_service import checked_snapshots
            from tb1_selected_series import direct_targets
            require(data['directGenesis']==launch['genesis'],'missing direct opening ledger')
            mark = read('first-selected.json',8192)
            scope = dict(direct_targets(launch),launchSha256=data['launchSha256'],ledgerSha256=close['ledgerSha256'],
                         baseline=hash64(mark['workerStart']))
            if pair is None:
                admission = checked_snapshots(read,scope,peers,mark,intake_sha256=close['intakeSha256'])
                result.update(status='PARTIAL',secondJob=admission,
                              result='初回Final後の後続Job受理を8台で照合。後続Finalは未確認',
                              next='同一会期の選択履歴で後続Claim、完全再実行とFinalを照合')
                return result
            if 'intakeSha256' in close:
                require(digest(close['intakeSha256']) and pair.get('intakeSha256')==close['intakeSha256'],
                        'second Job receipt differs from shutdown record')
            finals = checked_snapshots(read,scope,peers,mark,pair)
            clean = (close['completed'] is True and len(close['nodeExits']) == 8
                     and len(close['workerExits']) == len(launch['workers'])
                     and all(type(c) is int and c == 0 for c in [*close['nodeExits'],*close['workerExits'],close['readerExit']]))
            reason = '初代の同一任期で、初回Final選択後に受理した別JobのFinalを8台で照合。'
            result.update(status='PARTIAL',finals=finals,assignment=finals[0]['assignment'],
                          result=reason+('' if clean else '終了記録を要確認。')+'実推論・再実行の原本、実費と無人性は別判定',
                          next='同一会期で署名、実費、全終了記録と人手介入の有無を照合')
            return result
        require(pair["scope"] == "two isolated paid Finals" and pair["qualification"] is False
                and pair["launchSha256"] == data["launchSha256"] and hash64(pair["workerStart"])
                and text(pair["selector"]), "wrong series, selector or launch")
        if len(peers) < 8 or len(pair["fleets"]) < 2 or any(len(f["nodes"]) < 8 for f in pair["fleets"]):
            raise KeyError("8台の観測不足")
        require(len(peers) == len(set(peers)) == 8, "different observer identities")
        reports, finals = [], []
        for folder, pin, claim, fleet in zip(("first-paid-final", "second-paid-final"),
                                             pair["reports"], pair["claims"], pair["fleets"], strict=True):
            require(digest(pin), "missing Final report digest")
            report = read(folder + "/report.json", expected=pin)
            carriage = report["carriage"]
            require(digest(carriage["sha256"]) and unsigned(carriage["bytes"]) > 0 and
                    read(folder + "/final-state.borsh", 64 << 20, expected=carriage["sha256"], binary=True)
                    == carriage["bytes"], "changed retained parent state")
            final = _final(report, claim, fleet, launch, peers)
            reports.append(report)
            finals.append(final)
        if any(len(f["nodes"]) < 8 for f in pair["fleets"]):
            raise FileNotFoundError("8台分の観測が未収録")
        verify_fleets(reports, pair["fleets"], expected_peers=peers)
        ordered(*reports, selector=pair["selector"])
        first, second = pair["fleets"]
        require(unsigned(first["checkpoint"]["blue"])
                < unsigned(second["checkpoint"]["blue"]), "reversed Final observations")
        finals[1]["previousFinal"] = finals[0]["finalBlock"]
        verify_live("A05", dict(finals=finals))
        result.update(finals=finals, signals={key: dict(mode="live", source=PAIR, ok=True)
                                             for key in ("peerAgreement", "continuousFinals", "court")})
        exits = [*close["nodeExits"], *close["workerExits"], close["readerExit"]]
        clean = (close["completed"] is True and len(close["nodeExits"]) == 8
                 and len(close["workerExits"]) == len(launch["workers"]) > 0
                 and all(type(code) is int and code == 0 for code in exits))
        reason = "同じ8台で連続する2件のFinal、選択親子、状態、期限とCourtを照合。"
        if not clean:
            reason += "全プロセスの正常終了を未確認。"
        result.update(status="PARTIAL", result=reason + "実費と無人運転の裏付けが未収録",
                      next="同一会期で実費、手動介入の有無と全終了記録を照合")
    except (FileNotFoundError, KeyError) as exc:
        result.update(status="PARTIAL" if pins else "BLOCKED", result=f"連続Finalの原本不足 {exc}",
                      next="同一会期で8台の選択状態、Courtと終了記録を収集")
    except (OSError, TypeError, ValueError, IndexError, AttributeError) as exc:
        result.update(status="FAIL", result=f"連続Finalの照合不一致 {exc}",
                      next="原本と起動候補を照合し、不一致を解消して新会期で再検証")
    return result
