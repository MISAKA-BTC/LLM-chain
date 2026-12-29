# RFC-0010 §9.7.2　全役務終了と一回全額精算の判定

**2026-12-28 追補**　[統合85の仕様決定](t13-spec-decisions-85.md)を優先する。以下は採択前の引継ぎ記録。②の25件は実装残に移行。全役務終了・全額精算は[RFC-0010 §11](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)に従い接続する。

[要件別台帳](t13-recovery-closure-0010.md)の U を補足する。[RFC-0010](../rfc/0010-materials-and-funded-delivery.md) §§8.3、8.6、8.7.1、8.8、9.4、9.7.1–3、9.10 と [ADR-0010](../adr/0010-public-materials-and-funded-service.md) を適用する。T13 新規 Genesis の限定 V2、公開未発効。以下の2件は採択済みの**実装残**として元台帳で一度ずつ数える。支払の義務自体は決定済みで、判断を要するのはその成立を認証する具体的な原本と権限である。

| 要件ID | 現状と次の実装 |
|---|---|
| `0010/9.7.2/終了` | 未消費Aでも必須の保持資本の終了を認証できない。消費済みではCの各役務とP・fraud・残責任の全終了も必要。下記原本を同じ選択枝で再生し、未払額と解放可能額を口座別に決定する処理が残る。 |
| `0010/9.7.2/全額` | 全終了を前提に、現在のRからworker支払又は返金、適格provider別の未払額、署名済みの実burn、payer返還、他入力負担のfeeを一回で照合する処理が残る。残高ゼロ、継続出力なし、R2・追加payer署名不要。 |

## 現在の通常経路で認証できる支払

`956bbba85f`、`f3796da3a5`、`e9af5db4f4`、`72148dd927` で [候補検査](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs) の `prepare_worker_payment_v2` と [収録時](../../consensus/src/pipeline/virtual_processor/positive_native_context_v2.rs) の検査が、`original_assignment_rules_v2` から選択親の実収録履歴を参照する。通常のpayer署名と空でない正規receiptを使うop12で、`check_poster_open_v2` がOpen直前のnonce、現在までの消費、原予約・責任・資金認可を再照合する。

- [未消費](../../consensus/core/src/palw_state_v2/positive_assignment/close.rs) は `with_unconsumed_history_v2` でOpenから正規の取消・期限切れまでを再生する。
- [消費済み](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs) は `replay_assigned_court_history_v2` と `failed_worker_condition_v2` で、EndedUnverifiedとP Withdrawn、又はPositivePassedとPのExpired・NoPopulation・NotCertified・Vetoedを照合する。P Pendingでは成功対価を返さない。
- `qualify_unconsumed_assignment_refund_v2` は上記で不成立が確定した成功対価と余剰だけを元payerへ返す。fee・capitalを残す。`check_partial_receipt_v2` が原receiptと保存期間、`check_poster_relay_v2` が必要な継続R2を検査し、`commit_authorized_assignment_spend_v2` と `check_utxo_settlements_v2` が一回の支出と実UTXOを照合する。Cの実提供分は別の精算である。

## ゼロ債務又は期限だけで全額を返せる分岐の照合

行番号の基準は `72148dd927` の `consensus/core/src/` と `misaka/palw/positive-contract/src/`。

1. **Openのみ、取消、ExpiredUnconsumed**　[原資算定](../../consensus/core/src/palw_positive_assignment_funds_v2.rs) 263–278、380–409、565–569行でadmission・保持単価・retained bytesが正で、Aの初期 `liability_floor` は保持資本全額である。初期の `earned_service_due == 0` やdata/prover未提供から保持責任の消滅は導けない。[資源契約](../../consensus/core/src/palw_positive_assignment_resources_v2.rs) 300–315行と [取消条件](../../misaka/palw/positive-contract/src/assignment/role_actions.rs) 26–41行で `PreserveEarnedAndLiabilityV1` を適用する。取消後も発生済みの権利を消せない。
2. **保持の末日**　[material](../../consensus/core/src/palw_positive_assignment_material_v2.rs) 286、478行ではAの予約とjournal保持の末日を `reserve_until_daa` に結び付ける。[journal](../../misaka/palw/positive-contract/src/assignment/journal.rs) 143–149行の `append_to` はその時点以降、精算を含む追記を拒否する。従って期限以後のop12は成立せず、直前に自動解放する根拠もない。同34–43、99–112行のAdmission・FixedMetadataRetentionの型があっても、[実搬送](../../consensus/core/src/palw_state_v2/positive_assignment_backing.rs) 375行はMetadataReceiptをScopeで拒否する。保存されていないreceiptの件数をゼロと確定できない。
3. **Caseあり**　[資源契約](../../consensus/core/src/palw_positive_assignment_resources_v2.rs) 238–289行でCにもsource保持量と最大Case journal量の大きい方に応じた正の保持資本が必要になる。[責任期限](../../consensus/core/src/palw_positive_assignment_horizon_v2.rs) 164–216、348–357行、[受付](../../consensus/core/src/palw_state_v2/positive_assignment.rs) 2547行と [再生](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs) 1306行がその下限を維持する。最遅期限と返金窓を予約内に収める検査は履行完了の記録を生成しない。`qualify_case_source_payment_v2` は実source支払、`release_positive_certification_liability_v2` は個別P検証者の責任を扱う。Court終結、Pの成立・不成立、個別支払からNode・Panel・prover・未処理source・fraud・全資本の終了は確定できない。op13の新規参加は未対応であり、架空の参加者や追加原資を補わない。

## 成立に必要な決定と接続

- AのAdmission・固定metadata保持について、正規providerと署名済み受取先、実提供量・料金、原契約・受理順・一回性に結合したreceiptの収録権限と搬送を定める。未提供や失効を確定する場合も、記録欠落と未発生を区別できる閉鎖条件が必要である。
- 元契約ごとの各役務と残責任について、誰が何をもって履行・不成立・権利消滅・資本解放を確定するか、未決fraudや未払分をどう保護するかを決める。最後の実証拠を認証してから保持終了前に精算できる時計と、undo・IBD用の保持範囲を確定する。既存署名の期限を運用側で延長しない。
- 以上を実装後、§9.4の77 bytes、`0x82`、`NativeOp12NoCaseNoReceiptsV1` の現在Rを既存op12に接続する。`receipts:[]` は受取人の部分選択をしない指定である。nativeで現在入力のA/C/prover用途と実Case、全債権を導出し、全出力とfeeの保存則を強制する。部分支出後は当初のRを再使用しない。§9.10に従い、口座、R binding、支払済み記録、journal、UTXOを一括で戻し、再起動・Pruned/Archival IBDで同じ原本から再判定する。

静的に照合した回帰は `only_original_close_can_return_unused_success_leg_at_cutoff`、`terminal_assigned_case_withdraws_exact_p_and_rolls_back_together`、`partial_op12_does_not_turn_empty_receipts_or_expiry_into_liability_release`。これらは部分精算の境界を扱う。全終了・全額精算の成功、再編後の二重支出拒否、実IBDは未検証。ビルド・型検査・試験実行・署名・資金操作・発効は行っていない。

## 採択済みの部分支出と終端に共通する検査

`4e4a30d975` の [check_planとcheck_delta](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs) は、通常受付のUTXO側の支出計画に対し、各支払行の受取先、額、元receipt、原口座と支出済みキーを照合する。再適用と撤回はどちらも元の正順の差分で、用途別の増減、直前のonce記録、対応する資金行、同じ受理位置のjournalとそのheadを検査した後に適用する。返金を一つの出力にまとめる場合も、個々の原資と既返却額を分離する。継続出力番号、責任下限だけの変更、同額の別費目への変更、部分欠落を拒否する。元の実行権限は維持する。

`be7b04bf79` の [固定行の復元](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs) と [R2](../../consensus/core/src/palw_positive_rows_v2/restore/funding_relay.rs) は口座ごとの最終支出を受理順で再構成し、同じ支出の複数行が同じ入力を消費したこと、元出力と継続位置、保存中のRの額とR2の直前入力を照合する。旧版と保管期限後のR欠落から新しい支出権を作らない。回帰は `assignment_utxo_debit_requires_matching_rooted_settlement`、`settlement_rows_require_their_own_journal_carrier_and_latest_account_event`、`restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output`。これらの検査は既に認証された支出の照合で、A・Case・P・fraud・資本の全終了を証明する情報は増えない。前掲2件の判定を維持する。

## §11採択後の実装と接続条件

ここからは採択後の判定。前段の判断待ち事項は[§11](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)の範囲で実装残として扱う。T13の新規契約のみが対象で、受付済み契約には当時の権限と料金を使う。

- `df6887b5d9` の [terminal](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs) は元料金表から署名、資料量、再実行、書込、保持量と期間を検査する。見積と実績を分ける。確認窓の右端は含めない。保存欠落時は不履行と確定しない。
- `7d8b1880d1` の [successor](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs) は交代前の試行と残責任、直前の役務と連番、元の枠と追加の自己資金、確認期限を照合する。旧Joinだけでは前任と役務原本を特定できない。
- `f8c8ed4fe8` の `Window::presentation` は確認開始直前と最初の選択点、分割順、元の内容と総量を比較する。`Account::selected_account` と `check_current` は選択状態のA・J・C、当初と現在の出力、用途別残高、元契約と鍵、直前の精算、受取人を照合する。終端では既払明細を除き、支払、実burn、返還と他入力の手数料を区別する。
- 回帰の参照先は `fixed_metadata_requires_the_original_split_and_first_selected_check_point`、`fixed_service_uses_actual_work_and_a_half_open_confirmation_window`、`closure_preserves_each_source_and_does_not_reopen_paid_units`。いずれも未実行。

残る接続は版付きの署名対象・役務一覧と確認資料の受理、各元原資の既払明細と全責任の選択履歴からの再構成、実際の取引検証と同じ差分での終端保存、正逆再生と両IBDでの再照合。検査用の構造体に支出権限はない。新しいwire値や署名domainは割り当てていない。現行の空receipt拒否と通常の入力検証を維持する。

## 2026-12-29　Caseの部分支払を採用順で照合する

`e2856f4a99` と `7efb0e1213` の対象は、受理済みの初回応答を明示して現在のCから支払うop12。Pの認証、未決の責任、支払済み以外の権利は維持する。新しい全額精算の発効や、空の明細からの支出は含まない。

1. [UTXO検査](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)で選択親の原本、受領行、実入力、実出力、独立した手数料を確認する。Fullに通った取引だけを `AcceptedCasePaymentsV2` に並べる。旧処理では後継出力だけをロックし、合意側の明細リストが空だった。[候補作成](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs)が一覧と予約を引き取り、候補再計算時は前の一覧を破棄する。
2. [支払の照合](../../consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs)では、Fullの取引全体、選択親、入力数と入力内容、手数料、境界原本と記録の範囲を一致させる。受領行と単価は順に照合し、同額の入替えを認めない。各aux140の初回消費と直後のaux151の更新、必要な後継保管、元のCからの手数料控除、残り全額の出力位置、Caseとjournalの連続性を同時に検査する。事前照合用の識別値はメモリ内だけで、署名・wire・保存形式は変えていない。
3. 同一T13の適用・撤回前には元のResult・Assignment・Use・役務担当と時点を読み直す。旧保管原本が既に保持期間外の場合、その不在から契約種別を決めない。[取込](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs)は直前支払の全出力数から次の入力番号を照合する。受領行の格納順には依存しない。実際の料金表と資格の再確認には元の選択履歴の再生が必要。
4. ①の回帰対象は明細の同額入替え、境界だけの変更、行の欠落と次取引への混入、同一DAAの複数出力、撤回後の別枝での再支払。全役務の閉鎖原本、全口の残額精算、実機での再編・両IBDと測定はこの差分の合格に含めない。

## 2026-12-29　交代順と既払いの復元

①の `c9770eae5e` のCourt照合2ファイルを②の `2b73c05fd4` に反映した。以下は同一T13内でその前後に行う検査。支出権限と発効条件を維持する。

| 段階 | 通常入口と原本 | 復元後の判定 |
|---|---|---|
| 就任と退任 | `d2373946fd`・`5657820b1b` の [ProverHeadと履歴照合](../../consensus/core/src/palw_positive_rows_v2/assignment.rs) | Open、Use、退任者を含む全Joinと本人原資を数値順に比較する。新規試行は最後の一人、受理済みの試行は元の権利者を照合する |
| 支払順 | `d7f1b40e54` の [check_payment_tail](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs) | Assignment・用途・受取人ごとに口を横断して連番。撤回は末尾から。同じ取引の分割では一入力と異なる一回消費印を要求する |
| Case供給 | `0afc7ec0d4` の [Useからの読取](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs)、`8ce58c1cb4`・`d031a709ab` の [履歴再生](../../consensus/core/src/palw_state_v2/positive_assignment_case/source.rs) | 復元時に初回の要求・応答、担当、実支出、出力数と継続先を突合。Case再生では応答・作業量・料金表・受付時の原資・実入力と選択末尾の全受領行を照合する |
| 全口照合 | `a1909fbfb8` の [prior_payments](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs) と [check_replayed_worker_receipt_v2](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs) | 呼出側の既払一覧を廃止。A・Jの原資と担当、Cの初回応答と元単価、実受取人、一回消費印、支払額から控除対象を決める。成功対価はResult受理時bondの支払先とFinish、固定資料・source料金は初期worker鍵から導いた支払先を使う |

①は同額の別資料への振替、退任前後のJoin、別枝への撤回と再受理、支払済み印だけが残った状態を検査する。Pruned取込の構造検査と原本再取得後のCase再生を分け、Archivalと次の支出可否を比較する。[要件台帳](t13-recovery-closure-0010.md)の回帰は未実行。

残る入力は署名された版付き目録、前任と交代位置、固定資料の実計量と未提供確定、source以外のC全役務、資本・fraud・burnの終局原本。終了専用枠の確保と全額支払の一括確定・撤回・再適用も未接続。内部比較はこれらを生成しない。旧op12の空receiptは拒否を維持する。

## 2026-12-29　初回応答の料金と支払照会

`70bb502247`・`dbbe04285a` の[通常の部分支払](../../consensus/core/src/palw_state_v2/positive_assignment_case/source.rs)は、最初の要求、単位ごとの予約単価、正規opening、実作業量、最初の応答と選択台帳のreceiptを照合する。op12で支払う額を控除した後にも、他の初回応答の未払額と未提供の予約額を残す。重なる要求でも同じCase・kind・source・unitを一度だけ数える。既存の実入力、受取script、継続出力、別原資の手数料、onceと後継Rの検査を通す。

[ConsensusApi::palw_positive_source_payment_v2](../../consensus/core/src/api/mod.rs) はRequestId、ResultId、unitから[自ノードの選択親](../../consensus/src/pipeline/virtual_processor/processor/positive_source_read.rs)の記録を引く。予約中、実提供済み未払、支払済みの3状態を区別する。支払済みのときは受理座標・実入力・出力を返す。出力番号は支払取引の検査済みreceipt列での位置。同額の出力探索は行わない。過去の支払先出力の現存を保証しない。照会時点のCの残高は現UTXOと比較する。元の支払が外れたら新しい枝の記録から引き直す。取込世代・選択親・state root・受理列の変更、原本欠落、資源不足を未払や不履行に変換しない。期限後の読取にも提供権限は付与しない。外部RPCと画面への接続は含まない。

[終了判定](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs)は①の `worker_at_assignment_close_v2` が再生した同一Caseを使う。元の受理記録列でResultを0とした位置を引き、応答の原本・有界走査で得たopening長・元料金・支払順を確認する。未解決の要求、架空の未払単位、他の受取人、費用総額の不一致を拒否する。Cの他役務と不履行の終了原本は未接続。Jでは `110ef9c715`・`22557f1b8d` の当初の本人資本と先行Rの確認を維持する。全口を同時に確定するwriterは残る。空のop12、期限到来、署名未取得を解放条件に使わない。

追加回帰 `case_partial_payment_reserves_unpaid_first_units_and_outstanding_duties`、`case_close_matches_exact_order_and_rejects_unearned_or_extra_units` と更新した `case_source_replay_rejects_equal_value_reassignment_and_stale_payment_after_detach` は未実行。再編・再起動・両IBDでは同じ受理位置と実支出、未提供の予約額、未払額、残高、次に受理可能な操作を照合する。

## 受付明細と保管資料の実量

`334c3ce65e` の[固定資料の再計算](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/metadata.rs)を `Closed::at_close` の既払照合の前に置いた。Aと交代順のJだけを対象に、当初の料金表と物理上限、本人の上限、追加分の総枠、元の資金口、受取人・原本・受理順・各単価から得た金額を照合する。Cの役務は別の受理原本を使う。

受付料の正規受付長と保管料の目録実長を分けた。各口の正規資料を一つずつ照合し、別口での再計上を拒否する。分割内容と順序、確認開始点、最終片の受理、確認期間を再検査し、確定した未提供では受付分だけを残す。資料欠落や未決では閉鎖判定を返さない。受付2 B、資料1 Bの回帰では受付48、保管60を期待する。同じ受付で資料を2 Bにした比較では保管120を期待する。

後続 `1aeac7d9f1` で[交代時の計算](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs)と終了時の再計算を共通化した。Jは受付処理量で受付費、実保管量と確認開始までの期間で保持費、実予約量と本人責任で資本を算出する。前任を含め、口ごとの当初予約・責任・加入順・資本・料金を照合し、追加枠を原単位で控除する。後から保持の未提供が確定しても、使った追加枠は元に戻さない。回帰では受付4 B・実保管2 B・予約7 Bと、受付後に保持不成立となる別の加入を扱う。

現段階は認証済みの原本を受け取る内部照合。版付き新規契約で署名対象の目録・交代上限を読み、nativeの実検査量・必須要求と履行・未提供の確定原本を保存する入口が必要。全役務の終端確定、全口の一回精算とundoは実装残。通常の支出権限、既存の見積式と旧op12は変更していない。

## 未使用の取消・失効と利用済みの不成功返金

`9e691a16b6` で [未使用の履歴](../../consensus/core/src/palw_state_v2/positive_assignment/close.rs) を全口照合の前提にした。CaseがないときはOpenから加入列、取消時の登録鍵・両者の署名又は期限到達、未使用を確認する。取消・失効までの支払は0行。部分返金後はその支出直前の選択状態で元のop12、入力額・手数料、R、継続出力、workerと余剰の各明細、既払識別子を再計算する。照合で得た初回の返金権限は再使用できない。

[差分の往復](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs)では支払行の追加前と撤回時に同じ直前のjournalを読み、[復元](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs)では終了枠の原文参照・受理位置・期限を照合する。利用済みの不成功は[Case再生](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs)で実際のFinishとworker原資の返金を照合する。後の支出で動いたCase先端をFinishに代用しない。別口も使う支払通番と、元の出力・原資・返金済み額による一回性を分ける。

`unused_refund_replays_the_same_selected_close_across_undo_and_replacement` と `worker_return_uses_original_coin_and_leg_instead_of_shared_ordinal` は静的確認のみ。`770abe2b6c` で旧部分精算の元入力、各返金額、順序と未使用時のfee・capitalの全額保全を追加した。差分は資金行の直後に同一契約の最終位置だけを更新し、その直後にframe、headが続くことを照合する。復元は取消・失効直後の一件に戻り、元の出力・用途・未返金額を再計算する。`unused_refund_keeps_original_tranche_order_and_all_reserved_funds` は総額が同じ内訳変更、片側欠落、順序逆転、元入力の差替えと資本の流用を扱う。回帰は未実行。§11の終了記録、各役務の発生・不発生を確定する原本、全口の実支出と残責任の一括更新は引き続き実装残。

## Caseの途中の支出と継続出力

`d6d2122c74`・`c3a87a0b0e` はBindResultで消費したAssignmentのCase（v2 r1）に適用する。[補助行の復元](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs)は原資・応答の一回消費行から支出を再構成する。[順序と金額の照合](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source/chain.rs)で、受理順に各取引の入力、初回応答の件数に対応した継続出力の位置、直後の残額を照合する。最後の出力と総額が一致しても、中間入力の差替え、同じ応答の再利用、同じ時計で前後関係のない別ブロックを拒否する。復元時の一時配列は該当Caseの実際の受領行数で確保し、この行では使わないnonce索引の予約内に収める。新たな永続索引は設けない。

[保持中の拘束](../../consensus/core/src/palw_positive_rows_v2/restore/funding_relay.rs)は有効な各継続認可からも照合する。期限後に消えた行を供給・支払の証明には使わない。[Court再生](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs)では各事件の直前と末尾に、原契約・署名・責任、元出力、既払額と残る出力を比較する。再編で外れた支出を再び採用する前に、次の支出が参照する入力も元に戻す。元の役務を持たないCaseにこの検査を適用しない。

対象は既存の部分支払。§11の全口の役務終了原本、未払の確定、残債務の解放と実支出の一括適用は引き続き未完。

## 選択親の拘束と閉鎖時点の全口照合

`0d10715cb9` の [SelectedFundingV2::read](../../consensus/core/src/palw_positive_assignment_funds_v2.rs) は同じ選択親のA・C・加入者Jを一走査で読み、口座間と既存escrowの重複を拒否する。[通常候補・選択・再生](../../consensus/src/pipeline/virtual_processor/processor/selected_funding.rs) と [mempool](../../consensus/src/pipeline/virtual_processor/processor/palw.rs) で使用する。復号不能時にmempoolの `assignment_invalid` を保持する。個別の旧読取は元の範囲を維持する。

[Closed::payment](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs) はこの拘束から入力0の用途を導く。追加の拘束入力、重複、他のnative拘束との競合を拒否する。閉鎖時点のOpen、元の期間、UseとCase、退任者を含む役務数と資金口座の両方向の対応、各口のRと既払を照合し、全口分の支払を計算する。実支払時は指定の一口だけを現在の親で再照合する。各口の現入力と未払・実burn・返金の等式、他入力と釣銭・手数料の等式を分けて検査する。

回帰 `selected_assignment_cursor_cannot_shadow_an_escrow_or_an_earlier_lock`、`final_relay_accepts_only_one_current_lock_at_input_zero`、`full_payment_never_converts_contract_burn_to_a_network_fee` は未実行。新版の両journalから初回終端の役務・既払・burn権限を復元するwriterと、Full検証後のUTXO・一回消費・原資別の確定を同じ差分に束ねる入口が未接続。`Closed` は内部照合用で、旧op12の受付条件を変えない。終了・全額の2行は実装残。

<a id="close-90"></a>
## 2026-12-28　消費済みAの成功対価

c9770eae5e の [worker_at_assignment_close_v2](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs) を [Closedの全口計算](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs) から呼び出す。閉鎖位置、選択親root、Open・Use・Case・Result・journal末尾を照合し、Courtを再生する。未決・資料欠落・未解決のfraud・追及期間内を返金に変換しない。成功時は元の登録から得た支払先と金額、不成立時はPの実決定を確認する。別の終局原本を要する判定にこの経路を流用しない。

追加回帰 `all_account_close_requires_the_exact_decided_worker_leg` は判定の比較に限定。実行は後続候補で行う。op13の旧署名には前任と交代順がない。§11.1で未割当のwireとdomainを旧形式から推定せず、終了と全額支払の2行は引き続き実装残。
