# モデル委員の権限境界と旧経路の監査

対象は統合基点 `cc50b70c2f`。根拠は [PRINCIPLES §2](../PRINCIPLES.md#palw-independence)、RFC-0001 §3.1、0007 §§2・16.1、0008 §7、0011。今回の調査範囲は次の経路に限る。

| 対象 | 判定・根拠 |
|---|---|
| 通常採用 | `palw_state_v2/common_admission.rs` の `model_authorized_at_cut` は有効なYESと登録済みartifact、または固定済みgenesis行を照合し、停止を優先する。委員不在とActiveだけで認可する分岐は明示した旧境界より前の再生専用。新規に同分岐へ入らない回帰を追加。 |
| 旧MAD2 | `palw_state_v2.rs` から呼ぶ状態遷移の拒否規則を一本化。自律genesisでも旧委員登録、旧提案、旧投票を明示拒否。新規の共通登録は担保つきでgenesisモデルを持ち込まない。移行済みT12は共通登録自体を再受付しない。元の契約の処理と移行前の分岐は維持。 |
| モデル停止 | `model_safety_signing_scope` と共通決定の検査、状態遷移の各段階で権限制限後の解除を拒否。移行前の既存廃止案件の終結は元の署名、期限と担保で検証する。 |
| BFT報酬 | `misaka/palw/remote/src/tb1_exposure/mad2_ballot/publication.rs` の参照のない `sign_service_plan` と `service_plan_payload` を削除。既存の外部Rust利用者はこの2メソッドを使用できなくなる。私設計画の署名・組立は `private-tb1-tir` のみに限定した。リポジトリ内の呼出元は `tb1-ready-fixture/paid_bootstrap.rs`。当該exampleは `private-integration-clock` を要し同featureを有効にする。旧受理済み役務や5%の会計・再生コードを維持。 |
| Panel・Claim | `palw_gc2/panel_v2.rs` の `verify_signatures` は所有者とworkerを、`check_registered_descriptor` は台帳上の既存モデルの決議と開示を検査。ここにPanel参加ごとのBFT投票はない。登録済みHEX64に固有の照合を削除しない。 |
| G14・Final | `palw_tb1/panel_reply_carrier.rs` の `PanelReplayDuty::verify_candidate` と `palw_state_v2/qf1_terminal_court.rs` の `fow1_public_final_cut` は選出・原契約・係争の検査を担う。モデル決議と承認済みClaimの照合は別経路。 |

## 検証と残件

変更Rust 4ファイルをrustfmtの標準出力モードで構文確認。git diff --check実施。Cargoと公開操作は行っていない。統合担当は `kaspa-consensus-core` で追加の `restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone`、`active_class_without_committee_cannot_self_admit_at_or_after_current_cut`、既存の `autonomous_t12_stored_approval_and_stop_survive_committee_absence`、`autonomous_genesis_market_without_committee_survives_reorg_and_snapshot` を実行し、通常remoteと隔離fixture双方のビルドを確認する。

自律genesisで認可済みでも、登録済みHEX64専用のP2入口では実決議のあるモデルが必要。genesis行しかないモデルについて正規に許可されるJob・Panel経路での開始、委員不在時の採掘からFinal、再編・IBD、支払いまでの実証は未確認。決議の代用品を生成しない。
