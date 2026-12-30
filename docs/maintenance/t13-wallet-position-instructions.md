# 実装担当Codexへの追加指示　Mining BondからWalletへの直接付与

既存のT13実装Goalを維持し、[RFC-0016 §5.1](../rfc/0016-position-market-and-rewards.md#t13-wallet-award)、[市場の通常署名](../rfc/0001-principles-and-governance.md#t13-native-market-auth)、[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md#t13-wallet-award)を担当範囲へ反映してください。文書枝は `codex/t13-conditional-utxo-docs`。既存の[市場売買](t13-native-market-instructions.md)と[条件付き精算](t13-eutxo-instructions.md)を活用し、同等の検査を作り直さないでください。

## 最小変更の順序

1. 通常送金、本人の条件付き資産、市場の所有者に同じnativeアドレスを使えるようにします。既存のMining Bondの登録済み `payout_payload` を使い、別の口座・受取欄・鍵・預金台帳を設けません。元の受付契約と支払記録から直接付与の版と64バイトの宛先が復元可能かを先に確認してください。採掘鍵、手数料支払人、後任者を受取人と推定しないでください。
2. 統合版 `ca96a3ba7f` の `consensus/core/src/palw_state_v2/moe3_award/` を起点に、受付版ごとの宛先判定を一か所で共有してください。旧版は `position(model, miner)`、対象の新版は `moe3_order::wallet_position(model, payout_payload)` です。既存の `maturity_candidate.rs` と `maturity.rs` の残高・上限検査、`position_fill.rs` の `install_market`、`position_fill/permanent.rs` の差分検査と全再生経路で同じ判定を使ってください。書込先だけの置換や、全Bond参照の一括置換は避けてください。
3. 成熟・責任解除後の内部購入が成立した場合だけ、原資消費・LP・在庫・配分記録と同一更新でWallet残高にMiner分を加えます。既存の一回消費、整数上限、価格、期限、停止、保護条件を維持します。中間Transfer、追加署名、追加手数料、nonce消費を作りません。旧Bond残高の自動移行や再付与も行いません。
4. `moe3_order.rs` の `accepted_for_market` と `mldsa87_primitives.rs` の `authenticated_first_payer_key` を再利用します。通常のnative市場操作はML-DSA-87で完結し、Falcon登録を前提にしません。既存の通常Account／EVMのFalcon、高保護・独立復旧・採掘役務の認可を変更しません。売却には正規の本人入力・手数料・nonce・有効な売却可能量が必要です。
5. `misaka/palw/sdk/src/moe3_position/holdings.rs` とRPC・CLI・Wallet・Studioの観測条件を照合してください。既存の売り指値のWallet限定を維持します。報酬の由来、現在の残高、旧Bond別残高を混同せず、既存の読取で十分なら新APIを作りません。

## 回帰と報告

- `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal` と `permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` の旧条件を維持し、新版で初回行・既存残高・同じ宛先の複数Bond・異なる受取人・同じ更新の複数配分を確認してください。既存10、正当な新規配分3、再送1回ならWalletは13、Bond側の増分は0です。
- 未成熟、未受賞、購入保留、失権、原本欠落、宛先差替え、旧契約の境界越え、加算上限、付与後の一部売却と再編・再起動・Pruned／Archival再生を検査します。支払時点の差分を照合し、売却後の残高で再付与を判断しないでください。
- SDKの `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` と対応させ、中間移転なしでの売却、正規の代理権と予約、本人入力不足・誤署名の拒否も対象とします。全46項目の該当行はRFC-0020末尾に記載しています。
- 版や受取先の固定に新たな署名形式・DB変更が必要なら、該当部分の不足と最小差分、追加工数を①へ報告してください。既存の受理条件を暗黙に変更せず、他の独立作業を継続します。実証・公開操作の分担は従来どおりです。
