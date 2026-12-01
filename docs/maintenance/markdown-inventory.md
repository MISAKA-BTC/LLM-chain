# Markdownの適用範囲と参照順

モデル採用・資産操作・ノード運用を始めるときは次の順に確認する。

1. 設計上の採否を[設計原則](../PRINCIPLES.md)、[現行RFC 0001–0020](../rfc/INDEX.md)、[対応ADR 0001–0020](../adr/INDEX.md)で確認する。旧番号の参照先は[RFC対応表](../rfc/MAPPING.md)・[ADR対応表](../adr/MAPPING.md)で解決する。
2. 規範から実装と試験への対応は[20項目の仕様監査](../devnet/palw-testnet-spec-audit.md)で確認する。採択・提案状態は[文書状態](../STATUS.md)、現行参加条件は[参加ガイド](../getting-started/mining.md)、モデル資材は[モデル運用](../operations/models/README.md)を見る。
3. 配備前には対象commit・network・genesis・有効化条件を照合する。試験結果の適用範囲は記録内のcommit、入力、DAG状態、実行環境による。運用例と旧手順にある固定DAA・担保額・役務数はその版に限る。
4. 新規claimはG14選出1席の完全再実行と公開Court、モデル採用はBFT、全モデルの係数は1.0で市場はMOE3。旧Gate C・旧市場・旧役務の記録は、既受理契約の署名・責任・精算・履歴再生との照合に使う。提案段階のMWA1はRFC-0013に従う。

## 棚卸しの範囲

基準commit `7461628a688fa38b0ebd4d3f9934898d3e48a3b8` のGit追跡Markdown 703件を列挙した。ルート直下とエージェント指示ファイルは対象外。分類は文書を読む目的を示す。個々の例の再実行、外部URLの疎通、公開有効化は今回の文書検査の対象外である。

| 分類 | 件数 |
| --- | ---: |
| コンポーネント・ツール別資料 | 42 |
| 分野別の補助資料 | 83 |
| 参加・運用の入口 | 7 |
| 同梱依存の資料 | 2 |
| 版別の試験・計画・履歴 | 200 |
| 版別の運用・設計資料 | 11 |
| 現行仕様・採否判断 | 41 |
| 索引・状態・文書管理 | 16 |
| 設計補助・旧提案 | 301 |

## 棚卸しで追加した文書

基準commitの703件と下記の開発入口10件に加え、この索引、[Rust試験の契約](../devnet/palw-rust-test-contracts.md)、[有償ドリル・CIの合格条件](../../scripts/drills/PALW_TEST_ORACLES.md)が今回の追加分。計716件。過去の試験報告は取得時のprofile、commit、台帳を保持する。

## 開発入口と規約（上表の集計外）

- [AGENTS.md](../../AGENTS.md)
- [AGENTS_PALW_ADDENDUM.md](../../AGENTS_PALW_ADDENDUM.md)
- [CLAUDE.md](../../CLAUDE.md)
- [GOALS.md](../../GOALS.md)
- [PALW_TESTNET_GOAL.md](../../PALW_TESTNET_GOAL.md)
- [PLANS.md](../../PLANS.md)
- [README.md](../../README.md)
- [CONTRIBUTING.md](../../CONTRIBUTING.md)
- [SECURITY.md](../../SECURITY.md)
- [docs/AGENTS.md](../../docs/AGENTS.md)

上記10件を含め、基準commitのMarkdownは713件。本文書そのものと後から追加した台帳は作成commit以降の資料として扱う。

## .github (2)

| ファイル | 用途 |
| --- | --- |
| [.github/ISSUE_TEMPLATE/bug_report.md](../../.github/ISSUE_TEMPLATE/bug_report.md) | コンポーネント・ツール別資料 |
| [.github/ISSUE_TEMPLATE/feature_request.md](../../.github/ISSUE_TEMPLATE/feature_request.md) | コンポーネント・ツール別資料 |

## bridge (1)

| ファイル | 用途 |
| --- | --- |
| [bridge/docs/README.md](../../bridge/docs/README.md) | コンポーネント・ツール別資料 |

## consensus (1)

| ファイル | 用途 |
| --- | --- |
| [consensus/src/processes/Parallel Processing.md](../../consensus/src/processes/Parallel%20Processing.md) | コンポーネント・ツール別資料 |

## contrib (16)

| ファイル | 用途 |
| --- | --- |
| [contrib/local-desktop-join/README-ja.md](../../contrib/local-desktop-join/README-ja.md) | コンポーネント・ツール別資料 |
| [contrib/local-desktop-join/docs/design-ja.md](../../contrib/local-desktop-join/docs/design-ja.md) | コンポーネント・ツール別資料 |
| [contrib/local-desktop-join/mac/README-ja.md](../../contrib/local-desktop-join/mac/README-ja.md) | コンポーネント・ツール別資料 |
| [contrib/local-desktop-join/windows/README-ja.md](../../contrib/local-desktop-join/windows/README-ja.md) | コンポーネント・ツール別資料 |
| [contrib/misakascan-t12/DEPLOY.md](../../contrib/misakascan-t12/DEPLOY.md) | コンポーネント・ツール別資料 |
| [contrib/misakascan-t12/JOBS-PUBLISHER.md](../../contrib/misakascan-t12/JOBS-PUBLISHER.md) | コンポーネント・ツール別資料 |
| [contrib/misakascan-t12/PEER-CENSUS.md](../../contrib/misakascan-t12/PEER-CENSUS.md) | コンポーネント・ツール別資料 |
| [contrib/t12-deploy-kit/ANCHOR-DUTY-1026-ROLLOUT.md](../../contrib/t12-deploy-kit/ANCHOR-DUTY-1026-ROLLOUT.md) | 版別の試験・計画・履歴 |
| [contrib/t12-deploy-kit/DAA750-ROLLOUT.md](../../contrib/t12-deploy-kit/DAA750-ROLLOUT.md) | 版別の試験・計画・履歴 |
| [contrib/t12-deploy-kit/G14-17400-ROLLOUT.md](../../contrib/t12-deploy-kit/G14-17400-ROLLOUT.md) | 版別の試験・計画・履歴 |
| [contrib/t12-deploy-kit/G14-18400-ROLLOUT.md](../../contrib/t12-deploy-kit/G14-18400-ROLLOUT.md) | 版別の試験・計画・履歴 |
| [contrib/t12-deploy-kit/PLAN.md](../../contrib/t12-deploy-kit/PLAN.md) | コンポーネント・ツール別資料 |
| [contrib/t12-deploy-kit/SEEDERS.md](../../contrib/t12-deploy-kit/SEEDERS.md) | コンポーネント・ツール別資料 |
| [contrib/t12-drill-kit/README.md](../../contrib/t12-drill-kit/README.md) | コンポーネント・ツール別資料 |
| [contrib/t12-drill-kit/legacy-005e5c5f/CHECKLIST.md](../../contrib/t12-drill-kit/legacy-005e5c5f/CHECKLIST.md) | コンポーネント・ツール別資料 |
| [contrib/t12-monitor/README.md](../../contrib/t12-monitor/README.md) | コンポーネント・ツール別資料 |

## docs (622)

| ファイル | 用途 |
| --- | --- |
| [docs/INDEX.md](../INDEX.md) | 索引・状態・文書管理 |
| [docs/PRINCIPLES.md](../PRINCIPLES.md) | 現行仕様・採否判断 |
| [docs/README.md](../README.md) | 索引・状態・文書管理 |
| [docs/STATUS.md](../STATUS.md) | 索引・状態・文書管理 |
| [docs/adr/0001-principles-and-authority.md](../adr/0001-principles-and-authority.md) | 現行仕様・採否判断 |
| [docs/adr/0002-deterministic-kernels-and-runtime.md](../adr/0002-deterministic-kernels-and-runtime.md) | 現行仕様・採否判断 |
| [docs/adr/0003-jobs-and-tokenizer-contract.md](../adr/0003-jobs-and-tokenizer-contract.md) | 現行仕様・採否判断 |
| [docs/adr/0004-execution-bound-ticket-and-work-identity.md](../adr/0004-execution-bound-ticket-and-work-identity.md) | 現行仕様・採否判断 |
| [docs/adr/0005-qwen3-execution-and-readout.md](../adr/0005-qwen3-execution-and-readout.md) | 現行仕様・採否判断 |
| [docs/adr/0006-threshold-randomness-and-custody.md](../adr/0006-threshold-randomness-and-custody.md) | 現行仕様・採否判断 |
| [docs/adr/0007-bft-only-model-admission.md](../adr/0007-bft-only-model-admission.md) | 現行仕様・採否判断 |
| [docs/adr/0008-one-panel-independent-reexecution.md](../adr/0008-one-panel-independent-reexecution.md) | 現行仕様・採否判断 |
| [docs/adr/0009-bounded-court-and-verification-gated-final.md](../adr/0009-bounded-court-and-verification-gated-final.md) | 現行仕様・採否判断 |
| [docs/adr/0010-public-materials-and-funded-service.md](../adr/0010-public-materials-and-funded-service.md) | 現行仕様・採否判断 |
| [docs/adr/0011-independent-gate-c-certification.md](../adr/0011-independent-gate-c-certification.md) | 現行仕様・採否判断 |
| [docs/adr/0012-role-bonds-budgets-and-slashing.md](../adr/0012-role-bonds-budgets-and-slashing.md) | 現行仕様・採否判断 |
| [docs/adr/0013-model-work-accounting.md](../adr/0013-model-work-accounting.md) | 現行仕様・採否判断 |
| [docs/adr/0014-exec-capacity-and-consensus-clock.md](../adr/0014-exec-capacity-and-consensus-clock.md) | 現行仕様・採否判断 |
| [docs/adr/0015-dag-awards-and-settlement.md](../adr/0015-dag-awards-and-settlement.md) | 現行仕様・採否判断 |
| [docs/adr/0016-position-economics-and-permanent-liquidity.md](../adr/0016-position-economics-and-permanent-liquidity.md) | 現行仕様・採否判断 |
| [docs/adr/0017-model-control-and-retirement.md](../adr/0017-model-control-and-retirement.md) | 現行仕様・採否判断 |
| [docs/adr/0018-bounded-storage-pruning-and-ibd.md](../adr/0018-bounded-storage-pruning-and-ibd.md) | 現行仕様・採否判断 |
| [docs/adr/0019-clients-and-cause-preserving-diagnostics.md](../adr/0019-clients-and-cause-preserving-diagnostics.md) | 現行仕様・採否判断 |
| [docs/adr/0020-devnet-activation-and-document-governance.md](../adr/0020-devnet-activation-and-document-governance.md) | 現行仕様・採否判断 |
| [docs/adr/INDEX.md](../adr/INDEX.md) | 索引・状態・文書管理 |
| [docs/adr/MAPPING.md](../adr/MAPPING.md) | 索引・状態・文書管理 |
| [docs/adr/README.md](../adr/README.md) | 索引・状態・文書管理 |
| [docs/adr/TOPICS.md](../adr/TOPICS.md) | 索引・状態・文書管理 |
| [docs/architecture/README.md](../architecture/README.md) | 分野別の補助資料 |
| [docs/architecture/consensus.md](../architecture/consensus.md) | 分野別の補助資料 |
| [docs/architecture/differences-from-kaspa.md](../architecture/differences-from-kaspa.md) | 分野別の補助資料 |
| [docs/architecture/evm.md](../architecture/evm.md) | 分野別の補助資料 |
| [docs/architecture/overview.md](../architecture/overview.md) | 分野別の補助資料 |
| [docs/architecture/palw-specification.md](../architecture/palw-specification.md) | 版別の運用・設計資料 |
| [docs/architecture/palw.md](../architecture/palw.md) | 版別の運用・設計資料 |
| [docs/architecture/pq.md](../architecture/pq.md) | 分野別の補助資料 |
| [docs/audit/README.md](../audit/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/adr/README.md](../audit/adr/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/adr/STATUS-AUDIT-2026-09-18.md](../audit/adr/STATUS-AUDIT-2026-09-18.md) | 版別の試験・計画・履歴 |
| [docs/audit/adr/STATUS-AUDIT-2026-09-19-llm-mining-reward.md](../audit/adr/STATUS-AUDIT-2026-09-19-llm-mining-reward.md) | 版別の試験・計画・履歴 |
| [docs/audit/adr/STATUS-AUDIT-2026-09-20-reward-reaudit.md](../audit/adr/STATUS-AUDIT-2026-09-20-reward-reaudit.md) | 版別の試験・計画・履歴 |
| [docs/audit/evm/audit-scope-evm-rpc.md](../audit/evm/audit-scope-evm-rpc.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/README.md](../audit/g14-review-2026-10-10/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/codex-integration-followup.md](../audit/g14-review-2026-10-10/codex-integration-followup.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/commitment-scope-status.md](../audit/g14-review-2026-10-10/commitment-scope-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/constrained-direct-proof-status.md](../audit/g14-review-2026-10-10/constrained-direct-proof-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/constraint-public-replay-status.md](../audit/g14-review-2026-10-10/constraint-public-replay-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/constraint-service-checkpoint.md](../audit/g14-review-2026-10-10/constraint-service-checkpoint.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/constraint-service-pagination-checkpoint.md](../audit/g14-review-2026-10-10/constraint-service-pagination-checkpoint.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/family-semantics-status.md](../audit/g14-review-2026-10-10/family-semantics-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/feedback.md](../audit/g14-review-2026-10-10/feedback.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/flat-constraint-public-status.md](../audit/g14-review-2026-10-10/flat-constraint-public-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/implementation.md](../audit/g14-review-2026-10-10/implementation.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/owned-answer-status.md](../audit/g14-review-2026-10-10/owned-answer-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/policy-decision-feedback.md](../audit/g14-review-2026-10-10/policy-decision-feedback.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/prefix-public-custody-status.md](../audit/g14-review-2026-10-10/prefix-public-custody-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/public-prefix-resource-qualification.md](../audit/g14-review-2026-10-10/public-prefix-resource-qualification.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/recovery-network-status.md](../audit/g14-review-2026-10-10/recovery-network-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/registered-tiled-service-status.md](../audit/g14-review-2026-10-10/registered-tiled-service-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/terminal-carriage-status.md](../audit/g14-review-2026-10-10/terminal-carriage-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/tiled-constraint-public-status.md](../audit/g14-review-2026-10-10/tiled-constraint-public-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-10/tokenizer-length-resource-status.md](../audit/g14-review-2026-10-10/tokenizer-length-resource-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-13/README.md](../audit/g14-review-2026-10-13/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-13/acceptance.md](../audit/g14-review-2026-10-13/acceptance.md) | 版別の試験・計画・履歴 |
| [docs/audit/g14-review-2026-10-13/status.md](../audit/g14-review-2026-10-13/status.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/README.md](../audit/palw/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/ambient-pol-binary-audit-2026-08-15.md](../audit/palw/ambient-pol-binary-audit-2026-08-15.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/README.md](../audit/palw/design-reviews/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/audit-1004-design-items.md](../audit/palw/design-reviews/audit-1004-design-items.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/consolidated-validation-2026-10-15.md](../audit/palw/design-reviews/consolidated-validation-2026-10-15.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/emission-audit-2026-10-04.md](../audit/palw/design-reviews/emission-audit-2026-10-04.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/g14-completeness-proof-2026-10-16.md](../audit/palw/design-reviews/g14-completeness-proof-2026-10-16.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/kernel-public-prosecution-audit.md](../audit/palw/design-reviews/kernel-public-prosecution-audit.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/rfc-0006-0007-0008-0012-design-audit-2026-10-10.md](../audit/palw/design-reviews/rfc-0006-0007-0008-0012-design-audit-2026-10-10.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/rfc-adr-review-resolution-2026-10-12.md](../audit/palw/design-reviews/rfc-adr-review-resolution-2026-10-12.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/rfc-completion-audit-2026-10-17-status.md](../audit/palw/design-reviews/rfc-completion-audit-2026-10-17-status.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/rfc08-settlement-and-provider-gc-source-audit-2026-10-15.md](../audit/palw/design-reviews/rfc08-settlement-and-provider-gc-source-audit-2026-10-15.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/design-reviews/t12-bond-reuse-audit-2026-10-10.md](../audit/palw/design-reviews/t12-bond-reuse-audit-2026-10-10.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-algo4-forgery-audit-2026-08-16.md](../audit/palw/palw-algo4-forgery-audit-2026-08-16.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-audit-2026-09-18-6001.md](../audit/palw/palw-audit-2026-09-18-6001.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-base0-runtime-review-reconciliation-2026-08-26.md](../audit/palw/palw-base0-runtime-review-reconciliation-2026-08-26.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-critical-audit-2026-08-19-ja.md](../audit/palw/palw-critical-audit-2026-08-19-ja.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-daa-clock-audit-2026-09-18.md](../audit/palw/palw-daa-clock-audit-2026-09-18.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-external-audit-2026-08-21.md](../audit/palw/palw-external-audit-2026-08-21.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-audit-2026-08-28.md](../audit/palw/palw-mainnet-audit-2026-08-28.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-audit-2026-08-30.md](../audit/palw/palw-mainnet-audit-2026-08-30.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-audit-2026-09-05.md](../audit/palw/palw-mainnet-audit-2026-09-05.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-audit-2026-09-06.md](../audit/palw/palw-mainnet-audit-2026-09-06.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-audit3-2026-08-29.md](../audit/palw/palw-mainnet-audit3-2026-08-29.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-readiness-audit-2026-08-22.md](../audit/palw/palw-mainnet-readiness-audit-2026-08-22.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-mainnet-reaudit-2026-08-29.md](../audit/palw/palw-mainnet-reaudit-2026-08-29.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-only-v4-audit-2026-08-17-ja.md](../audit/palw/palw-only-v4-audit-2026-08-17-ja.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-rc-launch-blockers-2026-08-21.md](../audit/palw/palw-rc-launch-blockers-2026-08-21.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/palw-rc-t12-seat-deadlock-2026-08-22.md](../audit/palw/palw-rc-t12-seat-deadlock-2026-08-22.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25-head1257/README.md](../audit/palw/rfc-implementation-audit-2026-10-25-head1257/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc01-12.md](../audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc01-12.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc13-25.md](../audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc13-25.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc26-38.md](../audit/palw/rfc-implementation-audit-2026-10-25-head1257/rfc26-38.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25/README.md](../audit/palw/rfc-implementation-audit-2026-10-25/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25/rfc01-12.md](../audit/palw/rfc-implementation-audit-2026-10-25/rfc01-12.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25/rfc13-25.md](../audit/palw/rfc-implementation-audit-2026-10-25/rfc13-25.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc-implementation-audit-2026-10-25/rfc26-38.md](../audit/palw/rfc-implementation-audit-2026-10-25/rfc26-38.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc18-dag-audit-2026-10-17/README.md](../audit/palw/rfc18-dag-audit-2026-10-17/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc18-dag-audit-2026-10-17/assessment_ja.md](../audit/palw/rfc18-dag-audit-2026-10-17/assessment_ja.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc18-dag-audit-2026-10-17/shared-frontier-sources.md](../audit/palw/rfc18-dag-audit-2026-10-17/shared-frontier-sources.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc18-dag-audit-2026-10-17/source_evidence.md](../audit/palw/rfc18-dag-audit-2026-10-17/source_evidence.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/rfc38-integration-review-2026-10-26/README.md](../audit/palw/rfc38-integration-review-2026-10-26/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/01-statements.md](../audit/palw/soundness-review-dossier/01-statements.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/02-assumptions.md](../audit/palw/soundness-review-dossier/02-assumptions.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/03-parameters.md](../audit/palw/soundness-review-dossier/03-parameters.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/04-gaps-and-findings.md](../audit/palw/soundness-review-dossier/04-gaps-and-findings.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/05-composition.md](../audit/palw/soundness-review-dossier/05-composition.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/06-reviewer-questions.md](../audit/palw/soundness-review-dossier/06-reviewer-questions.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/07-reproducibility.md](../audit/palw/soundness-review-dossier/07-reproducibility.md) | 版別の試験・計画・履歴 |
| [docs/audit/palw/soundness-review-dossier/README.md](../audit/palw/soundness-review-dossier/README.md) | 版別の試験・計画・履歴 |
| [docs/audit/security/MISAKA-Audit-Remediation-Response-2026-06-23.md](../audit/security/MISAKA-Audit-Remediation-Response-2026-06-23.md) | 版別の試験・計画・履歴 |
| [docs/design/README.md](../design/README.md) | 設計補助・旧提案 |
| [docs/design/capacity/FLAG-DAY-1500-INTEGRATION.md](../design/capacity/FLAG-DAY-1500-INTEGRATION.md) | 設計補助・旧提案 |
| [docs/design/capacity/README.md](../design/capacity/README.md) | 設計補助・旧提案 |
| [docs/design/capacity/STAGE1-STATUS.md](../design/capacity/STAGE1-STATUS.md) | 設計補助・旧提案 |
| [docs/design/capacity/STAGE2-STATUS.md](../design/capacity/STAGE2-STATUS.md) | 設計補助・旧提案 |
| [docs/design/capacity/STAGE3-STATUS.md](../design/capacity/STAGE3-STATUS.md) | 設計補助・旧提案 |
| [docs/design/capacity/STAGE4-STATUS.md](../design/capacity/STAGE4-STATUS.md) | 設計補助・旧提案 |
| [docs/design/evm/README.md](../design/evm/README.md) | 設計補助・旧提案 |
| [docs/design/evm/misaka-evm-design-v0.4.md](../design/evm/misaka-evm-design-v0.4.md) | 設計補助・旧提案 |
| [docs/design/evm/misaka-evm-optimization-design-v0.1.md](../design/evm/misaka-evm-optimization-design-v0.1.md) | 設計補助・旧提案 |
| [docs/design/evm/misaka-evm-state-backend-design-v0.1.md](../design/evm/misaka-evm-state-backend-design-v0.1.md) | 設計補助・旧提案 |
| [docs/design/evm/misaka-pq-deposit-strict-design-v0.1.md](../design/evm/misaka-pq-deposit-strict-design-v0.1.md) | 設計補助・旧提案 |
| [docs/design/evm/misaka-prea-design-v1.1.md](../design/evm/misaka-prea-design-v1.1.md) | 設計補助・旧提案 |
| [docs/design/palw/README.md](../design/palw/README.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/README.md](../design/palw/consensus/README.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/finality-palw-consistency.md](../design/palw/consensus/finality-palw-consistency.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/pruned-ibd-palw-state-chunked-transport.md](../design/palw/consensus/pruned-ibd-palw-state-chunked-transport.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-p0.md](../design/palw/consensus/public-adjudication-p0.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-p4.md](../design/palw/consensus/public-adjudication-p4.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.1.md](../design/palw/consensus/public-adjudication-policy-v0.1.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.2.md](../design/palw/consensus/public-adjudication-policy-v0.2.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.3.md](../design/palw/consensus/public-adjudication-policy-v0.3.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.4.md](../design/palw/consensus/public-adjudication-policy-v0.4.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.5.md](../design/palw/consensus/public-adjudication-policy-v0.5.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/public-adjudication-policy-v0.6.md](../design/palw/consensus/public-adjudication-policy-v0.6.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/rfc9-l2-fork-choice.md](../design/palw/consensus/rfc9-l2-fork-choice.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/rule-e-leaf-v2-note.md](../design/palw/consensus/rule-e-leaf-v2-note.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/t12-replay-memory-1001.md](../design/palw/consensus/t12-replay-memory-1001.md) | 設計補助・旧提案 |
| [docs/design/palw/consensus/verification-responsibilities-and-simplification-2026-11-23.md](../design/palw/consensus/verification-responsibilities-and-simplification-2026-11-23.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/README.md](../design/palw/economics/README.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/adr-0176-cap-derivation-and-measurement-plan-2026-10-15.md](../design/palw/economics/adr-0176-cap-derivation-and-measurement-plan-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/bond-budget-and-model-allocation.md](../design/palw/economics/bond-budget-and-model-allocation.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/econ-verifier-incentive-and-allocation.md](../design/palw/economics/econ-verifier-incentive-and-allocation.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/mwa1-implementation.md](../design/palw/economics/mwa1-implementation.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/palw-position-benefits-consumer-p-b2-2026-09-24-ja.md](../design/palw/economics/palw-position-benefits-consumer-p-b2-2026-09-24-ja.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/panel1-bond-budget-model-capital-amendments-2026-10-12.md](../design/palw/economics/panel1-bond-budget-model-capital-amendments-2026-10-12.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/probabilistic-economic-security-gate.md](../design/palw/economics/probabilistic-economic-security-gate.md) | 設計補助・旧提案 |
| [docs/design/palw/economics/verifier-incentive-and-seal-economics.md](../design/palw/economics/verifier-incentive-and-seal-economics.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/README.md](../design/palw/execution/README.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/native-resource-aux-inventory-2026-10-15.md](../design/palw/execution/native-resource-aux-inventory-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/palw-fp-wiring-atomicity.md](../design/palw/execution/palw-fp-wiring-atomicity.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/palw-full-logits-trace-v2-design.md](../design/palw/execution/palw-full-logits-trace-v2-design.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/palw-private-prompts-design-2026-09-05.md](../design/palw/execution/palw-private-prompts-design-2026-09-05.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc-0008-implementation-spec.md](../design/palw/execution/rfc-0008-implementation-spec.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc-0008-recipient-income-and-payment-clock-2026-10-11.md](../design/palw/execution/rfc-0008-recipient-income-and-payment-clock-2026-10-11.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc-0009-implementation-spec.md](../design/palw/execution/rfc-0009-implementation-spec.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc-0012-policy-proposal.md](../design/palw/execution/rfc-0012-policy-proposal.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-context-hash-reuse-2026-10-13.md](../design/palw/execution/rfc06-context-hash-reuse-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-native-full-fixture-2026-10-13.md](../design/palw/execution/rfc06-native-full-fixture-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-native-retained-ownership-2026-10-15.md](../design/palw/execution/rfc06-native-retained-ownership-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-native-snapshot-capacity-2026-10-13.md](../design/palw/execution/rfc06-native-snapshot-capacity-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-native-typed-inventory-source-2026-10-14.md](../design/palw/execution/rfc06-native-typed-inventory-source-2026-10-14.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-overlay-commit-tickets-2026-10-13.md](../design/palw/execution/rfc06-overlay-commit-tickets-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-overlay-negative-cache-2026-10-13.md](../design/palw/execution/rfc06-overlay-negative-cache-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-snapshot-accounting-2026-10-13.md](../design/palw/execution/rfc06-snapshot-accounting-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-snapshot-declarations-2026-10-13.md](../design/palw/execution/rfc06-snapshot-declarations-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-snapshot-full-wire-2026-10-13.md](../design/palw/execution/rfc06-snapshot-full-wire-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-snapshot-protocol107-2026-10-13.md](../design/palw/execution/rfc06-snapshot-protocol107-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc06-source-first-closure-2026-10-13.md](../design/palw/execution/rfc06-source-first-closure-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc07-claim-paid-v2-implementation-2026-10-14.md](../design/palw/execution/rfc07-claim-paid-v2-implementation-2026-10-14.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc07-claim-paid-v2-migration-design-2026-10-13.md](../design/palw/execution/rfc07-claim-paid-v2-migration-design-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc07-full-approval-accounting-2026-10-13.md](../design/palw/execution/rfc07-full-approval-accounting-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc07-paid-consumer-contract-2026-10-13.md](../design/palw/execution/rfc07-paid-consumer-contract-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc08-bounded-release-recovery-v2-2026-10-15.md](../design/palw/execution/rfc08-bounded-release-recovery-v2-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc08-monetary-material-covenant-2026-10-14.md](../design/palw/execution/rfc08-monetary-material-covenant-2026-10-14.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc08-native-material-acceptance-2026-10-13.md](../design/palw/execution/rfc08-native-material-acceptance-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc12-external-wallet-integration-2026-10-15.md](../design/palw/execution/rfc12-external-wallet-integration-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc3-gen-drill-inputs.md](../design/palw/execution/rfc3-gen-drill-inputs.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/rfc6-resource-consumers-2026-10-11.md](../design/palw/execution/rfc6-resource-consumers-2026-10-11.md) | 設計補助・旧提案 |
| [docs/design/palw/execution/t12-daa9000-drill-plan.md](../design/palw/execution/t12-daa9000-drill-plan.md) | 設計補助・旧提案 |
| [docs/design/palw/g14-detection-policy-2026-10-17.md](../design/palw/g14-detection-policy-2026-10-17.md) | 設計補助・旧提案 |
| [docs/design/palw/g14-external-audit-2026-10-17/README.md](../design/palw/g14-external-audit-2026-10-17/README.md) | 設計補助・旧提案 |
| [docs/design/palw/g14-external-audit-2026-10-17/rfc14_source_evidence.md](../design/palw/g14-external-audit-2026-10-17/rfc14_source_evidence.md) | 設計補助・旧提案 |
| [docs/design/palw/g14-external-audit-2026-10-17/rfc1_20_audit_ja.md](../design/palw/g14-external-audit-2026-10-17/rfc1_20_audit_ja.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/README.md](../design/palw/integration/README.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/a2-uniformity-new-kinds.md](../design/palw/integration/a2-uniformity-new-kinds.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/activation-readiness-matrix.md](../design/palw/integration/activation-readiness-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/additional-model-burn-pause-2026-11-11.md](../design/palw/integration/additional-model-burn-pause-2026-11-11.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/adr-0162-0178-implementation-status-2026-10-15.md](../design/palw/integration/adr-0162-0178-implementation-status-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claim-admission-difficulty-implementation-plan-2026-11-17.md](../design/palw/integration/claim-admission-difficulty-implementation-plan-2026-11-17.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claude-handover-g14-2026-10-22.md](../design/palw/integration/claude-handover-g14-2026-10-22.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claude-heavy-2026-10-26/rfc06-router-HANDOFF.md](../design/palw/integration/claude-heavy-2026-10-26/rfc06-router-HANDOFF.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claude-heavy-2026-10-26/rfc07-sources-HANDOFF.md](../design/palw/integration/claude-heavy-2026-10-26/rfc07-sources-HANDOFF.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claude-heavy-2026-10-26/rfc08-lifecycle-HANDOFF.md](../design/palw/integration/claude-heavy-2026-10-26/rfc08-lifecycle-HANDOFF.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/claude-heavy-rfc06-12-2026-10-26.md](../design/palw/integration/claude-heavy-rfc06-12-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-court-transport-progress-2026-10-20.md](../design/palw/integration/codex-court-transport-progress-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-filing-clock-progress-2026-10-20.md](../design/palw/integration/codex-filing-clock-progress-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-g14-progress-2026-10-20.md](../design/palw/integration/codex-g14-progress-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-handover-2-2026-10-18.md](../design/palw/integration/codex-handover-2-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-handover-2026-10-18.md](../design/palw/integration/codex-handover-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-handover-3-2026-10-18.md](../design/palw/integration/codex-handover-3-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-handover-court-rfc14-2026-10-20.md](../design/palw/integration/codex-handover-court-rfc14-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/codex-handover-g14-2026-10-18.md](../design/palw/integration/codex-handover-g14-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/court-nonce-implementation-plan-2026-11-17.md](../design/palw/integration/court-nonce-implementation-plan-2026-11-17.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/act2-17000-arming-report.md](../design/palw/integration/g14-17000/act2-17000-arming-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/arm-legacy-report.md](../design/palw/integration/g14-17000/arm-legacy-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/codex-handoff-failing-tests-2026-10-26.md](../design/palw/integration/g14-17000/codex-handoff-failing-tests-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/codex-measurement-instructions-2026-10-26.md](../design/palw/integration/g14-17000/codex-measurement-instructions-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-fpcp-report.md](../design/palw/integration/g14-17000/family-fpcp-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-fpsel-report.md](../design/palw/integration/g14-17000/family-fpsel-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-fptok-report.md](../design/palw/integration/g14-17000/family-fptok-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-legacy-report.md](../design/palw/integration/g14-17000/family-legacy-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-panelda-report.md](../design/palw/integration/g14-17000/family-panelda-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/family-supplier-contract-proposal-2026-10-30.md](../design/palw/integration/g14-17000/family-supplier-contract-proposal-2026-10-30.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/full-activation-17400-readiness-2026-10-28.md](../design/palw/integration/g14-17000/full-activation-17400-readiness-2026-10-28.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/full-implementation-completion-2026-10-31.md](../design/palw/integration/g14-17000/full-implementation-completion-2026-10-31.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/gatec-duty-report.md](../design/palw/integration/g14-17000/gatec-duty-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/gatec-e2e-report.md](../design/palw/integration/g14-17000/gatec-e2e-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/independent-review-2026-10-26.md](../design/palw/integration/g14-17000/independent-review-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/independent-review-part2-2026-10-26.md](../design/palw/integration/g14-17000/independent-review-part2-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-act-report.md](../design/palw/integration/g14-17000/lane-act-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-cert-report.md](../design/palw/integration/g14-17000/lane-cert-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-clock-report.md](../design/palw/integration/g14-17000/lane-clock-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-f02-report.md](../design/palw/integration/g14-17000/lane-f02-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-f03-report.md](../design/palw/integration/g14-17000/lane-f03-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-f03b-report.md](../design/palw/integration/g14-17000/lane-f03b-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-f03k-report.md](../design/palw/integration/g14-17000/lane-f03k-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-fleet-report.md](../design/palw/integration/g14-17000/lane-fleet-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-knode-report.md](../design/palw/integration/g14-17000/lane-knode-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-seed-report.md](../design/palw/integration/g14-17000/lane-seed-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-spine-report.md](../design/palw/integration/g14-17000/lane-spine-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-t0308-report.md](../design/palw/integration/g14-17000/lane-t0308-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-tnode-report.md](../design/palw/integration/g14-17000/lane-tnode-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/lane-values-report.md](../design/palw/integration/g14-17000/lane-values-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/pin-estimates-report.md](../design/palw/integration/g14-17000/pin-estimates-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/published-candidate-655b6cf3a.md](../design/palw/integration/g14-17000/published-candidate-655b6cf3a.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/release-17400-2026-10-28.md](../design/palw/integration/g14-17000/release-17400-2026-10-28.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/release-18400-2026-10-30.md](../design/palw/integration/g14-17000/release-18400-2026-10-30.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-17000/roles-always-on-report.md](../design/palw/integration/g14-17000/roles-always-on-report.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-active-completion-ledger-2026-10-21.md](../design/palw/integration/g14-active-completion-ledger-2026-10-21.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-completion-matrix.md](../design/palw/integration/g14-completion-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-handover-to-codex.md](../design/palw/integration/g14-handover-to-codex.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-integration-followup-2026-10-15.md](../design/palw/integration/g14-integration-followup-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-integration-matrix.md](../design/palw/integration/g14-integration-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-isolated-integration-candidate-2026-10-20.md](../design/palw/integration/g14-isolated-integration-candidate-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-objective-conviction-remaining-2026-10-15.md](../design/palw/integration/g14-objective-conviction-remaining-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/g14-t12-16000-decisions-2026-10-22.md](../design/palw/integration/g14-t12-16000-decisions-2026-10-22.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/genesis8-status.md](../design/palw/integration/genesis8-status.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/handover-g14-drill-2026-10-18.md](../design/palw/integration/handover-g14-drill-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/handover-g14-native-dag-2026-10-18.md](../design/palw/integration/handover-g14-native-dag-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/handover-g14-tir-genesis-2026-10-18.md](../design/palw/integration/handover-g14-tir-genesis-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/hf-onboarding-closed-loop-matrix.md](../design/palw/integration/hf-onboarding-closed-loop-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/hugging-face-cold-panel-2026-11-11.md](../design/palw/integration/hugging-face-cold-panel-2026-11-11.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/int-11-drill-flags.md](../design/palw/integration/int-11-drill-flags.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/mac-studio-handoff-2026-10-22.md](../design/palw/integration/mac-studio-handoff-2026-10-22.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/mac-studio-values-and-measurements-2026-10-22.md](../design/palw/integration/mac-studio-values-and-measurements-2026-10-22.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/mainnet-spec-register-2026-10-12.md](../design/palw/integration/mainnet-spec-register-2026-10-12.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/model-onboarding-implementation-matrix.md](../design/palw/integration/model-onboarding-implementation-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/palw-class-activation-gate-status.md](../design/palw/integration/palw-class-activation-gate-status.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/palw-holding-lifetimes-2026-11-06.md](../design/palw/integration/palw-holding-lifetimes-2026-11-06.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/palw-refactor-plan-2026-10-21.md](../design/palw/integration/palw-refactor-plan-2026-10-21.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/palw-road-to-mainnet-2026-08-21.md](../design/palw/integration/palw-road-to-mainnet-2026-08-21.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/positive-native-assignment-native-material-namespaces-2026-11-03.md](../design/palw/integration/positive-native-assignment-native-material-namespaces-2026-11-03.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/positive-native-attempt-origin-r1.md](../design/palw/integration/positive-native-attempt-origin-r1.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/positive-native-relay-namespaces-2026-11-03.md](../design/palw/integration/positive-native-relay-namespaces-2026-11-03.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/public-one-honest-implementation-ledger.md](../design/palw/integration/public-one-honest-implementation-ledger.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/public-one-honest-vertical-implementation-plan-2026-11-10.md](../design/palw/integration/public-one-honest-vertical-implementation-plan-2026-11-10.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/public-t12-profile-candidate-2026-11-12.md](../design/palw/integration/public-t12-profile-candidate-2026-11-12.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/remaining-rfc-integration-matrix.md](../design/palw/integration/remaining-rfc-integration-matrix.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/remaining-work-2026-10-16.md](../design/palw/integration/remaining-work-2026-10-16.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/retired-code-cleanup.md](../design/palw/integration/retired-code-cleanup.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0006-0007-0008-0012-remaining-work-2026-10-15.md](../design/palw/integration/rfc-0006-0007-0008-0012-remaining-work-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0010-dormant-implementation.md](../design/palw/integration/rfc-0010-dormant-implementation.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0012-dormant-implementation.md](../design/palw/integration/rfc-0012-dormant-implementation.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0015-implementation-status-2026-10-15.md](../design/palw/integration/rfc-0015-implementation-status-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0016-implementation-status-2026-10-15.md](../design/palw/integration/rfc-0016-implementation-status-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0018-implementation-status-2026-10-15.md](../design/palw/integration/rfc-0018-implementation-status-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0051-production-wiring-2026-11-11.md](../design/palw/integration/rfc-0051-production-wiring-2026-11-11.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc-0051-read-rpc-2026-11-11.md](../design/palw/integration/rfc-0051-read-rpc-2026-11-11.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc01-38-claude-parallel-instructions-2026-10-25.md](../design/palw/integration/rfc01-38-claude-parallel-instructions-2026-10-25.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-court-signer-relay-audit-2026-10-20.md](../design/palw/integration/rfc26-court-signer-relay-audit-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-dependency-horizon-audit-2026-10-20.md](../design/palw/integration/rfc26-dependency-horizon-audit-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-native-response-duty-2026-10-20.md](../design/palw/integration/rfc26-native-response-duty-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-native-response-graph-2026-10-20.md](../design/palw/integration/rfc26-native-response-graph-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-original-service-admission-map-2026-10-21.md](../design/palw/integration/rfc26-original-service-admission-map-2026-10-21.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-service-shared-frontier-contract-2026-10-20.md](../design/palw/integration/rfc26-service-shared-frontier-contract-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-shared-frontier-volume-2026-10-20.md](../design/palw/integration/rfc26-shared-frontier-volume-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/rfc26-shared-tir-request-set-2026-10-20.md](../design/palw/integration/rfc26-shared-tir-request-set-2026-10-20.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/same-chain-update-contract-2026-11-06.md](../design/palw/integration/same-chain-update-contract-2026-11-06.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/staged-work-implementation-plan-2026-11-17.md](../design/palw/integration/staged-work-implementation-plan-2026-11-17.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/t12-base0-stuck-2026-10-26.md](../design/palw/integration/t12-base0-stuck-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/t12-daa14000-release-plan-2026-10-15.md](../design/palw/integration/t12-daa14000-release-plan-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/t12-nodeless-fixes-2026-10-26.md](../design/palw/integration/t12-nodeless-fixes-2026-10-26.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/unified-admission-implementation-plan-2026-11-17.md](../design/palw/integration/unified-admission-implementation-plan-2026-11-17.md) | 設計補助・旧提案 |
| [docs/design/palw/integration/unmerged-inventory-2026-10-15.md](../design/palw/integration/unmerged-inventory-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/models/README.md](../design/palw/models/README.md) | 設計補助・旧提案 |
| [docs/design/palw/models/beyond-weight-files.md](../design/palw/models/beyond-weight-files.md) | 設計補助・旧提案 |
| [docs/design/palw/models/k2-real-scale.md](../design/palw/models/k2-real-scale.md) | 設計補助・旧提案 |
| [docs/design/palw/models/kernel-k2-tir-v1.md](../design/palw/models/kernel-k2-tir-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/models/palw-base0-ptq-pipeline-scope.md](../design/palw/models/palw-base0-ptq-pipeline-scope.md) | 設計補助・旧提案 |
| [docs/design/palw/models/palw-practical-runtime-plan-2026-08-26.md](../design/palw/models/palw-practical-runtime-plan-2026-08-26.md) | 設計補助・旧提案 |
| [docs/design/palw/models/palw-qwen25-class-phase0.md](../design/palw/models/palw-qwen25-class-phase0.md) | 設計補助・旧提案 |
| [docs/design/palw/models/palw-two-class-plan-2026-08-21.md](../design/palw/models/palw-two-class-plan-2026-08-21.md) | 設計補助・旧提案 |
| [docs/design/palw/models/qf1/README.md](../design/palw/models/qf1/README.md) | 設計補助・旧提案 |
| [docs/design/palw/models/qf1/trace-schema.md](../design/palw/models/qf1/trace-schema.md) | 設計補助・旧提案 |
| [docs/design/palw/models/rfc-0004-part2-typed-roots.md](../design/palw/models/rfc-0004-part2-typed-roots.md) | 設計補助・旧提案 |
| [docs/design/palw/models/rfc06-genesis-declaration-index-2026-10-13.md](../design/palw/models/rfc06-genesis-declaration-index-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/models/versioned-kernels.md](../design/palw/models/versioned-kernels.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A4-CONTRACT-INTEGRATION.md](../design/palw/positive-court/A4-CONTRACT-INTEGRATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A4-HANDOFF.md](../design/palw/positive-court/A4-HANDOFF.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A4-NATIVE-BODY-R1.md](../design/palw/positive-court/A4-NATIVE-BODY-R1.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-AUX151-VALIDATION.md](../design/palw/positive-court/A6-AUX151-VALIDATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-COMMON-JOURNAL-VALIDATION.md](../design/palw/positive-court/A6-COMMON-JOURNAL-VALIDATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-DB-REOPEN-VALIDATION.md](../design/palw/positive-court/A6-DB-REOPEN-VALIDATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-NATIVE-CONNECTION.md](../design/palw/positive-court/A6-NATIVE-CONNECTION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-ORDER-COUNTERS-VALIDATION.md](../design/palw/positive-court/A6-ORDER-COUNTERS-VALIDATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-PROTECTED-TAIL-AUDIT.md](../design/palw/positive-court/A6-PROTECTED-TAIL-AUDIT.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-RECOVERY.md](../design/palw/positive-court/A6-RECOVERY.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/A6-SOURCE-REPLAY-HANDOFF.md](../design/palw/positive-court/A6-SOURCE-REPLAY-HANDOFF.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/COMMON-CONTRACT.md](../design/palw/positive-court/COMMON-CONTRACT.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/IMPLEMENTATION-ALIGNMENT.md](../design/palw/positive-court/IMPLEMENTATION-ALIGNMENT.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/IMPLEMENTATION-STATUS.md](../design/palw/positive-court/IMPLEMENTATION-STATUS.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/INTEGRATION.md](../design/palw/positive-court/INTEGRATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/MEASUREMENT.md](../design/palw/positive-court/MEASUREMENT.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/NATIVE-CONTRACT-R1.md](../design/palw/positive-court/NATIVE-CONTRACT-R1.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/NATIVE-JOURNAL-R1.md](../design/palw/positive-court/NATIVE-JOURNAL-R1.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/POLICY-DELTA.md](../design/palw/positive-court/POLICY-DELTA.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/REVISION-R2.md](../design/palw/positive-court/REVISION-R2.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/ROLE-RESERVATION-R1.md](../design/palw/positive-court/ROLE-RESERVATION-R1.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/SOURCE-AUDIT.md](../design/palw/positive-court/SOURCE-AUDIT.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/TIR-INTERCHANGE-R1.md](../design/palw/positive-court/TIR-INTERCHANGE-R1.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A0.md](../design/palw/positive-court/VALIDATION-A0.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A4-R2.md](../design/palw/positive-court/VALIDATION-A4-R2.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A4-R5.md](../design/palw/positive-court/VALIDATION-A4-R5.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A4-WIDE-SIZING.md](../design/palw/positive-court/VALIDATION-A4-WIDE-SIZING.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A4.md](../design/palw/positive-court/VALIDATION-A4.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A6-R2.md](../design/palw/positive-court/VALIDATION-A6-R2.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/VALIDATION-A6.md](../design/palw/positive-court/VALIDATION-A6.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/WIDE-Q24-INTEGRATION.md](../design/palw/positive-court/WIDE-Q24-INTEGRATION.md) | 設計補助・旧提案 |
| [docs/design/palw/positive-court/WORKSTREAMS.md](../design/palw/positive-court/WORKSTREAMS.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc-completion-audit-2026-10-17/README.md](../design/palw/rfc-completion-audit-2026-10-17/README.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc-completion-audit-2026-10-17/report_ja.md](../design/palw/rfc-completion-audit-2026-10-17/report_ja.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc-completion-audit-2026-10-17/source_evidence.md](../design/palw/rfc-completion-audit-2026-10-17/source_evidence.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc06-07-08-12-single-campaign-plan-2026-10-18.md](../design/palw/rfc06-07-08-12-single-campaign-plan-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc06-kimi-k3-runtime-gap-2026-10-18.md](../design/palw/rfc06-kimi-k3-runtime-gap-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc06-native-routing-execution-context-2026-10-18.md](../design/palw/rfc06-native-routing-execution-context-2026-10-18.md) | 設計補助・旧提案 |
| [docs/design/palw/rfc07-approved-source-bootstrap-v1-2026-10-15.md](../design/palw/rfc07-approved-source-bootstrap-v1-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/storage/capacity.md](../design/palw/storage/capacity.md) | 設計補助・旧提案 |
| [docs/design/palw/storage/ibd-generations.md](../design/palw/storage/ibd-generations.md) | 設計補助・旧提案 |
| [docs/design/palw/storage/state-inventory.md](../design/palw/storage/state-inventory.md) | 設計補助・旧提案 |
| [docs/design/palw/t12-panel-room-bind-loop-1026.md](../design/palw/t12-panel-room-bind-loop-1026.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/README.md](../design/palw/tir/README.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/algebraic-verification-measurements.md](../design/palw/tir/algebraic-verification-measurements.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/corpus-v1.md](../design/palw/tir/corpus-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/corpus-v2.md](../design/palw/tir/corpus-v2.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/evidence-transport-scope.md](../design/palw/tir/evidence-transport-scope.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/feature-requests.md](../design/palw/tir/feature-requests.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/freeze-v1.md](../design/palw/tir/freeze-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/frontend-as-data-v1.md](../design/palw/tir/frontend-as-data-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/generic-frontend-v1.md](../design/palw/tir/generic-frontend-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/gpu-integer-backend.md](../design/palw/tir/gpu-integer-backend.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-census-report-2026-10-04-update1.md](../design/palw/tir/hf-census-report-2026-10-04-update1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-census-report-2026-10-04.md](../design/palw/tir/hf-census-report-2026-10-04.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-census-report-2026-10-08.md](../design/palw/tir/hf-census-report-2026-10-08.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-census-v1.md](../design/palw/tir/hf-census-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-coverage-gaps-hfx-2026-10-08.md](../design/palw/tir/hf-coverage-gaps-hfx-2026-10-08.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/hf-coverage.md](../design/palw/tir/hf-coverage.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/launch/README.md](../design/palw/tir/launch/README.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/launch/native39-operations.md](../design/palw/tir/launch/native39-operations.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/model-adapter-v1.md](../design/palw/tir/model-adapter-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/pgm1-runtime-completion.md](../design/palw/tir/pgm1-runtime-completion.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/pgm1-runtime-handoff.md](../design/palw/tir/pgm1-runtime-handoff.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/phase-f-integration.md](../design/palw/tir/phase-f-integration.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/ref2-findings.md](../design/palw/tir/ref2-findings.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/rfc0002-implementation.md](../design/palw/tir/rfc0002-implementation.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/rfc0002-remaining-work-2026-10-15.md](../design/palw/tir/rfc0002-remaining-work-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/runtime-residency.md](../design/palw/tir/runtime-residency.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/source-backed-complete-frontend28.md](../design/palw/tir/source-backed-complete-frontend28.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/source-profile38-and-runtime-acquisition.md](../design/palw/tir/source-profile38-and-runtime-acquisition.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/task-heads-profile-v1.md](../design/palw/tir/task-heads-profile-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/tensor-store-bench.md](../design/palw/tir/tensor-store-bench.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/tensor-store.md](../design/palw/tir/tensor-store.md) | 設計補助・旧提案 |
| [docs/design/palw/tir/tir-frontend-pack-v1.md](../design/palw/tir/tir-frontend-pack-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/tooling/README.md](../design/palw/tooling/README.md) | 設計補助・旧提案 |
| [docs/design/palw/tooling/palw-user-interactions.md](../design/palw/tooling/palw-user-interactions.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/README.md](../design/palw/verification/README.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/beacon-source-opt-in-reservation.md](../design/palw/verification/beacon-source-opt-in-reservation.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/court-model-scope-v1.md](../design/palw/verification/court-model-scope-v1.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/da16-transport-and-provider-court.md](../design/palw/verification/da16-transport-and-provider-court.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/legacy-route-g14-filer.md](../design/palw/verification/legacy-route-g14-filer.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/legacy-route-g14-held-da.md](../design/palw/verification/legacy-route-g14-held-da.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/misaka-palw-model-adjudicability-guide-v0.1-ja.md](../design/palw/verification/misaka-palw-model-adjudicability-guide-v0.1-ja.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/misaka-palw-slash-protocol-design-v0.1.md](../design/palw/verification/misaka-palw-slash-protocol-design-v0.1.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/opv-beacon-bootstrap.md](../design/palw/verification/opv-beacon-bootstrap.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/pesg-b-detection-bounds.md](../design/palw/verification/pesg-b-detection-bounds.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/rfc-0007-panel-frozen-source-subject-2026-10-11.md](../design/palw/verification/rfc-0007-panel-frozen-source-subject-2026-10-11.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/rfc06-memory-routing-court-v2-source-plan-2026-10-15.md](../design/palw/verification/rfc06-memory-routing-court-v2-source-plan-2026-10-15.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/rfc07-panel-paid-consumer-2026-10-13.md](../design/palw/verification/rfc07-panel-paid-consumer-2026-10-13.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/rfc08-panel-signed-lifetime-v2-implementation-2026-10-14.md](../design/palw/verification/rfc08-panel-signed-lifetime-v2-implementation-2026-10-14.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/shard-rfc6-10.md](../design/palw/verification/shard-rfc6-10.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/t12-int10-court-window-review.md](../design/palw/verification/t12-int10-court-window-review.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/t12-panel-backlog-1001.md](../design/palw/verification/t12-panel-backlog-1001.md) | 設計補助・旧提案 |
| [docs/design/palw/verification/t12-panel-backlog-1003.md](../design/palw/verification/t12-panel-backlog-1003.md) | 設計補助・旧提案 |
| [docs/design/palw/vm/gate-report-2026-10.md](../design/palw/vm/gate-report-2026-10.md) | 設計補助・旧提案 |
| [docs/design/pq/README.md](../design/pq/README.md) | 設計補助・旧提案 |
| [docs/design/pq/hash64-migration-inventory.md](../design/pq/hash64-migration-inventory.md) | 設計補助・旧提案 |
| [docs/design/pq/kaspa-pq-design-mldsa87.md](../design/pq/kaspa-pq-design-mldsa87.md) | 設計補助・旧提案 |
| [docs/design/serving/README.md](../design/serving/README.md) | 設計補助・旧提案 |
| [docs/design/serving/rfc1-serving-surface.md](../design/serving/rfc1-serving-surface.md) | 設計補助・旧提案 |
| [docs/design/tools/README.md](../design/tools/README.md) | 設計補助・旧提案 |
| [docs/design/tools/misaka-probe-dev-handoff-ja.md](../design/tools/misaka-probe-dev-handoff-ja.md) | 設計補助・旧提案 |
| [docs/devnet/palw-release-readiness.md](../devnet/palw-release-readiness.md) | 版別の試験・計画・履歴 |
| [docs/devnet/palw-testnet-fleet.md](../devnet/palw-testnet-fleet.md) | 版別の試験・計画・履歴 |
| [docs/devnet/palw-testnet-holder.md](../devnet/palw-testnet-holder.md) | 版別の試験・計画・履歴 |
| [docs/devnet/palw-testnet-legacy-routes.md](../devnet/palw-testnet-legacy-routes.md) | 版別の試験・計画・履歴 |
| [docs/devnet/palw-testnet-mad2.md](../devnet/palw-testnet-mad2.md) | 版別の試験・計画・履歴 |
| [docs/devnet/palw-testnet-spec-audit.md](../devnet/palw-testnet-spec-audit.md) | 版別の試験・計画・履歴 |
| [docs/devnet/testnet-launch-execution-plan.md](../devnet/testnet-launch-execution-plan.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/accepted-declaration-atomic-commit-2026-11-11/README.md](../evidence/palw/accepted-declaration-atomic-commit-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/batch-plain-output-consumers-2026-11-11/README.md](../evidence/palw/batch-plain-output-consumers-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/batch-plain-output-paid-terminal-2026-11-11/README.md](../evidence/palw/batch-plain-output-paid-terminal-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/batch-plain-output-rollback-holds-2026-11-11/README.md](../evidence/palw/batch-plain-output-rollback-holds-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/batch-plain-output-submission-2026-11-11/README.md](../evidence/palw/batch-plain-output-submission-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/batch-plain-output-transport-2026-11-11/README.md](../evidence/palw/batch-plain-output-transport-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/hf-cold-model-replay-2026-11-11/README.md](../evidence/palw/hf-cold-model-replay-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/initial-manifest-request-booking-2026-11-11/README.md](../evidence/palw/initial-manifest-request-booking-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/legacy-tfp1-public-replay-2026-11-11/README.md](../evidence/palw/legacy-tfp1-public-replay-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/legacy-tfp1-public-replay-2026-11-11/remaining-connections.md](../evidence/palw/legacy-tfp1-public-replay-2026-11-11/remaining-connections.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/manifest-ordered-replay-2026-11-11/README.md](../evidence/palw/manifest-ordered-replay-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/mas1-qf1-native-2026-11-21/README.md](../evidence/palw/mas1-qf1-native-2026-11-21/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/mas1-qf1-native-2026-11-21/t12-handoff-2026-11-22.md](../evidence/palw/mas1-qf1-native-2026-11-21/t12-handoff-2026-11-22.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/mas1-qf1-native-2026-11-21/t12-implementation-checkpoint.md](../evidence/palw/mas1-qf1-native-2026-11-21/t12-implementation-checkpoint.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/model-burn-pause-planner-2026-11-11/README.md](../evidence/palw/model-burn-pause-planner-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/ordinary-tfp1-trace-publication-2026-11-11/README.md](../evidence/palw/ordinary-tfp1-trace-publication-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/ordinary-tfp1-trace-publication-2026-11-11/remaining-connections.md](../evidence/palw/ordinary-tfp1-trace-publication-2026-11-11/remaining-connections.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/paid-manifest-native-writer-2026-11-11/README.md](../evidence/palw/paid-manifest-native-writer-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/paired-original-paid-continuation-2026-11-11/README.md](../evidence/palw/paired-original-paid-continuation-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/plain-tokenizer-batch-reservation-2026-11-11/README.md](../evidence/palw/plain-tokenizer-batch-reservation-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/protected-batch-capacity-2026-11-11/README.md](../evidence/palw/protected-batch-capacity-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/protected-batch-capacity-2026-11-11/next-native-pairing.md](../evidence/palw/protected-batch-capacity-2026-11-11/next-native-pairing.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/selection-batch-planning-2026-11-11/README.md](../evidence/palw/selection-batch-planning-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/selection-material-continuation-2026-11-11/README.md](../evidence/palw/selection-material-continuation-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/selection-native-notice-2026-11-11/README.md](../evidence/palw/selection-native-notice-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/selection-preclaim-common-booking-2026-11-11/README.md](../evidence/palw/selection-preclaim-common-booking-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/selection-source-duty-2026-11-11/README.md](../evidence/palw/selection-source-duty-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/studio-main-claim-2026-11-20/README.md](../evidence/palw/studio-main-claim-2026-11-20/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/studio-winning-receipt-2026-11-20/README.md](../evidence/palw/studio-winning-receipt-2026-11-20/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tb1-moe2-native-2026-11-21/README.md](../evidence/palw/tb1-moe2-native-2026-11-21/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfo3-genesis-award-2026-11-24/s3-difficulty.md](../evidence/palw/tfo3-genesis-award-2026-11-24/s3-difficulty.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfo3-native-pairing-2026-11-11/README.md](../evidence/palw/tfo3-native-pairing-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfo3-native-pairing-2026-11-11/complete-profile-gaps.md](../evidence/palw/tfo3-native-pairing-2026-11-11/complete-profile-gaps.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfo3-native-pairing-2026-11-11/prompt-form-replay-notes.md](../evidence/palw/tfo3-native-pairing-2026-11-11/prompt-form-replay-notes.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-admission-checkpoint-2026-11-11/README.md](../evidence/palw/tfp1-admission-checkpoint-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-atomic-original-records-2026-11-11/README.md](../evidence/palw/tfp1-atomic-original-records-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-dedicated-frame-atomic-storage-2026-11-11/README.md](../evidence/palw/tfp1-dedicated-frame-atomic-storage-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-entry-order-boundary-2026-11-11/README.md](../evidence/palw/tfp1-entry-order-boundary-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-hf-descriptor-2026-11-11/README.md](../evidence/palw/tfp1-hf-descriptor-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-initial-supply-funding-2026-11-11/README.md](../evidence/palw/tfp1-initial-supply-funding-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-literal-manifest-carrier-2026-11-11/README.md](../evidence/palw/tfp1-literal-manifest-carrier-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-local-insertion-undo-2026-11-11/README.md](../evidence/palw/tfp1-local-insertion-undo-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-admission-fee-floor-2026-11-11/README.md](../evidence/palw/tfp1-native-admission-fee-floor-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-history-boundary-2026-11-11/README.md](../evidence/palw/tfp1-native-history-boundary-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-original-link-2026-11-11/README.md](../evidence/palw/tfp1-native-original-link-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-retention-consumers-2026-11-11/README.md](../evidence/palw/tfp1-native-retention-consumers-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-trace-budget-2026-11-11/README.md](../evidence/palw/tfp1-native-trace-budget-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-native-utxo-handoff-2026-11-11/README.md](../evidence/palw/tfp1-native-utxo-handoff-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-ordered-prefix-replay-2026-11-11/README.md](../evidence/palw/tfp1-ordered-prefix-replay-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-ordered-replay-budget-2026-11-11/README.md](../evidence/palw/tfp1-ordered-replay-budget-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-preclaim-protected-booking-2026-11-11/README.md](../evidence/palw/tfp1-preclaim-protected-booking-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-protected-role-booking-2026-11-11/README.md](../evidence/palw/tfp1-protected-role-booking-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-protected-service-publication-2026-11-11/README.md](../evidence/palw/tfp1-protected-service-publication-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-rooted-material-case-2026-11-11/README.md](../evidence/palw/tfp1-rooted-material-case-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-service-graph-binding-2026-11-11/README.md](../evidence/palw/tfp1-service-graph-binding-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tfp1-service-persistence-2026-11-11/README.md](../evidence/palw/tfp1-service-persistence-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-material-codec-2026-11-11/README.md](../evidence/palw/tokenizer-material-codec-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-linux-fixed-2026-11-11/README.md](../evidence/palw/tokenizer-registration-linux-fixed-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-linux-native-2026-11-11/README.md](../evidence/palw/tokenizer-registration-linux-native-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-linux-parser-2026-11-11/README.md](../evidence/palw/tokenizer-registration-linux-parser-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-mass-2026-11-11/README.md](../evidence/palw/tokenizer-registration-mass-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-native-candidate-2026-11-11/README.md](../evidence/palw/tokenizer-registration-native-candidate-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/evidence/palw/tokenizer-registration-physical-db-actual-2026-11-11/README.md](../evidence/palw/tokenizer-registration-physical-db-actual-2026-11-11/README.md) | 版別の試験・計画・履歴 |
| [docs/getting-started/README.md](../getting-started/README.md) | 参加・運用の入口 |
| [docs/getting-started/build.md](../getting-started/build.md) | 参加・運用の入口 |
| [docs/getting-started/mining.md](../getting-started/mining.md) | 参加・運用の入口 |
| [docs/getting-started/run-node.md](../getting-started/run-node.md) | 参加・運用の入口 |
| [docs/getting-started/testing.md](../getting-started/testing.md) | 参加・運用の入口 |
| [docs/getting-started/validator.md](../getting-started/validator.md) | 参加・運用の入口 |
| [docs/governance/README.md](../governance/README.md) | 分野別の補助資料 |
| [docs/governance/design-freeze.md](../governance/design-freeze.md) | 分野別の補助資料 |
| [docs/governance/document-lifecycle.md](../governance/document-lifecycle.md) | 分野別の補助資料 |
| [docs/governance/fractional-position-economics-transition.md](../governance/fractional-position-economics-transition.md) | 分野別の補助資料 |
| [docs/governance/model-admission-bft-transition.md](../governance/model-admission-bft-transition.md) | 分野別の補助資料 |
| [docs/governance/model-admission-safety-transition.md](../governance/model-admission-safety-transition.md) | 分野別の補助資料 |
| [docs/governance/model-option-economics-transition.md](../governance/model-option-economics-transition.md) | 分野別の補助資料 |
| [docs/governance/model-retirement-transition.md](../governance/model-retirement-transition.md) | 分野別の補助資料 |
| [docs/governance/palw-tb1-fow1-transition.md](../governance/palw-tb1-fow1-transition.md) | 分野別の補助資料 |
| [docs/governance/parameter-register.md](../governance/parameter-register.md) | 分野別の補助資料 |
| [docs/governance/post-mainnet-scope.md](../governance/post-mainnet-scope.md) | 分野別の補助資料 |
| [docs/governance/qwen-fow1-profile-transition.md](../governance/qwen-fow1-profile-transition.md) | 分野別の補助資料 |
| [docs/governance/templates/README.md](../governance/templates/README.md) | 分野別の補助資料 |
| [docs/governance/templates/adr-decision-rationale.md](../governance/templates/adr-decision-rationale.md) | 分野別の補助資料 |
| [docs/governance/templates/adr-major-change.md](../governance/templates/adr-major-change.md) | 分野別の補助資料 |
| [docs/governance/templates/parameter-change.md](../governance/templates/parameter-change.md) | 分野別の補助資料 |
| [docs/governance/templates/rfc-major-change.md](../governance/templates/rfc-major-change.md) | 分野別の補助資料 |
| [docs/guides/palw-cli.md](../guides/palw-cli.md) | 版別の運用・設計資料 |
| [docs/guides/palw-panel-da-disclosure.md](../guides/palw-panel-da-disclosure.md) | 版別の運用・設計資料 |
| [docs/guides/t12-participation-guide.md](../guides/t12-participation-guide.md) | 版別の運用・設計資料 |
| [docs/maintenance/README.md](README.md) | 索引・状態・文書管理 |
| [docs/maintenance/catalog.md](catalog.md) | 索引・状態・文書管理 |
| [docs/maintenance/numbering.md](numbering.md) | 索引・状態・文書管理 |
| [docs/maintenance/path-map.md](path-map.md) | 索引・状態・文書管理 |
| [docs/maintenance/reorganization-summary.md](reorganization-summary.md) | 索引・状態・文書管理 |
| [docs/operations/README.md](../operations/README.md) | 分野別の補助資料 |
| [docs/operations/evm/README.md](../operations/evm/README.md) | 分野別の補助資料 |
| [docs/operations/evm/connecting-ethereum-tooling.md](../operations/evm/connecting-ethereum-tooling.md) | 分野別の補助資料 |
| [docs/operations/evm/misaka-evm-flat-backend-runbook-v0.1.md](../operations/evm/misaka-evm-flat-backend-runbook-v0.1.md) | 分野別の補助資料 |
| [docs/operations/mining/README.md](../operations/mining/README.md) | 版別の運用・設計資料 |
| [docs/operations/mining/testnet12-join-mining.md](../operations/mining/testnet12-join-mining.md) | 版別の運用・設計資料 |
| [docs/operations/models/README.md](../operations/models/README.md) | 参加・運用の入口 |
| [docs/operations/models/genesis-6-qwen38-27b-palwart.md](../operations/models/genesis-6-qwen38-27b-palwart.md) | 版別の運用・設計資料 |
| [docs/operations/models/model-requests.md](../operations/models/model-requests.md) | 版別の運用・設計資料 |
| [docs/operations/models/palw-add-a-model-runbook.md](../operations/models/palw-add-a-model-runbook.md) | 版別の運用・設計資料 |
| [docs/operations/models/palw-model-onboarding-sdk.md](../operations/models/palw-model-onboarding-sdk.md) | 版別の運用・設計資料 |
| [docs/operations/node/README.md](../operations/node/README.md) | 分野別の補助資料 |
| [docs/operations/node/archival.md](../operations/node/archival.md) | 分野別の補助資料 |
| [docs/operations/node/misaka-miner-address-check-ja.md](../operations/node/misaka-miner-address-check-ja.md) | 分野別の補助資料 |
| [docs/operations/node/misaka-probe-usage-ja.md](../operations/node/misaka-probe-usage-ja.md) | 分野別の補助資料 |
| [docs/operations/node/node-liveness-probe.md](../operations/node/node-liveness-probe.md) | 分野別の補助資料 |
| [docs/operations/releases/README.md](../operations/releases/README.md) | 分野別の補助資料 |
| [docs/operations/releases/mainnet-readiness.md](../operations/releases/mainnet-readiness.md) | 分野別の補助資料 |
| [docs/operations/releases/release-notes-pending.md](../operations/releases/release-notes-pending.md) | 分野別の補助資料 |
| [docs/operations/releases/release-process.md](../operations/releases/release-process.md) | 分野別の補助資料 |
| [docs/operations/serving/README.md](../operations/serving/README.md) | 分野別の補助資料 |
| [docs/operations/serving/palw-freeprompt-gateway.md](../operations/serving/palw-freeprompt-gateway.md) | 分野別の補助資料 |
| [docs/operations/tonic-encoder-buffers.md](../operations/tonic-encoder-buffers.md) | 分野別の補助資料 |
| [docs/reference/README.md](../reference/README.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/README.md](../reference/api/fp-job-v4/README.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/job-v4-wire-spec.md](../reference/api/fp-job-v4/job-v4-wire-spec.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/migration-guide.md](../reference/api/fp-job-v4/migration-guide.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/operator-one-pager.md](../reference/api/fp-job-v4/operator-one-pager.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/release-notes-draft.md](../reference/api/fp-job-v4/release-notes-draft.md) | 分野別の補助資料 |
| [docs/reference/api/fp-job-v4/rollback-emergency.md](../reference/api/fp-job-v4/rollback-emergency.md) | 分野別の補助資料 |
| [docs/reference/api/openai-compatible/README.md](../reference/api/openai-compatible/README.md) | 分野別の補助資料 |
| [docs/reference/api/openai-compatible/v1/README.md](../reference/api/openai-compatible/v1/README.md) | 分野別の補助資料 |
| [docs/reference/configuration/README.md](../reference/configuration/README.md) | 分野別の補助資料 |
| [docs/reference/configuration/override-params.md](../reference/configuration/override-params.md) | 分野別の補助資料 |
| [docs/reference/evm/README.md](../reference/evm/README.md) | 分野別の補助資料 |
| [docs/reference/evm/ethereum-rpc-compat-matrix.md](../reference/evm/ethereum-rpc-compat-matrix.md) | 分野別の補助資料 |
| [docs/reference/evm/evm-differences-from-ethereum.md](../reference/evm/evm-differences-from-ethereum.md) | 分野別の補助資料 |
| [docs/reference/evm/misaka-evm-wallet-profile-v1.md](../reference/evm/misaka-evm-wallet-profile-v1.md) | 分野別の補助資料 |
| [docs/reference/explorer/2026-09-21-ctx2m-verifier-seats.md](../reference/explorer/2026-09-21-ctx2m-verifier-seats.md) | 分野別の補助資料 |
| [docs/reference/explorer/README.md](../reference/explorer/README.md) | 版別の試験・計画・履歴 |
| [docs/reference/explorer/user-dictionary.md](../reference/explorer/user-dictionary.md) | 分野別の補助資料 |
| [docs/reference/manifests/README.md](../reference/manifests/README.md) | 分野別の補助資料 |
| [docs/reference/manifests/components-manifest.md](../reference/manifests/components-manifest.md) | 分野別の補助資料 |
| [docs/reference/models/README.md](../reference/models/README.md) | 分野別の補助資料 |
| [docs/reference/models/qwen25-a16-2m-held-artifact.md](../reference/models/qwen25-a16-2m-held-artifact.md) | 分野別の補助資料 |
| [docs/reference/models/qwen36-2m-held-artifact.md](../reference/models/qwen36-2m-held-artifact.md) | 分野別の補助資料 |
| [docs/reference/palw-tb1/v1/README.md](../reference/palw-tb1/v1/README.md) | 分野別の補助資料 |
| [docs/reference/palw/README.md](../reference/palw/README.md) | 分野別の補助資料 |
| [docs/reference/palw/palw-derived-artifacts.md](../reference/palw/palw-derived-artifacts.md) | 分野別の補助資料 |
| [docs/reference/palw/palw-extension-envelope.md](../reference/palw/palw-extension-envelope.md) | 分野別の補助資料 |
| [docs/reference/palw/palw-fp-on-registered-classes.md](../reference/palw/palw-fp-on-registered-classes.md) | 分野別の補助資料 |
| [docs/reference/palw/palw-registry-map.md](../reference/palw/palw-registry-map.md) | 分野別の補助資料 |
| [docs/rfc/0001-principles-and-governance.md](../rfc/0001-principles-and-governance.md) | 現行仕様・採否判断 |
| [docs/rfc/0002-tensor-ir-kernels-and-runtime.md](../rfc/0002-tensor-ir-kernels-and-runtime.md) | 現行仕様・採否判断 |
| [docs/rfc/0003-jobs-tokenizers-and-generation.md](../rfc/0003-jobs-tokenizers-and-generation.md) | 現行仕様・採否判断 |
| [docs/rfc/0004-fow1-execution-and-ticket.md](../rfc/0004-fow1-execution-and-ticket.md) | 現行仕様・採否判断 |
| [docs/rfc/0005-qf1-qwen3-execution-profile.md](../rfc/0005-qf1-qwen3-execution-profile.md) | 現行仕様・採否判断 |
| [docs/rfc/0006-tb1-randomness-and-release.md](../rfc/0006-tb1-randomness-and-release.md) | 現行仕様・採否判断 |
| [docs/rfc/0007-bft-model-admission.md](../rfc/0007-bft-model-admission.md) | 現行仕様・採否判断 |
| [docs/rfc/0008-g14-panel-and-verification.md](../rfc/0008-g14-panel-and-verification.md) | 現行仕様・採否判断 |
| [docs/rfc/0009-court-and-claim-final.md](../rfc/0009-court-and-claim-final.md) | 現行仕様・採否判断 |
| [docs/rfc/0010-materials-and-funded-delivery.md](../rfc/0010-materials-and-funded-delivery.md) | 現行仕様・採否判断 |
| [docs/rfc/0011-gate-c-and-consensus-credit.md](../rfc/0011-gate-c-and-consensus-credit.md) | 現行仕様・採否判断 |
| [docs/rfc/0012-bonds-budgets-and-slashing.md](../rfc/0012-bonds-budgets-and-slashing.md) | 現行仕様・採否判断 |
| [docs/rfc/0013-model-work-accounting.md](../rfc/0013-model-work-accounting.md) | 現行仕様・採否判断 |
| [docs/rfc/0014-exec-schedule-and-capacity.md](../rfc/0014-exec-schedule-and-capacity.md) | 現行仕様・採否判断 |
| [docs/rfc/0015-dag-blocks-and-settlement.md](../rfc/0015-dag-blocks-and-settlement.md) | 現行仕様・採否判断 |
| [docs/rfc/0016-position-market-and-rewards.md](../rfc/0016-position-market-and-rewards.md) | 現行仕様・採否判断 |
| [docs/rfc/0017-model-stop-and-retirement.md](../rfc/0017-model-stop-and-retirement.md) | 現行仕様・採否判断 |
| [docs/rfc/0018-storage-pruning-and-ibd.md](../rfc/0018-storage-pruning-and-ibd.md) | 現行仕様・採否判断 |
| [docs/rfc/0019-clients-rpc-and-diagnostics.md](../rfc/0019-clients-rpc-and-diagnostics.md) | 現行仕様・採否判断 |
| [docs/rfc/0020-devnet-release-and-migration.md](../rfc/0020-devnet-release-and-migration.md) | 現行仕様・採否判断 |
| [docs/rfc/INDEX.md](../rfc/INDEX.md) | 索引・状態・文書管理 |
| [docs/rfc/MAPPING.md](../rfc/MAPPING.md) | 索引・状態・文書管理 |
| [docs/rfc/README.md](../rfc/README.md) | 索引・状態・文書管理 |
| [docs/rfc/TOPICS.md](../rfc/TOPICS.md) | 索引・状態・文書管理 |
| [docs/security/README.md](../security/README.md) | 分野別の補助資料 |
| [docs/security/palw/palw-rc-threat-model.md](../security/palw/palw-rc-threat-model.md) | 分野別の補助資料 |
| [docs/security/public-deployment-hardening.md](../security/public-deployment-hardening.md) | 分野別の補助資料 |
| [docs/spec/README.md](../spec/README.md) | 分野別の補助資料 |
| [docs/spec/palw/04b-tensor-ir.md](../spec/palw/04b-tensor-ir.md) | 分野別の補助資料 |
| [docs/spec/palw/17-model-improvement.md](../spec/palw/17-model-improvement.md) | 分野別の補助資料 |
| [docs/spec/palw/18-inference-surface.md](../spec/palw/18-inference-surface.md) | 分野別の補助資料 |
| [docs/spec/palw/18-layer-sharded-panels.md](../spec/palw/18-layer-sharded-panels.md) | 分野別の補助資料 |
| [docs/spec/palw/18-verification-certificates.md](../spec/palw/18-verification-certificates.md) | 分野別の補助資料 |
| [docs/spec/palw/README.md](../spec/palw/README.md) | 分野別の補助資料 |
| [docs/spec/palw/block-opportunity.md](../spec/palw/block-opportunity.md) | 分野別の補助資料 |
| [docs/spec/palw/bond-budgets.md](../spec/palw/bond-budgets.md) | 分野別の補助資料 |
| [docs/spec/palw/claim-certification.md](../spec/palw/claim-certification.md) | 分野別の補助資料 |
| [docs/spec/palw/model-allocation.md](../spec/palw/model-allocation.md) | 分野別の補助資料 |
| [docs/spec/palw/model-tiers.md](../spec/palw/model-tiers.md) | 分野別の補助資料 |
| [docs/spec/pq/kaspa-pq-spec.md](../spec/pq/kaspa-pq-spec.md) | 分野別の補助資料 |
| [docs/testing/README.md](../testing/README.md) | 版別の試験・計画・履歴 |
| [docs/testing/mtp-epoch2-partition-policy.md](../testing/mtp-epoch2-partition-policy.md) | 版別の試験・計画・履歴 |
| [docs/testing/palw/README.md](../testing/palw/README.md) | 版別の試験・計画・履歴 |
| [docs/testing/palw/palw-court-round-trip-drill.md](../testing/palw/palw-court-round-trip-drill.md) | 版別の試験・計画・履歴 |
| [docs/testing/palw/palw-round-exec-additional-acceptance-2026-10-10.md](../testing/palw/palw-round-exec-additional-acceptance-2026-10-10.md) | 版別の試験・計画・履歴 |
| [docs/testing/pq/README.md](../testing/pq/README.md) | 版別の試験・計画・履歴 |
| [docs/testing/pq/kaspa-pq-mldsa87-verification-runbook.md](../testing/pq/kaspa-pq-mldsa87-verification-runbook.md) | 版別の試験・計画・履歴 |
| [docs/testing/pq/test-plan-kaspa-pq.md](../testing/pq/test-plan-kaspa-pq.md) | 版別の試験・計画・履歴 |
| [docs/testing/public-testnet-soak.md](../testing/public-testnet-soak.md) | 版別の試験・計画・履歴 |
| [docs/testing/rfc19-devnet-model-add-local-llm-2026-10-18.md](../testing/rfc19-devnet-model-add-local-llm-2026-10-18.md) | 版別の試験・計画・履歴 |
| [docs/testing/testnet10-update-2026-08-10.md](../testing/testnet10-update-2026-08-10.md) | 版別の試験・計画・履歴 |
| [docs/testing/vps-regression-fixture.md](../testing/vps-regression-fixture.md) | 版別の試験・計画・履歴 |

## examples (1)

| ファイル | 用途 |
| --- | --- |
| [examples/evm/README.md](../../examples/evm/README.md) | コンポーネント・ツール別資料 |

## kaspad (1)

| ファイル | 用途 |
| --- | --- |
| [kaspad/README.md](../../kaspad/README.md) | コンポーネント・ツール別資料 |

## misaka (32)

| ファイル | 用途 |
| --- | --- |
| [misaka/apps/cli/README.md](../../misaka/apps/cli/README.md) | コンポーネント・ツール別資料 |
| [misaka/apps/cli/src/setup/README.md](../../misaka/apps/cli/src/setup/README.md) | コンポーネント・ツール別資料 |
| [misaka/evm/contracts/misaka-model/README.md](../../misaka/evm/contracts/misaka-model/README.md) | コンポーネント・ツール別資料 |
| [misaka/evm/contracts/nft/BUILD.md](../../misaka/evm/contracts/nft/BUILD.md) | コンポーネント・ツール別資料 |
| [misaka/evm/contracts/pq-account/README.md](../../misaka/evm/contracts/pq-account/README.md) | コンポーネント・ツール別資料 |
| [misaka/palw/positive-accounting-node/README.md](../../misaka/palw/positive-accounting-node/README.md) | コンポーネント・ツール別資料 |
| [misaka/palw/positive-accounting/README.md](../../misaka/palw/positive-accounting/README.md) | コンポーネント・ツール別資料 |
| [misaka/palw/positive-accounting/evidence/independent-phase2/README.md](../../misaka/palw/positive-accounting/evidence/independent-phase2/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase10-worker-payment-purpose/README.md](../../misaka/palw/positive-accounting/evidence/phase10-worker-payment-purpose/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase11-restore-fixture/README.md](../../misaka/palw/positive-accounting/evidence/phase11-restore-fixture/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase12-leaf-standard-stack/README.md](../../misaka/palw/positive-accounting/evidence/phase12-leaf-standard-stack/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase3-registered-final/README.md](../../misaka/palw/positive-accounting/evidence/phase3-registered-final/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase4-native-rows/README.md](../../misaka/palw/positive-accounting/evidence/phase4-native-rows/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase5-positive-funds/README.md](../../misaka/palw/positive-accounting/evidence/phase5-positive-funds/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase6-shared-source-due/README.md](../../misaka/palw/positive-accounting/evidence/phase6-shared-source-due/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase7-recovery-receipt/README.md](../../misaka/palw/positive-accounting/evidence/phase7-recovery-receipt/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase8-source-noop-recheck/README.md](../../misaka/palw/positive-accounting/evidence/phase8-source-noop-recheck/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-accounting/evidence/phase9-existing-entitlements/README.md](../../misaka/palw/positive-accounting/evidence/phase9-existing-entitlements/README.md) | 版別の試験・計画・履歴 |
| [misaka/palw/positive-recovery/README.md](../../misaka/palw/positive-recovery/README.md) | コンポーネント・ツール別資料 |
| [misaka/palw/tir/exec/A1-AUTH-SOURCE-FACTORY-DELTA.md](../../misaka/palw/tir/exec/A1-AUTH-SOURCE-FACTORY-DELTA.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-FULL-NODE-EXACT-DRAFT.md](../../misaka/palw/tir/exec/A1-FULL-NODE-EXACT-DRAFT.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-FULL-RELATION-PROTOTYPE.md](../../misaka/palw/tir/exec/A1-FULL-RELATION-PROTOTYPE.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-HANDOFF.md](../../misaka/palw/tir/exec/A1-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-NEXT-STAGE-HANDOFF.md](../../misaka/palw/tir/exec/A1-NEXT-STAGE-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-PRODUCTION-PORT-HANDOFF.md](../../misaka/palw/tir/exec/A1-PRODUCTION-PORT-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-RANGE-SUPPORT-HANDOFF.md](../../misaka/palw/tir/exec/A1-RANGE-SUPPORT-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-TIR-ROW-PROFILE-V2-HANDOFF.md](../../misaka/palw/tir/exec/A1-TIR-ROW-PROFILE-V2-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-TRAINED-NATIVE-CARRIER-HANDOFF.md](../../misaka/palw/tir/exec/A1-TRAINED-NATIVE-CARRIER-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-WIDE-ADMISSION-V2-HANDOFF.md](../../misaka/palw/tir/exec/A1-WIDE-ADMISSION-V2-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-WIDE-NATIVE-REGISTRATION-HANDOFF.md](../../misaka/palw/tir/exec/A1-WIDE-NATIVE-REGISTRATION-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/palw/tir/exec/A1-WIDE-STEP-V2-HANDOFF.md](../../misaka/palw/tir/exec/A1-WIDE-STEP-V2-HANDOFF.md) | 版別の試験・計画・履歴 |
| [misaka/pq/validator/README.md](../../misaka/pq/validator/README.md) | コンポーネント・ツール別資料 |

## notify (1)

| ファイル | 用途 |
| --- | --- |
| [notify/src/subscription/processing.md](../../notify/src/subscription/processing.md) | コンポーネント・ツール別資料 |

## rpc (1)

| ファイル | 用途 |
| --- | --- |
| [rpc/core/src/api/Extending RpcApi.md](../../rpc/core/src/api/Extending%20RpcApi.md) | コンポーネント・ツール別資料 |

## scripts (3)

| ファイル | 用途 |
| --- | --- |
| [scripts/README.md](../../scripts/README.md) | コンポーネント・ツール別資料 |
| [scripts/drills/payload_load/README.md](../../scripts/drills/payload_load/README.md) | コンポーネント・ツール別資料 |
| [scripts/models/README.md](../../scripts/models/README.md) | コンポーネント・ツール別資料 |

## testing (9)

| ファイル | 用途 |
| --- | --- |
| [testing/positive-court-a7/README.md](../../testing/positive-court-a7/README.md) | 版別の試験・計画・履歴 |
| [testing/positive-court-a7/REAL-LLM-CLASS-ANALYSIS.md](../../testing/positive-court-a7/REAL-LLM-CLASS-ANALYSIS.md) | 版別の試験・計画・履歴 |
| [testing/positive-court-a7/REAL-LLM-REPRO.md](../../testing/positive-court-a7/REAL-LLM-REPRO.md) | 版別の試験・計画・履歴 |
| [testing/positive-court-a7/test-compatible-llm-audit.md](../../testing/positive-court-a7/test-compatible-llm-audit.md) | 版別の試験・計画・履歴 |
| [testing/reference/palw-base0-ref2/README.md](../../testing/reference/palw-base0-ref2/README.md) | 版別の試験・計画・履歴 |
| [testing/reference/palw-reference2/README.md](../../testing/reference/palw-reference2/README.md) | 版別の試験・計画・履歴 |
| [testing/transport-memory/INBOUND-INTEGRATION.md](../../testing/transport-memory/INBOUND-INTEGRATION.md) | 版別の試験・計画・履歴 |
| [testing/transport-memory/README.md](../../testing/transport-memory/README.md) | 版別の試験・計画・履歴 |
| [testing/transport-memory/REMAINING.md](../../testing/transport-memory/REMAINING.md) | 版別の試験・計画・履歴 |

## tools (2)

| ファイル | 用途 |
| --- | --- |
| [tools/drills/tir/README.md](../../tools/drills/tir/README.md) | コンポーネント・ツール別資料 |
| [tools/tokenizer-registration-probe/README.md](../../tools/tokenizer-registration-probe/README.md) | コンポーネント・ツール別資料 |

## vendor (2)

| ファイル | 用途 |
| --- | --- |
| [vendor/tonic/MISAKA-DECODE-MEMORY.md](../../vendor/tonic/MISAKA-DECODE-MEMORY.md) | 同梱依存の資料 |
| [vendor/tonic/README.md](../../vendor/tonic/README.md) | 同梱依存の資料 |

## wallet (2)

| ファイル | 用途 |
| --- | --- |
| [wallet/README.md](../../wallet/README.md) | コンポーネント・ツール別資料 |
| [wallet/bip32/README.md](../../wallet/bip32/README.md) | コンポーネント・ツール別資料 |

## wasm (6)

| ファイル | 用途 |
| --- | --- |
| [wasm/CHANGELOG.md](../../wasm/CHANGELOG.md) | 版別の試験・計画・履歴 |
| [wasm/README.md](../../wasm/README.md) | コンポーネント・ツール別資料 |
| [wasm/examples/browser-extension/README.md](../../wasm/examples/browser-extension/README.md) | コンポーネント・ツール別資料 |
| [wasm/examples/kaspa-pq/README.md](../../wasm/examples/kaspa-pq/README.md) | コンポーネント・ツール別資料 |
| [wasm/examples/nodejs/typescript/README.md](../../wasm/examples/nodejs/typescript/README.md) | コンポーネント・ツール別資料 |
| [wasm/npm/README.md](../../wasm/npm/README.md) | コンポーネント・ツール別資料 |

## web (1)

| ファイル | 用途 |
| --- | --- |
| [web/misaka-options/README.md](../../web/misaka-options/README.md) | コンポーネント・ツール別資料 |
