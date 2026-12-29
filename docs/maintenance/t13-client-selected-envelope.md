# T13 クライアントの選択履歴と受付時契約　clients75

2026-12-28。Codex③の専用ブランチ `codex/t13-complete-clients` で、[clients74](t13-client-intent-escrow.md) の LLMarket 4a8c25706d、Studio 6f77a61 から継続。統合版 a87eaaa3f9 と 552a7fd まで取り込み、④の上場処理 e54313cd82 を参照した。今回の実装末尾は LLMarket **667732ccba**、Studio **724d99c**。以下は通常入口の実装と回帰定義の静的照合。合意の決定、署名の許可、公開発効、実測合格を含まない。

## 操作別の更新

| 正本・対象 | 操作と実装箇所 | 照合と復元 |
|---|---|---|
| RFC-0015・0016・0019　売却代金 | LLMarket 41a58a45f2、Studio 414eb7a。注文決済と原本の再読 → [売却明細](../../rpc/core/src/market_action/client/refund_progress/proceeds_review.rs)・trades.rs → [支払比較](../../rpc/core/src/market_order/credits.rs) → Studio order-payment.ts | 同一割当ブロックの複数の相手について、約定位置・イベント・通番ごとに未取得と確認済みを分ける。同一順位のプール約定は異なる tradeIndex が必要。競合は読取りを中止。表示上限は完全な明細単位。欠落中は従来の比較点を保持し、再取得後に同じ出力を照合。支払済みと外部出金を分ける。 |
| RFC-0014・0016 §11.7・0018・0019　市場容量 | LLMarket 775e31c933、Studio 73301b1。palw market-capacity-contract → [CapacityContract](../../rpc/core/src/market_capacity/client.rs) → read_capacity → palw market-capacity、SDK、Wallet、WASM getMoe3MarketCapacity、Studio Check capacity | TIP、TIP/CLAIM、TIP/CLAIM/round/ROUND を保持。署名権限を持たないローカル設定の listingJson を網・Genesis・TX・book ID・適用DAA・MAINNET_V4と照合。v1受信値の厳密な検査後、観測済みの同一世代だけに selectedEnvelope を付記。旧pinでは付けない。個別上場の適用版は確定しない。 |
| RFC-0006・0016 §11.7〜11.8・0019　開設と注文 | LLMarket e0e184d437・667732ccba、Studio b1a877f・724d99c。[共通の上場読取り](../../rpc/core/src/market_position/publication/book/opening.rs) → 外部wRPC・Wallet・WASM・[SDK](../../misaka/palw/sdk/src/moe3_position/holdings.rs) → palw position-holdings → Studio POSITION。注文は [palw_position.rs](../../misaka/apps/cli/src/palw_position.rs) | 17項目の板は従来通り。selectedListingOrigin に上場ブロックと開設時計、選択親、root、epoch、generation、ヘッダーのDAAを結合。履歴不足と未対応では開設DAA不明。切断、時間切れ、ハッシュ不一致、旧枝は読取りを中止。ローカルの発効情報がある場合だけ開設DAAと H を比較。親の上場と異なる場合はプレビューを失効させる。 |
| RFC-0004・0005・0007・0019 §11　モデル参照 | LLMarket 1fbfb76168、Studio 87922df。mining review-paid-model、[registered_execution](../../misaka/palw/sdk/src/registered_execution/genesis.rs)、mine-paid-series --inspect-rewards → execution_contract.rs → ExecutionContractDetails | FastJob の GenesisWorkV1 のID・モデル・資材・descriptor・tokenizerを元登録と照合。verified_model_work が現時点で適格とした場合だけモデル世代と版を表示。登録参照を承認票として表示しない。別のYESへの差替え不可。既存のMAD2必須の個別登録は従来の条件を維持。 |
| RFC-0004・0008〜0011・0015・0019　後続Jobと役務 | Studio 4624c40。mine-paid-series --inspect-rewards → paid_review/history.rs・claim_duties.rs → RemoteMinerPanel、PaidProgress | 元の系列指定と先行Job、同じJob・Claim・Final・DAAを照合。系列指定だけで後続Jobの受理を計上しない。旧v3 TRACE は選択済み証明書と元の排他的期限、決済記録が整合する場合に限り時計を表示。再編で証明書が消えた場合は原期限へ戻る。資料保管・削除・Court解決・支払を個別に扱う。 |
| RFC-0004・0015・0016・0019　後続Jobの報酬予約 | LLMarket 1fbfb76168、Studio 87922df。palw review-job-status および役務の直接支払から [accepted_in_carriage](../../misaka/palw/sdk/src/resident_job.rs) → paid_review/payments.rs → PaidProgress | 元のlease、選択履歴の目標値と予算、保全されたモデル契約で verify_retained_fast_job_economics を実行。対象外・目標履歴なしは詳細不明。Studioはモデル・profile・予約額と、基本報酬×Job最大CCU÷基準CCUの切捨てを192ビット積で照合。現在の目標で再計算しない。受賞判定と支出許可を付与しない。 |

### 上場の版と抽選

[取引版の実装](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)に従い、旧版と T13-MARKET-1 の署名対象期間を区別する。表示用の回は0〜39から1〜40へ変換し、注文・取消・差替えの引数には元の期間を渡す。CLIは資金準備前後に選択点・候補点の発効、待機状態、板、署名期間を再読。既存の親、資産、nonce、原期限の検査を維持する。

Studio は明示版と H を含む開設条件、親と選択状態の開設ID・時計を要求する。旧板の価格を新版へ転用しない。新版の価格帯、5秒の表示時点、清算参照、非表示と出来高ゼロを照合する。抽選は750秒から15秒刻みで、保留時は元の締切で停止し、継続時は次の境界まで、時間切れ時は元の締切を保持する。885秒の最終境界と、10時間後の連続板では異なる期間を使う。連続板で差替えの引数は生成しない。抽選原本や参加者数の判定は④の供給側が担当する。

## 実行担当の確認手順と回帰定義

1. **D01〜D04・D10〜D11**　同一モデル・所有者で、旧市場、新規H直前・H一致、先端据置きの再公開、ヘッダー欠落、同一番号への再編を比較する。予約と保有を別々に読み、締切と5秒集計、非表示、ゼロ約定、40回目終了、連続注文の残量と取消を比較。RPCの `listing_origin_uses_its_own_inclusive_boundary_and_preserves_unknowns`、`draw_reopens_only_during_its_original_interval_and_a_timeout_keeps_the_cutoff`、CLIの `signing_preserves_legacy_periods_and_requires_the_selected_and_candidate_v7_cut`、Studio の observation/tests.rs、position-observation.test.ts のT13三件と旧版、order-settlement.test.ts を使う。
2. **C03〜C07・D02〜D04**　同一割当の中央の相手だけ履歴不足、復旧、重複、表示上限、選択枝の撤回を順に照合。RPCの `missing_middle_taker_keeps_verified_siblings_but_conflicts_abort_the_read`、`pooled_sales_need_a_common_taker_rank_and_distinct_fill_positions`、`report_bound_keeps_whole_verified_events_and_marks_the_gap`、`partial_seller_events_preserve_the_previous_comparison_and_match_again_after_recovery` とStudioの支払比較を併用する。
3. **D04・D10〜D11**　同じ容量設定と候補回で、14上限・親子の予算・許可位置・期限一致と期限超過、同じtipで異なるepochとgeneration、旧3形式を比較。RPCの `capacity_envelope_requires_the_pinned_book_and_an_unchanged_publication`、Studioの `capacity_envelope_binds_generation_root_and_activation_without_claiming_an_opening`、market-capacity.test.ts を使う。回の指定を省略して再試行しない。
4. **C01〜C07・D10〜D11**　全モデルで同じ系列を再接続し、元登録、選出、Job、Claim、役務期限、Final、自然受賞、拘束・成熟、UTXO、再投資、後続Job受理を個別に確認。SDKの `genesis_work_requires_the_original_reference_and_cannot_double_as_a_vote`、`retained_job_caps_match_the_exact_model_and_reservation_even_above_u64`、Studioの `genesis_work_is_never_a_vote_and_reorg_clears_eligibility_without_changing_the_signed_rule`、`successor_review_binds_award_parent_static_job_slot_and_selected_final`、`retained_job_selector_and_final_cannot_follow_the_wrong_claim`、`trace_clock_uses_the_selected_certificate_or_original_deadline_after_reorg`、gc2-reward.test.ts、workerReconnect を使う。
5. **D07・D09**　[原本と予約](t13-client-intent-escrow.md)のFalcon・P2検査を継続。モデル表示は承認、期限、撤回、再取得を同じ選択点の残高と照合する。本差分で新しい署名権限、復旧権限、画像の承認を追加していない。

### 判定と依存

- rustfmt 標準出力で両リポジトリの変更Rustを構文確認。Studio の開始版4a7c01ef3b以降のTS・TSX 45件で構文エラー0件。git diff --check と、統合版 b79cebac06・2d146aa への git merge-tree で競合なし。統合版に含まれる③の実装はこの照合時点で 1fbfb76168・87922df まで。
- 型検査、ビルド、回帰実行、独立監査、DB、ノード、署名、支出、公開操作、配備、push は実施していない。隔離会期なし。[全46項目](../devnet/verification-46.md)の A01〜A13、B01〜B15、C01〜C07、D01〜D11 は今回未実測。検証担当が固定版と対象profileを揃え、会期単位の台帳を準備して再開する。無人運転、全体完成、公開再現は未判定。
- 2026-12-29訂正。次項の新規規則更新決議は初期Mainnetの対象外。[RFC-0007の適用範囲](../rfc/0007-bft-model-admission.md)と[clients76](t13-client-authority-and-receipts.md)を優先する。既存契約と現在の規則の照合を維持する。
- [操作別12件](t13-client-execution-contracts.md) の規則更新は未完。モデル世代と数値規則の世代を分離する。認証済みの規則世代、元登録と更新決議、発効・失効点、競合と選択理由を供給する本体の契約が必要。受領後に registered_execution と execution_contract.rs の発効前後・撤回・既存義務の照合へ接続する。ローカル実行の適合は RuntimeConformanceUnknown を維持。
- 統合89（ff8cc2f1e1）の分担に合わせ、同一受理の途中の注文別差分は①の原本、提供者による現在履行の再照会と保護された台帳、Falcon独立復旧の網別権限と後継支払は②の照会部を待ち、③のCLI・Wallet・WASM・Studioで接続先変更・同一tip再公開・証跡撤回を確認する。全モデルでの無人役務循環も引き続き結合確認が必要。旧TRACE時計から未発効のCourtや資料解放を推定しない。v7供給、公開承認と稼働の判定は別担当。

## Agent Graph

GPT-6.3 Astra、high。合成入力を担当ごとに確認し、プレビューと送信時のSHA-256が一致。全件 completed。出力に推論を含む。回答は自動実行せず、独立監査に算入していない。

| 担当・工程 | 入力SHA-256 | 入力 | 出力（内推論） | 概算USD | 採用した内容 |
|---|---|---:|---:|---:|---|
| 主担当 review | fdea90c03b5ca3fb6a68722b195f52bf7bed6596cab0535394210b729c3f0f40 | 146 | 7,215（1,786） | 0.289768 | v1応答の先行検査、発効境界と公開世代の再照合、個別上場の区別 |
| position tests | 1cde0485d585d503b3b5a9f2383f0c375ae2e40e52c67a07ebeea291b422b6cb | 127 | 8,095（3,369） | 0.324816 | 部分欠落、世代違い、相手・支払の矛盾 |
| studio review | da6c202b02c6189a85c8c72acfb8cb12ad30a93f026c0c23e4880416e2b1fa7b | 155 | 2,327（156） | 0.094320 | 証明書撤回、時計の加算上限、原期限とFinalの照合 |

合計は入力428、出力17,637（内推論5,311）、総計18,065、概算USD 0.708904。各専用worktreeのGit管理領域の clients75/main・position・studio に担当記録を保存。共通台帳で各1回計上。
