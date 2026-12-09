# T12残実装：未定義の接続規則と判断資料

2026-12-07。T12_CODEX_HANDOFF.mdに基づくRemote再開時の照合。初稿は未採択の設計資料。ユーザーは同日の追加判断で、GC2の隔離版ヘッダ・履歴順・認証形式と成熟報酬の循環選定・探索継続・残額保全をRFCに具体化して実装する方針を承認した。以下の案は各RFCに具体化された範囲から実装し、ここに案があること自体で採択済みと扱わない。旧v1へのburn不遡及を維持する。その後、T12_REWARD_FORFEITURE_PROPOSAL.md の新規GC2契約限定・未成熟かつ未執行のworker購入予算D限定の失権burnも「この案を採用して実装を進める」と承認された。公開接続・発効・配備は引き続き別承認であり、現在のコードを完成済みとは判定しない。

## 現在の扱い

§2〜3は初稿時の不足仕様の記録であり、未採択という文言を現在の承認状態として再利用しない。具体化した規範は更新済みのRFC-0011・0015・0016・0020と反証時処分案を正本とする。隔離profile、version 3の192B自己完結extension、親先行の実効順、循環成熟cursor、継続探索、用途別残額の実装を進めている。型検査・対象回帰と、通常processor/template/workerへの接続・4ノード検証は別々に記録する。G09・G10の外部入力不足は解消していない。

## 1. 既に採択済みの条件

- G14はproducer以外の選出1席による完全再実行。G14の即時受賞と別担当Gate Cの合意creditを分離する。
- 一つのPanel登録で両役務を引き受け、同一ClaimのG14をそのGate C承認へ数えない。
- RFC-0009のGC2原子的処理順は既定。選択親読取、当日期限inclusive受付、局所裁定、供給帰責、回収、過去期限終端、成功効果と成熟/解除の再検査、一括commitの8段階を維持する。
- ローカルSafetyFaultの保護停止と、選択枝の正規FaultReceiptによる合意停止は別。FaultReceiptは同batchの成熟・解除より先。既存weightの自動減算・自動reorgはしない。
- 旧署名・元期限・責任・成立済み受取権を保全する。original-v1原資へexpiry-v2の期限後burnを遡及しない。
- Ticket、WorkKey、元原資、責任lotは一回だけ。未成熟原資を市場・POSITION・支払い・exportへ流さない。

上記の再承認は不要。以下はその通常経路を実装するために不足する具体的規則である。

## 2. GC2：header、実効履歴、認証入力

### 2.1 版付きheaderと保存形式

隔離案はheader version 3、固定128B annex（SecurityParent 64B、ordered_acceptance_root 64B）。BlockID/pre-PoWの既存前画像末尾へcontract_id 64Bとannexを追加し、新版では欠落・長さ違反を拒否、旧版の前画像は変えない。現checkoutの有効版は1/2で、確認した3の使用は拒否試験。外部予約番号の非使用は未確認。

P2P BlockHeaderのfield 21、gRPC RpcBlockHeaderのfield 22は現ソース上の候補番号にすぎず未採択。実Header DBはHeaderWithBlockLevelのserde/bincode保存であり、Borshとは別。WRPCも独自serializer版6を持つ。旧bytesを読める各version-aware codec、WRPC/P2P/RPC/DB/IBDの往復と混在版拒否を一体で確定する。

通常Header::finalize/hashとDB decodeにはParams引数がないため、wireを128B annexだけにすると外部contract_idを復元できない。最小の自己完結案はcontract_idを含む192B extensionをwire/DBに保持し、通常受付で採択manifestのIDへ照合する方式。128B wireを選ぶ場合は全decoder/finalizerへprofile resolverを渡す追加設計が必要。これは既存preflightの192B hash前画像を変える提案ではなく、contract_idを通常入口へ確実に供給するための選択である。

### 2.2 実効acceptance order

順序commitment案：domain、contract_id、SecurityParent、group_count:u32LE、各source_block、accepted_count:u32LE、各index_within_block:u32LEとtransaction_idを順に含める。空group、重複、受理されなかった取引の扱い、件数/byte上限とdomain文字列は未確定。

現行のmerge順はblue work順と発効時の親先行stable reorderを組み合わせ、UTXO/PALW/EVMで共有する。その列をhashするだけではSecurityParent起点の台帳にならない。SecurityParentを起点とする取り込み集合と、親先行順・同順位比較を確定する必要がある。候補は既存の集合/順生成をSecurityParentへ一般化する方式、または親先行とhash byte順を明記する方式。欠落headerを空parentsとして扱わずVerificationPendingとする。

### 2.3 通常登録と認証のwire

最初の正直EXEC share公開前のWorkContext、登録/slot/予約、ExecutionAnchorの実効state/order、モデル入力に消費する全bitのseed、Original/四Root/Ticket/G14、独立Gate C割当/元本/保持契約/票を通常受付から結ぶ。旧Original/G14を新しい型へコピーして昇格させない。

未確定なのは版・domain・資源上限・履歴参照形式。既存IsolatedDealerDescriptorはdealer用の限定設定であり、GC2全体profileではない。全体profileとdealer scopeを分離して結び付ける規範が必要。

### 2.4 同batchの認証と反証

Courtの8段階順自体は固定済み。追加する入力規則案は、票/凍結資格/予約を選択親で検証し、同batchの入金による資格補充は認めず、Court適用後にcredit/経済receiptの適格性を再検査すること。具体的FaultReceiptのwire/domain/証拠構成/資源上限、同batchで初出する証明と反証の加点判定、無効入力の除外とblock拒否の境界は追加設計が必要。

### 2.5 既存4 DBのbootstrap

既存blue 3605/DAA 1802は継承候補点であり、単に次のDAAで有効化してよいという意味ではない。block hash、genesis、全体profile、PALW/UTXO/EVM、認証index root、未決責任・資料保持root、旧残債一覧、署名/曝露journalを固定する。旧weightを認証済みへ移さない。第2世代の署名済み義務を保全する境界と復旧形式の確定が必要。

## 3. G05：成熟選定、残額、失権と復元

### 3.1 有界成熟選定

案はClaim ID byte順の認証cursorからselected blockにつき最大1件を選び、係争中等では支払いせずcursorを進める。アンカー探索は不適格行も読取枠へ数え、探索未完了を成功/不成立と混同しない。継続位置と元economic_depth以下の候補を認証journalへ保存し、支払時に現在のCourtと選択系列で再検査する。reorgではcursor/候補をundo/redoする。

毎回最新から上限まで読み直すだけでは、不適格行が多いと古い適格アンカーへ永久に到達できない。v2の最大1件規則はv5へ自動適用できず、再採択が必要。1 blockの読取数・byte上限・native資源課金は未採択で、根拠のない数値を設定しない。

### 3.2 部分残額

案は元役務planへの支払い、その後に市場への振替を行い、実debit額だけを消費して残りを同じ拘束scriptへ残す。既存のservice-remainder/v2、reserve-remainder/v2、expiry-remainder/v2の用途別domainをv5拘束原資へ適用するかを明記する。これで原資発行版をv2へ変えない。

残余のDAA属性は実UTXO entryのblock_daa_scoreを保全する。IssuedFunding.source_daaは補助原資の選択親の時計であり、両者の等号検査は誤り。Remote再開時の等号追加案は参照元を再確認して撤回し、ソースへ残していない。

### 3.3 期限後と失権

original-v1の市場未配分額は拘束のまま保全し、expiry-v2では元契約が許可する市場legだけを処分する。役務受取権・未設定BFT枠・手数料を分ける。市場不成立でも役務のみ支払い、残りを保持する終端の表現が必要。

反証成立時の未成熟報酬について、どのlegを失権するか、無関係なBFT等の成立役務権をどう保全するか、v1の処分権限、手数料/未設定枠、処分receiptとburn累計が未確定。責任Bond回収とは別会計とし、Ticketを再利用可能へ戻さない。ここは資産処分権に関するため実装判断だけで補わない。

### 3.4 認証receipt

案の必須項目はversion、Claim、award block、元contract digest、元funding outpointとsource policy、EXEC close/slot/reservation、maturity block/frontier、適格anchor参照、市場結果、役務払い、残額/remainder outpoint、burn額。table/key/serialization/上限/版番号を明記する。

PALW journal、実UTXO差分、MuHash、支払queue、市場reserve、POSITIONを同じ候補の確定前に揃える。manifest/非manifestでも同じ順にする。pruned復元は元LockedAwardと終端receiptを結び、単に未終端assertionを緩めて通さない。

## 4. 追加で必要な外部入力

- G09：DAA 24339以降から旧発効DAA 24618を越える正規DAG/保存DB。確認済み2 DBはDAA 24338まで。点観測JSONや設定評価は中間履歴を補わない。
- G10：最終候補を実行できる隔離native Linux x86_64環境。現在のMacと既存ColimaはARM64で、Rosettaの実行をnative合格に数えない。
- 公開profileのm/q、confirmation_work/depth、同期信頼起点、公開発効は隔離実装の判断と別。現時点で未採択のまま維持する。

## 5. 根拠と通常入口

正本：docs/rfc/0004-fow1-execution-and-ticket.md、0009-court-and-claim-final.md、0011-gate-c-and-consensus-credit.md、0015-dag-blocks-and-settlement.md、0016-position-market-and-rewards.md、0018-storage-pruning-and-ibd.md、0020-devnet-release-and-migration.md、および各ADRとdocs/PRINCIPLES.md。

実装：consensus/core/src/palw_gc2/、palw_state_v2/gc2_certification.rs、gc2_original_receipt.rs、moe3_award/maturity_candidate.rs、paired_fill.rs。共有入口：consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs、palw_accept.rs、template.rs、utxo_validation.rs。

版付きheaderの既存案：../t12-candidate-88501446/g13-header-preimage-preflight/G13-versioned-header-vertical-integration.md。現状と実行結果はPLANS.mdに追記する。
