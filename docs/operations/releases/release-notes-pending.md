# Testnet12 更新記録と次回リリース案

> [!WARNING]
> **Upgrade on hold / RC6への切替を保留してください。**
> At 08:43 JST on 29 December 2026, all four managed public nodes agreed at selected DAA 37,508 on the previous profile. They passed 37,500 without activating RC6. The two profiles reject each other at this height. Do not start or upgrade with RC6 until a new operator notice. If already on RC6, suspend signing and submissions, preserve the DB and journals, and do not downgrade in place.
>
> 12月29日08:43 JST、管理する公開4台は旧設定のまま選択DAA 37,508に一致しました。RC6の復旧規則はこの4台で発効していません。現在は設定の異なるピアと接続できないため、新規起動と切替を見合わせてください。既にRC6を使用している場合は署名・送信を控え、DB・鍵・署名記録を保全してください。既存DBを旧版で開き直したり削除したりしないでください。

**配布時点の記録です。以下の起動・更新手順は保留中です。**

## 12月28日　Testnet-12 TB1 RC6

[配布先](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) ・ [参加手順](../../getting-started/run-node.md) ・ [配布物とSHA256](testnet12-linux-x86_64.json)

[ノードとCLIのソース](https://github.com/MISAKA-BTC/LLM-chain/commit/134d2ae407d19554cab1223e64d40a2e7b0b7695) とRC6の設定で、選択DAA 37,500に[TB1復旧契約](../../rfc/0006-tb1-randomness-and-release.md)を発効する構成です。旧契約の期限、証拠、既存の担保責任を維持します。登録・開始の受付はDAA 37,500以上37,516未満です。新しい署名と台帳受理が必要です。

12月28日23:07 JSTの公開4台は従来版で選択DAA 37,295に一致しました。RC6は4台の別ディレクトリに配置し、実行ファイルのSHA256と起動時の設定識別子を確認しました。切替、空DB同期、有償Claim、G14 Finalは未確認です。旧設定の役務委任を再使用しないでください。

## 12月26日　Testnet-12 EDGE RC5

[配布先](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-edge-36205-rc5) ・ [参加手順](../../getting-started/run-node.md) ・ [配布物とSHA256](testnet12-linux-x86_64.json)

公開4台で既存DBを引き継ぎ、DAA 36,192で選択ブロックと状態の一致を確認しました。TB1の発効点はDAA 36,205です。ノードとCLIは [2e6e59fbf5](https://github.com/MISAKA-BTC/LLM-chain/commit/2e6e59fbf58ea170c4cf9b20e6190ce03ac59b40)、設定はRC5専用です。クラス宣言とDNS Seederを継続使用します。初回復旧・有償Claim・G14 Finalは公開台帳で別途確認します。

## 12月26日　Testnet-12 MAD2 RC4

[配布先](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc4) ・ [参加手順](../../getting-started/run-node.md) ・ [配布物とSHA256](testnet12-linux-x86_64.json)

公開4台のノードを [a8144cc6ac](https://github.com/MISAKA-BTC/LLM-chain/commit/a8144cc6ac33ce8b4f04fd805e6e1dee8fe7077c) に更新し、既存DBで選択DAA 36,076の一致を確認しました。CLIも更新しました。DNS Seeder・設定・宣言はRC3を継続使用します。MAD2境界はDAA 32,101のままです。新しいTB1 Fenceは未発効で、RC4の空DBからの初回同期、公開有償Claim・G14 Finalは未確認です。

## 12月19日　Testnet-12 MAD2 RC3

[配布先](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc3) ・ [参加手順](../../getting-started/run-node.md) ・ [配布物とSHA256](testnet12-linux-x86_64.json)

公開4台でDAA 32,101の境界と後続ヘッダーを照合。実行ファイルは d5390e9316250a653c6dcc225e08e7c2f62485cf を継続使用します。新しい設定でLinux隔離起動を確認しました。委員登録、案件ごとのBFT投票、採掘認可は別に確認します。

## 12月19日　Linux x86-64 参加用 RC3

[当時の配布物](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc3) ・ [この版のSHA256SUMS](https://github.com/MISAKA-BTC/LLM-chain/releases/download/testnet12-ordinary-31560-rc3/SHA256SUMS)

ビルド元は `d5390e9316250a653c6dcc225e08e7c2f62485cf`。Heartbeatの選択確認、リモート採掘の支払先と本文の照合、送信記録の復旧を更新しました。Linux回帰327件、保存DBを使った旧版とRC3の起動・再起動・旧版復帰、通常設定での隔離起動を確認しました。公開4台の稼働版は配布時点でRC1です。MAD2の発効、通常のLLM採掘、空DBからの全履歴同期は未確認です。

## 12月18日　Linux x86-64 参加用 RC2

[当時の配布物](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc2) ・ [この版のSHA256SUMS](https://github.com/MISAKA-BTC/LLM-chain/releases/download/testnet12-ordinary-31560-rc2/SHA256SUMS)

ビルド元は `26398fcac8c839ce9d892dd6d7114d800e0df543`。履歴整理中の再試行、状態復旧時のメモリ見積もり、Wallet走査と同時刻の取引履歴を修正しました。Linux回帰101件・Wallet検査72件、通常設定での隔離起動、公開後に取得した全7ファイルのサイズとSHA256を確認しました。公開4台は引き続きRC1です。今回の配布で新しいFenceは発効しません。初回同期の完了、通常のLLM採掘、報酬決済は未実証です。

## 過去の公開記録

**12月17日 22:58 JST**　[Linux通常版プレリリース](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc1)を公開。[ビルドと4台再同期の記録](../../maintenance/testnet12-sessions-1216.md#t12-1217-264)。通常更新の目標31,560は未到達。配備とMAD2発効は未実施。

### 12月4日の版

[公開版 testnet12-palw-24618](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-palw-24618) は DAA 24,618 の設定を含みます。Linux x86-64 のノード、profile、3件のクラス宣言を同じ配布単位で使います。[導入と照合](../../getting-started/run-node.md) · [切替記録](../../evidence/palw/testnet12-candidate-2b67d21/public-node-cutover.json)

### 12月13日の新規同期試験

Linux x86-64 で空のDBを使い、現行配布版の genesis・params・schedule が公開値と一致することを確認しました。公開P2Pの2台に接続後、ヘッダー証明を要求した段階で 502,155,152 バイトの応答が受信上限 335,544,320 バイトを超えました。試験終了時は DAA 0、未同期です。過去の同期成功後も履歴量は増えています。既存の台帳と復旧用コピーを保全してください。

同日17:41 JST に公開1台の選択親を128ブロックさかのぼると全件が Heartbeat でした。これは特定区間の観測です。最初の切り替えで新規 P2 受付や隔離用 EXEC_TX 100枠は開きません。Claim 数だけから Heartbeat の比率は予測できません。[観測内容](../../evidence/palw/testnet12-join-20261213.json)

## 12月17日時点の候補計画

**12月17日の通常更新候補は `7ad4e4638` です。** [公開4台の選択DAA 31,460](../../evidence/palw/testnet12-fence-30835-rc1/selected-31460.json) を起点に、31,560 通過後の切り替えを予定しています。Linux配布物の検査と復元準備が条件です。MAD2初回登録は別途発効が必要です。既存DBを削除しないでください。

### 12月16日の候補

**12月16日に通常更新用の候補 `d423c70c4` を固定しました。公開4台での切り替えは未実施です。** DAA 30,835 はソース固定の基準です。既存の合意規則と原期限を維持します。[公開前の確認項目](../../maintenance/testnet12-release-checks-1216.md)

この候補はヘッダー証明を最大8 MiBのページに分けて取得します。送信側と受信側の両方が対応している必要があります。従来の一括応答が320 MiBを超える場合、片側の更新だけでは初回同期できません。隔離試験では[合成データ542,266,130バイトの往復と実ノード37ページの転送](../../evidence/palw/testnet12-fence-30835-rc1/join-1216.json)を確認しました。実ノードで使った保存履歴は旧上限より小さく、公開ネットワークでの新規参加は引き続き未確認です。

### 12月13日時点の検討記録

当時の候補 DAA 29,413 は4台共通の virtual DAA 29,213 に200を加えた値です。この高さに遡って発効しません。

[12月13日 17:13 JST の4台観測](../../evidence/palw/testnet12-staged-preflight-29226.json)で選択DAA 29,226、Blue 120,186 が一致しました。初回復旧・現任の引き継ぎは未成立です。MAD2 は旧受付終端 28,714 を越え、委員会が未登録です。候補席の存在だけでは登録・選出・投票は成立しません。

[同日18:19 JST の再確認](../../evidence/palw/testnet12-staged-preflight-29250.json)でも4台は選択DAA 29,250、Blue 120,261 で一致しました。発効条件は引き続き未成立です。[Miner の POSITION 配分](../../getting-started/mining.md#採掘報酬の受け取り)は新契約の仕様で、今回の観測で実配分は確認していません。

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
