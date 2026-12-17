# 公開T12で新規Minimal GC2契約を受け付けるdescriptorの導入条件

**2026-12-10採択・公開未発効。** 初版の導入元と継承条件を採択した。実網の前任、既存cycle・I17、発効親を実測して有効なdescriptorを作れるかは未確認。 対象は公開T12の新規Job版2を開始する合意境界である。descriptorの存在による発効は認めず、設計の採択、候補版による回帰、公開有効化の判断を別々に記録する。今回の提案は実網のanchor、DAA、料金、容量、発効日を指定しない。

## 現在の受付境界

[隔離Minimalの実装](../../../consensus/core/src/palw_gc2/minimal_activation_v1.rs)はpaid devnetのisolated P2 manifestを前提に、公開T12 genesis、既存public activation、既存native cycleまたは執行scheduleを明示的に拒否する。[公開T12 GC2 calendar](RFC-Public-T12-GC2-Calendar.ja.md)が定める公開P2のCourt予約とcalendarは、その版で受けた元契約に引き続き適用する。そこで採択済みの幅180をMinimalの600秒周期、6時間窓、役務定数に換算する根拠はない。

## 採択した導入条件と実装手順

1. 公開専用の版・識別domainを設ける。descriptorにはnetwork、genesis、前版public activation IDとbase profile ID、前版params・schedule・identity ID、selected parentのblock・DAA・blue score・native PALW state root、activation DAAを含める。さらにMinimal実行profile、元clock、適格性・経済・容量を含むscheduleとその参照先を規範的な順序で固定する。公開wireは8バイトの `MSKT12M1` に、Borshで従来Minimal v1と同順に符号化したcommonと `prior_public_activation_id: Hash64` をこの順で連結する。公開専用IDは `SHA3-512(b"MISAKA/testnet-12/GC2/minimal-activation/v1" || Borsh body)` とし、magicはIDの入力から除く。descriptorのIDは正規バイトから導出し、配布物のSHA256と別に照合する。
2. 公開パラメータで既定無効とし、採択済みの同一descriptorを指定した場合だけ候補境界を検査する。版、network、前版ID、原時計・寿命・容量の制約、未知field、重複field、不正長、算術overflowを検査する。適格なsource、Courtのnotice・inclusion・filingと資料供給に必要な容量を確保できるかも元条件で検査する。公開有効化時に検査失敗を後続Jobの受理まで先送りしない。
3. 新規受付を開く最初の遷移で、実際のselected parentとそのnative stateに固定値を突合する。4ノードのRPC一致は観測証跡に使う。親違い、前版欠落、窓を越えた遅着、未対応のschedule、起動時点だけで一致する設定では受付を開かない。公開P2 V2、cycle、I17は親までに発効済みとする。親DAAから発効DAAまでの差は当該網のmergeset上限以内とする。正確な発効親の直接の子について `anchor.daa < activation_daa <= child.daa` かつchecked減算で `child.daa - anchor.daa <= 180` を検査する。
4. 受け付けた各Jobに新しい契約ID、元profile、schedule、snapshotと原期限を結び、同一枝で二重導入しない。undoで導入前へ戻し、redo・restart・Pruned/Archival IBDで同一状態と未払額を再現する。旧Job・未決Court・予約・資料・実UTXO・保留報酬・決済frontierは元規則で終端させる。既存の入金・準備金を新契約の初期資金に読み替えない。

## 既に固定された契約条件

| 項目 | 公開契約で維持する条件 |
| --- | --- |
| 仕事と抽選 | 正規ROLE・lease・setupとEXEC登録を経て実推論し、唯一の元Ticketで自然当選したOriginalを受け付ける。600秒は平均の対象であり、各窓の受賞件数に下限を設定しない。[RFC-0004](../0004-fow1-execution-and-ticket.md)・[RFC-0014](../0014-exec-schedule-and-capacity.md) |
| 承認と独立性 | 新規Minimalに限りG14と独立Gate Cの各1席が別々に完全再実行する。Minerを含む3者の既知支配成分、元Bond、モデル能力、Jobの署名済みsnapshotを確認する。両役務の乱数・署名を分離し、元候補順と元期限だけで交代する。同一管理の別鍵を独立席に数えず、候補不足は未成功とする。[RFC-0011](../0011-gate-c-and-consensus-credit.md) |
| 反証と確認 | 両承認による暫定状態、資料供給、実6時間の公開反証、適時申立の裁定、経済成熟と支払いを個別に保存する。未決事件・未履行の資料義務を残して確定せず、後続Workは元の適格条件だけで数える。[RFC-0009](../0009-court-and-claim-final.md)・[RFC-0010](../0010-materials-and-funded-delivery.md)・[RFC-0015](../0015-dag-blocks-and-settlement.md) |
| 資金と発行 | Jobごとの署名済み固定役務料・費用上限を専用の実UTXOで担保し、通常取引の選択枝受理で一回だけ支払う。受賞・経済成熟・I17 creditとMOE3配分は元契約の別処理として照合する。CCUには採択済みの対象profileに対応する規範計数を使う。一般MWA1提案、暗黙の再発行、旧契約の費用転嫁を導入しない。[RFC-0011](../0011-gate-c-and-consensus-credit.md)・[RFC-0013 §10](../0013-model-work-accounting.md)・[RFC-0015](../0015-dag-blocks-and-settlement.md)・[RFC-0016](../0016-position-market-and-rewards.md) |

## 公開P2 V2からの限定移行

| 照合対象 | 初版で受理する入力 |
| --- | --- |
| 前任 | 通常の公開T12で有効な公開P2 V2のactivation ID、base profile IDとParams・schedule・identityの各IDが全件一致すること。P2なし、公開V1、隔離P2、別network・genesis、未知版、既にMinimalを導入した前任を拒否する。 |
| 既存cycle | 前任に導入済みのnative cycleが、descriptorが要求する契約と全フィールドで一致すること。未導入・一部一致・値の書換えを拒否する。既存の起点と周期番号を引き継ぐ。 |
| 既存I17 | 前任が使用するI17 scheduleを正規符号化の全フィールドで照合する。未導入・別schedule・実効境界や版の差を拒否する。既存のcredit、キューと一回消費の記録を引き継ぐ。 |
| 資産・責任 | 旧UTXO・予約・資金拘束・報酬・Courtと資料の原期限・決済frontierを、元の契約IDと保有者に結び付けて維持する。移行自体に払出・出資・mint・burn・再配賦を伴わせない。 |
| 実網での発効 | 公開台帳から前任値・親・資産を採取し、実値を固定した個別descriptorと別途の公開承認を要する。初版の既定は無効。隔離・合成の値は試験入力として識別する。 |

合否のケース番号と観測項目は[RFC-0020](../0020-devnet-release-and-migration.md#public-t12-minimal-transition)に従う。決定の適用範囲は[ADR-0020](../../adr/0020-devnet-activation-and-document-governance.md#public-t12-minimal-transition)に記す。

## 候補に要求する試験

- 固定バイト・IDの独立計算、前版のwireとstate rootの再生、ネットワーク違い、親違い、境界の直前・跨ぎ・遅着、同じ高さの別枝、未知版、容量超過とschedule不一致の拒否を確認する。
- Macでは隔離fixtureの役務・Court・会計・決済・資金再利用と、同一管理の通常登録が候補不足で停止することを検査する。新旧Job混在の世代交代、未決Court・未払料金を含むrestart、reorg、Pruned/Archival IBDで、元契約・原期限・実UTXO・残高・frontierを照合する。
- Testnetには独立operatorが実際に選出・再実行した記録、第三者の公開反証、24時間・7日間の無人運転、長期の自然当選率と資金循環、RFC完全適合の認定を残す。各判定に必要な計測・評価・自動実行はMac段階で用意し、実証未取得を個別に表示する。
