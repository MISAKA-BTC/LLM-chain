# T13　受理順、原本の再読込、役務の再開　clients57

2026-12-28　Codex③。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)、[20組の対応と46行の引継ぎ](t13-client-completion.md)、[前版](t13-client-execution.md)への追補。以下は実装と未実行の受入手順。合意、発効点、権限、署名条件は変更しない。

|対象|統合元 → 前版|今回のローカルコミット順|
|---|---|---|
|LLMarket| `79663c7f69` → `565cdc27e1c0446d7615c20166e9467f245f65cf` |採掘 `8b26b3a1a227b0a724beb7d29f26cafdbc7bea85`、Wallet `9bba3d1482e872a73c7c8e561cd654ecbf4b7b1a`、受理順 `1eafaa46830af785325570c689f8d7747178934e`、旧応答 `a4f8f5c5c9a4ddd88e0fa54b3e238e29261f5d06` |
|MISAKA-Studio| `4a7c01ef3b` → `8e7849dbafd2dbe0a13d5d47a2ff2b81931c2fd3` |照会 `46c960849eb40fd591ab4113ecb32adef1744495`、手順書 `a392fa2a0c577dd82f97328aa1735ee347253652` |

## 市場　RFC-0015・0016・0019　C01〜C07、D03・D04・D10・D11

1. [CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs) の `palw position-receipt` と[SDK](../../misaka/palw/sdk/src/moe3_position/movement.rs)は、既存の選択履歴、署名原本、受理位置、親と子が確定する前後の口座を使用する。GC2で[読取RPC](../../rpc/service/src/resident_observation/action.rs) `getPalwFenceSchedule` の `moe3-action-sources-v1` に小文字の `TIP/ACCEPTING` を渡す。選択枝・発効済み契約・保護点・公開世代・取込世代の一致が必要。応答は空グループも含むブロック一覧で、単独で入金や順序を確定できない。
2. [再照合](../../rpc/core/src/market_action/sources.rs)は各bodyを認証後、親のcoinbaseから受理取引を実際の位置に復元する。署名者を含む候補の根拠は正確な受理元と署名hash。複製された原本は全て同じバイト列を要求する。グループ一覧から提案されたDAGの境界は照合用に限る。既存の [GC2順序](../../consensus/core/src/palw_gc2/order.rs) と直接EXECの末尾を再構成し、受理ヘッダーの順序rootとの完全一致後に限り順位を使う。合意の祖先判定、EXEC生成や採掘資格へ戻す経路はない。受理ID集合だけでは順序を決めない。
3. [再計算](../../rpc/core/src/market_action/effect/assets/sequence.rs)は連続板取消を先に処理し、同じ段階の各bodyでは受理位置順に実行する。署名者別通番、約定両側、拘束・解放、残高と許可額の全てを照合。旧照会のみなら従来の親・通番等で一意に決まる範囲に限る。旧版がEXEC元を列挙できない場合は受理原本を保持し効果を不明とする。新応答の矛盾で旧経路に切り替えない。読取上限は64グループ、65,536 ID、64操作および契約上限。欠落・超過・世代変更時は元の資料を保存し、同じ原本と復元済みの履歴で再読する。
4. 所持6に別bodyから買い約定3が入り移転9に充当されるケースと順序が逆のケースを比較する。前者だけ実効9。空グループを省略、親・世代・位置・EXEC順を変更した場合は確定させない。Studio、CLIとWalletで同じ受理・撤回を確認する。既存の効果なし保存点を後発の効果だけで昇格しない。
5. 回帰は `source_discovery_requires_exact_selected_and_accepting_ids`、`source_hint_is_bound_to_both_publication_clocks_and_the_selected_order`、`regroup_preserves_parent_coinbase_empty_group_and_original_body_indices`、`reopened_body_ranks_keep_the_stable_cancellation_phase`、`reopened_credit_must_precede_debit_in_the_same_selected_acceptance`、`legacy_gc2_merge_metadata_cannot_disprove_a_missing_exec_source`。採択profileでの注文と実際のEXECを含む連続読取は統合試験待ち。

## Wallet・WASM　RFC-0001・0012・0015・0016・0019　C01〜C07、D01〜D04・D07

1. [Wallet](../../wallet/core/src/utxo/context/market/receipts.rs) と [WASM](../../wallet/core/src/wasm/utxo/context.rs) は利用者の信頼済みCLI原本を明示取込する。`UtxoContext.rememberMoe3ActionReceipt(tx, actionCheckpoint)` と `rememberMarketPayoutReceipt(request, protectedPaymentCheckpoint)` の戻り値を独立に控えた取引または要求IDと保管する。P2は既存の4読取照合を維持。相手の自己申告は取り込まない。
2. [保存](../../wallet/core/src/utxo/payments/store/checkpoint.rs)は網・種別・ID・原文に固定した `wallet-market-v1:` ハンドル。ブラウザはIndexedDB、ネイティブとNodeはウォレットの別領域。送金予約や現在残高は書き込まない。再起動後の `observeMoe3ActionReceipt` と `observeMarketPayoutReceipt` は同じIDと原文またはハンドルで照会する。別ID、破損、原本消失、世代不明を保留。ハンドルの紛失時は同じ信頼原本を再取込する。署名や自動再送を伴わない。
3. IndexedDB読込中の後発照会、同じURLへの再接続、同じ先端での世代変更を挟む。古い成功も失敗も破棄し、選択撤回を確認。独自RpcApi内部の通知されない再接続検出はprocessor世代更新に依存する。外部履行と支出可能残高は別判定。
4. 回帰は `receipt_handle_binds_exact_checkpoint_subject_network_and_kind`、`receipt_reread_needs_same_tip_epoch_and_exact_generation_even_on_withdrawal`、`protected_payment_reopens_with_the_original_funding_and_independent_request`、`market_import_survives_reopen_and_never_overwrites_or_recreates_a_missing_primary`、`adapter_receipt_clock_separates_rpcs_and_never_revives_a_superseded_read`、`wasm/tests/t12-wallet-rollback.cjs` の `checkSameTipReservation`。

## 外部採掘・役務　RFC-0004〜0011・0015・0016・0018・0019　C01〜C07、D07・D09〜D11

1. [CLI](../../misaka/apps/cli/src/paid_submission/series_award_receipts.rs) の `mine-paid-series --inspect-rewards` で認可、登録原本と予約2件に一致する[保存結果](../../misaka/apps/cli/src/paid_submission/series_award_receipts/original.rs)を照合する。出力ファイル公開前の中断では `retainedOutcome`、同じ内容を公開後は `outbox`。両者の相違、落選との矛盾、別割当の原本を拒否する。照会は原本を再作成しない。未登録、割当の撤回、受理待ち、body不足、役務待ち、失効を分離する。
2. StudioのRemote Minerで同じworkerと認可をプレビュー。任意で受取人、Claimと後続Jobの公開IDを保存し、再起動後に再照会する。旧runtimeでは自動復元しない。新runtimeの `POST /api/v1/network/remote-miner/reward-income` は `workerScope` が異なるとCLIへ転送しない。結果、コマンド、署名はブラウザのこの記録から復元しない。保存失敗時は以前のIDが残り得る。詳しくはStudioの `docs/ledger-observations.md`。
3. 同一先端の公開世代変更、再編、支払元の変化を挟む。役務配分待ちと引落待ち、支払済みと利用可能を区別する。後続先端の支払は独自の選択履歴・世代で再確認。初回Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、後続Jobの無人受理は別判定。
4. 回帰は `reward_view_recovers_only_the_same_original_without_republishing`、`a_miss_cannot_coexist_with_a_retained_or_exported_original`、`reward_payment_republication_only_joins_a_matching_generation_at_the_same_tip`、`reorg_drops_the_payment_and_distinguishes_waiting_for_debit_or_for_allocation`。Studioは `scoped_service_review_is_rejected_before_forwarding_ids_to_another_worker`、`retained_outcome_requires_the_registration_and_preserves_why_the_original_is_unverified`、`an_unobserved_service_allocation_keeps_the_selected_wait_and_resume_pair`、`miner-observation.test.ts` と `worker-browser.tsx`。

## 他担当への依存と確認範囲

- 途中で消失し両時点に注文行がなく、署名済み開始・終了操作や約定の対向明細でも一意に特定できないものは不明。取引位置・順序と前後rootに対応する途中の拘束、約定、返金の記録が本体で必要。復元担当は同じ選択履歴の受理元・位置、空グループ、直接EXEC、前後状態と同期診断を供給する。
- [Falcon](t13-client-pqcli.md) の凍結・通常交代と旧POSITIONの引換は継続。独立復旧と一般旧資産には有効な申請・取消・決議・後継・世代・期限・限定原資と権利ごとの旧額、受領額、受理・撤回の本体契約が必要。共有予約未加入の端末間排他は保証しない。外部履行は採択済み保護履歴を固定するサービスと提供者の認証済みlookupが [review_delivery](../../misaka/palw/sdk/src/external_fulfillment/native.rs) に接続するまで不明。RFC-0013の提案段階、RFC-0020の公開条件を維持。
- 両統合元から差分の空白検査と変更Rustの構文読取。型検査、ビルド、回帰実行、実DB、署名、支出、配備、公開、pushなし。Devnet会期なし。[46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一版で開始前に台帳を作り、全6モデル、6交代と第7世代、BFT全席停止、並列、復旧、経済と負荷を確認する。過去の実測と合算しない。総合完成と公開再現も別判定。

## GPT API

合成入力、GPT-6.3 Astra high。プレビューと送信SHA256は一致、全件完答。各git-dirの `clients57` 配下に採否を記録。回答コードの自動実行、独立監査への算入なし。

|担当・工程|SHA256|入力／出力（推論内数）|採否|
|---|---|---|---|
|main review|`de03564c00382a5f0db45211286de4512eca7cd1d2ae02135355b38ffeec111a`|166／3156（854）|空グループを含む全件照合を採用。work順の提案は既存GC2と異なるため不採用|
|position tests|`725ea94e24af9c4a9a3266d1e7e7517356b0e5f5d19be324e6e9248ba6f14c4f`|125／5984（2864）|原本保存と欠落の組合せを採用。自動復元なし|
|wallet review|`5799c79326b880e3e33e28a4b0cd79df2d839ba58b3758ff9cf89d9195837f91`|149／1871（330）|独立ID・原本固定と照会世代を採用。自動更新なし|
|studio review|`a14b23bffc364e40e3b733aa4c6f8dd4da5c62f1cad4e9d21f0ad6873a966f34`|126／4594（407）|workerの一致と公開IDのみの保存、古い応答の破棄を採用|

入力566、出力15,605（推論4,455を含む）、計16,171、推定0.628728米ドル。
