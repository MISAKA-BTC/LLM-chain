# T13 クライアント引継ぎ　clients52

2026-12-28　Codex③。両方とも `codex/t13-complete-clients` のローカル履歴。[Goal](t13-client-integration-goal.md) と [clients51のRFC・ADR全20組および受入表](t13-client-completion.md) を引き継ぐ。以下の追補を前回の残件記述より優先する。受付時契約、公開設定、合意、資産移行の発効条件は変更していない。

|対象|統合基点と今回の開始点|取り込む実装の順序|
|---|---|---|
|LLMarket|`79663c7f69693ff20e50f08080cf0cbb59b5d91b` から前回末尾 `f752e7dab72c93afb3ab1e6357d84bffe7161e28` までを含む|`210b7c4f0a1acf39bbd199017815a3a1d3da5b03`、`df1340eb449f6bc833f46f59829ddf2c6d9df911`、`6ba2089bcaa76fbb5f49862b7f0922ee60516f21`、`e1450dbd3d840e3ae23429ff8baa04d29c9d7cf5`|
|MISAKA-Studio|`4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5` から前回末尾 `6e40d5c5a8210a33a6854a790f78275f44949390` までを含む|`c34de515de7144f0ebbcc061512ed0155d1115e4`、`c10cddfd612d2ce6fd438ec200cf5df5b636e502`、`da55f4b8e534c521c5d44b3404fb17cf2758452d`。手順書込み `fb3aa129e0efbaa1c9c68c0b6ef453009ff11650`|

## 通常経路と回帰コード

検証担当は対象候補と同一の署名済み原本、操作ID、網、受理元と位置、選択親、前後root、公開世代、再起動時の保存版を記録する。以下はすべて未実行。

### 市場　RFC-0015、0016、0019　C04・C06・C07・D01〜D04・D11

`palw position-receipt --operation ID` で原本の受理群を照合し、ローカルの `actionCheckpoint` を保持。外部RPC `moe3-action-acceptance-v1` の供給側とCLIは同一IDの各出現を調べる。受理元にある原本と正確なindexは必須。別の併合元に同じ署名済みバイト列があっても元の位置を変更しない。異なる証人データ、欠落・競合は不明または照合エラー。回帰は `merged_copies_require_original_bytes_and_a_unique_source_slot` と `a_copy_does_not_replace_the_exact_original_source_index_or_signed_bytes`。

SDK `market_action::ActionCheckpoint`、wRPC `read_market_action` / `getMoe3ActionReceipt`、Wallet Core・WASM `observeMoe3ActionReceipt` は保存原本から再照会し、StudioはCLIの観測を `position-observation.ts` で照合する。既存のv1を維持し、次の状態のみ `assetEffect` の版を分ける。旧応答や撤回後に個別明細を補完しない。旧版で不明だった保存点は元のCLI操作から再読し、旧保存点を上書きしない。

|取引と観測点|期待値と不成立条件|回帰名|
|---|---|---|
|連続板の自己対当防止 v2 `placementRelease`|5 lot、3 atoms/lot、tick 100。2 lot約定後の停止で買い拘束50,000 sompiを、支払19,700、価格改善300、未約定返金30,000に分ける。売りは15 atomsを先に確保してから未約定9を返す。取消・差替の返金へ加算しない|`incoming_limit_separates_self_match_release_from_savings_and_cancellation`、`mixed_sell_must_fund_the_full_order_before_reusing_its_unfilled_atoms`、`terminal_buy_receipt_cannot_double_count_savings_or_change_signed_terms`|
|上場40回内の同一受理群での発注と取消・差替 v3 `auctionClose`|受理直前の非存在、同一期間と注文条件、両方の原本、署名者の通番区間と一意な後続通番、終了行の注文ID・取消ID・受理blockを照合。元注文は初期拘束と残0、返金は閉じた操作のみ。売り15から12へ差替えてさらに取消なら、差替で旧15を解放し新12を拘束、最後の取消で12を解放。履歴・公開世代欠落、別ID、別期間、重複通番では確定しない|`same_group_listing_close_identifies_both_packets_and_only_one_refund`、`replacement_then_cancellation_separates_the_two_listing_reservations`、`mixed_listing_return_is_available_only_after_the_full_reservation`、`listing_close_requires_a_later_nonce_and_never_refunds_the_new_order_twice`、`listing_close_link_must_survive_the_latest_order_read`|
|CLIとStudioの再読|受理直後・切断・同一URL再接続・再編・再受理で上記の値か不明を比較。返金債務を支出可能なUTXOや外部出金の受領に転用しない|Studio `position-observation.test.ts` の自己対当防止と同一群の取消|

### 支払と加入　RFC-0001、0012、0015、0019　C03〜C06・D03・D07・D11

- 通常の支払保存と原本再開は `wallet/core/src/utxo/payments` を経る。Unixの保存直前に共有入力を `.wallet-saving` で保護する。ディレクトリロック内で改訂番号を再検査し、現行原本と同じ実体の `.seal` を保持。原本欠落時は旧版に戻らない。保護後に中断した保存は別所有者の未確定予約として回収しない。元の原本と予約を復元できない場合は保留。回帰 `interrupted_payment_cas_cannot_be_reclaimed_as_dead_pending`、`one_revision_one_writer_and_missing_primary_never_rewinds`。
- `palw payment-book join --directory DIR --book ID --slot N [--wallet-directory PATH ...]`。既定の `~/.kaspa` と、追加指定した絶対パス各々の直下で `payment-v1-NETWORK` の最新版、照合用リンク、保存形式、網と予約を検査。再開時に同じパス集合を使う。旧版は元のWalletで選択履歴を同期してから加入。旧署名中タグはgenesisを固定しても署名中のまま。現行形式の予約消失時は `paymentReservationUnavailable`、再開条件 `restoreOriginalInputReservation` を確認。回帰 `payment_join_checks_current_wallet_wire_and_never_reconstructs_lost_holds`。未指定の独自保存先、未加入ホーム、予約領域全体の巻戻しは検出範囲外。
- ブラウザは同一origin、同一網のIndexedDB `wallet-payments-v1/payments` で、従来の原本と `seal-v1/NETWORK` のSHA256を同じ更新取引に保存する。通番2^53超、別網、原本消失、前版差戻し、短い照合値を `browser_payment_seal_binds_the_entire_revision_and_never_recreates_a_lost_primary` で照合。旧形式は読取可能。照合値だけの消失は旧形式と区別できない。旧クライアントの並行書込で不一致なら保留。別origin・全消去・全体差戻しには共通排他なし。
- Node.js版は再起動後に最新原本と照合用リンクのdev・inodeをBigIntで比較する。照合用リンクだけが欠ける場合、同じ改訂番号と原本を再確認してリンクを補う。別実体への差替、原本のみの喪失、再読中の世代変更をNode.js実機で要確認。ブラウザ・Node.jsの実環境とUnix共有予約を同等と扱わない。

### 採掘と役務　RFC-0004〜0011、0015、0018、0019　A・B全行、C01〜C07・D09〜D11

Studio `NetworkView` から `LedgerSession` と `RemoteMinerPanel` を共有し、同じ網とRPCの同期保留を監視する。異なるMainnet宛先には各自の認可・同期条件が残る。設定変更、接続世代変更、非表示、同期検査の開始と終了後に旧監視・報酬・役務・見積りの成功とエラーを破棄する。保存済みの同じworkerでは公開照会条件を維持し、設定・開始・停止を自動再送しない。ランタイム `api/network.rs` は処理前後の設定を比較する。

同じ受領者・Claim・後続offerを指定し、同じURLへ再接続、同期保留、公開世代更新、再編の前後に再読する。Final、自然受賞、拘束、成熟、UTXO決済、再投資、後続Jobの選択受理を個別に確認。元の期限を引き継ぐ。回帰は `ledger-session.test.ts`、`miner-observation.test.ts`、`ledger-browser.tsx` と `worker-browser.tsx` の `workerReconnect`。詳細は[Studio手順](../../../MISAKA-Studio/docs/ledger-observations.md)。

## 未接続と検証境界

1. 同じ受理群で正確な取消行が残らない場合、makerの途中約定や他者の入出金で複数の適用順があり得る場合は未確定。本体側の受理元・位置、署名hash、操作順、注文・口座の途中増減と前後rootに結び付いた状態が必要。履歴欠落は復元担当の同一契約の読取先で再開する。
2. [Falconの通常支出、凍結と旧POSITION受領](t13-client-pqcli.md)を継承。独立復旧、旧EOA・token・UTXO等の一般移行に必要な決議・原期限・移行権利・受領額の合意状態、公開発効は未提供。新しい署名権や権利を作成しない。外部履行は提供者の認証済み応答、元の要求と保護済み履歴による `reconcile_delivery` が必要。保存済み受領IDだけでは現在の履行を確定しない。
3. 両専用ブランチの差分、呼出元、保存形式、再読経路を静的照合。`git diff --check`、変更Rustの `rustfmt --emit stdout` による構文読取のみ。依存とCargo.lockは手編集。ビルド・型検査・回帰実行・署名・支出・実DB・公開・配備・pushなし。Devnet会期なし。[全46件](../devnet/verification-46.md) のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同じ候補で会期前に台帳を作成する。全6モデル、世代交代、無人継続、公開再現、独立監査、全体完成は未判定。

## GPT API利用記録

GPT-6.3 Astra high。合成例のみ、プレビューと送信のSHA256一致、全4件完答。各worktreeのGit管理領域 `clients52/担当` に保存。回答コードの自動実行なし。独立監査には算入しない。

|担当・工程|SHA256|入力／出力（内数の推論）|採否|
|---|---|---|---|
|main review|`b9aa84b72ded91d43f3ac1637fd1415f69a6b7efdf60978171663018dba03dca`|164／3985（279）|拘束と支払・価格改善・未約定返金の保存則を採用|
|wallet review|`6d06f491849f50b7360beeaa27f72de0df49cdf22a9510b5dafedfffc4d6fc39`|126／4084（194）|保存中断保護、原リンク全件確認を採用。再送権の再発行なし|
|position tests|`5ec7171d003c73face7b5dcd6ce4e91dabc643ca1809cb8d6f7b31c8d7557205`|116／3950（1577）|同一IDで署名原本が異なる場合、欠落と競合を採用|
|studio review|`641844f2127cd1f6ec4cc76db50ffada4bba05d4e372ed44fa5013bf1f260c3d`|147／4468（791）|非表示・再接続・旧見積りの遅延エラーを採用。別試験環境は不採用|

今回のみ入力553、出力16,487（推論2,841を含む）、計17,040、推定0.663904米ドル。以前の会話を加算していない。

[clients53の追補](t13-client-recovery.md)で、途中約定のうち双方の注文索引と優先順を照合できる新規買い、受理子の交代、支払試行、共同出力と後続Originalの扱いを更新した。
