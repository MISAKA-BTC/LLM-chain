# T13 クライアント再開の実装記録　clients53

2026-12-28　Codex③。[Goal](t13-client-integration-goal.md)、[全20 RFC・ADRと受入表](t13-client-completion.md)、[前回の記録](t13-client-continuation.md)の追補。両リポジトリの専用ローカルブランチは `codex/t13-complete-clients`。受理時契約、合意、予約権限、公開設定は維持。

|対象|統合版と今回の開始点|実装順|
|---|---|---|
|LLMarket|`79663c7f69693ff20e50f08080cf0cbb59b5d91b` から `a7566322f67f8fbf62e0c050605ce233a9fd1850` までを継承|`fc02491731c91a67014b358a2ac2893e0cd33bd1`、`52c751303765904b35bdb0276731a03e7bf1d2dc`、`cedf798d2d3bc4417f8f39f1c3831590a357a1ac`|
|MISAKA-Studio|`4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5` から `fb3aa129e0efbaa1c9c68c0b6ef453009ff11650` までを継承|`432b0b7976b55689a5954da577c88b936ff6a35d`、`004dae7b65539aa225e945a85d308da6bc6cd5c3`。手順込み `3ad92fc769ba765f7cc1af33fccf35f5b49ead56`|

## 市場の途中約定　RFC-0015・0016・0019　C04・C06・C07・D01〜D04・D11

外部RPCの `rpc/service/src/resident_observation/action.rs` とCLIの `palw_position/journal/observation/movement.rs` から、SDKと共通の `AssetRows::read_with_writers`、[ForeignWriters](../../rpc/core/src/market_action/effect/assets/cross.rs) を使用。同一モデルの他者の売り注文は自分の通番に含めない。前後rootの注文行、受理block、署名条件、双方の取引索引、maker・taker、取引順とindex、価格、lot数、代金、口座・許可額を照合する。候補64件、1注文64リンク、抽出合計128リンクの範囲で処理する。切詰め、重複、未知の書込み、観測口座自身の売りとの混同では個別効果を不明とする。

検証担当は `palw position-receipt --operation ID` から同一原本の保存点を取得。外部RPC `getMoe3ActionReceipt`、wRPC `read_market_action`、SDK `ActionCheckpoint`、Wallet・WASM `observeMoe3ActionReceipt`、Studio `position-observation.ts` で既存v1の移転明細と不明を比較する。

- 5 lotの買い、1 lotあたり3 atoms、上限tick 100。発注時に97で1 lot、その後100で1 lot約定。支払19,700 sompi、価格改善300。移転前に確実に増えるのは発注時の3 atoms。開始6から9を移転し、最終3。開始5なら最終2だけでは9の移転を帰属できない。
- 後者で売りの取引順5、同じ板の自分の次の指値の優先順6、その後の通番で移転した場合は9を帰属可能。優先順が同じ、逆転、後退の各場合は不明。回帰は `resting_buy_credits_only_taker_lots_before_a_mixed_transfer`、`mixed_maker_credit_needs_complete_mirrors_and_no_unexplained_writer`、`later_limit_priority_can_establish_a_maker_fill_before_a_transfer`。
- 受理Aが残り、次の子Bだけが交代したら、[再読処理](../../rpc/core/src/market_action/client.rs)で原本位置、署名、親、受理集合、前後commitment、口座と明細を比較。同一公開世代・import epochを再検査する。保存点を保ち `previousCommittingChild` と新 `committedBy` を返す。旧保存点で不明の明細は元操作から再照会する。A自体が撤回されたら `previousAcceptanceRemoved` で金額を消し、再送を許可しない。
- CLIとSDKの撤回経路は最大256ページ、262,144 ID。重複、再分岐、先端超過、ページ境界のsecurity parent不一致を検出する。各ページ内部の全ヘッダを独立に検査する方式ではない。回帰は `a_new_committing_child_preserves_the_exact_acceptance_and_original_pin`、`same_selected_action_still_rejects_a_new_generation_epoch_or_effect`、`withdrawal_needs_complete_pages_without_a_second_fork_or_duplicate`、`stable_action_tip_still_needs_the_same_live_virtual_generation`。

## 支払　RFC-0001・0012・0015・0019　C03〜C06・D03・D07・D11

Wallet `try_submit_guarded` と署名済み原本の再開 `resumeSignedPayment` で選択履歴とアンカーを照合する。GC2拡張、親、撤回ページ、網、genesis、params、schedule、import epoch、原本とUnixの予約を検査。[Dispatch](../../wallet/core/src/utxo/payments/dispatch.rs) は送信準備を永続化した試行に限り、cursor、改訂番号とBorsh行のハッシュを保持する。RPC直前に再検査し、送信前に限り当該試行を戻せる。RPC開始後は同じ試行の受領か明示的な該当取引の拒否のみを反映。受領と選択受理は別に確認する。

検証担当は送信直前・応答消失・別操作の保存・再起動・同じ先端での再取込を挟む。古い拒否、同一ID別原本、履歴欠落では予約を維持し、自動再送せず元の状態を再照合する。Native・Node.jsの改訂、ブラウザIndexedDBの照合値と旧P2・別ホーム加入の条件は前回記録に従う。回帰は `dispatch_callback_cannot_undo_a_new_revision_or_same_id_different_original` と `payment_history_rejects_a_gc2_gap_even_with_matching_acceptance_ids`。

## 役務報酬　RFC-0004〜0011・0015・0016・0018・0019　A・B全行、C01〜C07・D09〜D11

- CLI `--inspect-rewards` とSDKで、未使用の役務出力の成熟境界が不明なら `payment-maturity-unknown` と `verify-original-maturity-contract`。回帰は `live_service_output_without_a_maturity_floor_carries_the_common_resume_condition`。Walletで選択可能とはみなさない。
- Studio `reviewed_rewards` → `paid_review/payments.rs` → `paid-handoff.ts` → `PaidProgress`・`RemoteMinerPanel`。受賞時点と後続の役務観測時点を分ける。明細がある場合、選択block、DAA、import epoch、virtual generation、nativePostStateRootを要求。Claim・work・受賞block・原資outpointを突き合わせ、9,007,199,254,741,000 sompiの出力に対する各配分9,007,199,254,740,993と7、手数料2、釣銭9,007,199,254,740,998を整数で照合する。支払全体の手数料・釣銭は各1回だけ表示する。
- `--service-successor CLAIM=OFFER` で指定したClaimだけに再投資と後続Job受理を結ぶ。同じ系列の別ClaimのOriginalは一意なoffer、static Job ID、元block、原期限DAAとmsで照合。Job payloadとstatic Job、報酬予約とEXEC予約を区別。旧応答で完全な受理IDしかなければ金額・Originalは不明。再接続・再編後に古い金額とリンクを消す。
- Studio回帰は `one_payment_links_two_awards_but_only_the_nominated_successor`、`service_handoff_requires_matching_claim_payment_and_selected_job`、`ui/test/paid-handoff.test.ts` 3件、`workerReconnect`。同じ先端での世代変更、明細と全体から同時に世代が欠ける場合、再編、遅延応答を含む。

## 残件・検証範囲

1. 以前から板にある自分の買いへの途中約定、複数の適用順で結果が変わる取引、他者の入出金などで一意な帰属ができない場合は不明。元の受理位置・署名・順序・中間増減を同じrootで照会できる状態が必要。履歴欠落は復元担当の供給後に再読する。
2. [Falcon](t13-client-pqcli.md)の通常支出、凍結、旧POSITION引換を継承。独立復旧と旧EOA・token・UTXOの一般移行には決議・権利・原期限・受領額等の本体状態と発効境界が必要。外部履行は認証済み提供者と保護済みの履歴を用いたSDK `reconcile_delivery` が必要。未接続先を完了にしない。
3. 差分・呼出元・保存と再読の静的照合、`git diff --check` とRust構文読取のみ。ビルド・型検査・回帰実行・実DB・署名・支出・公開・配備・pushなし。Devnet会期なし。[全46件](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11は全行未実測。検証担当が同一候補で開始前に台帳化する。初回Final、自然受賞、拘束、成熟、UTXO決済、再投資、無人後続Job、全6モデル・世代交代、全体完成と公開再現を分けて判定する。RFC-0020の公開条件は維持。

## GPT API利用記録

GPT-6.3 Astra high。合成例のみ。プレビューと送信時のSHA256一致、4件完答。各worktreeのGit管理領域 `clients53/担当` に記録。回答の自動実行は行わず、独立監査に算入しない。

|担当・工程|SHA256|入力／出力（推論は内数）|採否|
|---|---|---|---|
|main review|`fddd07e868f0ead2798cffc95959904a9338f0605301f46d866525e0809afa9b`|177／7227（1456）|途中約定の時間順、重複と対向行欠落の検査を採用。早期加算を禁止|
|position tests|`709ee4639ec3e49f81f9d7e6814e76a12755bdf077b09f58e56da814b7d64a28`|114／4781（1917）|原本保持、同じ先端の世代、撤回を採用。rootと口座のない旧保存点の移行は不採用|
|wallet review|`1235ff26c4b338b7674d43bd0e8ccf95be98243024e95dac11737c3f14d254ee`|157／3159（150）|原本・cursor・改訂と送信境界を採用。再送権や通信形式の追加なし|
|studio tests|`5d6e99f0461cfe7627688c180dfae3f92f0a83cfef83149833ef6c87243b4a8e`|134／7785（1779）|共同出力の誤帰属と撤回を採用。JSによる独自会計は不採用|

今回のみ入力582、出力22,952（推論5,302を含む）、計23,534、推定0.922736米ドル。

[clients54の追補](t13-client-publication.md)で撤回ページ内部の照合、再選択、選択世代、売り拘束、予約復旧、保護履歴と表示の再開条件を更新した。
