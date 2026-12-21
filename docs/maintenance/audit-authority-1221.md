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

## 自律genesisとワーカーの追跡（統合基点 `96187d0c01`）

| 入口 | 委員停止時の判定 |
|---|---|
| 通常の採掘テンプレート | `palw_producer_v2::palw_producer_class_hold_v1` は選択状態の `model_mining_authorized_at_cut` が偽のときだけ委員未登録を診断する。固定genesis行と既存YESのどちらでも認可を検査できる。remoteの `miner::step` と `template::check_templates` は各ノードの拒否を尊重する。委員不在を理由に拒否を無視する処理は加えない。 |
| MOE3見積・Panel・G14搬送 | remoteの `tb1_exposure/exec_input/moe2.rs::preview_moe3_for_selected_tip` は見積基点と実行親の両方で認可を照合する。Heartbeatの `local_mad2.rs` はG14返信とモデル提案を別に検査し、初回委員登録の予約は登録・同意の搬送に限る。Mainnetの `public_model_profile_at` はgenesisと発効DAAを照合する。いずれも稼働中の委員への照会を要求しない。 |
| 登録済みプログラム専用の有償Job | CLIの `paid_submission/ordinary_capacity.rs::Review::observe` の見積経路、`palw_gc2/panel_v2.rs::check_registered_descriptor`、`palw_state_v2/fast_jobs/execution.rs` のEXEC組立は、受理ブロックと決議・開示を照合する。固定genesis行だけでは署名済み登録で指定した受理ブロックや登録済みプログラム開示を構成できない。これらの入口でのgenesis専用モデルの有償運転は未立証。 |

上記の範囲で、認可成立後に委員の稼働を要求する処理は見つからなかった。製品の認可条件を維持した。genesis行だけで有償Jobの開始を保証するには、対象profileで許された登録・開示の原本を使い、同じモデルでJob・Panel・Finalまで実証する必要がある。

今回追加・拡張した試験は次のとおり。いずれもRust構文確認と `git diff --check` のみ実施。統合担当のCargo回帰待ち。

- `misaka-palw-remote` の `remote_worker_requires_selected_model_authorization_but_no_live_committee` は、委員とYES決議がない二つの状態を台帳遷移から構成する。固定genesis行がある場合に模擬2ノードへの提出まで進み、未認可なら推論前に保留することを検査する。実際の有償Jobや公開送信は含まない。
- `kaspad` の `funded_enrollment_and_consent_travel_in_the_same_native_template` と `g14_packet_binds_the_one_seat_reply_to_its_claim` で、初回委員登録を拒否する境界でもG14返信が委員登録予約を消費せず、元の期限とClaimに拘束されることを検査する。ローカル搬送の検査に限り、署名検証・再実行・台帳受理は未実証。
