# RFC-0010 §9.7.2　全役務終了と一回全額精算の判定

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
