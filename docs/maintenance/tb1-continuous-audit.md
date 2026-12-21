# TB1 隔離無人運転の記録照合

[RFC-0006 §9.4](../rfc/0006-tb1-randomness-and-release.md) と
[RFC-0020](../rfc/0020-devnet-release-and-migration.md) に対応する読み取り専用の検査器。
対象は通常の有償 devnet-1、MSKPDV02、役務委任 v4、TB1KEY02、選択世代規則 V1、8候補。
セットアップの署名検査と実台帳観測を別々に保存する。
秘密鍵・シード・秘密チャネル資料は検査器へ渡さない。

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B scripts/ops/testnet12_tb1_continuous_audit.py \
  "$CAPTURE/index.json" --sha256 "$INDEX_SHA256"
PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest test_testnet12_tb1_continuous_audit
```

`INDEX_SHA256` は収集時に別経路で保管した索引のSHA256。各ファイルは索引と同じディレクトリ以下へ置く。
参照は `{"file":"観測時の相対パス","sha256":"小文字64桁"}`。manifestのみバイナリ、ほかはJSON。
重複キー・浮動小数・非有限数は不可。スコア・金額・件数は整数、台帳IDは小文字hex。

| 終了 | status | 解釈 |
|---|---|---|
| 0 | ISOLATED_CONSISTENCY_ONLY | 指定した隔離記録で照合した項目が一致 |
| 1 | REJECTED | 矛盾・手動介入・合成記録の申告・破損等 |
| 2 | INCOMPLETE | 観測未了、証拠不足、未対応の決済形式等 |

最初の不一致または不足を reason に出す。いずれも publicAccepted、signingAuthorized、activated は false。
入力収集、署名検証、合意処理の再実行、配備には使えない。ファイルのピンは収集者の真正性を証明しない。
JSONから未申告の介入や偽造を排除することもできない。運転原本、ネイティブ署名検証、実際の監視記録、保存された台帳と照合して判定する。
回帰の合成データ、旧会期の集計、自己申告の成功フラグだけで無人合格や公開判断をしない。

## 初回復旧前の照合

隔離用 `testnet12_tb1_continuous_setup.py verify-duty` は、`prepare-duty` と同じ計画と実行物を指定して、全8候補の署名済み鍵委任、保管設定、ROLE原本、通信先を再照合する。支払原資の分割確認前に実行できる。`allSignaturesVerified` はこの段階では偽のままにする。

初回の4席は計画の `proposal.seats` を使う。隔離用の `testnet12_tb1_continuous_setup.review_initial` は全候補を検査した後、選択枝の分割履歴と4台の観測を検査する。計画で指定した `successors` を使い、一席でも署名範囲が異なれば中止する。鍵登録の釣銭を使う候補は、元の支払いと選択受理を確認してから分割し、費用委任と継続委任を設定する。通常稼働の判定には `verify` と選択枝の証跡が必要。

## 索引 v1

下記のフィールドを同一会期で揃える。収集機構はこの検査器に含まれない。
`testnet12_tb1_continuous_setup.py verify` の出力だけで世代交代を実証することはできない。

| 項目 | 内容 |
|---|---|
| schema、unattended、interventions | `tb1-continuous-audit-v1`、true、空配列。途中で手動操作した場合はそのまま記録する |
| manifest、installed、initial、setup | genesis manifest、導入後の検査結果、署名時の初回提案、verify.json の各参照 |
| limits | 初期設定の pending_actions、pending_input、protected_input、fleet_actions、fleet_input |
| observers、holders | それぞれ独立した8ファイルの参照配列 |
| faults | 下記の6種類をキーとする障害記録の参照 |
| replays | 反復検査の参照配列。少なくとも異なる2長、最長7世代以上 |

## 選択枝の証拠

各 observer には同じ観測点で取得した status、info、dag を置く。対応するRPCは getPalwNodeStatus、getInfo、getBlockDagInfo。
ledger.blocks は初回起動以前から最終観測点まで選択親順の getBlock の block 本体。取引、verboseData を含める。
ledger.acceptedTransactionIds は先頭ブロックを基点とした getVirtualChainFromBlock の受理列。
各選択ブロックの acceptingBlockHash と acceptedTransactionIds を省略しない。
Blueの欠落とDAAの停滞を許容する。別枝、親の飛び越し、同一入力の二重消費、収録だけの支払は認めない。
8台で共通の決定的なフィールドを保存し、取得時刻などのローカルな情報は別に保存する。

generations は第1〜6世代の記録を順に格納する。各世代で以下を保存する。

- committee は tb1-committee の verified_plan 応答。1〜5代は前任認証後の WaitingForService、6代は実際の後継鍵登録開始後を観測する。
- ready は EXEC、PANEL、ROLE ごとの tb1-successor-ready 本体。joint は tb1-successor-joint-ready の jointReady 本体。jointTxid は対応する支払取引。
- publications は3用途ごとの reference と batch の txid。受理ブロックの原本と照合する。
- 2〜6代の records は前代の結果から4鍵・認証・開始の順で txid、selectedBlock、blue、daa、payload を保存する。第6代の nextKeyTxid は第7代の選択済み鍵登録1件。選出予定や計画だけでは不足。

## 候補別の原本

holder は bond（0〜7）、p2pId、configSha256、storageLimitBytes、virtualDaa を持つ。控えも省略しない。

- parent と continuation は署名済みの autonomous-operation-policy-v1.json と tb1-continuation-v1.json。inspected は duty-keys、operation-policy、common-fees ごとのネイティブ inspect 結果。verify.json の authorities と比較する。役務・親の両方の期間、最大拘束、手数料、証拠保持期限を使う。
- split はセットアップと同じ transaction、reads 等。initialCoins と selectedUtxos は分割受理時と最終時点の getUtxosByAddresses の entries。単一の通常入力、同一支払元への釣銭1件、確定釣銭の再利用を対象とする。
- reservations は記録順。rawHex は autonomous-reservation のBorsh、childHex は tb1-child のBorsh、sourcePinHex は同じ予約番号の tb1-source-v1-{policy}-{index} のBorsh（action、入力、金額の順。欠落した旧記録は未完扱い）、changeHex は対応する釣銭候補のBorsh。assignment、txid を付ける。before があれば tb1-exposure-before-input-v1.json 本体も照合する。これは上書きされるため都度退避する。選択未受理のまま残った署名の解放可否はこの検査器では判定できず、未完として扱う。
- cycles は6行。assignment、selectedTip、seat（控えは null）、configSha256、starts、interventions、retainedBytes、unreservedNativeSompi、unreservedChangeSompi、exposure を記録する。exposure は pendingActions、pendingInputSompi、oldestPendingDaa（なしは null）、confirmedFeesSompi、remainingLifetimeFeesSompi。各世代の committee 観測時点に揃える。別時点の送信前スナップショットを転用しない。

## 中断と反復

faults の各記録は kind、genesis、p2pId、txid、before、during、after を持つ。別途複製した同一会期の状態から診断する。
各時点で reservation、configSha256、signedSha256、selectedTip、stateRoot、importEpoch、daa、bootId、isSynced、newSignatures、releasedInputs、sentTxids を保存する。対象署名と入力に関する差分だけを数える。

| kind | 追加証拠 |
|---|---|
| unaccepted | during の sourcePresent、mempoolTxids と after の sourcePresent。後の選択受理と照合 |
| paymentOnlyReorg | selected、virtualDaa、source、4台の observations。review_removed_joint 形式に各 p2pId を加える |
| disconnect | 各時点の peers。復帰後の同一原本の再送 |
| restart | 一時的な同期停止、bootId の交代、同一選択点の stateRoot 復元 |
| ibd | 同期停止、importEpoch の交代、同一選択点の stateRoot 復元 |
| expired | during、after の error が PolicyExpired。期限前後で追加署名・送信なし |

replays の各ファイルは generations 配列に generation、assignment、releasableCount、pendingByBond を持つ。
pendingByBond は bond 順の8件で各 actions、sompi。先頭6代の同一性、長さの差、重複、解放可能な残存、上限を調べる。
反復出力のカウンタは原本と突き合わせる。再生の実行自体や将来の無期限運転はこの集計だけでは確認できない。

## 稼働中の選択履歴取得

[read_prefix](../../scripts/ops/testnet12_tb1_ledger_capture.py) は隔離ノード1台の指定した始点から終点までを読み、peer IDとledgerを返す。始点を含む本文、次ブロックからの受理列、各取引のIDと完全なハッシュ、本文root、累積受理root、親、import世代を確認する。RPC付加情報の浮動小数difficultyは取り除き、ヘッダのbitsを保存する。終点以後の進行は許容する。各台の履歴を独立に取得し、8個の異なるpeer IDと一致する履歴を確認する。過去の履歴は最終観測点のstatus、info、dagや署名原本に代用しない。

## 316 DAA役務専用会期の引継ぎ確認

8台の通常停止後に、同じ会期の初期観測点から後継開始取引の受理子までをたどる。引数は `runtime` の親ディレクトリ。省略時は6回の引継ぎと最終の第7世代観測を要求する。中途終了時は完了した引継ぎ数を `--through 1` などで指定できる。

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B scripts/ops/testnet12_tb1_trial_handover.py "$SESSION"
```

`ISOLATED_ROLE_PREFIX_ONLY` は指定した区間の照合結果。PANEL、EXEC、ROLEのReady、共同Ready、ROLEのfreezeと公開、後継4席、前任認証・後継開始、初期128入力と確定した釣銭、支払席、手数料を調べる。外部からの署名検証、各台での独立した全履歴取得、障害・再編、EXEC・PANELの公開、有償JobからFinalまでの検証は別途必要。会期間の合算や、この結果による公開発効は行わない。
