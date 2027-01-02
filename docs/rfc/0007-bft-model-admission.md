# RFC-0007 — BFTによるモデル採用・モデル別実行ルール更新

**2027-01-02 決定・新規隔離Genesis W15限定。** Genesis原本にクラス、inventory、実行仕様とコンテナを固定した有償モデルは、Genesis自体を認可根拠とする。モデル追加の提案とBFT採決は不要。架空のYES票、投票報酬、登録者は作らない。Genesis後の追加は従来のBFT決議を必須とする。旧モデルを現行TIRへ移す際は同一モデル・版・コンテキスト長の確認後に新しいクラスIDを固定する。2Kは対象外とし、8Kを一度だけ登録する。BASEは復旧専用。委員会の役務登録、停止、技術互換、原本照合、市場・資本・担保・費目別上限、選択枝の照合は維持する。旧会期の契約、公開網の発効条件は変更しない。


- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**ADOPTED_DESIGN_NOT_ACTIVATED**。モデル追加をBFT承認に統一し、モデル別実行ルールの後続更新を専用決議として定める。
- 判断理由：[ADR-0007](../adr/0007-bft-only-model-admission.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

T13の暗号方式更新は[RFC-0001 §11](0001-principles-and-governance.md)の専用authorityで扱う。共通参加者・roster・journalを再利用するが、モデル票の転用、台帳finality、reorg vetoは認めない。T13初期の重要決定はML-DSA-87 AND SLH-DSA-SHAKE-256s、後続世代は事前確定governance policyの独立suite条件に従う。既受理のモデル票は当時の署名規則で読む。

**Mainnet適用範囲。** [原則](../PRINCIPLES.md#palw-independence)によりモデル管理の新規決議は追加と停止に限る。genesisで認可済みのモデルは起動時から利用できる。§2の再認可、§7の専用解除、§10〜15の更新決議、§16の委員交代決議をMainnetの新規権限に含めない。新規追加で停止状態を上書きする経路も拒否する。

<a id="gc2-cache"></a>

## HF登録版の取得とモデル停止（2027-01-01 正式採択・未発効）

[HFからの取得](0010-materials-and-funded-delivery.md#gc2-cache)ではHugging Face（HF）のリポジトリと不変revisionを登録済みartifact・inventory・tokenizer・変換条件に対応付ける。削除を確認した対象は正規BFTがモデルID・対象世代・直前の制御記録を固定して既存のMODEL_STOPで停止する。削除の根拠は決議の判断資料として残す。全Nodeが検証するのは決議、署名、定足数、順序と発効点である。

単一の404、認証切れ、地域差、障害や同名別版だけで停止決議を合成しない。決議前・BFT不在時でも、必要な版の取得や供給を確保できないworkerは該当する新規引受けを保留する。既存の適格な別モデルを止めない。復旧・再掲載だけで発効済み停止を解除しない。[既受理分と資産の扱い](0017-model-stop-and-retirement.md#gc2-cache)に従う。

<a id="hf-bft-only"></a>

## HFの固定版とBFT決議によるモデル追加（2027-01-02 正式採択・未発効）

T13系新規Genesisを使う三網の共通規則。以下を旧来の二段階登録に優先する。

1. **初期状態**　承認済みmanifestの全行を指定順に照合し、一つの初期状態として反映する。通常のTIR登録件数に数えず、欠落・追加・重複・順序や原本の相違は初期状態全体を拒否する。初期一覧を起動後に再投入できない。
2. **申請**　Hugging Faceの公開リポジトリ `https://huggingface.co/<owner>/<repo>` と不変のcommit ID（小文字16進40桁又は64桁、全ゼロ不可）を固定する。ブランチ・タグ・別ホストは不可。申請者は網、Genesis、提案ID、世代、原期限、モデルID、原本Root、実行仕様、tokenizer、取得元、版を結合した提案に一度署名する。技術互換性と署名を検査し、選択枝の提案原本と参照を保存する。申請だけでは市場も採掘資格も生じない。
3. **採択**　委員は取得した固定版と提案の一致を照合する。合意処理はHFに問い合わせない。元提案に対する有効な定足数の `BFT_DECISION` YESを選択履歴で受理する同一遷移で、実行仕様、認可の由来、MOE3市場を一度だけ確定する。開設に失敗すれば全体を戻す。NO、期限切れ、決議不足、対象差替え、失効した世代からは追加しない。再認可で市場や在庫を再作成しない。
4. **経路廃止**　単独のTIR登録（旧tag 61を含む）、YES後の登録待ち・再署名・再提出を廃止する。実行記述を申請内に含めることは登録権限を与えない。実行互換性、G14、Court、Jobの引受条件と開発者配分の審査は維持する。申請者であることだけでは手数料を受け取れない。
5. **履歴**　再編では決議、モデル、由来、市場を一緒に戻す。再起動、Pruned／Archival IBDは元提案・決議と固定版を復元する。欠落時は新規利用を保留し、再取得後に照合する。旧網の受付上限と既受理契約の再生には当時の規則を適用する。

<a id="model-registration"></a>

## 初期モデルの直接認可とモデル登録担保の廃止（2027-01-02 正式採択・未発効）

T13系新規Genesisを使うDevnet・Testnet・Mainnetに共通とする。初期収録と後発追加のどちらにも、モデルの提案・登録・認可・市場開設を理由とする登録者担保を要求しない。登録者の既存Bond保有、最低残高、専用出資、ゼロ額の担保作成も不要とする。通常の取引手数料、本人認証、各役務の資格を維持する。

1. **初期収録。** 承認されたGenesisの不変manifestから、モデルのID・版・実行規則・context・tokenizer・原本と在庫Rootの結合を照合し、認可と対応する市場を初期状態に一度だけ確定する。初期状態の登録記録は保持する。起動後の登録取引、登録者署名、追加BFT投票、登録用UTXO、モデルごとの運転費の事前分割・Job予約を要求しない。必須の識別情報が欠けたGenesisを部分的に読み飛ばさない。
2. **後発追加。** HF申請の技術互換性を検査し、BFT決議と市場開設の原子性を維持する。申請時に、元提案と採択対象に結合した本人の検証鍵で、網・Genesis・モデル・版・登録内容と再使用防止情報を認証する。支払者の鍵や別人の役務担保から登録権限を導出しない。署名不足、対象の差替え、重複、無効な決議を拒否する。
3. **由来と互換性。** 初期収録は固定manifestへの一致、後発追加は選択履歴中のHF申請原本と採択決議で識別する。担保の欠如をGenesisの証拠にせず、後発追加にGenesis専用の無署名形式を認めない。再編・再起動・両IBDでも由来と権限を復元する。旧契約の担保鍵を含む署名形式や既受理の責任を遡及変更しない。

[引受け時の検査](0012-bonds-budgets-and-slashing.md#model-registration)と[試験記録](0020-devnet-release-and-migration.md#model-registration)をモデル認可の条件に加えない。試験台帳の記載でモデルを認可することもできない。

<a id="developer-fee"></a>

## BFT追加時の開発者と受取先の確認（2027-01-02 正式採択・未発効）

T13系新規Genesisの後発追加では、申請者はHugging Face（HF）の公開リポジトリと不変revisionを指定し、モデル原本・実行規則とともにNative Walletで申請に署名する。技術互換性・本人署名・BFT決議を維持する。初期モデルは配分対象外。申請者と開発者が異なってもよい。

1. **配分申請。** 開発者配分を希望する場合は、開発者本人又は開発組織が指定する単一のnative受取先と、当該アドレスを管理する鍵の同意署名を添える。署名は用途、網・Genesis、提案識別子、モデルID・原本Root、HFのリポジトリ・revision、受取先、手数料版、有効期限に結び付ける。署名と決議自体を識別子の入力から除き、循環参照を避ける。
2. **開発者確認。** 委員は原配布元の管理下で公開された当該提案・受取先の確認声明と開発履歴を照合し、根拠原本の参照とdigestを提案に残す。組織・代理申請では受取先の指定権限も確認する。転載先の管理、先着登録、表示名、画像、Wallet署名だけで原開発者と認めない。由来や権限が争われる場合は配分を認めない。
3. **採択。** 通常のモデル追加決議の署名対象に配分なし又は確認済み受取先・根拠の識別子・手数料版を含める。配分を確認できない場合は、配分なしを明記した提案として採決できる。配分付きの不正な署名、期限切れ、別版や別宛先への差替えを拒否する。採決後に配分だけを削除・追加しない。全Nodeは選択履歴の提案、署名、定足数、採択内容の一致を検査し、ローカルのHF応答や現在の所有者名で判断を変えない。
4. **市場開設。** 採択済みの指定を登録・市場開設と同時に固定する。[売買時の配分](0016-position-market-and-rewards.md#developer-fee)にのみ使用し、BFTへ支払先の事後変更権を与えない。登録担保、初期POSITIONの無償配布、追加発行は生じない。

## 1. 採用経路

**BFT追加予定と初回採掘（採択・未発効）。** 選択台帳が正式な新規モデル提案を受理すると、[RFC-0012 §3.5](0012-bonds-budgets-and-slashing.md#first-paid-exec) に従い初回有償EXEC予算を準備する。運営者の予定表、未確認取引、投票予想を合意入力にしない。予算不足でも投票と市場開設を妨げない。提案中の採掘・支出は禁止する。旧契約でのみ、YES後の既存の登録待ちを元の登録期限まで保全する。NOや失効時の解放は台帳で処理する。個別のJobや報酬に追加決議を求めない。

**新しいモデルを追加・採用する経路は `BFT_DECISION` のみとする。** `KERNEL_AUTO` / `AUTO_APPROVED`による新規成功、全自動検査PASSによる採用、BFTを待たないfallback、timeoutによる採用を廃止する。

kernelへの自動分解・変換・shape推論・資源推定は技術準備として残す。これらを「モデル自動追加」と表示しない。BFT提案の前に自動審査のtimeoutやG-COLL/G-COST/G-USE全PASSを待つ必要はない。

## 2. 登録・認可・claimを分ける

**上場と最初の採掘サイクル。** [RFC-0012 §3.5](0012-bonds-budgets-and-slashing.md#first-paid-exec) に従い、BFT採択前から通常役務、検証容量、支払元、モデル資材、初回原資を準備できる。準備の完了を採択条件にしない。YESと市場開設が有効になった選択点で利用可能な初回原資を割り当てる。採択原本を参照でき、引受条件が揃った最初の機会に採掘を開始する。通常配賦の初回発効を開始条件にしない。BFTの権限はモデルの追加・停止に限り、個別のJob、採掘、検証者選出、G14承認、Finalへの追加投票を設けない。役務未準備や容量不足は採択と別に観測し、Jobの引受条件を満たした時に再試行する。

候補提出は不変descriptorと必要資料を固定する準備状態であり、採掘資格を作らない。正式な新規モデル追加は有効なBFT YES決定を根拠に行い、正規登録とMOE3市場作成を同じ原子遷移で成立させる。旧契約で採用決定と実効化を分ける場合、実効化まで新規採掘を許さない。

既登録モデルを新しい承認方針へ移す場合は、現在のBFT採用recordを明示的に作り、市場を重複作成しない。市場、残高、origin又は過去の自動PASSは新規BFT承認を代替しない。

genesisの初期manifestはチェーンの初期状態として固定する。起動後のモデル追加にgenesis扱いを付ける経路はない。初期モデルもBFTの停止・解除・廃止管理に含める。forkという名称で係数や市場を変える特別経路は設けない。

<a id="model-nft-display"></a>
### 2.1 LLM model NFT の画像と表示情報（表示専用、公開未配備）

正規のモデル ID を既存の MOE3 市場と表示情報の共通キーにする。現委員の署名によって名前、シンボル、説明、画像を後から追加できる。表示情報は任意とする。原資、POSITION 残高、採掘権、採用・停止、Job、Claim、G14、Final を変更しない。画像の欠落、停止、委員交代、未承認、失効時にも ID と台帳の数値を使える。BFT の合意上の権限は従前どおりとする。

1. 選択枝の有効なモデル、市場、artifact、採用記録、登録参照を照合する。正規の genesis モデルだけは登録参照と採用ブロックを省略できる。割当と決議の後の選択アンカー、ネットワーク、genesis、委員世代、現 roster、方針と版、期限を固定する。取り込み途中、選択枝の移動、権限の交代、競合では承認済みと表示しない。
2. 表示票の署名ドメインは `MISAKA/MAD2/MODEL_METADATA/ballot/v1` とする。前項と版、期間、名称（1〜96 UTF-8バイト）、シンボル（大文字英数字1〜16字）、説明（最大512 UTF-8バイト）、MIME、PNG 原本の SHA3-512 を拘束する。採用票との流用を禁じる。現 roster の異なる正規席による ML-DSA-87 検証済み票を席順に並べ、厳密に3分の2を超えたときだけ受理する。
3. 初版は `revision = floor(validFromDaa / 86400) + 1` とする。これは表示用の DAA 区間であり実時間の日付を意味しない。開始をアンカー以後、終了を当該区間の終端と委員任期の早い方までに置く。開始を含み終了を含まない。各署名者は同じ network・genesis・モデル・委員世代・revision に対する署名原本と意図を保持する。アンカーや画像を変えても同じ鍵で再承認しない。同一区間内の一意性は定足数の交差と正直な席の記録保全に依存する。次区間には新しい承認を要する。
4. バンドル上限は1 MiB。PNG は128 KiB 以下、縦横各1〜512画素、8 bit、非インターレース、灰色または RGB（各アルファ可）とし、必須チャンク、CRC、展開量、行形式を検査する。画像をバンドルに含め、任意の外部 URL、SVG、HTML を取得・実行しない。
5. ノードは読み出しのたびに選択状態から委員集合を再構成し、期限と署名と画像原本を照合する。ウォレットは信頼する RPC の応答をモデル ID と選択先端に対応付ける。旧 line ID、表示名、シンボルを所有権や送信先の識別に使用しない。配布と署名の管理は[運用手順](../maintenance/model-nft-metadata.md)に従う。

## 3. BaseCompatible — YESで免除できない条件

| 条件 | 必須内容 |
| --- | --- |
| identity | artifact、重み、program、tokenizer、入力adapter、Readout、数値profileの正規digest |
| execution | shape/type、丸め、overflow、生成・停止、有限contextと資源上界 |
| kernel | 必要primitiveと状態遷移を有効なTIR/kernelと有界checkerが解釈できる |
| trace | 元入力から全Step・Readout・End・四Rootまでの検証関係 |
| context | network/genesis、policy、generation、kernel契約、現行状態の一致 |
| useful computation | 試行IDのechoや採掘専用の無関係枝を正規の有用推論と扱わない |

未知kernel、壊れたcodec、非決定的実行、認証root不一致、実行上界不明をYESで通さない。一方、未知の高速算法の有無、実用性score、G-COLLの定理の有無は採否判断の資料であり、数学的証明や一律の測定合格を必須にしない。

<a id="trace-replay"></a>

### 大規模モデルの採掘適格性（2027-01-01 正式採択・未発効）

Kimi K3・GLM級の大規模モデルを設計対象に含める。モデル名や総パラメータ数だけで採否を決めない。対象revisionごとにBaseCompatible、[決定論的な全演算](0002-tensor-ir-kernels-and-runtime.md#trace-replay)、[独立した完全再実行](0008-g14-panel-and-verification.md#trace-replay)、分岐・停止を含む全関係の[有界な反証](0009-court-and-claim-final.md#trace-replay)、[実行・再生成・供給の有限上界](0014-exec-schedule-and-capacity.md#trace-replay)を既存の登録契約に照合する。対応外の演算や局所検査の欠落、上界不明を通常推論の成功で補わない。

提案時の測定資料は従来どおり任意とする。モデル追加には既存のBFT_DECISIONと発効が必要で、実際の有償受付には役務と容量の確保を要する。条件不足のモデルだけを保留し、既存の適格モデルは継続できる。本決定で個別モデルの登録、係数変更、QF1のREVIEW_HOLD解除は行わない。

## 4. 提案と測定資料

提案は対象model/descriptorと実行契約を確定する。利用可能な測定・推定をその対象へ結び付け、測っていない値はUNKNOWNとする。BFTは必要に応じて品質、処理量、資源、再利用・予測のリスクを検討する。資料の欠落を合格と表記しないが、測定証拠の添付は票の有効条件にしない。

MWA1を採用するprofileでは、共通meterが導くModelWorkProfileと上界を提案へ固定する。BFTは任意の計算量倍率やモデル別単価を設定しない。MWA1自体はRFC-0013の提案状態に従う。

## 5. roster・票・定足数

proposal開始前にnativeが固定したrosterへ、MODEL_ADMISSION権限を明示付与する。登録者がrosterを選ばない。TB1 holderや他の役割を兼ねる場合も、権限・鍵用途・署名domainを分離する。

論理条件は`n=3f+1, f>=1, q=2f+1`。同じproposalに相異なるq人のYESで承認、q人のNOで不採用、期限までにいずれも満たさなければ未決終了とする。無応答をYES又はNOへ変換しない。少数NOを単独vetoにしない。

```text
ModelAdmissionBallot = {
  action=MODEL_ADMISSION, domain, codec,
  chain_id, genesis_hash, proposal_id, canonical_open_anchor,
  immutable_descriptor_hash, active_kernel_contract_digest,
  work_profile_ref_if_required,
  policy_id, policy_version, admission_generation,
  roster_epoch, roster_root, deadline, decision={YES,NO}
}
```

曖昧なモデル名だけの承認、ownerへの包括承認、別network/世代/期限への票の転用を拒否する。正直な署名者は同一VoteKeyでYES/NOの両方へ署名せず、restart/reorg後も署名journalを保持する。

## 6. 状態遷移

候補は `PROPOSED → TECHNICALLY_COMPATIBLE → VOTING` と進める。技術的拒否なら `REJECTED_TECHNICAL`、q NOなら `REJECTED_BY_VOTE`、期限切れなら `EXPIRED_UNDECIDED`。q YESは `BFT_APPROVED`であり、実効化条件を満たして初めて新規claimへ使える。

```text
EffectiveNewModelAdmission =
    ProfileActive
    AND BaseCompatible
    AND ValidCurrentBftYes
    AND CurrentPolicyAndGeneration
    AND NoApplicableStop
    AND NotRetired
```

初期genesisは明示された不変bootstrap recordを起点とし、稼働後の免除を作らない。過去のAUTO recordは読み取り互換だけを残し、新policyでの新規採掘には明示BFT決定を要求する。

承認は `assurance=BFT_POLICY_APPROVAL` と記録する。G-COLL/G-COST/G-USEの元UNKNOWN/FAILをPASSへ書き換えない。採用recordの再署名・別subset・説明文の変更は新しいTicket、市場、仕事キー、報酬を生まない。

## 7. 停止・解除・再審

testnet-12 の新規公開契約では、停止・解除は各用途の鍵割当による BFT の決定を要する。登録者の単独署名や支払からモデル制御を発生させない。個別 Claim の受付・異議・裁定には §8 と RFC-0009 を適用する。

NOは当該proposalの不採用であり、別の有効な既存承認を取り消す停止票ではない。停止には専用MODEL_STOP、解除には対象StopId集合・直前control record・世代に束縛した正規解除を使う。

同batchの新停止は承認・解除より優先する。owner変更、alias、再登録、世代increment、burn又はtimeoutだけで停止を消さない。BurnResumeは独立の安全停止・恒久廃止を解除しない。

BFTは全モデルを管理するが、既存descriptorの重みや数値意味を上書きしない。変更したinstanceは別提案とする。停止・廃止の資産効果はRFC-0017の限定scopeに従う。

採用後にMiner又はPanelが必須の計算を大幅に省略できる経路が見つかった場合、将来候補である§10〜15の `MODEL_RULE_UPDATE` が発効していれば、その決議により、当該モデルに新しい実行・検証ルールを追加できる。旧descriptorの書換え、個別有罪の多数決、過去の採掘費用の事後推定に置き換えない。

## 8. 個別claimの検証

BFT採用はモデルの利用認可であり、Minerの各計算の承認ではない。Panel完全再実行、Court、元期限、Final、公開Court条件、TB1、正規Ticket、権利消費、報酬会計を省略しない。

BFTの集合交差は所定の故障仮定の下で相反決定を防ぐ認可上の性質であり、モデルの有用性・計算困難性・判断の正しさを証明しない。相反する有効quorumを検出したら対象proposalの新規成功を保留し、到着順で都合よく選ばない。

## 9. 移行と受入条件

activation前に署名codec、domain、roster権限、期限、容量、journal、旧claim cut、読み取り互換を確定する。既受理claimの元期限・責任・署名を変えず、旧自動承認を新BFT票として偽装しない。

必須試験は、技術互換＋q YESでの追加、q未満/NO/期限切れの拒否、AUTO PASSだけでは追加不能、未知kernel＋YESの拒否、二重票、別scope、停止優先、genesisへの正規停止、reorg/restart、登録と市場の原子性、不正claimと公開Court条件未達の受賞の拒否である。

## 10. モデル別ルール追加の目的と範囲

**将来の実装候補。Mainnet初回公開の必須条件から除外する。** §10〜15の仕様は、既存モデルの同一性とPOSITION市場を維持したまま実行規則を修正する具体的な案件が生じた時点で、Mainnetの権限境界に適合する形で再審査する。利用を開始する前に、対象案件の旧Job・Claim、原期限、資産の保全と移行を検証する。

対象は、Readoutの取り出し方、入力から中間状態への結合、trace coverage、Panelの照合関係等の弱点により、有用推論を実質的に省略して正しい採掘値又は承認を生成できる経路である。本書ではこれを「計算省略経路」と呼ぶ。単に公式実装より速い、GPUを使う、メモリが少ないという事実だけでは該当と断定しない。

BFTは対象モデルの将来の試行に対して新しい規範関係を追加・置換できる。計算時間の自己申告や「公式ソフトを使った」という申告を追加して対処済みとしない。追加した関係は、実行入力、中間値、canonical trace、Readout、Ticket、Panel、Courtへ一貫して結合する。

| 更新対象 | `MODEL_RULE_UPDATE`での条件 |
| --- | --- |
| Readoutの層・token位置・演算後の値、順序・codec | 通常推論に由来する値を指定し、新descriptor・四Root・Ticketへ束縛する |
| traceに必要な中間値・境界・Stop/ReadoutEnd関係 | 全関係を既知の有界checkerで検査でき、資料・保持・搬送量を予約できる |
| Panelの再実行・照合・反証生成義務 | 元claimの全量再実行を維持し、署名範囲・期限・lotへ束縛する |
| checkerの選択・parameter、資料・資源契約 | すでにprotocolが許す演算と上界の範囲内。任意コードをロードしない |
| 重み、programの数値意味、tokenizer、入力adapter、生成・停止関数の変更 | 別の不変model instanceとして通常のBFT採用へ。旧model IDを上書きしない |
| 新primitive、新codec、新しいCourt算法、署名又はTicketのprotocol意味 | 先に明示的なNode upgradeとactivation。モデル票だけでは変更不可 |
| 係数、coinbase率、資産burn、全体難易度、fork choice | この更新権限の対象外。対応する既存policyと権限へ分離する |

後から「回答が一致すれば省略してよい」と全必須関係を外したり、採掘専用の無関係な重い枝を有用LLM計算の代わりに足したりしない。追加の関係を定めても、物理的な実行履歴や通常推論費用が必ず発生したという証明にはならない。

## 11. モデルの管理対象と不変実行世代

`model_registration_ref`は正規のモデル登録recordとその一意な市場を指す不変参照であり、実行descriptorのhashと区別する。既存profileで両者が同じIDへ束縛されている場合、activation時に旧IDから初期契約への一対一対応を明示する。旧IDのbytesや署名意味は変更しない。

論理的な更新recordを次のように定める。名称は設計上のfield名であり、wire tag・署名domainの実byte割当ではない。

```text
ModelExecutionRule = {
  chain_id, genesis_hash, model_registration_ref,
  previous_rule_hash, generation,
  immutable_execution_descriptor_hash,
  panel_duty_contract_hash, court_contract_hash,
  material_timing_resource_contract_hash,
  work_identity_policy_ref, active_kernel_contract_digest
}
RuleHash = ContractHash(Enc(ModelExecutionRule))
```

すべての参照先はimmutableで、型・長さ・最大項目数・canonical順序を固定する。ruleは認証するBFT署名や将来のTicketを自身のhash入力へ含めない。正常な更新は前世代を特定し、generationを一つ進める。同じ前世代に対する競合更新を無条件に両方有効化しない。

有用な入力→出力関数とartifactを保ったReadout・検証契約の更新は、同じ管理対象に新しい実行descriptorを追加し、市場、係数、既存資金を作り直さない。機能そのものが変わる場合は§10の別instance採用へ進む。世代番号や追加traceだけを理由に元の推論仕事を再発行しない。仕事同一性は[RFC-0004](0004-fow1-execution-and-ticket.md)に従う。

## 12. 専用BFT決議

### 12.1 提案と権限

`MODEL_RULE_UPDATE`を明示的に許可されたnative rosterを使う。MODEL_ADMISSION、MODEL_STOP、BurnResume、Panel承認又はTB1の公開shareを更新票へ読み替えない。定足数、故障前提、YES/NO/未決の扱いは§5と同じとし、権限・署名domain・VoteKeyは用途を分ける。

提案は対象の旧ruleと新rule、有限の資料・資源・移行plan、発効予定を固定する。原因分類、変更する関係、残る不確実性を記録する。省略法の再現資料や測定があればその対象digestを記録するが、数学的証明・全算法の費用下界・一律測定PASSをYES票の必須条件にしない。新契約の解釈に必要なdescriptorやchecker情報の欠落は、BaseCompatible違反として拒否する。

```text
ModelRuleUpdateBallot = {
  action=MODEL_RULE_UPDATE, domain, codec,
  chain_id, genesis_hash, proposal_id, canonical_open_anchor,
  model_registration_ref, expected_previous_rule_hash,
  expected_control_sequence, new_rule_hash, next_generation,
  active_kernel_contract_digest, reason_record_hash,
  activation_exec_epoch, transition_plan_hash,
  policy_id, policy_version, roster_epoch, roster_root,
  deadline, decision={YES,NO}
}
```

認可対象をモデル名やownerだけで指定しない。相反票・同一票のコピー・別chain/世代/期限の票・失効したroster・変更済み前状態を拒否する。正直署名者は用途とproposalを含む同一VoteKeyへ相反署名せず、署名journalはrestart/reorgで未使用へ戻さない。

同じmodel・期待前rule・次generationに対して、同時に有効なproposalをnativeで一つに制限する。先行proposalが正規に終了した後の再提案は新たな開始anchorと期限へ束縛し、終了済み票を再利用しない。相反する有効決定を検出した場合は更新を保留し、受信順又はローカル最新ファイルで選択しない。

### 12.2 承認と発効

更新proposalの状態は `PROPOSED → TECHNICALLY_COMPATIBLE → VOTING → APPROVED_PENDING → ACTIVE` とする。技術的拒否、q NO、期限切れ未決はそれぞれの不採用終端へ進む。承認時にrule本体と参照資料の同一性・上界を確認し、発効時も期待前状態・適用protocol・kernel契約を検査する。

発効epochはproposal時に固定し、承認の正規包含と所定の安定条件の後、network policyの最低告知期間を確保する。条件に間に合わない決議を即時発効又は任意の次epochへずらさず、`ActivationWindowMissed`で終了して新proposalを要する。具体的なepoch単位、最低告知期間、安定条件、移行容量はactivation前のpolicyに固定する。

更新承認と停止解除を分離する。停止中でも互換な新ruleを登録・発効できるが、MODEL_STOP、burn-pause、未解決hold、RETIREDを消さない。採掘再開には、別の正規解除とすべての稼働条件を必要とする。同batchの新停止を優先し、RETIREDからの復活に更新を利用しない。

## 13. 試行への選択とTB1・Ticketへの結合

1. 新規EXEC候補のnative受付点で、選択親の管理recordと発効scheduleから有効なruleを一意に選ぶ。Minerのversion指定はその一致検査に使い、旧新から有利な方を選ばせない。
2. `model_registration_ref`、rule hash/世代、実行descriptor、選択根拠anchorを試行context Cへ束縛する。更新決議の署名bytes、ローカルruntime情報は入れない。
3. ruleを含む候補集合・target・資源・元期限を、TB1 EXECの最初の正直share公開前にnative freezeする。閉鎖Rootや未来seedを先行Cへ戻す循環を作らない。
4. 固定された契約で推論し、必要な中間値・Readout・traceをcanonical化して四RootとTicketへ結合する。新しい関係を当選確認後にだけ計算する検査へ移さない。
5. 元claimとPanel義務をPANEL公開前に固定する。Panelは元claimのruleを再実行し、Court、Final、仕事会計、受賞・決済も同じruleを解決する。

R_zやR_tauを追加しただけでは省略不能性を証明しない。新しい採掘用入力を当選照会前に準備する結合と、正しい入力を作る費用の評価を分ける。Panel固有の後続challengeを採る場合も、その義務をPANEL公開前に固定し、未来のPANEL値を元MinerのTicketへ循環参照させない。

EXEC候補に固定したruleが受付時の正規選択と異なる場合、又は旧ruleの新規受付期限を過ぎた場合は受理しない。単なる提出拒否をslashとせず、既に署名した違反の裁定条件が別途成立する場合だけ個別責任へ進む。

## 14. 切替・安全停止・旧claim

移行planは新規受付cut、発効EXEC epoch、既freeze集合の取扱い、有限の旧受付・drain期限、候補数・資源上限、旧reader保持を固定する。旧ruleを使った将来roundの無制限な先行登録を認めず、native scheduleの有限prefreeze horizonと予約枠を検査する。

発効cutを越えた旧候補の追加・変更・新たなfreezeは拒否する。cut前に正規freezeした候補だけは、元の署名・期限・原資内かつ移行planの許可範囲で旧ruleの受付へ進める。未freezeの旧候補は未成功として元契約の精算へ進み、同じ既知seedで新ruleへ作り直さない。新ruleを使うには新しい正規EXEC登録を行う。

既受理claimの演算意味、Panel義務、通知期限、資料保持、責任lotを新ruleへ遡及置換しない。旧ruleの弱点が見つかった場合の成功効果の保留は、元契約が認める停止scopeに限定する。更新票だけで既確定blockや支払いを取り消さず、停止を有罪又は没収へ変換しない。旧ruleに適合した正しい高速計算に対し、更新後の条件を用いてCourt slashしない。

chain上の発効・選択recordは通常のjournalでundo/redoし、全consumerとIBDが同じmappingを復元する。一方、BFT相反署名防止とTB1の公開済み乱数履歴はundoしない。reorgで旧mappingが戻っても、既に公開した乱数を使って異なる候補集合を再freezeしない。

## 15. 更新の受入条件と保証範囲

| 検査対象 | 必要な結果 |
| --- | --- |
| 既知checkerで表せる新Readout・trace | q YES、正規発効後、新規試行だけが新ruleへ一意に結合する |
| q未満、NO、期限切れ、別用途票 | 更新・停止解除・新規採掘資格を作らない |
| 未対応演算・未定義資源・競合前世代 | YES数にかかわらず技術的拒否又は正規の競合保留 |
| 同じ入力で公式CPU/GPU・独自同値実装 | 全canonical値が一致し、実装名にかかわらず同じ受理結果 |
| 旧ruleで成功する省略法 | 新ruleの具体的必須関係を満たさなければ拒否。旧正当claimを遡及処罰しない |
| 新ruleでも完全に同値な省略法 | 検査だけで違反認定せず、再評価・停止・後続更新の対象に戻す |
| Miner虚偽trace・Panel虚偽承認 | 元ruleの有界反証と両署名scopeにより、責任を個別裁定できる |
| freeze・公開・発効の境界 | 既知seedでのルール選択、後付けtrace、同一仕事の二重発行を拒否する |
| crash・reorg・pruned IBD | rule選択、停止、責任、旧claim、資金の状態を同じ枝で復元する |

この機構は、発見したモデル固有の弱点へ将来の規則で対応するガバナンスである。BFTは科学的正しさを保証する装置ではなく、共通ランタイムも未知の短絡算法を不可能にする保証ではない。事前固定・集合凍結・局所反証・正直な監視者・資料取得・期限内包含という各前提を保つ。詳細な試験境界は[RFC-0020](0020-devnet-release-and-migration.md)へ接続する。

## 16. 委員世代交代と証拠受付（2026-12-03 採択）

登録・退任・除外・復帰は現世代の固定rosterが後継rosterを承認する一つの遷移とする。現世代 n=3f+1 の異なる 2f+1 席が、専用の委員交代domainで network、現登録とroster commitment、後継世代番号・commitment・順序付き公開鍵、用途別割当、適用DAA境界、変更理由に署名する。後継世代は一つ進め、新規・継続・復帰席は担保と鍵の適格性を満たす。既に開始した提案には開始時の世代・定足数を使い続ける。無応答は票にも自動除外にも換算しない。定足数を失った場合は交代を停止する。恒久復旧の権限は別途採択を要する。

通常票の受付は元の投票期限の直前までとする。別に、公開profileが正のDAA期間を指定し、提案開始時に「元の投票期限＋証拠期間」を排他的な証拠期限として固定する。未指定、ゼロ、加算overflowでは公開有効化又は提案開始を拒否する。署名は作成時刻を証明しない。期限後に提出する二重署名・相反quorumは、元の期間内に選択枝へ取り込まれた署名又はその正確なbytesへのcommitmentを開示して検証する。証拠経路から新規採用を成立させない。

testnet-12 の初回担保付き MAD2 profile は投票後の証拠期間として64 DAAを採択する。新規提案の排他的な証拠期限を元の投票期限＋64に固定し、担保と未決事件には本節の拘束規則を適用する。

初回4席の役務担保は1席20,165,333,013 sompi、合計80,661,332,052 sompiとする。発効DAAを A とし、役務の排他的終端を A＋4,096、通常の解放可能点を A＋4,160 に固定する。未決事件がある席は事件終結まで拘束を継続する。初回登録時には各所有者が絶対DAAと金額を含む元契約に同意する。

相反quorumは双方を保持し、その提案に基づく新規成功を保留する。退任後も元roster、鍵、journal、決定・責任を保持する。対応する証拠期間が満了し、当該席の未決事件がすべて終結するまで担保を解放しない。既受理claimと正当に成立した精算は元契約に従う。旧DNSのstakeによるinactivity leakと再入場条件は人数定足数を変更する根拠にならない。

### 16.1 Testnet12 未登録履歴での限定初回登録（2026-12-17 方針採択、未発効）

公開testnet-12で旧初回役務の排他的終端（DAA 28,714）までに委員登録が一度も成立しなかった履歴に限り、`FirstEnrollmentV1` による一度限りの初回登録を復旧方針とする。旧任期の延長、登録済み委員の再登録、定足数喪失後の特例復旧を認めない。既存の役務、責任、資産と期限は元契約を維持する。

新たな初回発効DAAを A とする。他の発効点と共有せず、network・genesis・従来のadmission plan、直前のparams・schedule・identityの識別子と、発効を跨ぐ子の実際の選択親のblock・DAA・Blue・PALW state rootに固定する。親DAAは旧終端以上かつ A 未満とし、初回境界、登録、委員権限、委員世代・鍵、役務担保・解放・活動の履歴がないことを要求する。境界の子は親と異なるblockでBlueが増加し、DAAは A 以上 A＋4,096 未満とする。

境界と登録を別の台帳行に保持する。初回登録はこの役務期間内に一度だけ受け付ける。登録せずに期間が終了しても別の境界でやり直さない。上記の4席の担保・解放・証拠期間、絶対期限と金額に対する各所有者の同意、登録後の通常交代、各モデルの採用条件を維持する。

今回の決定は復旧方針に限る。A と具体的な発効入力の確定、公開配備・発効、同意・署名・資金使用・送信はそれぞれ別途承認を要する。

## モデル別難易度とCCUの登録承認

版付きの最小検証GC2では、BFTの採用決定に認証済みモデル、meter版、共通基準Job、基準CCU、最大CCU、導出した難易度係数と報酬規則を含める。Nodeは共通規則で再導出し、BFT票で任意の値を設定することを認めない。既存のBFT権限・定足数を用い、個別Jobは自動算出と通常検証に委ねる。[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)
