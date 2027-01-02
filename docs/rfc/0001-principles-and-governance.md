# RFC-0001 — 設計原則・Testnet12耐量子認可・BFT暗号更新

- 文書日付：2026-12-14（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0001](../adr/0001-principles-and-authority.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- §10・§11は2026-12-14改訂。T12の公開条件を定める。実装完了・実測合格・公開発効を宣言しない。

2026-12-28追記。§11.7.2と§11.8.1はT13新規Genesis系の追加設計。T12の発効範囲とMainnetのBFT権限を変更しない。

**Testnet12 PQの読み順：** §10「全アドレスのPQ認可」→§11「BFT暗号更新・緊急復旧」→付録A「添付コードの実装差分」。削除・安定・移行条件は[RFC-0020 §11・§12](0020-devnet-release-and-migration.md)。

## 1. 目的と適用単位

MISAKAは、指定モデルの有用な推論をPALWの仕事として扱い、実行検証、合意資格、ブロック生成、決済を接続する。モデル名や回答の一致だけで仕事量と費用を保証しない。設計全体は、固定モデル・入力・実行規則に対する出力を、その推論を実行して初めて得られるという前提に従う。[LLM出力の計算上の一方性](../PRINCIPLES.md#llm出力の計算上の一方性)

MUSTは当該profileを採用する実装の必須条件、MUST NOTは禁止条件である。採択、実装、検証、公開有効化は別の判断とする。文書番号、文書日付、BFTモデル採用票からネットワークのactivationを推定しない。

新規採掘はFOW1、用途別乱数はTB1を設計の中心とする。既に正規受理されたclaimは受付時のfamily・policy・署名・元期限で処理し、新番号への整理を理由に意味を変更しない。

## 2. 計算検証と暗号の境界

LLM・モデル計算の正しさを示す暗号学的validity proofは使用しない。ZK、SNARK/STARK、zkVM/zkML、PCSベースのsuccinct argument、GKRを使う計算validity argument、再帰証明・proof aggregationを採用経路に置かない。

ハッシュ、デジタル署名、Merkle commitment/opening、認証された乱数生成は、同一性・作成者・乱数のために使用する。commitmentが一致することを、全計算の正しさや必要計算費用の証明として扱わない。

検証は完全再実行、明示した範囲の確率的検査、公開証拠による局所化、決定論的Court、bondによる損失制限と個別slashで行う。部分検査の検出率を全体の無条件保証にしない。

## 3. 役割と権限

| 役割 | 責務 | その役割だけでは決めないもの |
| --- | --- | --- |
| Miner / Studio | 固定入力の実行、claim署名、資料・責任の提供 | 自分のclaimの合意資格 |
| G14 Panel | 選出義務に対する独立完全再実行、承認又は反証 | 全Nodeのfork choice、他人の資産没収 |
| 公開検証者 | 元claimへの適格notice、資料要求、局所反証 | 無根拠な有罪判定 |
| Node / Court | 同一性・署名・有界局所関係・状態遷移の検査 | 未取得モデルの全体再実行をしたという主張 |
| 選出外の監視者 | 公開資料の独立再実行、資料要求、個別反証 | BFTモデル採用 |
| TB1 holder | 秘密準備・保持・規定時点での公開 | 台帳finality・任意の再抽選 |
| MainnetモデルBFT | 新規モデルの採否と対象モデルの停止 | PALWの運転・復旧、再認可、個別裁定、規則変更、資産処分、fork choice、reorg veto |

署名domain・権限・bondを各役割に結合する。選出1席、実際の監視者数、Node数、BFT定足数を個別に記録する。

<a id="palw-independence"></a>
### 3.1 MainnetのBFT権限と障害時の動作

[原則](../PRINCIPLES.md#palw-independence)に従い、新規モデル追加と停止の2用途だけを許可する。未定義の用途、用途混同、他profileからの票の再利用を拒否する。委員資格と過去の票は決定の検証に必要な時点の台帳から復元する。§11のT12専用authorityはMainnetの権限表から除外する。

モデル管理サービスの停止・定足数喪失時もNodeは保存済み認可を検証し、独立したPALW workerを起動する。モデル管理RPC、委員鍵、稼働確認、委員報酬請求を起動・提出・決済の前提にしない。兼務者のTB1・Panel資格と鍵は別に照合する。未決の管理提案は元期限で処理し、既存の有効な停止は維持する。

## 4. 成功条件の分離

`ModelRegistered`、`BftApproved`、`ClaimAccepted`、`ClaimFinal`、`TicketWon`、`AwardAccepted`、`Settled`を別に保持する。claim Finalは台帳の決済確定ではない。Finalだけからcredit、受賞、支払いを作らない。

適格反証・失効・未解決資料case・依存取消は同一batchの成功効果に優先する。資料を取れないことを計算不正と断定せず、検証が成立しなければ成功を認めない。未解決責任を保ったまま、依存しない他claimは進められる設計にする。

一人の正直Panelという仮定は、対象claimを実際に検証し、資料を取得し、元期限内に反証を包含・処理できる能動的参加者を意味する。ネットワークのどこかに一人いるというだけでは足りない。公開監視、TB1、BFTの故障前提は別に記述する。

## 5. 全モデルに共通する方針

モデル追加の認可はBFTのYES定足数のみとする。kernel対応や自動解析のPASSは技術互換情報であり、自動採用、timeoutによる採用、投票を省略する採用経路にしない。

全モデルは係数1.0、一意なPOSITION市場、同じモデル管理・停止規則を使う。genesisの初期manifestは起動状態であり、稼働後に追加する第三の経路ではない。genesisもBFT管理の対象とし、差は正規creatorが存在しない点だけとする。forkを名乗るモデルにも特別な経済分類や管理免除を与えない。

BFT承認は採用判断である。G-COLL/G-COST/G-USEのUNKNOWNを証明済みPASSへ変更しない。未知kernel、壊れたcodec、未定義の数値意味、個別claimの不正をYESで免除しない。

公式Miner・Panel・計算Validatorは[RFC-0002](0002-tensor-ir-kernels-and-runtime.md)の共通ランタイムを基準にする。独自実装の使用は許し、規範違反の責任は署名者が負う。計算を省略できるモデル固有の経路には[RFC-0007](0007-bft-model-admission.md)の将来世代のルール更新で対応し、旧規則に適合した計算を後から個人不正へ変えない。

## 6. 金銭と仕事の保存

同一仕事・用途・権利を一度だけ計上する。市場原資、役務原資、bond、未発行予約、実際に回収したslash、既発行通貨を分ける。全体発行枠、model枠、個別bond予算を同時に満たす。

MOE3の共通coinbase配分は50/20/20/5/5。Courtの個別slashは実回収額から40%を有資格の発見・立証者へ、残差をburnする。BFT恒久廃止の100%burnとは混ぜない。正しい高速計算そのものを算術詐欺としてslashしない。

## 7. 不採用・延期の範囲

| 対象 | 扱い |
| --- | --- |
| PALW汎用VM、PALW-BVM/GVM | 不採用。既知のTIR primitiveと版付きkernelを使う |
| kernel判定だけでのモデル自動追加 | 廃止。BFT採用だけを新規入口にする |
| Panel=0による成功確定 | 新規の標準経路にしない。G14 Panel承認と公開Court条件を維持 |
| 画像・動画の採掘、モデル改善protocol | mainnet後へ延期・当面無効。共通のtext実行部品は利用できる |
| 年次forkだけの1.0昇格、追加モデル0.3、core市場免除 | 新経済には適用しない |
| 後付けID、receiptの非衝突性によるLLM費用保証 | 採掘費用の根拠にしない |
| HFの定期取得認定を採用の自動条件とする制度 | 使用しない。固定artifact同一性とclaim資料契約は必要 |

延期対象はmainnet開始だけでは有効にならない。新しい採択と実装・検証・有効化判断を要する。既存モデルを改善重みで上書きせず、変更した重みは新しい不変instanceとしてBFT提案する。

## 8. 文書の管理

現行RFCはこの20本だけとする。RFC-v1/RFC-v2の並行体系、旧RFC本文のarchive、同じ本文の複製は作らない。旧71ファイルとの対応は小さな対応表で示す。

この再編はwire tag、domain bytes、旧enum、既存claim ID、DB schema番号の改番ではない。コード中の歴史的識別子を文書番号と一括置換しない。ADRも0001〜0020の20本へ統合し、対応するRFCと同じ番号にする。RFCは設計、ADRは判断理由を正本とする。旧235本文のarchiveは作らず、旧参照は完全pathの対応表で解決する。

新しい意味変更は本書の原則に照らして対象RFCとADRへ明記する。今回ユーザーが指示した20本化とBFT一本化について追加の再承認は要求しない。詳細な実装記録は設計本文へ混ぜない。

## 9. ネットワークと基盤identity

MISAKAはupstream Kaspaと別networkとして、genesis、network ID、handshake、address prefix、既定port、seedを識別する。公開・testnet・devnetも別identity・データ領域・署名scopeを持つ。tokenの名称変更をaddress prefixやwire domainの変更へ読み替えない。

native UTXO署名の基盤profileはML-DSA-87 P2PKHを用いる。public keyは2592 bytes、signatureは4627 bytes。署名contextは`kaspa-pq-v2/tx/mldsa87`、sighash domainは`kaspa-pq-v2/sighash/mldsa87`。address payloadは`kaspa-pq-v2/address/mldsa87`を鍵domainとするBLAKE2b-512の64 bytesで、支出側も同じ導出を使う。長さ・型・canonical push・script上界は重い署名検査の前に確認する。既存tagの値はこの文書改番で変更しない。

### 9.1 耐量子性修正で固定するアドレスと鍵生成

2026-12-03のユーザー指定により、既存の鍵・アドレス導出を固定する。`wallet/keys/src/kaspa_pq.rs` のseed導出、domain、network/account/change/indexの符号化、公開鍵から上記64-byte payloadへのhash、既存version/prefix/codecを変更しない。UTXO commitmentの新方式はアドレス・署名対象・財布の鍵導出には適用しない。

新しいmnemonicの乱数生成はCSPRNGから32 bytesを得る24語だけとする。12語指定は生成・storageの変更より前に拒否する。既存12語のparse・import・復元とpassphrase処理は維持し、同じ入力から同じ鍵・アドレスを返す。既存12語をKDFで引き伸ばしても元エントロピーは増えないため、256-bitの元エントロピーへ移行する場合は独立した新規乱数と通常送金を用いる。復元APIは利用者提供のentropyの質を認定しない。

### 9.2 保護範囲と強度の主張

2026-12-04の設計決定により、ローンチ用profileではEVM預入LMC・POSITIONを含むECDSA例外を撤回する。新規認可は本RFC §10および[RFC-0015 §9.1](0015-dag-blocks-and-settlement.md)に従う。旧規則で受理したブロックは元の規則で検証する。

主要署名はML-DSA-87、TB1の秘密通信はRFC-0006のML-KEM-768・ML-DSA-87・AES-256-GCMを使用する。新規鍵生成は256-bitの元エントロピーを最低条件とし、量子探索による余裕を考慮する。一般P2P通信の秘匿はこの主張に含めない。

ML-DSA-87のNIST Security Category 5、ML-KEM-768のCategory 3、512-bit hashの出力幅は異なる尺度である。全部品へ同じ量子bit強度を付けない。UTXOはRFC-0018の要素写像・lane構成・最終hashを通した評価を要し、TB1の合成評価はRFC-0006 §11.2の未完条件を維持する。旧12語、旧UTXO方式を含む履歴、未発効presetまで「256-bit量子安全性確認済み」としない。

### 9.3 その他の基盤identity

consensusのblock/transaction/Merkle identityは対象networkが固定したHash64型で扱い、32-byteのEVM値、Ticket又は別suiteの値へ暗黙truncateしない。UTXO commitmentは専用の64-byte型で、RPC/SDKでも幅を保持する。基盤native署名profileを、TB1などが明示している別用途suiteへ自動置換しない。EVMの署名domainはRFC-0015で分離する。

genesisのnative premine総額は各networkで10,000,000,000 BILIに固定し、複数のwallet・bootstrap用途・運用者への割当はその内訳とする。bond登録や市場virtual reserveを追加の通貨mintにしない。通貨表示の旧MSKラベルは別assetを意味せず、base unitと既存署名額を改名で変更しない。

詳細な基盤encodingは[暗号仕様](../spec/pq/kaspa-pq-spec.md)と[PQ設計](../design/pq/kaspa-pq-design-mldsa87.md)へ型単位で結び付ける。これらの旧記述と競合する場合は本節の現行profileと明示的なnetwork migrationを優先し、同一台帳の意味を黙って変更しない。

<a id="network-profile"></a>
### 9.4 配布バイナリと網固有の設定（P0・Mainnet初回必須）

公式ノードと各workerは、配布対象（実行物・OS・CPU・ABI）ごとに同じバイナリを3網で使う。網別の再ビルドを必要としない。起動時に一つの網を選び、network ID・chain ID、genesis、署名ドメイン、接続先、データ領域、適用可能な規則ID・Fence・合意パラメータを版付き設定から解決する。異なる網の鍵・署名履歴・DBを混用しない。識別の不一致や公開網での隔離用時計・任意の試験値の指定は起動時に拒否する。

選択台帳における発効と受付時契約から、共通の処理に渡す規則を決める。新規受付と旧契約の精算・履歴再生を区別する。網名、ビルド機能やローカル設定で、契約の選択、資格、署名検証、期限、合意順や会計を上書きしない。起動設定に署名・送信・配備の権限はない。[3網の受入試験](0020-devnet-release-and-migration.md#palw-network-parity)で未発効、境界、発効後と再編時を検査する。

## 10. Testnet12 PQの共通耐量子認可

### 10.1 適用範囲・現在地・優先関係

2026-12-14改訂。§10・§11はTestnet12の既存履歴に対する新規認可の公開条件である。専用の発効条件はRFC-0020 §12.7に従う。PQ-I01〜07とPQ-01〜17を全件必須とし、T13移行を前提にしない。発効前までの履歴を元規則で再生し、署名済み契約・反証権・期限・責任を保持する。旧署名による新規の権限取得を境界後に許さない。

2026-12-04のローンチ方針を本節へ統合する。通常ML-DSA-87、独立復旧SLH-DSA-SHAKE-256s、両署名を要求する操作、既存nativeアドレス導出の固定を継承する。方式選択と更新は本RFC、EVMの実行・原資保存はRFC-0015、保存・IBDはRFC-0018、削除と移行判定はRFC-0020を正本とする。20本とは別のRFC体系を作らない。

添付版には共通PQ検証器、鍵世代台帳、PQ EVM envelopeと受付、限定的な緊急停止がある。一方、公開presetのEVM PQ発効値、Testnet12 PQ preset、汎用方式更新、停止後の復旧搬送は完成を確認できない。実装の証拠と不足は付録Aに記録する。**「PQ設計がある」「実装部品がある」「全経路が動く」「公開済み」を別々に判定する。**

### 10.2 保証する認可と暗号の用途

| 用途 | Testnet12 PQ初期方式・規則 | 境界 |
| --- | --- | --- |
| 通常送金・Miner/Panel/Courtの日常署名 | ML-DSA-87 | 用途別domain、対象、世代、元契約を結合 |
| 高保護口座、通常の鍵・policy交換、重要BFT決議 | ML-DSA-87 **AND** SLH-DSA-SHAKE-256s | 同じ本文へ独立鍵で両署名。OR受付や任意の片署名への格下げは禁止 |
| 独立復旧・方式の緊急停止 | 事前登録SLH-DSA-SHAKE-256s | §11の限定遷移にだけ使う |
| TB1秘密通信 | ML-KEM-768、AES-256-GCM、用途別PQ認証 | KEMは署名と別用途。新sessionのsuiteと旧sessionの完結を分離 |
| native所有者・block/tx identity | 既存の完全長Hash64と固定導出 | 本改訂でアドレス、domain、鍵派生を暗黙変更しない |
| UTXO commitment | RFC-0018の版付き要素写像 | V2の実装存在とnetworkでの発効を分ける |
| EVM内部番号・ABI値 | 20-byte番号、既存32-byte値 | 短い番号だけを所有権証明にしない。下位hashの安全性は別評価 |

ML-DSA-87の公開鍵は2,592 B、署名は4,627 B。SLH-DSA-SHAKE-256sの公開鍵は64 B、署名は29,792 B。両署名は34,419 Bであり、公開鍵や取引本文は別に加算する。方式・パラメータの根拠は[FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)と[FIPS 205](https://doi.org/10.6028/NIST.FIPS.205)、KEMは[FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)による。

NISTのsecurity category、元エントロピー、hash出力幅、システム全体の安全性を同じ数字で表現しない。PQ方式の採用だけで「全体が量子256-bit」「将来も破られない」としない。独立した格子系とハッシュ系を併用しても、同じ端末の侵害、共通ライブラリ、CSPRNG、共通digest、SHAKE等の共通要素は別の故障原因として残る。

### 10.3 アドレス・所有者・policy世代

1. nativeの既存鍵派生、64-byte address payload、network/account/change/index、codec、version、prefixは§9.1のまま保持する。鍵を交換しても既存所有者IDと資産の同一性を変えない。
2. EVMの20-byte値は内部の所在を表す番号とする。認可は完全長owner ID、選択枝のAccountPolicy、suite、鍵commitment、account世代で行う。20-byte値に一致する別鍵を提示しても所有者になれない。
3. 対応表はowner→内部番号と内部番号→ownerを整合させる。旧EOA、既存残高、未決注文・返金、contract、予約済みCREATE/CREATE2、precompile、他ownerの占有を検査する。衝突した新規登録は拒否し、既存行を上書きしない。
4. account世代、暗号policy世代、BFT roster世代は別フィールドとする。nonceは用途別で、owner世代更新をnonce再利用の許可にしない。
5. AccountPolicyの次版はowner、account generation、通常署名suite集合とAND条件、公開鍵commitment、事前復旧資格、許可する復旧先policy、状態、nonceを認証状態へ持つ。既存AccountPolicy v1は当時の固定鍵長・認可で読む。
6. 未登録の旧ownerへ、方式破綻後に新しい復旧鍵を後付け登録してはならない。安全な後継suiteの新規owner作成に別address/登録codecが必要なら、配布済みの版を明示的に有効化する。旧方式による初回所有証明を必要とする経路は、その方式の停止中は閉じる。

### 10.4 鍵生成・登録・交換

新規walletはCSPRNGの256-bit以上の元エントロピーを使う。ML鍵と復旧SLH鍵は独立した乱数から生成・保管し、同じ秘密seedを使い回さない。既存12語walletの復元と同一アドレスは維持するが、復元できることを新規24語と同じ元エントロピーの証明にしない。標準wallet/SDKは復旧資格の登録・backup・世代照会まで提供する。

| 操作 | 認可・効果 |
| --- | --- |
| AUTH_REGISTER | 正規の初期所有資格と新鍵の所持を検査し、初期policyを一度だけ登録。復旧資格も確定 |
| AUTH_ROTATE | 現在policyの両署名と新鍵の所持証明を別domainで検証。同じownerの世代を1だけ進める |
| AUTH_POLICY_UPDATE / AUTH_UPGRADE | 許可されたACTIVE suiteと現在policyによる両署名が必要。取引自身の指定で検証方式を選ばない |
| AUTH_FREEZE | 事前に定めた主体・条件で対象認可を止める。資産移転・所有者の変更はしない |
| AUTH_RECOVER | 障害前の復旧資格、元owner/世代、許可された後継policy、新鍵所持、専用nonceを検査。後継policyへ移す |

登録後は旧鍵だけによる従来script、代理実行、未更新session等の迂回を閉じる。鍵変更と費用消費とnonce更新を原子的に保存する。鍵交換は暗号方式変更ではなく、同じ破綻方式の新しい鍵だけを作っても支出を再開しない。

既存LMCAUTH1、LMCUTXO1、LMC-EVM1のbytesとdomainは履歴互換のため固定する。suite ID等を追加する次版には別のcodec・署名domain・schemaを割り当てる。既存の固定長字段の途中へ情報を差し込まない。

### 10.5 EVMのPQ-only実行境界

T12 PQでは、外部利用者が操作するすべてのEVM口座の認可を共通PQ台帳へ結ぶ。旧Ethereum EOA署名、secp256k1 session、ECDSA permit、旧meta-transaction、ECDSAによる代理権付与を新規認可として受け付けない。EOAの認可を含む未知のtyped transactionや将来追加の委任方式も、明示的なPQ実装・採択がなければ拒否する。

PQ envelopeはgenesis/network、chain ID、codec、crypto policy世代、owner、account世代、suite、sender、宛先またはcreate、nonce、額、calldata、gas上限・単価・priority fee、失効DAAへ署名を結合する。canonical encoding、長さ上界、余剰bytes、未知suite、nonce、expiryを重い検証の前に検査する。送信者のPQ署名を検査した後でのみEVMのcallerを設定する。

次の入口は同じ選択枝の認可規則を使用する。

| 入口・効果 | 必須検査 |
| --- | --- |
| RPC / mempool / P2P / block body / execution / IBD | 旧署名拒否、suite有効性、owner/世代、正規本文、適用境界 |
| native入金・EVM出金・払い戻し | 元原資、reserve、一回消費、PQ受取資格、資産保存 |
| CALL / DELEGATECALL / CREATE / CREATE2 | 管理者、実行codeと委任先、番号占有、許可する資産操作 |
| allowance / permit / ERC-1271 / session / relay | 最後に権限を与える署名もPQ。世代・額・用途・期限・失効へ束縛 |
| coinbase / priority fee / tip / market払出し・拒否返金 | 正のtipの最終受取先が無資格のときは該当候補を含むブロック全体を拒否する。旧注文の精算完了を発効条件とする。未移行資産は凍結保全する |
| bridge / multisig / custodian | 出金・管理者変更・upgrade等の全権限をPQ化。外部chainの暗号安全性は別 |

**任意bytecodeを動かしながら、全アプリが使う認証を一般的にPQと断定してはならない。** ECRECOVER停止だけでは自作ECDSA検証や別の管理者経路を除去できない。T12 PQで「EVM全アドレスをPQ-only」とするため、初期profileは資産・注文・NFT・独自token・管理権限を扱う実行を、PQ認可だけを使うと審査した固定code集合へ限定する。LMC/POSITIONだけを保護した状態で、全アプリ対応済みとはしない。

許可台帳はconstructor/初期化、runtime code、管理者policy、proxy実装、delegate先、upgrade条件を結合する。変更可能proxy、任意delegate先、未審査の資産contractは有効化しない。CALL/CREATE経由の到達も検査する。未審査コードによる合意上の永続状態更新、認可台帳・資産・注文・token・管理権限への到達は既定で拒否する。残す試験用途はeth_call等の非永続simulation、又は資産・認可状態から完全に分離した環境に限る。未知の呼出先を「経済操作ではない」と推測して許可しない。

EVMの既存code hashは内部互換用として保持できるが、T12 PQの認可用code台帳には正規bytecode全体・長さ・domainを直接入力した完全長commitmentも保存する。32-byte hashを512-bitへ再hashするだけで失われた強度を回復したとしない。EVM state root、trie、storage key等の既存32-byte構造は別途評価し、全体強度の主張に残る制限を記載する。

旧SELFDESTRUCTの強制移転、未登録宛の残高付きCREATE、旧ECDSAセッションの実行を閉じる。ABIやSolidityのうち維持する範囲と、PQ wallet/SDKを必要とする署名・送信・認証の範囲を公開する。標準Ethereum walletで変更なしに署名できるとは案内しない。

**2027-01-02 適用境界**　Testnet12.1以降の新規Genesisでは[市場のnative限定規則](0016-position-market-and-rewards.md#native-only-genesis)が優先する。以下のEVM口座・EVMアドレス占有検査・EVM署名は旧契約専用とする。native側の認可・担保・独立復旧条件は維持する。

<a id="evm-falcon-512"></a>
#### 10.5.1 用途別の固定署名（採択済み・未実装・未発効）

通常署名は、**native UTXOではML-DSA-87、Account／EVMではFalcon-padded-512** に固定する。ユーザー選択型のAQSは不採用とする。ウォレットは操作の用途から署名方式を一意に決定する。鍵の交換は同じ方式で行う。§11のBFT決定はネットワークの方式更新・停止・復旧のために使用し、利用者向けの方式一覧を追加する権限を与えない。

<a id="t13-native-market-auth"></a>
**T13の市場における用語と認可（2026-12-29 採択・未発効）**　[Native Account](0016-position-market-and-rewards.md#t13-native-market)は所有者別の市場状態を指す。この節のFalcon対象である通常Account／EVMの署名入口とは区別する。native UTXOを用いる通常の市場注文・変更・取消・POSITION移転ではML-DSA-87を使う。正規の先頭支払入力の所有者、公開鍵から導く完全長payload、全体署名、操作の権限・nonce・期限を既存の規則で検証する。Native Accountという名称だけでFalcon署名やその登録を追加しない。逆に通常Account／EVM操作をnative注文に読み替えてFalcon要件を外すことも認めない。

[採掘POSITIONの直接付与](0016-position-market-and-rewards.md#t13-wallet-award)は既に認可された原契約の合意上の精算で、受取人の新たな支出署名を要求しない。受領後の通常注文には本人の正規の支払入力と手数料原資が必要である。受領だけでLMC手数料の原資や支出権限を補わない。一つの受取先を使うことは、採掘・役務の署名鍵、復旧鍵、高保護操作の複数認証を一本化する根拠にならない。

次版のEVM通常口座からの送金・売買・コントラクト呼出しには、Falcon-512の固定長形式 **Falcon-padded-512** を使用する。公開鍵897 B、署名666 Bに固定する。可変長Falcon-512、別の符号化、別の前処理を同じsuiteで受理しない。[RFC-0015 §9.2](0015-dag-blocks-and-settlement.md#evm-falcon-envelope)で取引形式と受付境界を定める。

- §10.2の通常署名のうち、変更するのは上記のEVM認可だけとする。native支出、PALW、BFT、TB1、復旧資格を維持する。高保護口座は引き続きML-DSA-87とSLH-DSA-SHAKE-256sの両署名を要する。Falcon単独で保護を解除したり、既存の管理・代理・出金条件を迂回したりできない。
- 発効前に通常口座の所有者が専用のFalcon鍵を登録できる準備期間を設ける。登録・交換は既存の鍵管理用両署名と新鍵の所持署名を要求する。署名対象にnetwork、genesis、chain ID、完全長owner、内部番号、現口座世代、対象policyとsuite、旧登録の識別子、次の鍵世代、新公開鍵、期限を含める。用途別domainを分け、初回は空の旧登録と世代0、交換は現登録に対する世代+1だけを認める。旧世代への巻戻しや通番の再利用を拒否する。
- 選択枝で検証した登録に鍵を結合する。owner・既存アドレス・残高・取引nonceは引き継ぐ。口座世代変更、復旧、失効時は旧結合からの新規支出を停止する。未登録者には正規の鍵登録・復旧経路を残す。未登録や緊急停止を理由に旧署名へ自動復帰しない。
- §11の暗号更新専用決定で用途、suite、実装・試験ベクトル、資源上限、登録開始と取引切替の境界を固定する。ウォレットの乱数・秘密鍵保護、署名後の自己検証、異なる実装間の一致、方式停止と復旧を確認してからFenceで発効する。公開網の発効DAAは未設定。

#### 10.5.2 鍵更新時のUTXO

| 出力の支出条件 | 鍵変更時の扱い |
| --- | --- |
| 所有者参照型 | 所有者参照型の出力は安定した完全長owner IDと用途を参照する。支出時に正規の選択枝から現行の認可鍵を解決する。鍵交換でoutpoint、額、アドレス、満期、担保・返金条件を変更しない。 |
| 公開鍵・方式を直接指定した旧出力 | 台帳の鍵交換だけでは支出条件は変わらない。旧方式が安全かつ有効な期間に元scriptを満たし、同じ所有者の参照型出力へ原子的に移す。元の拘束を保存できない出力は対象外。 |

旧出力の移行では、入力合計と移行先合計の差を署名済み上限内の手数料に限定する。第三者送金・任意callを混在させない。旧入力消費と新出力生成は両方成立または両方不成立とし、再編時も一緒に戻す。破綻後は元契約に独立した復旧経路がある場合だけそれを使う。旧鍵だけの出力に事後的な所有権を付与しない。ウォレットは鍵更新前に、そのまま利用できる額、移行が必要な額、移行不能な額を区別して表示する。

### 10.6 旧EVM資産と未決権利の移行

切替前の認証された選択枝で、EOA残高、native預入、出金、reserve、allowance、注文、LP/POSITION、NFT/独自token、管理者・proxy権限、session、nonce、未払いを全数棚卸しする。合計だけでなくowner単位・資産単位の対応をcommitする。

健全と扱う旧方式の移行受付窓では、旧ownerの有効な認可と新PQ鍵の所持を同じ移行本文に結び、chain・source outpoint/権利ID・受取PQ owner・nonce・期限を検査する。移行対応は、切替前に認証されたcommitmentへ固定する。旧方式の破綻後の単独署名を移行権原として受け付けない。

未移行資産は識別可能なまま保全・凍結する。無断のburn、運営/BFTによる再割当、未署名の代替owner、同じ原資の境界前後の両方での二重払出しを禁止する。元契約の旧読取・精算と境界後の新規認可を混ぜない。未決権利の履行に必要なreaderの扱いはRFC-0020 §11・§12による。

[事前移行と親目録V1](proposals/RFC-T12-PQ-Precut-Inventory-V1.ja.md)を隔離用に採択する。発効前の旧権利行使と新鍵所持は、同一の権利・基準点・世代・nonce・原期限を含む本文に別用途で署名する。発効時の選択枝で再照合できた同意だけを使う。実在と原額を確認した権利のうち同意が成立しないものは元の権利者のまま凍結保全する。台帳資料自体の欠落を同意なしや残高ゼロに読み替えない。

## 11. BFT承認による暗号方式の切替

### 11.1 権限と実装単位

モデルBFT（MAD2）の共通参加者、roster、署名journal、証拠受付、可逆な決定台帳を再利用し、暗号更新専用のauthorityとdomainを追加する。モデル採用票・停止票を暗号更新票として転用しない。別のDNS/BFT finalityを作らず、DAG選択・reorg veto・個人資産の没収を権限に含めない。

投票できるのは、バイナリへ事前に実装され、codec・検証上限・test vector・失敗条件が固定されたPQ suiteだけとする。BFT票で任意コードや未実装の暗号を取り込まない。新primitiveは実装・配布・互換検査の後で有効化する。未対応Nodeは型付きUnsupportedCryptoPolicyで停止し、旧方式へfallbackしない。

| 構造 | 必須項目 |
| --- | --- |
| SuiteDescriptor | 不変suite ID、用途、算法とparameter set、codec/domain/prehash、鍵/署名長上界、検証上界、test-vector digest、resource policy、依存hash・KEM等 |
| CryptoPolicy | 世代、用途別許可suiteとAND条件、suite状態、各受付境界、前世代hash、決定証明、緊急plan hash |
| AccountPolicy | §10.3のowner・鍵世代・通常/復旧資格・nonce |
| CryptoDecision | network/genesis、専用operation、proposal ID、from/to世代、policy/descriptor hash、凍結roster root/世代、元親/前提state、期間、発効DAA、vote結果 |
| SignatureJournal | network、operation、proposal競合scope、世代、投票bytes、送信状況、二重署名lock |

署名対象のpolicy/descriptor hashは、不変の正規payloadから計算し、決定証明・署名bytes・その後の状態を含めない。証明は別recordでpayload hashへ結合する。policyが自分を認証する証明のhashを含む循環を作らない。

suite ID・wire tag・DB tableは再利用しない。数値割当は既存registryとの衝突検査後に固定し、未割当値は拒否する。prehash/contextの変更も別suite版とする。algorithm名が同じというだけで異なる符号化を互換としない。

### 11.2 用途ごとの消費側をすべて接続する

登録・署名生成・署名検証・cache・保存・復元の全体を同じpolicyへ接続する。対象はnative支出、EVM envelope、BFT、Miner、G14、GC2、Court、TB1認証/VSS/Ready/release、wallet/SDK/CLI、P2P認証、運用署名を含む。現在のpq_normal_activeだけで全用途が停止したとは扱わない。

署名cacheのkeyには検証方式、domain、鍵commitment、account/crypto/roster世代、適用stateまたは同値な認証contextを含める。親枝やpolicyが違う成功cacheを流用しない。KEM切替は秘密channelの新sessionから適用し、既知share・VSS・freezeの元契約を勝手に付け替えない。

### 11.3 定足数・投票・決定

n = 3f + 1、f ≥ 1、q = 2f + 1とする。4席なら3席、7席なら5席である。投票前に適格roster、両鍵commitment、世代、対象proposalを凍結する。投票中の除外・復帰・閾値変更は禁止する。

初期の通常BFT認可はML-DSA-87 AND SLH-DSA-SHAKE-256sとする。後続世代は、更新前のACTIVEなgovernance policyが指定する独立した健全suiteのAND条件で認証する。同じq席それぞれが同一本文に必要な全署名を行う。別々の席集合で得たq票を単純に足さない。異なる適格席だけを数え、重複、roster外、古い世代、同じ前世代に対する矛盾票、別用途・別networkの票を拒否する。停止した方式を将来の通常更新の必須資格へ無条件に戻さない。

初期登録と委員世代交代では、席ID・operator・各鍵の所持証明を結合し、必要な独立鍵の重複を検査する。現在policyの必要方式が停止した場合、通常更新を通さず§11.5の事前固定した限定遷移だけを使う。署名journalは競合scopeをnetwork/用途/前世代/次世代へ結び、別forkへ相反する計画を再署名しない。

決定は選択枝の正規台帳で一度だけ受理する。承認証明、方式descriptor、移行契約、資源policy、発効DAAは同じproposalへ結合する。承認済み表示やq個のオンライン報告だけでは有効化しない。投票期限切れ、NO、前提state不一致、告知不足を型付きの未発効終端にする。

### 11.4 通常切替の状態と時計

| suite状態 | 新規登録 | 通常認可 | 移行・復旧 | 履歴検証 |
| --- | --- | --- | --- | --- |
| REGISTERED | 不可 | 不可 | 試験のみ | 元契約が参照する場合のみ |
| ACTIVE | 許可 | 許可 | 許可 | 必須 |
| DEPRECATED | 不可 | 既登録policyの指定範囲 | 明示された後継へ | 必須 |
| MIGRATION | 不可 | 固定spend_until以前の許可範囲だけ | 固定窓の正規移行だけ | 必須 |
| FROZEN | 不可 | 不可 | 破綻方式に依存しない事前資格だけ | 元規則と認証済み起点で検証 |
| RETIRED | 不可 | 不可 | 旧方式での認可は不可。独立復旧資格は別policyで評価 | 必要な旧verifierを保持 |

標準の順序は「検証器配布→REGISTERED→専用BFT決定→予定登録→ACTIVE→旧方式DEPRECATED/MIGRATION→旧方式RETIRED」とする。併用は旧口座と移行済み口座を明確に区分する期間であり、同じ取引が都合のよい弱い方式を選ぶ期間ではない。

受付/発効判定は選択親stateと、当該取引を受理するheaderの正規DAAに固定し、ローカル時刻、現在virtual tip、mempool到着時刻を使わない。merge-setの正規受理順と、その受理に対応するheader/親stateを記録して再生する。決定を受理した取引自身の新policyで、その決定を自己認証してはならない。最小告知幅、移行開始、旧新支出期限、取消可能な範囲はproposalに事前固定する。包含遅延で告知幅を満たせなければActivationWindowMissedとし、Nodeが勝手に日程を後ろへずらさない。

未決Claim等の旧署名済み契約は、受付時のsuite/domain/期限を参照する。継続して新しい署名を要する義務には、元契約が許す安全な資格更新か保全停止を定義する。旧責任を履行する名目で、FROZEN方式の偽造可能な新規認可を無条件に受け付けない。

### 11.5 破綻時の停止と安全な後継への再開

緊急停止と後継の有効化は別operation・別domain・別証明とする。初回のLMCFRZ01はML-DSA-87停止専用の旧形式として保持し、汎用更新証明へ読み替えない。

平時の両署名BFT決定またはT12 PQ発効manifestに、EmergencyFallbackPlanを固定する。planは対象障害suite、実装済みの後継suite/用途、事前登録復旧rosterと世代、許される操作、資源上限、最小猶予、ownerの復旧資格を結合する。初期候補はSLH-DSA-SHAKE-256sを安全側の後継認可に使う方式とするが、gas/Massと全consumerの実測を満たしてからprofileへ採択する。

1. 事前登録済みの独立復旧鍵を持つ固定rosterのq席で、CRYPTO_FREEZEを認証する。対象suiteの新規認可だけを停止する。
2. CRYPTO_RECOVERY_ACTIVATEの別証明が、元停止decision、固定plan、期待する前世代、配布済み後継、発効DAAへ署名する。平時に許可した独立復旧方式のq席で検証し、破綻した方式の署名を必須にしない。
3. 後継policyがACTIVEになった後、ownerが事前復旧資格でAUTH_RECOVERを行い、新suiteの新鍵所持を示す。BFTは個人の新鍵を選ばない。
4. 後継suite・新account世代で通常支出を再開する。停止した旧suiteはFROZENのままとする。

停止証明を後継有効化へ流用する、緊急時に未登録鍵/roster/任意suiteへ差し替える、既定のAND policyを無断で単署名へ下げることを禁止する。ownerが事前に許可した緊急移行先を検査し、許可がなければ保全停止する。fallback planなし、独立復旧方式も破綻、q不足の場合は資産を保全して停止する。暗号が全て破られた後にBFTだけで安全性を作り直せるとはしない。

SLH単独の非常時運用では、平時の二系統による保護は維持されない。復旧後に使う次の独立復旧資格、費用、用途制限を明示する。二系統へ戻すには監査済みの後継方式と、事前に許可された復旧遷移又は明示的protocol upgradeが必要である。単署名状態を任意の通常policy変更や通常時のOR受付へ一般化しない。

**復旧証明を包含するblock自体の成立性も必要である。** T12 PQ発効manifestには、復旧搬送用途の独立した認証policyと必要役務鍵を事前にACTIVEとして登録する。停止時に初めて未知方式を追加しない。通信認証、TB1、Miner、G14、GC2、block包含まで、当該用途で必要な全参加者が事前の独立資格で署名できることを条件とする。同じactor/元契約を認証し、選出資格・定足数・実計算・元Ticket・DAG規則を維持する。許可する効果は復旧操作、その搬送に必要な正規役務・規定の会計に限定し、任意送金を混ぜない。既存worker・受付・台帳を使い、第二のschedulerや別finality、強制block受理、検証skipを作らない。

独立鍵、健全なKEM/hash依存、役務参加者、保護容量を揃えられない場合、全停止後のオンライン復旧可能性を主張しない。停止前に安全な後継を含めて予定を正規包含するか、事前に決めた保全停止・復旧手順へ移る。初期manifestでこの搬送policyを確定・実証することを公開条件にする。

#### 11.5.1 所有者の復旧申請と待機期間

次版の固定署名profileでは上記の手順3を次の二段階で行う。平時に主方式と異なる暗号系統の独立復旧資格、取消資格、許可する後継構成、正のDAA待機幅、申請の最大有効期間を登録する。鍵・生成元を分離し、共通依存にも障害がある場合は当該資格を使わない。BFTの停止決議や通知受領を所有者の認証に使わない。

1. **申請**　停止前の独立復旧資格と後継の全鍵の所持署名で、network、owner、元世代、停止決議、後継policy hash、専用nonce、期限を拘束する。受理DAAに待機幅を加えた実行可能DAAを求め、加算overflow、実行可能DAAより早い期限、最大有効期間超過、重複申請を拒否する。申請はnonceを消費し、対象用途の通常支出と競合する鍵変更を止める。公開イベントを記録し、ウォレットが申請内容と期限を通知する。通知の成否は合意に使わない。
2. **確定**　実行可能DAA以上かつ期限以内に、同じ選択枝の未消費申請、元世代、独立資格の有効性、後継のACTIVE状態と新鍵所持を再確認する。申請消費と世代更新を一度だけ行う。成立前の取消には事前登録された健全な独立取消資格と申請IDを要する。取消・失効で旧方式は再開せず、消費したnonceも再使用しない。

申請・取消・確定の競合は正規受理順で処理する。再編では申請状態・待機起点・nonce・世代を一体で復元する。申請が外れた枝で旧タイマーを引き継がない。各段階の費用は§11.6の限定経路で事前に搬送可能と確認する。

### 11.6 停止中でも搬送できる限定復旧取引

[限定復旧手数料V1](proposals/RFC-Isolated-T12-PQ-Recovery-Fee-V1.ja.md)を隔離用に採択する。第1入力だけ32,488バイト固定、残りは空とする。通常入力の上限16,384バイトを変更しない。承認済みの復旧操作、支払者認可、元の期限、容量、未拘束資金を全て検証し、操作と費用を同時に反映できる場合に限る。

[分割搬送V1](proposals/RFC-Isolated-T12-PQ-Recovery-Transport-V1.ja.md)を隔離用に採択した。停止は通常の認可、後継有効化は限定費用の操作Aで支払う。決議ごとに同一ブロック内の全票と費用、元の予約を一括検査する。部分収録には課金せず、別の署名集合による同じ決議の再実行を認めない。

現行の停止判定はnative支出全体を拒否する一方、復旧carrierは有償native取引で運ぶため、通常経路の接続に不整合がある。T12 PQでは正規native認可に版付きRECOVERY_FEE witnessを追加し、この用途を署名検査の省略なしに処理する。

| 項目 | 必須条件 |
| --- | --- |
| 費用の支払者 | 障害前に独立復旧資格を登録済みのowner。委員自身の正規資金も利用可能 |
| 入力 | 支払ownerの未拘束通常UTXOだけ。責任Bond、bridge reserve、他者資金、旧ML-only入力混在を拒否 |
| 出力 | 同じownerへの釣銭だけ。差額は既存の取引手数料。第三者送金・任意callを不可にする |
| 署名対象 | network/genesis、operation、全payload digest、crypto/account世代、現owner policyと鍵commitment、全入力outpoint/sequence、全出力/額、fee上限、nonce、失効DAA |
| 許可payload | AUTH_RECOVER、CRYPTO_RECOVERY_ACTIVATE等、当該復旧planで列挙した操作のみ |
| 認可 | 費用支出の事前SLH資格と、payload自体のowner認可または専用q証明を両方検査 |
| 原子性 | 費用消費、復旧nonce、account/policy更新を一つの状態遷移として受理・undo/redo |
| 資源 | 通常のMass・byte・検証上限と復旧用に採択された有限枠。無制限・無償carrierにしない |

同じpayloadの再送は二重に課金・実行しない。payload検証に失敗したものを有効な復旧操作として費用消費しない。復旧feeの釣銭が同じ所有者の新policyで使えることを照合する。

標準walletとBFT運用は平時に復旧用の未拘束native資金を準備する。EVM内資産しかなく、この正規費用経路を使えない場合に無許可のmint・担保流用をしない。**停止→費用付き復旧証明→後継発効→owner復旧→通常支出**を4ノードの実経路で確認するまで完成としない。

[復旧票搬送V2](proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)を隔離用に採択する。V2では正規票の保留行とその搬送費だけを同時確定できる。失効しても消費済み搬送費を返還しない。定足数に達した選択履歴の票を参照し、適用費と決議の効果を一度だけ同時に反映する。別枝の票の合算、票単体での権限変更、定足数や既予約の緩和を認めない。再編では元の収録順を逆にたどって費用・予約・票・適用を復元する。同一ブロックで一括処理するV1と公開設定は維持する。

### 11.7 資源・署名対象hash・方式追加

少なくともq席の署名bytes、検証回数と時間上界、鍵長、db増分、snapshot/IBD増分、wallet/RPC/P2P最大message、EVM gas、native Massを再計算する。4席・q=3の平時両署名は署名だけで103,257 Bとなる。これを既存の上限へ収容する実測・搬送設計がなければ発効しない。

一括証明が収まらない場合は、既存の有界な分割搬送・予約を利用して全署名を取得・検証してから一つの決定にする。部分集合だけで発効、閾値引下げ、検証skip、根拠のないMass上限拡大をしない。アルゴリズムごとの検証費は一律「署名1回」に丸めない。有効なEVM取引内の失敗検証には規定gasを課す。不正native取引は状態・feeを消費せず拒否し、事前の入力上界・有界検査・relay制限で負荷を抑える。

署名対象hash、KEM、AEAD、commitmentにも用途別IDと版を持たせるが、同じ手続だけで全変更を自動実施しない。hash変更は元データから新commitmentを計算し、再計算不能な旧状態を新方式と称さない。nativeアドレス派生、genesis、経済規則、DAG選択を暗号suite決議のついでに変更しない。

#### 11.7.1 料金とは独立した検証上限

方式ごとの公開鍵長・署名長・作業メモリ、ANDの最大構成数、取引ごとの総署名数・総認可bytes・検証単位、ブロックごとの総認可bytes・検証単位を版付き資源表に固定する。複数入力・内部呼出し・失敗検証も対象とし、高額の手数料や検証cacheで上限を緩和しない。静的に数えられる分は割当前に検査し、動的な検証は実行前に残量を引き当てる。必要な上限や超過時の処理が未定義なら発効しない。

Nodeは未知方式、非正規形式、長さ・件数違反、重複、失効を可能な限り重い検証前に拒否する。mempoolには送信元別・全体の検証単位、待ち行列、同時実行数の上限を設ける。ローカルの混雑による保留・破棄をブロック無効の理由に使わない。

<a id="t13-auth-budget"></a>
#### 11.7.2 T13の認可資源表と先取り（2026-12-28 採択・未発効）

T13新規Genesis系の次版に限り、資源表 `AUTH_LIMITS_V1` を採択する。§11.7.1の上限は以下で確定する。網・Genesis・対象用途・発効点・資源表の版を合意設定に結合し、3網で同じ計算を使う。既受理の契約、既存の署名本文と旧ブロックは元の版で検証する。新しい認可方式・支出権限を追加しない。

| 1検証 | 公開鍵 B | 署名 B | 検証単位 | 検証中の一時作業領域上限 |
|---|---:|---:|---:|---:|
| Falcon-padded-512 | 897 | 666 | 1 | 1 MiB |
| ML-DSA-87 | 2,592 | 4,627 | 4 | 2 MiB |
| SLH-DSA-SHAKE-256s | 64 | 29,792 | 32 | 4 MiB |

| 集計範囲 | 方式別の検証回数の合計 | 認可 B | 検証単位 |
|---|---:|---:|---:|
| 1取引または1システム操作 | 32 | 131,072 | 128 |
| 1ブロックの全経路合計 | 512 | 2,097,152 | 2,048 |

- 1主体の1認可のANDは最大2方式。同じ主体でも旧鍵同意、新鍵所持、入力、内部呼出しは個別に課す。席数とAND幅を混同しない。認可Bは各検証で使う完全長鍵と署名の和。鍵参照、集合同意、状態からの再読、同一鍵の再使用でも同額。F003等の内部呼出しは検証器へ渡す入力全長と方式別の鍵・署名合計の大きい方を課す。各方式が別の署名を検査する場合は各回を数え、同じ検証の二重計上はしない。未知方式・不正な静的長・オーバーフローを割当て前に拒否する。両署名3席で6回、111,225 B、108単位。既存のMass・正規wire長・gas・用途別制限も独立に満たす。枠外の一括承認は採択済み分割契約がある場合のみ分割し、最終組立時の再検査も課す。
- 静的検証の全量をS、内部検証の宣言上限をD、当該取引の内部累積をUとする。各値は表の順に符号なし64 bit整数3個。Dは新規の内部呼出し可能な認可本文にリトルエンディアン固定長で含め、署名対象にする。内部検証を許さない用途はD=0。新規必須欄の欠落・重複を拒否する。旧形式にDを後付けしない。発効後も存続する旧形式の新規実行は、旧形式が許す最大の内部検証量を事前に算定できる場合だけ共存可能。必要な容量が収まらない場合は新規版の発効を保留する。
- 各取引のS+Dと、システム操作を含むブロック全体のΣ(S+D)を三次元で先取りする。いずれも等号を許す。取引超過は受付拒否、ブロック超過は候補からの除外・当該ブロックの拒否。未使用分、失敗分、cache hitで他の取引に枠を戻さない。署名検査・大きな配列の確保に先立ち、既存wire上限内で形状と個数を検査する。
- 動的検証は各呼出しの直前に規定gasを課し、U+必要量≦Dを確認してUを先に増やす。失敗・例外・子呼出しの巻戻しでもUを減らさない。超過時は検証器を呼ばず取引全体を失敗にし、子呼出しだけで握りつぶせない。EVMの実行状態を戻し、元契約の失敗時nonce・実消費gasを保持する。未使用D自体への追加報酬・返金はない。無効なnative認可は状態・手数料を動かさない。F003では追加で1取引8回、1ブロック64回・524,288 Bを守る。新規にF003を許す本文はDに続けて同形式の専用内数を署名し、専用枠とDを両方満たす。trace、再実行、履歴再生も同じ順序で数える。
- 表の一時領域は1検証の実装適合条件。ヒープとスタックを含め、重い検証を同時に最大4件、合計16 MiBに抑える。ローカル資源不足時は並列度を落とし、なお不足なら検証を保留する。mempoolの未検証待ちは正規化した送信peer単位で64件・512単位、全体で1,024件・8,192単位が上限。既存のより小さい制限を守る。混雑は合意無効の根拠にしない。
- 発効前に上限ちょうどと各軸+1、複数入力、失敗を含む内部呼出し、cache温冷、分割末尾、並列・逐次、IBDと再編で判定と資産差分が一致することを確認する。単位と作業領域は設計上限であり、実機の所要時間とピークの測定、既存の正規義務を収容できることの確認を別に要する。

### 11.8 保存・reorg・IBDと信頼起点

CryptoPolicy、descriptor、決定、owner世代、認可済みcode、nonce、資産/reserveを同じ可逆stateへcommitする。snapshotは全ての参照を含み、未知suite・欠落key・欠落決定を最新policyで補わない。pruned/archival IBDで同じ受理順序とrootを再現する。

chain stateのundoと、署名済み投票・公開済み秘密のjournalは分離する。reorgやDB復元でも二重署名lockを消さない。旧suite廃止後も必要な旧署名verifierを履歴検証へ限定して残す。

破綻した旧署名だけでは、後から偽造された履歴と破綻前の正規履歴を区別できない。公開前に、破綻前の認証済みstate commitment、checkpointの取得/検証方法、配布・更新、異議時の停止条件を固定する。BFT update証明を台帳finalityや無条件の信頼起点へ読み替えない。

<a id="t13-trust-anchor"></a>
#### 11.8.1 T13の同期起点と保全停止（2026-12-28 採択・未発効）

[RFC-0018の保存・同期](0018-storage-pruning-and-ibd.md)の最近のbootstrap checkpointを採用する。公開用の初回配布では網別の承認済みリリースに固定したマニフェストのdigestを信頼起点とする。初回Genesisだけの網は同じ配布物に固定されたGenesisから開始する。T12の起点を流用しない。モデルBFT、peerの票数、候補枝の自己申告や取得日時だけで起点を作らない。

1. 配布原本は版1、網ID、Genesis、合意設定ID、世代、前原本digest、対象の保護済みブロック・位置・DAA・RateClock、state・UTXO・EVM・認証index・未決責任・資料保持・適用policyの各root、対応する検証器版、発行時刻と失効時刻をこの順に既存の正規Borsh型で一意に符号化する。初回の前digestは全零、後続は直前の受理済み原本を指す。domain `MISAKA/T13/BOOTSTRAP/v1` の後に原本を連結し、既存のSHA3-512でdigestを得る。原本と参照する検証資料を保持する。未使用の状態は当該版の正規の空rootで表し、欠落と区別する。
2. 正規リリースの固定値と、別経路で運用者が明示固定した同一digestを照合する。更新は前世代+1に限り、同一網の前起点からの連続性と保護済み位置、合意上の承認・履歴・全rootを再検証し、一括で切り替える。Prunedでは元契約が許す認証済み履歴を要する。直接連続性が確認できなければArchivalから不足分を再取得する。オフライン取り込みにも同じ条件を課す。取得元を信用して欠落分を補完しない。
3. 新規bootstrapの有効期間は発行UTCから最大7日、対象点の認証済み時刻からも最大7日。両方の期限を排他的に適用し、発行時刻より未来の対象点、未来発行、時計不明・巻戻りでは昇格を保留する。より短い元の有効期限を優先する。配布は24時間ごとに更新を確認する。ローカル時刻は同期開始の安全条件にのみ使い、既に連続検証中の正常な台帳の有効性・成熟・裁定期限を変えない。
4. 同一世代の競合原本、前起点と矛盾する正規証拠、侵害・失効した信頼経路を確認した場合は起点の昇格、確定表示、新規署名、外部履行を停止する。単独peerからの不正応答は当該応答だけを棄却する。既存DB、証拠、署名・曝露記録を保全し、読取り・再取得と正規の検証を継続する。
5. 破綻時は影響発生前に独立固定した最後の健全な原本を基準にする。古い原本は調査・再生専用。原因修正済みの承認版、新旧起点と影響区間を結ぶ公開記録、健全な経路で再固定した新しい原本、有効な全差分と未決義務の一致を要し、運用者が対象網と新digestを明示確認してステージングから復帰する。旧署名だけでの遡及承認や、根拠を失った位置からの自動再開は禁止する。通常の連続同期に運用者の都度操作を加えない。

発効試験では網違い、世代飛越、同世代競合、7日境界、旧鍵失効、配布途絶、昇格中断、PrunedとArchivalの不一致、復帰後の二重署名拒否を確認する。実際の公開版digestと配布物は別途承認する。

### 11.9 実装の順序と担当境界

| 順序 | 接続する通常経路 | 完了の証拠 |
| --- | --- | --- |
| PQ-I01 | suite/AccountPolicy次版・共通検証器・codec | 旧版bytes保持、未知値拒否、固定test vector、全入口の対応表 |
| PQ-I02 | MAD2共通roster・両鍵登録・専用decision fold | q証明、競合拒否、journal、永続化・undo/redo |
| PQ-I03 | native/全PALW役務/EVMのpolicy参照 | 生成から受付・再検査・保存まで同じ世代、旧鍵迂回なし |
| PQ-I04 | 緊急plan・限定復旧fee・安全な再開 | 停止中の通常搬送と後継署名での送金 |
| PQ-I05 | EVM全認可・審査済みcode・旧資産移行 | session/permit/自動入金等の迂回拒否と保存則 |
| PQ-I06 | wallet/SDK/CLI・監視RPC・T12 PQ preset | 登録・交換・投票・復旧・診断を通常操作で実行 |
| PQ-I07 | 資源測定・移行・障害・監査準備 | §11.10とRFC-0020のゲートを同じ候補で満たす |

実装の主な接続先はcrypto/pq-auth、consensus/coreのpq_accounts・mad2_*・params、transaction validator、virtual processor、protocol/flows、misaka/evm/coreとcontracts、wallet/SDK/CLIである。現存する実装を置き換えるためだけの第二の認可台帳を作らない。

### 11.10 必須受入試験

| ID | 試験 | 合格条件 |
| --- | --- | --- |
| PQ-01 | 旧ECDSA取引を全入口へ投入 | 境界後の新規は一貫して拒否。T12履歴は元規則で再生 |
| PQ-02 | owner登録・鍵交換・account/crypto世代不一致 | 正規更新だけ成立。旧鍵単独、別owner、nonce再利用を拒否 |
| PQ-03 | BFT 4/3・4/2、7/5・7/4、重複・roster外・矛盾 | 正規qのみ決定。人数不足で閾値を下げない |
| PQ-04 | モデル票転用、片署名、別席集合、別chain | 暗号決定として全て拒否 |
| PQ-05 | 未配布suite、改変descriptor、未知codec、過長入力 | 有効化せず有界に拒否。fallbackなし |
| PQ-06 | 発効前・同じblock・直後、遅延包含、競合proposal | 親stateと元境界で一意。告知不足は予定変更せず失敗 |
| PQ-07 | ML停止→RECOVERY_FEE→後継発効→owner復旧→支出 | 通信認証/TB1/Miner/G14/GC2/包含を含む通常経路で完了。旧ML支出は拒否継続 |
| PQ-08 | 復旧feeで他者送金、Bond消費、任意call、過大fee | 全拒否。二重費用/実行なし |
| PQ-09 | 事後登録復旧鍵、別停止証明、無断policy緩和 | 所有権取得・復旧・発効を拒否 |
| PQ-10 | EC session / permit / ERC-1271 / relay / proxy / bridge | 最終認可までPQ。未審査コードと旧selectorを拒否 |
| PQ-11 | 入出金・返金・fee/tip・market・CREATE強制入金 | 受取資格と原資保存、nonce、未決権利が一致 |
| PQ-12 | 12語復元、新規24語、独立復旧鍵 | 旧派生不変、新規entropy条件、復旧backup/登録可能 |
| PQ-13 | 全用途の方式停止・更新 | native/EVMだけでなくBFT・Miner/Panel/GC2/Court/TB1へ適用 |
| PQ-14 | 異常終了、reorg、cache再利用、pruned/archival IBD | policy/owner/資産/root一致。署名journalは巻き戻らない |
| PQ-15 | 最大署名・q証明・悪性入力・復旧負荷 | 採択済みbyte/Mass/gas/検証量/保管量内で処理 |
| FIX-01 | UTXOとAccountの固定署名 | 用途間の鍵・署名の転用、未登録鍵、旧世代、取引による方式上書き、高保護条件の迂回を拒否する |
| FIX-02 | 独立復旧、待機・取消・再編、旧UTXOの移行 | 主署名だけの復旧と早期確定を拒否し、原資・拘束・nonceを保存する |
| PQ-16 | 未移行EOAと未決旧債務、境界をまたぐ再送 | 保全され、二重移行・二重払出し・遡及没収なし |
| PQ-17 | LtHash V2・EVM内部hash・TB1合成評価 | 方式/実装/発効/保証限界を分け、未完分析を明記 |

試験ファイルの存在や単体verify成功を、通常経路・公開有効化の完了と数えない。公開manifestの空欄、既知の接続不整合、未実証の資産迂回があればT12 PQ発効を保留する。発効DAA、chain/genesis、suite数値ID、費用上限、移行窓、独立復旧roster、fallback plan、code許可集合、信頼起点は候補固定前に確定する。

## 付録A. 添付コードで確認した状態

2026-12-09（Asia/Tokyo）の静的確認。添付ZIP SHA256は5b4d581e23ea0b6da652ed2038c3b130b1a9988a2af54708cc2cee67d6eade51。ZIPコメントのcommitは8d90d1434e25561c10eee22490fe66d9e0c30bec。実checkoutのHEAD、稼働バイナリ、公開台帳との一致は今回確認していない。行位置は改訂前添付版。

| 判定 | 根拠・主な入口 | 確認内容 |
| --- | --- | --- |
| 実装あり | crypto/pq-auth/src/lib.rs 13–42、account.rs 19–147 | ML/SLH/AND、登録・鍵交換・復旧の部品 |
| 実装あり | consensus/core/src/pq_accounts.rs 65–122、234–336 | 完全長owner、番号衝突防止、認可行、世代 |
| 接続あり・未実証 | crypto/pq-auth/src/evm.rs 29–118、protocol/flows/src/flow_context.rs 2444–2535、v8/txrelay_evm.rs 174–184 | PQ envelope、RPC/mempool/P2Pの認可 |
| 接続あり・未実証 | consensus/src/processes/evm/mod.rs 28–47、misaka/evm/core/src/executor.rs 277–288 | block本文と実行時の再検査 |
| 部分実装 | misaka/evm/core/src/pq_assets.rs 32–152 | 保護LMC/POSITIONと固定codeの境界。全アプリの保証ではない |
| 限定実装 | crypto/pq-auth/src/freeze.rs 17–64 | 固定SLH rosterのqによるML停止。汎用方式更新・再開ではない |
| 追加実装が必要 | consensus/core/src/palw_tb1/mad2_quorum.rs 16–54、151–208、同mad2_authority.rs 17–39 | MAD2通常票はML専用。重要決定のANDと汎用suite decisionが不足 |
| 接続不整合 | consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs 76–118、consensus/src/pipeline/virtual_processor/utxo_validation.rs 1890–1895、pq_accounts.rs 285–300 | 停止後はnative入力を先に拒否し、停止後限定の有償復旧carrierを運べない |
| 削除/置換が必要 | misaka/evm/contracts/pq-account/src/MisakaPqSmartAccount.sol 872以降、1174以降、1363–1367、MisakaPqEntryPoint.sol 65–68 | PQ名の口座にもECDSA session・ecrecoverが残る |
| 追加照合が必要 | misaka/evm/core/src/executor.rs 325–354、389–400、632–638、782–785 | DepositClaimと自動fee/market返金で受取資格検査の適用が異なる。盗難成立は未実証 |
| 未発効・未導入 | consensus/core/src/config/params.rs 7359–7383、8519、8964、9327、14730 | suffix 13は未対応。EVM PQ公開presetはNone |
| 実装あり・未発効 | crypto/muhash/src/lib.rs、consensus/src/pipeline/virtual_processor/processor/utxo_commitment_v2.rs、params.rs 8509、8942、9317、14713 | UTXO V2移行部品あり。公開presetの発効はNone |

この表は静的な設計・接続レビューであり、コンパイル、脆弱性再現、資産移行、4ノード実証、外部監査の完了を表さない。

## 参考資料

- [NIST FIPS 204 — ML-DSA](https://csrc.nist.gov/pubs/fips/204/final)
- [NIST FIPS 205 — SLH-DSA](https://doi.org/10.6028/NIST.FIPS.205)
- [NIST FIPS 203 — ML-KEM](https://csrc.nist.gov/pubs/fips/203/final)
- [NIST CSWP 39 upd1 — Crypto Agility](https://csrc.nist.gov/pubs/cswp/39/upd1/considerations-for-achieving-crypto-agility/final)
- [ERC-1271 — Contract Signature Validation](https://eips.ethereum.org/EIPS/eip-1271)
- [EIP-7702 — Set Code for EOAs](https://eips.ethereum.org/EIPS/eip-7702)

NIST資料は算法と移行設計の参考であり、本chainの合意・実装・経済安全性の認証ではない。EIPは既存Ethereumの認可を棚卸しする参考であり、T13への採用を意味しない。

<a id="bounded-parallelism"></a>
## 独立処理の並列化とノード負荷の維持（P0・Mainnet初回必須・実証待ち）

Node・Miner・Panel・Holderは、前提が揃い資源枠に収まる仕事を独立に進める。ある通信先の応答、モデルの停止、係争中のClaim、市場の混雑を、依存関係のない仕事の開始条件にしない。Mainnet初回公開には[負荷・進行・再現性の試験](0020-devnet-release-and-migration.md#parallel-acceptance)の合格を要する。

- **独立性**。選択親、取込世代、契約版、読み書きする状態、署名権限、共有予算、期限を照合する。競合の可能性がある処理は正規実効順で確定する。同一UTXO、資金予約、Ticket、署名履歴、発行枠、同一市場の注文順位は保護する。並列計算の完了順を合意に使わない。
- **実行**。独立した通信を非同期化し、接続先別の期限と再試行上限を設ける。共有ロックの外で通信、資料読出し、重い再計算を行う。結果の反映前と署名・送信前に前提を再検査し、古い結果は破棄して選択枝から再判定する。送信結果が不明な原資は署名原本と消費状態を照合するまで保護する。
- **負荷**。既存のノード総予算の中でCPU、メモリ、通信、DB入出力、同時接続、待ち行列を有界化し、モデル・市場・役務別に占有を制限する。重複作業をまとめ、空きがなければ新規流入を制御する。既受理の検証・反証・復旧・決済に必要な枠を確保し、原期限と待機時間に応じて処理機会を割り当てる。ローカルの混雑を合意上の無効理由にしない。
- **復元**。開始済みの義務、再開位置、予約と署名済み取引を復元し、再起動、再編、IBDの後も重複署名・二重消費・処理漏れを防ぐ。プロトコル固有の前任認証、定足数、反証期間、資産成熟、決済順序を守る。

## T13の条件付きUTXOとの接続（2026-12-29 設計採択・未発効）

[共通精算規則](0012-bonds-budgets-and-slashing.md#t13-conditional-utxo)を適用する。実原資の支出権と現在額は選択枝の条件付き出力に結ぶ。原契約、履行証拠、未発行枠を別に検証し、同一の債権から複数の支出権を作らない。

## T13の資産管理の分担（2026-12-29 設計採択・未発効）

[RFC-0016 §11.9](0016-position-market-and-rewards.md#t13-native-market)を適用する。通常のLMC送金にはnative UTXO、Court・担保・役務費の実原資には[RFC-0012 §13](0012-bonds-budgets-and-slashing.md#t13-eutxo)の条件付きUTXO、上場・連続売買には所有者別のNative Accountを用いる。市場口座は既存のnative市場状態を指し、EVMアドレスや別鍵の登録を要求しない。所有権と認可は各受付版で検証する。
