# Testnet12 の切替と合意発効の順序

12月17日 09:29 JST、通常版の切替、MAD2初回登録、PQ専用Fenceの実発効、発効後の公開4台照合までを今回のGoalに含めると決定。公開値・配備・各保有者の同意・署名・支出は未承認。旧RC1への承認を転用しない。QF1はREVIEW_HOLDを維持する。

## 受入条件と確認順

基準は [RFC-0001 §§10–11](../rfc/0001-principles-and-governance.md)、[RFC-0007](../rfc/0007-bft-model-admission.md)、[RFC-0020 §12.7](../rfc/0020-devnet-release-and-migration.md#127)、[公開前確認表](testnet12-release-checks-1216.md)。通常版の目標は再取得したselected DAA＋100。各合意発効では個別に直前親を照合し、別親への読み替え・期限の繰越を禁止する。通常版を切り替えただけでは残りの発効は成立しない。

|工程・基準版|入口と保存先|照合と停止条件|
|---|---|---|
|通常版 72c77186e 検証中|既存DBと固定profile、kaspad・misaka、Wallet・RPC・WASM|両OS、実履歴の復旧、隔離の無人2件、4台の事前保全と資産照合。未合格の間は配備しない|
|MAD2 FirstEnrollmentV1|[初回登録の条件](testnet12-mad2-first-1217.md)、親のtableと境界・登録・世代記録|未登録履歴、現物の役務担保・手数料、本人同意と定足数を確認。4台から有効なYES・採掘可否・実配賦を別々に読む|
|後続規則とPQの設定|ConfigBuilder、CLI wallet、DNS seeder。通常overrideをすべて適用した旧Paramsに承認済み専用記述子のみを追加|MAD2・Court・GC2・Minimal・ROLEのうち導入済みの段階はPQ親までに発効済みであること。既存の履歴IDと発効前の接続を維持。逆順・重複・不完全な組は拒否。各段階での書込ID、発効前後のfork IDと接続判定をfixtureで検査|
|PQ事前登録・全権利|旧規則の正規登録、選択親のUTXO・EVM・PALW、旧市場の履歴、独立名簿、計画・許可コードの原資料|所有者・鍵世代、旧policy、移行・凍結・残債を同じ親で再計算。未同意を凍結保全。原資料欠落・未精算では停止。申告値を実測値として使わない|
|PQ発効と復旧|通常の候補作成とpalw_acceptで同じ親を再検査し、選択枝に発効記録を保存|発効直前・飛び越し・以後、detach、再適用、restart、両IBDでUTXO・EVM・PALW・会計を比較。全消費先の旧新認可、独立復旧、StudioとPQ-I01〜07・PQ-01〜17を確認。公開4台の新規則、同期・合意・採掘認可・基本動作の実測まで未完了|

## 09:33 の独立レビュー

72c77186e は承認済みPQ記述子が空。起動時の validation と境界の read_t12_pq_crossing_inventory がそれぞれ保留する。旧POSITIONの2行と事前移行V1の限定UTXOは全権利の一部。旧市場の精算は受理履歴、返金、売却代金、手数料、次の子の義務まで別に照合する。未決のClaim・Court・bond・報酬の各受益者、原期限、反証権、支払順と準備金を保存する。

公開で必要な目録の対象・順序・正規化・版・欠落扱い、事前登録の資格と記録、復旧対象の世代、計画とpolicyの相互参照を避ける識別手順は確定が必要。現行の個人口座変更は発効後のみ。7席5票のV1は署名だけで595,840 transient Massとなり上限500,000を超える。定足数・上限は変更しない。隔離での[事前移行V1](../rfc/proposals/RFC-T12-PQ-Precut-Inventory-V1.ja.md)・[復旧搬送V2](../rfc/proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)の成功を公開発効の証跡に流用しない。

## 09:41 JST　未発効の設定経路の修正

ConfigBuilder、wallet、DNSシーダー、GC2 Inspectで全入力の適用後に validated_runtime_params を通す。過去の前身構成の組立は別に保つ。公開T12の最終段階に専用規則を追加する形に限定し、MAD2初回、Court、GC2本体、Minimal、ROLE V2のうち既に設定した5種はPQの親までの発効を要求する。旧契約の発効時点や他の個別期限は変更しない。

- Params・scheduleには完全な設定を維持。将来のPQ規則を接続用identityだけから外す。未発効の旧版および他ネットのIDを維持。直接起動時の承認済み設定の欠落は拒否。承認定数は空のまま。目録未接続時の二つの停止点は維持。
- 独立レビューで、発効高さが同じ場合の規則差とREADY交換中の境界通過を追加確認。既存のfork IDと署名の形式を維持し、同高でも完全なParams IDの相違を専用境界で再判定する。接続時、READY受信直後、接続中の再判定はP2P用の仮想DAAを使い、合意発効は従来通り選択親と受理ヘッダーで判定する。将来PQより後の版を追加する際には末尾固定の比較も再設計が必要。
- 試験入口は kaspa-consensus-core の config::params::pq_fence、mad2_first、fork_id_v1、kaspa-p2p-flows の接続再判定、misaka-cli の wallet と public_gc2、misaka-dnsseeder の public_t12_profile。両OSで実行、旧設定の照合、承認済み実親での境界・復元は別々に判定する。10ファイルの構文確認と静的レビューのみ。稼働中のLinux 72c77186eと隔離8台に差分は含まれない。

### 09:45 JST　接続登録時の再照合

fe8ab0da6 の再確認で、READY交換後からHubへの登録までの間に仮想DAAが進む場合を追加。入出両方向で接続一覧から参照可能になった後に、Hubの書込みロックを解放してから規則差を再検査する。重複した生存中の接続を一時的に一覧から外すと既存の再判定が漏れるため、生存中の先着接続を維持する。閉鎖済みの旧接続だけ置換できる。拒否した接続の終了通知を同じイベントループで待たない。kaspa-p2p-lib の registration_recheck で登録後の拒否・除去を送受両側で、重複を受信側で確認する。模擬判定のループバックと実台帳の発効は別試験。
