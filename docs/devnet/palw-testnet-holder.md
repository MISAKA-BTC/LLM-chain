# testnet-12 TB1 holder と FOW1 実行条件

## 公開 holder

公開 testnet-12 の network ID と genesis hash の双方を確認し、合意に設定済みの full-protocol fence から plan と PANEL policy を取得する。隔離ネットワークではその genesis の plan を使う。起動時の plan 照合・journal 再開と、選択先端での VSS、Ready、release と資金付き carrier の公開は別々に検査する。fork 高さ、署名 domain、計画の id、選出規則に変更はない。

各 holder は同一の `plan.borsh`、本人の署名鍵、独立した32バイトの `storage.key`、`outbox` を使う。署名鍵は32バイトの `signing.seed` を優先する。展開済み委員会鍵を持つ席は、seedがない場合に同ホストの鍵JSONを `committee-seat.json` として使用できる。開発版のholderはseatIndexと公開鍵をplanのrosterに照合し、ローカルで署名・検証して鍵対の一致を確認する。いずれの鍵ファイルも所有者専用の通常ファイルとする。新規 custody のみ、正規の公開ノードと同じ network 引数で kaspad の `--palw-tb1-enroll-dir=<dir>` を実行する。各席で一回だけ dealer と exposure journal を永続化する。既存 custody は元のまま `--palw-tb1-holder-dir=<dir>` で resume する。使用履歴が不明な identity の custody を再作成しない。

VSS の `vss-peers.json` は roster 順の異なる4個のloopback SocketAddr（portは非zero）。4ホストに分ける場合、各席は自席のloopbackで待受け、小さい席番号から大きい席番号へ接続する6組を転送する。各組は双方向に通信する。各 holder が自分の slot に bind し、認証後に dealer distribution と cross-check を完了する。Ready 等の台帳への包含には、対応する台帳の実際の fee UTXO、ready-fee.seed、上限付き ready-fees.json が必要。後続の公開には preparation、batch/certificate、および PANEL close の資金と policy に一致する material assignment が必要。個別 slot の起動数は Ready 受理数に含めない。

## 初回bootstrap計画の固定窓（期限経過済み）

初回 plan の exchange blue は 107000、Ready blue は 107016。bootstrap.rs の with_published_qualifications は準備の親 blue が 107016、子 blue が 107017、子 DAA が 22950 未満であることを要求する。EXEC close は blue 107100、release DAA の範囲は [22950,23500)。PANEL close は blue 107200、release DAA の範囲は [23000,23600)。同一 selected branch が各条件を満たす必要がある。準備の固定位置を通過して未成立なら、その plan から新しい位置に準備を付け替えることはできない。別 schedule は新しい合意上の plan・round とその移行条件を必要とする。

## 初回bootstrap時の有償モデル実装（履歴）

- RFC-0004 と RFC-0005 の EXEC registration は palw_tb1/exec_registration.rs で識別する。moe2_exec_close.rs の verify_exec_close_with_rules は支払可能な予約を PrivatePaidQf1 の固定 descriptor、inventory、tokenizer、target と、受付・close 両方の common YES、MOE3 市場、checker program に限定する。Qf1BallotIntent、TirByte3、Qf1Local の各分岐は受賞予約を拒否する。
- palw_tb1/qf1_original_carrier.rs は Qf1Local と PrivatePaidQf1 の Original を処理する。登録済み Qwen2.5 A16 8K と SmolLM2 は、この固定の Qwen3 8B identity とは異なる。登録資料を別モデルに読み替えることも、旧 FreePrompt receipt の成功を FOW1 Ticket の実測とすることもできない。
- 登録済み2モデルについて、各 native execution と同じ tokenizer・入力規約・Readout・四 root・局所 checker を結合した有償 profile、同じモデルの G14 完全再実行、公開 Court/Final、正規 Ticket を消費する受賞経路の実証が残る。generic TIR の model_root チェックだけを緩めて有償化してはならない。

## 共通TB1のG14候補集合を閉じる

`mining review-tb1-panel-intake --pinned-block <sink> --exec-close <block>` は鍵や手数料入力を使わず、指定sinkまで適用した選択枝の台帳から、当該EXECで受理済みのOriginalをslot順に返す。`pinnedBlock`、`stateParent`、`execClose`、`closeBlueScore` と各行の `claim`、`originalBlock`、`deadlineDaa` を照合する。この照会の `stateParent` は次のPANEL closeの親となる指定sinkで、そこで受理されたOriginalも含む。ノードに `tb1-common-panel-intake` が必要。照会中にsinkが変わった場合は新しいsinkで取り直す。

資料提供者は受理済みOriginalごとの資料を確保し、台帳のslot順に `claim`、`originalBlock`、`material`（当該資料のcommitment）を持つJSON配列を用意する。`mining prepare-tb1-panel-assignments --pinned-block <sink> --exec-close <block> --materials <json> --provider-seed <path> --output-assignments <carrier>` は、選択枝の受付集合と照合して各行にML-DSA-87で署名する。資料提供者の鍵はその端末に保持する。受付済みの全件が必要で、空配列は受付が空の場合にだけ使用できる。

手数料の支払者は公開carrierを受け取り、`mining fund-tb1-panel-close --pinned-block <sink> --signed-close <carrier> --funding <json> --output-packet <packet>` で元のEXEC close、受付集合、署名、期限と費用入力を再確認する。通常の署名済みpacket送信時にも台帳を読み直す。現在のテンプレートが計画のclose blue scoreに達する前は送信を待ち、通過した場合はその計画を使用できない。収録後に実際のPANEL close receiptと独立PANEL公開を確認する。

送信時にはテンプレートの直接親に審査済みsinkが含まれることと、テンプレートのPALW状態rootがそのsinkの状態commitmentと一致することを確認する。複数親で不一致の場合は現在の選択枝で再照会する。

同じClaimの受付とFinalを照合するには、各ノードで同じ選択ブロックを指定して `mining review-g14-claim --pinned-block <block> --claim <claim> --require-original --final-marker <marker>` を実行する。指定blockはFinalが適用された状態を親に持つ必要がある。`originalAdmissionDaa` はOriginal receiptのblock hashから検証したヘッダーのDAAで、`original.deadlineDaa` はCourt期限。`publicFinalReceipt.finalDaa`、承認block、状態commitmentも4台で照合する。受付ヘッダーを取得できないノードでは受付DAAの照合は未確認となる。
