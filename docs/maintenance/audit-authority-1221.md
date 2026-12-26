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

## 委員停止後の通常workerとローカル搬送（基点 `752c85aa8a`）

[RFC-0007](../rfc/0007-bft-model-admission.md) の採用条件と [RFC-0008](../rfc/0008-g14-panel-and-verification.md)・[RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md) の受付時契約を照合した。調べた通常経路では、既認可モデルに対する現任委員の再投票や、通常G14に対する独立Gate Cの要求を確認しなかった。

| 経路 | 残す条件 |
|---|---|
| Job・EXEC | `fast_cycle/jobs.rs` の手数料入力と報酬bond、`palw_natural_job_economics_v1`、署名したJob版ごとの `review_preflight` を確認した。最小検証版の `fast_jobs/execution.rs` は選択親の認可、受付済み決定とdescriptor、保存済み開示、元のReadyとJobを照合する。`BALLOT_PROGRAM_TAG` は決定時のプログラム開示を搬送する。新規投票を要求しない。 |
| Original・G14・Final | `PaidPacket::into_local` は当選Original、G14、Finalを別々の取引群として照合する。`Enrollment::for_packet` は初回委員登録・担保同意のタグだけを対象とする。通常G14は1席の承認と元Claim、Finalは元Claimと作業開示、各段階で同じ親・原期限・正規のマーカーと取引を照合する。 |
| 別契約 | `minimal_review_gateway.rs` の両役務、GC2/P2の `gc2_panel_vote.rs`、旧抽選の `fow1_certification.rs` は各契約の選出・署名を維持する。remoteのOriginalと終端Courtのコメントにあった独立Gate Cの一律要求を訂正した。 |

通常T12のheartbeatでは、専用の `MISAKA_HEARTBEAT_PALW_PACKET` と従来の `MISAKA_HEARTBEAT_MAD2_PACKET` を併用できる。後者は通常の有償グループも受け取る。初回読込みでは両方が候補になるが、通常の空または送金だけのテンプレートを採掘中、専用側だけを監視していた。従来側にG14・Finalが届いても、プールも専用側も変化しない間は同じ親で再読を促せなかった。

`template_refresh::Mailboxes` は両方の初回状態を記録し、片方でも通常ファイルの新規配置・置換を検出すると既存の再読処理を呼ぶ。同時変更はまとめて検査する。監視対象は設定済みの最大2パスで、100msごとにメタデータを最大2件参照する。ファイル変更だけでは採掘を中断しない。従来どおり専用側の優先順位、権限の区別、親と取込世代、同じ取引とマーカー、署名検査、送金保持、提出記録を維持する。任期満了後も新しいモデルの承認条件は緩和しない。

追加した `ordinary_paid_install_is_visible_with_an_idle_resident_and_no_pool_change` は片側の更新と同時到着を検査する。`funded_enrollment_and_consent_travel_in_the_same_native_template` では委員登録終了時のG14に続き、初回役務の終了DAAで同じClaimのFinalが従来側の権限でだけ読めること、委員登録の予約を取らないこと、マーカー不一致・元のFinal期限到達を拒否することを検査する。いずれも搬送の試験で、模擬入力の署名や台帳上のFinal成立は扱わない。変更Rust 6ファイルのrustfmt構文確認と差分検査を実施した。Cargo回帰、委員停止中の実Jobから4台Finalまでの観測、5%会計の実測は未実施。
