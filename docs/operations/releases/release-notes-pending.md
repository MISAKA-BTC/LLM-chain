# Testnet12 更新記録と次回リリース案

## 配布中の版

[公開版 testnet12-palw-24618](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-palw-24618) は DAA 24,618 の設定を含みます。Linux x86-64 のノード、profile、3件のクラス宣言を同じ配布単位で使います。[導入と照合](../../getting-started/run-node.md) · [切替記録](../../evidence/palw/testnet12-candidate-2b67d21/public-node-cutover.json)

## 次の候補は未配備

**DAA 29,413 は候補です。切り替えの予定は確定していません。** 4台共通の virtual DAA 29,213 に200を加えた値です。条件未成立なら現行版を維持し、後からその高さに遡って発効しません。

[12月13日 17:13 JST の4台観測](../../evidence/palw/testnet12-staged-preflight-29226.json)で選択DAA 29,226、Blue 120,186 が一致しました。初回復旧・現任の引き継ぎは未成立です。MAD2 は旧受付終端 28,714 を越え、委員会が未登録です。候補席の存在だけでは登録・選出・投票は成立しません。

| 順序 | 変更範囲と発効条件 |
| --- | --- |
| 既存の役務 | 初回復旧・世代交代・後継の未署名状態を同じ親で再確認。MAD2 の初回登録には別の判断が必要 |
| 新規Court・cycle | 公開用の180 DAA × 4相は旧収録窓32 DAAに収まらない。旧債務を差し引いた供給、期限とcycle・I17を固定。この段階では新規P2受付を閉じる |
| P2 V2 | 実際の発効親と新規専用契約を照合し、4席の同意、前任の定足数、KEY06・PLAN6、費用と共有容量を確認 |
| Minimal・ROLE解除V2 | 発効済みのP2 V2から同一のcycle・I17を継承。MinimalとROLE解除は各境界で別に確認。旧拘束に遡及適用しない |
| 市場と生成権 | 隔離用の取込み・外部履行や加速時計は公開設定に含めない。新しい市場の公開条件は別途確定する |

既存のClaim、署名、原期限、担保、未成熟報酬、Court、再編時の会計は元契約を保存します。隔離8台の成績は公開網の独立運転・有償Claim・決済の実績に含めません。次版のタグ、ソース、SHA-256、実効設定、発効親、移行・復元試験と4台の観測が揃った段階でこの表を更新します。

## 旧版の検討記録

以下は2026年10月時点の記録です。識別子が変わらないという当時の判定は上記の合意変更には適用しません。

## node policy(fence なし、consensus への影響なし)

### Panel の own receipt の class lane(RFC-0018 (iv)、2026-10-18、ユーザー了承)

- **何が変わるか。** seat 自身の supplementary receipt(旧ADR-0124 D2)を、main の carrier slot が取れないとき、その class の lane で運ぶ。lane は seat の script の下にある、別の確認済み output を使い、1 本ずつ in flight にする。1 seat あたり最大 16 本(`PALW_RECEIPT_LANES_MAX_V1`)。lane を作れる空き output がなければ、従来どおり main slot を待つ。
- **protocol duty の既定。** 設定項目や起動 flag はない。V07 の readiness lane と同じく、空き output がある seat では常に動く(プロトコル義務は起動オプションにしない)。
- **consensus への影響なし。** 運ぶ object(`palw_v2_supplementary_receipt_assemble` が作る `ReceiptLicensed` の supplementary)とその検証は変わらない。変わるのは、どの funding output がその carrier を払うかだけである。他の chain の carrier の子を作らない(確認済み output だけを使う)ので、relay の性質も変わらない。readiness lane と receipt lane は、互いの output を選ばない。
- **理由。** 出荷の scheduler の模擬で、court の queue が空にならない間、OwnReceipts の site に main slot が回らず、own receipt が class 数に関係なく窓(600 DAA)を外した。lane を置くと、16 class まで外さない(G14 完全性証明 §13.10)。
- **運用。** lane を使うには、seat の pay address に空き output を追加する。output が足りないと、lane は作られない(`unfunded_at` で 1 DAA に 1 回だけ探す)。

## 休眠 fence の中の変更(出荷 preset では動かない)

- RFC-0018 (ii):sibling 順の class rank(`palw_dag_sibling_attribution_v1`)。
- v39 の Master・mining の料金を、action が実際に運ぶ bytes で計る(`palw_native_execution_v39` / `palw_native_mining_v39`、ユーザー決定 10-18、旧ADR-0187)。
- RFC-0006 06-A:held-GDN filer の service tick(`palw_memory_routing_court_v2` 未満と challenge しない node では何もしない)。
