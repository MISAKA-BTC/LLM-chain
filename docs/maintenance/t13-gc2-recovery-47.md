# T13 復元追補47　長期履歴、資源待ち、世代移行

2026-12-27。基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と当日作業差分。固定版は未作成。対象は[Goal](t13-gc2-integration-goal.md)のノード、履歴API、同期状態と復元入口。[30項目](t13-rfc-implementation.md#t13-recovery-cases)に次の境界を追加した。[回帰索引](t13-gc2-regressions.md)の番号は関数定義への参照。全行とも型検査、ビルド、実行、実測前。

## 通常経路と再開条件

| 入口と担当 | 保存、再開、拒否条件 | 観測、回帰 |
|---|---|---|
| Consensus の get_virtual_chain_from_block / get_selected_parent_hash | [履歴読取](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1.rs)から受理済みリンクを検査。[枝差分](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)は保持起点照合と同一の読取予算を使用。合流まで全取り外しを保持し、追加は先頭K件まで。K=0でも合流を確認する。DAGは進む側の決定に限定。先端延長は元先端まで受理履歴が連続したときだけ再利用 | ConsensusError::History、retention.historyReaders、N123–129、R45、R79 |
| 日程、役務入金、報酬再投資の原資確認 | [gc2_schedule_child_v2](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs)と palw_service_payment_child_v1 から直後の受理子を取得。[過去状態](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/resume.rs)はtip又は保存点からundo、区間分割redo。各deltaの対象、親、前後rootと子が拘束するcommitmentを照合。取得待ちだけ別の起点を試す。[支払履歴](../../consensus/core/src/palw_autonomous_income/drain.rs)は同額でも最初の支払を越えない。未決行の前進を保存できた場合に限り次ページを優先 | detached、残存queue、支払coinbase、受理位置、UTXO。N134–141、N170–172、N175、N178、N183 |
| 認証、旧CERT、再起動 | [gc2_ancestry_v1](../../consensus/src/pipeline/virtual_processor/processor/gc2_ancestry_v1.rs)で同じprofile、epoch、Pruning起点、宣言と受理の区別を維持。原本の連続した区間だけ連結。古い支払先ヒント欠落時は[直下の子](../../consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1/paid_children.rs)を実際のlevel 0集合の格納順に再開。完全走査でも未検出なら保留。検証途中の空の成功ページは返さない | certified index、secure/confirmed head、N76–78、N142–144、N175–177 |
| 起動、停止後の再開、初回IBD | [Factory](../../consensus/src/consensus/factory.rs)で管理DB更新後、[Consensus](../../consensus/src/consensus/mod.rs)で既存履歴・genesis・保存レイアウト・tipを初期化前に照合。[世代取込](../../consensus/src/consensus/factory/gc2_recovery.rs)は前身と採択済み目録に拘束。同期済みページと再検査の進捗を区別し、再openで順序・全行・実行可能状態・認証・仮想と配信用UTXOを照合 | startup、materialRecovery、N06–11、N130–131、N145–154、N168 |
| 通常のheaders-first IBDとstaging | reachabilityの直後の選択子を同じロック内で取得。ヘッダ実体、直接親、選択親、失格状態と選択tipを検査。行ストリームは復元前後の証人が必要。[IBD](../../protocol/flows/src/ibd/flow.rs)は完了epochと未決資料の検査後に切替。同期結果不明なら前後の管理情報を再照合し、判定不能なら両世代を保全し書込み停止 | N155–157、N162–165、N173–174、R71、R80–81 |
| v8〜10→11、旧目録 | 管理情報と未知プロパティを保全しv11同期前の新形式書込みを拒否。旧v10目録は完全行限定、v11は形式の明示が必要。圧縮リンクはヘッダから全固定行を再構成し原digestを確認。古いハンドルと未登録ディレクトリの流用を拒否 | N121–122、N154、N158–161、N168–169 |
| Prunedの周期回収 | [pruning worker](../../consensus/src/pipeline/pruning_processor/processor.rs)から本文4件、受理リンク最大256件走査・8件変換ごとに制御を返す。本文は圧縮を保留した後発キーも次周で再走査。起点前進だけで未完の周回を捨てず、取込epoch変更では区切りを破棄。旧世代回収前に再照合、終了済みDBの低容量通知を廃棄 | retainedBodyStorage.completedPassesThisInstance、acceptedLinkStorage、N111–112、N132–133、N166–168 |

### 取込と公開の境界

| 呼出元 | 保存、異常と再開 | 観測 |
|---|---|---|
| 起動時の旧DB補完、取込開始、段階更新、完了 | [PruningMetaStores](../../consensus/src/model/stores/pruning_meta.rs) は永続化後にキャッシュを更新。結果不明ならキャッシュを破棄し再同期まで配信を抑止。安定印がない場合に補完できるのは取込履歴のないepoch 0のみ | 完了済みepochと配信位置。N179–182 |
| 役務支払と仮想状態再開 | [支払読取](../../consensus/core/src/palw_autonomous_income/credit.rs) は get_block_status_checked_v1 で欠損・拒否・不整合を区別。起動時の保存先端、仮想解決前の読取予約、GC2書込み前の容量停止は[仮想worker](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_notifications.rs)で250ミリ秒から最大30秒の間隔で再確認。通常入力と終了通知を優先 | 未決行、仮想親、未公開認証。N183、N185 |
| Pruning起点の移動 | [commit_move](../../consensus/src/model/stores/pruning.rs)で履歴標本、起点、保持根を同期書込み。失敗時はDBを再読、未完の配信位置や削除があればWAL同期後に再開。無通信時も未完処理を確認 | 起点番号、配信UTXO位置、削除済み範囲。N184 |
| IbdFlow::sync_pruning_point_utxoset | [replayable_utxo](../../protocol/flows/src/ibd/gc2_bootstrap.rs) は同じ起点の PruningUtxoResourceWait のMemory・Storageだけを再試行。毎回採択条件とセッションを確認し、切断・期限切れ・別epochでは打切り。消費したPQ前身は改めて取得・認証。上限1,000行の[ページ](../../consensus/src/model/stores/utxo_set.rs)を予約してputし、受信チャンク単位でMuHashを前進。仮想コピーは取込表を再認証し、同一セッションの保存先が取込表の先頭から完全一致すれば次の行から書き込む。PruningUtxoLocalDataInvalid は容量再試行とpeerへの拒否通知を抑止し、未完の配信を止める。コピー後は元表を格納順に全行比較して預入索引を再構築。状態とMuHashは同じ同期バッチで確定 | 完了印、預入索引、同一選択点での全UTXO。N186–190 |

### 呼出側への契約

- [HistoryReadV1](../../consensus/core/src/errors/consensus.rs) はローカルの分類。既存メソッド、成功応答、外部RPCの形式は維持する。Rustの列挙型を網羅的に照合する利用側は新しい History 分岐を追加する。例えば `Err(ConsensusError::History(HistoryReadV1::Continue, _))` は同じfrom、limit、選択条件で次の手番に再照会。io境界は `.map_err(ConsensusError::into_history_io_v1)?` で原因を保つ。
- Memory、Storage、Source は各資源回復又は必要資料の再取得後に再照会。GenerationChanged は選択状態を取得し直す。Interrupted は中断を尊重。InvalidData は不整合を記録して公開を止める。Unavailable は競合などで未確認の状態。無条件ループ、文字列比較、旧親への代替をしない。存在しない照会起点の HeaderNotFound 等は従来どおり。
- 本体の [origin_result](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs) は `native.palw_service_history_continues_v1(&error)` を使う。WouldBlock のみでは連続実行しない。未確認を未払い、残高ゼロ、失効、再署名許可に変換しない。元の選択先端・公開世代・原期限を再照合する。毎秒EXEC、注文やJobの再投入、Wallet表示と外部RPC統合は各担当の判定を維持する。
- 資源待ちは[判定](../../consensus/src/model/stores/gc2_bootstrap/recovery/availability.rs)と[再開](../../consensus/src/model/stores/gc2_bootstrap/recovery/progress.rs)を共有する。採択済み起動では250 msから最大30秒の待機の前後で鮮度を検査。完全取得後の必須行欠損、digest不一致、失効、所有者変更は資源回復ループに入れない。起動前の観測記録は生存証明にならない。
- プロセス内の枝差分は公開4、修復3、日程4枠、過去状態と旧CERT支払探索は各4枠。進行中の全件を巡回で追い出さず、未使用300秒を目安に解放する。再起動時は原本と保存点から再計算。取込済みページは再照合後に再利用。新しい問い合わせ先や別DBのカーソルを信用しない。期限内に資源と資料が戻ること、再照会機会、処理速度に対して選択履歴が安定することが前進の前提。

## 採択範囲の照合

[原則](../PRINCIPLES.md)、現行[RFC](../rfc/README.md)と同番号の[ADR](../adr/README.md)を組にして保存・復元側を照合。以下の観測は固定候補の検査項目であり、同一会期での成立は未確認。旧契約は当時の受付条件に従う。

| 組 | 通常の復元入口、保存する根拠 | 復元後の照合、関連回帰 |
|---|---|---|
| 0001 | gc2_execution、check_pq_restored_state。網・genesis・認可鍵世代、移行元 | 旧署名の権限を維持。N04–05、R46–47 |
| 0002 | PALW carriageと実行規則の選択。元Jobが拘束した実行契約とカーネル | 元契約と再実行資料の対応。R07–08、R55 |
| 0003 | Job索引、Original同意と生成入力の参照をdeltaへ保存 | 同一Jobの繰返しと別枝で受付を重複させない。R07–08、R53 |
| 0004 | check_selected_gc2_credit_coverage_v1。Ticket、Attempt、数値Workの両方向索引 | 競合時の重複credit排除。N84、R60–66 |
| 0005 | qf1_legacy、保管庫のOriginal・EXEC原本と選択鍵 | 本文IDと四Root、最終参照。REVIEW_HOLD維持。N41、N54、N93–99 |
| 0006 | check_selected_rounds_v1、委任・元同意・独立回、別保管の署名・曝露 | 交代、撤回、枝変更後も別の抽選や二重署名を許さない。R01–06、R68–76、N113–120 |
| 0007 | 登録状態と選択receipt、BFT決定、規則版 | 係数1.0、BaseCompatible、BFT決定を保持。再実行結果による自動採用なし。R55、N104–110は関連状態のみ。承認全体は本体と照合 |
| 0008 | Panel元入力、選出・承認・受付時計とEXEC | producer排除と正規席、元期限とFinal。R07–12 |
| 0009 | validate_recoveries、check_restored_reporter_payments_v1。事件と公開証拠、徴収元と分割支払 | 未決事件と留保、回収額、受取UTXO。N01、R10–14、R23 |
| 0010 | material gate、共有blob、供給者世代、署名済みACK | 期限、最後の共有参照、mirror変更、原資。N43、N68–72、N93–100、N149–152 |
| 0011 | 受付時契約別にGC2認証原本、受理リンク、公開印を復元 | 標準G14、旧契約、P2、最小GC2を分離。最小版のG14・Gate C各1席と6時間窓を維持。N76–78、N142–144、R77–79 |
| 0012 | check_restored_custody_v1。用途別lot、review、未決予約、Slash | 選択UTXOと逆引き、留保の過不足。N104–110、R04–06 |
| 0013 | 最小版の採択条項のみ元契約のtargetとJob別報酬を再生。MWA1全体は提案 | 元受賞、拘束と決済を個別照合。N60、R14–16。報酬算出自体は本体 |
| 0014 | schedule、日程の元ブロック、受付・実行・確定時計、共有予約 | EXEC発効境界と元期限、再開時の親。N123–131、N155、R55 |
| 0015 | validate_maturity_cold_start_v1、受賞本文、報酬frontier、支払元と子の承認 | 受賞→成熟→UTXO→再投資を分離。N13–14、N131、N170–172、N178、N183、R15–16 |
| 0016 | check_snapshot、mdc::pending、MOE3 FIFO、POSITION、MDC-24旧債務 | 約定順、原発行ID、取消、丸め、釣銭、未決残高。N85–91、R17–27 |
| 0017 | bmr1_restore、停止・解除・廃止時の担保と未確定報酬 | 対象と保護対象の分離、undo後の再拘束。N104–110、R43 |
| 0018 | 目録、Pruned IBD、起点、選択・仮想・配信用UTXO、世代別GC。§3は提案 | MuHashとPALW root、全件照合、再開と容量。N101–103、N132–133、N145–169、N179–182、N184–190、R80–81 |
| 0019 | getPalwFenceSchedule、gc2-sync、gc2-materials、起動観測 | 保留・取得中・公開済みの区別。N64–66、N73–74、N129、N153 |
| 0020 | audit_with_adoption、公開profileの設定と同一選択枝の照合 | 独立採択と発効が必要。N02–03、N24、N62、N64–65、R81。公開発効と公開再現は保留 |

## 長期容量と判定の限界

- ノード共通の既存profile判定に従う。Devnet固有の合格条件を追加しない。採択済み信頼起点を置き換える権限をGCには持たせない。署名・乱数曝露の原本、未決Courtと担保、支払途中の権利、差分の親、最後の共有参照を保護。6時間の経過だけで削除しない。
- 本文の可逆圧縮、ヘッダと受理リンクの重複削減、UTXOの差分、世代間の同一ページ再利用、参照終了後の資料と不要世代の回収は物理量を削減する。固定起点以降の再検証用ヘッダ・受理リンク・本文・差分・認証原本、存続資産、未決責任、独立journalは履歴又は所有者数に応じて増える。上限到達時は保留。長期実測と次の独立採択を要する容量計画は公開前の課題。
- 枝差分の全取り外しと上限なし照会の応答は長さに比例する。予約を確保できない場合は未完成の結果を返さない。状態再生は全経路配列を必要としない。DB、WAL、圧縮時の新旧両方、検証用展開、切替時の二世代、外部資料の実容量を別々に測る。論理削減量を空き容量に算入しない。
- [統合手順](t13-gc2-pruned-recovery.md)の停止位置と全46行を同一会期で検証する。仕様未決は公開値、発効時点、次回の信頼起点。実行未確認は型整合性、回帰、旧バイナリの拒否、Pruned/Archival一致、複数GC周期、容量・速度と公開再現。独立監査と運用承認は別判定。

### 実装と検証の区分

- 追補46の200件に新規68件、既存3件を追加し、計271件の関数名・属性・パッケージを照合した。対象Rust 66ファイルは構文の読取りのみ。型検査・実行・実DB変更なし。
- 同期結果が不明な場合に複数索引の既存キャッシュをそのまま配信できない。GC2の複合公開や一部のsidecarで使う write_pruning_import_barrier は、容量停止を事前に確認できた経路と区別し、実際の同期書込み失敗時に処理を停止する。ここでの復旧はコールド再読を要する。プロセス内で自律再開できる範囲に含めない。再開を拡張する際は各索引の公開を同期後に移し、同一世代の前後像を照合する。結果不明の一括書込みを無条件に再送しない。
- 受信中のUTXOチャンクは接続と同一セッションの間だけ再利用する。プロセス終了後に途中のMuHashを信用しない。採択目録のページ保存と通常IBDのストリームを区別する。

<a id="files47"></a>
## 共有差分と未追跡ファイル

固定時には作業ツリーの現物を含める。下記は静的確認範囲の一覧。従前の未追跡差分も含み、各ファイル全体の作成者を表さない。共有の processor.rs、consensus/mod.rs、factory.rs、flow.rs は復元・読取・容量判定の該当箇所のみ。本体のJob生成や資金再投入、クライアントの外部RPCは各担当の範囲。

未追跡（29件）

```text
consensus/core/src/palw_autonomous_income/credit.rs
consensus/core/src/palw_autonomous_income/drain.rs
consensus/core/src/palw_autonomous_income/drain/tests.rs
consensus/src/consensus/factory/gc2_execution.rs
consensus/src/consensus/factory/gc2_recovery.rs
consensus/src/consensus/gc2_material_gate.rs
consensus/src/model/stores/block_transactions/cold.rs
consensus/src/model/stores/gc2_bootstrap/recovery.rs
consensus/src/model/stores/gc2_bootstrap/recovery/availability.rs
consensus/src/model/stores/gc2_bootstrap/recovery/https.rs
consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs
consensus/src/model/stores/gc2_bootstrap/recovery/progress.rs
consensus/src/model/stores/gc2_ledger/compact.rs
consensus/src/model/stores/qf1_legacy.rs
consensus/src/pipeline/virtual_processor/processor/bmr1_restore.rs
consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1/paid_children.rs
consensus/src/pipeline/virtual_processor/processor/gc2_court_restore.rs
consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs
consensus/src/pipeline/virtual_processor/processor/gc2_history_notifications.rs
consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/recovery.rs
consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/resume.rs
consensus/src/pipeline/virtual_processor/processor/payout_restore.rs
consensus/src/pipeline/virtual_processor/processor/round_restore.rs
docs/maintenance/t13-gc2-handoff-rounds35.md
docs/maintenance/t13-gc2-pruned-recovery.md
docs/maintenance/t13-gc2-recovery-47.md
docs/maintenance/t13-gc2-regressions.md
docs/maintenance/t13-rfc-implementation.md
protocol/flows/src/ibd/gc2_bootstrap.rs
```

追跡中（43件）

```text
PLANS.md
components/consensusmanager/src/lib.rs
components/consensusmanager/src/staging_lifecycle_tests.rs
consensus/core/src/api/mod.rs
consensus/core/src/block/transactions_v3.rs
consensus/core/src/errors/consensus.rs
consensus/core/src/errors/pruning.rs
consensus/core/src/palw_autonomous_income.rs
consensus/core/src/palw_gc2/header.rs
consensus/src/consensus/ctl.rs
consensus/src/consensus/factory.rs
consensus/src/consensus/mod.rs
consensus/src/model/stores/block_transactions/tx_id_projection_tests.rs
consensus/src/model/stores/evm.rs
consensus/src/model/stores/pruning.rs
consensus/src/model/stores/pruning_meta.rs
consensus/src/model/stores/statuses.rs
consensus/src/model/stores/utxo_multisets.rs
consensus/src/model/stores/utxo_set.rs
consensus/src/pipeline/pruning_processor/processor.rs
consensus/src/pipeline/virtual_processor/processor.rs
consensus/src/pipeline/virtual_processor/processor/gc2_ancestry_v1.rs
consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1.rs
consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1.rs
consensus/src/pipeline/virtual_processor/processor/gc2_history_v1.rs
consensus/src/pipeline/virtual_processor/processor/gc2_virtual_v1.rs
consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs
consensus/src/pipeline/virtual_processor/processor/native_checkpoint_headers_v1.rs
consensus/src/pipeline/virtual_processor/processor/palw.rs
consensus/src/pipeline/virtual_processor/processor/palw_accept.rs
consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1.rs
consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs
consensus/src/pipeline/virtual_processor/processor/row_stream_v1.rs
consensus/src/pipeline/virtual_processor/processor/template_parent_snapshot_v1.rs
consensus/src/processes/reachability/inquirer.rs
consensus/tests/pq_db_compatibility.rs
kaspad/src/daemon.rs
misaka/apps/cli/src/palw_status.rs
protocol/flows/src/ibd/flow.rs
protocol/p2p/src/common.rs
protocol/p2p/src/core/router.rs
testing/integration/src/consensus_integration_tests.rs
utils/src/storage_budget.rs
```

## GPT API利用記録

共通Agent Graph、gpt-6.3-astra。各担当が合成例を別会話で送信しプレビューと入力SHA256を照合。implementはxhigh、reviewはhigh。全8件完了。数値は入力、出力、出力に含む推論の順。回答の自動実行なし。独立監査の証跡には含めない。

| 担当・工程 | 入力SHA256 | tokens | 採否 |
|---|---|---|---|
| 主 implement | aa45e087d5321500ee52382bc6526d4c453bc17c5d30d5b8723cd0b7ae962d59 | 120 / 14236 / 11585 | 先端固定、追加K件の循環保持、未完の非公開。深さ全走査は不採用 |
| 主 review | 299f4bb49e77abe505d3db97f56f59ad0cd77ac4bb056829a79b3fcede9a992b | 170 / 1363 / 580 | DAGの重なりと実際の受理親の差、上限と未確認の分離 |
| 履歴 implement | 4b8096654b90dae85dfe9b8ed4dc3f0fd3444963dbf6a22b7ca0a77f24842704 | 132 / 24913 / 16509 | 各親での中断注入。二次探索は不採用 |
| 履歴 review | 368b72a5f38e7435ebba905e06c66ae1e3e04b3de7c2969b50552a4b6af8154a | 247 / 6191 / 1095 | redo始点と保持下限の検査 |
| 資源 implement | 6d572a34f0a7806a5af6c77e38a448524b86e0c91576d7ca4cf24e9d60b78bed | 120 / 7365 / 3863 | 予約拒否後の同じ行からの再開。WouldBlock一律再試行は不採用 |
| 資源 review | 3296f5bb2b06fac2a95e83e17242d33d404285fa813f787bcf8cab2a40600bc0 | 150 / 7970 / 472 | ページ保存と再照合を分離、待機時に管理ロック解放 |
| DB implement | 1bea91941d5c5ca9598a06a213288913967379fe80766fe159a9fb2d1c6bef51 | 115 / 17475 / 11424 | metadata再読と未知属性の保全、null拒否。別ファイル案は不採用 |
| DB review | b66efc82fb5784471c47a7ad94732803abd9dc80bd86aa84d208c953024b0499 | 153 / 4448 / 333 | 同期失敗時の前後像とepoch照合、両世代保護 |
