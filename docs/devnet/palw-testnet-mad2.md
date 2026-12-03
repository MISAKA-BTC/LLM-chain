# testnet-12 のモデル認可と DNS の履歴互換

対象は Hotfix 統合版 `f010b24a0276b3219ec3324cc80a8c001664cc84` からの差分。表の「確認」はソース到達性を表す。実台帳の取引、署名、ノード起動、最終ビルドの結果は統合試験の記録と対応付ける。

| 要件 | 入口と実装 | 到達条件と確認 |
| --- | --- | --- |
| RFC-0007 §2–6 の認可 | `palw_tb1/mad2_authority.rs`, `mad2_admission.rs`, `mad2_admission/registration.rs`, `palw_state_v2/common_admission.rs` | plan が委員会の鍵集合と順序を固定し、同一 network・authority・世代・期限・kernel の提案を受理する。技術条件を満たした YES のみ登録へ進む。genesis は manifest と一致する専用 record を使う。 |
| roster・署名 | `mad2_quorum::Witness::decode`, `ballot_rows`, `verify_rows` | 委員は 3f+1、f≥1。相異なる整列済み slot の ML-DSA-87 署名を 2f+1 以上必要とする。YES と NO は別メッセージ。受理済み roster を投票中に変更する入口はない。 |
| 署名時の台帳照合 | `Consensus::palw_mad2_pending_marker`, `remote/src/tb1_exposure/mad2_ballot.rs` | 選択親と import 世代を確認する。公開共通認可を DAA で判定し、保留中の正規提案の commitment を返す。従来の私設 ledger の有無は旧契約で判定する。永続署名 journal は独立のローカル状態。 |
| 新規 work と配分 | `model_mining_authorized_at_cut`, `palw_bond_budget_fold_v1`, `moe2_exec_close`, `palw_state_v2/objects.rs` | 共通 cut 後、新規仕事には有効な決定または manifest record が必要。旧 Active class のみでは配分資本や新規受付の根拠にならない。 |
| RFC-0007 §7・RFC-0017 | `mad2_admission/{control,review,retirement}.rs`, `palw_state_v2/common_admission.rs` | 停止・解除は専用 safety 権限の commitment、対象、世代、直前状態、期限を検査。廃止審理の開始と裁定はそれぞれ固有の署名 domain を持つ。既存の市場や債務を退役時に一律除去しない。 |
| RFC-0016・0017 の BFT 役務 | `mad2_admission/service.rs`, `palw_state_v2/moe3_award.rs` | 期間の直前に権限 roster の署名で支払い先の順序と原資対応を決める。BFT の新規役務分と旧 DNS の参加報酬は別の会計。 |
| RFC-0015 §1 の DAG 権限 | `virtual_processor/{dns_bft,processor/dns}.rs`, `transaction_validator::check_dns_retirement` | 共通 cut から DNS 新規 bond・prevote・precommit を受け付けず、現行 sink の cut 判定で DNS による veto・優先 tip・新規 anchor 確定を終了する。既存 PALW の候補比較を使う。 |
| 旧参加経路 | `kaspad/src/{args,daemon}.rs`, `misaka/pq/validator`, `misaka/apps/cli` | 能動 DNS signer、起動引数、旧 stake の作成・二重署名サブコマンド、セットアップの bond 発行・service 作成を除去。履歴照会と未解放の bond の正規 exit は維持する。 |

## 公開4ノードでの市場移行の照合

DAA 23,682 の照会では、対象4ノードの `consensusScheduleId` は
`150dfc19b6ba278259e6b672bf91e0d9d275a1ac08372ad1dd10c9f3dac43b8d`。
全台の `fence-schedule`（264項目）でコンテナ結合の境界は18,400、common admissionは22,760、full protocolは22,850。
市場移行に使う `palw_current_protocol_v1` の項目は返らなかった。
登録前には、稼働Nodeと設定IDが一致するCLIで選択親を指定し、`migrationActivationDaa`、`commonRolesActivationDaa`、`initialRecoveryActivationDaa` が同じ発効DAAを示すことを確認する。その親のDAAが境界に到達し、genesis市場の移行条件が揃うと署名前レビューを進められる。

seat7 の運用ツールは `--rpc-port 26354` で `misaka-t12-seat7.service` に接続する。
同じホストの26314は別サービスで、上記観測時に同じgenesisでDAA 19,224を返した。
ポート変更後も対象unitの待受と他3台のschedule IDを照合する。

## 互換と検証境界

- `palw_current_protocol_v1` の高さは候補の出荷設定では未設定。有限の高さを装着すると fingerprint・schedule・fork ID に反映される。ルール適用前の block と claim は元の受付世代に従う。旧 DNS 支払・未決の品質債務・アンボンド・元の期限内の証拠・reorg/IBD に必要な codec と状態遷移は、該当する履歴または債務を受け入れる間は保持する。
- 旧 `palw_dns_retirement` は Rule E、旧 92%/8% carve、native/EVM settlement policy と組み合わさる別の合意規則。共通 cut でそれらすべてを暗黙に発効させない。旧品質債務の支払い、MOE3 の新規原資、EVM frontier は候補の同一台帳で個別に照合する。
- 共通 cut 以降に最初の採否が確定した提案は、元の投票期限内に同じ提案・anchor・凍結 roster の相反する有効 quorum を提出すると、YES/NO 両方の block を記録し、その提案による新規権限を保留する。既存 claim の精算と別提案の承認を保つ。決定順・期限・cut 前の決定は opposing_decisions_hold_only_the_signed_generation_inside_its_deadline で検査する。元の投票期限後の evidence window、roster 更新と復帰条件は未実装。
- 追加の境界回帰は `current_protocol_cut_preserves_history_and_identifies_the_new_rules` と `a_legacy_active_class_requires_explicit_admission_for_new_work_at_the_cut`。BMR1 審理の固有 domain と原期限には `bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline` がある。これらの実行結果、再起動、実台帳 replay、全ノードの一致は統合側の証跡によって判定する。


### 証拠期限、委員の復帰、継続役務

RFC-0007 §§5–9 は提案前の roster 固定、投票期限による未決終了、矛盾した quorum の保留、署名 journal の永続化を規定する。現行20件のRFCと対応ADRには、投票後に別途証拠提出を認める日数、委員を交替・復帰させる署名者や必要票数を定めたMAD2手続きがない。旧DNSの14日とvertexの1,200 DAAは各々の別契約に属する。

RFC-0012 §1 と RFC-0016・0017 は役務bondの区分、正規期間の前に認証した有限planへのBFT 5%の支払い、元の予約と期限を定める。各委員に対する新しい稼働率の数値や自動復帰を定義していない。候補では元期間、凍結 roster の署名、所定の席数、事前選択された支払先を検証する。

mad2-admission の latestProposal は採否、期限未決、矛盾保留を selected branch の原記録から表示する。古い終端決定で逆引き索引がない場合は HISTORICAL_OUTCOME_UNINDEXED と表示する。モデル全体の認可と各提案の結果は別項目。新しい索引5種類には台帳snapshotの型検査を用意した。

## testnet-12 委員会登録前の市場照合

選択済み親ブロックの carriage に対し、tb1-ready-fixture の `--t12-review-mad2-enrollment HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON` を使う。支払鍵は不要。公開委員会と凍結計画を照合し、各 genesis 市場について適用中の規則での受付結果と、移行規則を適用した場合の結果を表示する。`marketAndAuthorityPreflightPassed` は評価DAAで共通認可・市場移行がともに有効で、委員会が未登録かつgenesis市場が1件以上あり全件が受付可能であることを示す値で、正式な登録には資金付き取引の台帳受理が必要になる。

市場移行を待たせる既存 Claim は RPC ビュー `moe3-migration-claims-page` にモデル ID を渡して確認する。続きは `モデルID/nextAfter` で読み、空のページでも nextAfter がある間は続ける。selectedBlock が途中で変わった場合は同じ親で取り直す。Claim の処理は元の義務・期限に従う。他モデルの未決件数を一律の登録条件に加えない。

通常CLIでは `mining review-mad2-enrollment` で登録条件を確認する。オンライン照会の `daa` は開示した親状態、`reviewDaa` はその状態を確約する選択先端のDAA。市場移行と共通認可の有効化後、登録者が `mining fund-mad2-enrollment --pinned-block HASH --manifest PATH --class CLASS --expected-container-root ROOT --funding PATH --output-packet PATH` で登録取引を準備できる。fundingには登録者の支出可能なoutpointと承認済みの手数料上限を指定する。今回のSmolLM2登録では `fee_cap` は489,762 sompi以下、全5取引の累計上限は2,005,236 sompi。準備時には送信しない。登録取引の提出には同じ選択先端を要し、変わった場合は新しい先端の市場・委員会状態を再確認する。

SmolLM2の提案・開示を収録した後、3票を集める前に `python3 scripts/ops/smol_admission_carriers.py verify-proposal --db FEES_DB --rpc-port PORT` で選択枝を照会できる。登録時の委員会と同じこと、投票期限内であること、予約済みの署名済み2取引が同じ提案blockに入り、その選択子で両方とも受理されたことを確認する。出力の `proposalBlock` と `commitment` が署名対象となる。投票集約取引の準備時にも同じ照合を行う。

投票前照会では `pendingAdmissionOpening` のdescriptor・inventory・登録参照・kernelを使用し、固定候補から復元した提案本文とprogram開示を、収録済み2取引に照合する。投票者は出力の `descriptor`、`registrationRef`、`kernelContract`、`commitment` を確認できる。保留提案のopeningを返さない旧ノードでは、この投票前照合は完了しない。
