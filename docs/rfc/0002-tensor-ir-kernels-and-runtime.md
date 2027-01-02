# RFC-0002 — 共通PALWランタイム・実行契約・独自実装の責任

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0002](../adr/0002-deterministic-kernels-and-runtime.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

**T13系の適用範囲。** [HF申請とBFT承認](0007-bft-model-admission.md#hf-bft-only)に従い、独立したTIR登録を廃止する。実行記述の復号、対応演算・形状・資源の検査、G14とCourtでの再計算は維持する。

## 1. 実行契約

PALW-TIRは型・shape・位置・状態遷移・数値演算を固定する有界tensor programである。Model IDは重みだけでなく、program、tokenizer、数値profile、入力adapter、Readout、trace/checker契約と結び付く。モデル名やURLを実行契約にしない。

Nodeは登録されたprimitiveの型、shape、上界、証拠形式を解釈する。MinerとPanelは同じ規範実行を再現する。任意のnative binaryや汎用VMをモデル登録からNodeへロードさせない。

公式のMiner、Panel、計算検証を担当するValidatorは、共通PALWランタイムを使用する。採掘の基準は、このランタイムが実装する版付きの規範実行契約である。改造・独自ランタイムによる参加を禁止せず、提出値・署名・資料義務を同じ契約で検査する。使用ソフトウェアの申告だけを、計算実施又は計算費用の証拠にしない。

## 2. TIRの意味論

| 項目 | 固定する条件 |
| --- | --- |
| tensor | dtype、rank、dimension、layout、要素順、padding、scale、zero-point、範囲 |
| arithmetic | 積・和の幅、縮約順、丸め、飽和又はoverflow拒否、定数表 |
| control | 有界scan、position、初期state、更新state、停止、実行範囲 |
| data access | weight index、Gather/TopK、分岐、expert、KV・外部入力の認証元 |
| output | 正規token、採掘Readout、終了関係、canonical commitment |
| local checker | 各primitiveの必須入力・出力・境界・weight openingと最大資源 |

全局所関係の成立が規範実行へ結合するよう、Init/Step/Readout/Endのcoverageを定義する。部分的に対応したgraphを完全対応として登録しない。浮動小数点の近似一致やGPU固有の演算順を合意値にしない。

integer accumulationの再配列は、範囲とexact性を保つことが確認できる部分だけに許す。Saturating add、再quantize、近似norm等の境界をまたぐfusionは同値性を要する。広いlogit表現はdtype・scale・codecごとに固定し、飽和した旧型へ黙って戻さない。

## 3. kernelとモデル承認を分離する

既知primitiveへの自動lowering、shape推論、weight変換、frontend pack、生成kernelは技術準備として利用する。その成功はBFT採用票を代替しない。

新primitive、未知codec、非対応checkerが必要なら、先にNodeの明示upgradeと有効化を行う。BFTのモデルYESだけで実行命令の意味を追加しない。既知primitiveの高速実装は、同じcanonical値・状態・observerイベントを返すホスト実装として扱う。

## 4. artifact、変換、runtime pack

manifestに全ファイルの正規path、長さ、digest、tensor区間、config、tokenizer、converter版を固定する。ヘッダーだけのpreflightでは型・shape・必要kernel・上界を調べ、全重みの性質を確認したとは表示しない。

変換はshard/tensor/tile単位で読み、必要な範囲だけをmaterializeする。入力packのdigest、量子化descriptor、統計抽出、丸め、書込順を固定して再現可能にする。量子化形式はpacking・scale・group・virtual tensorの規範記述を持つ。未対応形式を名前の類似で推定しない。

runtime packは高速ロード用の派生物である。別packでもcanonical tensorが一致すれば同じ実行とし、正規identityをpackの非本質的metadataへ依存させない。model/artifact/checkerの認証をpack cacheで省略しない。

## 5. GPUバックエンド

CPU参照とGPUの両方が同じ実行planと数値意味を読む。GPUではGEMM、attention、norm、activation、RoPE、KV更新を対象にし、対応単位ごとにexact同値を検査する。backend/device/driver名、block/tile分割、fusion、非同期scheduleをTicketの自由fieldにしない。

非対応演算は同じ意味のCPUへfallbackできる。転送待ち、CPU作業領域、二重bufferも共通予算へ計上する。精度削減、非規定の近似softmax、文脈の省略をメモリ不足の回避にしない。採掘値の一致だけで不正な中間実行を見逃さない。

GPU providerの具体選定・性能目標は実装計画で決める。ここでは数値一致・資源上限・FOW1との接続を必須とし、未測定のtokens/sやRAM下界を保証しない。

## 6. 小さいRAMでの実行

model全量を同時RAM/VRAMへ置くことを必須にしない。resident、部分resident、streamedの各配置は同じ計算を返す。

- weightは認証済みtile単位で読み、必要な次tileを有限数だけ先読みする。
- KV cacheとcarryはpositionを保持したpage単位で退避・復元する。sliding windowを使わないprofileでは過去KVを勝手に捨てない。
- attentionは規範の縮約・丸めを守る有界tile処理とし、全系列score行列の常時保持を要求しない。
- 共有RAM/VRAM、pinned buffer、spill、trace、Merkle処理、並列jobを一つの予算台帳で予約する。共有領域の別名を二重計上せず、実別領域を計上漏れしない。
- event/fence完了前のbufferを解放・再利用しない。cancel・OOM・再起動で予約と実領域の所有がずれないようにする。

GPUを使うことと小RAMで動くことは別の測定項目である。disk帯域・page fault・転送量・peak resident・latencyを分けて報告する。

## 7. FOW1 observerとtrace

QF1等のprofileが指定するcanonical位置・演算後の値をobserverへ渡す。fusionでobserver境界を消さず、正しい値を再構成する。前処理、PrefillBody、DecodeDecision、Stop、ReadoutEndを区別する。

最終生成数をleaf hashの前置fieldへ含む形式では、生成中に最終rootを確定したふりをしない。有限disk spoolへcanonical recordを書き、終了数確定後に正規順でsealする等の方式を使う。同時RAMに全traceを保持する必要はないが、書込・再読・保持費用を予約する。

<a id="trace-replay"></a>

### 規範TRACEの生成と必要箇所の再現（2027-01-01 正式採択・未発効）

[再生成を認める契約](0010-materials-and-funded-delivery.md#trace-replay)でも規範実行・観測点・葉の内容を変えない。既存のobserver、有限spool、seal、opening生成を優先利用する。正規順で逐次集約できる部分は部分木の集約値だけを持てる。最終生成数等が後から確定する形式では、上記の一時spool又は同値性と費用を確認した再走査で確定する。木の種別、葉数、順序、境界、padding、終端を含む全ての正規bytesとRootが従来の全量生成と一致すること。

開示時は元入力からの再実行を基準とする。必要なら既存の区間境界、部分木のハッシュ、KV等を局所キャッシュに使える。元の版・入力・位置・全依存状態と照合済みの境界だけを使い、欠落や不一致なら検査済みの手前の境界又は先頭から再計算する。区間外の兄弟部分木も復元し、元Rootへの経路を検査する。キャッシュを新しい信頼起点や合意形式にしない。

大規模MoEでも元規範が要求するrouterの比較集合、同点順、選択expert、係数、共有経路、集約順、丸め・飽和、履歴依存を再計算する。実行機器の分割や重みの段階読込は結果と演算順を保存する範囲に限る。外部の経路記録を正解として採用しない。未選択expertの本体実行は元規範が要求する場合に限る。

## 8. 長文脈と資源契約

register時の最大context、input、output、branch、expert、trace、Court、cold replay、資料供給を同じdescriptorから導く。計算グラフの上界、実行時上界、Nodeの証拠検査上界を混同しない。

共有weightやprefixの再利用は許すが、元identityと状態依存を認証する。並列batchが存在しても、各jobのinput、Stop、Readout、仕事会計を分離する。RAM不足は型付きlocal資源拒否であり、不正claim認定ではない。

## 9. 適合試験

同一入力でCPU/GPU、resident/streamed、batch単独/並列、cold/warm、再起動のcanonical出力と四Rootを比較する。境界値、overflow、丸め、GQA、routing、EOS、context上限、破損tile、途中cancel、disk不足を含む。

モデル変換・技術互換の試験成功と、BFT採用、claim Final、受賞を別結果として記録する。GPUや低RAM実装の存在だけで新たな採掘資格を作らない。

## 10. 規範演算とkernel契約

演算の結果を数学関数名だけで定義しない。exp/log/norm/RoPE/activationは、適用profileが指定する整数algorithm、定数表、範囲縮小、丸め、飽和又は拒否を同じ順で実行する。残差加算の前後、積和の縮約境界、再量子化siteをprogramで明示する。既存にない狭い中間型をbackendが挿入しない。

A16、広いlogit、held-context等のprofileは、型・scale・state幅・contextをdescriptorで区別する。同じ名前のweightでも別の数値profileへ置換しない。embeddingの行取得、KV/履歴、recurrent stateの各readは元tensor/rootと期待indexに認証する。modelが要求する全dependencyを実行・Court両方で解決する。

kernelの論理descriptorは、semantics、grammar、primitive、arithmetic、memory、commitment、checker、challenge policy、Court、resource scheduleを束縛する。モデル側bindingはdescriptor、program/plan、artifact、入力schema/tokenizer、出力schema、state/context方針を束縛する。論理項目の記述は新wire型・tagの割当ではない。

既知演算のcompositionは、有限graph・型・資源・検査coverageの範囲内で許可する。未知演算・不明な状態効果・任意script/VMは登録時に拒否する。kernel更新の影響を受ける署名・trace・cache・Courtは同じdescriptorへ接続する。モデルのBFT YESはkernel更新の代用にしない。

weight inventoryは有界なleaf stream、runtimeは認証済みmmap/tile readerと有限cacheを使用できる。cold load、複数job共有、pressure、cancel、spill復元を同じ資源勘定で扱う。必要RAMをartifact比だけの固定値で保証しない。

## 11. 共通ランタイムと規範実行契約

### 11.1 役割ごとの利用範囲

| 役割 | 公式実装が使用する機能 | 合意上の検査対象 |
| --- | --- | --- |
| Miner / Studio | 規範plan、整数演算、生成、Readout、trace、commitment | 元入力から四Root・Ticketまでの同一契約 |
| G14 Panel / 計算Validator | 同じ契約を読む独立再実行機能 | 元claimの全必須関係と承認の署名範囲 |
| 公開監視者 | 同じ契約の再実行・局所反証生成機能 | 元claim・元期限に結び付く反証 |
| Node / Court | 共通数値仕様の有界局所checker | 認証された境界・演算関係・責任。全モデル保有は要求しない |
| BFTモデル管理者 | 契約の互換性・管理状態の確認機能 | Mainnetではモデル追加と停止に限定する。個別claimの有罪認定はCourtが担う |

「同じランタイム」は同じプロセス・GPU・実行ファイルを使うという意味ではない。CPU/GPU、resident/streamed、batch、融合実装が、同じ契約に対して同じcanonical値と検証可能な関係を返すことを要求する。PanelはMinerの返したRootを転載するだけでは承認義務を満たさない。ただし、署名から実際のソフトウェアや支出費用を観測できるとはしない。

### 11.2 契約と配布バイナリの識別

規範実行契約は、§1〜10のdescriptorに加え、適用される検証ルール世代、Panel義務、Court関係、資料・期限・資源契約を一意に束縛する。モデル別の正規選択・更新は[RFC-0007](0007-bft-model-admission.md)に従う。契約のdigestは正規codecと有効なhash suiteから導き、同じIDの内容を差し替えない。

公式release manifestは、対応する契約digest、実装版、backend、適合vectorと配布物digestを示す。これらの配布情報は契約への対応を案内するもので、リモートでそのバイナリを実行した証明ではない。`runtime_build_id`、compiler、device、driver、pack cache ID、独自実装の宣言は診断metadataとし、Ticket又は仕事キーの自由fieldへ含めない。

Nodeは使用バイナリの自己申告、実行ファイルhashの申告、公式署名の転載だけでclaimを承認しない。リモート実行のattestation、秘密の公式実行鍵、許可バイナリ一覧への一致を、新しい合意条件として導入しない。

### 11.3 正式対応モデル

「ランタイムで文章を生成できる」と「PALWの実行契約を正式にサポートする」を区別する。正式対応は、固定artifact/tokenizer、整数演算、入力・生成・停止、Readout、全trace/checker coverage、資料と資源の上界を同じ契約で扱えることを指す。対応モデルはBFT審査へ提案でき、有効な採用・発効後に採掘できる。通常推論だけが動く未対応モデルを、採掘へ自動昇格させない。

## 12. 改造・独自ランタイムと参加者の責任

**Miner・Panelは、公式PALWランタイムが実装する規範実行契約を基準に計算・検証するものとする。改造・独自ランタイムの使用は妨げないが、その選択、同値性の確認、更新追従、資料保持及び署名した義務の履行は運用者の責任とする。**

独自実装の不具合・非対応・古い契約・近似計算等により規範違反が成立した場合、「独自実装を使用した」「公式実装との互換を意図した」はCourtでの免責理由にならない。元契約の違反、署名者、責任lot、期限及び裁定条件が成立した範囲で通常のslashを適用する。独自実装を選んだ損失に、プロトコルが自動補償を与える制度は設けない。

| 状況 | 扱い |
| --- | --- |
| 独自実装が全規範関係・資料義務を満たす | 通常のclaim・承認として扱う。使用自体をslash理由にしない |
| GPU、cache、batch、演算融合による同値な高速化 | 許容。速度差・実装名・費用差から違反を推定しない |
| 正しいRoot/Ticketだけは得られるが必須のtrace関係が偽 | 認証された局所反証により元契約で個別裁定する |
| Minerの偽traceをPanelが署名範囲内で虚偽承認 | MinerとPanelの違反・責任元本を別々に裁定する |
| 全規範値が正しいまま有用推論を大幅に省略できる | 個別計算不正とはせず、RFC-0007のモデル別ルール更新・RFC-0017の安全停止へ接続する |
| 未提出のlocal OOM、未対応契約、通信障害 | 原因を保持して停止・復旧する。それだけで他者又は本人を有罪にしない |

公式実装を使ったことも、署名済みの規範違反に対する自動免責にはならない。義務不履行の帰責、包含機会、NoSlashHold等は[RFC-0009](0009-court-and-claim-final.md)、実回収と責任lotは[RFC-0012](0012-bonds-budgets-and-slashing.md)に従う。単なるclient拒否又はローカル検査の不一致を、既にCourt slashが成立した状態と表示しない。

## 13. 公式実装の誤りと契約更新

規範上の正しさは、固定済みの数値意味・符号化・有界checker契約から判断する。公式バイナリの出力と異なることだけを不正の証拠にしない。明確な規範に対する公式実装の誤りは、意味を変えない実装修正として扱う。同値な修正版へ切り替えても新しい仕事・Ticket・報酬を作らない。

規範が未定義、矛盾、又は有効なchecker同士で解釈が分かれる場合は、対象範囲の新規成功を正規の安全停止経路へ接続する。最新バイナリの挙動やBFTの事後多数決で過去の演算意味を決め、有罪を作らない。Node自身が未対応の場合も未知契約を成功扱いせず、互換性エラーとして停止する。protocol/checkerの意味変更は明示upgradeと新契約の発効を必要とする。

モデル固有の省略経路への対応はRFC-0007の将来候補とする。Mainnetで規範を変更する場合は明示的なprotocol upgradeを要する。旧契約、旧署名、責任期間、資料を更新済みバイナリでも解釈できるよう保存する。新profileのG14・公開Courtを基準とし、旧claimだけが要求するGate Cを今回の更新で新規必須条件に戻さない。
