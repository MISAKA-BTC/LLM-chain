# 公開モデル認可・資本割当・決済の変更一覧

基点は `pre@873b49727`。署名対象、取引順序、支出候補、公開設定の採択項目は[SmolLM2 の取引・採択資料](palw-testnet-mad2.md)を参照。

## 追加・拡張した試験ケース

| 対象 | ソースに記述した判定 |
| --- | --- |
| MAD2 と公開設定 | 発効前、証拠期間・役務条件の欠落、発効 DAA 不一致を拒否。plan・署名用途・役務世代を選択枝に結合する。 |
| SmolLM2 | 保存済み opening から root と登録者の署名対象を再計算する。提案の凍結 authority がない場合、異なる carrier、NO に基づく初回資本割当を拒否する。 |
| 委員登録の費用 | 初期登録と別予算の担保同意を同じブロックで搬送する。確保した入力・署名済み取引・選択子での一回受付を照合する。 |
| 一般モデルの有償受付 | mainnet の genesis で指定した TB1 capacity、target、PANEL を使う。設定欠落、発効前、異なる genesis の登録・提出を区別する。 |
| 市場・資本 | 旧市場の初回書込み前に残る未決 escrow、候補 DAA の受賞原資、資金候補と配分全体の一致、burn-pause を確認する。資本の受付・seasoning・epoch 反映で snapshot、carriage と巻戻し・再適用を照合する。 |
| POSITION | curve 在庫と reserve の裏付けを照合し、購入額と手数料に等しい入力から、釣銭なしの注文を生成する。 |

既発行 MOE3PAY1 の未使用残額・元 outpoint・期限・未決役務の回帰には、既存の [MOE3 決済試験](../../consensus/core/src/palw_state_v2/moe3_award/debit_tests.rs)も使用する。今回の確認範囲は静的な構文、差分、参照資料の照合。コンパイル、実行試験、ノードの restart・reorg・IBD は未実施。

## 追加・変更・削除ファイル

ファイル単位の削除は 0 件。現行公開経路から除いた分岐には、固定モデル・私設 profile による新規受付制限と、SmolLM2 の監査時に提案開始後の authority で欠落行を補う処理がある。旧契約の履歴読み取り・未決精算は元の発行条件を使う。

| 操作 | リポジトリ内のパス |
| --- | --- |
| 変更 | [consensus/core/src/config/params.rs](../../consensus/core/src/config/params.rs) |
| 変更 | [consensus/core/src/config/params/current_protocol_config_tests.rs](../../consensus/core/src/config/params/current_protocol_config_tests.rs) |
| 変更 | [consensus/core/src/config/params/identity.rs](../../consensus/core/src/config/params/identity.rs) |
| 変更 | [consensus/core/src/fork_id_v1.rs](../../consensus/core/src/fork_id_v1.rs) |
| 変更 | [consensus/core/src/palw_state_v2/bmr1/model_service.rs](../../consensus/core/src/palw_state_v2/bmr1/model_service.rs) |
| 変更 | [consensus/core/src/palw_state_v2/common_admission.rs](../../consensus/core/src/palw_state_v2/common_admission.rs) |
| 変更 | [consensus/core/src/palw_state_v2/moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs) |
| 変更 | [consensus/core/src/palw_state_v2/moe3_migration.rs](../../consensus/core/src/palw_state_v2/moe3_migration.rs) |
| 変更 | [consensus/core/src/palw_state_v2/tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) |
| 変更 | [consensus/core/src/palw_state_v2/tests/bond_budget_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/bond_budget_fold_v1.rs) |
| 変更 | [consensus/core/src/palw_state_v2/tests/tir_fp_lane_v1.rs](../../consensus/core/src/palw_state_v2/tests/tir_fp_lane_v1.rs) |
| 変更 | [consensus/core/src/palw_tb1.rs](../../consensus/core/src/palw_tb1.rs) |
| 変更 | [consensus/core/src/palw_tb1/bootstrap.rs](../../consensus/core/src/palw_tb1/bootstrap.rs) |
| 変更 | [consensus/core/src/palw_tb1/common_rebootstrap.rs](../../consensus/core/src/palw_tb1/common_rebootstrap.rs) |
| 変更 | [consensus/core/src/palw_tb1/mad2_admission/registration.rs](../../consensus/core/src/palw_tb1/mad2_admission/registration.rs) |
| 変更 | [consensus/core/src/palw_tb1/mad2_admission/retirement.rs](../../consensus/core/src/palw_tb1/mad2_admission/retirement.rs) |
| 変更 | [consensus/core/src/palw_tb1/mad2_authority.rs](../../consensus/core/src/palw_tb1/mad2_authority.rs) |
| 変更 | [consensus/core/src/palw_tb1/mad2_profile.rs](../../consensus/core/src/palw_tb1/mad2_profile.rs) |
| 変更 | [consensus/core/src/palw_tb1/moe2_exec_close.rs](../../consensus/core/src/palw_tb1/moe2_exec_close.rs) |
| 追加 | [consensus/core/src/palw_tb1/paid_profile.rs](../../consensus/core/src/palw_tb1/paid_profile.rs) |
| 変更 | [consensus/core/src/palw_tb1/panel_policy.rs](../../consensus/core/src/palw_tb1/panel_policy.rs) |
| 変更 | [consensus/core/src/palw_tb1/stage_capacity.rs](../../consensus/core/src/palw_tb1/stage_capacity.rs) |
| 変更 | [consensus/core/src/palw_tb1/winner_capacity.rs](../../consensus/core/src/palw_tb1/winner_capacity.rs) |
| 変更 | [consensus/core/src/palw_user_status_v1.rs](../../consensus/core/src/palw_user_status_v1.rs) |
| 変更 | [consensus/src/consensus/mod.rs](../../consensus/src/consensus/mod.rs) |
| 変更 | [consensus/src/pipeline/virtual_processor/private_tb1_close.rs](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs) |
| 変更 | [consensus/src/pipeline/virtual_processor/processor/palw.rs](../../consensus/src/pipeline/virtual_processor/processor/palw.rs) |
| 変更 | [consensus/src/pipeline/virtual_processor/processor/palw_accept.rs](../../consensus/src/pipeline/virtual_processor/processor/palw_accept.rs) |
| 変更 | [consensus/src/pipeline/virtual_processor/utxo_validation.rs](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) |
| 追加 | [docs/devnet/palw-public-model-changes.md](../../docs/devnet/palw-public-model-changes.md) |
| 変更 | [docs/devnet/palw-testnet-mad2.md](../../docs/devnet/palw-testnet-mad2.md) |
| 変更 | [docs/devnet/palw-testnet-spec-audit.md](../../docs/devnet/palw-testnet-spec-audit.md) |
| 変更 | [kaspad/examples/tb1-ready-fixture/paid_qf1.rs](../../kaspad/examples/tb1-ready-fixture/paid_qf1.rs) |
| 変更 | [kaspad/src/palw_heartbeat_miner.rs](../../kaspad/src/palw_heartbeat_miner.rs) |
| 変更 | [kaspad/src/palw_heartbeat_miner/local_mad2.rs](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs) |
| 変更 | [kaspad/src/palw_producer.rs](../../kaspad/src/palw_producer.rs) |
| 変更 | [kaspad/src/palw_tb1_holder/successor_exchange.rs](../../kaspad/src/palw_tb1_holder/successor_exchange.rs) |
| 変更 | [misaka/apps/cli/src/mad2_enrollment.rs](../../misaka/apps/cli/src/mad2_enrollment.rs) |
| 追加 | [misaka/apps/cli/src/mad2_enrollment/service.rs](../../misaka/apps/cli/src/mad2_enrollment/service.rs) |
| 変更 | [misaka/apps/cli/src/mad2_vote.rs](../../misaka/apps/cli/src/mad2_vote.rs) |
| 変更 | [misaka/apps/cli/src/main.rs](../../misaka/apps/cli/src/main.rs) |
| 変更 | [misaka/apps/cli/src/paid_hex64.rs](../../misaka/apps/cli/src/paid_hex64.rs) |
| 変更 | [misaka/apps/cli/src/paid_registration.rs](../../misaka/apps/cli/src/paid_registration.rs) |
| 変更 | [misaka/apps/cli/src/paid_submission.rs](../../misaka/apps/cli/src/paid_submission.rs) |
| 追加 | [misaka/apps/cli/src/paid_submission/binding.rs](../../misaka/apps/cli/src/paid_submission/binding.rs) |
| 追加 | [misaka/apps/cli/src/paid_submission/capital.rs](../../misaka/apps/cli/src/paid_submission/capital.rs) |
| 変更 | [misaka/apps/cli/src/palw_position.rs](../../misaka/apps/cli/src/palw_position.rs) |
| 変更 | [misaka/palw/remote/src/tb1_exposure/holder_key.rs](../../misaka/palw/remote/src/tb1_exposure/holder_key.rs) |
| 変更 | [misaka/palw/remote/src/tb1_exposure/recovery_authorization.rs](../../misaka/palw/remote/src/tb1_exposure/recovery_authorization.rs) |
| 変更 | [misaka/palw/remote/src/tb1_exposure/recovery_review.rs](../../misaka/palw/remote/src/tb1_exposure/recovery_review.rs) |
| 変更 | [misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/release.rs](../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/release.rs) |
| 変更 | [misaka/palw/sdk/src/moe3_position.rs](../../misaka/palw/sdk/src/moe3_position.rs) |
| 変更 | [rpc/service/src/service.rs](../../rpc/service/src/service.rs) |
| 変更 | [scripts/ops/smol_admission_carriers.py](../../scripts/ops/smol_admission_carriers.py) |
| 変更 | [scripts/ops/smol_fee_budget.py](../../scripts/ops/smol_fee_budget.py) |
| 変更 | [scripts/ops/test_smol_admission_carriers.py](../../scripts/ops/test_smol_admission_carriers.py) |
| 変更 | [scripts/ops/test_smol_fee_budget.py](../../scripts/ops/test_smol_fee_budget.py) |
