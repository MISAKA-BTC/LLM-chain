# T13 受領の再照会、混在注文と後続Job　clients77

2026-12-29　Codex③。新規Genesis、専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)・[操作別の受入表](t13-client-execution-contracts.md)・[前回の接続範囲](t13-client-authority-and-receipts.md)・[Studio操作](../../../MISAKA-Studio/docs/ledger-observations.md)。本記録は追加実装と未実行の回帰を示す。

|対象|開始版|ローカル適用順|
|---|---|---|
|LLMarket|a73e260d2b|83fcffa82d、33dd18b3ec、632d9f41b3、68a25d39a3、bae54a6271|
|MISAKA-Studio|c46ba11|ebc9c95、8fee2dc、手順8b0394a|

## RFC-0019・0001　同じ署名原本を再読する

1. [外部wRPC](../../rpc/core/src/error.rs) の getMempoolEntry は既存のエラー包み misakaRpcErrorV1 に TransactionNotFound と正規の transactionId を収める。BorshとJSONの受信側は同じ復号を使う。旧サーバーの文字列は不明。旧クライアントが新しい不在応答を読めないときも不明。表示文から理由を復元しない。gRPCのエラー形式は変更していない。
2. [共通読取](../../rpc/core/src/mempool_observation.rs) の by_id は指定したIDだけ、signed は署名・massを含む保存バイトまで照合。ID違い、孤立扱い違い、付加情報のID・hash違いは拒否。Rustの RpcApi::get_mempool_entries_by_addresses を経由するCLI・Wallet・WASMの入力照会では、要求先ごとに空の行も必要。複数アドレスにまたがる取引と釣銭は同一の署名・手数料・所属で照合し、出力に対応する受取行を確認する。取引全体が省かれた応答や送信元の所有権をこの照会だけで判定することはできない。
3. [POSITION・通常送金・役務・Falconの搬送受領](../../misaka/apps/cli/src/palw_position/journal/observation.rs) は保存原本と受理元、選択履歴、元入力を再読。旧 mempool を残し、mempoolLookup を併記。Studioの position-observation.ts と wallet-observation.ts は次表で再表示。過去の原本がないときはこの表から送信の有無を推定しない。現在の入力・プールの照会を同一の接続と公開状態で照合し、検証した履歴の走査中に先端が進んだだけで受理を撤回しない。
4. [通常送金](../../misaka/apps/cli/src/wallet/send_quote.rs) と [初回送信](../../misaka/apps/cli/src/paid_submission/manual_job/dispatch.rs) は見積り、鍵読込後、宛先確認後、保存済み未送信分の原資と送信先再確認後に、同じ接続・選択先端・仮想DAA・import epoch・virtual generationを照合する。旧ノードでは提供された時計・epochのみ照合可能。世代は一回の再確認用。見積りv1、署名、送信権の保存形式は維持。送信権消費後は応答を失っても照会のみ。再起動時は保存原本から新しい一連の照合を始める。

|mempoolLookup|旧表示|照会結果|
|---|---|---|
|present|same-signed-packet|同じ署名原本をこのノードで観測|
|notFound|unconfirmed|同じIDの不在応答|
|unsupported|unconfirmed|未対応|
|unobserved|unconfirmed|旧式の応答で不明|
|項目なし|従来値|旧CLIの情報だけで表示|

照会結果は選択受理、受理撤回、支出可能、再送許可を決めない。同じURLへの再接続、タイムアウト、同期保留と応答の矛盾では保存点を進めず、原本と予約を保持する。

回帰は lookup_miss_roundtrips_only_as_a_canonical_transaction_reference、transaction_miss_retains_the_exact_id_in_the_wrpc_server_error、only_the_named_transaction_miss_can_report_absence、owner_rows_must_cover_every_distinct_address_even_when_empty、shared_pool_change_must_reuse_the_same_signed_packet、signed_pool_read_checks_an_unchanged_id_against_the_saved_bytes、same_tip_and_clock_still_require_both_publication_counters、completed_exact_send_restores_same_bytes_and_rejects_changed_quote、pool_miss_and_unavailable_reads_remain_distinct_without_claiming_a_send。Studioは position-observation.test.ts と wallet-observation.test.ts で各理由、旧版、受理との独立性、矛盾を照合する。

## RFC-0016・0019　混在注文

CLIの position-receipt、Wallet・WASMの rememberMoe3ActionReceipt → 再起動 → observeMoe3ActionReceipt、外部 getMoe3ActionReceipt は [ActionCheckpoint](../../rpc/core/src/market_action/client/steps.rs) のv7保存点とv6照会を使う。元取引、受理元、位置、順位、取消優先、適用の有無を照合する。同じ受理内の取消前の注文と差替え後の取消は該当署名者の前後の位置に必要。別署名者の約定に同じ位置を割り当てない。子変更時は受理元も再確認。v1原本に外部応答から処理順を追加しない。補足だけが欠けた場合は独立に検証した受領を保ち明細を不明へ戻す。残る金額・処理順・明細が矛盾すれば拒否する。暫定約定と出金・決済を区別する。

回帰は steps_legacy_action_checks_but_never_imports_remote_writers、steps_missing_siblings_clear_only_the_supplement_and_cannot_mask_changes、fill_steps_do_not_reuse_a_signer_slot_for_a_different_taker、replacement_steps_join_both_neighbors_by_exact_applied_slot。

## RFC-0004・0008・0011・0015・0019　外部採掘と報酬

- [Claim照会](../../misaka/apps/cli/src/palw_claim.rs) と [採掘状況](../../misaka/apps/cli/src/operator/snapshot.rs) はClaim IDを再照合。送信済みで現在のClaimがないときは搬送IDを照会し、同じ接続でClaimを読み直す。受理があれば優先し、搬送不明は mempool_unobserved。ローカルの退役・脱落記録、猶予経過、現在の不在だけでFinalや失敗に数えない。送信済みの件数を保つ。[有償グループ](../../misaka/apps/cli/src/paid_submission.rs) と [通常の資料搬送](../../misaka/apps/cli/src/palw_fp/object_journal.rs) も同一署名を照合し、既存の再開条件を維持する。
- [支払照会](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs) → Studio paid_review/payments.rs → paid-handoff.ts → PaidProgress。元Claimと指定offerを再読し、共有支払は出力単位で一度だけ手数料をu128合計。未使用ID、未確認の指定先を照合。後続Jobをローカルの系列に結び付けるには同じ公開状態、支払、モデル、原予約、選択済み役務、EXECの位置とworkが必要。別親の進捗は親別に表示する。旧IDだけ、別モデル、再編後の割当欠落では結び付けない。
- 回帰は unobserved_pool_cannot_drop_a_claim_or_override_its_later_acceptance、local_rail_and_pool_absence_never_prove_final_or_failure、pending_carrier_suppresses_only_an_identical_member_and_never_proves_selection、same_object_txid_is_insufficient_if_signed_mempool_bytes_differ、unresolved_nomination_and_live_sources_belong_to_one_payment_publication、one_payment_links_two_awards_but_only_the_nominated_successor、successor_review_binds_award_parent_static_job_slot_and_selected_final。Studioは paid-handoff.test.ts と workerReconnect で並列Job、共有支払、古い接続の応答、別親、役務撤回を照合。

## 引継ぎと未確認

[②の照会部](t13-codex2-client-evidence-goal.md) は未着。独立復旧の後継支出と保護された外部履行は、元契約・本人・選択親・root・DAA・両世代の照合結果を受領後に各クライアントへ接続する。通常Falconの搬送受領から独立復旧の権限を推定しない。別ホーム間の共有排他と実提供者の再照合も未判定。

変更RustはLLMarket 21件、Studio 3件を構文確認。Studioは4a7c01ef3b以降のTS・TSX 45件に構文エラーなし。git diff --check と仮マージでLLMarket 8a188504bc、Studio 5c027d9とのテキスト競合なし。型検査・ビルド・試験実行・ノード操作・実DB・署名・支出・公開・配備・pushは行っていない。独立監査・発効条件は変更なし。

隔離会期は開始していない。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全件未実測。検証担当が固定版ごとに会期台帳を用意し、C01〜C07で6モデルの役務と原本、D01〜D04で混在注文と資産、D07・D09〜D11で切断、再起動、再編、両IBD、並行負荷を照合。6交代と第7世代、BFT全席停止も含む。初回4台Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job受理、全体完成、公開再現は各々未判定。

## Agent Graph

各担当が合成入力のプレビューと送信時のSHA256を照合。review完了。推論は出力の内数。採否は手元で判断した。

|担当|SHA256|入力|出力|推論|採用点|
|---|---|---:|---:|---:|---|
|主担当|47295cff4a71116cb591582a4e1a643b40f6c99349d9fd0967d3a61a7d560b9e|162|4373|714|履歴走査と可変状態の再確認を分離し、同じ先端の世代交代と接続変更を照合|
|市場|4e3d23085e11285df53d80ed2a9f76b69fb05e1c3341c0784abe1db942ee6ae4|152|2281|378|明細欠落と残る項目の矛盾を組み合わせた回帰|
|Studio|3cebd97366884ec9b3f943f2a9759e6ce24911556b265a2fd923447355b5c7aa|124|2749|318|複合ID、世代、資料欠落時に後続を結び付けない条件|

合計入力438、出力9,403、推論1,410、総計9,841。推定USD 0.379624。各1回を共通台帳に計上。
