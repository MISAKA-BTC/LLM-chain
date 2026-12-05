# RFC-0016 — MOE3：POSITION市場・報酬・永久流動性

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**ADOPTED_DESIGN_NOT_ACTIVATED**。MOE3の整数式・全モデル共通会計を維持する。
- 判断理由：[ADR-0016](../adr/0016-position-economics-and-permanent-liquidity.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 適用

全モデルに同じMOE3会計を適用する。モデル追加はRFC-0007のBFTだけとする。genesisの差はcreator不在であり、経済・BFT管理の免除を設けない。新しいfork特別分類は作らない。

## 2. 全モデル共通の制度

### 2.1 係数と市場

新規MOE3は全モデル `c_m=1` とし、配分重みは既存の平均bondに対する `A_m=mean_bond_m^(3/2)` を用いる。係数を仕事価格や市場報酬へ重複適用しない。全モデルを一つの配分集合として正規化し、追加モデル専用 `registered_tier_cap` を適用しない。共通の総発行・model/bond/claimの上限は維持する。

係数1.0はモデル間の同額報酬、無条件採掘、過去0.3報酬の増額、共通供給上限の引上げを意味しない。originを市場なし・BFT免除・直接MISAKA払いの代理条件にしない。

新規登録はmodel recordと一意市場を原子的に生成する。既存genesis・旧forkの市場がなければ認証移行で生成する。既存市場はresetしない。市場の存在やPOSITION購入自体は採掘採用を意味しない。

### 2.2 採用・管理とfork廃止

genesis由来・後日登録・旧fork由来は認証された来歴として保持し、全モデルへ同じBFT管理・停止・正規解除・恒久廃止の範囲を適用する。新しいFORK_DESIGNATED分類とfork昇格を設けない。旧origin・停止・採用根拠は移行するが、旧policyで権限外だった票を遡及有効化しない。

廃止するforkはモデルの特別区分であり、network genesis hashの認証domain、chain fork/reorg、protocol upgradeではない。不変rootをBFT票で上書きせず、変更モデルは別instanceとして登録する。共通技術互換、未知kernel拒否、個別claim検証は全モデル必須。

### 2.3 登録者の有無

元genesisは認証された `creator_entitlement=None`。通常取引の登録者feeは0%とし、BFT、管理者又はzero addressを架空の登録者にしない。登録者ありは正規のowner/contributor受取規則へ総額1%を配る。登録者側総額の内訳を上乗せしない。

callerの申告ではなく登録・移行stateから有無を読む。登録者があるのに宛先不明なら適法に解決するまで新規取引を受理しない。旧forkに真の登録者がいる場合、分類廃止を理由に消さない。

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

Pの全額はPanel役務のMISAKA原資とする。元assignment、完全再実行承認、成熟、受取先、整数端数を版付き支払planに結ぶ。選出外の公開反証は個別Courtの49%枠から元offenceに結び付けて精算する。D内の採掘役割にはPOSITIONで支払い、P・Fの役務を重複計上しない。

Fは[RFC-0017](0017-model-stop-and-retirement.md)のBFT継続役務planでMISAKA配布する。未設定の受取資格・planをcallerが選べず、元の有限予約・期限・責任を満たしてから支払う。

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

## 6. 通常取引の5% burn・追加者1%

通常AMMのgross MISAKA額Gについて、

\[
burn=\lfloor50G/1000\rfloor,
\quad creator=\begin{cases}\lfloor10G/1000\rfloor&登録者あり\\0&登録者なし\end{cases},
\quad net=G-burn-creator.
\]

登録者ありの名目netは94%、元genesisの登録者なしは95%。追加者不在の1%をburnへ足さない。この5%は**通常売買のburn**であり、coinbaseのBFT5%又は廃止時の100%burnとは別である。

購入はnetをcurveへ、売却はcurve算出grossをreal reserveから一度出して三項へ分ける。実reserve・旧seed制約を守り、virtualを現金化しない。直接POSITION移転にAMM feeを課さず、通常network fee・署名・nonce・allowance・lockを適用する。送金で登録者権、bond、claim責任、EXEC creditは移動しない。

Courtによる個別不正の確定slashは、実回収MISAKAの49%を正規の選出内外の発見・立証者へ配り、残り51%をburnする。これはcoinbaseの検証報酬5%に加える別原資であり、BFT恒久廃止100%burnからの報酬ではない。受取資格と一回性はRFC-0017に従う。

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
