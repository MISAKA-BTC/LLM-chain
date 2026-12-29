# testnet-12 PALW 仕様・実装の照合

基準は main `f010b24a0276b3219ec3324cc80a8c001664cc84`。ここでは各節に対して確認する実装入口・既存の検査を特定した。実行結果のない行は**候補で未検証**。特にテスト名や旧devnetの報告を testnet-12 の受理・支払い証跡として数えない。原則・規範の優先順位は [PRINCIPLES](../PRINCIPLES.md) に従う。

## 規範からの追跡

各章の先頭に対応する決定記録と実装仕様を示す。複数条件がある節では到達した条件ごとに証跡を残す。受付・適用・支払可能化は別の観測点である。


### 01　設計原則・責務・適用範囲

[ADR-0001](../adr/0001-principles-and-authority.md) · [RFC-0001](../rfc/0001-principles-and-governance.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,7–8 | 権限と成功段階。policy採用・Panel承認・Final・受賞・決済の別々の根拠を採取 | [PRINCIPLES.md](../../docs/PRINCIPLES.md)、[palw_security_certification_v1.rs](../../consensus/core/src/palw_security_certification_v1.rs) | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) |
| 5–6,9 | 全モデルの採用・会計とネットワークidentity。parent・genesis・digestを固定 | [identity.rs](../../consensus/core/src/config/params/identity.rs)、[common_admission.rs](../../consensus/core/src/palw_state_v2/common_admission.rs)、[moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs) | [t12_fleet_identity_247ade1f9.rs](../../consensus/core/tests/t12_fleet_identity_247ade1f9.rs) |

### 02　PALW-TIR・kernel・推論ランタイム

[ADR-0002](../adr/0002-deterministic-kernels-and-runtime.md) · [RFC-0002](../rfc/0002-tensor-ir-kernels-and-runtime.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,10 | 不変artifactとkernel契約、shape、整数演算。Qwen/Smolの登録済みrootとloaderを突合 | [palw_tir_container_v1.rs](../../consensus/core/src/palw_tir_container_v1.rs)、[palw_tir_artifact_v1.rs](../../consensus/core/src/palw_tir_artifact_v1.rs)、[lib.rs](../../misaka/palw/tir/core/src/lib.rs) | [palw_tir_admission.rs](../../consensus/core/tests/palw_tir_admission.rs) |
| 5–9 | GPU/CPU、streaming・RAM上限、traceを同一入力で比較。backend別資源と結果は要実測 | [exec.rs](../../misaka/palw/tir/exec/src/exec.rs)、[exec.rs](../../misaka/palw/tir/gpu/src/exec.rs) | [a16.rs](../../misaka/palw/tir/conformance/tests/a16.rs) |

### 03　Job・tokenizer・決定論的生成

[ADR-0003](../adr/0003-jobs-and-tokenizer-contract.md) · [RFC-0003](../rfc/0003-jobs-tokenizers-and-generation.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–5,7–8 | Job、tokenizer、Stop、prefixを固定し再現。受付後のinput置換とtokenizer欠落を拒否 | [palw_gen_job_v1.rs](../../consensus/core/src/palw_gen_job_v1.rs)、[palw_job_identity.rs](../../consensus/core/src/palw_job_identity.rs)、[tokenizer.rs](../../misaka/palw/base0/src/tokenizer.rs) | [palw_gen_job_vectors.rs](../../consensus/core/tests/palw_gen_job_vectors.rs)、[tb1_qf1_input_court.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_qf1_input_court.rs) |
| 6 | 元入力・予算・再起動の復旧。同じ仕事の追加報酬がないことを照合 | [palw_job_ledger.rs](../../consensus/core/src/palw_job_ledger.rs)、[palw_service_resume_e2e.rs](../../kaspad/src/palw_service_resume_e2e.rs) | [settlement_once_v1.rs](../../consensus/core/src/palw_state_v2/tests/settlement_once_v1.rs) |

### 04　FOW1実行・Readout・Ticket・仕事の一回性

[ADR-0004](../adr/0004-execution-bound-ticket-and-work-identity.md) · [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,6–7,10 | 元実行の四RootとTicket、prefix依存。同じモデル名だけでFOW1採択を推定しない | [terminal.rs](../../consensus/core/src/palw_qf1/terminal.rs)、[qf1_work_carrier.rs](../../consensus/core/src/palw_tb1/qf1_work_carrier.rs)、[fow1_certification.rs](../../misaka/palw/remote/src/tb1_exposure/exec_input/fow1_certification.rs) | [qf1_terminal_records.rs](../../consensus/src/pipeline/virtual_processor/tests/qf1_terminal_records.rs) |
| 5,8–9 | 公開Courtを経たFinal、仕事とattemptの一回消費。同じreceiptを別ブロックで再支払しない | [qf1_terminal_court.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、[moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs) | [settlement_once_v1.rs](../../consensus/core/src/palw_state_v2/tests/settlement_once_v1.rs)、[test_paid_award_evidence.py](../../scripts/drills/tests/test_paid_award_evidence.py) |

### 05　QF1：Qwen3の具体的実行・Readout

[ADR-0005](../adr/0005-qwen3-execution-and-readout.md) · [RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–6,9 | QF1整数Qwen3の対象descriptor、入力、全stepとreadout。Qwen2.5とSmol資材の稼働はQF1全試験を代替しない | [palw_qf1.rs](../../consensus/core/src/palw_qf1.rs)、[readout_chunks.rs](../../consensus/core/src/palw_qf1/readout_chunks.rs)、[readout_check.rs](../../misaka/palw/sdk/src/qf1_local/readout_check.rs) | [tb1_qf1_embedding_fixture.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_qf1_embedding_fixture.rs)、[qf1_streamed_openings.rs](../../consensus/core/tests/qf1_streamed_openings.rs) |
| 7–8,10–12 | 四Root、資料要求、終端Court・BFT障壁、費用。runtime選択と不一致裁定を照合 | [decision_court.rs](../../consensus/core/src/palw_qf1/decision_court.rs)、[qf1_terminal_court.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | [mad2_registered_qf1.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_registered_qf1.rs)、[tb1_qf1_readout_court.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_qf1_readout_court.rs) |

### 06　TB1：用途別乱数・公開・復元

[ADR-0006](../adr/0006-threshold-randomness-and-custody.md) · [RFC-0006](../rfc/0006-tb1-randomness-and-release.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–5,7–8,11–12 | purpose、roster、VSS準備と独立のTB1 share。鍵と署名domain、閾値、部分集合間の値一致 | [bootstrap.rs](../../consensus/core/src/palw_tb1/bootstrap.rs)、[vss_public.rs](../../consensus/core/src/palw_tb1/vss_public.rs)、[reconstruction.rs](../../consensus/core/src/palw_tb1/reconstruction.rs) | [tb1_stable_panel.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_stable_panel.rs) |
| 6,9–10,13 | close前のrelease拒否、再送・reorg、一回性、control容量。選択されたcloseとholder観測を関連付ける | [releases.rs](../../consensus/core/src/palw_tb1/releases.rs)、[release_batch_carrier.rs](../../consensus/core/src/palw_tb1/release_batch_carrier.rs)、[palw_tb1_holder.rs](../../kaspad/src/palw_tb1_holder.rs) | [tb1_holder_finality.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_holder_finality.rs)、[test_tb1_anchor_history.py](../../scripts/drills/tests/test_tb1_anchor_history.py) |

<a id="tb1-succession"></a>
#### 新版の委員交代（2026-12-30 設計採択・未発効）

基準 [c16560f725](https://github.com/MISAKA-BTC/LLM-chain/commit/c16560f725180271266efb8cb8cb5ac14db5f1f5)。以下は既存の照合先。新版の通常経路の実装・実測は未確認。[判断理由](../adr/0006-threshold-randomness-and-custody.md#tb1-succession)・[受入条件](../rfc/0020-devnet-release-and-migration.md#tb1-succession)

| 対象 | 既存入口 | 保存・復元と期待結果 |
|---|---|---|
| [事前準備と順位](../rfc/0006-tb1-randomness-and-release.md#role-candidate-intent) | [候補導出](../../consensus/core/src/palw_tb1/common_role.rs)・[Holder](../../kaspad/src/palw_tb1_holder.rs) | 登録期限、鍵、予備順位と消費位置を再計算し、同じ席順・欠員根拠を再現する |
| [条件付き引継ぎ](../rfc/0006-tb1-randomness-and-release.md#conditional-handover) | [前任認証](../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs) | 計画の3署名と4登録を個別に復元し、本人の登録不足や条件の差替えを拒否する |
| [独立復旧](../rfc/0006-tb1-randomness-and-release.md#independent-recovery) | [選択状態](../../consensus/core/src/palw_state_v2.rs)・[公開資料](../../consensus/core/src/palw_tb1/vss_public.rs) | 競合枝と両IBDで移行消費、予約、未決債務、rootを照合する。有効な復旧根拠がなければ停止する |

### 07　BFTによるモデル追加・採用

[ADR-0007](../adr/0007-bft-only-model-admission.md) · [RFC-0007](../rfc/0007-bft-model-admission.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,6,8–9 | BaseCompatible、承認と登録・市場作成の原子性。authority欠落によるActive fallbackは要追跡 | [registration.rs](../../consensus/core/src/palw_tb1/mad2_admission/registration.rs)、[common_admission.rs](../../consensus/core/src/palw_state_v2/common_admission.rs) | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs)、[mad2_registered_qf1.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_registered_qf1.rs) |
| 5,7 | frozen roster、q YES/NO、期限、stop・解除の独立domain、署名journal永続性と同batch優先順 | [mad2_quorum.rs](../../consensus/core/src/palw_tb1/mad2_quorum.rs)、[mad2_authority.rs](../../consensus/core/src/palw_tb1/mad2_authority.rs)、[control.rs](../../consensus/core/src/palw_tb1/mad2_admission/control.rs) | [tests.rs](../../consensus/core/src/palw_tb1/mad2_admission/tests.rs)、[mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) |

### 08　G14 Panel・完全再実行・肯定承認

[ADR-0008](../adr/0008-one-panel-independent-reexecution.md) · [RFC-0008](../rfc/0008-g14-panel-and-verification.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–3,5–6,9 | producer除外、抽選1席、四Root完全再実行署名。選出とready表示を区別する | [panel_policy.rs](../../consensus/core/src/palw_tb1/panel_policy.rs)、[panel_reply_carrier.rs](../../consensus/core/src/palw_tb1/panel_reply_carrier.rs)、[palw_panel.rs](../../kaspad/src/palw_panel.rs) | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs)、[tb1_stable_panel.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_stable_panel.rs) |
| 4,7–8,10 | 公開反証・資料不足・local fault・期限を区別。任意対話は直接反証の必須前提にしない | [panel_mismatch.rs](../../consensus/core/src/palw_tb1/panel_mismatch.rs)、[qf1_terminal_court.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | [tb1_qf1_decision_court.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_qf1_decision_court.rs)、[g14_model_panel_one_retention_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_retention_v1.rs) |

### 09　Court・単独反証・claim Final

[ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) · [RFC-0009](../rfc/0009-court-and-claim-final.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–8,12–13 | 元claim、優先反証、共有された資料、責任、Final・取消。単独の第三者が元期限内に受理できるか | [palw_court_shared_material_intake_v1.rs](../../consensus/core/src/palw_court_shared_material_intake_v1.rs)、[palw_court_service_release_v1.rs](../../consensus/core/src/palw_court_service_release_v1.rs)、[qf1_terminal_court.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | [qf1_terminal_records.rs](../../consensus/src/pipeline/virtual_processor/tests/qf1_terminal_records.rs)、[qf1_material_process.rs](../../consensus/src/pipeline/virtual_processor/tests/qf1_material_process.rs) |
| 9–11 | Courtの空き・既予約・原時計を先端別に照合。§11の直列時計は提案 | [palw_court_capacity_v1.rs](../../consensus/core/src/palw_court_capacity_v1.rs)、[palw_court_duty_clock_v1.rs](../../consensus/core/src/palw_court_duty_clock_v1.rs)、[court_deadline_workspace_v2.rs](../../consensus/core/src/palw_state_v2/court_deadline_workspace_v2.rs) | [g14_court_capacity.rs](../../consensus/core/tests/g14_court_capacity.rs)、[court_capacity_workspace_v2.rs](../../consensus/core/src/palw_state_v2/tests/court_capacity_workspace_v2.rs) |

### 10　モデル資料・共有供給・有限資金契約

[ADR-0010](../adr/0010-public-materials-and-funded-service.md) · [RFC-0010](../rfc/0010-materials-and-funded-delivery.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–7,10 | モデル資材とper-claim保持、費用・期限・第三者供給。失敗時の責任主体と再取得元を記録 | [palw_tir_public_carriage_v1.rs](../../consensus/core/src/palw_tir_public_carriage_v1.rs)、[palw_court_paid_ingress_v1.rs](../../consensus/core/src/palw_court_paid_ingress_v1.rs)、[palw_court_funding_preflight_v1.rs](../../consensus/core/src/palw_court_funding_preflight_v1.rs) | [qf1_material_process.rs](../../consensus/src/pipeline/virtual_processor/tests/qf1_material_process.rs)、[tb1_s3_retained_claim_material.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_s3_retained_claim_material.rs) |
| 8–9 | 役務の正規署名、元資金予約・支払い・refund。採択契約と未割当のwire/数値候補を分離し、custody・部分精算を検査 | [positive_assignment_funds.rs](../../consensus/core/src/palw_state_v2/positive_assignment_funds.rs)、[funded_escrow.rs](../../consensus/core/src/palw_state_v2/funded_escrow.rs)、[funding_relay.rs](../../consensus/src/model/stores/palw_state_v2/funding_relay.rs) | [protected_original_service_v1.rs](../../consensus/core/src/palw_state_v2/tests/protected_original_service_v1.rs)、[private_palw_journal.rs](../../database/tests/private_palw_journal.rs) |

### 11　G14・公開Courtによる合意credit

[ADR-0011](../adr/0011-independent-gate-c-certification.md) · [RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–5 | 新claimの1席G14＋公開Court、旧claimの独立Gate Cと原期限。生成時契約を基準に拒否/再生を比較 | [palw_security_certification_v1.rs](../../consensus/core/src/palw_security_certification_v1.rs)、[qf1_terminal_court.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | [g14_model_panel_one_retention_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_retention_v1.rs)、[tb1_audit_legacy_work.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_audit_legacy_work.rs) |

### 12　用途別bond・予算・Court slash

[ADR-0012](../adr/0012-role-bonds-budgets-and-slashing.md) · [RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,7–8 | 役割別bond・資本予約、期間上限・一回性・reorg。各lotと実UTXOを照合 | [palw_bond_budget_v1.rs](../../consensus/core/src/palw_bond_budget_v1.rs)、[palw_bond_budget_fold_v1.rs](../../consensus/core/src/palw_bond_budget_fold_v1.rs)、[funded_escrow.rs](../../consensus/core/src/palw_state_v2/funded_escrow.rs) | [palw_bond_budget_e2e.rs](../../consensus/core/tests/palw_bond_budget_e2e.rs)、[settlement_liability_v1.rs](../../consensus/core/src/palw_state_v2/tests/settlement_liability_v1.rs) |
| 5–6,9–10 | 個別Courtの実回収49/51、廃止100%と検証bond保護。§9のaccount下限は提案 | [palw_bmr1.rs](../../consensus/core/src/palw_bmr1.rs)、[bmr1.rs](../../consensus/core/src/palw_state_v2/bmr1.rs)、[palw_bond_budget_fold_v1.rs](../../consensus/core/src/palw_bond_budget_fold_v1.rs) | [test_rfc12_retirement_reconciliation.py](../../scripts/drills/tests/test_rfc12_retirement_reconciliation.py) |

### 13　MWA1：モデル別仕事量・報酬原資

[ADR-0013](../adr/0013-model-work-accounting.md) · [RFC-0013](../rfc/0013-model-work-accounting.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–9 | MWA1は提案。meter/資源計測の共通部品は使用可能。提案の係数・600秒値を一律の合否に使わない | [palw_canonical_work_v1.rs](../../consensus/core/src/palw_canonical_work_v1.rs) | [0013-model-work-accounting.md](../../docs/rfc/0013-model-work-accounting.md) |

### 14　EXEC credit・schedule・共通容量・難易度

[ADR-0014](../adr/0014-exec-capacity-and-consensus-clock.md) · [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,7–8 | EXECの事前close・発行/消費、制御carrierと共通時計。600秒は目標として実測 | [palw_exec_v2_fold.rs](../../consensus/core/src/palw_exec_v2_fold.rs)、[exec_close_carrier.rs](../../consensus/core/src/palw_tb1/exec_close_carrier.rs)、[palw_exec_work_plan_v1.rs](../../consensus/core/src/palw_exec_work_plan_v1.rs) | [t12_exec_v2_carriage.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_exec_v2_carriage.rs)、[tb1_exec_input.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_exec_input.rs) |
| 5–6,9（双方） | Court/control保護とmass、負荷・受付難易度と経過。予約枯渇・epoch配分を別々に測る | [palw_court_capacity_fold_v1.rs](../../consensus/core/src/palw_court_capacity_fold_v1.rs)、[palw_exec_v2_verify.rs](../../consensus/core/src/palw_exec_v2_verify.rs)、[palw_heartbeat_miner.rs](../../kaspad/src/palw_heartbeat_miner.rs) | [exec_v2_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/exec_v2_fold_v1.rs)、[g14_court_capacity.rs](../../consensus/core/tests/g14_court_capacity.rs) |

### 15　DAG・PALWブロック・台帳決済

[ADR-0015](../adr/0015-dag-awards-and-settlement.md) · [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–6,8,10 | 受賞権利・予算・同一選択親、DAG伝播、一回消費、後続frontier・reorg。証跡は4台のhashとroot | [moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs)、[utxo_validation.rs](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)、[palw_security_certification_v1.rs](../../consensus/core/src/palw_security_certification_v1.rs) | [settlement_once_v1.rs](../../consensus/core/src/palw_state_v2/tests/settlement_once_v1.rs)、[test_t12_paid_final.py](../../scripts/drills/tests/test_t12_paid_final.py) |
| 7,9 | EVM/native選択枝、8/18桁、reserveとbridge原資。別のEVM表示からnative決済を推定しない | [withdraw.rs](../../misaka/evm/core/src/withdraw.rs)、[utxo_validation.rs](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) | [evm_bridge_ledger_is_t12_only.rs](../../consensus/core/tests/evm_bridge_ledger_is_t12_only.rs)、[accepted_market_replay_tests_v2.rs](../../misaka/evm/core/src/accepted_market_replay_tests_v2.rs) |

### 16　MOE3：POSITION市場・報酬・永久流動性

[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md) · [RFC-0016](../rfc/0016-position-market-and-rewards.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–5,7–8 | 共通係数1、市場を一回初期化。CからBFT・Panel・永久LP・POSITION購入を整数分割 | [common_admission.rs](../../consensus/core/src/palw_state_v2/common_admission.rs)、[moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs)、[moe3.rs](../../consensus/core/src/palw_model_market_v1/moe3.rs) | [check_moe3_award.py](../../scripts/drills/check_moe3_award.py)、[mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) |
| 6,9–10 | MOE3AM01 buy/sell、5% burnと該当時1%、reserve・在庫・wallet・pending payout/refundを前後照合 | [moe3_order.rs](../../consensus/core/src/palw_state_v2/moe3_order.rs)、[trade.rs](../../consensus/core/src/palw_model_market_v1/moe3/trade.rs)、[utxo_validation.rs](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) |

### 17　モデル停止・解除・BMR1恒久廃止

[ADR-0017](../adr/0017-model-control-and-retirement.md) · [RFC-0017](../rfc/0017-model-stop-and-retirement.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–7,10 | review、個別stop/解除・pause、恒久廃止。元のLP、未確定報酬、登録/採掘lotだけが対象 | [common_admission.rs](../../consensus/core/src/palw_state_v2/common_admission.rs)、[bmr1.rs](../../consensus/core/src/palw_state_v2/bmr1.rs)、[retirement.rs](../../consensus/core/src/palw_tb1/mad2_admission/retirement.rs) | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs)、[test_paid_retirement_funding.py](../../scripts/drills/tests/test_paid_retirement_funding.py) |
| 8–9 | 100%burn receipt、UNDO/REDO、検証bond、再起動、IBDを同一root・総額で照合 | [bmr1.rs](../../consensus/core/src/palw_state_v2/bmr1.rs)、[palw_bmr1.rs](../../consensus/core/src/palw_bmr1.rs) | [paid_model_retirement.py](../../scripts/drills/paid_model_retirement.py)、[test_rfc12_retirement_reconciliation.py](../../scripts/drills/tests/test_rfc12_retirement_reconciliation.py) |

### 18　状態保存・pruning・IBD

[ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md) · [RFC-0018](../rfc/0018-storage-pruning-and-ibd.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–5,9–10 | 保持資料・UTXOとPALW root、bounded row stream/checkpoint、世代・snapshot復旧。§3の一般row accessは提案 | [palw_state_v2](../../consensus/src/model/stores/palw_state_v2)、[pruning.rs](../../consensus/core/src/pruning.rs)、[palw_verified_resync.rs](../../kaspad/src/palw_verified_resync.rs) | [pruning_snapshot_readiness_v1.rs](../../consensus/src/pipeline/virtual_processor/tests/pruning_snapshot_readiness_v1.rs)、[rfc37_native_row_roundtrip_v1.rs](../../consensus/core/src/palw_state_v2/tests/rfc37_native_row_roundtrip_v1.rs) |
| 6–8 | GC、署名journal、現存case期限、資源上限。圧縮・再起動・複数GC後に再同期して照合 | [palw_retention.rs](../../kaspad/src/palw_retention.rs)、[palw_positive_recovery.rs](../../database/src/palw_positive_recovery.rs) | [check_pruned_retention_cycles.py](../../scripts/drills/check_pruned_retention_cycles.py)、[private_palw_journal.rs](../../database/tests/private_palw_journal.rs) |

### 19　Studio・Miner・RPC・原因診断

[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md) · [RFC-0019](../rfc/0019-clients-rpc-and-diagnostics.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–4,9–10 | RPC/Studioのcause。seat表示、budget、各receiptとselected rootを個別のprofileに結び付ける | [service.rs](../../rpc/service/src/service.rs)、[palw_lane_view.rs](../../rpc/service/src/palw_lane_view.rs)、[palw_panel_view_v1.rs](../../consensus/core/src/palw_panel_view_v1.rs) | [panel_room_held_reason_names_the_window_verdict.rs](../../consensus/core/tests/panel_room_held_reason_names_the_window_verdict.rs) |
| 5–7 | 失敗時の冪等再送/復旧、全peer同一hashの観測。RPC欠落・一時停止・不成立を区別 | [palw_verified_resync.rs](../../kaspad/src/palw_verified_resync.rs)、[service.rs](../../rpc/service/src/service.rs) | [g14r_socket_rpc.rs](../../consensus/src/pipeline/virtual_processor/tests/g14r_socket_rpc.rs)、[test_paid_peer_rpc.py](../../scripts/drills/tests/test_paid_peer_rpc.py) |

### 20　ローカルdevnet・公開条件・移行

[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md) · [RFC-0020](../rfc/0020-devnet-release-and-migration.md)

| RFC節 | 要件と確認条件 | 実装・入口 | 関連検査・根拠 |
|---|---|---|---|
| 1–6,9 | 短窓隔離検証・資源予算、通常testnetの実Claim→売却の同一ID追跡。後発検証可能性も記録 | [paid_live_launch.py](../../scripts/drills/paid_live_launch.py)、[collect_paid_launch_evidence.py](../../scripts/drills/collect_paid_launch_evidence.py) | [verify_stopped_paid_launch.py](../../scripts/drills/verify_stopped_paid_launch.py)、[test_verify_stopped_paid_launch.py](../../scripts/drills/tests/test_verify_stopped_paid_launch.py) |
| 7–8 | ネットワーク別activation、commit/digestの対応と正式公開の別承認 | [params.rs](../../consensus/core/src/config/params.rs)、[PRINCIPLES.md](../../docs/PRINCIPLES.md) | [t12_fleet_identity_247ade1f9.rs](../../consensus/core/tests/t12_fleet_identity_247ade1f9.rs) |

## 優先して突合する到達条件

| 分類 | 基準mainで確認した分岐 | 検証・削除の条件 |
|---|---|---|
| 未確定・モデル認可 | `common_model_authorized` は停止を調べた後、承認決定、genesis rootの順に照合する。最後に「MAD2 authority行が存在せずclassがActive」で成功する分岐がある。TB1 planの設定と、選択台帳へのMAD2 authorityの登録は別である。 | 同一選択親のauthority行とモデルごとの承認/認証済みgenesis来歴を照合する。新規claimの入口と旧claim精算の呼出しを分ける。行欠落を自動承認にしない。登録済みQwen/Smolを再登録して回避しない。[認可述語](../../consensus/core/src/palw_state_v2/common_admission.rs)・[台帳参照](../../consensus/src/consensus/mod.rs) |
| 現行・表示の不一致 | `getPalwModel` はregistry由来の `required_ready_seats` を優先する。一方、`palw_panel_view_v1` はModelOne時に同じ名称のフィールドに0を返す。旧registryにはready数や継続epochによる状態遷移がある。 | 新規受付拒否を実際に返した関数とprofileを特定する。7という数字を抽選席数や必要な追加参加者数とみなさない。同じ親で配分枠・Courtの予約/上限・座席のoperator/bond適格性を分けて記録する。[RPC](../../rpc/service/src/service.rs)・[Panel view](../../consensus/core/src/palw_panel_view_v1.rs)・[Registry](../../consensus/core/src/palw_model_registry_v1.rs) |
| 未確定・TB1の常駐実務 | 公開fenceからplan IDを取得できるが、`ConfiguredHolder::open` はprivate bootstrap planの存在を要求する。RPCの `tb1-committee` のsize=4、f=1は固定値。 | 実登録済みroster、holderの配置、当該closeの署名share・release受理を確認する。設定されたplan IDと証明書発行を区別する。[設定](../../consensus/core/src/config/params.rs)・[起動](../../kaspad/src/daemon.rs)・[worker](../../kaspad/src/palw_tb1_holder.rs) |
| 通常受賞の原資指定 | CLI の `moe3-source-template` が同じ selected parent の Original と予約を照合して要求を作る。公開 producer は `MISAKA_MOE3_SOURCE_REQUEST` で読み、RPC は候補 DAA の共通認可と source 契約を照合する。既存 testnet-12 設定も使用できる。 | `paid_hex64::Operation::Award` が受賞用3取引を生成し、`paid_submission` が提出前に選択枝を再照合する。公開実行・実決済は未確認。[producer](../../kaspad/src/palw_producer.rs)・[RPC](../../rpc/service/src/service.rs)・[CLI](../../misaka/apps/cli/src/paid_submission.rs) |
| 廃止対象・旧DNS/BFT | 旧stake/finalityの署名codecとsubsidy splitなどが同じDNSモジュールにある。モデルBFTの権限・domainはMAD2にある。 | 新規投票/anchor/veto/workerの入口・配備profileとP2P受理を個別調査。旧ブロックの金額・root再現に必要なsplitとdecoderは履歴互換、共通署名は共通部品。同一クレート一括削除は不可。[DNS](../../consensus/core/src/dns_finality.rs)・[UTXO検証](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) |
| 履歴互換・Gate Cおよび旧Panel | 古い認証行、未決claim、既存frontierは従前契約のFinal/精算とreorg再生に用いる。ModelOne判定には受付時DAAを使う。LegacyFusedLeafという名称のroute判定も現在の受付関数から参照される。 | 表の表示名による削除を避け、原契約別に新規生成/受理拒否と履歴再生を組にして試験する。互換readerは対象履歴をIBDやreorgが要求する限り必要。[gate](../../consensus/core/src/palw_g14_gates_v1.rs)・[認証](../../consensus/core/src/palw_security_certification_v1.rs) |
| 共通部品・旧市場/抽選 | MOE3の現行receiptやfundingも `Moe2AwardReference` 等の共有型を利用する。通常売買の入口は `MOE3AM01` を運ぶ署名済みlifecycle取引。quote拒否時の買付refundと売却時のnative払いはqueue上の別行。 | 旧MOE2新規market/receipt lotteryと、source特定・選択親・一回消費を区別する。既存予約/未払残高の消滅と旧履歴不要性を別々に確認。tx包含だけで成立とせず注文・wallet・queueから実払いまで照合する。[award](../../consensus/core/src/palw_state_v2/moe3_award.rs)・[order](../../consensus/core/src/palw_state_v2/moe3_order.rs) |
| 未確定・延期 | MWA1全体、RFC-0009 §11の直列時計、RFC-0012 §9の共通最低担保、RFC-0018 §3の一般row access、RFC-0010の未割当wire/数値は別判断を要する。 | 採択済みの資源拘束、bounded row stream、保持・復旧まで除去しない。公開合格の条件に未採択値を加えない。 |

## 証跡の追記単位

実行結果はbranch、commit、binary digest、network/genesis、選択親、実行コマンド、終了コードを添える。実testnetの一連の行には、元claim、実行profile、artifact root、TB1 purpose/close/certificate、Panel assignment/承認、Court終端/Final、Ticket/work、一回消費、候補・受理ブロック、4台のPALW rootとUTXO commitment、決済frontier、支払/注文tx、資産の前後差を結び付ける。資料不足・受付拒否・未当選・未成熟・未実行をそれぞれ記録する。

この表で全20組の章節に追跡先を割り当てた。個々の規範文すべての実装適合、旧経路すべての不達、新候補の全回帰、通常testnetでの一連の決済は別途実行・照合が必要である。


<a id="capacity-optimization-audit"></a>

## Court搬送・共有枠・資料保持の機能維持最適化（2026-12-10）

この追記は利用者指定の3課題に対する規範と追跡先であり、性能改善や公開容量適合の実測結果ではない。既存の20組のRFC/ADRへ統合し、全量資料の直接取得、自己完結した局所反証、共通容量計数、物理保存と論理責任の分離を具体化した。

| 課題 | 規範 | 通常入口・接続対象 | 解決判断・検証参照 |
| --- | --- | --- | --- |
| 複数ClaimのCourt搬送 | [RFC-0009](../rfc/0009-court-and-claim-final.md#court-transport-optimization)、[RFC-0010](../rfc/0010-materials-and-funded-delivery.md#material-delivery-optimization) | `fast_court.rs`、`court6h_material.rs`、`minimal_review/supply.rs`と通常の資料取得worker | [ADR-0009の解決判断](../adr/0009-bounded-court-and-verification-gated-final.md#court-capacity-resolution)。OPT01/02/05/06/08/09/10/14 |
| TB1・GC2・Courtの共有枠 | [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md#shared-capacity-optimization) | `court6h_job_capacity.rs`、`gc2_shared_calendar.rs`、`shared_court_schedule.rs`、quote/template/native fold | [ADR-0014の解決判断](../adr/0014-exec-capacity-and-consensus-clock.md#shared-capacity-resolution)。OPT02/03/04/10/12/13 |
| 反証機会と未決義務を含む保持 | [RFC-0018](../rfc/0018-storage-pruning-and-ibd.md#storage-capacity-optimization) | `fast_cycle/protected.rs`、既存資料reader・保存・pruning・IBD。bulk側の実呼出し元は実装時に特定 | [ADR-0018の解決判断](../adr/0018-bounded-storage-pruning-and-ibd.md#retention-capacity-resolution)。OPT01/03/07/08/09/11/12/13/14 |
| 統合合否・段階 | [RFC-0020](../rfc/0020-devnet-release-and-migration.md#capacity-optimization-acceptance) | 同RFCの接続表と機械可読な容量・実時刻証跡 | [ADR-0020の統合判断](../adr/0020-devnet-activation-and-document-governance.md#capacity-resolution-decision)。OPT01〜OPT14は追加要件、今回未実行 |

照合時の主要ソースパスはRFC-0020の対応表に置く。通常Nodeのオンチェーン資料と供給者bulk、合意上の予約と実物理量を混同しない。旧P2の640 MiB、約180 MB/pool、平均36件、試験用間隔を新Minimalの採択値へ代入しない。実装・最悪容量・実供給・公開発効は未完了のまま追跡し、本追記の静的整合確認を当該試験の合格へ流用しない。

<a id="mac-testnet-qualification"></a>

## Macでの開発完了とTestnetでのRFC適合実証（2026-12-10）

Macでは、採択済みの各要件について実装・回帰・通常経路の統合機能試験を完了し、下表のTestnet実証を起動から結果保存・判定まで自動実行できる状態を公開候補とする。これは試験段階の変更であり、元の合意profile、公開有効化の権限、資産・署名・期限の効力は元契約に従う。隔離網・公開網・旧契約の結果を、適用するprofileと受付時の契約ごとに記録する。[RFC-0020](../rfc/0020-devnet-release-and-migration.md#最小検証gc2の実装公開判定)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md#capacity-resolution-decision)

### Macの公開候補

| 通常経路 | Macで合格を判定する材料 | 根拠（同番号のADRを含む） |
| --- | --- | --- |
| 登録、ROLE、lease、setup、世代交代 | 資金の実受理から、正規に選出した担当の有効なlease、native setup、worker起動の読戻し、後継世代の受理までを選択枝で接続する。役務不在・失効・重複署名の拒否と正規の復旧を確認する。Macの共通管理者を記録する。 | 0006、0008、0012、0014、0019 |
| 連続運転、推論、Ticket | 複数周期の予定、実開始、推論終了、元targetに対する当落、選択枝の受理を別々に記録する。空振り・未開始・停止・複数当選・再送の判定も検査する。通常仕事の実行と自然当選から同じClaimを追跡する。 | 0002〜0005、0013の採択節、0014 |
| 検証、資料供給、Court | 元契約で要求する選出席の完全再実行と承認、異議の受付、資料提供・不供給、期限前・境界・適時未決の裁定と責任保全を検査する。合成時計による境界試験は機能試験として識別する。 | 0008〜0012、0020 |
| 会計、決済、資金循環 | 同一Claimの受賞・一回消費・後続Work・原期限・経済成熟をたどり、4台の同一選択点でUTXO、MOE3、POSITION、手数料、拘束と解放、実際の支出と次の仕事への再投入を照合する。既存債務は元契約で精算する。 | 0004、0012〜0017 |
| 容量、障害復旧 | 最大需要と保持義務、同時受付・競合、実空き容量を計測する。安全停止、再起動、再送、reorg、Pruned/Archival IBD後の選択状態・原期限・未決資料・署名journal・一回決済を照合する。 | 0009、0010、0014、0015、0018、0020 |

全20組の適用要件は本監査表の既存対応を用いる。各結果には候補commit、バイナリ・設定のdigest、network/genesis、契約版、固定した選択点、試験名・終了コード、時刻・元資料を結び付ける。回帰は対象件数、合格、失敗、ignored、未実行を残す。既知の失敗にも対象profileと原因を記録し、そのprofileで要求されるケースを合格に繰り入れない。

### Testnetへ引き渡す5項目

| Testnetで判定する項目 | Macで完成させ、短時間・隔離条件で作動を確認する機構 | Testnetの合格証跡 |
| --- | --- | --- |
| 独立operator | 担当者の管理主体・鍵管理・役務割当とnativeの役務履行を照合し、共通管理や不明な来歴を識別する。 | 独立した運営主体を確認できる資料と、各主体が自ら担当した通常役務の実記録。異なる鍵・プロセス・ノード数のみでは未実証。 |
| 第三者の公開反証 | 第三者用の資料取得・提出入口、受付時刻、元の公開窓、裁定、帰責、支払・保全を一件に結ぶ。 | 公開した実6時間窓を含む供給履歴、第三者による実取得・反証、適時事件の裁定と元契約どおりの会計。 |
| 24時間・7日間の連続無人運転 | 同一候補の常駐workerを短時間で複数周期動かし、再起動・ログ欠落・途中参加・手動介入を検出し、期間別に結果を集計する。 | 24時間・7日間をそれぞれ評価。実開始間隔は性能指標とし、時間から換算した件数を課さない。開始・終了、全機会、欠測、介入、障害・自動復旧を含む原記録で運転継続を確認。 |
| 分散環境の長期経済循環・自然当選率 | 参加者別の実資金から反復決済と再投入を集計し、凍結target、一意の当選Original、Final、空振り・停止、経過時間から件数と間隔を集計する。 | 分散環境の実台帳による継続した資金循環と、終了済みの全観測窓での当選間隔と600秒目標の比較。実測、母数、平均・分位点・最長間隔、適用する採択済み判定条件を示す。 |
| RFC完全適合の最終認定 | 各採択要件を、対象profile、判定手順、再実行可能な証跡への参照と対応付け、失敗・欠測・判定条件未確定を報告する。 | 公開候補とTestnetで実行した成果物を照合し、上記4項目を含む対象RFC・ADRの全必須項目について根拠と判定を記録する。 |

自動判定は、試験結果ごとに対象段階と実測区間を返す。機能違反は失敗、資料不足・欠測・未採択の判定条件は未判定、未実行は未実行として残す。Testnet用機構のMac検証では、正常な入力に加えて、証跡欠落・候補違い・介入・同一管理者を含む入力を与え、公開実証済みと判定しないことを確認する。Testnetで行う実証の準備不足はMac側の残件として扱う。

公開GC2の既知5失敗については、幅180の通常T12と既存契約を保全する[公開calendar V2](../rfc/0014-exec-schedule-and-capacity.md#public-t12-calendar-v2)と[導入・復元条件](../rfc/0020-devnet-release-and-migration.md#public-t12-calendar-v2-adoption)を採択した。固定候補で元の5件を含む回帰・実機試験の結果を確認して合否を更新する。

### 公開P2 V2からのMinimal限定移行

初版の方針は採択済み。実網の導入値と公開開始は別途判断する。次の行を同一候補ごとに評価し、個々の試験結果と元証跡を付けて更新する。[RFC-0020 PM01–PM06](../rfc/0020-devnet-release-and-migration.md#public-t12-minimal-transition)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md#public-t12-minimal-transition)

| 判定対象 | 必須証跡 | 本追記時の判定 |
| --- | --- | --- |
| descriptor・前任（PM01–PM03） | 合成の通常公開T12前任からの正例、前任版/ID、既存cycle・I17それぞれの欠落/不一致の個別拒否、旧設定の不変性 | ab96b1e4cの合成公開前任でdescriptorの独立導出・前任ID個別不一致・cycle/I17欠落と不一致・既定preset無効を確認。実網の前任と導入値は判断待ち |
| native選択枝（PM04） | 実際の親block・DAA・blue・state rootとの一致、親違い・別枝・遅着・重複に対する個別の拒否又は同一結果の再生 | ab96b1e4cのnative foldで親4座標、境界直前・跨ぎ・上限超過、重複・置換・破損した差分、同一枝のredo/undo、保留・消費済みcreditの保持を確認。公開実網での移行は未実証 |
| 移行前の資金と責任（PM05） | 旧outpoint・額・所有script・予約・未払額・原期限・frontierの前後差分、新規支出の資金源と旧契約の一回決済 | ab96b1e4cの同一合成移行で旧Originalの予約・原期限、別bondの新Job予約、期限後の旧予約解放・source feeの一回限りのキュー計上を確認。署名済み新Jobの通常受付、実支払UTXO、決済frontierは未実証 |
| 復元（PM06） | 同じ選択点でのrestart・reorg・redo・Pruned/Archival IBDの各state rootと個別台帳項目、重複決済件数0 | 25d4323c4の合成P2 V2で資金付き旧契約の親・発効子・後続子の復元、undo/redoと重複適用拒否を確認。実網の移行・両IBDは未実証 |

現行の公開P2 V2では、前任のParamsとscheduleの比較でP2と同時のI17のみを変更できる。前任でcycleを有効にするには、当時すでにGC2が導入済みであることを通常の設定検査が要求する。出荷済みpresetにはこの条件を満たす前任がない。PM06の合成fixtureにおける復元試験と、実網の前任を用いた通常ノードの移行試験は別々に記録する。実網の前任・導入値・公開開始は判断待ち。 PM05で署名済みの支出まで検証する際も、公開genesisから続く前任の資産が必要になる。8枚のカードを差し替える既存fixtureは資金の所有script、UTXO commitment、genesis hashを再計算するため、公開P2 V2・公開Minimalの固定genesis検査で拒否される。[カードfixture](../../consensus/src/pipeline/virtual_processor/tests/t12_round_lane_e2e.rs)・[公開P2の検査](../../consensus/core/src/palw_gc2/public_activation.rs)・[公開Minimalの検査](../../consensus/core/src/palw_gc2/public_minimal_activation_v1.rs)


## MOE3のMEV抑止とPALW障害回復

| 受入試験 | 仕様と実行時の観測点 | 検証状況 |
| --- | --- | --- |
| G14 MOE3のMEV抑止 | [RFC-0016](../rfc/0016-position-market-and-rewards.md#moe3-mev-burn-acceptance)の通常売買・市場決済から整数quote、約定、reserve、Burn、純損益を照合 | 固定版596a6db65の通常売買対照2件成功。旧隔離genesis市場の買売2件は入金・払出・reserveからBurn合計203,969 sompiを再計算。準備金に残る20 sompi、登録者還流0、2件の手数料計500,000 sompiを反映したこの売買の収支は−703,989 sompi。実市場の必要率、利益上限、元帳のBurn累計は未実証 |
| G15 PALW障害回復 | [RFC-0015](../rfc/0015-dag-blocks-and-settlement.md#palw-safe-recovery-acceptance)の通常ブロック・送金経路から4台のfrontier、commitment、責任と再開を照合 | 元隔離4台の先行補充はBlue 5699に包含、5700で受理（DAA 2849）、5701は証跡子（DAA 2850）。4台の5706と隔離コピーの5707で両DAAともsafe frontierは0、settled=false。後続の集約は補充出力を消費済み。証跡 g15-topup-frontier-3od1_fyx/result.json のSHA-256は 1625f1deb4de7eedc7063b98f7a7db07f97c5cdb704db730d1c9b5434ed142d2。旧隔離記録で両slotの自然落選と後続世代の受賞を確認。旧隔離のTB1初回復旧は元planの3署名と、原窓 [40,103) 内のDAA 40・Blue 82での復旧取引を4台の記録から再検証。初回復旧の元3席が保存した承認本文と分離署名（計6件）は選択取引のバイト列および同一genesisのBlue 5756停止記録に一致。同じ旧隔離台帳でgenesisからBlue 5756までの全6,192受理取引をブロック本体と照合し、初回復旧の受理はこの1件。復旧前後と世代2〜5の交代・再起動を含む10個の選択ヘッダーで親状態の復旧行を再検証した。元roundの失敗終端とfreeze・consume・元round署名journal、reorg後の復旧の一回性、送金と両frontierの連続は未実証。7種の障害発生から復旧までの実証は未完了 |

合否は[RFC-0020の追加試験](../rfc/0020-devnet-release-and-migration.md#mev-and-palw-recovery-acceptance)に従う。
