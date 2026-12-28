# T13　統合85の仕様決定27件

2026-12-28。統合84の①2件と②25件の和集合。旧分類の25件は27件の内数。基点 `df80ef427d`、採択 `27100e304e`。同じIDを維持し、追加された義務の通常経路への実装が残るため27件とも「実装残」に変更した。実装確認と実動合格の件数は加算しない。

適用はT13新規Genesisで該当版を明示した新規契約に限る。既受理分の契約と原期限を維持する。T12からの移行は行わない。新規の従来型GC2を許すかは別の発効条件で決まる。着手順は認可と同期起点、事件・役務・支払、搬送・市場・保存を基本とし、独立部分は並行できる。

| 元要件ID | 採択節 | 判断 | 残る実装・接続 |
|---|---|---|---|
| `0001/11.7.1/資源` | [§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)・[ADR-0001](../adr/0001-principles-and-authority.md) | AUTH_LIMITS_V1の方式別・取引別・ブロック別上限 | 全認可入口で回数・バイト・作業量を合算 |
| `0001/11.7.1/先取り` | [§11.7.2](../rfc/0001-principles-and-governance.md#t13-auth-budget)・[ADR-0001](../adr/0001-principles-and-authority.md) | 静的分と署名付き動的予約を先に計上 | 失敗・キャッシュ・再生時にも同じ上限を適用 |
| `0001/11.8/信頼起点` | [§11.8.1](../rfc/0001-principles-and-governance.md#t13-trust-anchor)・[ADR-0001](../adr/0001-principles-and-authority.md) | 独立に固定した起点と7日の鮮度制限 | 配布・更新・異議停止と復元時の再照合 |
| `0009/GC2/進行中` | [§15.2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 非空の先頭partと全額・全資源を一括受理 | 事件と世代の固定、次の連続partだけを受理 |
| `0009/GC2/放棄` | [§15.2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 期限超過で放棄、正規の供給障害を区別 | 放棄記録と未使用額の一回返還 |
| `0009/GC2/再利用` | [§15.4](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 同時枠と保存履歴を分離 | 世代別の再割当と旧原本の保全 |
| `0009/GC2/全費用` | [§15.3](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 占有・搬送・局所裁定・保管の全額を拘束 | 見積と受取先の照合、終端で差額精算 |
| `0009/GC2/費用分離` | [§15.3](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 占有料を返さず、未履行分と通常手数料を分離 | 費目・受取先別の残高と一回支出 |
| `0009/GC2/告知起点` | [§15.1](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 最初の正規PublicationReceiptで6時間の申立窓を開始 | 公開原本の照合と再編時の起点再導出 |
| `0009/GC2/進捗期限` | [§15.1–2](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 新規part間10分と分割総期限を併用 | 原期限での受付・期限掃引の順序を固定 |
| `0009/GC2/不確定終端` | [§15.5](../rfc/0009-court-and-claim-final.md#t13-gc2-close)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | INCONCLUSIVEで成功や有責を推定しない | 適時事件と供給障害の判定・終端原本 |
| `0009/GC2/不成功plan` | [§15.5](../rfc/0009-court-and-claim-final.md#t13-gc2-close)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 署名済みの不成功精算表を適用 | 原資別の返還・支払・失効を照合 |
| `0009/GC2/通知` | [§15.6](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 独立検証可能な通知だけを採用 | 通知の送受信と起点・分岐・証拠の再検査 |
| `0009/GC2/ローカル停止` | [§15.6](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 保護停止と合意状態を分離 | 停止の永続化と署名・外部履行の抑止 |
| `0009/GC2/復帰` | [§15.7](../rfc/0009-court-and-claim-final.md#t13-gc2-notice)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 承認済み復旧記録と明示固定を要求 | 復旧起点と解除権限を再検査 |
| `0009/搬送/残工程` | [§15.4](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 再利用後も既存事件と残工程の容量を保護 | 将来の収録・履歴上限の同時判定 |
| `0009/ADR/経済評価` | [§15.8](../rfc/0009-court-and-claim-final.md#t13-gc2-court)・[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) | 検出率下限90%と純損失による公開条件 | RFC-0012§12.2に沿う集計と不足時の保留 |
| `0010/8.4/交代` | [§11.2](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | op13で新任の開始と旧任の退任を確定 | 既得債権を維持したまま担当を切替 |
| `0010/8.6/返金` | [§11.3–5](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 個別勘定の債務と責任の終了後に残余を返す | 終了原本・所有者別の返還照合 |
| `0010/8.8/料金` | [§11.3–5](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 固定資料と実Caseの有償役務を区別 | 実提供原本に基づく未払額の導出 |
| `0010/8.9/受入` | [§11.6](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 交代から原資別精算までを受入対象に固定 | 受付・支払・再編を通す回帰と観測 |
| `0010/9.6/初期追加` | [§11.1–2](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 追加勘定Jを加入ごとに本人の原資に限定 | 本人の原資・先行R・担当開始を一括照合 |
| `0010/9.12/受入` | [§11.6](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)・[ADR-0010](../adr/0010-public-materials-and-funded-service.md) | 現在Rによる一口一回の全額精算を必須化 | 旧契約互換・最大負荷・復元を含む回帰 |
| `0012/GC2/立証不能` | [§12.1](../rfc/0012-bonds-budgets-and-slashing.md#t13-gc2-release)・[ADR-0012](../adr/0012-role-bonds-budgets-and-slashing.md) | 立証不能時の返金・解除と別の責任を分離 | GC2CRT03の終端と担保の対応付け |
| `0014/発行と一回性/公開値` | [発行条件](../rfc/0014-exec-schedule-and-capacity.md#t13-exec-issuance)・[ADR-0014](../adr/0014-exec-capacity-and-consensus-clock.md) | 最小GC2の適格Finalで取消可能な600枠を一度発行 | 3網の設定照合、制御枠・取消・復旧境界の接続 |
| `0016/11.7/受付終了` | [§11.7.1–3](../rfc/0016-position-market-and-rewards.md#auction-controls)・[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md) | 600秒で取消停止、750〜885秒で受付終了、900秒に清算 | 専用乱数・凍結・欠落・価格帯・公開表示の接続 |
| `0018/市場/実測上限` | [§11.1–11.1.1](../rfc/0018-storage-pruning-and-ibd.md#t13-market-envelope)・[ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md) | 暫定履歴43,200ブロックと市場資源の上限を採択 | 上限の同時検査と4台の測定結果による公開判定 |

既存の `0010/9.7.2/終了` と `0010/9.7.2/全額` は引き続き実装残。今回の27件に含めない。市場搬送では制御枠を保護するためEXEC候補は64秒中56秒、最長連続7秒。1秒単位の予定表と毎秒の取引受理は別に扱う。

[現在の集計](t13-integration-status.md#progress-85) ／ [②の未解消要件](t13-recovery-closure-open.md) ／ [発効前のTX検査](../rfc/0020-devnet-release-and-migration.md#t13-tx-acceptance)
