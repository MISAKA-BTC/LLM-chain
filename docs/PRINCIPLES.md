# MISAKA 設計原則

**2027-01-02 決定・新規隔離Genesis W15限定。** Genesis原本にクラス、inventory、実行仕様とコンテナを固定した有償モデルは、Genesis自体を認可根拠とする。モデル追加の提案とBFT採決は不要。架空のYES票、投票報酬、登録者は作らない。Genesis後の追加は従来のBFT決議を必須とする。旧モデルを現行TIRへ移す際は同一モデル・版・コンテキスト長の確認後に新しいクラスIDを固定する。2Kは対象外とし、8Kを一度だけ登録する。BASEは復旧専用。委員会の役務登録、停止、技術互換、原本照合、市場・資本・担保・費目別上限、選択枝の照合は維持する。旧会期の契約、公開網の発効条件は変更しない。


2026-11-26のユーザー指示により、RFCを20本の実装設計、ADRを対応する20本の判断理由へ統合し、モデル追加をBFT承認だけに統一する。本書は設計上の優先規則であり、公開activationや実装の完成を宣言しない。

<a id="gc2-cache"></a>

## T13新規Genesisの公開反証と合意Work（2027-01-01 正式採択・未発効）

Testnet12.1候補・初回Mainnetとその隔離検証では[既存の最小検証GC2](rfc/0011-gate-c-and-consensus-credit.md#trace-replay)を使用する。本節は初回構成の保管・供給範囲を定め、従来の専用分散保管を必須とする記述に優先する。既存Testnet12と既受理契約の原期限・署名済み義務は変更しない。

- G14一席と独立Gate C一席の完全再実行、通常Final、第三者による局所反証を維持する。[公開反証は認証済み実供給開始から6合意時間](rfc/0009-court-and-claim-final.md#最小検証gc2の6時間公開反証)。適時未決・未履行義務の解消と正規の終端を確認して合意Workへ算入する。後続Jobは[既存の並行受付](rfc/0015-dag-blocks-and-settlement.md#job-pipeline)を使う。
- [HFの登録版と期限付き共有キャッシュ](rfc/0010-materials-and-funded-delivery.md#gc2-cache)を使う。[HFから登録版が削除された場合はBFTで新規受付を停止](rfc/0007-bft-model-admission.md#gc2-cache)する。全TRACEの永続化、専用Hot複製、Cold分割保管、Reed–Solomon、自動再配置・修復の新規導入を初回要件から外す。実資料の供給義務は残す。
- [裁定後に不要になったCourt資料は解放できる](rfc/0018-storage-pruning-and-ibd.md#gc2-cache)。第三者の反証機会、再編・同期・未決責任に必要な証拠は保護する。[有界な反証搬送](rfc/0014-exec-schedule-and-capacity.md#gc2-cache)と継続運転の資金条件を維持する。採択は実装完了・公開発効を意味しない。

## 現行署名とローンチ時の耐量子認可

2026-12-02 ユーザー決定。現行の稼働profileで新たに生成・要求・受理する耐量子デジタル署名は、すべて **ML-DSA-87** を使用する。取引・ウォレット・ノード間通信・モデルBFT・TB1（通信相手の認証、VSS、Ready、release、復旧）・Miner・Panel・Court・運用ツールと試験に適用する。用途ごとの署名domain、署名権限、定足数を維持する。ML-DSA-44、ML-DSA-65その他の署名方式への交渉・自動切替・代替受付を設けない。鍵カプセル化（KEM）、ハッシュ、Merkle commitmentには、それぞれの用途の仕様を適用する。

鍵・署名の符号化、wire上限、Mass、料金・保存予約、容量の採択資料は87の実サイズ（生の検証鍵2,592 B、署名4,627 B）で検証する。旧方式で作られた鍵・署名は元の方式と用途に結び付け、既存台帳・未決契約に必要な互換検証に限定する。発効時の経路と履歴互換を明示し、新しい鍵・署名を要する経路で既存IDや入金済み資産の意味を遡及変更しない。

**2027-01-02 改定**　Testnet12.1以降の新規GenesisではEVMとbridgeを閉鎖する。[単一のnativeアドレス](rfc/0016-position-market-and-rewards.md#native-only-genesis)で市場取引を完結させる。以下のEVM認可と外部連携の記述は旧網・旧契約の範囲に限る。

2026-12-04のローンチ用設計では、nativeとEVMの資産認可を耐量子方式に統一し、旧Ethereum EOAによる認可を廃止する。通常署名はML-DSA-87、独立復旧および明示された二重認証にはSLH-DSA-SHAKE-256sを用いる。既存nativeアドレス導出を固定する。発効には版付き合意規則とnetwork別DAAを要する。[RFC-0001 §10](rfc/0001-principles-and-governance.md)

2026-12-14改訂。Testnet12の既存Genesis・履歴を維持し、専用のPQ Activation Fenceで新規資産・役務・管理権限のPQ-only認可を発効することをT12公開条件に加える。現用profileは境界前の履歴と元契約に維持する。通常のML-DSA-87、重要決議の両署名、事前登録済みの独立SLH復旧と限定したBFT暗号更新を用途別に適用する。発効DAAは未定。認可経路の適合だけでシステム全体の量子安全性を主張しない。[RFC-0001 §10・§11](rfc/0001-principles-and-governance.md)・[RFC-0020 §12.7](rfc/0020-devnet-release-and-migration.md)

testnet13前に、不要な旧PALW生成・対話・独立DNS/BFT・専用設定/依存/文書を物理削除する。現行GC2、直接Court、資料Open/Part/Finish、共用部品、既受理債務と必要な旧履歴readerを誤って除去しない。対象33項目、全入口の追跡、保持理由、完了条件は[RFC-0020 §11・§12](rfc/0020-devnet-release-and-migration.md)による。T13の詳細実装仕様案は未発効で、T12の署名済み期限・責任を変更しない。

## 1. 設計と実行

### LLM出力の計算上の一方性

**指定されたモデル、入力、数値規則、生成条件に対するLLMの出力は、その推論を実行して初めて得られる。MISAKAはこの計算上の一方性を全設計の前提とする。** モデルや入力を特定できること、出力を先に提示できること、同一の出力に到達することから、実行した演算や実費用は推定できない。規範上同値な高速化は許容する。

この前提は、Jobの入力固定、Minerの推論とTicketの生成、選出Panelの再実行、公開資料による反証、Courtの裁定、合意資格・受賞・決済の各段階に適用する。各段階で認める効果と必要な実行・検査を、受付時の契約で定める。

指定された不変モデル・入力・数値規則で有用推論を実行する。実行同一性、計算正当性、衝突特性、実計算費用、有用性を別の性質として記述する。正しい高速化を算術不正と扱わない。[RFC-0002](rfc/0002-tensor-ir-kernels-and-runtime.md)、[RFC-0004](rfc/0004-fow1-execution-and-ticket.md)、[RFC-0005](rfc/0005-qf1-qwen3-execution-profile.md)。

2026-11-30のユーザー指示により、公式Miner・Panel・計算Validatorは共通PALWランタイムを使用し、その版付き規範実行契約を採掘・検証の基準とする。改造・独自ランタイムの使用は妨げない。その同値性・更新・署名義務は運用者の責任であり、客観的な規範違反に対する個別slashを免れない。使用実装の違いだけで処罰せず、公式実装の使用申告も計算証拠又は免責にしない。

## 2. 計算の検証

LLM・モデル計算の暗号学的validity proofを採用しない。ZK、SNARK/STARK、zkVM/zkML、PCS系succinct argument、GKRによる計算validity、再帰証明・proof aggregationを用いない。

Panelによる再実行、必要な範囲の確率的検査、公開資料、局所反証、Nodeの決定論的Court、用途別bond・個別slashを用いる。ハッシュ・署名・Merkle opening・乱数の認証は利用できるが、全計算や費用の証明と称さない。

2026-11-27改定。当時の新規profileは独立Gate Cを廃止する。不正claimごとに実際に検査する正直な監視者、資料の取得又は供給違反の立証、元期限内の包含と決定論的裁定を安全性の前提とする。選出外の有効な単独反証でMinerと虚偽承認Panelの責任を個別に裁く。旧claimは受付時profileに従う。

2026-12-07の新規GC2契約では、一つのPanel登録でG14とGate Cの両役務を引き受ける。元ClaimのG14は選出1席のまま完全再実行して即時受賞へ進み、合意creditは別担当のGate C認証と元契約の一回性を要する。公開Courtは参加登録を問わず有効な客観的反証を受理し、経済成熟と外部確定は独立に判定する。既受理Claim・旧profileは元契約で終端する。隔離実装・検証と公開発効を区別し、後者のパラメータは別途採択する。[RFC-0011](rfc/0011-gate-c-and-consensus-credit.md#gc2新規契約)。

2026-12-09採択の最小検証GC2（6時間版）では、版付き新規契約にG14 1席と独立Gate C 1席の完全再実行を要求する。一致承認で暫定承認を記録し、6時間の公開反証と経済成熟を経て報酬を確定する。2026-12-09追加採択では、合意weight・後続確認Workは6時間満了かつ適時未決・未履行供給義務なしの後に認め、そのWork自身の経済成熟は要求しない。ExecCreditは既存I17の経済成熟時一回発行を維持する。期限内の適格事件が未決なら報酬・責任・必要資料を保全する。新規のClaim別P2多重予約poolは廃止し、600秒を採掘開始周期とする。既受理契約は元規則に従う。[RFC-0011](rfc/0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)

### 採掘開始周期と自然当選の600秒目標（2026-12-09ユーザー決定）

最小検証GC2の実装基準は、RFC-0004・0013・0014のモデル別targetによる自然当選とする。採掘の開始周期は600秒とし、ネットワーク全体で自然当選が平均600秒に1件となるよう、共通の基準targetを決定論的に調整する。各試行のモデル別targetは、共通の基準targetと認可済みモデルの難易度係数から導出し、登録時に固定する。当選条件は `Ticket < モデル別target` とし、各周期の当選0件・複数件を許容する。毎周期の強制選出や元Ticketの引き直しは行わない。[RFC-0004](rfc/0004-fow1-execution-and-ticket.md#最小検証gc2との接続) · [RFC-0013](rfc/0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬) · [RFC-0014](rfc/0014-exec-schedule-and-capacity.md#最小検証gc2の自然当選と難易度調整)

以前の「実際のFinal間隔は最大600秒」という保証と合格条件は撤回する。自然当選間隔と正規Native Final間隔を別々に実測し、空振り・遅延・停止を記録する。G14と独立Gate Cの各1席、受理版に従う公開反証、帰責に基づくSlash、報酬成熟、既存契約・資産・責任の保全を維持する。

<a id="palw-independence"></a>
### PALWの自律運転とモデルBFTの権限境界（Mainnet初回必須）

**MainnetでモデルBFTが決定できるのはモデルの追加と停止のみ。** この制限を各RFC・ADRの旧権限記述に優先する。追加には既定の技術互換と正規の採用決議、停止には対象と世代を固定した正規の停止決議を要する。委員の無応答、期限経過、別名登録から採否や停止解除を導出しない。

genesisに固定された稼働可能なモデルと発効済みの認可は、各ノードが選択台帳から検証する。委員会未起動、全席停止、委員交代不能、役務報酬の受取先未確定でも、既存の有効なモデルでPALWを開始・継続・復旧できること。全モデルが停止済みなら、既存債務を処理し、新規採掘は適格なモデルの出現を待つ。

TB1の通常交代・非常復旧、資本配賦、Job、Ticket、Claim、G14、Court、Final、発行・成熟・決済、DAG選択、同期・再編のいずれにもBFTの稼働、追加投票、署名、承認済みモデルの再認可を要求しない。各役務固有の適格性、定足数、署名、原期限、証拠と資産保護は必須とする。障害時の代行権もBFTに与えない。[RFC-0001](rfc/0001-principles-and-governance.md#palw-independence)・[公開前の実証](rfc/0020-devnet-release-and-migration.md#palw-liveness)

[Mainnet初回公開の必須3条件](rfc/0020-devnet-release-and-migration.md#autonomy-gates)は、実受理に基づくTB1日程、停止・満了時に事前に定めた権限の範囲内で再開する自律復旧、Job開始前の全資源の一括審査と予約である。復旧のために新規投票、管理者による時刻変更、抽選のやり直しを要求する構成は不合格とする。必要な権限が失われた場合は該当する新規受付だけを止め、既存の義務と独立案件を保護する。

**TB1の交代と独立復旧（2026-12-30 設計採択・未発効）。** 新版は[抽選前の本人確認と正席・予備の固定順位](rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)、[前任3/4の条件付き事前認証](rfc/0006-tb1-randomness-and-release.md#conditional-handover)を使う。通常権限が全て失効しても、平時の独立した復旧順位と新しい本人同意が有効なら、[復旧専用の4席](rfc/0006-tb1-randomness-and-release.md#independent-recovery)が次の通常ROLEと引継ぎだけを行う。独立した根拠まで失えば保全停止を維持する。旧契約の署名、原期限、選出結果と一回性を変更しない。

<a id="palw-network-parity"></a>
### 3網で共通のPALW合意処理（P0・Mainnet初回必須）

Devnet・Testnet・Mainnetは同じ配布バイナリを起動設定で切り替え、同じ契約に同じ状態遷移と会計規則を適用する。Devnet専用の業務ロジックを廃止し、[網固有の識別・認可・発効境界](rfc/0001-principles-and-governance.md#network-profile)を保つ。

隔離Devnetで公開履歴の進み方を再現し、公開版と同じ予約・収録処理を通す。新規TB1は初回から後継まで固定Blueへの依存を解消し、既存契約とT12のG1-316は元の規則を守る。網間の状態遷移・会計の同値を含む[必須7項目](rfc/0020-devnet-release-and-migration.md#palw-network-parity)を検査する。初回Finalと世代交代は別に判定する。設計採択だけで実装完了・実証合格・公開発効を認めない。

## 3. モデル追加はBFTのみ

**T13新規Genesisのモデル登録（2027-01-02 正式採択・未発効）。** 初期モデルは固定したGenesisから一度だけ認可する。起動後の追加は[HFの固定版へのBFT承認](rfc/0007-bft-model-admission.md#hf-bft-only)に一本化する。独立したTIR登録取引は受理しない。起動後のBFT追加を含め、モデルを登録するための担保は不要とする。採掘・検証・資料供給など実際に引き受ける役務には元の担保・原資・予約条件を適用する。[登録と引受けの境界](rfc/0007-bft-model-admission.md#model-registration)

新規モデルの正式追加は、共通技術互換と有効なBFT YES定足数に基づく。kernel自動解析のPASS、timeout、別経路のfallbackでは追加しない。BFT採否に数学的証明・品質証明・費用測定の提出を必須としない。未評価はUNKNOWNとして保持する。

未知kernel、未定義codec、資料identityの不一致、有界checkerの欠落をYESで免除しない。モデル追加時に市場も原子的に作る。BFTモデル承認は個別claimの検証を代替しない。[RFC-0007](rfc/0007-bft-model-admission.md)。

モデル別ルール更新は将来候補とする。MainnetのBFTに規則変更権は与えない。実行意味を変える場合は版付きprotocol upgradeと新規契約を要し、旧Claimは元契約で裁く。

## 4. 全モデル共通の管理・経済

MOE3では全モデルが係数1.0、一意なPOSITION市場、同じBFT管理を持つ。genesisの差はcreator不在であり、停止免除や市場免除を設けない。稼働後にgenesis originを付ける追加経路、特別なfork経済分類を設けない。

coinbase CはMiner用POSITION購入50%、LP用POSITION購入20%、MISAKA永久LP20%、PanelMISAKA5%、BFT MISAKA5%。整数残差は規定式に従う。T13系新規Genesisの[継続運転・復旧予算](rfc/0016-position-market-and-rewards.md#low-participation)（2027-01-01 正式採択・未発効）では、このBFT枠の内数として通常coinbase総額の最大2%を充てる。追加発行やBFT権限の拡大は行わない。T13新規Genesisの[通常売買手数料](rfc/0016-position-market-and-rewards.md#developer-fee)は利用者が発注した買い・売りの各約定総額の5%。採掘報酬による内部購入、永久LP追加、報酬配布、プロトコルによる自動再投資からは登録者・開発者へ配分しない。BFT追加時に開発者と受取先を確認したモデルでは4%を消却し、1%を開発者へ配分する。初期モデルと配分指定のないモデルは5%を消却する。登録だけでは受給権を生じない。旧契約は受付時の規則で精算する。[RFC-0016](rfc/0016-position-market-and-rewards.md)。

## 5. 停止・廃止・個人責任

testnet-12 の新規公開契約では全モデルの停止・解除に用途別のBFT定足数を要求する。個別Claimの成功保留・未成功終端・反証裁定は元のCourt契約に従う。旧burn-pause契約の履歴では、正規解除には登録者の認証又は専用BFT承認と、所定の解除burnを要する。creator不在のgenesisの解除は専用BFT経路を用いる。

MainnetではBFTの停止権を対象モデルの新規受付停止に限定する。T12の解除、BMR1の廃止決議、PQ専用暗号更新は対象profile限定で扱う。既受理契約の原期限・資産・責任と過去の正規決定は元規則で再生する。

BMR1適用契約の恒久廃止は対象のactual reserve、登録責任lot、MINING lot、未確定mining報酬を規定scopeで100%burn/失効する。全Panel検証lotと正当な検証報酬を一括没収しない。個人不正はCourtで別に扱い、実回収MISAKAの40%を有資格の発見・立証者合計へ、残りをburnする。二重配分・自己slash報酬を認めない。[RFC-0012](rfc/0012-bonds-budgets-and-slashing.md)、[RFC-0017](rfc/0017-model-stop-and-retirement.md)。

## 6. claimから台帳へ

claim Final、公開異議期間の満了、正規Ticket当選、受賞block受理、報酬決済を区別する。元claimの全関係、元期限、資料取得・包含、正直参加者、選出前固定を明示する。BFT YESや未告発を公開Courtを経た成功Finalの代替にしない。[RFC-0008](rfc/0008-g14-panel-and-verification.md)、[RFC-0009](rfc/0009-court-and-claim-final.md)、[RFC-0011](rfc/0011-gate-c-and-consensus-credit.md)、[RFC-0015](rfc/0015-dag-blocks-and-settlement.md)。

## 7. 仕事・資源・保存

一つの仕事からのTicket・用途別credit・支払は一回だけ。認証前の成功効果、別aliasの二重仕事、未回収slashからの報酬を認めない。共通搬送容量、保護Court容量、bond予算、RAM/disk/資料保持を有限にする。

pruningでは未解決責任・未消費権利・資料義務・reorg範囲・署名/曝露journalを保持する。固定資料へのID付加や全trace書込みをLLM費用下界と同一視しない。[RFC-0006](rfc/0006-tb1-randomness-and-release.md)、[RFC-0010](rfc/0010-materials-and-funded-delivery.md)、[RFC-0014](rfc/0014-exec-schedule-and-capacity.md)、[RFC-0018](rfc/0018-storage-pruning-and-ibd.md)。

## 8. 提案・延期・不採用

MWA1の共通meter・仕事比例原資・EXEC量と600秒frontier目標は提案であり、文書整理では採択へ昇格させない。新認証state root形式も提案のまま。画像・動画採掘、モデル改善はmainnet後へ延期・当面無効。PALW汎用VMとkernelのみの自動モデル採用は使用しない。

## 9. 文書と移行

新規設計の規範入口は本書と[20本のRFC](rfc/README.md)。RFCは数式・形式・状態遷移・制約・受入条件の正本、ADRは背景・選択・理由・代替案・帰結の正本とする。spec/designはcodec・技術補助、evidence/auditは記録とする。旧文書の記述が本書と衝突する範囲は新規profileに適用しない。

旧71RFC・235ADR本文の履歴・複製をこのdocsへ残さない。[RFC対応表](rfc/MAPPING.md)と[ADR対応表](adr/MAPPING.md)は参照解決だけに用いる。既存wire tag・署名domain・DB版・claim IDの変更はこの再編に含まれない。

既受理claimの署名・元期限・責任は受付時規則を維持する。設計変更は実装・検証・公開有効化と別に管理し、具体的なactivationは対象ネットワークで明示する。[RFC-0020](rfc/0020-devnet-release-and-migration.md)。

## Mainnet初回の署名境界（2026-12-20）

[RFC-0001 §10.5.1](rfc/0001-principles-and-governance.md#evm-falcon-512)に従い、次版の通常Account／EVM支出にFalcon-padded-512を固定する。native UTXOはML-DSA-87、高保護操作と独立復旧は元の要件を維持する。既存profileと過去の検証を変更しない。
