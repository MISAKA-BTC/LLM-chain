# T13 復元担当への追加指示

## 2026-12-27　追補47の引継ぎ

[旧指摘](#review45)以降の履歴・資源・v11・長期GCは[追補管理表](t13-gc2-recovery-47.md)を参照。起動前に旧版を停止した状態で旧DB一式を保全する。旧版への復帰には更新前の保全世代のみを使い、最新の署名原本・署名開始印・乱数曝露journalを独立保管して照合する。世代判定が不明な場合に両DBを消去、時計を再設定、別の署名を生成しない。

日程・報酬・再投資は元の受理子、選択点、epoch、残高を再照合。HistoryReadV1::Continueと役務側の型付き継続だけを優先再開する。同期状態の旧版は追加診断欄がなくても読める。保留を公開済みと表示しない。実動担当へ[再現手順](t13-gc2-pruned-recovery.md#recovery47)と[回帰271件](t13-gc2-regressions.md)を引き継ぐ。実行・公開判定前。

取込の同じepoch・起点・段階でのみUTXOの受信チャンクを再試行する。切断後は現用世代、未完印、取得済み資料を再確認し、消費済みのPQ前身や署名を再使用しない。複数索引を同時更新中に同期結果が不明になった場合は配信を止めて永続状態を再読する。追補47の[共有・未追跡ファイル](t13-gc2-recovery-47.md#files47)を固定候補に含める。

<a id="review45"></a>
## 追補45の確認後に優先する修正（rounds37）

2026-12-27、基点56909e71efと共有作業差分。[復元30項目](t13-rfc-implementation.md#t13-recovery-cases)の接続25、既存照合5は静的な分類。全件実行前。以下の2点を修正し、[回帰一覧](t13-gc2-regressions.md)と実装管理表に反映する。先行作業の数値は下に履歴として残す。

1. **長い履歴の状態再構成を再開可能にする。** [日程と会計の読取](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs)は発効後の直後の子を取得できるようになった。その先の [palw_historical_load_detached_v1 と palw_historical_from_pruning_v1](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1.rs)では通常照会が [checked_chain_path_v1](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1.rs) を毎回先頭から実行する。1回の max_parent_reads 以内に合流点が確定しなければ HistoricalPathTooLong で戻り、同じ条件での再試行でも先に進めない。tip側で失敗すれば近いPruning起点への代替も試さずに戻る。支払確認や後続Jobの原資確認が保留され続ける可能性がある。
   - 読取回数、メモリ予約、進捗の保持件数を制限して再開する。元の対象、profile、選択枝、取込世代、Pruning起点の一致を再確認する。先端だけが延びる場合は同一履歴と確認できた部分に限って進捗を引き継ぐ。別枝や別世代の途中状態を混ぜない。最終rootと受理子が拘束する親の値を照合してから返す。
   - 1回の上限の前後と複数倍、再編、同一先端での取込世代変更を回帰にする。途中は未確認とし、安定した履歴では有限回でArchivalと同じ結果に到達すること。共有ツリーの gc2_schedule_child_v2 と支払APIを維持する。
2. **本文展開の資源不足を破損と区別する。** [cold::decode](../../consensus/src/model/stores/block_transactions/cold.rs) は展開用メモリを確保できない場合に LocalResourceUnavailable を返す。[verify_inventory](../../consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs) の verify_body_row(...).map_err(invalid) はこれも InvalidData に変換する。[復元の最終処理](../../consensus/src/consensus/factory/gc2_recovery.rs)ではどちらも保留となる。誤受理を確認したわけではない。
   - [reader_store_io_error](../../consensus/src/consensus/mod.rs) の分類を参考に、一時資源不足は再試行可能な理由として呼出元まで保存する。完全取得済み台帳での必須行欠損、形式不正、原文digest不一致は一時資源不足に変換しない。途中世代を公開しない。
   - 同じ正常な保存行で初回は予約拒否、資源回復後に成功する場合と、本文不一致が続く場合を別々に追加する。保留理由と再試行の可否を確認する。

現在進行中のDB版更新も継続する。[書込前の版確認](../../consensus/src/consensus/factory.rs)と[復元用目録](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs)を別々に検査する。新しい物理形式を初めて書く前に旧バイナリの再オープンを防止し、旧版からの移行中断・再開、採択済み旧目録の読込、新形式を旧版と偽った不整合の拒否を回帰に含める。実DBは変更しない。

## 追補35時点の記録

2026-12-27、基点 56909e71ef と共有作業差分。最小GC2・Pruned・IBD・永続化・履歴復元のGoalは継続する。実装を優先し、既存の再生条件と未決責任を維持する。[復元30項目](t13-rfc-implementation.md#t13-recovery-cases)では接続17、既存5、部分8。全行が実行未検証。以下は通常コードの静的な照合結果で、実機での発生件数は未確認。

## 追補　rounds36 の担当境界

復元追補44の時点で管理表は接続23、既存5、部分2。残りは物理履歴と署名済み原本の全種別。以下の前回記録から作業が進んだため、着手時に次の分担を優先する。

- 本体側で [受理済みの子を取り出す処理](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs) と [通常Consensusの支払用API](../../consensus/src/consensus/mod.rs) を接続した。既存の gc2_checked_child_on_path_v1 を使い、支払と受理の照会では汎用の枝差分取得と親の文字列エラー変換を経由しない。支払待ちの続きは[同一インスタンス内](../../consensus/core/src/palw_autonomous_income/drain.rs)で再確認する。支払専用APIの重複実装は不要。
- 復元担当の優先箇所は [過去の状態の再構成](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1.rs)。palw_historical_parent_checked_v1 から呼ぶ palw_historical_load_detached_v1 の通常経路と palw_historical_from_pruning_v1 は、状態遷移を適用する前の gc2_chain_path_checked_v1 で単一回の上限を超え得る。直後の子を取得できても、ここで履歴が不足すれば入金は未確認のままになる。公開読取の1回の上限を維持し、再照会で前進する経路を実装する。起動時の同期再生を無制限に公開呼出へ転用しない。
- 同一の状態所有者・契約・取込世代・Pruning Pointに限定し、資源予約と中断、元のroot・子の親commitmentの照合を維持する。進行途中の状態や別枝の結果を公開しない。汎用の枝差分APIとエラー分類には下記の課題が残る。[引継ぎ用の再現手順](../devnet/t13-market-rewards.md#service-payment-path)は未実行。

## 前回の調査で優先した2点

1. **長い選択履歴で直後の子を取得できるようにする。** [報酬受理の照会](../../consensus/core/src/palw_autonomous_income/credit.rs)は1件、[支払待ち行列](../../consensus/core/src/palw_autonomous_income/drain.rs)も有限件の追加分を要求する。[GC2の経路照会](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1.rs)の gc2_rpc_chain_path_v1 は、合流点までの経路を一度の checked_chain_path_v1 で確定してから [into_limited_path](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_v1.rs) で切り詰める。max_parent_reads を超えると HistoricalPathTooLong になり、この読取の PathWalkV1 は次回に残らない。同じ入力での再試行だけでは進まない。
   - [祖先確認](../../consensus/src/pipeline/virtual_processor/processor/gc2_ancestry_v1.rs)の既存の有界な継続機構を調べる。受理済みの同一選択履歴上で、指定点の直後から要求件数までを安全に取り出す通常APIを用意する。汎用の枝差分APIは取り外し分を省略しない。共通点未確定の部分経路、宣言だけの親、異なる枝の子を確定結果として返さない。
   - 1回の読取上限、メモリ予約、profile、選択点と取込世代の照合を維持する。履歴の途中で先端が動く場合も、確認済みの区間を再利用できる条件を明示し、取り違えを防ぐ。待ち行列が1ページを超える場合の再開位置と原債務の照合条件を報酬担当に引き継ぐ。
2. **一時的な履歴不足と破損を呼出元まで区別する。** [通常Consensus](../../consensus/src/consensus/mod.rs)の get_selected_parent_hash は gc2_security_parent_at_v1 を経由し、get_virtual_chain_from_block は gc2_rpc_chain_path_v1 のエラーを GeneralOwned にまとめる。元の reader_store_io_error で区別した WouldBlock と InvalidData が[報酬照会](../../consensus/core/src/palw_autonomous_income.rs)の history_read ではどちらも Other になり得る。
   - gc2_security_parent_checked_v1 等の型付き結果を通常の履歴照会まで維持する。読取待ち、再開可能な上限到達、同一世代の不整合を区別する。文字列解析、全エラーの一律再試行、判定不能時の旧親への代替は禁止。既存契約での親選択は維持する。[診断契約](../rfc/0019-clients-rpc-and-diagnostics.md)に合わせる。

## 完了条件と分担

- 復元担当はノードの履歴読取とAPI、関連回帰コードを担当する。新設する型と呼出例を共有し、本体担当が支払・受理・再投資側の利用を接続する。同じファイルを並行編集しない。
- 上限の直前・一致・超過・複数倍の距離、要求1件、複数ページ、片側の枝外れ、再編、同一先端での取込世代変更、資料欠落からの再開、安定時の破損を区別する。前進しない再試行や、欠測だけで未払いを確定する処理を残さない。Pruned と Archival の受理子、支払outpoint、成熟、残高を照合する手順を残す。
- [RFC-0018](../rfc/0018-storage-pruning-and-ibd.md)に従い、[再生の下限](../../consensus/src/pipeline/pruning_processor/gc2_replay.rs)を維持する。受理リンクの圧縮と本文の保持量を別々に計上する。長期の物理容量は未測定。既存データを削除して容量目標を満たさない。
- その後、部分8件の残作業を進める。TicketとWorkの混在、長期の履歴保持、署名原本の全種別、Slash会計、外部資料取得、供給者の長期保管と精算、担保と物理予約、MOE3・POSITIONの全種別を対象に、実装不足と運用実証待ちを分ける。実測・ビルド・公開操作は別担当。
