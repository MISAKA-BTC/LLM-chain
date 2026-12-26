# Testnet12 初回の有償 EXEC と Final

対象は `382ddda616`、DAA 33,240 の保存親、同じ取得記録の `before-first-profile.json`。公開 profile が DAA 33,520 を初回枠なしで通過する場合を評価した。公開操作や署名を伴わない照合。

## SmolLM2 の受付金額

**保存 profile で通常の公開有償 EXEC を受け付けられる見積上限額は、444,562,014,000 sompi の1通り。** 正の `max_reward` を入力する公開登録の型は任意の少額を表現できる。実際の選択受付では DAA 24,618 から PostFinal 条項が適用される。`before-first-profile.json` は Miner 最低 liability 1,778,248,056,000 sompi と、報酬上限 444,562,014,000 sompi を指定する。T12 の bond export rate は 250‰ なので、見積額 `R` による liability は `ceil(R × 1000 / 250) = 4R`。これが最低 liability 以上になる最小額は上限と一致する。320,084,650,080 sompi では liability が 1,280,338,600,320 sompi となり受付を満たさない。

登録は署名付き見積の全額を、選択親にある対象モデルの報酬配賦と funding bond に予約する。EXEC の予約はブロック単位と Final weight がともにゼロ。初回専用 Lead 振替の候補は Attempt に限定されるため、切替が間に合う場合にも、この EXEC 予約を初回 Lead 予約で満たすことはできない。旧 profile の固定親再生では SmolLM2 が普通の Attempt で1ブロック分と320,084,650,080 sompiを初めて確保できるのはともに DAA 34,948。より高い EXEC の必要予算を確保できる DAA はこの再生の観測外。

[CLI 登録](../../misaka/apps/cli/src/paid_registration.rs)・[合意の EXEC 資金検査](../../consensus/core/src/palw_tb1/moe2_exec_close.rs)・[PostFinal 契約](../../consensus/core/src/palw_tb1/exec_registration.rs)・[予約と liability](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs)・[T12 bond policy](../../consensus/core/src/config/params/full_activation_v1.rs)・[250‰](../../consensus/core/src/palw_values_p4_v1.rs)・[保存親の再生](../../PLANS.md)。

## Final までに選択台帳で照合する条件

1. MAD2 YES の採択位置、登録済みモデル・artifact・tokenizer・契約版、採掘認可、MOE3 市場、同じ bond key を準備親と受付時点で照合する。公開登録は HEX64 opening と正規の `RegisteredPaidHex64` で行う。QF1 ballot intent は REVIEW_HOLD。
2. 正規 TB1 assignment、選択済み PREPARED、EXEC/PANEL の qualified pair、実 candidate Blue と DAA が必要。EXEC close と PANEL 公開が元の受付・Final 期限に収まり、Court/資料/liability が元 funding horizon に収まることを通常の unsigned admission quote で確認する。公開初回復旧の承認と成立は依存条件。
3. 見積額を同じ SmolLM2 の通常報酬予算から全額予約でき、funding bond が Q/R・liability・保留条件を満たす必要がある。登録の実支出は close と program の独立 UTXO に対する native carrier fee、および適用される PANEL direction 等の carrier fee。予約額は手数料ではない。通常 CLI は使用する UTXO・payload・mass ごとに `feeSompi` と承認済み `feeCapSompi` を無署名で計算する。公開用の適格な署名済み見積・確定 UTXO 群・実手数料は確認できていない。
4. 選択された EXEC/Original に従って実推論・Ticket を作成し、選出席の完全再実行と原契約の承認・期限を通す。同じ Claim の Final を4台で照合する。自然受賞の source/award は Final 後の worker が扱う。

[通常の無署名登録見積](../../misaka/apps/cli/src/paid_submission/follow_on.rs)・[通常の Miner シリーズ](../../misaka/apps/cli/src/paid_submission/miner_series.rs)・[Final 後の受賞](../../misaka/apps/cli/src/paid_submission/selected_award.rs)・[公開確認点](testnet12-final-checkpoint.json)。

## 既認可の別モデル

DAA 33,239 の4台同一点 census では `ebf44d0a` に435,000,000 block units と279,753,984,169,920 sompiの配賦があった。`74c67e63` と SmolLM2 は認可済みで当該期配賦なし。前の DAA 32,945 では `ebf44d0a` はクラス処理中5件の上限に達していた。33,239では両 Qwen 行の `effectiveAdmissionYes` が null。通常公開 EXEC の入力が要求する準備親・現親で一致した YES と署名・資金を確認できていないため、配賦のある Qwen を代替 EXEC として確定できない。確認点は [DAA 32,945 の原票](../evidence/palw/testnet12-fence-30835-rc1/lead-room-32945.json) と [33,239 の census 記録](../../PLANS.md)。
