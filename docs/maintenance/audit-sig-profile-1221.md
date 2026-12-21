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

## 選択親の全UTXO照合を追加

[隔離V1](../rfc/proposals/RFC-T12-PQ-Precut-Inventory-V1.ja.md) の通常P2PKH範囲では、以前は呼出側が渡した対象行に欠落があっても、独立に読んだUTXO commitmentが合えば処理を継続できた。今回の変更で `CheckedFence::reconcile_native_precut` は `NativeScopeV1` を必須にした。部分的な行リストを受け取る関数はモジュール内部に限定した。

1. `Consensus::t12_pq_native_scope_at_tip_v1` は起動処理前の旧T12 archival DBを対象とする。公開ノードのブロック受理時には走査しない。ヘッダの再計算、selected tip、DAA、Blue、PALW root、実行済みmultiset、GC2有効時の適用親、読取前後の公開世代を照合する。
2. `NativeScopeV1::from_virtual` はvirtual追加分が実際に同一内容で存在することを確認して除外し、消費分を元に戻す。置換行は旧行を一度だけ入れる。親DAAでの方式で全出力から再計算し、ヘッダと照合する。対象外のcoinbaseや別scriptもこの照合に含む。
3. 計測はvirtual追加分に比例する作業領域で行う。保持モードは呼出側のローカル件数上限を超えたら全体を失敗させる。件数上限による切捨てはしない。保持した非coinbaseの通常ML-DSA-87 P2PKH出力は元の同意・拘束・受取資格の検査を通し、移行分と凍結分の合計と件数を照合する。計測結果だけでは空集合の場合も移行に使えない。

### 親担当向け検査

- 既存 `t12-market-close` example の先頭に `--native-scope` を付け、既存の停止済み読取専用アーカイブ上の未使用overlay、旧T12設定、独立に固定したpinを指定する。計測は旧市場の履歴監査とは別に行う。通常の引数は従来どおり旧市場監査のみを行う。
- そのJSONを `testnet12_pq_prepare.py --directory CAPTURE --post-directory POST --native-scope-report REPORT` に渡す。選択子で認証した同じ親の資料と照合する。件数・最小単位総額から個別同意、所有者、登録、原資の未拘束、全資産の保全を推定しない。
- `kaspa-consensus-core` の `precut_scope_` 2件、`precut_native_consent_and_frozen_balance`、`pq_fence_checks_the_restored_parent_and_never_relabels_unpaid_assets` と、ノード・exampleの型検査、停止済みDBでの読取・ピーク計測を一括検証する。Rust側は構文確認のみ。Python の `test_testnet12_pq*.py` は45件合格。CLI検査は合成資料を使用。

未接続の権利reader、元の契約拘束と認可、同意の通常搬送・保存、EVMを含む全資産の合成、再編・両IBD、公開承認は引き続き必要。旧方式の支出条件、公開Fence、通常のFalcon発効条件に変更はない。

## 選択状態を復元する際のFalcon登録と凍結記録

基点 `752c85aa8a`。従来の復元では、行の構造、ownerと口座世代を照合しても、初回の登録開始時刻、suite、方針世代が実際の設定に合うかを検査していなかった。登録の実行時と支出受付時の検証は引き続き必要である。

- [起動・取込の共通検査](../../consensus/src/pipeline/virtual_processor/processor/palw_accept.rs) で選択状態の検査後に [登録行](../../consensus/core/src/pq_accounts/falcon.rs) と [復旧名簿](../../consensus/core/src/pq_accounts.rs) を照合する。対象は独立に固定した初回Falcon設定に限る。通常の再編ステップ、ブロック生成、各注文の処理に全登録走査を足さない。
- T12の切替済み状態は元の受領行、凍結済み権利と契約のアドレス占有も再確認する。既存口座の世代交代後は旧鍵の行を保持し、通常支出で使えないことを確認する。緊急凍結は署名対象の親・名簿・復旧世代・発効点から決定値を再計算する。元の署名と親の帰属は認証済み履歴で確認する必要がある。
- 新規の有償隔離網は `private-integration-config` で同じ登録行検査を使い、genesis由来のnetworkとT12移行受領行の混入を確認する。従来のnative専用設定、旧口座の復号、発効DAA、全署名条件は維持する。
- 親担当の次回core回帰には `t12_restored_registry_binds_the_original_schedule_and_recovery_roster`、`paid_falcon_restore_requires_the_same_kernel_network_and_no_public_receipt`、`devnet_dual_authorization_to_falcon_carriage_and_rollback`、`pq_fence_checks_the_restored_parent_and_never_relabels_unpaid_assets` を含める。ノードの起動と取込は別に試験する。PythonのPQ関連45件は資料検査のみ合格。今回のRust変更は構文読取のみ。T12の公開用目録と発効は引き続き未確定。
