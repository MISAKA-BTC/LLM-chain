# T13 新規Genesisと初回Mainnetの実装対象

第300回。判定日は固定候補の実測日とは独立。[原台帳99行](t13-implementation-finish92.md)と[復元表](t13-recovery-closure-matrix.md)のIDを維持する。[適用範囲の整理](t13-implementation-finish92-handoff.md#handoff284)と第283回の調査を引き継ぐ。初回構成は最小検証GC2。T12移行、EVM非搭載ノードでの有償PQ起動は別工程。網ID、鍵、発効値、承認履歴を共有しない。

| 集計条件 | 対象 | 実装確認 | 要修正 | 検証のみ | 承認・外部入力待ち | 条件付き延期 |
|---|---:|---:|---:|---:|---:|---:|
| 原台帳 | 99 | 80 | 16 | 1 | 2 | 0 |
| 追加2契約の不採用、発効予定・既受理・継承債務なし | 85 | 80 | 2 | 1 | 2 | 14 |
| 上記条件と第300回の共通経路の終了条件を適用 | 85 | 80 | 0 | 2 | 3 | 14 |

[集計スクリプト](../../scripts/drills/t13_closure_coverage.py) の minimal_projection は原判定から延期行だけを外す。initial_mainnet_projection は下表の2行を別判定する。下2段は条件付き試算。固定候補で適用外を確認できない契約は保留する。静的確認は80/85（94.1%）のまま。R19は独立二者の経済監査、R63は認証処理の実機測定、R66は同一条件の逐次・並列比較を①が判定する。

## 共通経路の実装終了条件

| ID | 初回判定 | 現仕様で残る本体修正 | 実装済みで実動確認を要する範囲 | 外部入力・仕様 | 残作業と再開条件 |
|---|---|---|---|---|---|
| R30 | 検証のみ | 通常の復元経路に特定した不足なし | 欠落時の保留、既払再実行の拒否、認証済み原本の再取得、既存IBDから再評価まで | 新規の取得仕様は不要。照合できる原本・採択起点がない間は停止 | ①が再編、再起動、両IBD後の資産と次の通常処理を実測。正しい原本が揃っても復帰しない場合や残高不一致で実装修正に戻す |
| R05 | 承認・外部入力待ち | 採択済みの共通部に特定した不足なし | 承認要求の受付・検査、全原因と支払の再計算、全writer停止、隔離切替、再起動後の新writerとクライアント接続、旧世代拒否 | 独立承認原本、公開承認値、配布版固有の読取・最終支払値算出形式が未確定 | ①が先に未設定時の拒否を確認。形式決定後に配布版の読取器・算出器を実装し、正規原本で隔離復帰を実証。未承認の切替不可 |

[本体の照合根拠と回帰](t13-implementation-finish92-handoff.md#handoff300) ／ [①の観測項目](t13-recovery-closure-drill.md#funds300)。要修正ゼロはこの範囲で特定できた本体の修正件数。未実装の配布版固有処理、外部承認、実動合格を含まない。

## 延期の条件

| 原ID | 受付を止める根拠 | 既受理・復元と再開条件 |
|---|---|---|
| R01、R02、R20、R21、R22、R23、R24、R25 | RFC-0010 §11.1。起動時の [validation](../../consensus/core/src/config/params/validation.rs#L513) から [validate_palw_positive_assignment_v2](../../consensus/core/src/config/params/positive_assignment_v2.rs#L169) へ進む。将来発効を含む有効設定は拒否。未設定時は [通常の搬送](../../consensus/src/pipeline/virtual_processor/positive_native_context_v2.rs#L890) で新規の役務・支払を構成しない。 | 元のAssignment、交代前の役務・同意、各口の資金と責任を消さない。発効予定、原登録、未払・返金・予約、実UTXOに依存があれば対応行を戻す。設定検査は `assigned_policy_is_some_only_future_aware_and_never_is_wholly_dormant`。 |
| R09、R10、R13、R14、R17、R26 | RFC-0009 §15。[registration](../../consensus/core/src/palw_gc2/court_v3/registration.rs) の RELEASES は空。check_profile は隔離・公開とも最小版の発効中に従来型を拒否。 | 開始済みの契約、提供義務、失権、通知、停止、未決残高は元の採択履歴で [再照合](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/replay.rs)。登録・配布予定または債務があれば該当行を戻す。R17を外しても共通の停止と復旧はR05で継続。 |

①は固定候補の配布設定、Genesisと選択履歴・スナップショットの登録、未決債務と原資を突合する。空の許可表だけでは過去の債務ゼロを認定しない。不明な契約は保留し、認証済み履歴を再取得した時点で再判定する。共通処理への依存は常時対象。[T13](../../consensus/core/src/config/params/t13.rs) はTestnet 13専用の起動条件を持つ。初回Mainnetの別の網IDにこの許可を転用しない。実際の公開構成は未承認。

## 通常経路の照合

- **R30**　[直接反証](../../consensus/core/src/palw_state_v2/minimal_review/fault.rs) の帰責と初回申告から個別の回収、原資別残高、立証者の予約、期限後支出・失権を追う。無回答だけでは違反にしない。[供給者の実支出](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore/minimal_supplier.rs) は搬送と受理を区別し、返金・残額・釣銭を再編時に同じ枝で戻す。未発行報酬・計算容量を実原資に加えない。
- **履歴欠落**　[IBD](../../protocol/flows/src/ibd/gc2_bootstrap.rs) は共有地点または保持済みの採択起点から再生する。[資料取得](../../protocol/flows/src/ibd/cold_original.rs) は同じ取込世代の選択先端を検査。受理履歴は元の両rootと原資が再現できる場合のみ再読する。欠落があった同じ世代・先端で全ページを再確認したら [既存の再評価通知](../../consensus/src/consensus/gc2_material_gate.rs) で処理を再開する。実行済みの差分欠落を新規支払として処理しない。現用所有者を別のcheckpointで置き換えない。原本の再取得と現用DBの消失差分の補修は分ける。現物を再構成できない場合は保留し、検証可能な原本または採択起点からの復元を要求する。任意のDB破損の自動補修は終了条件に含めない。任意の過去差分取得方式は追加していない。
- **R05**　[起動処理](../../consensus/src/consensus/factory/gc2_recovery.rs) の finish_recovery_handoff → check_recovered_cut → [adopt](../../consensus/src/model/stores/gc2_bootstrap/trust/review/handoff.rs) → 管理情報の一括更新 → 物理原本切替 → 同じ固定値で再オープン → publish_verified_writer。旧writerは再開不可。全停止原因、支払履歴、未決義務、原本と所有者の照合を要求する。切替後は同じ操作を再実行しない。
- **承認境界**　[原本の読取](../../consensus/src/model/stores/gc2_bootstrap/trust/review/record.rs) と [支払の再計算](../../consensus/src/model/stores/gc2_bootstrap/trust/review/payments.rs) には独立した承認版の読取器・再計算器が要る。RELEASES、APPROVED、INDEPENDENT は未設定。欠落時は review_status の lastRequiredCheck を観測し、署名・支払を止める。§11.8.1の起点形式から独立証拠の形式を推定しない。隔離専用の切替を公開復旧へ広げない。実際の入力と全writer・クライアントの復帰確認は残る。

## RFC・ADR別の適用範囲

[原則](../PRINCIPLES.md) と現行20対。各番号から実装入口、消費先、復元、回帰、既存コミットの対応行に戻れる。歴史的な全契約の判定はそのまま残す。以下は今回の影響範囲であり、各RFC全体の合格宣言を含まない。

| 復元表 | 根拠 | 初回適用と確認点 |
|---|---|---|
| [0001](t13-recovery-closure-matrix.md#L76) | [RFC](../rfc/0001-principles-and-governance.md)・[ADR](../adr/0001-principles-and-authority.md) | Falcon、Account、EVMの認可と資産。占有原本とD07を保持。R05の信頼起点と全writerを照合。 |
| [0002](t13-recovery-closure-matrix.md#L77) | [RFC](../rfc/0002-tensor-ir-kernels-and-runtime.md)・[ADR](../adr/0002-deterministic-kernels-and-runtime.md) | 規範実行と再起動後の入力・カーネル一致。別モデルの中間状態を転用しない。 |
| [0003](t13-recovery-closure-matrix.md#L78) | [RFC](../rfc/0003-jobs-tokenizers-and-generation.md)・[ADR](../adr/0003-jobs-and-tokenizer-contract.md) | 受理時のJob、tokenizer、停止条件、元入力、釣銭と未成熟原資を保持。 |
| [0004](t13-recovery-closure-matrix.md#L79) | [RFC](../rfc/0004-fow1-execution-and-ticket.md)・[ADR](../adr/0004-execution-bound-ticket-and-work-identity.md) | 一意Ticket、同じClaimの受賞・消費履歴と再編時の撤回。 |
| [0005](t13-recovery-closure-matrix.md#L80) | [RFC](../rfc/0005-qf1-qwen3-execution-profile.md)・[ADR](../adr/0005-qwen3-execution-and-readout.md) | QF1の受付時契約と資格。REVIEW_HOLDを維持。 |
| [0006](t13-recovery-closure-matrix.md#L81) | [RFC](../rfc/0006-tb1-randomness-and-release.md)・[ADR](../adr/0006-threshold-randomness-and-custody.md) | TB1常駐役務、独立乱数、交代、旧役務の責任と復旧予約。専用搬送の統合は①。 |
| [0007](t13-recovery-closure-matrix.md#L82) | [RFC](../rfc/0007-bft-model-admission.md)・[ADR](../adr/0007-bft-only-model-admission.md) | BFT決議、全7モデルの認可、6有償モデル、復旧専用BASE。次Jobは発効済みの規則。 |
| [0008](t13-recovery-closure-matrix.md#L83) | [RFC](../rfc/0008-g14-panel-and-verification.md)・[ADR](../adr/0008-one-panel-independent-reexecution.md) | G14正規1席の完全再実行、承認と公開反証の原期限。 |
| [0009](t13-recovery-closure-matrix.md#L84) | [RFC](../rfc/0009-court-and-claim-final.md)・[ADR](../adr/0009-bounded-court-and-verification-gated-final.md) | 最小GC2のCourt、初回申告、帰責とFinal。R30の回収と返金。追加契約は上表。 |
| [0010](t13-recovery-closure-matrix.md#L85) | [RFC](../rfc/0010-materials-and-funded-delivery.md)・[ADR](../adr/0010-public-materials-and-funded-service.md) | 資料の公開、提供費、保管と共有資料の実支出。限定Assignmentを分離しても共通精算は維持。 |
| [0011](t13-recovery-closure-matrix.md#L86) | [RFC](../rfc/0011-gate-c-and-consensus-credit.md)・[ADR](../adr/0011-independent-gate-c-certification.md) | 元契約の認証と成熟。新規Claimに旧契約専用の独立Gate Cを課さない。 |
| [0012](t13-recovery-closure-matrix.md#L87) | [RFC](../rfc/0012-bonds-budgets-and-slashing.md)・[ADR](../adr/0012-role-bonds-budgets-and-slashing.md) | 拘束、失権、消却、返金、役務報酬。R30で条件付きUTXOと確定債務を照合。 |
| [0013](t13-recovery-closure-matrix.md#L88) | [RFC](../rfc/0013-model-work-accounting.md)・[ADR](../adr/0013-model-work-accounting.md) | 現行の仕事量・役務履歴を復元。MWA1は提案のまま。 |
| [0014](t13-recovery-closure-matrix.md#L89) | [RFC](../rfc/0014-exec-schedule-and-capacity.md)・[ADR](../adr/0014-exec-capacity-and-consensus-clock.md) | EXECの親別予定、保護枠、撤回。1秒刻みの予定と実受理を別に測る。 |
| [0015](t13-recovery-closure-matrix.md#L90) | [RFC](../rfc/0015-dag-blocks-and-settlement.md)・[ADR](../adr/0015-dag-awards-and-settlement.md) | 自然受賞・成熟・実支払・再投資と後続Job。R30の既払を重複させない。 |
| [0016](t13-recovery-closure-matrix.md#L91) | [RFC](../rfc/0016-position-market-and-rewards.md)・[ADR](../adr/0016-position-economics-and-permanent-liquidity.md) | Native UTXO、Native Account、POSITION、永久LP、MOE3、MDC-24、注文・部分約定・取消・返金。 |
| [0017](t13-recovery-closure-matrix.md#L92) | [RFC](../rfc/0017-model-stop-and-retirement.md)・[ADR](../adr/0017-model-control-and-retirement.md) | 停止・廃止と原契約の未決責任。個別Court回収と廃止処分を区別。 |
| [0018](t13-recovery-closure-matrix.md#L93) | [RFC](../rfc/0018-storage-pruning-and-ibd.md)・[ADR](../adr/0018-bounded-storage-pruning-and-ibd.md) | DB v11、GC・物理容量、再起動、再編、Pruned／Archival IBD。R30・R05の選択枝を共有。 |
| [0019](t13-recovery-closure-matrix.md#L94) | [RFC](../rfc/0019-clients-rpc-and-diagnostics.md)・[ADR](../adr/0019-clients-and-cause-preserving-diagnostics.md) | API、SDK、CLI、Native Wallet、WASM、Studio。保留・未取得・撤回・世代変更後の旧応答を区別。 |
| [0020](t13-recovery-closure-matrix.md#L95) | [RFC](../rfc/0020-devnet-release-and-migration.md)・[ADR](../adr/0020-devnet-activation-and-document-governance.md) | 新規Genesis、発効点、承認境界。①が同一候補と会期で全46項目・TB1追加6群を判定。 |

[第293回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff293) ／ [①の観測条件](t13-recovery-closure-drill.md#funds293)

[第294回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff294) ／ [①の観測条件](t13-recovery-closure-drill.md#funds294)。追加の保管義務がない場合も両釣銭の確認を要求するのは、欠落した差分を二表から復元する場合に限る。通常の受理条件は維持。

通常のGC2再起動時は [validate_maturity_cold_start_v1](../../consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs) で、最新差分の外にある支出可能な残高も含めて[実表](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs)を検査。未完の取込は昇格前に検査し、承認世代の再起動は既存の verify_recovery_v1 で検査する。

[第295回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff295) ／ [①の観測条件](t13-recovery-closure-drill.md#funds295)。複数の差分を再構成できるのは元の受理済み本文・全入力・各段の両端を照合できる場合に限る。停止中の再試行と既払再計算で原本が矛盾すれば復帰不可。

[第296回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff296) ／ [①の観測条件](t13-recovery-closure-drill.md#funds296)。支払前の表が使えない取込・再起動でも受理済み本文と全原資を再読する。復旧では一つの出力時点に継承された既払・未払を契約別に照合し、二重使用や原資IDの不一致を拒否する。

[第297回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff297) ／ [①の観測条件](t13-recovery-closure-drill.md#funds297)。診断で判明した資料欠落も全件確認後に再評価し、独立復旧中の枝変更で再走査する。公開応答の検査状態と停止した起点をRPC・CLI・Studioで照合。

[第298回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff298) ／ [①の観測条件](t13-recovery-closure-drill.md#funds298)。最小GC2の支払復元で先行グループの中間出力を既存の読取上限内で再検査する。対象原資や釣銭を残高へ重ねて加えず、同じ出力の二重使用を拒否。

[第299回の差分と対象回帰](t13-implementation-finish92-handoff.md#handoff299) ／ [①の観測条件](t13-recovery-closure-drill.md#funds299)。受理済み本文と親子のUTXOから復元した一時差分を再編・配信・EXECで照合。復旧前後で起点や世代が同じ場合もGC2公開内容とPOSITIONの仮想DAAを再検査。
