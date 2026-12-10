# 公開T12で新規Minimal GC2契約を受け付けるdescriptor案

**状態：レビュー案・未採択。** 対象は公開T12の新規Job版2を開始する合意境界である。descriptorの存在による発効は認めず、設計の採択、候補版による回帰、公開有効化の判断を別々に記録する。今回の提案は実網のanchor、DAA、料金、容量、発効日を指定しない。

## 現在の受付境界

[隔離Minimalの実装](../../../consensus/core/src/palw_gc2/minimal_activation_v1.rs)はpaid devnetのisolated P2 manifestを前提に、公開T12 genesis、既存public activation、既存native cycleまたは執行scheduleを明示的に拒否する。[公開T12 GC2 calendar](RFC-Public-T12-GC2-Calendar.ja.md)が定める公開P2のCourt予約とcalendarは、その版で受けた元契約に引き続き適用する。そこで採択済みの幅180をMinimalの600秒周期、6時間窓、役務定数に換算する根拠はない。

## 提案する発効手順

1. 公開専用の版・識別domainを設ける。採択対象にはnetwork、genesis、前版public activation IDとbase profile ID、前版params・schedule・identity ID、selected parentのblock・DAA・blue score・native PALW state root、activation DAAを含める。さらにMinimal実行profile、元clock、適格性・経済・容量を含むscheduleとその参照先を規範的な順序で固定する。版番号、wire tag、フィールド順、整数幅、長さ上限、domain列とIDのtest vectorは実装前に合意する。descriptorのIDは正規バイトから導出し、配布物のSHA256と別に照合する。
2. 公開パラメータで既定無効とし、採択済みの同一descriptorを指定した場合だけ候補境界を検査する。版、network、前版ID、原時計・寿命・容量の制約、未知field、重複field、不正長、算術overflowを検査する。適格なsource、Courtのnotice・inclusion・filingと資料供給に必要な容量を確保できるかも元条件で検査する。公開有効化時に検査失敗を後続Jobの受理まで先送りしない。
3. 新規受付を開く最初の遷移で、実際のselected parentとそのnative stateに固定値を突合する。4ノードのRPC一致は観測証跡に使う。親違い、前版欠落、窓を越えた遅着、未対応のschedule、起動時点だけで一致する設定では受付を開かない。DAAが飛ぶ場合の正確な発効述語と許容上限は採択対象とし、同じ高さの別枝や任意の後日checkpointに振り替えない。
4. 受け付けた各Jobに新しい契約ID、元profile、schedule、snapshotと原期限を結び、同一枝で二重導入しない。undoで導入前へ戻し、redo・restart・Pruned/Archival IBDで同一状態と未払額を再現する。旧Job・未決Court・予約・資料・実UTXO・保留報酬・決済frontierは元規則で終端させる。既存の入金・準備金を新契約の初期資金に読み替えない。

## 既に固定された契約条件

| 項目 | 公開案で維持する条件 |
| --- | --- |
| 仕事と抽選 | 正規ROLE・lease・setupとEXEC登録を経て実推論し、唯一の元Ticketで自然当選したOriginalを受け付ける。600秒は平均の対象であり、各窓の受賞件数に下限を設定しない。[RFC-0004](../0004-fow1-execution-and-ticket.md)・[RFC-0014](../0014-exec-schedule-and-capacity.md) |
| 承認と独立性 | 新規Minimalに限りG14と独立Gate Cの各1席が別々に完全再実行する。Minerを含む3者の既知支配成分、元Bond、モデル能力、Jobの署名済みsnapshotを確認する。両役務の乱数・署名を分離し、元候補順と元期限だけで交代する。同一管理の別鍵を独立席に数えず、候補不足は未成功とする。[RFC-0011](../0011-gate-c-and-consensus-credit.md) |
| 反証と確認 | 両承認による暫定状態、資料供給、実6時間の公開反証、適時申立の裁定、経済成熟と支払いを個別に保存する。未決事件・未履行の資料義務を残して確定せず、後続Workは元の適格条件だけで数える。[RFC-0009](../0009-court-and-claim-final.md)・[RFC-0010](../0010-materials-and-funded-delivery.md)・[RFC-0015](../0015-dag-blocks-and-settlement.md) |
| 資金と発行 | Jobごとの署名済み固定役務料・費用上限を専用の実UTXOで担保し、通常取引の選択枝受理で一回だけ支払う。受賞・経済成熟・I17 creditとMOE3配分は元契約の別処理として照合する。CCUには採択済みの対象profileに対応する規範計数を使う。一般MWA1提案、暗黙の再発行、旧契約の費用転嫁を導入しない。[RFC-0011](../0011-gate-c-and-consensus-credit.md)・[RFC-0013 §10](../0013-model-work-accounting.md)・[RFC-0015](../0015-dag-blocks-and-settlement.md)・[RFC-0016](../0016-position-market-and-rewards.md) |

## 採択に必要な選択と資料

| 決定事項 | 採択案と未決部分 |
| --- | --- |
| 導入元 | 初版を監査済み公開P2 V2の正確な1経路に限定する案を推奨する。他の公開前版も許す場合は、その版ごとに親照合・互換性・資金源・旧債務の遷移を定義する。どの前版が実在するかは公開台帳で採取する。 |
| 既存cycle・I17 schedule | 同じ採択済みclock・scheduleをそのまま引き継げる場合に限定する案を推奨する。未導入時の新設、又は不一致の既存scheduleから移す案には、発効境界、初期値、進行中キュー、二重計上防止とundoの規則がそれぞれ必要となる。前版fingerprintが異なる環境は個別に審査する。 |
| 符号化・公開設定値 | 公開専用のwire/永続形式、activation述語、profile・scheduleの数値と上限、原anchorと各IDを固定する。既存RFCに値がある項目はその版を参照し、それ以外は候補値、単位、実測根拠、安全余裕をレビューする。隔離fixtureの値を公開既定値に昇格させない。実網の受理開始には値を埋めた個別descriptorと別途の公開承認が必要となる。[RFC-0020](../0020-devnet-release-and-migration.md) |

## 採択後に要求する試験

- 固定バイト・IDの独立計算、前版のwireとstate rootの再生、ネットワーク違い、親違い、境界の直前・跨ぎ・遅着、同じ高さの別枝、未知版、容量超過とschedule不一致の拒否を確認する。
- Macでは隔離fixtureの役務・Court・会計・決済・資金再利用と、同一管理の通常登録が候補不足で停止することを検査する。新旧Job混在の世代交代、未決Court・未払料金を含むrestart、reorg、Pruned/Archival IBDで、元契約・原期限・実UTXO・残高・frontierを照合する。
- Testnetには独立operatorが実際に選出・再実行した記録、第三者の公開反証、24時間・7日間の無人運転、長期の自然当選率と資金循環、RFC完全適合の認定を残す。各判定に必要な計測・評価・自動実行はMac段階で用意し、実証未取得を個別に表示する。
