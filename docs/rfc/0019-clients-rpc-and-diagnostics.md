# RFC-0019 — Studio・Miner・RPC・原因診断

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

**T13系のモデル追加。** [HF申請とBFT承認](0007-bft-model-admission.md#hf-bft-only)に従い、リポジトリ、固定版、提案、審議中、否決、期限切れ、採択済み、撤回を区別する。承認後のTIR登録・再署名・再送を案内しない。旧履歴の表示と区別する。

T13のwallet/SDK/CLIは[RFC-0001 §10・§11](0001-principles-and-governance.md)の通常登録・鍵交換・暗号投票・停止・復旧fee・後継支出を同じpolicyで扱う。照会は現在/予定suite、crypto/account/roster世代、発効DAA、親state、凍結理由、事前復旧資格の有無、正規費用の不足、未移行資産を区別する。未知方式・廃止CLIを古い認可へfallbackさせない。[RFC-0020 §11](0020-devnet-release-and-migration.md)で削除する旧対話・EC session等の生成導線をUI/RPC schema/SDKから除く。

<a id="developer-fee"></a>

## 開発者配分の表示と署名（2027-01-02 正式採択・未発効）

[提案](0007-bft-model-admission.md#developer-fee)の署名前に、HF原配布元・固定revision、対象モデル、申請者、配分の有無、開発者受取先と根拠を分けて表示する。受取先同意と申請者署名を混同しない。RPC、SDK、CLI、Wallet、Studioは同じ選択位置の市場契約から、[約定ごとの手数料総額・消却額・開発者分・純額](0016-position-market-and-rewards.md#developer-fee)を返す。利用者注文の約定高と報酬の内部購入額を分け、内部購入を開発者配分の対象高に含めない。見積りと確定額、未払と支払済み、配分なしと情報未取得を区別する。枝変更時に旧見積りと失効した受取表示を破棄する。

## 1. clientとNodeの分担

Studio/Minerは認証済み実行profileで推論・claim署名・資料供給を行う。Gateway/RPCは見積もり・提出・状態照会を提供するが、合意上の受理・認証・決済の代わりにならない。

remote clientがNodeを持たない構成でも、帰属、署名対象、受取先、原資、期限、送信先networkを固定し、秘密鍵をNodeの保管へ渡す前提にしない。Nodeの応答は選択親・状態rootと結び付けて照合する。

## 2. 一件のclaimの診断

次の段階を独立に返す：model採用、技術互換、資金/役務予約、実行、claim受付、Panel、資料/Court、Final、公開Court条件、Ticket、権利、受賞block、報酬出力、決済frontier。

各段階は状態、理由code、対象claim、選択親、state root、受付位置、元期限、次条件、再試行可否、根拠recordを持つ。`found=false`、診断API非対応、未登録、未同期、ローカル故障を同じ空応答にしない。

## 3. 型付き原因

外部境界では共通のerror envelopeを使い、内部の下位原因をsource chainとして保持する。message文字列は表示用であり、`contains("halted")`等で制御を分岐しない。

| 区分例 | 意味 | 原則の再試行 |
| --- | --- | --- |
| NotFinalized / DependencyPending | 正規の前提未成立 | 対象状態が変化したとき |
| OutsideWindow / Expired | 元期間外 | 同じ要求の反復不可 |
| Halted / PolicyStopped | 意図された安全停止 | 正規解除・明示復旧後 |
| Corrupt / ChecksumMismatch | 保存内容の破損 | 整合した復元後 |
| Conflict / AlreadyConsumed | scope競合・一回性違反 | 原因に応じ再計画。無条件再送不可 |
| NativeUnavailable / SupplierUnavailable | 必要な状態・資料にアクセス不能 | 取得可能性が変化したとき |
| LocalResourceExhausted | RAM/disk/IO予約拒否 | 資源回復後 |
| ArtifactRootMismatch / FundingMismatch / CurveMismatch | 特定の決済条件違反 | 元入力・設定の修正後 |

`UnknownClaimContext`や`ReleaseContext`一つで異なる失敗を潰さない。`filter_map(... .ok()?)`で拒否理由を捨てる場合は、成功集合とは別に有界な拒否診断を保持する。

## 4. TB1・Court・市場の診断

TB1はround/purpose/roster/freeze/公開gate/必要share/停止又は破損を区別する。Courtは未裁定、資料不足、期限、包含機会、convictionを区別する。MOE3はquote anchor、reserve root、curve、署名済み原資、既消費slot、dust、期限を分ける。

機密share、秘密鍵、認証tokenをerrorや診断RPCへ出さない。公開root、理由、record参照、非秘密parameterで再現可能にする。

## 5. 冪等な提出と復旧

各担当は通知と有界な再照合で、元assignment・round・freeze・slotに結び付く未完了義務を発見する。元holderが公開し、publisherがbatchとcertificateの用途受理を追い、Minerが規定実行とOriginal提出を行う。選出Panel、Final提出者、受賞builder、資料供給者はそれぞれRFC-0008・0009・0015・0010の責務を引き継ぐ。運転は初期認可の用途・支払元・上限内に限る。

診断は元契約、認証headerとstate_at、候補時計、元期限、原因、次動作、再試行条件を返す。公開下限、share不足、未包含、包含済み未可視、枝・freeze不一致、資金不足、marker競合、供給不足、締切超過を観測根拠に応じて区別する。証拠が不足する状態から未生成を推定しない。期限超過は同じslotの推論を止める。

署名済み資金tx・claim carrier・受賞候補のbytesを保存し、再起動後は同じ内容を再提出できるようにする。txidだけを保存して再送不能にしない。

RPC受理、mempool、block包含、選択鎖、決済を別に観測する。署名済み予約DAAを時計の高速化で飛び越さず、親変更で失効したcandidateは元文脈へ照合して作り直す。

<a id="signed-action-recovery"></a>
### 5.1 署名済み取引の共通管理と復旧（2026-12-20 構造採択・公開未発効）

**DESIGN_ACCEPTED_NOT_ACTIVATED**。Node・Miner・Panel・CLIは同じ永続記録と判定手順を使う。対象はTB1役務、MAD2登録・提案・開示・投票、資本配賦、Job・Claim・G14・Final・受賞・決済の各操作。各用途の権限、署名対象、受付条件、原期限、再送可否を先に適用する。共通処理はBFT投票や追加支払いを認可しない。

**記録単位。** network、genesis、契約版、主体、元の案件または割当、世代、用途、席・slot、操作順で論理操作を識別する。選択先端や配信回数を変えて別操作にできないようにする。署名主体と支払入力を排他管理し、次の順に耐久化する。

1. 署名前に、元契約と署名対象のdigest、審査時の選択親・状態root、期限、権限、順序付き入力と出力、手数料上限、グループ構成を保存する。同一操作の異なる本文と入力の重複予約を拒否する。
2. 署名後に、署名込みの全バイト、取引ID、署名込みhash、必要な定足数と検証結果を保存する。署名意図だけが残り署名の有無が不明なら `SigningStateUncertain` とし、保管先で原本を照合するまで署名しない。
3. 外部送信やHeartbeatへの引渡しの前に、送信先、搬送用の親、原本との対応、試行番号、残予算を保存する。送信応答、mempool、本文収録、選択枝の受理位置、用途の成立、成熟・決済は別々に記録する。クラッシュ後に予算を戻さない。

| 復元時の根拠 | 許される動作 |
|---|---|
| 署名済み・未送信を送信側と保管先で確認 | 原本と現行の受付条件を再検査して初回送信。送信記録の欠落だけでは未送信としない |
| 送信意図あり・応答不明 | 送信先の記録、保管先の子ポインタ、mempool、側枝・合流を含む本文、選択枝の受理履歴と入力消費を照合。不明の間は再署名・再支出を禁止 |
| 本文に存在・用途受理未確認 | 同じ署名込みhashと受理ブロックを追跡。グループの一部だけを補充送信しない |
| 選択枝で受理済み | 同一操作の送信を終了し、元契約の後続処理へ。reorg時は受理以降の観測を再構築し、署名・曝露・支出試行の記録は残す |
| 原期限超過・入力競合・異なる署名・履歴不足 | 原因を区別して停止。未決の証拠と予約を保持し、期限超過だけで支払入力を解放しない |

**先端交代。** 元の署名が親・世代・状態点を拘束する場合は、その束縛を変更しない。用途の規則が許す未署名の搬送情報だけを更新できる。元の審査点から現在までの選択履歴、署名込み原本の不変性、未受理、入力の未使用、認可・定足数、原期限、資産・容量条件を再検査する。旧搬送経路を排他下で停止して未送信を確認し、旧記録を保全してから新経路を有効にする。別の候補へ署名を転用しない。

**再送。** 送信済みの可能性があれば初回送信の経路を使わない。用途ごとに再送が許され、上記照合で競合がなく、回数・総費用・bytes・待機間隔・原期限の範囲内の場合だけ同一署名列を再送できる。一回限定の操作は照合のみとする。RPCは論理操作、元の審査点、観測先端、段階、型付き停止理由、残予算、次に必要な証拠を返し、秘密鍵・未公開shareを返さない。

<a id="job-recheck"></a>
### 5.2 役務復旧とJobの自動再判定（P0・Mainnet初回必須・未発効）

Node、Holder、Miner、CLIは、診断完了、署名意図確保、送信結果不明、選択枝で予約済み、実行可能、終端を区別する。選択親・状態root、取込世代、契約版、案件、担当段階、原期限、最初に不足した資源、必要量・利用可能量、再判定条件、受理根拠を返す。未観測をゼロや合格に変換しない。

同期復帰、役務世代の確定、必要取引の受理、資源解放、選択枝変更で対象案件だけを再判定する。同じ状態の通知をまとめ、通信再試行は有限の予算内で行う。署名後は§5.1から復元し、再試行で署名意図・資金予約を作り直さない。履歴欠落、相反、失効は理由を保持し、[事前認証済みの復旧](0006-tb1-randomness-and-release.md#expired-handover)の適格性を元資料から判定する。RPCによる許可の自己申告、管理者の指示、モデルBFTの稼働を復旧根拠にしない。

<a id="tb1-succession"></a>
### 5.3 TB1の自動就任と復旧の診断（設計採択・未発効）

[新版の交代](0006-tb1-randomness-and-release.md#conditional-handover)では、通常Holderが本人の有限委任内で抽選前の準備、選出・繰上げ後の登録、前任認証、復旧時の本人同意をそれぞれ処理する。Nodeは同じ選択親で独立に検証する。選択枝の更新、受理、期限到達、資源解放、同期復帰を契機に未完了分を再判定する。通知を失った場合は履歴差分から有界に回収する。送信結果不明では§5.1の原本照合を先に行う。開発者の日時指定、席の手動選択、CLIの反復起動を要求しない。

通常の読取専用照会で規則版、親とroot、移行対象、通常・復旧の別、順位の根拠、対象席、登録数と不足、欠員の判定位置、次の予備、前任認証数、現在の窓と元期限、予約と消費、次の動作と再判定条件を返す。登録待ち、受理不明、予備枯渇、通常権限失効、独立復旧可能、復旧根拠欠落、競合停止を機械的に区別する。秘密資料や署名鍵は返さない。照会結果に交代・送金の効力を与えない。

## 6. 3peerの照合

同じ選択tipと状態snapshotで、各peerから独立にregistry、claim、Panel、Court、資料義務、権利、UTXOを読む。tipがずれた応答を単純比較して不一致と断定しない。

初回submitBlock、他peerへのP2P伝播、重複再提出を別記録にする。RPC成功だけを受賞成功と表示しない。実報酬が選択枝から外れた場合はcheckpointを再監査する。

## 7. 受入条件

型のvariantとscopeに対してテストする。未知errorを無期限retryにせず、retry budget・次条件・deadlineを持つ。同一条件の反復、ログ割込み、起動競合、欠落stderr、未対応RPC、破損履歴を検証する。

## 9. 型・値・診断の公開契約

CLI、RPC、SDK、Studioはnativeと同じhash幅、address checksum、asset単位、model/profile、署名domainを使用する。base-unit整数をfloatへ変換して予算・残高・Ticketを比較しない。JavaScriptで安全整数を超える値は整数文字列又は規定のbig integer codecで搬送する。

親状態に依存する見積もりは`selected_parent`、policy identity、予約分解、必要額と利用可能額、元署名slotを束縛する。stale見積もりを別の親で受理済みと表示しない。受付・mempool滞留・選択履歴包含・Final・公開Court条件・当選・消費・決済を別段階にする。

原因を保持するerrorは下位原因、再試行分類、claim/case、parent/rootを持つ。transportで文字列へ変換しても機械判定用codeを失わない。`Halted`と`Corrupt`、`NotFinalized`と`OutsideWindow`、`Conflict`と`NativeUnavailable`を同じ文字列照合へ縮約しない。未対応RPCを正常な空結果又は不存在としてcacheしない。

web資産操作は実network、asset、受取人、額、fee、署名対象を確認できる形で表示する。EVM/Nativeそれぞれの同一asset対応、Positionの直接移転と通常AMM売買、claim役務feeとcoinbaseを混同しない。

## 10. 後発監視者の再開と診断

監視サービスは選択履歴のclaimと承認を列挙し、model、tokenizer、実行profile、入力とtraceのrootを照合して独立再実行する。保存する位置には選択blockを含め、再起動時に未処理分へ追いつき、reorgでは外れた枝の判断・送信状態を照合して元期限から再開する。署名、notice包含、証拠、個別裁定、回収、支払いまで追跡する。

診断は初回期限超過、元証拠との不一致、資料取得不能、Court容量不足、責任拘束中、既回収、裁定待ち、回収待ち、決済待ちを型付きの原因・対象・選択枝・期限とともに返す。再試行を表示文言の部分一致で決定しない。

## 11. 共通ランタイムとモデル別ルール更新の診断

Studio/Miner/Panelは署名前にnativeの契約選択を照会し、model登録参照、rule hash/世代、実行descriptor、EXEC選択根拠、元期限、資源・予算を照合する。現在の最新ruleと、対象claimに適用されるruleを別欄で返す。モデル更新を検出しても、既freeze試行の契約を自動差替えしない。

公式releaseの対応契約とローカルbackend能力を表示する。独自実装では同値性・更新追従・署名済み義務について運用者が責任を負うことを設定・提出前の説明で示す。この確認はローカル操作上の説明であり、同意フラグやruntime名をTicketの自由field又は合意上の免責・slash条件にしない。無人運転では同じ固定設定を用い、各claimで人の確認待ちを要求しない。

| 理由codeの論理分類 | 意味と次の操作 |
| --- | --- |
| ExecutionContractUnsupported | ローカル実装が対象契約を解釈不能。署名・承認をせず対応実装へ更新 |
| ContractBindingMismatch | 元EXEC又はclaimと契約が異なる。元contextを再取得し、自動置換しない |
| RuleUpdatePending / RuleNotEffective | 決議待ち又は発効前。正規の状態変化を待つ。旧新ruleを選び直さない |
| StaleRule / LegacyAdmissionClosed | 旧ruleの新規受付不可。旧seedで再送せず新しい正規試行を計画 |
| ActivationWindowMissed / RuleUpdateConflict | 更新決議の条件不成立。新提案又は正規解決を要する |
| ModelStopped / ModelRetired | 正規停止又は廃止。実装更新だけで再開しない |
| CanonicalRelationMismatch | 対象演算・位置・元commitmentの不一致。局所反証の適格性を確認 |
| RuntimeConformanceUnknown / LocalRuntimeFailure | ローカルの適合未確認・故障。計算不正の裁定と区別 |

field名とcodeの具体的なwire割当は対象protocolで固定する。診断には選択親・state root、元と現在のrule、proposal/decision参照、対象claim・役割・位置、下位原因、期限、再試行条件を残す。`runtime_build_id`は自己申告の非規範情報と明示する。相違の検出、申立、裁定、実slash回収を別状態とし、速度差や実装名だけで「不正」と表示しない。

### EXEC close時のPANEL支払方向の引渡し

通常Minerの `mine-paid-assignment --panel-signers PATH` は、初期設定した各候補の署名コマンドに、その候補のactor、bond、genesis、assignment、PREPARED、選択親、候補DAAとEXEC closureをJSONで標準入力に渡す。PATHのJSON配列は候補ごとに `program`、`args`、`actor`、`bond`、`funding`（Minerのcarrier手数料認可ファイル）を持つ。コマンドは標準出力に署名済みTB1PAY01の生バイトを返す。署名者側の通常CLIは `sign-paid-panel-direction --authority PATH`。このローカル認可のJSON項目は `genesis`、`assignment`、`actor_seed`、`bond_seed`、`bond` で、両鍵は支払先側が保持する。

署名者は自ノードの選択親、元assignmentのPREPARED・EXEC、現在の候補資格と登録bondを確認し、台帳の支払先だけに同意する。Minerは両署名、元freeze、actor・bond・支払先、carrier入力の重複と予約を検査する。Ticket選出制で原資上限が正のPANEL配分を許す場合、自動採掘ではexecutor・producerを除いた全当選候補について有効な支払方向を要する。これは登録CLIの事前検査であり、抽選・G14承認・合意受付は元の契約に従う。

### 選出席とFinal提出者の監視開始

各担当は自分の `follow-paid-claim --assignment ID --request FILE --output-packet FILE --watch-until-daa DAA` を起動できる。初期認可は既存の `replay` または `final` 要求でslot・資料・手数料入力を指定し、close_block・original_blockは省略する。選択状態のPREPARED、EXEC close、slotのOriginal、対応するPANEL証明書と抽選を順に照合する。監視上限はローカル設定で、受付時の合意期限は元の台帳行から読む。

選出席のreplay認可に `history_filing_directory` を指定すると、同じローカルディレクトリを初期設定した通常holderのpublic request workerに不一致を引き渡せる。入力ツリーの差は登録jobからEXEC入力反証を構成し、選択状態で通常のCourt検査を通過した本文をClaim・Original包含block別に保存する。Answer・Readout・Traceの差では、holderが末尾AnswerとTraceの認証資料を確認し、不足座標を通常受付へ請求する。両方が揃えば終端または記録形状の関係を検査する。内部演算へ局所化するholderは既存の `history_model` と費用入力も設定する。holderが自分の選択枝・原期限・支払認可を再確認し、選出席は裁定を監視する。再起動時は同じdutyの不一致決定と元包含blockの引渡しファイルを照合する。

選出1席は既存の完全再実行を行い、一致時に署名済みgroupを保存して送信する。不一致時には比較記録を保持する。Final提出者は自分の費用認可で同じslotの承認とFinal受付条件を監視する。通常のFinal検査が成立してから署名済みgroupを送る。再起動時には保存したgroupを元のClaimと照合する。完了記録には選択親のG14受付blockまたはFinal receiptのmarker・DAAと、その状態をcommitするtip・rootを含める。

### Finalから受賞原資への引渡し

受賞builderは同じ `follow-paid-claim` に `operation.stage=award` の認可を与える。assignment・slot、jobの入力、3件の搬送手数料を指定し、close_block、original_block、source_blockは省略する。builderは元attemptのFinal receiptと選択状態の資金条件を照合する。選択tipが元Claim専用の正の補助金を持つ場合に、既存の受賞groupを保存して通常poolへ提出する。

通常producerに原資の生成も依頼する場合、受賞認可のoperationに `source_authority` を指定する。`directory` はproducerの `MISAKA_MOE3_SOURCE_REQUEST` と共有する既存ディレクトリ、`max_requests` はそのgenesis・予約で依頼できる親位置の上限。builderは同期済みtemplateで補助金の行先を確認した後、依頼枠を永続化し、その親のファイルを一度だけ作る。同じ親では先に公開された依頼をproducerが読む。依頼枠は受賞前に消費されるため、他のブロックが先に選択されると未受賞のまま上限に達する場合がある。再起動時も依頼記録を保持する。すでに原資がある場合はこのディレクトリを必要としない。

選択親に受賞receiptが現れた時点で、builderは元の予約・producer・workとattemptの消費、勝者Ticketの消費先、補助金の会計を照合し、source blockとaward blockを別々に返す。市場の後続決済とCourtの責任期間は元契約に従って進む。

### 自律Minerの中断・再開

有償登録とMinerを同時に起動する通常CLIは、送信するEXEC closeから対象slotのcontextを読み、初期認可のownerと選択状態のproducer bond・beneficiaryを照合する。登録、PANEL方向、将来のOriginal（供給同意を含む）と応答の各入力の重複・既存bond・Court予約を登録送信前に検査する。Originalについては初期認可の各入力額、通常の手数料計算と同じ支払後の釣銭から個別とgroupのMassを計算する。この時点の計算は認可ファイル記載の入力額を使う。将来のUTXO可用性と実包含は各段階で改めて確認する。

Miner・G14・Final・受賞の通常CLIは `--assignment successor-of:<先行cohortのauthority ID>` で、先行cohortの直後の認証済み割当を待機できる。初期設定には先行cohortのauthority IDを指定する。選択状態のTB1後継行と割当側のauthorityを照合し、各workerがgenesis・先行authority・後継割当・後継authorityを出力の隣に一度だけ保存する。枝変更で行が消えれば待機し、別の割当やauthorityが現れれば認可不一致で停止する。通常のPANEL支払署名者も自身の選択状態で同じ指定を照合し、ローカル認可ファイルの隣に拘束を保存する。seriesとPANEL署名者のJSONでは `"assignment":{"successor_of":"<先行authority ID>"}` と書く。固定割当は従来の文字列のまま指定する。

同じMinerが複数の割当を事前認可する入口は `mine-paid-series --manifest PATH --outbox DIR`。manifestは `genesis` と順序付きの `assignments` 配列を持つ。各要素の `assignment` は一意とし、`request`、`mine_request`、任意の `panel_signers` の各パスはmanifestの場所から解決する。既存の出力ディレクトリ内で割当ごとに署名と当落を保存する。先行登録の自然落選またはOriginalの選択包含を確認したら、先行ClaimのFinalやCourt終了を待たず次の登録を監視する。再起動時は先頭から同じ選択枝上の結果を確認する。履歴・認可・日程の検査に失敗した場合はその割当で停止する。

`mine-paid-assignment` は登録の署名前に読んだ初期認可（登録・Miner・任意のPANEL署名者設定）、genesis、assignment、相対パスの基準を識別し、最初の署名済みpacketを登録出力の親ディレクトリに保存する。登録出力は同じファイルへのhard linkとして公開する。署名済み記録の保存から公開・送信までの間に停止した場合、同じ設定・作業場所・出力先で再開できる。登録親が現在のtipなら元packetを再検査して送信し、すでに進んでいれば元の登録groupと証明書を選択枝で確認する。

同一のEXEC closeを共有する場合、通常の `mine-paid-series` の対象ジョブに `shared_exec: true` を指定する。Minerはローカルでowner署名・資金同意を生成し、署名済み単独登録carrierと署名済みprogram取引を、通常は接続中のNodeのwRPC `submitPaidExecDraft` に送る。状態を読むNodeと共有closeを作るproducerが別の場合、利用者は同じジョブの `producer_rpc` にproducerのwRPC接続先を指定できる。隔離有償Devnetでは、この接続先にも通常の `--rpc` と同じ数値loopbackアドレスと有効なポートを要求する。Minerは送信前にproducerの同期、genesis、parameter ID、schedule IDと、指定済みの信頼checkpointを照合する。状態観測・Original提出・報酬確認は引き続き利用者が設定したNodeを使う。秘密鍵・mnemonic・ローカル認可はMiner側に保持する。Nodeはgenesis、選択親、認証済みPREPARED、署名と資金、候補日程を検査して、親別の有限な候補集合に登録する。応答の登録keyとslotは保管を示す。実行を開始できるのは、同一の署名済み行を選択済みcloseとEXEC証明書で確認した後である。

既存producerは選択親が一致する候補集合をslot順に組み、共通入力集合rootでPANEL支払方向を取得する。descriptorが同じprogramは同じ内容の1件を共有する。producerの手数料入力、重複、予約、全Mass軸、通常ブロックの候補検査は共通の入口を使う。Minerは外側のcarrier hashと別に元の登録key・slotで試行を永続化し、後続の証明書が置き換わった場合に再抽選へ進まない。登録済み行が失効・再編された時も、元の署名済み条件を受付・復旧に使う。

最初の実推論の直前に元の登録取引、slot、選択EXEC close、証明書を永続化する。再起動時も同じ試行を再開し、reorgで別のclose・証明書になった登録で再抽選しない。登録packetと同じディレクトリのローカル記録を保持する。Original・G14・Final・受賞groupの再送では元の署名バイトと期限を使い、現時点の選択状態に対する受付検査を行う。

連続Minerは選択先端と元の期限から当該割当の登録またはOriginal受付の失効を確定できた場合、元の署名・試行記録を保存し、次の初期認可済み割当へ進める。枝変更、履歴本文の取得失敗、既存署名と選択状態の不一致は、それだけでは失効の根拠にならない。workerの失効通知によってTicket・担保・予約の台帳状態を変更しない。

G14の候補担当は、現枝で別席が選出されていても、承認未包含で元の受付期間が開いている間は選択状態を監視する。枝変更後に自席のdutyが現れれば、同じ初期認可・永続署名記録で通常の完全再実行を行う。当該ClaimがFinal前にRefutedまたはUnverifiedで終端したとき、未署名のFinal提出者・受賞builderもそのClaimの終了理由を報告できる。

同一の親への同時依頼では、builder間で許可枠の永続化と親別依頼の公開を直列化する。原資依頼の許可枠を使い切ったbuilderは、その旨と選択先端を報告し、元の期限内で利用可能な原資を監視する。元のTicketの再発行や許可枠の補充は行わない。

監視RPCの切断とクライアント側の応答タイムアウトは、読取引数を固定して有界に再試行する。carriageは同じblockとoffsetから再開し、全ページのcommitmentを検査する。署名済みcarrier送信への応答が失われた場合、workerはmempoolで同一IDの全署名込みhashを照合する。確認できない場合に限り、元の署名組・genesis・選択親・受付条件を再検査して再送する。照合済みの拒否や異なる署名を通信障害として扱わない。受理の最終判断は選択台帳に従う。

通常のTB1 holderとpublisherは、元の割当が選んだ公開条件を再起動後も適用する。短窓の割当は選択枝のfreeze証明書を待ち、それ以外の既知の割当ではnative finalityを確認する。公開済みbatchから参照を作る際はbatchの選択親で当時の公開条件を確認する。過去の採掘割当は元の席・有償義務・期限で処理する。

Native公開時、EXEC・PANELのpublisherはbatchを組む親でcloseがpruning境界に含まれ、その親のPALW settlementのfinalized履歴に属することを確認する。参照の復元時も、収録済みbatchの選択親について同じ確認を行う。ROLEは元のrecovery finalityを用いる。

登録後にPREPAREDが選択枝から外れた場合、Minerは署名済み登録のEXEC公開期限まで同じ割当の復帰を監視する。選択親のDAAが元の排他的期限に達し、当該登録の証明書も保存済み試行もない場合、連続Minerは次の認可済み割当に進める。EXEC closeを発見済みの後段担当は、未署名で同じ期限まで証明書がない場合にclose・期限・判定した選択状態を報告する。既存の試行・署名・落選記録が選択枝と照合できない場合は、その事実を報告して記録を保持する。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

CLI・Studio・wallet・indexerは暫定受賞、Gate C待ち・認証不成立、認証済み未成熟、成熟済み、FaultReceiptによる停止、確定不能を区別する。経済成熟・EVM safe/finalized・外部払出しは[RFC-0015](0015-dag-blocks-and-settlement.md#gc2新規契約)の共通述語を参照する。latestを確定表示の代わりにしない。Panel参加設定・休止・退出は両役務共通。UIの担当別状況は予約・責任lot・元期限を表示する。 [RFC-0011](0011-gate-c-and-consensus-credit.md#gc2新規契約)。

### GC2容量と保持の診断

診断は同一profile・選択点・Claim・期間に対して、G14/Gate C役務枠、Nodeの署名・局所裁定枠、TB1各段階とCourtの搬送Mass、論理予約と実保持量、保全理由と解放境界を表示する。予約需要・実消費・実測未取得は区別し、総量からGate C単独分や全Nodeの再計算量を推定しない。

### 隔離GC2の条件付き予約と選択枝の照会

`palw gc2-plan quote --calendar-version 6` は `gc2-selected-calendar-v6` から元親、profile、署名対象のcommitmentと七段階・Original・G14の上限を取得する。応答の `placements` は空配列である。固定位置を使う契約は同じ入口の `--calendar-version 4` で照会する。新契約の `adopted` は実際の選択枝で認証した後継世代を示す。`signableAtCandidate` は元親と現在の親が一致し、取得した候補blue・DAAで署名を進められることを表す。入力不正、履歴の一時的な取得不能、選択親の容量不足、profileの不成立を原因別に返す。署名直前と受付時は同じ元契約を再度確認する。

`gc2-selected-funding-v6` はDEAL2の署名前に、支払い済みの元PLAN・元世代・予約を資金拘束予定の親で開く。Bond所有者とディーラーの署名は各4件で、実際のUTXOと未拘束額は通常の資金拘束時に検査する。`palw gc2-plan status --tip … --reservation … --candidate-blue … --candidate-daa …` の `gc2-conditional-status-v6` は、各段階の上限・期限、実受理数、各段階を閉じたブロック、資金・有効化状態、指定候補での容量を返す。応答に示す選択親・候補時計を検査する。各段階の搬送元と手数料の受理ブロックを別に記録する。`claimUse` は同じslotのClaim IDと、実際にOriginal・G14を受理した選択ブロックを返す。未有効化の精算後に共通の小型receiptだけが残った場合は、元証跡が保持している期限・実精算DAA・予算を返し、契約版は空とする。条件付きslotの終端記録を保存している場合は版6と、記録済みのClaim・両受理ブロックも返す。

## 無人循環の認可・通常worker・再開

AutonomousOperationPolicyはnetwork/genesis/profile、主体、model/job class、用途、期間、支払元/受取先、累積/1仕事の費用・bytes・再送上限、保存inventory、限定drain権限を事前署名する。任意資金探索、未成熟原資・Bond流用、公開Fence、BFT投票、認可延長を含めない。

既存daemon/holder/producer/Panel/Courtは同じselected parent/import epochのreceiptから自分の未完了義務を導出する。旧義務・期限・資金確定・GCを先に処理し、current+2だけを補充する。NoEligibleJob、FundingAuthorityExhausted、RoleNotReadyを区別し、観測端末を成功トリガーにしない。

資金付きactionはnetwork/profile、元assignment/round/duty、packet hash、owner、順序付き元UTXO、fee capを固定し、署名前Intent、送信前Signed bytesを耐久化する。鍵/役務directoryを排他leaseで守り、再開後は同じ署名bytesを再送する。Intent後にSignedを失った場合はSigningStateUncertainで停止する。

再送前に選択枝、用途受理、元期限、支出可能性を再照合し、回数・bytes・総fee・backoff・deadlineで有限化する。送信前に回数を永続化し、restartで予算をリセットしない。RPC成功、mempool、本文包含、用途受理、選択枝、成熟を別状態にする。曝露・相反署名journalは巻き戻さない。

## 最小検証GC2との接続

通常Node・CLI・Studioは、採掘周期、G14／Gate Cの割当・交代、暫定承認、公開窓の起点・期限、未決Court、決済保留理由、支出可能資金を区別して表示する。RPCで表示した情報は受理・支払いの代用とせず、選択枝のreceiptと対応付ける。無人運転の受入は[RFC-0020](0020-devnet-release-and-migration.md#最小検証gc2の実装公開判定)に従う。


<a id="provisional-market-status"></a>

## LLMarket暫定約定・決済表示（2026-12-12 採択・未発効）

[RFC-0015](0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement)・[RFC-0016](0016-position-market-and-rewards.md#provisional-market-replay)に従い、同一publicationのlatest/safe/settled blockとroot、暫定市場残高・既決済残高・実送金/出金可能額（latestでの先行消費・hold控除後）を区別する。表示上の残高を加算して二重計上しない。価格・約定・売却益・手数料・POSITION保有の暫定/決済区分と元の状態座標を明示する。

[上場後10時間の15分オークション版](0016-position-market-and-rewards.md#batch-auction)は受付、選択枝での予約、取消申請、取消成立、締切、未約定・部分約定・全部約定、残額解放、暫定清算、決済済みを区別する。モデル、回番号、合意時計の締切、最終観測点、ロット単位、予約量、注文残量、手数料内訳、手取り、再編による変更を表示する。締切前の推定価格・数量は見積りと明記する。壁時計の残り時間は参考値であり、取消送信を取消成立として扱わない。締切は出金可能時刻を意味しない。市場別に開設点、全40回中の現在回、連続市場への切替点を表示する。連続市場では最良気配、価格別数量、本人の残注文・期限・予約、取消結果、約定別価格と決済状態を表示し、旧段階の注文を自動再送しない。

注文状態は受付、暫定包含/約定、決済保留、決済済み、reorg取消/条件不成立、外部出金要求拘束、外部履行済み、保全停止を区別する。履行済み表示は外部受領証との照合を要する。reorg通知は旧/new anchor、無効receipt、再受付結果を有界cursorで提供し、暫定約定の取消・価格変更の可能性を示す。全取引依存グラフの生成をRPCに要求しない。

PALW、EXEC_TX、EXEC_SLICE、Heartbeat、BASE、controlの分類別block数、全体BPS、TX permit発行/予約/消費/失効、空slot、復旧理由・時間・heartbeat割合、未決suffixサイズ・残容量、確認Work/depth、出金保留理由を同じ版・枝で観測する。Heartbeatだけ進む場合を決済回復と表示しない。未確定入金で不可逆サービスを提供せず、履行前にsettled gateを検査する。RPC field/codecの版・適用範囲は発効前に固定する。

## DAGの搬送元と実効受理の観測（2026-12-13）

[RFC-0015](0015-dag-blocks-and-settlement.md)の実効受理順に対し、受理したblock、取引を掲載したblock、元の取引位置を区別する。既存の `getVirtualChainFromBlock` の受理ID列と `getVirtualChainFromBlockV2` の取引列を受理先ごとに同順で対応させる。後者の `verboseData.blockHash` と `hash` を掲載元の本文に照合する。SecurityParentのcoinbaseは先頭に一度だけ含め、側枝のcoinbaseを含めない。空のgroupを消さず、枝ごとの件数を保持する。

同一IDが複数枝にあるときは、受理された元のgroupと取引内容を特定できたものだけをその枝に帰属させる。履歴の切替、欠落、順序や内容の相違、上限を超える観測は未実証とする。取引の受理、元の役務の成立、再掲載、認証仕事、受賞、EXEC_TX予算はそれぞれ対応する記録で判定する。観測用の照合結果は合意入力にしない。

同一profile・sequenceのJob上限は複数のleaseが共有する。読取り専用の `minimal-resident-cycle-v1` は、全体を観測可能な場合に `profileOffers` で全offerのIDと元leaseを台帳索引順に返す。照会leaseに属する部分列は `offers` と完全一致しなければならない。空配列は観測済みの0件、旧応答の項目欠落または観測上限によるnullは全体件数不明を示す。未使用数は当該時点の件数上限との差に限り、予約可能数、当選数、物理容量の保証に使わない。

全体観測では、照会元と `profileOffers` に掲載された各leaseを同一ノード・同一選択先端で読み、profile、sequence、上限、全体索引、台帳rootを照合する。全体索引が取得できない場合や照合に失敗した場合、部分集計を全体として返さない。Claim、予約、仕事、承認、Final、認証、発行、EXEC_TX予算の一意性をlease横断で照合し、認証仕事量は支持したExecutionAnchor別に示す。件数から後続深度やfork choiceの全体得点を導出しない。

<a id="exclusive-fee-inputs"></a>
### 2026-12-27　当選鍵の手数料入力を通常支払から除外する

[当選鍵の専用入力](0006-tb1-randomness-and-release.md#key-input-exclusion)について、通常ノードは自身のプロセス内で同じGenesisに属する予約を照合する。予約が開始・終了しても選択親やDAAが変わるとは限らない。

- `getPalwProducerFacts` は担保と通常の役務予約を支払後の出力へ投影してから、専用入力を加えた集合を `lockedBondOutpoints` に返す。専用入力だけを同じ観測から `exclusiveFeeOutpoints` にも返す。各要素は取引IDと出力番号。各集合は重複を除き整列する。後者に前者にない要素があれば照会失敗とする。予約の読取りに失敗した場合も空集合で代用しない。
- wRPCバイナリ応答v10はv9の既存フィールドの後に文字列配列を追加する。JSONでは同名フィールド、gRPCでは応答のフィールド34を使う。旧応答に追加項目がない場合は空配列として読める。旧ノードでの予約保護の有無はこの値から判断できない。
- ウォレットは送信先のクラス指定なしの応答を選択親・DAAと照合し、通常支払では全予約を除外する。署名・再送にはその時点の情報を取り直す。従来のPanel用原資の例外でも専用入力を使用しない。WASMのオンライン署名には `signChecked`、`signInputChecked`、`createInputSignatureChecked` を使う。同期オフライン署名は最新の予約を取得できない。
- 通常ノードは外部RPCの通常送信・差替送信で、全入力について専用予約との競合を一括検査し、受付処理が戻るまで新たな専用予約との競合を防ぐ。取引データの種別だけでは例外を認めない。正規のKEYは権限・署名記録・選択台帳を検査する役務経路を使う。別ノードの送信、P2P、中継先の合意判定にはこのローカル情報を使わない。

[判断](../adr/0019-clients-and-cause-preserving-diagnostics.md#exclusive-fee-inputs)・[実装と検証範囲](../maintenance/t13-rfc-implementation.md#roleintent14)

<a id="payment-recheck"></a>
### 2026-12-27　送信先ごとの予約確認と未送信の判定

[専用入力の除外](#exclusive-fee-inputs)を複数ページの選択、複数取引、既存の署名済み取引の中継にも適用する。接続先のネットワークと選択親・DAAを照合し、同じ値でも予約を再取得する。通常のオンライン支払では利用できない観測、空でないクラス指定、選択状態の不一致、部分集合の不整合を支払許可に使わない。従来のGenesis照合、成熟、資金上限、原期限と担保適格性は個別に維持する。

1. ページ取得をまたいで選択状態が変わった場合は選択をやり直す。確認済み出力、未確認の釣銭、明示入力を含め、署名と送信の前に支払入力を照合する。参照する担保を支払入力に流用しない。Panel用原資の従来の例外を照会する間に入力の分類が変わった場合も再選択する。
2. 口座は処理中の接続世代を固定する。旧契約のPSKB一括送信は、全行の原資、重複、金額、署名の最終処理と取引の組立てを最初の送信前に済ませ、送信時は各取引の予約を再検査する。Commitの前に集約がある場合も、Revealの支払元は実際のCommitの宛先と額に一致する一意の出力を使う。後続の通信失敗で先に受理された支払を取り消せるとは扱わない。
3. 送信先で事前検査に失敗し一度も送っていない場合は保留とし、受領、送信後の拒否、実際の再送と区別する。別経路を試す際も元の署名済み取引を維持する。返答IDと取引IDが異なる場合は成功にも確実な拒否にも数えない。
4. 旧FPの受付契約が有効な場合も、資料の仮保存後に支払入力と元の有効期限を再検査する。送信前の競合では仮保存を取り消す。別のIDの成功応答では受理状態を未確認として原本と仮資料の照合を要する。この処理は旧受付を再開せず、後続契約の新規Jobや受賞を証明しない。

[判断](../adr/0019-clients-and-cause-preserving-diagnostics.md#payment-recheck)・[実装と確認手順](../maintenance/t13-rfc-implementation.md#roleintent15)

## T13の市場クライアント（2026-12-29 設計採択・未発効）

[RFC-0016 §11.9](0016-position-market-and-rewards.md#t13-native-market)を適用する。CLI・Studio・Wallet・外部RPCは、native所有者のまま市場を利用できる経路を提示する。EVM接続・アカウント作成・bridge入金を売買開始の必須手順にしない。既存の注文ID・保有・予約・払出しの読取を用い、同じ選択位置の利用可能額、予約、暫定約定、支払待ち、native受領を区別する。未観測をゼロや支払済みに変換しない。市場内の表示と通常送金できる額を重複加算しない。

## T13の一つのnativeアドレスによる受取表示（2026-12-29 設計採択・未発効）

[直接付与](0016-position-market-and-rewards.md#t13-wallet-award)の登録画面は既存の報酬受取先を網とともに表示し、第三者を指定した場合も実際の受取先を確認できるようにする。市場用アドレスの再入力やFalcon登録は求めない。既存のWallet委任が将来の残高にも及ぶ場合はその範囲を示す。採掘元Bond、未成熟、成熟後の購入待ち、Wallet付与済み、注文拘束、売却可能量と旧Bond別残高を区別する。受賞履歴の数量を現在残高に足し直さない。別の受取人の残高を採掘者の資産に合算しない。

### Testnet12.1以降のクライアント（2027-01-02）

[新Genesis](0016-position-market-and-rewards.md#native-only-genesis)ではWallet・CLI・Studio・外部RPCが共通のnativeアドレスを使用する。利用者にEVMアドレス・接続・入金を提示しない。アドレスの網prefix・方式・長さを署名前に検査する。既存APIの64バイトpayloadは読取互換を保ち、20バイトの埋め合わせを禁止する。
