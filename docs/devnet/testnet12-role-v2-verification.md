# 隔離devnetで新規ROLEの期限後解除を検証する

## 対象と現在の証跡

割当の受理DAAでROLEの解除規則が決まる。採択済みV2は証拠の元期限・席別の係争・原資と元lot・回収済み元本を照合する。受理済みのV1割当と旧8 BILIはその契約のまま保存する。[RFC-0006](../rfc/0006-tb1-randomness-and-release.md)・[RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md)

固定版 `1c2f9459d`、genesis `35932d9e…` の隔離1回は、実行時の決定ファイルで `roleV2Active=false`。同じ8ノードへの途中適用は行わない。旧genesis `bb5862d1…` のDAA 2033・2034・2035では4固有peer、計12観測の保存済みハッシュが一致し、8 lot・800,000,000 sompi・係争0件を確認した。V2の関数回帰では境界、Borsh往復、差分のrevert・apply、二重控除の防止を確認した。V2発効後の実ノード再起動・IBD・reorgは未実証。[旧台帳の証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-local-publish-verification-01/role-sweep-final.json)・[対象回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/test4/evidence/result.json)

## 次の独立運転の開始判断（35932d9e の終了証跡による検算）

**元の期限と7,200秒を維持すると、前回の進行速度では2世代目の解除照合まで到達しない。** 2世代の受付と2回の期限到達は別々に判定する。以下は停止済みgenesisの記録・原提案・8 holderの同一Borsh契約・stage policyを読み出した結果。新規genesisの運転開始や予算を承認する記録ではない。[入力ハッシュと再計算値](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-exec-window-feasibility-01/review.json)・[再計算スクリプト](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-exec-window-feasibility-01/inspect.py)

| 4席の割当 | V2を決める選択枝の遷移 | 役務期間（DAA、終端を含まない） | 証拠期限・解除可能DAA |
| --- | --- | --- | --- |
| 初期 | 正規復旧証書の受理。前回はDAA 48・Blue 98、その親状態をcommitした次のblockを4固有peerで照合 | 104〜1630 | 1694 |
| 後継 | 実選出後の `TB1CRA01` 受理。35932d9eは未成立。別genesis 72005980ではDAA 1600・Blue 3206に観測 | 1630〜1970 | 2034 |

同じ役務条件・同じ初回受理DAA 48を想定すると、前身の共通役務と復旧の発効が40なので、**41〜48**が両世代をV2にできる設定候補になる。新規genesisについては前身の全fork境界を検査し、開始前に8台で同じdescriptorを固定する。初期提案の有効期間はDAA 40以上103未満なので初回受理48は確約できない。両世代を対象にする場合、通常セットアップはV2発効以後・元の有効期間内に初期証書を受理する必要がある。49以降の発効で受付48の旧lotをV2へ変換する組合せ、および後継の受付後に発効して後継lotをV2にする組合せは不成立。後継では正規freeze Blue 3172、ROLE releaseの元窓 [1597,1629)、選出・証書・役務開始1630前の割当受理も必要。初回受理が48の場合、後継だけをV2にする発効候補は49〜1597（後継の正規受付以前）、1598〜1628（受付DAAが発効DAA以降となる場合に限る）。1629以降の発効では、この原窓での後継割当もV2にならない。各候補は前身の別forkとの重複を除く。将来の割当・選出は未確定とする。

役務担保は両世代とも4席×1 BILIで、期限が重なる間は合計8 BILI。8候補を対象とした採択済みstage表のPhase 8では、各役務に1,048,576バイトを予約する。必要最小量はEXEC 506,637、PANEL 504,885、ROLE 608,411バイトで、ROLEには元窓の同意・予定行1,137バイトとV2索引207バイト（割当ごと）を含む。2割当で計6,291,456バイトを予約し、元のstage partition 9,437,184バイトのうち3,145,728バイトが残る。開放待ち・係争中の既存予約、共有Court枠・Mass、最大同時3割当は選択枝の通常受付で改めて照合する。実走の最小SSD空きは24,804,450,304バイトで、この会期の停止基準24,719,239,750バイトに対する最小余裕は85,210,554バイトだった。Stageの予約額から、6時間の推論資料・DB複製・同期用ストレージの余力を結論づけることはできない。

| 前回の観測 | 起動後の経過秒 | 選択DAA |
| --- | ---: | ---: |
| 資本実効化1452以上の最初のサンプル | 6,085.60 | 1453 |
| 初回の証拠期限1694以上の最初のサンプル | 6,652.62 | 1697 |
| 最終サンプル | 7,197.97 | 1939 |
| 後継の証拠期限2034 | 未到達 | 残り95 DAA |

DAA 1453〜1939の実測は2.28884秒/DAA。等速外挿では2034到達が7,415.41秒で、上限を215.41秒超える。この見積りには期限後の選択子ブロック、4台の同一state root取得、係争処理の待ち時間を含まない。1遷移につき最大4席を走査し、未解決役務があれば解除を待つ。両世代の実証を同じ会期で見込むには、例えば同じ区間速度ならDAA 1453を開始後約5,870秒より早く通過し、さらに上記の観測余裕を実測で確保する。DAA 1453通過が前回同様6,085.60秒なら、その後は1.918秒/DAA以下が2034到達だけに必要になる。通常経路の短縮効果と資源余裕が確認できない段階で、同じ設定の再実行を両世代解除までの合格見込みに算入しない。4台の解除前後と元期限の証跡を保全してから、別途コピーでrestart・IBD・reorgの一致を実証する。

## 発効する構成の固定

以下は独立した隔離検証の準備手順。新規genesisと資金操作は該当する承認枠で実施する。公開用の発効DAAは別途決定する。今回追加した引数は次の固定版に含め、隔離Node・paid-devnet対応CLI・メタデータ検証器を同じ版からビルドしてSHA-256を記録する。

既承認の独立したdevnet-1のgenesis manifestとeconomicsを用意する。以下の `NODE` は隔離ノード、`VERIFIER` は `verify-paid-devnet`、`MANIFEST` と `ECONOMICS` は絶対パス、`MANIFEST_SHA` は固定済みのmanifest SHA-256。証跡は新規の作業ディレクトリで作る。次は個別GC2オーバーレイを使用しないpaid-devnet検証の例。次の運転の発効DAAを `ROLE_DAA` に明示する。共通役務・担保の発効後で既存のfork境界と重ならず、観測する新規割当の受理DAAまでに到達可能な値を使う。

```sh
set -eu
: "${NODE:?}" "${VERIFIER:?}" "${MANIFEST:?}" "${MANIFEST_SHA:?}" "${ECONOMICS:?}" "${ROLE_DAA:?}"
"$NODE" --print-paid-devnet-genesis devnet-1 "$MANIFEST" "$MANIFEST_SHA" "$ECONOMICS" > prior.json
ROLE_DESCRIPTOR="$PWD/common-role-release-v2.json"
python3 - "$ROLE_DAA" "$ROLE_DESCRIPTOR" <<'PY'
import json
import sys

with open("prior.json") as source:
    prior = json.load(source)
assert prior["network"] == "devnet-1" and "commonRoleReleaseV2" not in prior
value = dict(genesis=prior["genesis"], prior_params_id=prior["consensusParamsId"],
             prior_schedule_id=prior["consensusScheduleId"], activation_daa=int(sys.argv[1]))
with open(sys.argv[2], "x") as output:
    json.dump(value, output, sort_keys=True)
    output.write("\n")
PY
ROLE_SHA=$(shasum -a 256 "$ROLE_DESCRIPTOR" | cut -d ' ' -f 1)
"$NODE" --print-paid-devnet-genesis devnet-1 "$MANIFEST" "$MANIFEST_SHA" "$ECONOMICS" \
  --common-role-release-v2 "$ROLE_DESCRIPTOR" "$ROLE_SHA" > role-node.json
"$VERIFIER" devnet-1 "$MANIFEST" "$MANIFEST_SHA" "$ECONOMICS" \
  --common-role-release-v2 "$ROLE_DESCRIPTOR" "$ROLE_SHA" > role-review.json
jq -en --slurpfile a prior.json --slurpfile b role-node.json --slurpfile c role-review.json \
  --slurpfile d "$ROLE_DESCRIPTOR" --arg pin "$ROLE_SHA" '
  $a[0].genesis == $b[0].genesis and $b[0].genesis == $c[0].genesis and
  $a[0].consensusParamsId != $b[0].consensusParamsId and
  $a[0].consensusScheduleId != $b[0].consensusScheduleId and
  $b[0].consensusParamsId == $c[0].consensusParamsId and
  $b[0].consensusScheduleId == $c[0].consensusScheduleId and
  $b[0].commonRoleReleaseV2 == $c[0].commonRoleReleaseV2 and
  $b[0].commonRoleReleaseV2 == {descriptor:$d[0],inputSha256:$pin}'
```

Nodeの設定検査は4席の原資料と追加207バイトの索引が元の容量内に収まること、および前身のgenesis・params・schedule IDを照合する。固定した3ファイルとdescriptor、引数、各SHAを開始票に保存する。同一の `--common-role-release-v2 ABSOLUTE_JSON SHA256` を以下の全入口に渡す。

- 8台の `--paid-devnet-node devnet-1 MANIFEST SHA256 ECONOMICS`。
- 通常Miner・Panel・役務等が使用する全CLIの `--network devnet-1 --rpc LOOPBACK --paid-devnet-profile MANIFEST SHA256 ECONOMICS`。
- 初回復旧の `tb1_common_recovery_request.py` の `--paid-devnet VERIFIER MANIFEST SHA256 ECONOMICS` と4台照合用 `--fleet-boundary`。承認済みの初期契約が束縛する `predecessorParamsId` は保持する。

ローカルの各検査結果と実行時の4台のgenesis・params・schedule IDが一致した時点で、ROLEを有効と記録する。運転中の設定変更、旧資金や旧署名の流用は行わない。別途GC2オーバーレイを使用する場合は、それを含む前身全体を照合する。上の例で使用した単体メタデータ検証器はGC2オーバーレイ引数に対応していない。

## 実動で必要な観測

| 時点 | 4台の同じ選択枝で照合するもの |
| --- | --- |
| 発効前と新規割当受理 | genesis、params、schedule、peer ID、block、parent、DAA、state root。元契約、受理DAA、`TB1/common-service-version/v2/` の受理DAA・4 lot・commitmentを対応付ける。発効前割当にはV2列を生成しない。 |
| 証拠期限の直前・到達・その次の選択状態 | 同じassignment・席・bond・lotで役務・証拠の両期限、未決Court、回収記録、残元本、K07・期限索引、役務別残高と原資予約の変化を確認。4台のparent stateをcommitする次ブロックのheaderと資料を保存し、別の時点のrootの混入を防ぐ。 |
| 再起動と同期 | 保存DBの複製と独立した同期先を使い、通常Nodeの再起動、Pruned・Archivalの各IBD後に同じ履歴点のstate root、V2列、席別残高、総予約、旧割当の状態を再照合。対応しない同期profileは結果と理由を記録する。 |
| reorg | 独立した検証環境で対象解除を含む枝が実際に外れ、選択枝が戻る過程を記録する。解除前状態の復元と再適用後のroot・残高・元本回収が一度分であることを照合する。 |
| 旧履歴の再読取り | 旧DBの複製を使い同じ旧台帳・旧履歴点を読み戻す。旧8 BILI、4台の元root・期限・lotを保存済み証跡と照合する。 |

原証跡にはpeer、block、対象契約、固定版、バイナリSHA、profile、params/schedule IDを残す。席別残高や係争の証跡が欠ける項目は未検証と記録する。

### 4台照合コマンド

`palw_fleet_pin.py` に固定した選択枝のcarrier blockとassignmentを渡す。4台の同期状態・peer ID・genesis・params/schedule ID・parentが一致し、各台の `getPalwStateProof(kernel-aux-v32)` の全行から復元したaux rootとstate preimageのhashがcarrier headerのPALW rootに一致した場合に席別結果を返す。V2の元契約と索引commitment、元lot、未決Court、回収額、原資・役務の残高を照合する。報告内の解除額は各席の原責任額から実回収済み元本を引いて求める。`H` は拘束、`R` は解除で、席0から3の順。

```sh
python3 scripts/drills/palw_fleet_pin.py --ports "$PORT0" "$PORT1" "$PORT2" "$PORT3" \
  --block "$BEFORE_CARRIER" --role-release-v2 "$ASSIGNMENT" \
  --role-profile role-node.json --role-seats HHHH > before-role.json

python3 scripts/drills/palw_fleet_pin.py --ports "$PORT0" "$PORT1" "$PORT2" "$PORT3" \
  --block "$AFTER_CARRIER" --role-release-v2 "$ASSIGNMENT" \
  --role-profile role-node.json --role-seats RRRR > after-role.json

ROLE_ROOT=$(jq -er '.roleReleaseV2.parentStateRoot' after-role.json)
python3 scripts/drills/palw_fleet_pin.py --ports "$PORT0" "$PORT1" "$PORT2" "$PORT3" \
  --block "$AFTER_CARRIER" --role-state-root "$ROLE_ROOT" --role-release-v2 "$ASSIGNMENT" \
  --role-profile role-node.json --role-seats RRRR > restored-role.json
```

`BEFORE_CARRIER` と `AFTER_CARRIER` はそれぞれ解除前後の状態をcommitする実ブロック。未決係争がある場合は対象席に応じて期待状態を事前指定する。再起動、Archival・Pruned IBD、再選択後の各時点で3番目の照合を繰り返し、個別の出力ファイルを保存する。reorgの旧枝が外れた観測には、その時点で実際に選択されたcarrierとその親の期待状態を使う。このコマンドは特定時点の台帳と原資を検査する。プロセス再起動、IBD完了、枝の除外と復帰そのものの証拠を各ノードの運転記録から併記する。
