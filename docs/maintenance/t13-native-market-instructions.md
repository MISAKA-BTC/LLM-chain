# 実装担当Codexへの追加指示　T13のネイティブ市場

進行中の実装と[条件付き精算の最小変更方針](t13-eutxo-instructions.md)を継続してください。文書枝 `codex/t13-conditional-utxo-docs` の [RFC-0016 §11.9](../rfc/0016-position-market-and-rewards.md#t13-native-market) と [ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md#t13-native-market) を参照してください。

通常のLMC送金はUTXO、Court・Bond・役務報酬・返金・Slashの条件付き精算は[RFC-0012 §13](../rfc/0012-bonds-budgets-and-slashing.md#t13-eutxo)、市場の売買はNative Accountを用います。**Native Accountは既存の所有者別市場台帳です。** 市場の利用者にはEVM口座・EVM署名・EVM RPC・Gas・bridge入出金を要求しません。既存機能で満たす箇所は対応する入口と回帰名を記録し、変更しないでください。

## 照合する順序

1. **入口**　統合版 `9bee240699` の `consensus/src/pipeline/virtual_processor/utxo_validation/market_exit.rs` の BodyOrders::inspect、`consensus/core/src/palw_state_v2/moe3_order.rs` の Order::accepted_for_market、buy_deposit、`utxo_validation.rs` の実入金控除を確認してください。native署名・nonce・期限を維持し、クライアントのEVM接続前提など実際に不足する箇所だけを修正します。
2. **注文と予約**　同じmoe3_order配下のwallet_position、reserved_wallet_atoms、既存の上場オークションと連続CLOBを使います。全板を一つの共有UTXOにせず、価格時間優先、取消・変更、部分約定、実reserve、手数料・burn、EXECの搬送規則を維持します。市場内で未使用の額と担保・送金の競合を確認してください。
3. **払出し**　batch.rsのcredit・refundとbatch/seller.rsのSellerLeg::queueを追い、返金・売却代金を既存の支払IDと実受領UTXOで照合してください。キュー中のLMCを再度利用可能にしないでください。未払行が消えただけでは受領済みにできません。市場内再投資は現行契約の許可範囲に限ります。
4. **検証**　既存の selected_orders_reserve_cancel_close_and_replay、rolling_orders_reserve_cancel_close_and_replay、equal_daa_and_move_leave_two_seller_rows_across_a_full_payout_prefix 等と照合し、不足分だけ回帰を補ってください。①へ、nativeだけの注文から売却・返金・再注文までの確認方法と、再編・両IBD後の残高照合を渡してください。[RFC-0020](../rfc/0020-devnet-release-and-migration.md)の全46項目に反映し、D07のEVM検査を維持します。

## 変更の上限

新しい預金台帳・鍵・汎用口座・トークン、POSITIONの全面UTXO化、新規ブリッジ、EVM本体の削除、DB・署名形式の一括変更は行いません。既存のEVM債務、履歴、必要な状態rootと認可検査を維持します。EVM利用者操作への依存と、同じブロック内の別のEVM処理の検証を区別してください。

既存形式では解決しない箇所だけ、再現条件、最小差分、増分工数を①へ報告してください。既存の99行台帳でM01〜M04・S12・S13・C03・C04と関連する行を更新し、新たな重複台帳は作りません。既存担当の同時編集を避け、型検査・ビルド・実動検証の分担と公開承認条件を維持してください。
