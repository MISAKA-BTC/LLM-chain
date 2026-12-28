# T13　統合状況と残件

<a id="progress-90"></a>
## 2026-12-28　②〜④の統合と隔離候補の分離

統合先は両リポジトリの `codex/t13-integrated`。以後の実装と隔離試験は単独で進める。T13新規Genesisに限定し、既存のT12台帳は移行しない。

| 対象 | 統合した版 | 反映先と確認 |
|---|---|---|
| ② 復旧・精算 | db8c28ea8b と作業中29ファイルの保存点 49d32fa5c7 | 2ef291793b、3aff011f10。元の作業ツリーとステージは保全。TB1のローカル投票記録とGC2の署名呼出しを両方維持 |
| ③ クライアント | LLMarket 7efc05241a、Studio 724d99c | 816a59b979、a0834c2 |
| ④ 契約・市場 | 上場実装末尾 eea8a71ed2 まで | 既に祖先。統合時のLLMarketのローカルT13ブランチ18本中、未統合0本。Studioも未統合0本 |
| 隔離候補 | LLMarket 1fb6e06056、Studio a0834c2 | [4対象の型検査・隔離計画](../devnet/t13-market-rewards.md#market-90) |
| 候補固定後 | LLMarket fe5e92e746、c9770eae5e、Studio 5c027d9 | [注文と精算](t13-rfc-implementation.md#integration-90)。固定済みのRustバイナリには含まれない |

[前回の1097/1196](#progress-89) は静的な集計。枝の統合や起動準備を根拠に再採点していない。後続Jobの実原資、全口精算の同時保存、履歴復元、独立復旧、毎秒EXECの継続供給、全モデル無人運転を引き続き個別に扱う。実動46行と公開判定は別に管理する。

<a id="progress-89"></a>
## 2026-12-28　統合89の静的確認と分担案

実装基点はLLMarket b79cebac06、Studio 2d146aa。[統合89の実装](t13-rfc-implementation.md#integration-89) ／ [②への追加Goal案](t13-codex2-client-evidence-goal.md)。

| 対象 | 件数 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① TB1・EXEC・決済・市場の分解済み要件 | 81 | 64 | 1 | 16 | 0 |
| ② [復旧台帳](t13-recovery-closure-handoff.md) | 686 | 608 | 27 | 51 | 0 |
| ③ [クライアントの操作別受入表](t13-client-execution-contracts.md) | 12 | 8 | 1 | 3 | 0 |
| ④ [契約台帳](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 合計 | 1196 | 1097 | 29 | 70 | 0 |

集計済みの静的確認率91.7%。[発行](t13-exec-closure-matrix.md#exec-89)と[上場受付](t13-market-closure-matrix.md#market-89)の2件を実装残から移した。①③は部分集計。全要件の網羅、実動、公開可否は未判定。[後続Job](t13-settlement-closure-matrix.md#settlement-89)は引き続き実装残。

②の78件は③の残件に加算しない。③の接続待ちのうち独立復旧と外部履行は②に供給側を分担する案。途中注文は①と③、モデル別規則更新は③に残す。③のGenesis識別と予約額の変更だけでモデル規則更新の全体を完了としない。

<a id="progress-88"></a>
## 2026-12-28　統合88の静的確認

LLMarket `8a4962a49b`、Studio `e3250e7`。[EXECの追加実装](t13-rfc-implementation.md#integration-88)と[④への継続Goal](t13-codex4-listing-goal.md#resume-88)。集計は[統合87](#progress-87)と同じ1,196件中、実装確認1,095件、接続待ち70件、実装残31件、仕様決定待ち0件。④への分担は市場の実装残1件と接続待ち4件の範囲内。v7起動と同時負荷の実測を未達として維持する。

<a id="progress-87"></a>
## 2026-12-28　統合87の静的確認

LLMarket `d2ce646c82`、Studio `e3250e7`。[通常経路と残件](t13-rfc-implementation.md#integration-87) ／ [決済](t13-settlement-closure-matrix.md#settlement-87) ／ [②の照合](t13-recovery-review-87.md)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 62 | 3 | 16 | 0 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 608 | 27 | 51 | 0 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 台帳行の合計 | 1196 | 1095 | 31 | 70 | 0 |

**静的確認率は1,095/1,196件（91.6%）。** RFC-0001の10件とRFC-0015の2件を接続待ちから移した。①③の範囲は分解済みの要件に限る。追加差分や引継ぎの数を件数に加算しない。実動合格と公開可否は未判定。

- ①の実装残は最後のJobの原資・役務・保管、毎秒EXECの発行と制御枠、④に分担した上場受付の3件。市場の新規v7は引き続き起動保留。
- ②の実装残27件は通常認可3、Court 14、資料8、担保1、保存1。③の実装残1件は[モデル別規則の更新](t13-client-execution-contracts.md)。全体で実装残31件、接続待ち70件。

<a id="progress-86"></a>
## 2026-12-28　統合86の静的確認

LLMarket `1981328f79`、Studio `c76b36d`。[実装記録](t13-rfc-implementation.md#integration-86) ／ [④の追加Goal](t13-codex4-listing-goal.md)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 60 | 3 | 18 | 0 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 598 | 27 | 61 | 0 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 台帳行の合計 | 1196 | 1083 | 31 | 82 | 0 |

**静的確認率は1,083/1,196件（90.6%）。** 前回から市場会計7件、Courtの受入行列、必要帯域の計9件を更新。①③の分母は引き続き部分集計。実動合格、全要件の網羅、公開承認を示さない。新規市場専用の乱数供給が未接続で、v7は3網とも起動保留。

<a id="progress-85"></a>
## 2026-12-28　統合85の仕様決定

LLMarket `27100e304e`、Studio `a869dd1`。[統合85の仕様決定](t13-spec-decisions-85.md)と[次会期の観測](../devnet/t13-market-rewards.md#market-85)。[実装記録](t13-rfc-implementation.md#integration-85)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 53 | 3 | 25 | 0 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 596 | 27 | 63 | 0 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 台帳行の合計 | 1196 | 1074 | 31 | 91 | 0 |

**静的確認率は1,074/1,196件（89.8%）のまま。** 仕様決定待ちは②25件と①2件の計27件から0件へ。新規契約の処理・設定・観測が必要なため、全件を実装残へ移した。①③は分解済み範囲だけを集計した。全RFCの網羅率、実動合格率、公開承認を示さない。過去の集計は各時点の記録として保持する。

<a id="progress-84"></a>
## 2026-12-28　統合84の静的確認

LLMarket 95d54742b1、Studio ae717af。[実装記録](t13-rfc-implementation.md#integration-84)と[次会期の観測](../devnet/t13-market-rewards.md#market-84)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 53 | 1 | 25 | 2 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 596 | 2 | 63 | 25 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 台帳行の合計 | 1196 | 1074 | 4 | 91 | 27 |

**静的確認は1,074/1,196行（89.8%）**。統合83と同じ集計範囲。①のTB1起動枠と市場の同時上限を更新。②③の後続変更は実装に取り込んだ。担当台帳の再判定前の行は前回と同じ判定に保った。分母には①③の未分解の要件が含まれない。全体の達成率、実動合格率、残工数は未確定。

残る122行には、最後のJobまでの資源、資料提供者への全額精算、モデル別規則、EXECの公開値と市場資産の決済条件が含まれる。④の[追加担当範囲](t13-codex4-market-accounting-goal.md)は市場の既存行に含める。TB1の予備検査は将来のブロック収録の実証を兼ねない。

<a id="progress-83"></a>
## 2026-12-28　統合83の静的確認

LLMarket 実装 b8a7333b76、引継ぎ f098dc3abc、Studio fc163c2。[統合内容](t13-rfc-implementation.md#integration-83)と[検証への引継ぎ](../devnet/t13-market-rewards.md#market-83)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 51 | 1 | 27 | 2 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 596 | 2 | 63 | 25 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 417 | 417 | 0 | 0 | 0 |
| 台帳行の合計 | 1196 | 1072 | 4 | 93 | 27 |

**台帳の静的確認率は89.6%**。統合82から対象は1行増、確認済みは12行増。残り124行のうち、接続待ちには他担当の実装を照合する行も含む。①〜③は要件IDのある行から対象外を除外し、④は主担当10 RFCの集計のみ。①と③の分母は未確定で、粒度も異なる。全RFCの実装完成率や実動合格率は算出していない。

- ①はTB1の将来収録枠と最後のJobまでの独立原資・役務・保管を継続。毎秒EXECの公開値は未確定。
- ②の[資料提供者精算2行](t13-recovery-closure-open.md)には全役務終了の原本と残余の帰属が必要。③はモデル別規則の更新を含め、後続の[クライアント引継ぎ](t13-client-certified-attempts.md)も参照する。
- ④の[417行と回帰索引](t13-contract-closure-handoff.md)を統合。[追加Goalの市場会計7行](t13-codex4-market-accounting-goal.md)は①の既存の接続待ちに含む。担当変更で件数は増やさない。

<a id="progress-82"></a>
## 2026-12-28　統合82の静的確認

LLMarket `6aed094fa1`、Studio `401dd0d`。[統合内容](t13-rfc-implementation.md#integration-82)と[実証の引継ぎ](../devnet/t13-market-rewards.md#market-82)。

| 集計した台帳 | 対象 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち |
|---|---:|---:|---:|---:|---:|
| ① [TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の分解済み要件 | 81 | 47 | 1 | 31 | 2 |
| ② [口座](t13-recovery-closure-0001.md)・[Court](t13-recovery-closure-0009.md)・[資料](t13-recovery-closure-0010.md)・[担保](t13-recovery-closure-0012.md)・[保存](t13-recovery-closure-0018.md) | 686 | 591 | 2 | 70 | 23 |
| ③ [clients70の操作別受入表](t13-client-execution-contracts.md)のみ | 12 | 8 | 1 | 3 | 0 |
| ④ [契約・発効の主担当10 RFC](t13-contract-closure-matrix.md) | 416 | 414 | 0 | 2 | 0 |
| 台帳行の合計 | 1195 | 1060 | 4 | 106 | 25 |

**確認済みの行は88.7%**。①〜③は上記各表の要件IDで始まる行の判定欄を集計し、対象外を除いた。④は主担当集計の10行を使用し、全20 RFCの横断表は除いた。統合82で①の選択辺・期限後復旧の2行を更新した。④の旧署名入口2行は追加変更を含めた配布範囲の再照合を待つ。

各表の粒度、対象版、重複し得る接続作業は異なる。①と③の全要件の分母は未確定。行数から全20 RFCの完成率、残工数や実動合格率は算出できない。未確認135行には他担当の実装済み箇所を統合後に照合する作業も含む。

**2026-12-28　統合81**　LLMarket `a03ce404a4`、Studio `1033151`。[統合した範囲](t13-rfc-implementation.md#integration-81) ／ [②と④の次の担当](t13-rfc-closure.md#handoff-81) ／ [実証引継ぎ](../devnet/t13-market-rewards.md#market-81)。担当台帳の分母と確認版は異なる。全20 RFCの要件別完了率は未確定。

**2026-12-28　統合80**　LLMarket `775ee2566a`、Studio `ee743ab`。[①の実装と③の統合](t13-rfc-implementation.md#integration-80) ／ [実証担当への追記](../devnet/t13-market-rewards.md#market-80)。最小検証の後続認証不足を通常の有限Job巡回へ接続した。最後のJobまでの独立資源計画と、②④による復元・発効条件との照合が残る。要件別の完了率は未確定。

**2026-12-28　統合79**　LLMarket `fdaa680ee8`、Studio `0bf6aa8`。[変更と担当間の接続](t13-rfc-implementation.md#integration-79) ／ [実測の引継ぎ](../devnet/t13-market-rewards.md#market-79)。[TB1](t13-tb1-closure-matrix.md)・[EXEC](t13-exec-closure-matrix.md)・[受賞と決済](t13-settlement-closure-matrix.md)・[市場](t13-market-closure-matrix.md)の照合範囲を記録。要件別の分母は確定前。

**2026-12-28　統合78**　LLMarket `48bcc796cf`、Studio `0bf6aa8`。[通常経路の変更](t13-rfc-implementation.md#integration-78)と[実測の引継ぎ](../devnet/t13-market-rewards.md#market-78)。

[全20 RFCの最終分担と完了条件](t13-rfc-closure.md) ／ [② 資産・Court・供給・全体復元](t13-codex2-closure-goal.md) ／ [④ 実行・資格・認証・全体発効](t13-codex4-closure-goal.md)。②の[共有資料](t13-codex2-material-retention-goal.md)は新しいGoalに含める。

## 統合78の静的評価

従来の[4点法](#implementation-estimate)で3点以上のRFCは **18 / 20件（90%）**。これは主要な通常経路に接続したと評価した文書の割合。旧契約・失敗処理・復元の網羅まで含めた点数は **58 / 80点（72.5%）**。各文書の分量は異なる。採択済み要件ごとの実装率、残工数、実動合格率、公開可否は未確定。RFC-0013は提案の境界を扱い、MWA1の採用を意味しない。

| 段階 | RFC | 件数 | 小計 |
|---|---|---:|---:|
| 4点　通常経路・旧契約・失敗処理・復元まで採択範囲を網羅確認 | なし | 0 | 0 |
| 3点　主要な通常経路に接続 | 0002、0003、0004、0006、0007、0008、0009、0010、0011、0012、0013、0014、0015、0016、0017、0018、0019、0020 | 18 | 54 |
| 2点　主要規則と状態処理を実装 | 0001、0005 | 2 | 4 |

統合76の57点からRFC-0020を2点から3点に変更した。[通常起動](../../kaspad/src/daemon.rs)の `startup::configured` と `prepare` から[事前判定](../../kaspad/src/daemon/startup.rs)の `readiness::evaluate`・`require_requested`、[Factory](../../consensus/src/consensus/factory.rs)の `prepare_writable_for_startup` と `require_history` を確認した。公開実値の承認と配布は別判定。RFC-0001と0005の据置きは採択範囲の接続確認が残るため。未採択の公開復旧契約やREVIEW_HOLDの解除を実装完了の要件に加えない。

RFC-0012は②の[一括予約と復元](t13-job-resources-handoff.md)を受け、2点から3点へ変更。[Job選択と再開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)の `supply_once` から[共有予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_resources.rs)の `acquire`・`Attempt::commit`・`recheck`、起動時の `prepared`・`restore` への接続を確認。独立ホストでは共有台帳への加入または支出権限の分離が必要。旧契約別の回収、全中断点と物理資源の復元までの網羅確認は保留。

- 0001　③の[Falcon原本・入金照合](t13-client-restart-credits.md)を統合。②の[通常Falcon認可と資産保全](t13-asset-recovery-handoff.md)を統合。EVM保留の再照合を接続。独立復旧の有償搬送は隔離限定。統合77で[同一Genesisの履歴照合](t13-recovery-history-handoff.md)を追加。公開用の独立復旧契約、後継Falcon登録、独立復旧原本の網内配布は未接続。T12からの資産・DB・IBD移行は対象外。
- 0005　④の[QF1資格・非報酬評価・復元](t13-qf1-eligibility-handoff.md)を統合。統合71で再実行、資料待ちからの再開、手数料担当への引渡し、選択受理と裁定の照合を追加。統合72で選択済み登録からの常駐再実行、明示した別原資による末尾資料の要求を接続。統合73で適用契約の選出席から承認を搬送し、選択枝で受理を照合する経路を追加。当選者限定の公開契約は新規非報酬評価と承認を受け付けない。REVIEW_HOLDを維持。
- 0011　④の[契約別認証と後発反証](t13-credit-finality-handoff.md)を `8445f398de` で統合。標準G14の有償Final位置の保存、GC2の元契約別の認証、反証後の失権と報酬解放前の再照合、履歴復元を通常経路で確認し3点へ。旧契約別の全中断点、履歴不足時の再開の網羅確認は保留。
- 0020　統合77で[起動と発効履歴](t13-launch-readiness-handoff.md)を統合。有償Genesisと実際の発効値の承認・配布は保留。T12履歴の取込みは不要。未承認の公開設定を使わない。

前回の担当指示　[② 同一Genesisの復旧履歴とIBD](t13-codex2-recovery-history-goal.md)／[④ 起動・発効・網設定の整合](t13-codex4-launch-readiness-goal.md)。①はTB1・EXEC・市場・EVM保留処理と統合、③はクライアントと外部RPCを担当する。

毎秒EXECの実受理、自然受賞から決済・再投資・後続Jobまでの同一会期での継続は未実証。

統合76で③の[複数支払人・PANEL・外部履行照会](t13-client-shared-writers.md)まで取り込み、取引プールの親変更時の再検査を単件・一括・孤児昇格に接続。外部業者による実際の履行、連続再編時の再告知と実受理、同時負荷時の遅延は未確認。

## 12月28日　統合60時点の実装見積もりと統合68の追記

前回と同じ[4段階](#implementation-estimate)で、20 RFCを均等に採点した今回の見積もりは **55 / 80点（約7割）**。前回49点から、主な通常経路の接続を確認した5件を2点から3点、配布設定の1件を1点から2点に変更。要件数に対する完了率や残り日数、実動合格率には換算できない。

| 点数 | RFC | 根拠と残件 |
|---|---|---|
| 3点を維持 | 0002、0003、0004、0007、0008、0009、0010、0013、0017、0018 | 前回と同じ。最小GC2とPruned IBDの復元追補も統合。旧契約、全障害、復元を含む網羅判定は保留。 |
| 3点へ | 0006、0014 | [統合53以後](t13-rfc-implementation.md)の交代・独立回、通常の停止照合、毎秒EXECの起動・再照会・提出。世代をまたぐ連続供給と負荷下の毎秒受理は未実測。 |
| 3点へ | 0015、0016、0019 | 05a697f054 で[採掘と報酬循環](t13-mining-cycle-handoff.md)を統合。約定、返金、POSITIONの受理順とCLI・RPC照合へ接続。外部提供者、全クライアントの復旧、同一会期での自然受賞後の継続が残る。 |
| 2点を維持 | 0001、0005、0011、0012 | 一般旧資産の移行と独立復旧、QF1の公開資格、契約別の認証、共有資源の同時予約と中断復旧を継続。 |
| 2点へ | 0020 | 7c70b66379 で[Mainnet起動と発効履歴](t13-mainnet-startup-handoff.md)を統合。承認済みの有償Genesis・発効値・実履歴が揃わず、現行配布設定では有償起動を拒否。 |

統合68で②の[並列Jobの資源予約](t13-job-resources-handoff.md)、③の[同一ブロック内の取消と返金](t13-client-trade-payments.md)まで取り込んだ。④の[モデル認可・初回配賦](t13-model-first-exec-handoff.md)の発効条件を単独見積と複数予約で共通化。予約の排他は同じ予約ホームまたは加入済みの共有領域で働く。ホスト間の排他と障害時の復元は未実測。

①はTB1・EXEC・市場と全体統合、③はクライアント・外部RPC、④は[QF1の資格、非報酬評価と復元](t13-codex4-resume.md)。契約ごとの認証、一般旧資産と独立復旧、認証済みの外部提供者、Mainnet配布実値の照合が残る。公開値の確定と発効は別途承認を要する。

## 以下は12月27日の記録

2026-12-27 JST。対象は本体・最小GC2復元・クライアントの3担当。実装入口、静的確認、実行結果、公開可否を区別する。**ソースを統合済み。Mainnet公開判定は保留。** [原則](../PRINCIPLES.md)、[20 RFC](../rfc/README.md)、[20 ADR](../adr/README.md)を適用し、[実装入口の一覧](t13-rfc-implementation.md)と併読する。

<a id="implementation-estimate"></a>
## 12月27日　通常経路の実装見積もり

LLMarket `b48e4d7a16` とStudio `b4da89485c` が対象。[20 RFCの管理表](t13-rfc-implementation.md)のRust参照先56ファイルと統合記録から、**実装進度を約6割**と見積もる。これは今回の静的調査用の目安であり、合意・契約・公開条件には使わない。

各RFCを等しく4点満点で扱う。1点は実装入口と設定、2点は主要規則と状態処理、3点は主要な通常の呼出経路まで接続、4点は採択済み範囲の通常経路、旧契約、失敗時処理、復元までの実装確認。提案のみのMWA1や未採択のEXEC増枠を追加要件に数えない。規模や依存リスクの差があるため、要件単位の完成率、残工数、試験合格率、公開可能性はこの点数から換算しない。

| 段階 | RFC | 根拠・留保 | 小計 |
|---|---|---|---|
| 3点 | 0002、0003、0004、0007、0008、0009、0010、0013、0017、0018 | 実行・Job入力・Ticket、登録・G14・Court・資料供給、仕事量・停止・Pruned復元に通常の呼出経路がある。全モデル、全世代、分岐時の同一性や旧債務までの網羅は未確認。 | 30 |
| 2点 | 0001、0005、0006、0011、0012、0014、0015、0016、0019 | 移行時の鍵復旧、QF1の公開資格、世代をまたぐ乱数供給、契約別GC2認証、同時予約、実時間搬送、決済から次Jobへの循環、市場とクライアントの整合に接続・確認が残る。 | 18 |
| 1点 | 0020 | [配布設定](../../consensus/core/src/config/params.rs)のMAINNET_PARAMSでは有償TB1や世代設定が未指定。確定した初期値、実履歴に基づく移行、発効条件が残る。 | 1 |

合計49 / 80点。統合版の型検査と実行は別途必要。別会期の成功、回帰関数の件数、APIレビューは加点していない。

### 統合後のPOSITION連続移転

LLMarket `ab55aee259` とStudio `195662390d`。RFC-0016・0019 の一部を追加。点数は49 / 80点を維持。

[受理履歴](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)から同一モデルの全候補を取引ID単位で集め、署名者の推測で他の候補を捨てない。[SDKの判定](../../misaka/palw/sdk/src/moe3_position/movement/group.rs)は同じ一般口座から同じ別口座への直接移転2〜64件に限る。現契約ではモデルと署名者で通番を管理し、成功した1件だけが1進める。対象署名者の通番増分が全候補数と一致し、全件の通番が連続している場合に、元取引、期限、残高の減少と増加、許可残量を照合する。受理IDの列順に依存しない。64件は読取時の制限で合意上の収録上限に影響しない。

Studio は対象IDの額と全件合計を分けて照合・表示する。再編で受理が外れた場合や履歴不足では適用済みと表示しない。混在時の通番照合は次節を参照。個別の残高差額とWallet・WASMを含む追加版の明細は残件。型検査と実行試験は未実施。

<a id="mixed-actions"></a>
### 混在するPOSITION操作と注文台帳の照合

LLMarket `075c904e33`、Studio `4a7c01ef3b`。RFC-0016・0019 の通常の position-receipt に接続。[合意上の移転](../../consensus/core/src/palw_state_v2/moe3_order.rs)と[注文・変更・取消](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs)は、受理時契約で同じモデル・署名者の次の通番に一致した成功操作だけが通番を1進める。[SDK](../../misaka/palw/sdk/src/moe3_position/movement/action.rs)は前後の通番の間を全候補で覆えることを確認。対象通番を通過し、同じモデルでその番号を書ける候補が対象だけなら消費、通過していなければ当該ブロックで未消費。別の支払者も含め同じ番号の候補が複数ある場合は通過しても帰属不明。欠損、逆行、読取上限超過では確定表示を行わない。

[CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)は署名原本、元ブロックと位置、受理ID根、前後の状態を照合する。注文は同一公開状態の注文ID・所有者・モデルを照合し、取消は対象ID、取消取引IDと受理ブロックを要求。変更は新しい注文と旧注文の取消を両方確認し、片側欠落時は一致と扱わない。再編による撤回・履歴不足で前の適用結果を維持しない。Studioは通番の消費と注文台帳の一致を表示し、個別の残高差、約定、決済、返金、出金を推定しない。旧応答を維持。混在時の資産明細、同一通番の複数候補の完全な区別、Wallet・WASMは引き続き残件。

### 独立した後続Jobの容量判定

[受付前の再計算](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)は、明示的なpipeline_version 1、全件が固定割当、個別EXEC、同じ候補の正確な需要が揃い下限見積もりがない場合に限定する。合計が容量不足のときに別の未着手Jobを次の当番へ送り、当番と保留できない全需要を同じ選択状態で再計算する。共同EXEC、単なる見積もり、従来の直列契約をこの処理で分割しない。割当・支払・署名済み予約やCourt期限は変更しない。

[署名前](../../misaka/apps/cli/src/paid_submission.rs)に保留したJobの記録と実際の需要を再照合する。aggregateAttempt、prospectiveJobs、deferredJobsで初回の合算結果と今回の負担を区別する。保留を含む判定では全件の成功を表示しない。B04・B05で最後の枠の競合、部分署名、再起動、再編、不足解消後の再開を観測する。C05の実再投資は別判定。

## 12月27日の追加統合

LLMarketのソースは `01318bab7a`、Studioは `b4da89485c`。前回の記録版 `4d0869d75f` との差は31ファイル。元の作業場所の試験結果と今回の差分の合否を区別する。

| 入力 | 取り込んだ範囲 | 持ち越し |
|---|---|---|
| 公開Testnet12 `72ee31b1dd` と記録 `8997f9c2fe` | `88cbd8fdf6` で[公開通信鍵の読取](../../consensus/core/src/palw_tb1/common_keys.rs)を移植。通常役務の3用途と独立ラウンドの2用途で、選択された登録点、割当、席、役務鍵、対象の全コミットメントを照合。原本からの保存前後に選択状態を再確認。 | 事故対応のT12XKP01、専用Fenceと `9415f60e20` の専用名簿・支払枠はT12側限定。T13には当該契約がなく、通常の鍵登録として受理しない。署名権は増やさない。 |
| Devnet issued37 | [即時配分](../../scripts/drills/t13_immediate_income.py)、[再投資](../../scripts/drills/t13_reinvestment.py)を含む対象22ファイルは共有版と全件一致。うち15件は当時のSHA-256と一致し、残る7件は更新後の共有版を維持。 | 過去の1,855件は今回のソースの合格に加算しない。第3世代以降も含む実受賞・成熟・再投資と後続Jobの観測が残る。 |
| Devnet共有版と候補ビルド | `d6b0bc989e` でN190までの15ファイルを追加。中断したUTXO複製の行照合、ローカル異常と通信・資源待ちの区別。候補 `7ded7775e3` と `38d2b43a8b` をマージし、Job共有枠の資源計算と承認ファイルの内容照合を修正。 | 旧版の検査と統合版の型検査を区別する。 |
| 統合版の履歴照会 `c3b3097631` | [RPC受理ページ](../../rpc/service/src/converter/consensus/acceptance.rs)は同じセッション内で直接読んだ経路に限定し、公開世代・先端・取込世代・剪定点・保持根の不変を照合。履歴の境界変更は再取得、先端の変更・外部経路は全取外しと接頭辞を再確認。 | 先端が継続的に変化する場合と並行照会での進行は未実測。 |
| V1・V2の突合 | [GC2分割読取](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)は公開の件数制限付き経路を再開して完了した場合だけ、資源予約できれば1件を最長300秒保持。完全一致時に1回渡して解放。取引明細と受理根は毎回照合。POSITIONは同じ接続の順次取得。 | 予約不可・競合・再起動時は通常読取に戻る。受理や入金の証拠にキャッシュ単体を使わない。 |

[履歴診断](../../rpc/core/src/error.rs)では既存の診断番号と再試行区分を維持し、8種類の原因をsourcesに明示する。gRPC、wRPCとWalletの支払照会に伝達。未確定時は支払原本と拘束を維持する。Studioを含む最終表示は未確認。

## 初回統合時の版

| リポジトリ | 統合したソース | 入力と範囲 |
|---|---|---|
| LLMarket | `e4c3da95b566e29f38574e989e44ee6a85d95bd6` | 共通基点 `56909e71ef`。クライアント保存点 `7713ee7759` と復元担当の作業保存点 `c6f2e653a9` を親とする統合コミット `6aecf8ce78` に、Pruning取込・通知等13ファイル（d4663fbe22）、さらに19時12分08秒までのIBD再試行・状態の一括保存等12ファイルを追補。基点から991ファイル。 |
| MISAKA-Studio | `b4da89485c05e4b44384d01dfe9eb36de5f98bf0` | 基点 `a79f6e5`、保存点 `f11b078` を継承し、clients50までの画面・実行系を含む。基点から47ファイル。 |

両リポジトリでローカルブランチ名は `codex/t13-integrated`。独立したGit履歴とCargo workspaceを維持する。統合後の確認はこの組合せで行う。元の作業ディレクトリのHEAD・index・作業ファイルを維持した。取得後に別担当が継続した変更は次の差分として扱う。試験DB、鍵、API応答、ビルド生成物を含めていない。

- 復元作業ツリーの変更742パスを共有側で全件照合。追補46の引継ぎ後に進んだ[追補47](t13-gc2-recovery-47.md)も共有側から取り込んだ。Gitの競合145パスはクライアント保存点と同じ内容が87、復元保存点と同じ内容が1、両方から更新されたものが57。競合を含む統合結果は共有ソースと同一のGit tree。共通箇所に旧版を重ねていない。
- clients50台帳のLLMarket 102件、Studio 47件を照合。19時09分53秒の保存点では148件がSHA-256一致、PLANS.mdは記録時点の8,719行のSHA-256が一致。19時12分08秒の取得版では147件が一致。残りはPLANS.mdとt13-rfc-implementation.mdで、復元追補47の更新分と統合記録を保全した。保存点以後の差分はLLMarket 315ファイル、Studio 45ファイルで、本体や復元の並行変更も含む。
- 統合時点の変更1,038ファイルの競合記号・差分空白を確認。Rust 754、Python 196、TypeScript・JavaScript 38、TOMLとCargo.lock計5の構文を確認した。型検査、ビルド、実行試験は別担当。回帰登録数を合格件数に含めない。

## 次に修正する箇所

優先順位は統合時の提案。通常経路の不足と実証待ちを分ける。

| 優先度 | 現物で確認した条件 | 修正・完了の目安 |
|---|---|---|
| P0　長い履歴のRPC（修正済み・未実行） | [受理ページ](../../rpc/service/src/converter/consensus/acceptance.rs)の旧版で read と finish が同じ開始点で経路を2回要求していた。[GC2の分割再開](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)は完了時に読取位置を消費する。ページが上限まで埋まり、1回の親読取上限を超える場合、再確認が保留となり、再要求で最初の照会が再び進捗を消費する恐れがある。静的指摘。 | V1で確認数0、受理IDなし、追加履歴がページ上限超過、V2で同じ長さの完全な群を試す。安定した世代・選択枝・取込epoch・保持境界では有限回で返却し、変化時には取り外し全件と接頭辞を再検査する。 |
| P0　再試行理由の伝達（RPC修正済み） | [Consensus](../../consensus/src/consensus/mod.rs)の is_chain_ancestor_of、受理ページの枝変更、[RPC診断](../../rpc/core/src/error.rs)で失われていた履歴の種類を保持するよう変更した。 | 保留、資源不足、取込世代変更、確定破損をCLI・Studio・Walletから区別する。欠損を支払済みや残高ゼロにしない。 |
| P0　複数Jobの独立進行（個別EXECの受付を修正） | [一括の容量判定](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)と[後続Job](../../misaka/apps/cli/src/paid_submission/follow_on.rs)の署名前照合を接続。 | B04・B05で複数ホストの競合と再起動を含める。共同EXECは生成担当の一括検査を維持。 |
| P0　クライアントの資産照合 | [クライアント担当の残件](t13-client-operations.md)と[Walletの保全範囲](t13-client-wallet.md)に個別の移転・復旧記録、旧P2予約、複数端末の排他が残る。 | 複数操作を元取引、口座、nonce、受理位置と実効量へ対応付ける。Falcon復旧・旧資産移行の受領、外部履行提供者とStudioの照合を接続する。読取設定を署名権に使わない。 |

## RFC別の現在地

| RFC | 統合した処理 | 残る条件 |
|---|---|---|
| 0001〜0005 | モデル認可、規範実行、Job入力、TicketとWorkの同一性、QF1の再実行 | 版を固定した全モデルの実行・再実行・異議、再編時の一回性。既存のREVIEW_HOLDを維持。 |
| 0006〜0008 | [委任・独立回と受付](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)、[SCHEDULE票の再開](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/votes.rs)、BFT採択とG14選出 | [後継V4の先行契約](../../consensus/core/src/config/params/certified_successor.rs)、6交代・第7世代準備、旧役務の残責任、BFT停止中の既認可モデルのFinalを同一会期で照合。 |
| 0009〜0013 | Court、資料・認証、予約、CCUと報酬原資の固定 | 未回答・期限・回収、旧契約と最小GC2ごとの認証条件、再起動後の残責任。提案段階のMWA1は採択分に含めない。 |
| 0014 | [EXECの同一秒再照会と再収録抑制](../../kaspad/src/palw_round_producer/realtime.rs)、[後続注文の再選択](../../mining/src/manager/exec_refill.rs) | [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)の64枠周期は制御枠を保護。EXEC単独では最大連続63秒。現行の直接取込み上限は最大8件。全秒の正規売買や供給拡張には別途設計・採択と実測が必要。 |
| 0015〜0017 | 受賞観測、成熟・支払・再投資、上場40回と連続板、MDC-24、契約別のSlash配分 | 全6有償モデルの自然受賞からUTXO決済、次Jobまでの無人運転。[市場の前提](../../consensus/core/src/palw_gc2/mainnet_market.rs)、選択履歴に基づく発行・会計、新40/60と旧49/51の境界を照合。 |
| 0018 | Pruned IBD、履歴の分割再開、復元目録、管理DB v11。[復元索引](t13-gc2-regressions.md)は新規196・既存81、合計277件の定義・属性・packageを確認。 | 更新前停止世代を保全。旧DBからの中断再開、Archivalとの一致、複数GC周期のDB・RAM・I/Oと増加分を測る。最新の署名・曝露原本は独立保全。 |
| 0019 | CLI、SDK、Wallet、WASM、外部RPC、Studioの照会と原本復旧 | 上表のRPCと資産照合。再編と再接続で旧応答を棄却し、全入口の同じ選択点で実効量を比較。 |
| 0020 | 網別設定、発効前後の判定、隔離試験の観測手順 | [Mainnet配布設定](../../consensus/core/src/config/params.rs)のGenesis担保は空、初期モデルのartifact rootはゼロ。[公開EXEC v2](../../consensus/core/src/palw_exec_v2.rs)も無効。認可済み初期値、移行履歴、信頼起点と発効の承認が必要。 |

[全46項目](../devnet/verification-46.md)は同一固定版・同一会期で判定する。[今回の市場手順](../devnet/t13-market-rewards.md#exec-nonce-refill)を含める。初回Final、自然受賞、報酬決済、再投資、無人後続Job、全体完成、公開再現を個別に記録する。公開設定変更、署名、送金、配備、pushは実施していない。
