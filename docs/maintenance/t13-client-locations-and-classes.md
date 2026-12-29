# T13　受理位置の復元、混在取引とモデル候補　clients79

2026-12-29　Codex③。[Goal](t13-client-integration-goal.md)・[操作別の受入表](t13-client-execution-contracts.md)・[前回の送信記録](t13-client-dispatch-and-payment-path.md)・[Studioの操作](../../../MISAKA-Studio/docs/ledger-observations.md)。専用ブランチ `codex/t13-complete-clients`。各網の元契約・発効境界を維持する。

|対象|開始版|ローカル適用順|
|---|---|---|
|LLMarket|838d34f00a|eb92956414 市場 → 67a3730ff0 Wallet・WASM → 2bb0946ff7 有償CLI → 4b6e4fdb71 SDK・モデルCLI|
|MISAKA-Studio|b37ee1c|f2b3835 候補と承認表示 → 32cb7c1 操作手順|

## RFC-0016・0019　共有口座と混在取引

CLI position-receipt、Studioの操作照会、Wallet・WASMのobserveMoe3ActionReceipt、外部SDKと読取RPCで同じ保存原本を照合する。[AssetRows](../../rpc/core/src/market_action/effect/assets.rs) から [通番の再計算](../../rpc/core/src/market_action/effect/assets/sequence/consumed.rs) へ、別署名者の同一通番を争う買い注文と入金移転を渡す。前後のroot・注文状態・新規全額返金の宛先と金額・受理時の期限を確認。差替え自身の取消を不成立の根拠にしない。他人の通番と払戻を本人の公開明細に追加しない。[旧応答の再読](../../rpc/service/src/resident_observation/action.rs) でも共通の判定を用いる。公開JSONは維持。選択順や前後状態が欠ければ個別効果は不明。

検証担当は同じ署名者の返金候補、同一口座への先行入金、本人の支出、売り予約と取消を混在させ、再起動・再編後に元取引単位で比較する。取消後に差額ゼロでも途中の全額拘束を要する。回帰は foreign_bid_lookup_requires_a_same_payer_tie_and_an_authenticated_plan、competing_replacement_cannot_reuse_an_indexed_cancel_as_a_failed_bid、foreign_full_refund_identifies_the_earlier_credit_without_importing_its_nonce、mixed_credit_checks_the_entire_foreign_sell_reservation_before_its_release、foreign_order_expiry_uses_the_accepting_window_and_checked_order_index。

## RFC-0015・0019　Wallet・WASMの受理位置

1. [選択履歴の走査](../../wallet/core/src/utxo/payments/acceptance.rs) でV1とV2のページ、分岐点、選択親、受理IDの連鎖rootを照合する。該当IDがないページも検査する。対象送金は受理ヘッダーのDAAと元ブロックの本文・署名・mass・位置を再確認。先頭のcoinbaseを通常送金に数えない。
2. [保存点](../../wallet/core/src/utxo/payments.rs) はページ内の撤回と再受理を全件確認してから反映する。paymentStatus の selectedLocation と revokedLocation は現在と直前の撤回に対応する。sourceIndex は元本文、acceptedListIndex はRPCの当該受理一覧で、どちらもcoinbaseを含む0始まり。受理IDの連鎖rootは集合を照合する。RPC上の番号を合意上の実行順には使わない。acceptingDaa は受理ヘッダーの時計、observedDaa は観測時の仮想時計。packetSha256 は署名原本との照合に使う。応答・受理・決済は別判定。
3. [PAYLOC01](../../wallet/core/src/utxo/payments/locations.rs) は既存チェックサムの内側に位置がある場合だけ付加する。[Unixの共有予約読取](../../wallet/input-reservations/src/payment_store.rs) も件数・原本・対応ブロック・位置・末尾まで検査する。**Walletと共有予約の読取側を一緒に更新する。** 旧読取側は新しい末尾を拒否する。旧記録だけの位置はnull。従来のv1受理再検証時は両ページと元の本文が必要。履歴不足時には両位置を表示せず、元の記録と予約を保つ。最新の撤回のみを保持し、旧来の剪定点通過後の記録整理に従う。
4. 検証担当は同じ観測DAAで別枝へ移り同じ取引を別の元ブロックで再受理し、保存直後と再起動後の両位置、送信枠、予約を比較する。本文欠落、異なる署名、同じID集合から1件欠落、旧記録、末尾切断、共有予約加入も確認する。回帰は source_and_accepting_positions_move_together_across_reselection_and_restart、location_trailer_is_optional_but_never_accepted_partially_or_for_another_packet、matching_payment_id_does_not_cover_a_missing_group_member_or_wrong_clock、payment_join_checks_current_wallet_wire_and_never_reconstructs_lost_holds。

## RFC-0004・0008・0011・0019　外部採掘・役務の再開

[送信前と応答消失後](../../misaka/apps/cli/src/paid_submission.rs) に、元の保存済みグループからV1の受理IDとV2の明細を読み、共通の verify_history_page で両ページと連鎖rootを照合する。[原本ごとの照合](../../misaka/apps/cli/src/paid_submission/carrier_history.rs) は全員の受理ブロックと元ブロックが一致し、明細が指す本文に全署名原本が揃うことを要求する。別の合流ブロックにあった一式を選択分に足さない。元の審査親を共有する子の交代も、撤回を含むページを照合してから処理。セッション、tip、仮想DAA、取得可能な両世代の変更や、部分受理・異なる署名では成功を返さない。原期限と送信予算を維持する。

検証担当はOriginal・役務グループの同じ署名原本で、異なる受理元への分割、重複掲載、ページ境界での切断、同じURLへの復帰、同一tipの世代交代と応答消失を比較する。回帰は merged_copies_cannot_complete_a_split_or_different_selected_group、既存の carrier_recovery_keeps_the_matching_parent_across_pages、claim_group_acceptance_requires_one_authenticated_source_and_one_accepted_set。追加RPCの遅延と先端更新時の再開頻度は未実測。

## RFC-0007・0016・0019　候補一覧と表示承認

[外部SDK class_candidates](../../misaka/palw/sdk/src/resident_job/classes.rs) → [CLI](../../misaka/apps/cli/src/operator/market.rs) `misaka --output json model list --classes-only` → Studioの POST /api/v1/network/model-classes に空オブジェクト → Network の Read node classes。モデルごとの名前・市場を取得せず、接続、同期、網、genesis、設定、選択ヘッダー、仮想DAA、提供されたimport epochとvirtual generationでクラス表を挟む。misaka.model.classes.v1 の available=false は表の取得不能。旧CLIが新オプションを実行前に明示拒否した場合だけ従来の model list に戻り、misaka.model.list.v1 の独立したDAG観測を表示する。食い違う候補は伏せる。クラス表自体には選択hashがなく、採掘認可や表示承認をここから判定しない。

Studioはローカル資材を分けて表示し、Use ID in POSITION ではIDだけを転記しClaimを消す。公開ownerで Check holdings を実行し、確定した親の認可と選択ブロックでの画像・名称の承認期間を再確認する。旧版の認可欠落は不明。同一承認の表示内容が変わるか同じブロックのヘッダーDAAが矛盾すれば装飾を外し、照合済み口座は保つ。表示内容のローカル比較は同じ画面接続内の直近記録に限り、再起動後は再照会する。

回帰は class_candidates_distinguish_unavailable_and_reject_duplicate_or_stale_classes、short_model_read_keeps_the_network_and_both_counters_with_the_class_table、model_class_candidates_keep_samples_separate_and_drop_unapproved_names、model_presentation_compares_content_without_binding_to_a_new_tip、Studioの model-classes.test.ts、model-metadata.test.ts、modelCandidateRefresh。検証担当は選択枝変更、同じ先端の世代更新、旧CLI、応答遅延中の再接続、別モデル選択、承認期限と失効を照合する。

## 引継ぎと判定

[②の供給契約](t13-codex2-client-evidence-goal.md) の引継ぎは未着。独立Falcon復旧の後継支出、保護された外部履行の現在照合には、元契約・本人・選択親・root・DAA・世代を照合した供給元が必要。旧記録、通常送金の位置、模擬応答で代替しない。別ホーム・別端末は共通予約へ参加したUnixの既存範囲を維持する。未参加端末を横断する排他と実提供者の照合は未判定。

Rustの変更はLLMarket 20件、Studio 3件を構文確認。Studioの4a7c01ef3b以降のTS・TSX 48件は構文エラーなし。git diff --check と git merge-tree で統合版LLMarket 2ded899bf3、Studio 5c027d9とテキスト競合なし。型検査・ビルド・回帰実行は別担当。実DB、ノード、署名、支出、公開操作、配備、pushは未実施。独立監査とREVIEW_HOLDを維持。

隔離会期は開始していない。[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11は全件未実測。検証担当が同一固定版と会期台帳でC01〜C07の全6有償モデルと役務、D01〜D04の混在市場・資産、D07・D09〜D11の切断、再起動、再編、両IBD、並列Jobと負荷を確認する。A13・B08の②依存、6交代と第7世代、BFT全席停止を含む。初回4台Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人後続Job、全体完成、公開再現は個別に未判定。

## Agent Graph

各担当が合成例のプレビューと送信時のSHA256を照合。review highが各1回完了し、採否と実装を手元で判断した。推論は出力の内数。自動実行と独立監査への算入なし。

|担当|SHA256|入力|出力|推論|採用点|
|---|---|---:|---:|---:|---|
|主担当|303f90e5e6609861926ec64f2dfab3fd4a5dd406a50b31c4af686f5365c0b608|147|5049|142|撤回と再受理の同時更新、二つの時計と旧記録、両読取の一致|
|市場|4e5c647c5861155d13a7614eb095781d9378c1f62bf9d4a2052e96c2a13df276|177|1600|353|署名者別の通番、先行入金と支出、返金先・額・受理前不在|
|Studio|252aee891ce51ca78fb5ef81b8ee1fefe56964e9b7903bbd599729b5d9fdf91c|157|4089|156|候補、資材、表示承認と採掘認可の分離、旧応答と再接続|

合計入力481、出力10,738、推論651、総計11,219。推定USD 0.433368。各1回を共通台帳に計上。
