# RFC-0016 — MOE3：POSITION市場・報酬・永久流動性

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**ADOPTED_DESIGN_NOT_ACTIVATED**。MOE3の整数式・全モデル共通会計を維持する。
- 次版：[LLMmodel NFT市場の上場時オークションと連続注文板](#batch-auction)（採択済み・未実装・未発効）
- 判断理由：[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 適用

**LLMarketはLLMmodel NFT市場である。** モデルごとに設けるPOSITION市場で、そのモデルに対応するPOSITIONを売買する。

全モデルに同じMOE3会計を適用する。モデル追加はRFC-0007のBFTだけとする。genesisの差はcreator不在であり、経済・BFT管理の免除を設けない。新しいfork特別分類は作らない。

## 2. 全モデル共通の制度

### 2.1 係数と市場

新規MOE3は全モデル `c_m=1` とし、配分重みは既存の平均bondに対する `A_m=mean_bond_m^(3/2)` を用いる。係数を仕事価格や市場報酬へ重複適用しない。全モデルを一つの配分集合として正規化し、追加モデル専用 `registered_tier_cap` を適用しない。共通の総発行・model/bond/claimの上限は維持する。

係数1.0はモデル間の同額報酬、無条件採掘、過去0.3報酬の増額、共通供給上限の引上げを意味しない。originを市場なし・BFT免除・直接MISAKA払いの代理条件にしない。

新規登録はmodel recordと一意市場を原子的に生成する。既存genesis・旧forkの市場がなければ認証移行で生成する。既存市場はresetしない。市場の存在やPOSITION購入自体は採掘採用を意味しない。

### 2.2 採用・管理とfork廃止

genesis由来・後日登録・旧fork由来は認証された来歴として保持し、全モデルへ同じprofileの管理規則を適用する。MainnetでのBFT決議は追加と停止に限定し、解除・恒久廃止は旧権限を持つprofileの規則に従う。新しいFORK_DESIGNATED分類とfork昇格を設けない。旧origin・停止・採用根拠は移行するが、旧policyで権限外だった票を遡及有効化しない。

廃止するforkはモデルの特別区分であり、network genesis hashの認証domain、chain fork/reorg、protocol upgradeではない。不変rootをBFT票で上書きせず、変更モデルは別instanceとして登録する。共通技術互換、未知kernel拒否、個別claim検証は全モデル必須。

### 2.3 登録者の有無

元genesisの `creator_entitlement=None` と、BFT承認を受けたモデルの登録者情報は登録・移行stateから読み、責任と旧契約の精算に使う。新契約の売買では登録者の有無を問わずowner・contributorへの手数料を発生させない。売買のための登録者受取先は不要とし、BFT、管理者、zero addressにも振り替えない。モデルの採択、稼働権限、担保の検査は維持する。

### 2.4 モデルの可逆停止

testnet-12 の新規公開契約は RFC-0017 §10 の BFT 専用停止・解除を使用する。以下は burn-pause を採用した契約の規則である。

[RFC-0017](0017-model-stop-and-retirement.md)のburn-pauseも全モデルに共通化する。Pauseは正規の支払署名、期待ACTIVE/sequence/直前操作、規定停止burnを必要とする。ResumeはPAUSED状態に対して `native登録者の正規認証 OR 専用BFT BurnResume承認` と、どちらの経路も同じ規定解除burnを必要とする。

専用BFT経路を登録者有無にかかわらず利用可能にし、登録者不在genesisの解除不能を避ける。登録者はfee受取addressやPOSITION holderと同義ではない。専用承認はnetwork/genesis、profile、model/root、期待state/sequence/前操作、roster/epoch、purpose、期限、burn額/上限を束縛する。通常の採用YESや安全停止解除票を流用しない。

実支払者署名とburn会計を原子的に検査する。旧確定PAUSEDはsequenceを保持して移行し、自動ACTIVEにしない。未決旧操作は元termsでdrainする。具体burn額は元の版付き正のパラメーターであり、通常取引5%とは別である。BurnResumeは独立safety stop、Court責任、原期限、**BMR1のRETIRED状態**を解除しない。

## 3. 数量と初期状態

```text
POSITION_DECIMALS = 8
POSITION_SCALE = 100000000
1 POSITION = 100000000 position_atoms
minimum nonzero quantity = 1 atom = 0.00000001 POSITION
```

残高、在庫、購入、LP、Miner受取、allowance、lock、retired、membership閾値を同じatomsで表す。格納はchecked u128、二因子積はchecked u256。価格bps等の三因子以上の比較はchecked u512又は同等の厳密有理比較を用いる。float、wraparound、飽和、未知版、負数を拒否する。

RPC/JSON atomsは正規10進文字列。UIは8桁以下の小数文字列を厳密parseし、指数表記・9桁以上を丸めて受理しない。`decimals=8`とquantity profileを応答へ結合する。旧fieldの単位を同じ版で変えない。zero-transfer等の既存意味は保持する。

新市場の供給は従来どおり500,000 POSITION、初期在庫50,000,000,000,000 atoms。virtual reserveは現行curveと同じ10,000,000 MISAKA。実入金がなければreal reserve=0、seed_locked=0、holder=retired=0。virtual reserveを現金化せず、無償holder配布や新たなseed待機を設けない。既存市場のreserve・holder・永久LP履歴は初期値へresetしない。

## 4. Coinbaseを一回分割する

通常producerは元の受賞receiptと選択枝の原資・予算から既定配分を適用する。未成熟出力の支出可能化は元の成熟条件で行う。隔離profile専用BASE入力を通常の原資発見や配分の前提にしない。

### 4.1 共通の分母

Cは、共通価格付け・発行上限により認証され、同じcanonical sourceへ結合された**通常coinbaseの配分対象新規発行予算**である。取引fee、slash、廃止burn、返金を含めない。将来の市場失敗・未発行取消を見て過去のBFT/検証役務配分を循環的に再計算しない。

Cのsource key・配分単位は事前profileへ固定し、利用者が任意分割してfloor手数料や配分を変えない。同じCをnetworkと各modelの両方で二重に処理しない。

### 4.2 整数予算

MISAKA最小単位の整数で次を一度だけ計算する。

\[
F=\lfloor50C/1000\rfloor,\quad P=\lfloor50C/1000\rfloor,
\]
\[
A=\lfloor200C/1000\rfloor,\quad J=\lfloor200C/1000\rfloor,
\]
\[
D=C-F-P-A-J,\qquad B=D+J.
\]

FはBFT5%、PはPanel5%、AはMISAKA側LP20%、JはLP用POSITION購入20%、DはMiner等のPOSITION購入50%と通貨端数。Bは合計購入予算であり、名目70%。常に `C=F+P+A+J+D=F+P+A+B`。Dを独立にfloorして端数を失わない。DそのものをMISAKAでMinerへ渡さない。

これは割合をCへ一度適用する方式である。5%控除後の残額へ再び5%等を掛けたり、Cとは別に追加の50%・20%を徴収したりしない。

### 4.3 複数モデルと役務配分

一つのCが複数モデルを含む場合も上の5legを一度だけ固定する。認証済みmodel配分重みに対し、厳密有理比のfloor後、余剰を最大剰余順で相異なるmodelへ1 atomずつ配る `apportion` を用い、同率ならcanonical model ID順とする。

追加のMiner用予算を `E=D-2J=C-F-P-4J` とするとEは非負で、名目10%Cと通貨端数を含む。`J_i=apportion(J)`、`A_i=J_i`、`E_i=apportion(E)`、`D_i=2J_i+E_i` と結合して配る。これにより全legの総和を保ち、`J_i>0`なら`D_i>=2J_i`となる。DをJと独立に丸めてLP購入だけが正・Miner原資0となる分配を避ける。D_iの理想的な重み按分との差は最大約3 atomsになり得るため、全legで1 atom未満とは主張しない。

各市場は `B_i=D_i+J_i` で購入し、その実予算比 `J_i/B_i` でLP数量を決める。個々のmodelで5%/5%をもう一度引かない。単一モデルの場合は添字を省略できる。global Cが正でも、あるmodelの `B_i=A_i=0` は起こり得る。このmodelはquote・除算より前にno-opとして扱い、receiptを作らない。0/0を評価せず、正の配分だけをdust検査する。

Pの全額はPanel役務のMISAKA原資とする。元assignment、完全再実行承認、成熟、受取先、整数端数を版付き支払planに結ぶ。選出外の公開反証は個別Courtの40%枠から元offenceに結び付けて精算する。D内の採掘役割にはPOSITIONで支払い、P・Fの役務を重複計上しない。

Fは[RFC-0017](0017-model-stop-and-retirement.md)のBFT継続役務planでMISAKA配布する。未設定の受取資格・planをcallerが選べず、元の有限予約・期限・責任を満たしてから支払う。MainnetではFの確定済み権利と未設定分を分け、未設定分は元の期限・残余規則で一度だけ処理する。委員不在、plan未設定、受取遅延でも他の配分・次Jobを進める。再配分、追加発行、委員署名待ちによる全体保留を禁止する。

### 4.4 検証報酬の分離

canonical予算割当時にP、F、市場原資B+Aを用途別に予約し、元原資の消費は一回だけ記録する。正当に成立した検証報酬は、採掘報酬のPOSITION決済失敗又はモデル廃止によって取り消さない。裁定待ちの検証役務資金も専用予約へ残し、Minerの未確定報酬へ混ぜない。

市場の成功はP/Fの正当性の代用ではなく、市場失敗も既に成立したP/Fを消す理由ではない。未成立分は元の役務契約・有限期限で精算し、追加の発行や他modelからの補填を作らない。

## 5. 購入・LP・採掘POSITION配布

入力は同じmodel/pairのr=real MISAKA、V=virtual、s=旧seed下限、U=curve POSITION atoms、H=holder合計、Z=retired。`X=V+r>0`、`r>=s>=0`、`U>=1`、`U+H+Z=S`を要求する。

\[
X_1=X+B,\quad U_1=\lceil XU/X_1\rceil,\quad q=U-U_1=\lfloor BU/X_1\rfloor.
\]
\[
L=\lfloor qJ/B\rfloor,\qquad M=q-L.
\]

LはLPへ戻すPOSITION、MはMiner等へのPOSITION。Cが20で割り切れる単一モデル例ではJ/B=2/7になる。**端数を含む実予算比を規範とし、全入力にq*2//7を適用しない。** 旧q/4、購入後reserve比の `floor(AU1/X1)`、余剰POSITION burnは使わない。POSITION端数はMへ残す。

\[
r_2=r+B+A,\quad U_2=U_1+L=U-M,\quad H_2=H+M,\quad Z_2=Z.
\]

PとFをreal reserveへ加えない。内部購入・LP・採掘報酬配布のAMM feeは0。Vとsは不変。Dをさらに買う別取引を重ねず、B一回の購入でqを求める。

購入、LP両脚、Mの各採掘受取先・hold、receipt、市場原資の予約消費を同じnative journalでcommitする。中間状態への外部取引・callback、後段失敗後の部分commitを認めない。独立に成立したP/Fの役務予約・支払権は市場journalの失敗で失わない。

元の成熟・liability hold前にMをavailableへ出さない。`miner_position_atoms` と検証/BFTのMISAKA額をasset型で分離し、旧MISAKA `miner` fieldのbytesをPOSITIONへ読み替えない。

## 6. 通常売買の市場手数料は5% burnのみ

2026-12-21 改定。全モデル共通で通常売買のgross MISAKA額Gに対し、

\[
burn=\lfloor G/20\rfloor,\quad creator=0,\quad net=G-burn.
\]

名目netは95%。端数はnetに残す。登録者向けの旧1%をburnにもBFTにも加算しない。coinbaseのBFT5%と恒久廃止時の100%burnは別勘定とする。

新規則はネットワーク定義の `palw_moe3_burn_only` 以降の受付DAAで適用する。公開発効点は未指定。設定なし、または発効前に受け付けた契約は従来どおり登録者ありで `floor(G/100)` を正規のowner・contributorへ配り、登録者なしで0とする。旧契約で必要な受取先の照合、既発生の債務、undo/redo、IBDを保全する。板の手数料規則は板の開始時に固定する。既存の板の途中で料率を変更せず、新規則で開く板には開始時までに新規則を適用する。§9の報酬原資の期限後消却とは独立に扱う。

購入はnetをcurveへ、売却はcurve算出grossをreal reserveから一度出してburnと売却者のnetへ分ける。実reserve・旧seed制約を守り、virtualを現金化しない。直接POSITION移転にAMM feeを課さず、通常network fee・署名・nonce・allowance・lockを適用する。送金で登録者権、bond、claim責任、EXEC creditは移動しない。

Courtによる個別不正の確定slashは、実回収MISAKAの40%を正規の選出内外の発見・立証者へ配り、残り60%をburnする。これはcoinbaseの検証報酬5%に加える別原資であり、BFT恒久廃止100%burnからの報酬ではない。受取資格と一回性はRFC-0017に従う。

## 7. 永久LPと恒久廃止の限定例外

LPはAとLの固定量拠出であり、比例LP持分を発行しない。通常withdraw、redeem、transfer、approve、owner/admin引出し、LP fee請求を持たない。AとLは通常swapに利用でき、Aをseed_lockedへ加えない。LP累積拠出額は現残高・償還額ではない。

非償還receiptはmodel/pair/profile、単位版、source/settlement ID、D/J/B/A/q/L/M、受取先、前参照・後市場値を結合する。自身を含むglobal post-state rootを内部へ置かず、外側native rootで認証する。receiptは供給又は別vaultの追加残高ではない。

RFC-0017の正規恒久廃止だけは、対象poolの**現存real MISAKA全額のburn**を許す。歴史的な20%累計又はvirtual額を焼却額にしない。これは誰かへの引出し権ではなく、BFTも没収資産を受領しない。既確定holder POSITIONの数量は保存されるが、市場閉鎖・実reserve消失により同poolで換金できなくなる。

## 8. 数量保存・例・価格

\[
C=F+P+A+B,\quad q=L+M,\quad U_2+H_2+Z_2=S.
\]

`1<=U1<=U2<=U`、`K2=(X+B+A)U2>=K1=(X+B)U1>=XU`。これは一回の算術であり将来価格、換金額、MEV安全性の保証ではない。固定予算比でLPを入れるため、購入直後との価格一致・価格不低下を保証しない。

説明用にV=0、r=1,000 MISAKA、U=10,000 POSITION、C=1,000 MISAKAとする。

| 項目 | 結果 |
| --- | ---: |
| Miner等の購入原資D | 500 MISAKA |
| LP用POSITIONの購入原資J | 200 MISAKA |
| 合計購入B | 700 MISAKA |
| LPのMISAKA A | 200 MISAKA |
| Panel P | 50 MISAKA |
| BFT F | 50 MISAKA |
| 購入q | 4,117.64705882 POSITION |
| LPへL | 1,176.47058823 POSITION |
| Miner等へM | 2,941.17647059 POSITION |
| 終了real reserve | 1,900 MISAKA |
| 終了curve在庫 | 7,058.82352941 POSITION |

50%と20%は購入原資の配分であり、POSITIONの時価又は売却額が500/200 MISAKAになる保証ではない。開始価格0.1、購入直後約0.289、LP後約0.26916667 MISAKA/POSITIONとなる。実際の新市場のVや供給をこの例で変更しない。

## 9. quote・小額・有限終端

SnapshotはCのsource、profile/quantity版、model/root/pair、D/J/A/P/Fの配分record、受取plan、quote anchor・鮮度、金額上限、価格影響/slippage、処理順序、原期限、最大再評価回数、一回キーを固定する。抽選後に版・受取先を付け替えない。

`min_miner_position_atoms` はLP控除後Mへ、別の `min_purchase_position_atoms` はqへ適用する。実行時canonical stateから再計算する。未知又は未設定のpolicyを受理せず、多因子比較は§3の幅を守る。

C=0は市場・配布・receiptのno-opであり、元の仕事条件は免除しない。正の市場予算でB/A/J/D/q/L/Mの必要量が0なら市場決済を全体未commitの `LiquidityDust` とする。P/Fは整数floorで0になり得るが、そのために正当な別役務支払を作ったり没収したりしない。

dust、quote逸脱、slippage又は資源不足は元の有限期限内だけ保留・再評価し、未成功終端で未使用市場原資を元契約どおり精算する。既に成立した検証/BFT役務のMISAKA権利は独立に保持する。無期限pending、期限reset、LP省略、直接MISAKA fallback、追加mint、無断poolingを認めない。dustはMiner不正の証拠ではない。

### 9.1 新規発行原資の期限後消却（2026-12-03 採択）

適用境界はネットワーク定義に固定する `palw_moe3_market_burn_v2` の原資ブロック DAA とする。公開網の開始高は別途決定する。境界より前の原資には発行時の契約を適用し、元 outpoint、発行額、未配分額、未決役務、成立済みの受取権を保持する。処分権限を特定できない旧残額は拘束を維持する。

境界以降の原資は `MOE3SRC2` で要求する。原資ブロックの worker 支払先は v2 の識別子、genesis、claim、attempt、署名済み EXEC close・slot・reservation から導出する。award はこの支払先と当該 job の coinbase 出力を照合する。元 slot が署名した model、quote anchor、価格・数量制限、開始 DAA と終了 DAA、および原資時点で認証済みの役務 plan を維持する。市場へ支出できる上限は同一原資の B+A。成立済みの Miner の POSITION、Panel・Validator 等の役務報酬、未決役務の予約、同じ出力に含まれる取引手数料は消却対象から除外する。

初回の購入・LP が全体成立しなかった原資は claim 単位で保持する。各 selected block で、前回の cursor に続く claim を順に最大一件再評価する。初回を含め一つの原資を同じ DAA で二度価格付けしない。評価回数の上限は署名済み開始 DAA から元期限までの整数 DAA の個数とする。元期限は inclusive とし、期限後の購入を禁止する。期限超過分は期限 DAA、同値なら claim ID の昇順に毎ブロック一件を必ず処理する。同時満期で順番を待つ原資は支出不能のまま保持する。

v2 原資では、受賞時に確定した Panel 配分と事前認証済み plan による BFT 配分を既存の支払キューへ登録し、その合計を元出力の一回限りの役務引落額とする。受賞 coinbase を受理する直後の選択遷移で元出力を消費し、役務引落後の残額を同じ支払スクリプト・coinbase 属性・元 DAA の出力へ移す。残余 outpoint は役務専用 domain、元 outpoint、claim から導出する。キューに残った支払権はその引落額で裏付けられ、既存の順序で coinbase へ支払われる。引落額ゼロの場合は元出力を保持する。plan 未設定の BFT 枠と手数料は残額に含む。

期限後処理は親状態の未使用市場 leg、発行時の outpoint・出力額、v2 支払スクリプト、一回消費索引を照合し、役務引落後の残余出力（引落額ゼロの場合は元出力）を UTXO 集合と multiset から除く。残額が正なら同じスクリプト・coinbase 属性・元 DAA で一つの残余出力を置く。残余 outpoint は元 outpoint と claim からドメイン分離して導出する。入力額と残余出力額の差だけを実消却額として、元 claim の終端 receipt と累積消却額へ記帳する。未発行取消の計数は別に保つ。支払済みまたは消却済みの市場 leg は再実行できない。reorg は UTXO 差分と native journal の両方を元に戻す。

役務 plan は当該原資に適用できる期間開始前の認証済み plan に限る。plan が欠けていた既発行原資は元期限経過後も元の受取権・責任とともに拘束額を保持する。市場消却の残余出力がこの額を引き継ぐ場合、受賞 receipt は元 outpoint を、消却 receipt は残余 outpoint を指す。後日の plan で受取先を変更する権限は生じない。

供給索引は選択中の UTXO 差分、供給額、virtual tips を一つの書き込みで更新する。`getCoinSupply` の循環供給量は既存の対象出力規則に従った現在額であり、消却や reorg によって減少する。claim 別の消却額と累積市場消却額を同じ選択状態で照会できる。

## 10. 会計と移行の検証

同じsourceの一回分割、model按分、dust、価格変化、容量上限、購入とLPの原子性、既成立役務支払い、retirement、undo/redoを検証する。旧claim・旧数量単位・旧署名を新規仕様で再解釈しない。新規のmarket・ledger・移行schemaは明示したactivationを必要とする。

### 新規原資の市場成立と役務支払の会計

新規 v2 原資では、受賞ブロックを選択親として取り込む際、Panel と成立済み BFT 向けに支払キューへ計上した合計を元の coinbase UTXO から控除する。市場購入が成立したブロックを選択親として取り込む際には、購入額と LP 現金脚の合計を同じ原資から控除する。実 reserve の増加額と手数料は、成立した市場取引の内訳に従う。同時に成立する場合は役務を先に控除する。期限内の再試行による成立にも同じ規則を適用する。市場への振替と役務の支払いは burn 累計に含めない。

各控除は元入力の残額だけを同じ拘束スクリプトの出力へ引き継ぐ。残額がゼロなら出力を作らない。残額の outpoint は用途別ドメイン（役務 `MISAKA/MOE3/service-remainder/v2`、市場成立 `MISAKA/MOE3/reserve-remainder/v2`、期限後 burn `MISAKA/MOE3/expiry-remainder/v2`）、直前の入力 txid、4-byte big-endian index、Claim ID の順に連結した SHA3-512 を txid とし、index を 0 とする。原資に含まれる手数料、支払条件が成立していない役務分には元の拘束が継続する。

同じ適用境界以降に受理する通常 Buy では、署名者・genesis・取引内容から導く入金先と、指定 outpoint の額を照合する。受理した入金出力全額を UTXO 差分と MuHash から同時に除き、注文の成立時には市場配分、未成立時には同一支払人への返金債務として一度だけ使用する。既に受理済みの旧注文には適用しない。

RFC-0009の事後Court契約による正規Final・受賞は通常のMOE3決済を開始できる。後日の成立反証は元責任lotから回収する。過去の正規決済や第三者のPOSITION取引の逆仕訳を発生させない。旧契約の支払条件は元の受付版で検査する。

### 新契約の拘束原資と経済決済（2026-12-05 採択、公開未有効化）

受賞時に原資outpoint、元Claim・Ticket・予約・支払先、発行分とその他の残額、各legの上限、元quoteと会計版を一回キーで拘束する。会計は受賞ブロックのPALW状態とUTXO差分で同時に成立する。未成熟の50/20/20/5/5原資は役務支払い、POSITIONの売買や移転、流動性reserve、exportの支出可能残高に入らない。

[RFC-0015 §11](0015-dag-blocks-and-settlement.md#11-事後court付き有償g14の受賞と経済成熟2026-12-05-採択公開未有効化)の経済成熟後に、元条件の範囲で市場と役務の各legを一度ずつ決済する。従来の即時市場反映・次ブロックretryをそのまま適用しない。成熟が価格・期限条件を越えた市場legは元条件の期限処理へ送る。期限処理は拘束原資の会計に記録し、支出可能化には経済成熟および元の決済条件を要する。未受賞Ticketの失効は元予算の解放に限り、受賞済み市場legのburnとは別に記録する。元quoteを事後に延長しない。

### v5拘束原資の部分精算と残額（2026-12-07 隔離実装規範）

元原資の発行版とCourt v5の拘束は独立の軸とする。RFC-0015 §11.2.1–11.2.2の新しい処理境界以降、成熟したv5原資の役務・市場・期限処理にも既存の用途別remainder domainを適用する。domain名のv2は残余IDの導出方式であり、original-v1原資をexpiry-v2へ昇格させる印ではない。元source policy、EXEC slot、未配分額、未設定BFT枠と手数料を各receiptに保持する。

成熟時点で成立している元役務planへの支払は市場購入と独立して一回行う。市場が価格・dust・容量条件を満たさなければ市場legを拘束残額へ残し、元期限内の次の循環選定で再評価する。同じ原資を同じDAAで二度価格付けしない。購入不成立だけで役務権を取り消したり、役務支払済み額を市場原資へ加えたりしない。役務受取人と合計は元LockedAwardのplanに固定する。plan未設定のBFT分を後から別planへ付け替えない。

一回の候補では元入力から役務額を先に引き、その残余を市場入力とする。市場成立時は購入額とLP現金脚だけをreserveへ移す。元期限を過ぎたoriginal-v1は市場を未成功終端とし、市場legを同じ拘束scriptの残余へ保存する。expiry-v2だけは元市場legの実額をburnし、役務・未設定枠・手数料を除外する。元期限当日の正常購入は許可し、翌DAA以降は禁止する。期限判定は元quoteを使い、成熟が遅れたことを延長理由にしない。

残余は直前の入力outpointとClaimを用いる既存service/reserve/expiry-remainder domainで逐次導出する。金額ゼロの控除では入力を移さず、残額ゼロでは出力を作らない。正の残余は元の拘束script、is_coinbase、実UTXOのblock_daa_scoreを維持する。IssuedFunding.source_daaをこのUTXO属性へ代入しない。入力額は役務debit、市場reserve振替、実burn、最終拘束残額の和に等しくなければならない。

用途別debitはkernel table 212の `MOE3/v5/maturity-debit/ || Claim ID || kind:u8` に置く。kindは0=役務、1=市場reserve、2=期限後burnとし、1と2は同じClaimで共存できない。全recordは版1、成熟receiptのblock、処理block/DAA、元入力outpoint/額、元UTXO DAA、debit額、残余outpoint/額をBorshで結合し、残余無し231 B／有り307 Bとする。市場決定は `MOE3/v5/maturity-terminal/ || Claim` の74 B（version:u8、kind:u8、block:64 B、DAA:u64）へ保存し、kind1=fill、2=元v2 expiry、3=元v1保管を区別する。価格再試行は `MOE3/v5/maturity-price/ || Claim` の72 B（block、DAA）を保存し、fillには同じblock/DAAの価格記録を必須とする。original-v1の市場未成功終端はburn recordを作らず、AwardReceiptの元未配分額と残余を保存する。

新規成熟でMaturityReceiptを一度保存した後も、新しい市場効果の前には同batchのCourt・停止・元期限と残余所有を再検査する。既に成立した支払queueや第三者POSITIONを後発反証で逆仕訳しない。反証成立時に未成熟又は未支出のどの報酬legを没収するかは別判断であり、本項は没収・再配分の権限を追加しない。

### 新規GC2契約のworker D失権と残額保全（2026-12-07 採択・公開未発効）

適用は、新しいGC2 owner署名が独立full profile内の版1失権規則と将来のfrom_daaを承諾し、その元Original受付と同じ遷移でimmutable contract-sourceを保存した契約だけとする。後から到達したDAA、旧registrationの包み直し、既存LockedAwardへのmarker追加による昇格を認めない。GC2 markerの読者は、full profile、署名対象登録、元Original、EXEC close・slot・reservationと原認証文脈を再照合する。marker不在は旧契約として扱い、矛盾したmarkerを旧契約へ降格して受け入れない。

元Claimについて最初の正規Court反証が確定し、まだ経済成熟・市場執行されていない場合に限り、workerのPOSITION購入予算Dだけを失権burnする。単一modelの元AwardReceiptから `D = purchase - lp_cash` をchecked arithmeticで計算する。LP購入JとLP現金Aはそれぞれ元lp_cashであり、反証後も `J+A = 2*lp_cash` を元custodyへ残す。C=100、元fee等7なら、D=50だけを実元UTXOから引き、残額57（LP40、P5、F5、その他7）を保持する。責任bond回収、Courtの40%/60%配分、通常取引feeとは別原資であり混算しない。

この処理は元AwardReceipt、LockedAward、IssuedFundingのbyte列を変更しない。新しいimmutable loss receiptが元市場注文の終端を示し、縮小quoteの作成、LP注文への付替え、worker POSITION発行、既発行POSITIONや確定済みreserveの逆仕訳を許可しない。G05の同じ親L/cursorから選ぶ一件だけが処理対象であり、新しく同候補にできたLをその場で失権・成熟させない。候補Court後に原資格を照合し、別carrier・duplicate・同じClaimの再訪ではDを再処分しない。

LP/P/F/feeの処分権をDの失権から導かない。特に本処理対象のv5 LockedAwardでは、元v2市場expiryも元Claimの経済成熟とCourt資格を必要とする。反証Claimにはその条件が成立しないため、**反証と元期限超過だけでLP残額をburnしない**。独立したexpiry権が元契約から立証されない間は、original-v1/v2ともLPを元拘束のまま残す。既存の非v5 expiry規則をこの追加で変更しない。将来正当に成立する元権限の実行があっても対象は残額だけであり、Dを二度burnできない。今回の版1では新LP expiry rowを受理しない。

Panelの元draw・完全再実行承認・二者署名済み支払先と、BFTの元source期間より前の認証済み役務planは保持する。ただし受取planの存在だけを、反証後の独立した履行・成熟receiptと扱わない。現v5の支払gateはClaim全体の成熟に結合しているので、本失権処理では新しいP/F支払queueを作らない。既払いqueueは戻さず、未成立分・plan未設定分は各元予約へ残す。反証後の履行別実支払や残額最終処理は、元資格・期限・責任を満たす独立gateを立証してから行う範囲として残す。単なる残額保管を実支払完了と報告しない。

kernel table 212の `MOE3/v5/worker-forfeit/ || Claim` に版1の固定幅loss receiptを置く。Borsh順は、version:u8、protocol_profile/rules_id/authorization_digest/award/first_refutation_digest/処理block（各64 B）、処理DAA:u64、元input outpoint（68 B）、input額/実UTXO DAA/source DAA/D/残存LP市場額（各u64）、任意残余outpoint・額とし、残余無し502 B／有り578 Bとする。authorization digestはGC2 sourceの全固定fieldsを `MISAKA/MOE3/worker-forfeit-authority/v1` で、first-refutation digestは正規Qf1RefutationReceipt全文を `MISAKA/MOE3/worker-forfeit-refutation/v1` でSHA3-512に拘束する。未知version・未知row・orphan receiptを拒否する。

正の残余outpointは `MISAKA/MOE3/worker-forfeit-remainder/v1`、直前input txid、4-byte big-endian index、Claimを連結したSHA3-512をtxidとしindex=0で導出する。候補block hashやnonceを導出へ入れない。同じ元拘束script、coinbase属性、実UTXO block_daa_scoreを保存し、source_daaとの等置を要求しない。Dの実burn累計は `MOE3/v5/worker-forfeit-total` のu128へ記録し、通常市場expiry累計や責任bond回収と区別する。

Loss receipt、元市場注文の終端、用途別残額、D累計、実UTXO除去・残余作成、MuHashを同じPALW/native・UTXO候補journalで確定する。元入力と合成UTXOの不一致、残余衝突、保存則違反、認証不足では候補全体を破棄する。undo/redoと同一点のpruned/startup復元で、元入力が再利用可能なまま残っていないこと、残額の額・script・元DAAが一致すること、D累計が選択中のloss receiptの和であることを照合する。

G05の専用system-work枠では、親と候補それぞれの従来9 custody行にloss receipt・D累計・first-refutationを加えた計24行と、GC2認証の各6固定幅行（各状態最大5658 B）をdecode前に計上する。raw読取上限はchecked `24*max_custody_bytes + 2*5658` とする。通常transaction Massへの架空換算をせず、実native wire scan、型付き保持領域、固定認証capture、journal出力を別に予約する。Original受入・profile採択時には元深さ、`150+216d` のsearch、`506+216d` の成熟receiptに加え、正常one-model LockedAwardの最大5921 B（固定1097 Bと、PANEL最大3行・BFT最大64行の各72 B）を収めることを確認し、後でcursorが到達してから全blockを拒否する契約を作らない。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

GC2のAwardLockedと派生POSITIONは[RFC-0015](0015-dag-blocks-and-settlement.md#gc2新規契約)のMaturityReceipt成立後に一度だけ支出可能とする。50:20:20:5:5の配分を維持し、利用者escrowと条件付き報酬、未発行枠を区別する。不成功精算は元の版付きplanを読む。 [RFC-0011](0011-gate-c-and-consensus-credit.md#gc2新規契約)。

## 最小検証GC2との接続

暫定受賞の拘束原資を支出可能な資金として再投入しない。公開反証窓と未決責任の終端、経済成熟、一回決済を[RFC-0015](0015-dag-blocks-and-settlement.md#最小検証gc2の暫定受賞と決済)に従って確認してから、元の配分則でMOE3の実支払い・市場処理・POSITION配分を確定する。

### モデル別targetを使うJobのMOE3原資

[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)を有効にした新規契約では、`W_actual / W_ref[m]` に共通の基準原資を掛けた整数額を、元予約と経済成熟を照合してMOE3へ渡す。現行の配分率・元の発行枠・POSITION市場の資産単位と一回性を維持する。モデル別の難易度係数は原資・市場・役務配分へ重ねて掛けない。既発行原資は元契約で精算する。


### 最小検証GC2版2の固定役務料金と5%枠の精算

利用者が採択した追加判断 [固定役務料金とPanel 5%原資の精算](../../PALW_MINIMAL_GC2_FEE_SETTLEMENT_DECISION.ja.md) を、新規 `JobOfferV1.version=2` とその署名済み review terms に適用する。既存T12・P2・旧Jobの署名、配分、発行・支払時点、保存形式は変更しない。

名目報酬 `C` は、当該Jobの元profileの基準額 `R_base`、元 `W_ref[m]`、Minerと両席についてNodeが完全一致を確認した実CCUから計算する。最新target、最新モデルmeter、現在のスケジュールsubsidyへ差し替えない。元の最大CCUに対する予約と、実CCUに対する報酬の差は未消費予約であり、役務へ追加支出できる資金ではない。

従来と同じ整数配分でPanel枠 `P=C/20` を求める。元Jobに固定されたG14・Gate Cの役務に対し、選択枝の通常UTXO受理で実際に支払った固定料金の合計を `F` とする。対象は元offer、allocation、役割・選出位置、署名者、元Bondの支払先、元payer、正確な金額、実受理点を結ぶ一回receiptに限る。見積り、予約、mempool送信、署名済みだが未受理の取引、通常tx手数料はFへ含めない。

正常Jobの元payerへの精算額は `R=min(P,F)`、不発行額は `U=P-R`、実発行は `C-U` とする。他の4配分は名目Cから元規則のまま求める。G14・Gate Cへは専用fee UTXOから既に固定料金が支払われているため、従来Panel支払キューを追加しない。通常tx手数料、FのうちPを超える額、締切後の支払いは元署名payerの負担であり、追加mint・役務者への二重払い・責任Bondからの無断回収を行わない。

元Job署名前に `fee_finalization_daa` を明示する。これは元Original受付の最終DAA以上で、元quoteと元PostFinal契約から導いた最終受賞DAAの双方より前とし、締切後の確定と元期限内の発行の余地を残す。新版Jobは元の有限 `deferred_award` policyを必須とし、許容openの両端でOriginal受付期限が元Final期限を越えないことも署名前に検査する。期限以内に二つの成功役務が共に実払い済みならFを早期確定できる。それ以外は締切DAAを過ぎた最初の選択遷移で、実受理DAAが締切以下のreceiptだけを合算してFを確定する。同じ締切DAAで後から正当に受理される支払いを除外しないため、締切DAAそのものでは未払いを打ち切らない。確定後の追加支払いでF・Rを増やさず、元期限を延長しない。

成立済みの未払い役務権は締切で消さない。専用fee資金のlock、元署名、成功allocationと支払先、未払い・実払いの固定receiptを保持し、後払いは同じ通常payer署名経路で処理する。Job受理時にG14・Gate C各1件の固定長支払slotと固定長精算slot、元GC2 manifestの明示容量でpaddingした後続確認slotを実bytesとして予約する。空slotは金銭権限を持たず、支払時は空slotを同じ幅で埋める。未払いだけを理由にCourtやROLEの稼働席を延々と占有せず、閉じたleaseでは正の保存量増分を認めない。成功は各役割最大1件であり、その後に同じ役割を交代させて別の成功料金を増やさない。

暫定承認・Final・合意に用いる確認Workは、報酬を先に発行する条件ではない。実発行前に、元Originalと実Final、6時間Courtの終端、元GC2の正の後続Workと重複排除した深度、選択祖先、F確定を検証する。新しいsealed `MinimalRewardSourceProofV1` が当該親状態・原Claim/attempt/EXEC slot・実発行DAAを認証し、受賞適用でも同じ証拠を再確認する。従来の未成熟 `LockedAward` を新契約の先行発行へ流用しない。後続Work自身の金銭成熟待ちに確認を戻さない。

新規sourceの `MNRISS02` は名目Cを宣言し、Nodeは元CCUのCと一致させる。実coinbase出力はC-Uを基礎とする。版付け `MinimalReviewAwardReceiptV2` は元source、受賞block、Work、reservation、offer/claim、payer、F確定ID、C/P/F/R/U/実発行額を保持する。旧 `AwardReceipt.coinbase` と `panel` は元の名目配分の意味を保持し、新版sidecarが実発行と実精算を明示する。保存則 `C=(C-U)+U`、`P=R+U` をchecked arithmeticで検査する。

新版のservice debitは元source実入力からRと成立済みBFT分だけを引き、Rを元payerの支払キューへ一度だけ登録する。市場のpurchase・LP、元未設定BFT枠、同じ出力に含まれる通常手数料、原期限と用途別remainderは既存の意味を維持する。`AwardReceipt.unallocated_cash` へUを混ぜず、Uを実burnや架空の共有poolへの返還と数えない。元sourceの入力額は実支払、reserve振替、正当な市場burn、残額の和と一致する。

C=0では市場・報酬発行・精算receiptを作らない元規則を維持し、元仕事・役務義務を免除しない。元Original受理時に保存した未受賞期限索引を、元 `last_award_daa+1` で通常expiry foldが処理し、未消費報酬予約だけを一度解放する。新sourceやAwardを捏造せず、C=0を新しいI17権利の根拠にしない。正額の新版Awardについては、sealed source確認と実funding・一回Work消費が同じ最初の金銭成熟を認証した場合だけ、元SCHEDULEの発効・寿命・model/producer条件で既存I17を一度発行する。新版EXECの元ROLE所有はnative closeから読み、復元では版付sidecar・元Original・実消費・確認DAAを照合する。不成功Jobも新しいC/Pを発行せず、既に成立した正当な固定役務料金は元Jobの依頼費用として残る。虚偽CCU・虚偽承認の帰責と回収はRFC-0013 §10.4の別権限に従う。

受理・通常UTXO・source発行・service debit・sidecar・remainderを同じ選択枝の可逆journalへ結ぶ。保存時、restart、undo/redo、IBDで、元署名と締切、実払い列、固定slotのcanonicalな空状態、F不変、後続確認根拠、C/P/F/R/U保存、一回消費を照合する。旧契約にsidecarがない場合は旧額を使い、不整合な新版を旧経路へ降格させない。公開profileと発効境界の自動採択は行わない。


<a id="moe3-mev-burn-acceptance"></a>

## MOE3売買Burnの損益検算

投入資金を \(C>0\)、売買の実効Burn率を \(b_b,b_s\)、Burn前の価格差収益率を \(g\ge 0\)、その他の純費用を \(F\ge 0\) とする。取得量と売却受取額に各率が乗じられる近似では、往復後の純損益は次式である。

\[
\Pi=C[(1-b_b)(1-b_s)(1+g)-1]-F.
\]

等率で \(F=0\) の損益分岐点は \(b_{\min}=1-1/\sqrt{1+g}\)。等号では利益ゼロであり、Burnが利益を上回る条件は \(b>b_{\min}\) とする。投入100,000 MISAKA、価格差15%、両側5%ではBurn前利益15,000、Burn後利益3,787.5 MISAKA、損益分岐は片道約6.749519%。これは近似モデルの検算値であり、§6の通常取引5%は現行値として扱う。

上の式は単独の売買損益の近似である。MEVの判定には同一資本・市場・外生需要・仕事機会・評価期間の正常経路を置き、操作時と正常時の純利益差 ΔΠ を用いる。通常保有、正規の内部購入・再投資による共通の利益を除き、操作で変わる価格、Burn、報酬、還流、費用をそれぞれ再生する。正規の流入や黒字を理由に追加CoinbaseのPOSITION購入を制限しない。[MDC-24の比較試験](proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md)もこれに従う。

公開候補では、対象profile・許容する投入額・初期reserve・保有期間・期間内の市場決済原資と回数・有効な取引順序の範囲を先に明示し、操作による最大の追加利益と必要Burn率を実装と同じ整数単位の再生で求める。購入はgrossから実Burnを控除したnetを曲線へ入れ、売却は実準備金とseed制約を適用してgrossを算出する。原子化された内部購入・LP追加・配布の前後、単発と複数回の決済をまたぐ保有、取引分割と端数、低流動性、実準備金ゼロを含める。旧契約を再生する場合に限り、取引主体と同じ支配下に戻る登録者分を純費用から差し引く。必要な運用費と期間中の他の実現収益は別に記録する。

候補率はBurnの適用単位とfloorを含めて比較し、対象範囲でBurn前に正の追加利益があった操作について ΔΠ が厳密に負となる率を記録する。高いBurnによる通常売買の手取り・成立率も同一入力で比較する。対象範囲を裏付けられない、探索で上限を確認できない、又は実行可能な候補率がない場合は判定を保留する。合格条件は[RFC-0020のG14試験](0020-devnet-release-and-migration.md#mev-and-palw-recovery-acceptance)に従う。


<a id="provisional-market-replay"></a>

## LLMarket暫定売買・依存状態と巻戻し（2026-12-12 採択・未発効）

[RFC-0014](0014-exec-schedule-and-capacity.md#palw-exec-tx-expansion)のEXEC_TXを売買搬送に使用する。係数1、MOE3整数式、5% burnのみ、creator 0%、実reserve・seed制約、供給保存、報酬成熟を維持する。未確定資産の別枝間での競合はあり得るが、同一実効状態内の二重消費、負残高、virtual reserveの現金化は禁止する。

### 決済済みprefixと暫定suffix

同じ認証台帳の決済済み連続prefix Sとlatestまでの暫定suffix Pを用い market_latest=Fold(S,P) とする。settled viewはSの認証rootに対応する読取状態であり、独立資産台帳や追加mintではない。全市場・LMC・POSITION・EVMを正規の実効順序・元の整数式で再生する。

暫定入金、購入POSITION、売却LMC、別モデル再購入、移転/allowance、ネットワーク手数料・売買burn、価格・reserve・保有比率、これらに依存する報酬配分を暫定扱いとする。以前から確定した原資でも暫定価格・reserveを読んだ成果は直ちに確定しない。依存の保護判定は連続prefixを用い、取引ごとの祖先集合や全ユーザー依存グラフを持たない。未成熟採掘報酬を市場へ投入することは従来どおり拒否し、成熟済み報酬を暫定市場に投入した派生資産は市場決済を待つ。

latestで署名・nonce・残量・実reserve・min_out/max_in・期限・holdを検査し、市場内の再取引だけを許す。暫定資産を市場外LMC/POSITION送金、EVM/bridge出金、担保解放、旧契約のcreator fee外部払出し、不可逆なモデル利用権へ転用しない。初版は正規市場入口と審査済みEVM経路に限定し、任意contract/callback/delegatecall等で境界を保証できない場合は暫定資産を扱わせない。既決済原資の独立支出はRFC-0015のlatest/settled双方の照合と元holdに従う。

### A→B→C→Dの巻戻し

Aの暫定入金1,000 LMC→POSITION購入→B/Cとの移転・売買→売却LMCでDが別モデル購入。競合枝が選択され元入金が消えた場合、個別残高だけを部分修正せず実効共通祖先まで旧枝の差分をundoし、新枝の正規順序でredoする。通常reorgは共通のsettled checkpointから再実行しても同じrootになる。旧枝から外れた注文は新しい親で元署名、nonce、原資、min_out/max_in、期限を再検査し、不成立なら取消又は再見積りを表示する。管理者が元の許容価格を変更して強制成立させない。元入金に直接依存しない取引でもAMM reserveによる価格影響があるため、全suffixを正規順序で再計算する。保護済み外部履行prefixに反するreorgはRFC-0015の保全停止へ送る。

各blockの市場・UTXO/EVM・fee/burn・報酬・nonce・保有・会計差分を同一native journalに結合する。prefix promotionは全保護条件成立後に原子的に行い、再実行を理由に二重mint・fee・burnを作らない。失敗枝の約定、価格、burnを正規状態に残さない（監査記録は別）。

### 連鎖影響の有界化

暫定suffixの最大block数・tx数・変更bytes/key数、未決注文・入出金数、account/市場の暫定利用限度、保存容量・再生処理量をprofileで固定する。上限到達前に新規暫定受付を絞るか停止し、既受理責任、Court、TB1、正規採掘を保護する。未確定差分を捨てて枠を空けたり強制確定しない。独立した確定資産の通常経路は必要な条件を満たす限り継続する。保存は[RFC-0018](0018-storage-pruning-and-ibd.md#bounded-provisional-market-storage)による。

外部流出と巻戻し範囲を抑えるが、正当利用者の暫定約定取消、機会損失、価格変動、MEVを消滅させない。[RFC-0019](0019-clients-rpc-and-diagnostics.md#provisional-market-status)の表示と不可逆サービスの出金gateを適用する。

<a id="llmarket-nft-market-performance"></a>
<a id="batch-auction"></a>
### LLM model NFT の識別とウォレット表示

[RFC-0007 §2.1](0007-bft-model-admission.md#model-nft-display) により、モデルごとに委員が承認した任意の画像・名称・説明を表示できる。画像を差し替えても市場を再作成せず、上場時刻、オークション、連続注文板、POSITION の数量と権利を維持する。

## 11. LLMmodel NFT市場の上場時オークションと連続注文板

**設計採択・未実装・未発効。** 新規上場市場ごとにBFT承認を経た市場開設が選択台帳で発効した瞬間を起点とする。投票時刻や初注文には依存しない。開始前の予約は不可。上場後10合意時間は15合意分ごとに単一価格で清算し、その後は§11.8の連続指値注文板（CLOB）に自動移行する。通常売買を迂回する即時AMM経路は設けない。

§5の成熟Coinbaseによる内部購入・永久LP追加と配分、§6の手数料率、既存の決済保護を維持する。発効前の契約は元の規則で再生する。既上場市場は移行profileの明示対象のみ未決契約を照合後に連続市場へ移し、初回上場を再実施しない。

### 11.1 市場別の期間

開設からの認証済み合意経過ミリ秒をtとする。0 ≤ t < 36,000,000 では回番号は floor(t / 900,000) の0〜39。各回は左端を含み右端を含まない。t ≥ 36,000,000 では第40回を閉じてから連続市場の注文を処理する。第41回は作らない。未成立、停止、再起動、解除による期間のリセットはない。停止中の取引禁止を優先する。§11.3、§11.7の板寄せ規則は上場期間限定とする。

### 11.2 時計、予約、取消

1. §11.1の市場別時計を使う。発効profileで単調な時計の導出・前進上限を固定する。ローカル時刻、到着順、単純なブロック数に依存しない。時計が止まれば締切も止まる。
2. EXEC_TXでnetwork、版、市場、回、owner、nonce、売買方向、整数ロット数、指値、費用上限、期限を署名に結合する。買いは指値での最大支払額、売りは対象POSITIONを予約する。市場をまたぐ同一原資・allowanceの競合を正規実効順で解決する。未約定注文の予約を他の支出に使えない。署名検証と独立市場の処理は並列化できる。
3. 正規収録された回指定の指値注文のみを対象とする。取消も所有者認証と対象注文IDを要し、§11.7の取消可能期間内の正規収録で効力を持つ。変更は取消と新規予約を原子的に行う。同じownerの同一市場・同一回での両側注文を拒否する。複数ownerの共謀は別途検証する。
4. 境界に達した最初の正規状態遷移で、当該位置の新規注文・取消・内部購入より先に直前までの回を閉じる。境界ちょうどの注文は新回分だけを受理する。時計飛越時は空回を一括で飛ばし、過去回の再募集をしない。直前状態の残高、期限、権限、停止、hold、reserveを再検査する。不適格分は不成立とし、元契約の拘束を保つ。市場停止時も注文予約の終端を記録する。

### 11.3 単一価格とMOE3流動性

**注文条件**　買い指値は1ロット当たりの手数料込み支払上限、売り指値は手数料控除前の受取下限を、それぞれ以下の刻み番号で指定する。上記のmin_out/max_inは次版では約定ロット数に応じた指値と署名済み上限で検証する。部分約定を許容する指値のみを初期対象とする。

**価格単位**　1ロットをL個のPOSITION最小単位とし、整数の価格刻みkに対し買い手の支払額を1ロット当たり `100k` sompiとする。§6の買い手側burnを引いた共通清算価格pは全モデルで `95k`。売り手のgrossもpとし、同じownerの同じ回の売却合計grossに§6を一度適用して受取額を得る。注文画面に共通価格と各側の支払・受取額を併記する。L、正の整数の刻み範囲、最大刻み数を市場版に固定する。端数のある旧保有分は残高に保持し、最小ロット未満を没収しない。

**候補評価**　許可された全価格刻みで、買い指値がk以上の総ロット数をD、売り指値がk以下の総数をSとする。利用者間でまず `m=min(D,S)` を突合する。残る片側に限り、同じpでプールが反対側に参加する。§5のX、U、r、sを900秒の清算境界直前に固定し、次の全条件を満たす最大の非負整数nを求める。

| 状態 | プール差分と制約 |
| --- | --- |
| D > S | プールがnロット売却。`n≤D−S, U−nL≥1, (X+np)(U−nL)≥XU`。実準備金にnp加算 |
| S > D | プールがnロット購入。`n≤S−D, np≤r−s, (X−np)(U+nL)≥XU`。実準備金からnp減算 |
| D = S | n=0。利用者間の突合だけではプール残高を変えない |

nが正の場合、プール売却の積条件は `p(U−nL)≥XL`、プール購入では `XL≥p(U+nL)` に等しい。n=0は常に許容する。プールは未充足分をまとめて処理する。架空準備金の払出し、旧seedの侵食、積の減少を禁止する。片側だけの回でも条件を満たせば約定できる。上記は次版の一括流動性規則で、逐次AMMと同一の売買結果を仮定しない。

**選定と配分**　約定ロット数 `m+n` が最大の価格を採る。同数なら利用者間のmが大きい順、締切前の曲線価格との差 `abs(pU−XL)` が小さい順、最後にkが小さい順で一意に決める。全候補ゼロなら未成立で価格を更新しない。各側で買いは高値、売りは安値を優先する。同値の限界注文はownerごとにまとめ、残りを数量比例で切り捨て、余りを剰余降順、同値なら完全長owner ID昇順で1ロットずつ配る。同一owner内は正規注文ID昇順。受信の早さに価格優先権を与えない。

### 11.4 一回決済と復元

約定分だけに売買手数料を課す。プール自身には利用者手数料を重ねない。取消・未約定・部分約定の残量は当該回で終了し、未使用予約を解放する。自動繰越は行わない。受付・取消の通常ネットワーク費用は別に扱う。別市場への再投資は清算結果の反映後に新しく予約する。

通常売買だけを取り出し、`買い手支払総額 = 売り手受取総額 + 両側burn + 実準備金増減` と `買い手取得量 + プール在庫増減 = 売り手引渡量` を照合する。増減は符号付き。例えばk=100で利用者同士が1ロット約定すると、買い手の支払10,000から500をburnし、売り手のgrossは9,500。さらに475をburnし、売り手の受取は9,025、burn合計は975、登録者分は0 sompiとなる。実準備金は変わらない。

市場・回・選択枝・入力rootに結合した結果、価格、配分、失効、予約解放、手数料、プール差分を同じnative journalへ原子的に保存する。決済済みprefixと暫定suffixの保護を継承し、再編時は旧結果を戻して再計算する。[MDC-24](proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md)の対象は確定・成熟済みの適格burnだけとし、一度だけ計上する。15分の清算と120合意秒の報酬更新を独立に扱う。

### 11.5 容量・検証・発効

各回の注文数、owner数、価格刻み数、全市場合計の検証量、差分bytes、メモリを有界化する。受付時に最悪時の一括清算・取消・返却枠を予約し、超過する新規注文だけを拒否する。計算は検査付き整数演算とし、全価格の参照計算と最適化版で同じ結果を要求する。

同じ時刻付き注文・取消・内部購入履歴を上場40回と連続市場で再生する。各市場で片側のみ、指値不一致、同値多数、締切前の集中取消、停止・時計飛越、再編、売買と内部購入の競合を含める。実測では注文量ベースの約定率、利用者間比率、プール依存、価格乖離、拘束時間、締切処理のp95/p99、PALWへの影響、§10の資産保存とMEVを確認する。薄い市場を集計値に埋め込まない。実測分布と目標が合わない場合は発効を保留し、間隔の変更には再採択を要する。

旧DB・履歴再生、再起動、Pruned IBD、4台のroot一致、二重支払い防止、料金・流動性・容量パラメータを検証し、Fenceを経て有効化する。公開網の時計設定・発効DAAは未確定。

<a id="batch-performance"></a>
### 11.6 Mainnet初回公開の必須条件（採択・実証待ち）

LLMarketのLLMmodel NFT市場では、15合意分の各回について次の8項目をすべて満たす。標準ノードの要求性能を据え置き、反復計算、状態複製、永続化の回数を減らす。コア増設、メモリ増量、高速ストレージへの交換を合格の前提にしない。

1. **市場専用ネイティブ実行エンジン**。受付、取消、締切、清算、決済を全ノードで同じ状態遷移として実行する。変更のある市場と期限到来分だけを処理し、空の回の進行も再現する。
2. **価格別累積数量と差分集計**。指値ごとの売買数量を受付・取消・巻戻し時に差分更新し、締切時に価格順の累積需要・供給を作る。注文原本から索引を再構築できること。
3. **決定論的な高速清算**。価格ごとの全注文再走査を排除する。候補を省く場合は注文境界の間でも変わるプール約定量と同点規則を考慮し、§11.3の全価格参照版と価格、個別配分、端数、全会計差分を一致させる。
4. **署名検証キャッシュ**。方式・規則版、ドメイン・チェーン、公開鍵、署名対象と署名の完全一致に限り暗号検証成功を有界に再利用する。権限、nonce、未使用性、期限は毎回確認し、ヒットで合意上の検証量を割り引かない。
5. **所有者別の資産予約と差分集約**。市場横断で所有者・資産別に予約総額を管理し、注文別の拘束と解放を追跡する。未決済収入の先取りと同一原資の重複予約を防ぎ、個別丸め後に差分を集約する。
6. **DB一括書き込み**。§11.4の結果、予約、残高、索引、巻戻し情報を同一の原子的更新で確定する。中断後も更新前か更新後の状態だけを復元し、再実行で二重計上しない。
7. **メモリ・CPU・検証量の上限管理**。§11.5の予約に最悪時の演算数、署名検証量、作業領域を含める。合意判定には決定論的な量を使う。ローカルのキャッシュ、待ち行列、並列度にも上限を設け、実測時間や空きメモリで台帳結果を変えない。
8. **PALWと市場の同時負荷試験**。同一機材でPALW単独、参照版併走、最適化版併走を比較する。複数市場の同時締切、単一市場集中、大量取消、キャッシュ全失効、上限到達と超過を含める。

試験前に機材、資源制限、入力履歴、負荷、反復数、許容遅延、PALW低下率と資源上限を固定する。受付・取消・清算・DB反映のp95/p99、CPU時間、ピークRSS、検証回数、DB書込量、滞留件数、PALW処理量と期限逸失を記録する。上限内の連続回で滞留を累積させず、参照版より締切処理のp99を短縮し、事前の全基準と§11.5の復元・一致条件を満たすこと。未測定・閾値未決定では公開合格としない。

<a id="auction-controls"></a>
### 11.7 注文情報と受付終了の制御（設計採択・パラメータ未採択・未発効）

[Cboe Europe](https://www.cboe.com/markets/eu/equities/trading/periodic-auctions-book)の集計表示と[HKEX](https://www.hkex.com.hk/Global/Exchange/FAQ/Securities-Market/Trading/CAS?sc_lang=en)の取消禁止、ランダム終了、価格制限を組み合わせる。§11.2の回と清算時刻は固定し、注文受付だけを早く閉じる。次表は隔離比較用の合意秒。境界では状態遷移を注文処理より先に行う。

| 回内の経過 | 新規指値 | 取消・変更 |
|---|---|---|
| 0以上600未満 | 可 | 可 |
| 600以上750未満 | 可 | 不可 |
| 750以上900未満 | ランダム終了前のみ可 | 不可 |
| 900到達 | 清算後に次回または連続市場へ | 移行先の規則 |

**ランダム終了。** 市場ごとに一度閉じた受付は同じ枝の同じ回で再開しない。終了後の新規注文を拒否し、既存予約は清算まで保持する。過去の受理を遡及取消しない。候補方式は最終150秒を等幅の区間に分け、各区間開始時に残り区間数をRとして条件付き確率1/Rで閉じる。最後の区間開始で必ず閉じる。時計飛越時も通過境界を順に適用し、900秒到達時は必ず閉じる。乱数は回・境界・規則版に拘束された合意上の検証可能な値を使う。将来の締切を予測できる公開済みseed、生成者が選べるブロックハッシュ、ローカル乱数は禁止。区間幅、乱数供給、欠落時の決定論的処理、再編時の再現と選別耐性が確定するまで発効しない。

**表示。** 標準の市場情報RPCと画面は§11.3による予想価格・予想約定量だけを定期更新し、個別注文一覧を配信しない。未成立時は価格なし・数量ゼロ。本人の注文照会は別扱い。差分索引を再利用し、注文ごとの全件再計算を避ける。更新間隔と少数注文時の表示抑制条件を事前固定する。表示は参考値であり、清算入力に使わない。公開EXEC_TXや予約差分から注文を復元できるため、Botに対する秘匿保証はない。封印入札は別途採択を要する。

**価格制限。** 回開始時に市場別の基準価格と上下限を整数刻みで固定し、範囲外の新規指値を拒否する。§11.3の清算候補も同じ範囲に限定し、成立しなければ未約定として返却する。基準の候補は直近の確定済み清算価格。初回・長期不成立時の代替基準、薄い市場での操作耐性、幅、丸め、連続張付き時の再開規則は発効前に採択する。内部購入の契約は変更しない。

**受入条件。** 固定締切版と同じ履歴で有効受付時間、両側成立率、直前集中、取消誘導、価格帯による不成立、公開台帳を読む参加者の利益差を再測定する。境界前後、時計飛越、乱数欠落、選択的収録、再編・再起動で受付集合、予約、清算結果の4台一致と§11.6の負荷条件を確認する。

<a id="t13-market-latency"></a>
### 11.8 連続市場の通常売買

[Hyperliquidの注文板](https://hyperliquid.gitbook.io/hyperliquid-docs/hypercore/order-book)を参考にする。PALW・GHOSTDAGの正規実効順を基礎とし、取引所サーバーやノード受信時刻による順位付けを行わない。

1. **切替**。第40回の約定、残量失効、予約解放と段階更新を原子的に保存する。未決済債務を維持し、空の連続板から開始する。未成立でも移行し、架空の始値を作らない。署名には市場・版・段階と上場時のみ回番号を拘束する。段階違いを拒否する。時計飛越時は経過した回を順に閉じる。
2. **取消優先**。正規実効ブロックごとに市場処理開始時の期限切れを解放し、既存注文の有効な取消を新規注文より先に適用する。各群内は正規実効順、取引内は操作番号順。過去ブロックの約定には遡らない。同一ブロックの新規注文を先行取消できない。署名、nonce、原資、依存関係を満たさない操作は拒否し、未成立の取消で資産を解放しない。変更は取消と新規登録に分け、旧順位を継承しない。
3. **約定**。新規指値ごとに対向する最安売り・最高買いから指値が交差する限り、既存注文の刻みkで順次約定する。同値は正規実効ブロック順・群内順・操作番号順のFIFO。部分約定した既存残量の順位は維持する。自己約定に達した時点で新規残量を失効させる。未交差残量は署名期限まで板に置く。板寄せの比例配分、取消禁止、ランダム締切は適用しない。
4. **会計**。§11.2の資産予約、§11.3の価格単位、§11.4の保存則を継承する。約定ごとに支払上限、所有権、停止・拘束を再検査する。売り手手数料は注文別累計grossに対する§6の費用の差分で精算する。未約定分だけを再予約し、価格改善分と取消・失効残額を解放する。通常の対向注文がなければ板上で待つ。§11.3の残量プール突合は終了し、§5の内部購入は独立に維持する。薄い市場の売却可能性と内部購入価格の乖離を発効前に検証する。
5. **上限と復元**。市場別の価格索引と同値FIFO、注文ID索引を差分管理する。§11.6の資源制限を継承し、処理可能な対向件数・書込量を超える新規注文は適用前に全体を拒否する。交差残量を放置しない。板、順位、予約、手数料、取消、段階を同じjournalで復元する。再編で境界を戻す場合は最終回も巻き戻して再生する。
6. **性能**。Mainnet前に§11.6の8項目を両段階で検証し、全価格比較は上場時、逐次参照板との比較は連続時に行う。受付から約定通知までのサブ秒化を目標に、即時約定可能な注文で伝播・収録・照合・通知・決済を分離測定する。注文、取消、約定、決済の毎秒件数を別記し、PALW同時負荷下で検証する。暫定通知を資産確定と扱わない。

**T13隔離試験の観測契約案（未発効）**。[選択枝での注文とPOSITIONの同時照会](proposals/RFC-T13-Exec-Market-1s.ja.md#t13-order-observation)では、同じpost-stateで累計約定・解放・残りの予約・残高と市場時計の遅れを照合する。[RFC-0014の毎秒搬送案](0014-exec-schedule-and-capacity.md#t13-exec-realtime)の同じ注文ID、取引ID、操作番号で、受付、候補伝播、暫定照合、選択枝での受理・約定と残高反映、決済の通知を識別する。差分を表示する場合は親、順序、差分ID、適用・撤回、未確定額を含める。取消は対象注文と未約定残量を示し、受理前の受付通知で予約を解放しない。受信順で価格・順位を決めず、再編時は元のjournalに従い旧枝の表示を取り消す。即時交差と板待ち、取消と約定の競合、再送と再受理を分け、未完了の要求も分母に含める。

<a id="seller-payout-identity"></a>
**§11.4・§11.8の売り手支払識別（2026-12-28 実装案、公開未発効）**。Court市場v3・v4と対応するP2で同じ注文板と発効境界が成立した場合の[未払キー](../../consensus/core/src/palw_state_v2/moe3_order/batch/seller.rs)を次のように定める。既存の単独市場の履歴、返金、価格改善分、登録者分の識別は変更しない。新方式ではDAAとブロック内の処理順が一致する別の決済を区別する。

- BLAKE2b-512のキーにASCIIの `misaka-palw/state-v2/market-seller/v1` を使い、次の固定幅バイト列を入力とする。IDは各64バイト。出力の先頭1バイトを市場支払用の `0xff` に置き換える。
- 板寄せは市場ID、`0x00`、清算receipt ID、売り手IDの順とする。清算receiptは選択ブロック、市場、回、入力rootに結合する。
- 連続板は市場ID、`0x01`、正規適用ブロックID、対向注文を取った新規注文ID、売り手IDの順とする。複数の対向注文にまたがる同一売り手の代金は、各注文の累計手数料差分を計算した後で合算する。
- 未払行の上書きを拒否し、支払後も元の清算記録を再適用しない。支払待ちの行は元の選択枝のjournalで復元する。未払行がないことだけでUTXO受領を確定しない。公開前にはこの識別方式を含む契約と移行履歴を照合する。

<a id="mdc24-mainnet-v4"></a>
## 12. MDC-24の発行予算と移行（2026-12-27 採択・公開未発効）

MainnetのCourt v4（`MSKMNC04`）とP2 v4（`MSKMNG04`）に[動的Coinbase仕様§1〜3](proposals/RFC-LLMarket-Dynamic-Coinbase.ja.md)の整数計算を採用する。本節を優先し、試算や追加保護案は合意規則に含めない。起点HはP2の `manifest.activation_daa` とする。先行Courtの `profile.activation_daa`、EXEC日程、TX、注文板はすべてHを固定する。先行Court自身の発効DAAはH未満とする。

| 条件 | Mainnet v4の固定値 |
| --- | --- |
| 基礎枠A | 30合意日あたり30,000,000 LMC、1 LMCは100,000,000最小単位 |
| 周期と分散 | 切替時の認証済みRateClockから120,000 msごと、30日で21,600周期。翌周期から720回 |
| 適格化 | H以降のPOSITION売買手数料の実Burn。起源DAAをo、保護境界をb、現在DAAをdとして `H ≤ o < b ≤ d` かつ `d - o ≥ 2` |
| 追加枠 | 全市場共通の端数を保持し適格額の4/5を生成。各周期の基礎額の4倍まで追加。空周期・未消化・上限超過分は失効 |
| 連続30日 | 予約と実発行のそれぞれに独立して `(t−2,592,000,000 ms, t]` で150,000,000 LMC以下 |
| 生涯発行枠 | 250億からgenesisの100億を除く150億LMC。移行前を含む総発行済みと未払予約の和に適用。Burnによる枠の復活なし |
| 記録方式 | `max_events=0` で長期会計を指定。短期の全件再生形式を受け付けない |

2 DAAは最低差であり、秒数への換算や決済保護の代用には使わない。取消、内部購入、任意Burn、slash、恒久廃止は対象外。10,000 LMCの適格Burnで生じる8,000 LMCは将来の追加枠であり、発行・支払の保証はない。通常の受賞条件とMOE3の50/20/20/5/5を維持する。

H未満の承認済み選択親と状態root、網、発効点、板、RateClock、過去の両窓、累計、支払済みID、期限付き未払債務を同じ履歴に結合する。承認履歴の欠落・改変時は発効を拒否する。旧原資は原期限と支払済み識別子を引き継ぎ、新しい予約を重ねない。Hを跨いだ最初の正規子からこの予算と[RFC-0017 §7](0017-model-stop-and-retirement.md#finder40-mainnet-v4)を同時適用する。公開移行の手続と実証は[RFC-0020](0020-devnet-release-and-migration.md)に従う。
