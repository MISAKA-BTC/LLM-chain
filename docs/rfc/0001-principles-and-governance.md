# RFC-0001 — 設計原則・責務・適用範囲

- 文書日付：2026-12-03（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0001](../adr/0001-principles-and-authority.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 目的と適用単位

MISAKAは、指定モデルの有用な推論をPALWの仕事として扱い、実行検証、合意資格、ブロック生成、決済を接続する。モデル名や回答の一致だけで仕事量と費用を保証しない。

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
| BFTモデル管理者 | モデル採用YES/NO、モデル別ルール更新、規定の停止・解除・廃止 | 個別claim検証の免除、遡及的な計算有罪認定、fork choice、reorg veto |

署名domain・権限・bondを各役割に結合する。選出1席、実際の監視者数、Node数、BFT定足数を個別に記録する。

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

MOE3の共通coinbase配分は50/20/20/5/5。Courtの個別slashは実回収額から49%を有資格の発見・立証者へ、残差をburnする。BFT恒久廃止の100%burnとは混ぜない。正しい高速計算そのものを算術詐欺としてslashしない。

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

## 10. ローンチ用の共通耐量子認可（2026-12-04 設計採択、未発効）

### 認証方式と鍵の世代

nativeとEVMは同じ認証ポリシー台帳と方式検証器を参照する。署名、KEM、共通鍵暗号、UTXO commitment、署名対象hashは用途別に方式ID・版・domainを固定する。初期の通常署名はML-DSA-87、独立復旧署名はSLH-DSA-SHAKE-256s、TB1通信はML-KEM-768・AES-256-GCMと当該用途の署名を使用する。§9.1のnativeアドレス導出は方式切替の対象外とする。署名対象hashは版管理し、既存契約のpreimageを保存する。[FIPS 204](https://doi.org/10.6028/NIST.FIPS.204)・[FIPS 205](https://doi.org/10.6028/NIST.FIPS.205)

| 操作 | 必要な認証 |
|---|---|
| 通常送金、Miner・Panelの日常役務 | 登録された通常鍵によるML-DSA-87。高保護UTXOはML-DSAとSLH-DSAの両署名 |
| 通常の鍵・policy更新、方式移行 | 同一本文への両署名、新鍵の所持確認、世代の単調増加 |
| 個別の緊急復旧 | 障害前に登録した独立復旧資格と、該当する緊急状態の専用遷移 |
| モデルの重要決定、暗号方式の通常更新 | 各投票席が独立鍵で同一本文に両署名し、凍結rosterの定足数を満たす |

AUTH_REGISTERは現所有者と新鍵の所持を検証して初期世代を一度だけ作る。旧UTXOの所有者は元scriptと完全長の鍵識別子で照合する。標準walletは初回利用時に独立した乱数で作った復旧鍵を登録する。AUTH_ROTATE、AUTH_UPGRADE、AUTH_POLICY_UPDATEは現在世代を条件に次世代へ移す。AUTH_FREEZEは規定した資格で対象の新規支出を保留し、AUTH_RECOVERは事前登録済みの復旧先へ権限を移す。登録後は旧鍵単独で元UTXOや代理経路を消費できない。復旧資格がないまま通常方式が破られた資産は保留し、事後に提示された鍵や委員判断で所有者を再割当しない。

初期実装の native carrier 候補は `LMCAUTH1`、操作1バイト（0登録・1通常交換・2緊急復旧）、完全長所有者、両署名要否1バイト、鍵と署名の順で構成する。通常交換は旧鍵組の認可と新鍵組の所持証明を別domainで検査する。緊急復旧は通常方式の停止境界以降に限り、事前登録済みSLH鍵が元の所有者・現世代・後継鍵を認証し、新鍵の両署名で所持を確認する。復旧後も方式の停止は継続し、元の支出policyを維持する。認証鍵の再設定自体による資産移転は発生しない。

### 方式の発効と履歴

REGISTERED、ACTIVE、DEPRECATED、MIGRATION、FROZEN、RETIREDごとに新規登録・通常支出・移行・履歴検証の許可を定める。非推奨は新規登録を閉じ、移行中は指定した旧新世代の移行資格を検査する。停止・廃止後は当該方式単独の新規認可を拒否する。共通BFTの署名・roster・journalを利用し、モデル認可と別の権限、domain、定足数証明を要求する。委員は独立した両鍵を事前登録する。対象方式の新規利用の緊急停止は、障害前に独立復旧鍵を登録した固定rosterの異なる2f+1席で認証する。証明は対象方式・世代・network・境界に拘束し、後継方式の発効、鍵の差替え、個人資産の移転には使用できない。復旧鍵の方式自体が信頼できない場合にこの証明を受理しない。平常時の片署名への格下げを禁止する。投票で許可できるのは配布済み検証器と既定の状態遷移のみ。個人の鍵・残高を書き換える権限を与えない。

初回の緊急証明は既存のlifecycle取引で搬送する。本文は `LMCFRZ01`、8 byte big-endianの停止DAA、席番号1 byteとSLH署名29,792 bytesの反復とする。席は昇順で重複を拒否する。順序付き公開鍵と世代はnetwork profileに固定する。署名対象は専用domainで方式ID、network、選択親、世代、停止DAA、順序付きrosterに結合する。受理済み取引を台帳順に評価し、最初の有効な証明のみ停止予定を登録する。停止DAAは受付DAAより後とする。現行の公開presetではこの経路は未発効である。

署名本文にはnetwork/genesis、操作、方式・policy ID、世代、対象・額、nonceと適用境界を結合する。全入口で同じ選択枝の規則を検査する。署名本数・長さ・検証回数・bytesには既存Massと固定上限を適用する。過去の鍵と決定証明を再生できるsnapshotを保持し、reorgでpolicy・nonce・資産を一緒にundo/redoする。破綻後の旧署名だけでは正しい履歴を識別できない。破綻前に認証された状態commitmentとIBDの信頼起点、その更新と配布手順を確定するまで公開しない。

実装前にwire形式、方式別の許可表、復旧の発動・解除条件、復旧rosterの初期commitment、保持期限と検証コストを確定する。公開前には鍵交換、旧署名拒否、片方式停止中の復旧、二重使用拒否、境界reorg、pruned／archival IBDの状態一致を試験する。ローンチ設計の採択は現用testnetの発効を意味しない。

初回PQ profileのnative UTXOでは、認証済み所有者の通常支出・期限到来後のbridge返金を、受理ブロックの選択親に記録された世代で検証する。初回登録・鍵交換の効果はその状態を親とする検証から適用する。署名スクリプトの候補形式は `LMCUTXO1 || ML-DSA-87公開鍵 || SLH-DSA-SHAKE-256s公開鍵 || 署名` とする。署名は通常policyでML署名、両方必須のpolicyでML署名にSLH署名を連結する。全出力に署名する既存の64バイトSIGHASH_ALL、network domain、所有者、世代、鍵commitment、policyを署名対象に結合する。支出用domainは `MISAKA/native/utxo-spend/v1`。両方必須の入力は検証2回分を申告する。発効DAA以降、正規タグ・長さ37,083 B・申告2回が揃った入力に専用のサイズ枠を適用する。他の入力の長さ上限と全取引のMass上限を維持する。選択親で登録済みの所有者について従来の単独鍵支出に戻る経路を閉じる。停止境界後は通常方式に依存する支出を拒否する。
