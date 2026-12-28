# T13　選択されたEXECの再読、混在注文と外部履行の照合

2026-12-28　Codex③ clients71。専用ブランチ `codex/t13-complete-clients`。[Goal](t13-client-integration-goal.md)・[原則](../PRINCIPLES.md)・[20組のRFCとADRの操作対応](t13-client-completion.md)・[前回の引継ぎ](t13-client-execution-contracts.md)・[操作手順](../../../MISAKA-Studio/docs/ledger-observations.md)。既存の認可、受付時の契約、原期限と後続債務を維持する。新規Genesis、過去の同一網の再読、隔離専用、公開発効を分ける。

|対象|基点 → 前回の先端|今回の適用順|統合担当の履歴で確認した版|
|---|---|---|---|
|LLMarket|79663c7f69 → dcab64a1d5|de98fe59f6、86bfad60c5、960dd7d089、884666355f、cfb0b566fd、627472dc6a|41125a0d82 までに左の6件を含む|
|MISAKA-Studio|4a7c01ef3b → 0e696e6|95b4b79、5e06ab4、fbc4d31、623ced0、手順 b18128a|af48ddd までに左の実装4件を含む|

## 操作別の対応

[クライアント](../rfc/0019-clients-rpc-and-diagnostics.md) §§1〜7・9〜11と[ADR](../adr/0019-clients-and-cause-preserving-diagnostics.md)を共通の基準とする。今回の13件のうち、次の9件はコードと回帰定義を静的に照合した。下の4件は不足がある。採択済み全要件の分母や合格件数には換算しない。

|対象と根拠|通常入口と証跡|切断・再起動・再編時の期待値|実装版と回帰名。実行は別担当|
|---|---|---|---|
|0015・0016・0019　同じ受理内の上場・取消・差替え|resident_observation/action → AssetRows::resolve_writers → book::pairs_for。選択前後の注文、取消取引、対象ID、署名者のnonceと順序|確定する二つの組だけを使う。別の移転は未確定のまま。保留と返金を各一度だけ記録。取消行が欠ければ移転額から逆算しない|de98fe59f6、replacement_uses_both_indexed_pairs_without_selecting_an_unrelated_transfer、unique_listing_leg_needs_the_exact_adjacent_cancel_marker_for_the_competing_leg|
|0016・0019　保存したPOSITION明細|CLI position-receipt、SDK・Wallet・WASMの共有ActionCheckpoint、Studio position-observation。注文行と終了取引ID・nonceを照合|順序行があれば適用済みか、対象の取消・差替えかを確認。旧版にない順序を推定しない。受理点の変更時は再照会|de98fe59f6、95b4b79、listing_close_requires_a_later_nonce_and_never_refunds_the_new_order_twice、position-observation.test.ts|
|0015・0019　外部履行V1|Wallet compare_external_delivery、WASM compareExternalDelivery に対応するStudio DeliveryReview。genesis、policy、source、request、保護点、元受理、受領参照、停止を比較|同じ接続の直近64件までを照合。再起動時は元依頼を再読し明示コピーを端末内で比較。各16 KiBまで。別依頼に対する同じ台帳の停止も優先。古い返答、片側欠落、別frontierで新旧・再送可否・現在履行を確定しない|5e06ab4、wallet-observation.test.ts の delivery copies と a stale delivery read、ledger-browser.tsx|
|0003〜0005・0019　保存したTicketと認証済みEXEC|mine-paid-series --inspect-rewards → series_award_receipts/attempt → Studio paid_review/attempt、PaidProgress。登録Txとslotの両方、close、証明書、割当、選択親、状態root、個別署名群又は共有枠の原署名を照合|257 bit目標と32 byte Ticketはbig endianの厳密な未満。等値は落選。受付索引と選択Originalを優先。本文がヘッダだけ、元証明書が交代、割当が外れた場合は照合保留。新しい署名を許可しない|86bfad60c5、fbc4d31、recorded_ticket_is_bound_to_the_certified_attempt_and_exact_unsigned_threshold、saved_ticket_requires_the_selected_slot_and_strict_target_without_promoting_an_original、ledger-browser.tsx|
|0004・0010・0019　停止後の容量と再開|follow_registration_stage のモデル取得待ち → check_paused。SeriesCapacity::evaluate → sealed_registration → selected_miss::local_outcome、reconcile|署名済み記録の保存後、公開コピーの生成前でも元結果を再読。出力先を作り直さない。別証明書、相反する結果、既存Originalは新規需要に置換しない。選択予約がある限り課金を維持。共有枠を個別の後続Jobに転用しない|86bfad60c5、paused_model_fetch_keeps_both_guards_bound_to_the_same_certificate、miss_needs_both_guards_and_the_same_durable_ticket、a_miss_cannot_coexist_with_a_retained_or_exported_original|
|0006・0008〜0011・0015・0019　役務と支払照会後の再読|inspect_one → 役務支払の別の公開点 → Guard::check。manifest、各Jobの入力、登録、署名者、両記録、Originalの出所とdigest、割当、配送意図、期限切れ、接続を再確認|署名済み登録を使った照会中に原本が現れる、別の署名群になる、割当が変わる場合は再照会。3読取先の一致で実監視者数、独立台数、選出席、定足数を決めない|cfb0b566fd、attempt_guard_rejects_late_results_and_slot_guard_changes、three_local_markers_cannot_replace_selected_attempt_evidence|
|0002・0004・0007・0019 §11　受理後の実行条件|SDK registered_execution::observe_accepted → 元の署名context、登録プログラム、認証済み開示、ネイティブの作業領域確保 → Runtime::open → Studio ExecutionContractDetails|規則差替え、履歴不足、作業領域不足、非対応、幾何条件の違いを区別。必要leaf・必要bytesと現在保持量を分離。ローカルの成否は各報告に残し3台の台帳比較から除外。推論実行や配布版の適合は未確認|627472dc6a、623ced0、native_opening_is_neither_inference_nor_a_current_booking、reopening_a_signed_decoder_keeps_original_geometry_and_does_not_replay_inference、matching_registry_does_not_substitute_for_the_original_execution_rule|
|0008・0011・0020 §11.2 05〜08・32　旧ライセンス|CLI shard-plan、bond-shards と署名モジュールを撤去。submit-object は全ファイルを鍵読込前に検査。remote::bundle::carrier_body_v1 でも同じ10種を拒否|旧データの読み取り、既存の裁定、局所反証、現行の分割搬送、測定を維持。新しいライセンスを発行しない。統合側のfresh_paid_genesisでの受付拒否とクライアントの新規生成停止を区別|960dd7d089、shard_licensing_has_no_signing_command_but_local_court_evidence_remains、historical_licence_bytes_remain_readable_but_cannot_acquire_fresh_funding|
|0001 §10・0020 §11.2 29・32　EVM|CLIの旧EOA鍵作成・送信・deploy・call・市場署名を削除。evm-sendは既存ビルド指定に対するpreaだけの別名。misaka-cliの直接依存5件とlockfileの同じ辺を削除|wallet falcon の元親・署名済み原本・nonce照合、PREAの独立した発効境界、EVM照会、預入と返金、旧POSITION閲覧を維持。旧EOA専用の過去の市場ドリルは現行の受入入口に使わない|884666355f、evm_features_preserve_history_without_reopening_eoa_signing。既定、prea、evm-sendで同じ拒否を確認|

## 未接続と再開条件

1. 0001・0019・0020。②の isolated_owner は隔離の直接再生用。独立復旧の公開申請、停止・取消・失効・後継認可、旧権利全件と移行後の実受領は、選択枝の履歴と網別の発効条件が必要。④の代理・session・permit・bridgeの認可、配布対象と合わせて Falcon account、RPC、Studioに接続する。公開用の新規権限は作らない。
2. 0002〜0007・0019。モデルの決議世代と数値規則の世代は独立。④の規則決議、登録参照、発効区間、失効・競合、公式配布版の能力表が必要。今回の再読は元の署名契約をローカルで開けるかまで。全モデルの実行同値性を示さない。
3. 0015・0016・0019。①の選択された途中注文・個別約定・返金の行が不足し候補が複数残る場合、明細を確定できない。前後の合計で補わない。再編後に元記録と新しい取引順を再照合する。
4. 0010・0015・0019。外部履行には②の保護台帳と提供者の同一依頼の現在受領が必要。別保管域の排他も未実証。資料配送は統合82のresident-job-delivery-v1とDeliveryRunに、役務別の実配置・共有回線・原期限・元試行予算と消費先を重ねる。自律生成と異なるホストの同一消費記録は未接続。隔離用PANEL archiveの応答を外部支払や供給義務終了に流用しない。

## 検証担当の再現順

[46項目](../devnet/verification-46.md)はA01〜A13、B01〜B15、C01〜C07、D01〜D11すべて未実測。この作業では会期を開始していない。検証担当が同じ固定候補で各会期の46行を用意し、前回の手順と次の確認を行う。別会期の結果は合算しない。

- A・Bで6モデル、6交代と第7世代、全席停止、同時Job、資料供給と再取得、複数GC、再起動、両IBDを維持する。保存直後と公開コピー作成後を分け、登録・割当・原期限、支出元、役務、再試行残量を比較する。
- C01〜C07では同じEXECの複数slot、別EXEC、落選と選択Originalの競合、途中の再編を加える。初回4台Final、自然受賞、報酬拘束、成熟、UTXO決済、再投資、無人の次Job受理を独立判定する。全体完成と公開再現も未判定。
- D01〜D04で40回の上場から連続板、取消・差替え・同通番の競合と混在移転、精算、選択枝の撤回、同時負荷を照合。D05・D06・D08は会期台帳の契約に従う。D07で署名入口、凍結・復旧と旧権利を確認。D09〜D11で画像失効、切断・同じURLへの再接続、同一先端での公開世代変更、3網の条件差を照合する。

差分検査、Rust・TypeScript・JavaScriptの構文確認、TOMLの依存比較、統合履歴の照合のみ。ビルド、型検査、回帰実行、実DB、モデル取得、署名、支出、公開操作、配備、pushは行っていない。独立監査と実機判定は別途必要。

## Agent Graph

公開可能な合成入力のプレビューと送信SHA256を照合。gpt-6.3-astra high、全3件completed。総入力444、出力12,421、うち推論3,958、合計12,865トークン。推定0.500392 USD。生成案の自動実行なし。

|担当・工程|SHA256|入力／出力（内数の推論）|採用範囲|
|---|---|---|---|
|主担当 review|9bbcd763ef732308463428f8b91d184e88e3f02dfdc61689aded0d0305520e18|159／3,886（484）|保存時点と現在を分け、資料欠落と変更を区別|
|POSITION tests|42d0cf803cb92898839177b9119a07ad4bba1c28669b6e05d9239d41931c7542|143／6,440（3,169）|取消の両方の組、独立する競合、取消元の欠落。単独の参照実装は不採用|
|Studio review|432bb706eefb7ed622d1a136eda68e248bce58e4331456c959296ed3cd997478|142／2,095（305）|接続世代、停止優先、部分履歴の区別。追加の永続化なし|
