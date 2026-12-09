# T12 / GC2 反証時の報酬原資処分案

状態: **ユーザー承認済み・実装中・未発効**。2026-12-07。

ユーザー回答: 「この案を採用して実装を進める」。本書の新規GC2契約限定・worker購入予算D限定の範囲が承認された。

不足仕様の具体化・実装に加え、本書の「反証時に没収する報酬の内訳」も具体案の提示を経て承認された。本書を実装・検証の固定仕様とする。公開T12への接続・配備・fence発効・REVIEW_HOLD解除はこの承認に含めない。

## 提案する処分範囲

新規のGC2署名済み登録が、この規則を含む独立profileと将来の発効点を明示的に承諾している場合に限る。旧登録、旧受賞、旧v1原資、既存のLockedAwardへ遡及適用しない。DAAが新しくなっただけでは旧契約を昇格させない。

当該Claimについて正規Courtの反証が確定し、worker報酬がまだ成熟・市場執行されていない場合、**workerのPOSITION購入予算Dだけを失権・burn**する。購入予算B全体をworker報酬とはみなさない。

既存RFC-0016 §4とModelBudgetの式は次のとおり。

- F = floor(C / 20): BFT役務予算。
- P = floor(C / 20): Panel役務予算。
- A = J = floor(C / 5): MISAKA側LPとLP用POSITION購入の各予算。
- D = C - F - P - A - J: worker用POSITION購入と整数端数。
- B = D + J: workerとLPの合計POSITION購入予算。
- 実装の単一model receiptでは D = purchase - lp_cash。

C=100の例では、D=50、J=20、A=20、P=5、F=5。新しく没収する額は50。B=70又は市場総額B+A=90を没収対象にしてLP分を含めない。

## 残額と既存権利

| 区分 | この反証に対する扱い |
|---|---|
| 未成熟・未執行のworker購入予算D | 元の実UTXOから一回だけdebitし、専用の失権・burn receiptへ記録する。worker POSITIONは発行しない。 |
| LPのJ+A | 元の用途別custodyへ残す。worker失権を理由にburn・流用・縮小quoteの再実行を行わない。保管・期限後処理は元の原資版・期限に従う。 |
| Panel役務P・BFT役務F | 各人の履行・元plan・資格・期限で判定する。worker反証だけで全員の役務予算を没収しない。未成立・未設定分は元予約へ残す。 |
| 取引fee・その他の原資余剰 | Cに含めず、元の残額custodyに保全する。 |
| 既払いの正当な役務報酬 | 取消・引戻しを行わない。 |
| 既に市場執行・発行されたPOSITION、確定済み市場reserve | 今回の規則で巻き戻さない。追加の処分権を作らない。 |
| 加害者本人の責任lot・bond | 既存契約が認める上限内で、別の実回収手続を適用する。報酬失権との二重計上・二重回収を防ぐ。 |

原資v2で既に署名された期限後burnの権限は、その残存額に対する元条件で処理する。今回の失権burn済額Dを再度burnしない。原資v1へv2の期限後burnを遡及させない。

市場の元注文はworker失権で終了させる。購入額を70から20へ書き換えた注文として再利用しない。LP残額の将来の別用途を本書だけで新設しない。

## 確定・復元条件

1. 認証されたCourt反証receipt、元のGC2登録/profile、Claim、元EXEC slot、source outpoint、元配分・期限を同じ候補内で照合する。
2. 失権receipt、元注文の終端、用途別残額、UTXO debit/出力、MuHashを一つの原子遷移にする。片側だけの確定を許さない。
3. duplicate、別carrier、fork/reorg undo/redo、restart、pruned/archival復元で、同じworker予算を二度処分できないことを検証する。
4. 同じ反証でも、本人の既存責任bond回収とworker報酬失権は別原資として記録する。Courtの既存49%/51%分配を新しいworker失権burnへ勝手に適用しない。
5. 旧AwardReceiptのbyte列と保存済み履歴は維持する。新しい終端・用途別失権receiptと整合検査を版付きで導入する。

## 根拠と実装状態

- `docs/rfc/0016-position-market-and-rewards.md` §4.1–4.4、§5、§6: 共通C、5 leg、独立役務、実市場決済、既存Court回収の別原資。
- `consensus/core/src/palw_model_market_v1/moe3.rs`: ModelBudget::purchase / miner_purchase / lp_leg、allocate_coinbase。
- `consensus/core/src/palw_state_v2/moe3_award.rs`: AwardReceipt::check_conservation、LockedAward、IssuedFunding。

既存のG05実装では、反証を検出した資金を保全し、既存責任規則だけを適用している。承認された新規worker失権burnを、RFC・版付きprofile・実装・試験へ反映中。変更後の一括ビルド・通常経路・復元試験が完了するまでは、検証済みとしない。
