# 統合86　市場会計7要件の通常経路

[担当仕様](t13-codex4-market-accounting-goal.md)の7件を、④の `a1ad93ea95` と統合基点 `da1662db13` で照合した。対象はT13新規Genesisの同一網内。[RFC-0016](../rfc/0016-position-market-and-rewards.md)と[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)の原契約・期限を保つ。判定範囲は通常処理の呼出・保存と回帰定義の静的確認で、実行結果は含まない。

| 元ID | 通常の受付・処理 | 保持・復元・観測 | 静的判定 |
|---|---|---|---|
| 0016/1–3/開設 | [共通受付](../../consensus/core/src/palw_state_v2/common_admission.rs)の activate_genesis_models、record_decision、apply_registration はmodel・artifact・YESと既存行を照合。note_opening は新規開設ブロックごとに順位を一つ進める | check_genesis_work_history → check_genesis_market_history → [check_autonomous_market_origins](../../consensus/core/src/palw_state_v2/common_admission/market_origin.rs)。開設、退役、auction_status の元ブロックを比較 | 今回、過去の開設順位と退役からの逆引きを補強 |
| 0016/4/配分 | [source_legs](../../consensus/core/src/palw_model_market_v1/moe3.rs)がPanelとBFTに各1/20、LP現金と購入に各1/5を切り捨て配分し、残額をMiner購入とする。allocate_coinbase がモデル別に按分。Award::from_work は成立した席の順で service_payments を計算 | [AwardReceipt](../../consensus/core/src/palw_state_v2/moe3_award.rs)の check_conservation と ServiceDebit::from_native_award で元予算・実支払を区別。moe3_funding_status と元の席順を照合 | 接続確認。every_source_residue_balances_before_model_and_service_rounding に端数・複数モデル・同一受取人の複数席 |
| 0016/6/手数料 | [fee::pinned](../../consensus/core/src/palw_state_v2/moe3_order/batch/fee.rs) が板の開始時の手数料版を固定。未約定注文は fee::pending で元の登録区分と照合 | check_market_fee_history と [settlement::apply_fill](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/settlement.rs) で空の板・注文ごとの累積差額・売手支払を再計算。checked_auction_order を照合 | 接続確認。seller_fee_carry、valid_final_fill、same_owner_orders、direct_position_transfer の回帰定義 |
| 0016/7/永久LP | install_market は成功した購入と同時に[元曲線と拠出](../../consensus/core/src/palw_state_v2/moe3_award/position_fill/permanent.rs)を記録。apply_retirement は元決議の対象だけを処分 | check_replay が約定直後の準備金・保有増分を検査。check_permanent_lp_history と check_retired_pool_history が復元で元原資と決議を照合。Moe3Award の permanentLp は非償還 | 接続確認。固定板の退役後の拘束返却と、実Burn・未発行取消の区別を維持 |
| 0016/9.1–10/期限と残額 | [market_expiry](../../consensus/core/src/palw_state_v2/moe3_award/market_expiry.rs) で役務控除後の残余を市場に使用。期限内の約定と期限後の消却を別の出力に拘束 | [selected_funding](../../consensus/src/pipeline/virtual_processor/processor/selected_funding.rs) の親から役務・準備金の控除を取得。check_moe3_funding_headers、check_moe3_maturity_headers、check_moe3_maturity_utxos が元期限と残存出力を照合 | 接続確認。未設定のBFT分を残し、最小版では名目額と実発行額を別に照合 |
| 0016/12/発行履歴 | mdc::enqueue → mature → issue。[rolling](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/rolling.rs) が保護済みの清算Burnを正規の時計と順序で記帳 | [credits](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/rolling/credits.rs) が元CLOSE・保留解除・配布片・同時刻の複数発行を再生。mdc24_new_issuance が親との差額を返す | 接続確認。120秒、翌期から720期、4/5と端数、7合意日窓と生涯上限は元の配賦器で再計算 |
| 0016/12/発効 | preflight_market_tx_terms → matches_mdc_stage → [history::begin](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs)。親DAAがH未満で子DAAがH以上の最初の辺に限定 | [edge](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/edge.rs) が再編の両側で正規親・root・原時計・版と履歴を照合。履歴なしと正規発行0を区別 | 拒否経路を確認。APPROVED は空で、実際の公開網・H・承認履歴の適用は保留 |

## 開設順位の修正

従来の検査は最終ブロックと最大順位の一致だけを求めていた。例えばブロック7、7、8、9の4市場が順位0、1、1、2と記録されても最後の9と2は一致する。今回、開設ブロックごとの順位を一つに固定し、異なるブロックの順位集合が0から最終順位まで一度ずつ現れることを照合する。件数は保持した開設記録に基づき、不正な最大順位から配列を確保しない。退役決議から元の開設行へも逆引きする。この検査だけで正規枝を決定せず、選択履歴とrootの認証を引き続き要求する。

- 新規回帰 reopening_requires_consecutive_distinct_blocks_and_preserves_coincident_ranks が同時開設、同順位競合、同一ブロック内の順位分裂、欠番、最大値を扱う。
- retired_genesis_keeps_its_opening_but_cannot_restore_a_live_pool に退役行だけ残った場合を追加した。
- [MAD2の既存回帰](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs) autonomous_restore_binds_live_registration_to_selected_yes_and_conflict は、登録ボンド、承認、元の市場保留を用意する。承認のポインタだけでは復元できないことも確認対象にした。新規Genesisに旧網移行を要求しない。

## 引継ぎ

[全46項目](../devnet/verification-46.md)を次の同一会期で維持する。D01〜D05、D08、D11と報酬成熟・決済で同じ選択rootの原資、受取人、残余UTXO、開設順位、売手の累積額、退役前後の拘束と再編、Pruned・Archival IBD後の表示を比較する。新規の乱数受付終了・価格帯は0016/11.7の別要件。外部クライアントの表示一致、型検査、実測、独立監査と公開発効は未判定。APIの合成例、入力ハッシュ、採否は `../evidence/integrated-operations86/account/notes.md` に保存。
