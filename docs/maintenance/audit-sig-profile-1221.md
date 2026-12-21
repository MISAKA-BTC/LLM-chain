# Testnet12 署名・Fence監査記録（2026-12-21）

監査基点は担当2〜6を統合した `85110d375c`。署名用途は [RFC-0001 §10.5.1](../rfc/0001-principles-and-governance.md#evm-falcon-512)、Envelopeは [RFC-0015 §9.2](../rfc/0015-dag-blocks-and-settlement.md#evm-falcon-envelope)、既存台帳の切替は [RFC-0020 §12.7](../rfc/0020-devnet-release-and-migration.md) に従う。

| 経路 | 確認結果 |
|---|---|
| AQS | Rustの方式選択経路を確認できなかった。設計上の不採用は RFC-0001 と ADR-0001 に記載済み。通常の選択は採択済みprofile、操作用途、受付DAAで決まる。 |
| Falcon鍵の登録・交換 | `pq_authority_change` は採択されたLaunchRulesと受付DAAから登録可否を確認する。`register_falcon` は凍結状態、元AccountPolicy、現登録を選択枝から読み、`Registration::verify` で鍵管理の両署名と新鍵の所持署名を要求する。台帳はownerと世代を照合し、旧行は復元できるが別世代の署名権限には使えない。 |
| EVM支出 | `verify_at` と `authorize` は発効点以降、通常口座にFalcon V2を要求する。高保護口座の両署名付きV1は元の用途に限る。V2の形式違い、登録不足、鍵・世代の不一致でV1へ切り替わる経路は確認できなかった。発効前の再生では当該時点の規則を使う。 |
| native署名と履歴 | native専用profileのアダプターはFalconを設定しない。PQ T12の発効前の記録は `consensus_params_id_at_role_cut` が指定する元のParams IDに従う。 |
| PQ移行基準点 | 既存の「導入済み前段をすべて通過した親を使う」検査に、TB1世代、First Lead、モデル権限、バッチ市場、取引手数料のBurn専用化を追加した。設定された各前段の境界より古い選択親は拒否する。 |

## 検証と残件

`pq_inventory_must_be_captured_after_the_model_authority_cut` は、正規のモデル権限Fenceと同じDAAにある選択親を許し、基準点を1つ前へ動かして次のParams IDと記述子を再計算しても拒否する。変更ファイルのRust構文読取と差分検査は合格。Cargo回帰は未実行。

`APPROVED_T12_PQ_FENCE` は空。通常ノードから認証済み選択親の移行・復旧台帳を得る経路も未対応で、`validate_palw_v2` に明示的な停止条件がある。発効には正規台帳での凍結・移行・未精算の照合、復旧の定足数と資源制約の確認、4台合意、reorg・restart・Pruned/Archival IBDを要する。今回の修正で署名形式、既存契約、公開時点は変更していない。
