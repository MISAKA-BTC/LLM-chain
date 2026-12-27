# Goal　LLMarket T13の最小GC2・Pruned IBDと履歴復元の実装を完成させる

Mainnetでの長期稼働を前提に、最小GC2の発効後も、採択済みの信頼起点からPruned Nodeが同期・復帰し、同じ選択履歴のArchival Nodeと同じ合意状態・未決責任・会計結果を再構成できる通常経路を完成させる。長い履歴、資源不足、再編、DB移行で停止し続ける箇所や誤った確定を生む箇所を特定し、実装と回帰コードを修正する。

## 作業の開始点

基準は /Users/wata/.codex/worktrees/llmarket-t13-devnet/LLMarket 。基点56909e71efと、未追跡ファイルを含む現在の差分を読む。追補46の記録は復元30項目のうち接続25件、既存実装との照合5件、回帰登録200件。これは当時の静的な棚卸しで、実行結果ではない。以降に分割再開と資源待ちの実装が進んでいる。まず現物の呼出経路と最新の引継ぎを照合し、接続済みの処理を利用する。

[原則](../PRINCIPLES.md)、現行[RFC](../rfc/README.md)・[ADR](../adr/README.md)全20組を正本とする。特に0010・0011・0018・0020、関連0006・0008・0009・0012・0014〜0017・0019と[復元30項目](t13-rfc-implementation.md#t13-recovery-cases)、[回帰一覧](t13-gc2-regressions.md)、[統合手順](t13-gc2-pruned-recovery.md)を照合する。[旧指摘](t13-gc2-handoff-rounds35.md#review45)は当時の調査記録として扱う。一覧外の採択要件も含める。

## 最優先の実装

### P0-1　保留と破損を通常の呼出元まで区別する

- [通常Consensus](../../consensus/src/consensus/mod.rs)の get_virtual_chain_from_block と get_selected_parent_hash のGC2経路には、すでに[HistoryReadV1](../../consensus/core/src/errors/consensus.rs)への変換がある。これを再利用し、読取継続・メモリ待ち・保存領域待ち・取得待ち・世代変更・中断・不整合・利用不能の各結果をどの呼出元がどう処理するか照合する。既存の分類を失う箇所から修正する。
- まず[仮想チェーンの受理履歴](../../rpc/service/src/converter/consensus/acceptance.rs)の path で、確認数の照合中に選択枝が変わると RpcError::General になる経路を確認する。同期RPC・CLIと外部利用側への引継ぎで、世代の取り直し、同じ位置からの再開、資料の再取得、破損による停止を機械的に区別できるようにする。既存クライアントとの互換性を保ち、文字列判定、一律の再試行、判断不能時の旧親への代替を避ける。
- [本文の復元](../../consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs)は既に[availability::completed](../../consensus/src/model/stores/gc2_bootstrap/recovery/availability.rs)を使う。[起動と再開](../../consensus/src/consensus/factory/gc2_recovery.rs)、同期RPC・CLIまで分類が保たれるか追い、未接続箇所を直す。正常行の予約拒否と回復、取得途中、完全取得後の必須行欠損、digest・root不一致を区別する。復元途中の世代を公開しない。
- 支払・再投資・EXEC側に、どの型で保留を返し、いつ再開できるかを引き継ぐ。未確認を未払い、残高ゼロ、取引失効として確定しない。既存RPCとの互換性を維持する。

### P0-2　長い履歴の分割再開を通常の同期・照会に接続する

- [状態再生](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/resume.rs)の palw_historical_slice_v1 と[枝差分](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)の gc2_reader_delta_v1 を起点に、Pruned IBD、再起動、通常RPC、支払照会からの再開を追う。gc2_schedule_child_v2 と palw_service_payment_child_v1 の契約を維持する。安定した履歴と十分な資源の下で、再照会が同じ区間を繰り返す箇所を解消する。
- 1回の max_parent_reads、メモリ予約、保持件数、解放、中断を維持する。先端が延びたときは再確認できた進捗を活かし、別枝・別契約・別所有者・別取込世代・別Pruning起点の途中結果を混ぜない。合流点、取り外し分、元のroot、受理子が拘束する親を照合するまで確定しない。
- 要求1件、上限の直前・一致・超過・複数倍、近いPruning起点、再編、同一先端での世代変更、資料再取得、複数の同時照会を回帰で覆う。既存回帰の対象が同じなら再利用する。

### P0-3　管理DB v11の移行と旧契約の互換性を仕上げる

- [既存の版管理](../../consensus/src/consensus/factory.rs)と[復元用目録](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs)を起動・再起動・IBD・世代切替の全入口で点検する。v8〜v10は管理情報のみを更新し、書込み中断や再試行時も現用・staging・未決責任・署名原本を保つ。v11の同期前に新形式を書かない。旧バイナリによる直接再開を防ぐ。
- 完全行のみの旧v10目録と対応形式を宣言したv11目録を区別し、誤表示、破損、旧形式との混在、移行中断を回帰にする。旧版へ戻す際は更新前に停止して保全したバックアップを使うこと、最新の署名・曝露原本を巻き戻さないことを引継ぎに記す。実DBへの適用は行わない。

## 引継ぎの形式

各作業の区切りで、対象の基点と差分、直した通常経路、追加・再利用した回帰、未接続箇所と次の修正先を報告する。特に履歴照会は「呼出元 → 返却型 → 再開条件 → 外部の観測点」を一覧で渡す。共有ファイルと新規の未追跡ファイルを明示する。実装済みの件数に未実行の回帰合格を含めない。

## 担当範囲と完了条件

1. 空DB・長期停止・分割取得・中断再開・取得先変更から、認証済みcheckpoint、必要な後続履歴、状態rootと認証index、通常同期への移行までを追う。任意peerの自己申告や未採択の信頼起点を採用しない。Devnet・Testnet・Mainnetで同じ実装を使い、発効条件と採択済み設定の違いを明示する。
2. TB1の元委任・独立回、Job・Original・Claim・G14・Final、GC2・Ticket・Work、Court・証拠・Slash、担保・予約、UTXO・MuHash、報酬・入金、MOE3・注文・POSITION・MDC-24を通して、当初の契約・期限・一回性をrestart、reorg、undo/redo、IBD後も復元する。署名・曝露journalを独立保全する。未決債務の消失や二重決済を防止する。
3. 複数GC周期を前提に、保持義務、差分の親、共有資料の参照、再生下限、期限後の解放、RAM・DB・I/O・一時領域の上限を確認する。圧縮後も増え続けるデータと削除できない根拠を明記し、安全に解消できる実装不足を修正する。
4. 復元担当はノードの保存・復元、履歴API、同期状態と再開理由の同期RPC・CLIを担当する。本体担当はTB1・独立乱数、採掘・報酬再投資、毎秒EXECの生成と期限管理、注文・取消の再投入、市場処理を担当する。Studio・Wallet・WASM、一般CLIと外部RPCの利用側はクライアント担当。境界をまたぐ変更は型、呼出例、互換条件、必要な相手側の変更を記録する。共有ファイルの編集範囲を分ける。別worktreeを使う場合も未コミット差分を含めて基準と照合し、他担当の変更を巻き戻さない。
5. 独立課題は子エージェントに分け、主担当と各子が対象のAGENTS.mdに従ってGPT APIを活用する。合成例や公開可能な最小限の入力を使い、利用量・採否を記録する。モデル計算の暗号学的正当性証明は導入しない。
6. 要件ごとに通常の呼出元、保存・再開、外部観測、回帰名、残件を管理表・PLANS.mdへ反映する。既存の回帰で覆えない境界に回帰を追加し、[全46項目](../devnet/verification-46.md)の実証担当に再現手順と期待結果を渡す。仕様上の未決定、実装不足、実行未確認を分離する。実装可能な未接続箇所を残したまま完了にしない。

このGoalでは実装・回帰コード作成・静的確認を担当する。型検査、ビルド、実行試験、容量実測は別担当。実DB変更、公開署名、資金操作、公開発効、配備、pushは行わない。実装完了、実測合格、公開可否を別々に報告する。
