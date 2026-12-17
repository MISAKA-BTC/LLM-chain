# Testnet12 の EXEC_TX、復旧、暫定市場

**12月17日 20:55 JST　初回公開の確認範囲を改訂**　[短時間確認と公開後の実測](../maintenance/testnet12-release-checks-1216.md#t12-quick-1217)。今回の公開判定から長時間実測待ちを外す。従来の記録・試験合否と合意規則を維持する。公開操作は未実施。

**12月16日改定**　推論開始間隔の600秒上限を撤回し、間隔は計測値として記録する。以下は各実走時点の条件と結果。現行の[公開判定](testnet12-resolution-and-release-plan.md#3-公開候補の固定と公開)に従う。

**12月13日 15:42 JST**　出金の600秒上限を撤回。以下の過去時点の時間判定は旧条件。署名、保護、4台での正額・一回限りの払出し、異常時の保全、原期限の遵守は維持。正常時の生成・購入・売却は各10秒以内、採掘の推論開始間隔は600秒以内。

**12月13日 14:30 JST　実時計での測定は未完了。** [隔離版619290c01の抽出63件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/adoption1/test.log)はすべて合格。GC2取込み、V2払出し、巻き戻し、一回性、4台不一致の検出を含む。新規隔離8台の計測会期は別の747cba3c3。取込みと払出しの実動には使わない。

| [TX-09](../rfc/0020-devnet-release-and-migration.md#tx-09)の未測定項目 | 実測する範囲 |
|---|---|
| 正常時の最大生成間隔 | 実Finalに由来するPALW・EXEC_TXの選択履歴。観測窓の両端を含めて10秒以内 |
| 購入と売却の暫定成立 | 初回送信から保有量と実準備金の約定差分が4台で一致するまで。購入・売却を別集計し各最大10秒以内 |
| LMC払出し | 最初の要求から原資・要求双方の保護と正しい受取出力1件を4台で確認するまでを確認。保護待ちを含む所要時間は参考値とし、時間上限は設けない |
| 負荷・復旧 | 複数モデル・Court・GC2の競合下の上記4指標。TB1を含む予約、Mass、検証量。生成権枯渇からの復帰時間、再編・競合支出・再送で流出、二重払い、期限違反が各0件 |

正常区間を先に固定し、未完了や想定外の停止を除外しない。12月13日の改訂に従い、100枠と事前固定した発行時点の1設定で測る。枠数と発行時点の8通り比較は公開前の対象外。高速化した隔離時計や受領証のみの観測はこの表の合格には含めない。

**12月13日 13:22 JST**　[GC2取込み](../rfc/proposals/RFC-Isolated-GC2-EXEC-Annex.ja.md) と [LMC払出しV2](../rfc/proposals/RFC-Isolated-Market-LMC-Payout.ja.md) の隔離実装・回帰を採択。旧版と別の新規契約を対象とする。旧版に関する以下の未採択表記は当時の記録。100枠での10秒以下、600秒以内の保護・払出しは未実証。発効値、追加genesis、署名・送金、配備は未承認。

2026-12-12 に RFC-0014、0015、0016、0018、0019、0020 の追加設計を採択した。公開網は未発効。既存の公開条件と新規整数モデルの BFT 採用から停止までの試験も維持する。新profileの適用判断には [TX-01〜08](../rfc/0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance) をすべて必要とする。

## 適用範囲

隔離有償 P2 の初回 MinimalGC2 導入に限定する。既存の台帳で I17、署名済み割当、受賞、発効点を置換しない。通常の公開プリセットは設定なし。旧入力・旧保存行も引き続き読む。既存の秘密鍵・予算・会期を流用しない。

隔離ノードと CLI の既存引数 `--minimal-gc2-activation FILE SHA256` で同じ入力を読む。V1拘束または拘束なしの場合、版2の外側は `version = 2`、旧形式の完全な `minimal`、[TxProfile](../../consensus/core/src/palw_tx_profile.rs) の全項目を含む `tx`。発効DAAは同一、SCHEDULE の purpose_domain は tx.id()、allocation_policy は tx_policy_id(permits, provisional)。carrier_policy、review、retarget は同じスケジュールを指す。元の P2 fingerprint と adoption anchor を新設定の適用前に照合する。未指定項目を補完しない。

| 試験 | 実装・検証点 | 実走で必要な証跡 |
|---|---|---|
| TX-01〜03 | [予算](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget.rs)、[割当](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/allocation.rs)、[予約](../../misaka/apps/cli/src/schedule_control/automatic.rs)。元仕事と設定で一意にした予算を、正規Final時または成熟時に一度発行する。子番号は0以上N未満。SLICE、受賞、認証仕事は従来条件 | 同一仕事の再包装、A/B再利用、別枝、失効、Court不成功、停止、再起動での同一性・消費数と署名journal。新規計画作成・資金承認は自動予約の対象外 |
| TX-04 | TX-01と同じ100枠・同じ発行時点で検証する。承認済み計画と署名・費用を検証して期限順に未署名の予約を既存holderへ渡す | 複数モデルの実Final間隔、保護枠との競合、実際の予約・消費・欠番、複数世代での履歴保持量。台帳の予算行上限到達後は追加発行を保留する。古い行の安全な退避と長期供給を要検証 |
| TX-05 | [復旧処理](../../consensus/src/pipeline/virtual_processor/processor/tx_recovery.rs)。生成と受理は選択親の単調時計と同じ待機条件を使用。HeartbeatとBASEは交互使用も合算。上限後はcooldownを要求。最大停止間隔は実測対象。正規受賞の元契約を保全 | 通常時、無当選、全モデル停止、partition復帰、時計・target・確認Workの差、最大停止間隔。適格producer、通信、復旧資源が前提 |
| TX-06・08 | [暫定市場](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs) と [受付](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs)。GC2の同一publicationで連続prefix・UTXO・EVM・native deltaを検査。新規注文を保留し、既存義務を保持 | A→B→C→Dの4台全root、会計、再起動、再編成、枝別・圧縮中の実使用量。発効後pruning point直接取込の既存制限を維持。Archival・Prunedの再生を別々に実証する |
| TX-07 | [支出検査](../../consensus/src/pipeline/virtual_processor/utxo_validation/market_exit.rs)、[履行journal](../../misaka/palw/sdk/src/external_fulfillment.rs)。保護済みの原資・要求を照合。新profileのF002即時払出しを保留。SafetyFaultと矛盾履歴で恒久保全停止 | 隔離4台で原資と要求の保護、受領証1件、競合0件、再編・停止・再起動・IBD後の保存則を確認する。実出金は対象外 |

[隔離用の外部履行要求と原資拘束 V1](../rfc/proposals/RFC-Isolated-Market-External-Lock.ja.md) を採択した。公開既定は無効。専用出力1件を全額拘束し、手数料は同じ所有者の別出力で支払う。受領後も拘束は残る。未決上限で新規受付を保留する。

- 隔離 CLI の [market-lock](../../misaka/apps/cli/src/market_lock.rs) では `prepare` で未署名の要求を作成し、`inspect` で独立した入力と照合し、`status` で選択枝の記録を読む。署名・送信や保護済み判定は行わない。
- [通常のUTXO受付](../../consensus/src/pipeline/virtual_processor/utxo_validation/market_exit.rs) で両入力と出力を検査する。確認Work・depthで開いたprefixに対し同一DAA以降の原資は保留する。[台帳行](../../consensus/core/src/palw_state_v2/external_lock.rs) は要求、原資と所有者別nonceの索引、件数、拘束額を同じ差分に記録する。
- [隔離受領先](../../misaka/palw/sdk/src/external_fulfillment/isolated.rs) は SDK の `fulfill_isolated` から呼ぶ。原資の受理ブロックと出力番号を実履歴に照合し、要求自体の保護も確認する。全レプリカで同じ受領先を使用し、受領証と履行journalをノードDBの復元対象から外す。実事業者への送金や権利付与は行わない。

## 判定と再開

[観測CLI](../../scripts/drills/testnet12_tx_observations.py) の --help を参照。getPalwFenceSchedule の exec-tx-budget、getMoe3Position、getMetrics と SecurityParent 履歴を使う。CLI の Final 受領記録とヘッダ時計を照合し、成熟時発行から Final 時刻を逆算しない。推論開始間隔、自然当選間隔、Final間隔、各種別の実BPSは別々に集計する。欠測、ダミー、加速、介入ありの試行は合格に算入しない。

公開値の決定は実測後とする。対象網、発効DAA、発行時点、枠数、寿命、復旧間隔と連続上限、容量・外部決済契約の採択値、旧履歴からの移行・復旧、配布物の同一性が揃うまで公開しない。


## 12月12日の検証記録

対象は Mac の隔離有償 P2 向け候補。公開プリセットを変更していない。

| 固定版 | 記録 | 解釈 |
| --- | --- | --- |
| `93c3b7c5f` | [モデル停止関連7件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/result.json) 合格 | 新規モデルの採択から停止までの実動は未確認 |
| `8f2c2ae3f` | [8パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock1/check-result.json) 成功。[合意コア・SDK・生成処理の抽出試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock1/core-test/tests.log) 39件合格。[CargoのCLI 7件・SDK 7件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock1/cli.log) 合格 | SDK 7件は両方に含まれる。抽出試験はリンク時の空き監視停止後、生成済み実行ファイルの署名とSHA-256を確認し単独実行した。配布物には使わない |
| `2a1b9ee28` | [候補固定](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/pin.json) と [観測Python 6件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/observation.log) 合格。メモリプールとプロファイル差し替え検査を追加 | [8パッケージ型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/check-result.json) と [Rust対象回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/cli.log) 43件（合意コア29、CLI 7、SDK 7）、[Miner再試行](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/remote.log) 1件が合格。対象44件で失敗0・無視0。全件回帰は未実施 |

[検証集計と試験用実行ファイルのSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/summary.json) と [対象83ファイルのSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/lock2/scope-sha256.json) を保存した。固定版は `2a1b9ee2850f09c05eaca12f1461456befafbc90`。Macの回帰ではコンパイル時間を抑えるため consensus と consensus-core の test 最適化を0にした。処理能力の測定や配布物の検査には使用しない。観測画面の JS 構文と差分の空白検査も成功。別版の回帰件数は加算しない。

初期セットアップや運転の署名は今回の対象外。未署名拒否を検査しても正常署名の受理実績には数えない。次の実動では、署名権限と専用原資、返金のない拘束額、隔離用発効値、会期が明示された承認を確認してから、4台で TX-07 を照合する。既存の会期や資金枠は流用しない。

先行版の Court 再起動は `d6ea29072` の単独回帰で成功。別の報酬支出試験では後続 Claim の Panel 待機が不足し、失敗時の終了処理も欠けていた。候補に後続の実 anchor と終了処理を組み込んだ。全落選を合格扱いしない。この試験と tick の予約・送信の区別は今回の CLI・SDK 回帰では確認できない。Linux の先行版移行、4ノード実走、新規BFTモデル、600秒間隔と自然受賞も別に記録する。

<a id="tx-09"></a>

## 公開前必須 TX-09 の運転と判定

[公開前の受入条件](../rfc/0020-devnet-release-and-migration.md#tx-09) を適用する。100枠を600秒で全消費できた場合の平均間隔は6秒。10秒の上限を保証するには、権利数に加え、空きslotの配置、失効、次のFinal、同時負荷と伝播を測る必要がある。確認Work/depthはEXEC_TXの件数で増えない。保護済み原資であっても要求自身の保護が遅れれば600秒を超える。元の確認規則を満たすまで支払いを停止する。

### 実走前

1. 固定commit、バイナリSHA-256、genesis、profile、GC2 manifest、発行時点、枠数、期限、役務ごとの予約、4台のID、正常窓と障害区間を実行計画に記録する。全時刻は同一Macの単調時計の整数nsを使う。複数ホストの別時計やheader timestampを差し引かない。再送しても起点を更新しない。
2. 通常の購入と売却を同じ専用所有者・モデルで各1件以上用意し、暫定保有量と実準備金の変化を個別識別できるようにする。出金用には保護済み原資と未使用の専用宛先を要求ごとに用意する。別の未成熟・競合原資は拒否試験に使う。署名と支払いは承認された試験手順の範囲に限る。
3. 同時に2モデル以上で実推論し、Court・GC2が競合する区間を含める。固定した正常窓全体を採点し、最も遅いノードを採る。枯渇・再編など意図的な障害では受付保留、復帰、支払保全を別判定する。負荷が低い瞬間だけを切り出さない。

### 観測と再判定

[観測スクリプト](../../scripts/drills/testnet12_tx_observations.py) を同じホストから4接続で並行実行する。4つの異なる接続先を指定し、新規の記録ディレクトリに各結果を保存する。既存の記録は上書きしない。実行計画に従い必要な全Claimを `--claim` に、専用受取先を `--lmc-destination` に繰り返し指定する。次の隔離会期の起動前に producer と通常 CLI の環境に `MISAKA_TX09_GENERATED=1` を指定し、当該会期の各 producer の info ログと全注文の標準エラー出力を保存する。既存運転中に設定を切り替えない。ログはホストと起動世代を照合し、再送・未成立分を含めて入力する。別のホストや再起動をまたぐ時計を合算しない。Mac は CLOCK_UPTIME_RAW、Linux は CLOCK_MONOTONIC を使用する。スリープを含む会期は対象外。

`$SLOT_PLAN` は対象 SCHEDULE の割当を保持する JSON 配列で、各要素は generation、round、slot の符号なし整数。round は SCHEDULE の会期を表し、PXE2 の署名 round と区別する。正規の割当元から生成し、未使用枠も含めて事前保存する。読取側は全観測の直後に、各ノードの選択先端で schedule-retained-slot を照合する。枠の履歴消失や読取途中の先端移動は保留。下記のログ指定は2ファイルの場合を示す。全生成主体と全注文が揃うよう `--event-log` を繰り返す。

```sh
python3 scripts/drills/testnet12_tx_observations.py --rpc "$RPC0" --rpc "$RPC1" --rpc "$RPC2" --rpc "$RPC3" \
  --report-dir "$REPORTS" --start "$BASELINE" \
  --capture-latency "$RUN_HASH64" --slot-plan "$SLOT_PLAN" --claim "$CLAIM" --position "$MODEL" "$OWNER" \
  --lmc-destination "$ADDRESS" --conflict-outpoint "$CONFLICT_TXID:$INDEX" --samples "$SAMPLES" --interval "$INTERVAL" &&
python3 scripts/drills/testnet12_tx_latency.py events.json \
  "$REPORTS/node0.json" "$REPORTS/node1.json" "$REPORTS/node2.json" "$REPORTS/node3.json" \
  --event-log "$PRODUCER_LOG" --event-log "$ORDER_STDERR"
```

出金の選択履歴は拘束取引の受付より前から支払受付までを含める。4台の拘束受付ブロックを揃え、各台で拘束取引と支払いをそれぞれ1回だけ確認する。拘束受付から支払受付の直前までにある保護点を、その保護を報告した観測時の先端までの選択履歴で照合する。空の受付行も保存する。旧枝の出力や原資の保護は元資料で別途確認する。

captured.json は4つの異なるノードIDと同一の会期・genesis・合意設定・開始位置を確認してから出力する。個別ファイルだけが残った場合は再判定用の完全な記録に含めない。単体観測では `--rpc` を1個、`--report-dir` を省略して標準出力を保存できる。

[判定スクリプト](../../scripts/drills/testnet12_tx_latency.py) では境界値を含めて検査する。終了コード1は不足または違反。終了コード0の `WITHIN_LIMITS_PENDING_REVIEW` は入力の整合と数値条件を満たした観測に限る。運転者が任意に入力した数値や合成fixtureでは実動を認定できない。元ログ・試験計画と照合するまで `qualifyingRuns=0` を維持する。

| events.json の項目 | 出典と内容 |
| --- | --- |
| run, genesis, params, profile, anchor, through | 会期ID、genesis、consensusParamsId、TX profile、正常窓直前と末尾の選択ブロック。paramsは64桁、それ以外は128桁の小文字hex |
| startNs, endNs, evidenceEndNs, clock | 正常窓と支払観測期限。`same-host-monotonic-ns`。accelerated, manual, forcedTicket, dummyBlocks はすべて false |
| generated は入力禁止 | TX09_GENERATED から block、ns、algo、kind を読み、EXEC_TX は work の上位62 bytes と末尾2 bytes の子番号、slot、round、permitIndex を検査。4台の保持した SCHEDULE 割当と予算の消費差分から Claim・Final を対応付ける。REAL 以外の floor 等を PALW に数えない |
| orders | 約定記録から tx, side（buy/sell）, model, owner, filledAtoms, reserveDelta。submittedNs は TX09_ORDER の初回送信から取得。値を併記する場合は一致必須。金額差は正の最小単位。通常所有者のMOE3注文ごとに1つの約定差分が必要 |
| withdrawals, payments | 通常の払出しCLIの標準エラーを `--event-log` に含める。`TX09_PAYOUT` の初回要求・拘束送信・払出し送信を同じgenesis・要求・原資・額に結び、選択履歴で拘束が払出しより前にあることを確認する。要求ごとに request, source, destination, sompi, submittedNs と各ノードIDをキーにした protection（prefix, sourceProtectedNs, requestProtectedNs, openHolds, safetyFault）。支払履歴は同じ識別子・宛先・額と kind=lmcPaid, prefix, payment（txid）, index, paidNs。支払情報は事業者・台帳の実記録に限定。RPCの宛先出力1件と突き合わせる。withdrawalPhases は要求から全台の保護まで、保護から払出しまで、払出しから4台目の出力観測までと合計を返す。保護済みの履歴が変わり連続性を証跡から判定できない場合は保留 |
| models, duties | モデルIDと稼働期間、役務ID・種類・負荷期間・契約期限と完了DAA。全予約と元契約も別途突き合わせる |
| faults, audit | 再編前後の先端と正規再生後のUTXO・市場・EVM root、競合TxIDと受理・払出し、枯渇と復帰を記録。全区間の資金差額、重複・早期払い、期限違反、復旧による市場代替、不正生成権の集計を元ログと照合する |

V2の計測は通常CLIの `MISAKA_TX09_GENERATED=1` を使う。初回にjournalの行を新設した呼出しだけが、操作開始時の単調時計を `request` に記録する。`lock` と `payout` はRPC送信直前の時刻とTxID。要求ログの欠落、重複、別の金額、再送時刻への置換があれば判定を拒否する。払出し送信から受取出力を4台で確認するまでの時間も含める。journalのUnix時刻を単調時計に換算しない。再起動前後の全ログを同じbootで保全する。

[入力の構造例と境界試験](../../scripts/drills/tests/test_testnet12_tx_latency.py) は合成データ。観測対象は短時間の直接参照と1所有者の識別可能な売買に限定する。4台の受理・残高・出力はRPCで取得する。正常窓の注文を搬送した EXEC_TX を本文と受理 TxID から一意に特定し、orderPhases に初回送信から生成、生成から最初の反映観測、そこから4台目までの時間を分けて記録する。観測間隔と RPC の遅れを含めた上限で判定する。出金保護の内訳、競合・障害と全資産監査は別途実ログが必要で、このスクリプトは署名、障害注入、出金を実行しない。

**現在は実走未合格。** 隔離用V1は全額拘束と受領証の発行までであり、実際にLMCの出力を作る機能を持たない。旧F002の即時払出しを代用しない。安全な払出しの契約と実装、台帳操作の承認、同一候補の同期した4ノードと同時負荷を揃えるまで公開を保留する。

12月12日22:46 JST　[Python対象回帰17件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-OFhzcCu7/tests.log) が合格。判定CLIの合成入力では閾値ちょうど、隔離受領証のみ、1ns超過を区別した。実際の生成・約定・支払い時間はすべて未測定。

### 12月12日23:00 JST の実装照合

- **取込み**　[現行 GC2](../../consensus/src/pipeline/virtual_processor/processor.rs) は通常取引の実効順序を raw parents から導出し、旧 PXA2 の付加を拒否する。さらに [round 生成](../../consensus/src/pipeline/virtual_processor/processor/evm.rs) の旧ヘッダーと GC2 の版3条件は一致しない。追加済みの予算・生成ログ・PXA2 観測だけでは通常の GC2 で実行できない。[隔離取込み案](../rfc/proposals/RFC-Isolated-GC2-EXEC-Annex.ja.md) は隔離実装・回帰のみ採択。通常の実 PALW を待つ時間も10秒に含む。
- **決済**　[原資の支出検査](../../consensus/src/pipeline/virtual_processor/utxo_validation/market_exit.rs) が保護に使う [確認済み Work](../../consensus/core/src/palw_state_v2/gc2_certification.rs) は認証された日時に関係なく元の execution_anchor に加算される。新規要求の後続確認を6時間の反証機会が必要な仕事だけで満たす場合、要求前の仕事が後で確認されても、要求から600秒以内に保護できない。[隔離用 LMC 払出し V2 案](../rfc/proposals/RFC-Isolated-Market-LMC-Payout.ja.md) は隔離実装・回帰のみ採択。現行の計時起点は最初の要求。
- **判定限界**　同時負荷、競合原資、全債務の期限、reorg 後の root、枯渇・再供給と資金集計は入力の相互整合まで。4台の独立した元資料と branch journal を照合する前に安全性の実証にしない。正常窓の端を動かして障害を除外しない。

### 10秒に対する取込み方法の比較

比較の前提は通常売買の注文がいつ届くか予測できないことである。最終的な受入基準には、固定した負荷の全注文に対して実測した最大値を使う。平均値から合格を推定しない。

| 経路 | 注文が4台の暫定状態に反映される時点 | 10秒に対する制約 |
| --- | --- | --- |
| 現行の GC2 と旧 PXA2 | 取込み拒否 | 有効な生成権を割り当てても計測開始不可 |
| 隔離実装を採択した添付 | 注文を持つ EXEC_TX を次の適格な実 PALW が取り込み、全台が同じ順序で実行した後 | 送信から EXEC_TX 生成までの待ち、実 PALW 待ち、最後の台での検証・反映の合計が10秒以内。添付8件上限と期限を考慮 |
| 既存の EXEC_TX で直接暫定実行する場合の検討 | 正規の署名・割当・親・順序と実行結果を全台が照合した段階 | 実 PALW 待ちを減らせるが、現行の外部レーンは選択親になれない。選択枝での受理時点、枝別差分と競合順序、後の正規取込み時の二重適用防止、再編・IBD の新規則が必要。未採択で試験実績に使えない |

例として600秒に100件の EXEC_TX をすべて取り込む場合、添付8件上限なら実 PALW が少なくとも13回必要になる。13回で十分な時間密度になるとは限らない。600秒間の任意の送信に次の10秒以内の取込み機会を用意するには、検証・伝播を0秒と仮定しても定常的に600秒当たり60回以上の機会が必要になる。EXEC_TX と取込み側は同じ slot を共用できない。1秒1枠の600秒間に EXEC_TX を600件と別の取込み主体を同時に収容することはできない。TB1・GC2・Court・ROLE の元予約があると利用可能な枠はさらに減る。

正常時の記録に用いるのは選択枝の受理後の POSITION である。mempool、単一ノードの推定残高、未認証の実行結果、Heartbeat・BASE による市場搬送は候補から除外する。

### 追加した台帳照合と残る実証

- **生成権**　固定版 `a2d92856b` の隔離用読取 RPC `exec-tx-live-claims` は選択ブロックと TX profile を指定先端の状態から取得する。観測対象は指定した Claim と現在有効な全 Claim の和集合で、個別予算を同じ先端で読む。履歴の予算元が256件を超えた場合や読取欠損は保留。有限な検証会期用の観測上限であり、発行上限や有効期限は変更しない。
- **売買**　通常の `moe3-market` と `getMoe3Position` から、所有者、取引権限、手数料の支払先、仮想・実準備金、在庫、流通量、廃止量、発行量を照合する。整数の積と除算で約定を再計算し、売却では控除後の金額に最低受取額を適用する。出力 `tradeQuotes` は注文ごとの算定額。実際の登録者への支払いや burn の最終照合は別途必要。2モデル・Court・GC2 の負荷が重なる区間内に、少なくとも1件の約定対象 EXEC_TX の生成が必要。
- **競合支出**　`--conflict-outpoint` は専用の取引IDと出力番号。実行計画の `faults.doubleSpend.sourceTx` と `sourceIndex` に一致させる。4台で選択された全取引の入力から、当該原資を使用した取引と受理ブロックを抽出する。支払先ごとに受理済みの全出力を取得し、観測間に消費された出力も含めて払出し1件、専用宛先の新規 UTXO 1件を照合する。実出金は未承認。隔離受領証を払出しに数えない。
- **再編**　`faults.reorg.oldTip` の選択を1台以上で観測し、切り離しを `getVirtualChainFromBlock` の removed と added で確認する。4台で `newTip` を観測する。市場、EVM、UTXO の再生 root と旧枝での履行記録は、別途 DB と履行 journal の原記録でも照合する。
- **枯渇と復帰**　`faults.exhausted` に `emptyTip`（利用可能・予約済みともに0）、`reservedTip`（新規 Final の予約）、`resumedTip`（直後の選択ブロックで初回1件消費）、`newClaim` を記録する。4台の最終観測時刻が `resumeNs` と一致した場合に `recoveryNs` を返す。枯渇の開始から測定し、正常窓中の予期しない停止は除外しない。`recoveryPhases` は枯渇から4台すべての新規予約観測まで、その時点から4台すべての初回消費確認までを分ける。各障害の不足は `faultErrors` に併記する。別の検査で時間を測れても一つの不整合で全体は `BLOCKED`。
- **判定の限界**　役務の元期限・共有予約、モデルの実行、各要求と保護履歴、深い再編での保全停止、全口座の資金保存は、元の台帳と実行記録での照合を要する。数値入力だけで公開合格にしない。

### 12月13日00:11 JST の最終集計

[実行記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/verified.json)は **実走合格0件** とする。時刻と版の異なる結果は分けて記録した。

| 対象 | 確認した範囲 | 未確認 |
| --- | --- | --- |
| `a2d92856b` | Node 8、CLIライブラリ4、CLI本体9の[対象回帰21件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/cli.log)。新規開示の分離、署名者・期限、手数料原資と Mass、注文・拘束、優先順位、生成時計 | 4台接続、署名済み新規モデルの本受理・完全再実行、GC2取込みと決済 |
| [観測コード](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/observation/sources.sha256) | 合成回帰33件。CLI境界入力6組は別途の動作確認で、合格数に加算しない | 同時負荷を含む実測、実際の競合・再編・保全停止と元契約の照合 |
| `a10d0b640` | [T-N1の旧経路](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/rust-only-result.json)はFinal DAA 2319、receipt DAA 2719、worker受理 DAA 2720。2つの別プロセスが各7,869ブロックを再生し、支払い・決済状態が一致 | 模擬時計のテスト。現行の4台実走、10秒・600秒の所要時間は評価しない |

旧版の自動集計は先行のPython 27件と現行ソースのハッシュ差を検出し[停止](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/update-status.log)した。元の検査と結果は保存した。別途、固定したRustのログ・バイナリと、現行Pythonの保存コピー・作業ツリー・33件のログを版ごとに照合した。

### 12月12日23:38 JST の確認結果

[固定版の型検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/check-result.json) と [観測回帰33件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/observation/tests.log) に合格した。合成CLI試験で [10秒・10秒・600秒の境界](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/observation/limits/result.json) は再確認待ち、[1 ns 超過](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/live1/observation/one-over/result.json)、早期払い、再供給欠落、旧枝払い、重複出力を拒否した。実測合格は0件。実走にはGC2の取込み、LMCの保護・履行、同時稼働可能な新規モデルの3経路が必要。

### 23:13 JST の確認結果

**12月12日23:13 JST**　隔離固定版 `a10d0b640` の対象 Rust 回帰で [生成・復旧3件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/producer.log)、[注文・拘束・自動引継ぎ8件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/orders-pinned.log)、[既知の scheduler 順序1件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/cli.log) の計12件が合格。世代別の T-N1 支払試験は同じ実行ファイルで継続中。試験用の時計・台帳を使うため、結果を TX-09 の実測や新規 Claim の連続実績に含めない。

4台並行取得と既存記録の上書き拒否を含む [Python 27件](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-four-c7eT795z/tests.log) に合格した。入力は合成fixture。[実測した時計の対応](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/model-stop-2110/tx-profile/tx09-rust/clock-review.json) とネットワーク処理の実測は区別する。旧版の回帰や同じ試験の直接呼出しは加算しない。
