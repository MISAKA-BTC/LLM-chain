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
- 共通 cut 以降に最初の採否が確定した提案は、元の投票期限内に同じ提案・anchor・凍結 roster の相反する有効 quorum を提出すると、YES/NO 両方の block を記録し、その提案による新規権限を保留する。既存 claim の精算と別提案の承認を保つ。決定順・期限・cut 前の決定は opposing_decisions_hold_only_the_signed_generation_inside_its_deadline で検査する。この旧契約の期限を維持する。担保付き世代の証拠期限と交代は後述の RFC-0007 §16 に従う。
- 追加の境界回帰は `current_protocol_cut_preserves_history_and_identifies_the_new_rules` と `a_legacy_active_class_requires_explicit_admission_for_new_work_at_the_cut`。BMR1 審理の固有 domain と原期限には `bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline` がある。これらの実行結果、再起動、実台帳 replay、全ノードの一致は統合側の証跡によって判定する。


### 証拠期限、委員の復帰、継続役務

RFC-0007 §§5–9 は提案前の roster 固定、投票期限による未決終了、矛盾した quorum の保留、署名 journal の永続化を規定する。§16 は投票後の証拠期間と、現世代の 2f+1 席の署名による交代・復帰を定める。証拠期間の具体値はネットワークの採択事項である。旧DNSの14日とvertexの1,200 DAAは各々の別契約に属する。

testnet-12 の証拠期間候補を[選択枝の193ヘッダー](../evidence/palw/testnet12-tb1-key-registration-clock-23485.json)で比較した。DAA 23,389〜23,485 の各開始ヘッダーから、開始DAA＋指定幅に初めて到達したヘッダーまでの時刻差を集計した。末尾で到達先を観測できない窓を除外した。

| 証拠期間 | 観測できた窓 | 最短・中央値・最長（分） |
|---|---:|---:|
| 32 DAA | 130 | 81.72・84.57・87.81 |
| 64 DAA | 66 | 168.08・170.53・172.98 |

testnet-12では64 DAAを採択した。これにより、期限内に記録された票またはcommitmentについて、監視者が期限後に矛盾を発見して提出する時間を多く取る。退任席の担保拘束もその分長くなる。標本は重複窓で、署名収集・搬送・ブロック包含の成功を測定していない。将来の実時間はチェーン速度に依存する。両案とも合意判定には投票の排他的期限に加算したDAAを使用する。

RFC-0012 §1 と RFC-0016・0017 は役務bondの区分、正規期間の前に認証した有限planへのBFT 5%の支払い、元の予約と期限を定める。各委員に対する新しい稼働率の数値や自動復帰を定義していない。候補では元期間、凍結 roster の署名、所定の席数、事前選択された支払先を検証する。

mad2-admission の latestProposal は採否、期限未決、矛盾保留を selected branch の原記録から表示する。古い終端決定で逆引き索引がない場合は HISTORICAL_OUTCOME_UNINDEXED と表示する。モデル全体の認可と各提案の結果は別項目。新しい索引5種類には台帳snapshotの型検査を用意した。

## testnet-12 委員会登録前の市場照合

選択済み親ブロックの carriage に対し、tb1-ready-fixture の `--t12-review-mad2-enrollment HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON` を使う。支払鍵は不要。公開委員会と凍結計画を照合し、各 genesis 市場について適用中の規則での受付結果と、移行規則を適用した場合の結果を表示する。`marketAndAuthorityPreflightPassed` は評価DAAで共通認可・市場移行がともに有効で、委員会が未登録かつgenesis市場が1件以上あり全件が受付可能であることを示す値で、正式な登録には資金付き取引の台帳受理が必要になる。

市場移行を待たせる既存 Claim は RPC ビュー `moe3-migration-claims-page` にモデル ID を渡して確認する。続きは `モデルID/nextAfter` で読み、空のページでも nextAfter がある間は続ける。selectedBlock が途中で変わった場合は同じ親で取り直す。Claim の処理は元の義務・期限に従う。他モデルの未決件数を一律の登録条件に加えない。

通常CLIでは `mining review-mad2-enrollment` で登録条件を確認する。オンライン照会の `daa` は開示した親状態、`reviewDaa` はその状態を確約する選択先端のDAA。市場移行と共通認可の有効化後、登録者が `mining fund-mad2-enrollment --pinned-block HASH --manifest PATH --class CLASS --expected-container-root ROOT --funding PATH --output-packet PATH` で登録取引を準備できる。fundingには登録者の支出可能なoutpointと承認済みの手数料上限を指定する。今回のSmolLM2登録では `fee_cap` は489,762 sompi以下、全5取引の累計上限は2,005,236 sompi。準備時には送信しない。登録取引の提出には同じ選択先端を要し、変わった場合は新しい先端の市場・委員会状態を再確認する。

SmolLM2の提案・開示を収録した後、3票を集める前に `python3 scripts/ops/smol_admission_carriers.py verify-proposal --db FEES_DB --rpc-port PORT` で選択枝を照会できる。登録時の委員会と同じこと、投票期限内であること、予約済みの署名済み2取引が同じ提案blockに入り、その選択子で両方とも受理されたことを確認する。出力の `proposalBlock` と `commitment` が署名対象となる。投票集約取引の準備時にも同じ照合を行う。

投票前照会では `pendingAdmissionOpening` のdescriptor・inventory・登録参照・kernelを使用し、固定候補から復元した提案本文とprogram開示を、収録済み2取引に照合する。投票者は出力の `descriptor`、`registrationRef`、`kernelContract`、`commitment` を確認できる。保留提案のopeningを返さない旧ノードでは、この投票前照合は完了しない。

## SmolLM2 の公開取引と初回資本割当の採択資料

基点は `pre@873b49727`。対象は既登録の HuggingFaceTB/SmolLM2-1.7B-Instruct。登録済み class・inventory・tokenizer・descriptor・program disclosure の正確な値は[候補原票](../evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json)、登録者・署名対象・PALWART3 の値は[登録者照合記録](../evidence/palw/testnet12-smol-registrant-signing-review-23763.json)を使う。ローカル再実行の観測範囲は[実測記録](../evidence/palw/t12-smollm2-instruct-local-replay-2026-12-02.json)に記載されている。

| 順序 | 生成・署名対象 | 前提と手数料上限（sompi） |
| --- | --- | --- |
| 1 | `mining sign-model-container-binding` で登録者が[保存済み opening](../evidence/palw/testnet12-smollm2-initial-binding.borsh)を選択状態に照合して署名し、`palw submit-object` で tag 175 を搬送 | 未結合の既登録 class、active 登録者 bond、同じ opening。469,687 |
| 2 | `mining review-mad2-enrollment` と `mining fund-mad2-enrollment` で公開 plan の roster を登録 | 選択親の binding、共通認可と市場移行の発効、未登録の委員会、genesis 市場の移行可能性。489,762 |
| 3・4 | `mining prepare-mad2-model-proposal` で提案と HEX64 技術開示を作り、同じ block に収録 | 固定した委員会・policy・世代・期限、class の inventory と結合済み container、active kernel。別々の入力で 263,950 と 250,000 |
| 5 | `mining sign-mad2-model-vote` で委員が開始 anchor・commitment・YES/NO を選んで署名し、`mining prepare-mad2-model-quorum` で集約 | 提案時の固定4席中、同じ決定への異なる3席の実署名。531,837 |

上限の合計は **2,005,236 sompi**。承認対象は[登録者の2入力](../evidence/palw/testnet12-smol-admission-inputs-23815.json)とその確定釣銭。SmolLM2 向けの `smol_fee_budget.py` と `smol_admission_carriers.py` は同じ予約 DB を参照する。既に確定した binding と委員会を再発行しない。提案・技術開示の両方の受付を確認してから投票する。NO はその提案を終端し、初回資本割当を生成する根拠にならない。

**市場移行の発効条件。** testnet-12 の当該 rollout は、公開 chain card の `migrationActivationDaa`、`commonRolesActivationDaa`、`initialRecoveryActivationDaa` の一致、選択親の DAA 到達、共通認可と市場の適格性を使う。登録者付き SmolLM2 の既存市場は、正規の採用決定を契機に当該モデルの旧 POSITION・reserve・未決責任を処理する。移行中の市場は `marketMigrationPending`、妨げている claim は `marketMigrationWaitingClaim` で追う。genesis の別モデルに残る claim はその元契約で処理する。

**承認済みの初回資本割当。** [資本割当の資金候補](../evidence/palw/testnet12-smol-assignment-funding-23792.json)で、登録者 bond の `:1` に **20,165,333,013 sompi** を割り当てる。bond 自体は登録済み担保として保ち、sequence 1 の配分指示に署名する。手数料には同資料の `input`（2,776,218,151 sompi、index 0）を使い、`changeAddress` へ釣銭を戻す。上限は **287,337 sompi**、上限適用時の釣銭は 2,775,930,814 sompi。有償認可・市場移行後に、指定入力が未使用・非拘束であることを再照合して実行する。この承認は当該割当1件とその手数料に限る。

採択時に使用する通常経路は以下のとおり。

1. `smol_admission_carriers.py verify-vote` で選択枝に含まれた YES、descriptor、登録参照、inventory、container を照合する。独立した停止、競合保留、burn-pause、廃止審理、未完了の市場移行を確認する。
2. `bond assign-capital` が登録者 bond 所有鍵で network domain・bond・順序付き全配分・sequence に署名し、object を出力する。
3. `bond fund-capital-assignment --pinned-block HASH --terms TERMS_JSON --descriptor HASH --object OBJECT --funding FUNDING_JSON --output-packet NEW_FILE` が同じ object の署名、未割当の bond、認可と市場、別入力・額・受取先を照合する。`--terms` は上記の資金候補 JSON と同形式。`--funding` は指定入力の `point`、`output`、`accepting_daa`、支払鍵のファイル `payer_seed`、`fee_cap` を含む。適用上限は両ファイルの上限の小さい方。提出時は `mining submit-paid-hex64 --packet NEW_FILE` が保存した取引と照合済みの tip を使用する。
4. 受付後は `verify-assignment --assignment-sompi 20165333013` で pending と effective、seasoning 完了の epoch/DAA、選択 epoch の実配分を照合する。履歴平均・他モデルの重み・既予約額で枠は変わる。[初回額の計算前提](../evidence/palw/testnet12-smol-assignment-sizing-23790.json)と[4台の過去の観測](../evidence/palw/testnet12-smol-allocation-review-23804.json)を参照。

**有償 FOW1 と決済。** 新規 EXEC は選択済み MAD2 の実行契約、TB1 の事前確定集合、当該モデルの実配分・予約、Court の資料量と期限に従う。MOE3 原資は正規の受賞 coinbase と同じ claim・attempt・close・slot・reservation に結合する。市場購入と LP、Panel、BFT の各 leg はその原資の一回分割で計上し、取引 fee を配分対象から除く。POSITION は8桁 atoms を使用する。購入・売却は通常 CLI の `palw position-buy`・`palw position-sell`、残高照会は `palw-moe3-position read` を使う。既発行 MOE3PAY1 の未使用分・元 outpoint・未決役務を保持する。新規原資の期限後処理は発行時 DAA の `palw_moe3_market_burn_v2` と元契約で決まる。[RFC-0016 §§4–10](../rfc/0016-position-market-and-rewards.md)

## 担保付き委員会と証拠期間の公開設定（RFC-0007 §16）

基点 `873b49727` の testnet-12 は初回委員会の plan を genesis に固定している。
新しい担保付き世代には `Params::palw_t12_model_governance` を使う。出荷値は `None`。
testnet-12 の新規 current protocol cut を設定する際は、このprofileを同じDAAで発効することを設定検査で要求する。未指定・不整合は公開起動を拒否する。
採択対象は発効 DAA、適用中の full protocol 境界、元の plan、policy、停止・解除の別々のBFT鍵割当、
初回役務の排他的終端、正の証拠期間、席ごとの担保、審理期間上限、用途別権限。
初回4席には `retirement_review_grant = true` と `retirement_grant = true` を採択した。初回の審理期間上限は `max_retirement_review_daa = 64` とする。事件の期限は開始時に固定し、現世代の役務終端を越えない。期限経過だけで恒久廃止を決定しない。開始票から恒久廃止や資産処分を実行しない。

設定全体が schedule ID と params ID に入る。mainnet では genesis の MAD2MP01 レコードを読む。登録済み HEX64 を有償受付する設定では、その直前に FOW1TB01 カードが必要となる。先行 plan・params、stage capacity、target、Court、BMR1、PANEL と発効 DAA を同じ genesis に結合する。
有限の役務期間と証拠期間を加算でき、停止・解除の割当が別で、登録時の各所有者の同意と選択枝の現存 UTXO が揃うことを要求する。

- 現行 SmolLM2 の準備資料にある五件は、既存の binding、初期委員会登録、提案、開示、採決の取引で、承認済み費用は計 2,005,236 sompi。新profileの担保同意には別の所有者・手数料負担者の承認が要る。

初回登録の同一ブロックに必要な2取引の見積もり。固定manifestの `mad2TermsHex` は84 Bのprefixと2,592 Bの投票鍵4個からなる。担保同意本文は8 Bのtagに各席のoutpoint 68 B、停止・解除の公開鍵各2,592 B、所有者署名4,627 Bを加える。各取引はML-DSA-87 P2PKHの1入力・同一鍵への釣銭1出力を仮定した。

| 取引 | 本文 B | Mass計算用サイズ B | compute Mass | transient Mass | 通常CLIの手数料 sompi |
|---|---:|---:|---:|---:|---:|
| 登録 | 20,980 | 28,471 | 39,181 | 113,884 | 489,762 |
| 担保同意 MAD2BD01 | 39,524 | 47,015 | 57,725 | 188,060 | 721,562 |
| 同一ブロックの合計 | 60,504 | 75,486 | 96,906 | 301,944 | 1,211,324 |

初回登録の2取引は同じブロックに入れる。表の形状では、各軸500,000のブロック上限から2取引を引いた残りはcompute 403,094、transient 198,056。実際のcoinbaseと他の取引もこの残りに収める。TB1がtransient予約260,000を全て使うブロックに同梱すると561,944となり、上限を61,944超える。署名・送信時は同じ選択枝のtemplateで収容余地を確認し、TB1やCourtの期限付き義務を侵す場合は別ブロックで2取引を一緒に搬送する。この差引はstorage Massや包含の保証を含まない。

[Mass算定](../../consensus/core/src/mass/mod.rs)では、上記形状のサイズは本文＋7,491、computeはサイズ＋10,710、transientはサイズ×4。[通常の資金手当て](../../misaka/pq/validator-core/src/palw_carrier.rs)での価格は compute×10 にその4分の1の切捨てを加える。担保同意の721,562 sompiは承認済み5取引の外数。[専用入力と上限](../evidence/palw/testnet12-mad2-consent-fee-candidate.json)を別途承認済み。実行前に別の手数料入力・釣銭・役務担保への所有者同意と、同一templateで他の義務・実際のstorage Massを含めた余裕を確認する。固定済み公開manifestには役務席の追加項目がなく、署名準備には元の投票順に対応する4件のBondと計8個の役務公開鍵を要する。

- 担保付き世代を初回登録する場合は公開委員会 manifest に `serviceSeats` を追加する。各席は元の登録順で `bond`（transactionId, index）、`stopKeyHex`、`resumeKeyHex` を指定する。`mining review-mad2-service-bonds` は `--manifest` と `--pinned-block` に対し、各 bond、署名する message、拘束額、期限を表示する。
- 各所有者は `mining sign-mad2-service-bond` にレビュー済みの `--approved-message` と `--slot`、`--owner-seed` を指定する。同じ manifest と pinned block を使う。役務同意は投票と独立している。
- 各所有者の出力を配列にまとめ、`mining fund-mad2-service-bonds` に `--signatures`、別途承認した `--funding`、`--manifest`、`--pinned-block`、`--output-transaction` を渡す。生成した公開取引を manifest の `bondConsentTransaction` に入れ、通常の `mining fund-mad2-enrollment` で初期登録と組み合わせる。両取引の同一候補 block 収録、各席の別役務鍵、元の bond 所有者署名、支出していない担保 UTXO、役務余力を template・台帳で照合する。役務余力は台帳 fold が確定する。
- 交代は元の登録・固定 roster からの専用 2f+1 署名と後継全席の新規担保同意を必要とする。初期登録済みの旧無担保委員会に新しい担保・権限を遡及付与する手続きは定義していない。この状態で異なる契約へ切り替えるには別の明示的な移行決定が必要になる。
- 通常票は元の投票期限まで。期限後の証拠は、開始時に固定した証拠期限、元の roster、元期間内の署名bytes又はそのcommitmentで検査する。決定と役務予約の行は選択枝の通常のdeltaに載せる。ローカル相反署名防止journalは枝を戻しても保持する。

この変更の確認はソースと差分に限定した。公開設定の採択、委員会登録、投票、支出、restart・reorg・IBD は今回の実績に含めない。

SmolLM2 専用の `smol_admission_carriers.py enrollment` は `--manifest` の元ファイルを SHA256 で固定する。別途承認済みの `fund-mad2-service-bonds` 出力だけを `--bond-consent-transaction` に指定する。追加引数 `--cli` と `--borsh-port` で通常 CLI と同一ノードの Borsh 口を選ぶ。ノードが合意設定を上書きしている場合は、同じ JSON を `--override-params-file` に指定する。この場合は取込状態の親・root・全バイトを同じ先端の RPC と照合し、元の委員会資料と補助取引入り資料の双方を同じ設定の通常 CLI で審査する。親の DAA と先端の審査 DAA を区別し、期限切れの場合は署名前に停止する。設定の上書きは `review-binding` と `enrollment` に対応する。結合前の読取専用確認 `review-binding` では元資料、選択親、実行時設定、登録者、未結合の状態、手数料候補と成熟を確認する。初回委員の期限後にも照会でき、結果の `enrollmentEligibilityProven` は常に false。結合や署名の実行、初回委員の登録許可は含まない。指定がない場合の親審査や proposal・vote の fixture は testnet-12 の配布設定を使い、`--config` では変更できない。署名前に登録者の費用を元の上限で固定し、補助取引を同封した公開登録を準備する。手数料 journal には補助取引の入力・額・お釣りから求めた独立費用と署名済み原文を保管する。 `heartbeat-packet enrollment` は再起動後も同じ SignedStage を返し、`verify-enrollment` は両取引の同一blockでの収録と次の選択子の受理を照合する。`verify-budget` は登録者五件の計と追加費用を個別に報告する。

[初回4席の未署名manifest](../evidence/palw/testnet12-mad2-service-seats-public.json) は登録順に IBM・5.104・169.58・95.111、Bond index は0・5・7・6。各ホストの停止・解除用の役務鍵は /root/testnet12-mad2-service/seat-N/ に保管する（N は0始まり）。元の投票鍵と新規役務鍵計12個の重複なし。停止用 assignment は `453ebc66d3fcefeffcba58f2faf9c778359f2cc5a019e826d9d96a83cfc5695e8c75e74848cd900df958f559e812e82092f1cf42b66076bc3d1992aef2810c07`、解除用は `fb59319d77b7ff6b91c86356358cfee9ee4e1b3245f66ea547c1db14d8858346ff3885b1e2afcae1d341541c2e8c976181e647cad06b90904b2f3d97efedd93d`。各Bond所有者の拘束同意と公開有効化は未実施。

初回役務は1席20,165,333,013 sompi、発効DAA＋4,096まで、証拠期間64 DAAを採択した。未決事件がなければ発効DAA＋4,160から解放可能となる。公開境界確定後、通常CLIの `mining review-mad2-service-bonds` 出力を [署名前照合](../../scripts/ops/review_smol_committee_terms.py) に `--activation-daa A --manifest PUBLIC_JSON --review CLI_JSON` で渡す。4席の元Bond、投票・停止・解除鍵、額、役務終端、証拠期間から同意digestを独立計算する。照合したdigestに対する実署名は所有者同意後に行う。


発効境界を固定した後は、同じ署名前照合ツールの `--activation-daa A --manifest PUBLIC_JSON --profile-service-grant granted`で初回の `ModelGovernanceProfile` 候補JSONを生成する。引数は採択された権限に合わせる。旧 full protocol 境界22,850、固定manifestのpolicyと用途別鍵割当、両廃止権限、審理上限64、担保と役務終端を含む。これは設定のオフライン照合用で、公開presetへの適用や席の同意とは別の工程である。

### 事後Courtと初回委員会の設定を同時に照合する

署名前に、配備候補と同じソースのCLIで設定ファイルを読む。以下の `PROFILE` は審査対象ファイル、`CUT` はその設定の発効DAAとする。

```sh
misaka --network testnet-12 --override-params-file "$PROFILE" config review-paid-profile --daa "$((CUT-1))"
misaka --network testnet-12 --override-params-file "$PROFILE" config review-paid-profile --daa "$CUT"
```

初回設定では境界直前の `activeWinnerTarget`、`activeModelGovernance`、`activePostFinalPolicy` はいずれも null。境界で初回Ticketのtarget・snapshot、委員会の用途別割当・役務期限・権限、Courtの予約量・責任額・最大quoteのFinal期限を読み取れる。両出力の設定IDと日程IDは一致する。これは手元の設定ファイルが表す値であり、4ノードの実設定と委員会の台帳登録・投票は別途照合する。

[CLI試験用の設定](../../misaka/apps/cli/tests/fixtures/testnet12-paid-review-only.json) は、発効DAAを100,000に仮置きして固定manifestと初回Ticketを読み合わせるためのfixture。初回の事後Courtと役務支払権限・周期を含み、実際の発効境界はビルド許可時に確定する。

### 初回testnet-12の事後CourtとBFT役務支払

発効境界 A はビルド許可時の4台の最大virtual DAA＋512で固定する。次のコマンドは公開manifestを照合して、ノードとCLIが共用する設定JSONを標準出力に書く。Aの確定前は照合用の仮のDAAで実行できる。

```sh
python3 scripts/ops/assemble_testnet12_paid_profile.py --activation-daa "$A" --manifest docs/evidence/palw/testnet12-mad2-service-seats-public.json
```

新規契約は実Finalから3,783 DAAの申立を受け付ける。報酬上限444,562,014,000 sompi、Miner・承認Panelの責任額は各1,778,248,056,000 sompi。未決責任は終端まで拘束する。これらの額は初回testnet-12の実証に適用する。

委員は専用domain `MISAKA/MOE3/BFT/service/v2` で、固定rosterの3/4署名により、登録順の各席のBondに結び付いた受取先を認証する。支払周期は64 DAA、任期は4,096 DAA。最初の周期 [A, A+64) で認証できるのは次の周期 [A+64, A+128) の計画である。BFTの5%をこの計画に従って支払う実証は、受賞原資を照合する選択親のDAAが対象周期に入り、その親状態に計画があることを確認する。同じ周期の計画は重ねて登録できない。計画が追加発行、配分率変更、他の原資の移動を許可することはない。
