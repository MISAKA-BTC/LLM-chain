# RFC-0018 — 状態保存・pruning・IBD

- 文書日付：2026-12-03（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。root不変のrow streamと保持規則を統合する。新authenticated root形式は提案のまま分離する。
- 判断理由：[ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 保存するものと削除可能なもの

保存単位は台帳の正規状態、未消費権利、未解決責任、元claim/署名、必要資料、認証・停止・決済根拠、reorg範囲、曝露journalへ分ける。経過時間やdisk不足だけを根拠に検証に必要な状態を削除しない。

node-local cache、再取得可能な派生pack、終端済み資料、古いsnapshotは用途・参照・保持期限がない場合に削除できる。文書整理で旧RFCを削除することと、稼働台帳の履歴・責任・署名を削除することは別である。

モデル別ルール更新後も、旧claimが参照する実行descriptor、rule hash/世代、Panel/Court契約、正規発効record、旧新仕事キーの対応をlive setへ含める。旧契約を解釈するchecker/codecを現行バイナリに保持し、最新版だけを取得して過去の責任を検査不能にしない。全旧バイナリや全旧台帳の複製を無期限保存する要件ではなく、参照・責任・reorg・IBDに必要な意味と認証根拠を保持する。

T12 PQ境界以後の暗号suite・policy・account世代・専用BFT決定・認可済みcode・復旧nonceは[RFC-0001 §11.8](0001-principles-and-governance.md)に従って既存の可逆stateへ結合する。署名journalの非巻戻しと、認証済み移行起点を保全する。旧readerの物理削除は[RFC-0020 §11・§12](0020-devnet-release-and-migration.md)の履歴継続/新genesis条件を満たす場合に限る。

## 2. pruning不変条件

hot state、cold state、snapshot、IBD staging、Court body、trace、delta、署名・曝露journalのlive setを明示する。claimがFinalでも公開異議期間、支払い、係争、依存、保持が終わるまでpinを外さない。

prune許可は認証されたfrontier、元責任終端、material_until、reorg保持、他recordからの参照で決める。未解決liabilityを保存先移動で消さない。pruned Nodeも同じconsensus判定を再現する。

## 3. 認証付き行アクセス【提案】

全表連結hashを置き換えるauthenticated state mapは独立したroot形式の提案とする。採用・移行前のrootを黙って変更しない。

提案する二分Patricia Merkle trieでは、生key byteを`1 + 8bit`、最後を`0`とするprefix-free・順序保存符号を使用する。leaf/branch/empty/tableごとにdomain分離し、table ID、schema、key/value上界、row countをcommitする。

存在・不在・範囲完全性・更新を、pinしたparent root/branch/table/schemaに対して検査する。範囲と交わる部分木をOpaqueで隠す証拠は不完全として拒否する。更新前の値を認証してから差分を適用する。

`Present`、`Absent`、`Unavailable(reason)`、`NotCovered`を分ける。取れない行を不在とみなさない。cacheは検証済みの存在/不在だけを保持し、取得失敗を不在cacheへ入れない。追い出しで回答の意味を変えない。

適格集合の抽選・全体上限・最大値等を行取得へ変えるときは、必要な完全性と結果同値性を別途確認する。勝者一行だけのproofで、より良い候補がなかったことを証明したとしない。

## 4. bounded row stream【採択済み設計】

既存root形式を保つIBDでは、最初にcollection rootのpreimageをwitness headerへ照合し、その後collectionごとにrowを有界spillへ流す。label、offset、row count、順序、projection、集合漏れを検査する。

collection終端の一致だけでは完了にせず、最後に全体importの内部整合性と全rootを再計算する。検査完了前の途中結果をactive stateへ昇格しない。

送信者のroot不一致・不正framingと、受信者のdisk/RAM予算拒否を区別する。前者はpeer不正、後者はlocal復旧であり、block無効判定にしない。新wireはprotocol交渉後だけ使用し、旧peerには対応形式を用いる。

## 5. 世代管理とcheckpoint

active、previous又はstagingの有限世代で保存する。完全検査後のVERIFIED markerと原子的切替journalを使い、途中crashで未検証世代へ起動しない。独立backup数は保存policyで上限を設ける。

snapshotにgenesis、network、合意設定digest、binary/schema、選択tip、DAA、PALW root、file checksum、pin集合を記録する。複製を作る前に実空きと共有blockを評価し、無制限な全台帳コピーを作らない。

<a id="tb1-succession"></a>
### TB1の順位と一回消費の復元（設計採択・未発効）

[新版の移行](0006-tb1-randomness-and-release.md#independent-recovery)ごとに、通常・復旧それぞれの候補集合、鍵と同意、freeze、ROLE公開証明と全順位、判定規則、各席の登録窓と選択受理位置、欠員根拠、予備の消費位置、確定席順、条件付き認証、各開始権の期限、復旧中・完了・未成功終端の区別、元予約と移管・解放を認証可能な形で保持する。候補の欠落と登録なしを区別できる履歴を要する。

restart、reorg、Pruned・Archival IBDで同じ親と規則版から順位・登録・繰上げ・消費を再検査する。予約と開始を同じ可逆差分で適用・取消しする。署名意図・支払原本・share曝露の非巻戻し記録は別に照合し、snapshotから未署名を推定しない。枝が変わり同じ移行に違う4席が導かれた場合は、相反と安定性を解決できるまで関係する新規署名・公開を停止する。保存上限を超える場合は新規受付を止め、旧債務・係争・履歴再生に必要な資料を残す。

## 6. 圧縮とGC

キー・値・canonical意味を変えない圧縮を許す。再open後の値、delta undo/redo、rootで同値を確認する。journalを毎block全件複製せず、必要な差分・世代・参照を保持する。

GCは候補mark、pin/依存再確認、削除、完了recordの順で進める。実行中reader、未完了write、reorg、曝露、係争のpinがある資料を消さない。必要資料を保持すると上限を超える場合は新規受付を制限し、必要状態を削って成功を捏造しない。

pruned Nodeの30GB等の資源目標は、対象状態量・保持期間・負荷・IBD一時量を指定して評価する。無限の未解決責任や無制限資料がある環境でも定数diskで動くとは主張しない。

## 7. 削除してはいけないjournal

契約別readerでreceipt・予約・Final・Ticket消費・会計をundo/redo/importする。署名lockとshare曝露の記録は枝変更を跨いで保持する。cursorとqueueは認証した選択枝から有界に再構築し、outboxには元署名bytes・支払入力・対象scopeを残す。依存が外れた提出は止め、再照合後も有効な同一bytesだけを再送する。

TB1の公開済み秘密、署名済みVoteKey/PermitId、二重署名防止、元責任は通常のchain undoと寿命が異なる。rootに戻せたことだけを理由にこれらを未使用へ戻さない。同期資料から過去の秘密漏洩がなかったことを推定しない。

MODEL_RULE_UPDATEの投票journalも対象とする。更新proposalの相反票防止をsnapshot巻き戻しで失わせず、chain上の発効mappingのundoと、既署名・既公開情報の保持を分ける。保存不足で旧ruleを読めない場合は型付きの取得・互換性エラーにし、最新ruleでの代用や無違反扱いをしない。

## 8. 受入条件

全保持/剪定ありの判定一致、cold IBD、偽row、不完全範囲、未検証staging、import途中crash、容量拒否、snapshot復元、live pin競合、未解決case、受賞・市場deltaのundo/redoを確認する。

diskは論理サイズと物理使用量、1block/1claim当たり増分、compaction時peak、snapshot共有、回収量を別に測る。圧縮率だけでpruning完了とは扱わない。

## 9. UTXO commitmentとPALW状態root

### 9.1 canonical要素と二つの写像

`LtHash32_1024`は1024本の32-bit lane、4096-byte状態を用い、加減算を各laneのmodulo `2^32`で行う。要素の正規byte列は既存の `consensus/core/src/muhash.rs::write_utxo` と同じ順序とする。

```text
E = txid[64] || LE32(output_index) || LE64(block_daa_score)
    || LE64(amount) || U8(is_coinbase) || LE16(script_version)
    || LE64(script_length) || script_bytes
```

boolは0/1、script lengthはbyte数である。作成DAAは要素の内容であり、写像の版を選ぶDAAではない。outpointは集合内で一意でなければならず、同一outpointの重複をmultisetの加算で正当化しない。

| 項目 | `LegacyV1` | `Shake256V2` |
| --- | --- | --- |
| 要素展開 | keyed BLAKE2b-256(`MuHashElement`, E)をseedとする既存ChaCha20Rngの4096 bytes | SHAKE256(`LLMarket/UTXO/LtHash32/SHAKE256/v2\0` \|\| E)の先頭4096 bytes |
| lane | 4 bytesずつlittle-endian u32へ分割 | 同左 |
| 最終commitment | keyed BLAKE2b-512(`UtxoCommitment64`, lane bytes) | keyed BLAKE2b-512(`UtxoCommitment64/SHAKE256-LtHash32/v2`, lane bytes) |
| persisted payload | 4096-byte lane列 | `0x02`に続く4096-byte lane列 |

表のdomainはASCII byte列、V2要素domain末尾の `\0` は一つのNUL byteである。最終hashのkeyは公開domain分離子であり秘密鍵ではない。final outputは両方式とも64 bytes。V2は**E全体を直接SHAKE256へ吸収し**、先に32-byteのhashへ縮めない。以前の本節にあったBLAKE3 XOFの記載は、V1実装のbyte契約と一致していなかったため、この二方式へ明確化する。アドレスとwallet keygenのdomain・導出は変更しない。

### 9.2 発効・全要素再計算・reorg

`Params::utxo_commitment_v2 = Some(ForkActivation::new(H))` の有限Hについて、**受理するheaderのDAA**がH未満ならV1、H以上ならV2とする。`None`又は`never()`は常にV1。既存公開presetは未発効の `None` を維持する。未来Hはnetwork identityから正規化されるがparams/schedule/forkの識別へ含め、切替前の更新と切替後の不一致検出を区別する。新規networkでgenesisから有効にする場合は、その別networkのgenesis commitment/hashも明示的に固定する。

selected-parentのstored accumulatorと受理側の方式が異なるとき、親の**完全なUTXO view**をstreamで再計算する。virtualの基底集合へ親までの正逆diffを合成し、削除・置換された基底行を除き、added行を加える。同じviewを元の方式でも計算し、stored commitmentとの一致を確認してから新方式を使用する。欠損、読み取り失敗、shutdown又は旧root不一致では状態を更新せずlocal原因を保持して停止する。既存laneへのtag付替え、新規出力だけのV2化、旧header commitmentの上書きを禁止する。

通常受理、候補block、virtual更新、receipt template、再試行で受理側の同じDAA規則を用いる。reorgで境界を逆方向に跨ぐ場合も、対応する完全な親viewから再計算する。異なる方式の部分accumulatorは空状態でも結合しない。

### 9.3 永続化・同期互換

serde/bincodeの既存4096-byte byte-stringはV1としてそのまま読み書きする。V2 byte-stringは4097 bytesで先頭tagが2でなければ拒否する。未定義tag・他の長さを拒否する。旧raw/Borshはunframedの4096 bytesなのでV2のwriterとして使用しない。旧Borsh readerだけでは切詰めや後続fieldとの混同を識別できないため、V2入口はversioned codecを使い、headerから求めた期待方式とも照合する。

管理DB v8→v9は**metadata versionだけの同期write**とし、既存のconsensus世代・UTXO行・current/staging pointer・propertyを削除・再作成しない。新形式の書込みを許す前にversion更新を耐久化する。未知の新しいDB版は停止し、削除やdowngradeへ誘導しない。v9へ進めたDBを古いbinaryで開かず、戻す場合は整合した事前backupを使う。

pruning importはpruning point header自身のDAAで方式を選ぶ。stream中の計算だけで完了せず、lock後のstaging実表も同方式で全件再計算する。外部callerの方式不一致を拒否し、双方のrootをheaderへ照合してから昇格する。現在tip又は個々のUTXO作成DAAで方式を選ばない。

### 9.4 安全性評価の限界

V2はV1の要素入口にある256-bit圧縮を除く。4096-byteのXOF出力、1024 lane、64-byteの最終出力だけから構成全体の量子bit強度を導かない。SHAKE256、加算型LtHash32_1024、有効UTXOの集合条件、最終BLAKE2b-512の合成に対する量子攻撃評価を必要とする。自由な二入力の衝突と、固定された台帳状態に対する第二原像攻撃を区別する。旧方式の過去rootに新しい強度を遡及して付与しない。

このUTXO multiset commitment、PALW table root、headerのPALW state root、§3の提案authenticated mapは別形式である。幅が同じでも互換とみなさず、schema・domain・root種別を検査する。pruned/archival/IBDで同じUTXO集合とPALW状態を復元し、それぞれの正規rootを照合する。

保存形式の圧縮やrow streamはcanonical状態を変更しない。新rootへの移行には別の採用・発効・同期互換設計を要し、旧rootを新算法で再計算して既存headerの意味を変えない。

## 10. 後発検証を保つ境界

初回申立、係争、供給、署名者の責任、支払いの元期限と未解決義務から保持境界を導く。Pruned同期後の新規参加者が元claim・Panel署名・認証済み必要資料・case・回収元を復元または期限内に取得できることを検査する。Archivalとのreorg・再適用でroot、未決責任、回収と受取UTXOが一致することを確認する。

有償Minerの再起動時は、署名済み登録のgenesis・取引hash・slotに対応する試行記録、または元のEXEC roundの短窓freeze記録からcloseを特定できる。採掘の再開には現選択台帳のclose receipt（親・準備・freeze）、EXEC公開、元の署名済み取引組を含む認証済み本文の照合を要する。枝の変更で元試行に対応する証明書を失った場合も、同一登録で別の抽選を開始しない。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 古い署名だけでは歴史を認証しない

Gate Cの正直性仮定は、署名時に元本が拘束されている委員会について評価する。退出・解放後に古い秘密鍵が集められた場合、攻撃者が過去epochの証明を後から作り得る。

署名にepochと期限を書くことは、署名が実際にその時期に作られた証明ではない。Nodeが現在知っている選択枝とは別の偽履歴から得た「まだBond拘束中」を、独立した担保根拠にしない。

署名依存の同期で最近の信頼できる起点を必要とする問題は、weak subjectivityとして他のプロトコルでも明示されている。本案に同じ解決を無説明で輸入するのではなく、GC2の追加仮定として定める。 [参考資料](https://ethereum.org/developers/docs/consensus-mechanisms/pos/weak-subjectivity/)

### GC2 本案のbootstrap方針

**GC2の公開・pruned運用では、明示的に採用した最近のbootstrap checkpointを要求する方式を主案とする。**

checkpointはnetwork、genesis、profile、block hash、実効state root、認証index root、未決責任・資料保持rootを含む。取得元・採択手続き・最大経過期間を運用契約に記載する。攻撃者が送ったcandidate chain自身から、自分を正当化するcheckpointを選ばない。

checkpointの提供者への追加信頼が生じる。モデルBFTをcheckpoint finalityの権威へ転用しない。署名閾値があるからcheckpointなしでも古い歴史を安全に同期できるとは表示しない。

信頼起点を使わない完全検証モードは、必要な過去仕事をcanonicalに完全再実行し、TB1・履歴・資本・一回性も検査する。これには大きな計算・資料取得費がある。未実装の間は「genesisからtrustless sync可能」と宣言しない。

長期オフライン、許容期間を越えるpartition、古いcheckpoint、資料欠落は明示的な同期保留・外部確定停止とする。どの状態でもlatestを確定済みの代わりにしない。

### GC2 保持と復元

少なくとも次を、元保持終端・最遅事件・reorg・bootstrap条件を満たすまで保持する。

- WorkContext、Original、四Root、Ticket、G14署名。
- Gate C名簿snapshot、抽選証明、席割当、肯定署名、元責任lot。
- ExecutionAnchor、実効順序、credit一回性、認証index再構成資料。
- Court本文・終端receipt、資料要求・応答・供給義務。
- AwardLocked、成熟receipt、回収、報酬、burn、解除の可逆delta。

TB1秘密材料の曝露journalと相反署名防止journalは、通常のchain undoから独立して永続化する。古いDB、ディレクトリ複製、鍵復元により既公開乱数を未使用扱いに戻さない。

曝露履歴を確認できないholder/roundは隔離し、正規の新epoch・新材料で復旧する。再起動したという理由で新しい同一権利を発行しない。

snapshot importは各rootの一致だけでなく、lot・receipt・未決事件・参照資料・一回権利の相互整合を照合する。保持すべき資料がなくなったsnapshotを、正常なpruned stateとして認証しない。

### GC2のオフチェーン保存と予約解放

全TRACEはMiner・Panel・正規providerが認証可能な形で保持・配信する。モデル資材はartifact root単位で共有し、再利用可能な断片と認証経路を重複排除する。Nodeの通常保持をRFC-0009の期限で解放する際は、元契約、全参照、未決Court、資料供給、復元上の保全義務を照合する。共有資材は最後の参照義務まで保持する。取得経路の成立やFinalの可否を各Nodeのローカルキャッシュで判定しない。

選択枝上の論理予約の解放は可逆な状態遷移として保存し、物理GCは復元可能性を確認した後に行う。restart・reorg・pruned/archival IBDで、元の期限・参照・予約を再構成し、早期削除や二重解放が起きないことを確認する。

## 最小検証GC2の反証資料と復元

モデル資材はartifact root単位で共有する。Nodeは合意に必要な四Root・承認・責任記録と採用済み局所証拠を保持し、大型TRACEは元契約で定めたMiner・検証者・供給者が認証可能な形式で提供する。公開反証窓を通じた取得を可能にし、期限内に受理された事件の必要資料と責任情報は裁定・回収に必要な間を保全する。6時間の公開窓を、未決資料の一律削除期限として適用しない。解放は同じ選択枝での義務終端、共有参照、責任の状態を照合して行う。

restart・reorg・pruned／archival IBDで、契約版、選出、承認、反証窓の起点・期限、未決事件、資料参照、Bondおよび決済を復元する。署名と乱数曝露のjournalは枝の巻戻しと独立に保全する。旧契約の保持期限と復元規則を旧版のまま検証する。


<a id="claim-material-storage"></a>

## 検証原本の完全複製と後続版の分割保管（2027-01-01 正式採択・未発効）

[供給契約](0010-materials-and-funded-delivery.md#claim-material-storage)で指定した公開検証資料を対象とする。モデル資材は同一revision・artifact rootごとに既存の共有保存を使い、再実行に必要な版への参照を維持する。市場原本の専用保管やTB1の非公開資料には適用しない。[判断理由](../adr/0018-bounded-storage-pruning-and-ibd.md#claim-material-storage)

### 第1段階　完全複製と期限付き保持

- Testnet12.1候補・初回Mainnetでは、Miner、当該版の検証者、既存の正規providerのうち、明示的に保持・再供給を引き受けた独立拠点に完全原本を配置する。担当に選ばれただけでは複製に算入しない。元の保持者自身の義務は他者の複製で消えない。
- 各拠点で長さ・内容・元Rootとの対応を検査し、永続化、再読、参照とpinの記録を経た完全な一式だけを数える。同一運営者・同一物理保管先・共通の障害で同時喪失する配置を独立と数えない。障害範囲が不明なら独立性は未確認とする。初回の隔離試験では独立3拠点以上を目標とし、公開時の必要数・許容停止数・再配置猶予は元契約を下回らない値を適用版に事前固定する。値が未確定なら公開適合を保留する。
- 複製不足を検出したら原期限内に健全な原本から代替先へ再複製する。旧保持先の解放前に新保持先の同意、取得・再読、再供給能力、責任の引継ぎを照合する。途中失敗時は旧参照と保護を保持する。
- 公開反証窓の満了だけで消去しない。全参照、適時の要求、未決Court、未履行供給、回収・精算、再編・復元の保全義務を既存の解放判定で再検査する。原本解放後も合意・復元に必要な元Job、Claim、四Root、署名、裁定、支払履歴を各契約に従い残す。第1段階だけで保持から正規GCまで完結できること。

<a id="low-participation"></a>

### 第1段階の予備保管先と欠損回復（2027-01-01 正式採択・未発効）

隔離試験の基準を独立した完全複製3拠点と、別の独立した予備1拠点以上とする。公開版は元の必要複製数を維持し、想定する同時離脱分を補える代替先を事前確保する。[供給計画](0010-materials-and-funded-delivery.md#low-participation)で同意・空き・回線・再読・再配信・実原資を検査する。予備の空きは実在する複製に算入しない。複数原本の同時喪失時に同じ予備容量を使い回さない。

- 欠損時は健全な原本をpinし、既存の再取得と移管手順で順に代替先へ転送する。取得、永続化、再読、元Root一致、独立した要求への再供給、責任移管を確認してから有効数を更新する。途中中断は同じ原本・配置世代の記録から再開し、復帰した旧担当と二重精算しない。
- 予備枯渇時は残存原本と未決義務を守り、取得可能な資料を供給し続ける。必要数を欠いた新規引受けは止める。全原本が取得不能なら依存処理を保留する。いずれも元の期限・不成功処理を維持する。
- 適格な復帰者・新規提供者の同意を検知したら再予約し、複製を回復して予備を補充する。取得可能、複製数回復、予備再確保を個別に記録する。第2段階の断片保管は初回の復旧条件に含めない。

### 第2段階　有償の長期分割保管と自動修復

後続の明示版でのみ使う。完全保持の義務が残る間は断片で置き換えない。契約した原本の移管は次の順で実施する。

1. **準備。** 旧pinを維持して移管中の両形式と一時領域を予約する。検査済み原本から既存のReed–Solomonライブラリで符号化する。版ごとに符号化方式、体・生成行列、分割順、末尾の埋め方、サイズ上限、相互運用ベクトルを固定する。既存manifestに結び付く保管目録で元の識別子・長さ・digest、版、配置世代、断片番号・長さ・digest、担当と期間を認証する。元ClaimのRootと署名対象は変更しない。
2. **移管。** 異なる番号の断片を独立した保管先へ配置する。全割当の永続化・再読、元の送信者に依存しない取得と復号、元の長さ・digest・Rootへの一致を確認する。復号可能な最低数だけで配置完了にしない。修復も移管も同一世代の同じ断片を重複精算しない。新参照と引継ぎ記録を既存journalで確定してから旧pinの解放可否を再検査する。中断時は最後の確定世代から再開し、再編時は選択枝の義務を戻す。物理GCは復元可能性の確認後に限る。
3. **取得・修復。** 同じ原本・符号化版・有効な配置目録に属する認証済みの異なる番号だけを数える。不足・破損箇所を再取得し、修復先の予約と永続化を確認してから配置を更新する。復元不能時は他の完全複製を探し、なければ保留・通知し契約の不履行判定に従う。欠落を成功扱いせず、修復で元期限を延長しない。

**後続版の隔離試験値。** データ64＋冗長32、16独立拠点に重複なしで各6断片、復元下限64。有効断片が96未満になれば不足を追跡し、1拠点喪失相当の90以下で再配置準備、3拠点喪失相当の78以下で自動修復、64〜77で緊急修復とする。63以下は当該断片だけでの復号を停止する。ほかに欠損がなければ5拠点停止で66、6拠点停止で60となる。符号化倍率1.5は端数・目録・一時量を除く。これらは公開値でも保存の永続保証でもない。

<a id="storage-capacity-optimization"></a>

## 共有blobと保持容量の分離（2026-12-10）

本節は、既存root・責任・反証・復元機能を維持して大型資料の物理コピーと一時量を削減する設計とする。[RFC-0010](0010-materials-and-funded-delivery.md#material-delivery-optimization)の直接配送・内容アドレス保存と、[RFC-0014](0014-exec-schedule-and-capacity.md)の共有予約へ接続する。新しい保存市場、信頼済みDA主体、計算証明、追加のarchive役務を導入しない。

### 計数対象と6時間窓

旧P2の640 MiB枠、Claim別の多重予約pool、旧1 pool当たりの資料量は、その旧profileの計数値である。新Minimalの全Nodeが必ず同量のTRACEを常時保持するという要件にしない。一方、旧予約を消したり、新しい各モジュールへ同じ640 MiBを別々に付与したりして総量不足を隠さない。

最小検証GC2の6時間は、認証済み供給開始からの公開反証窓であり、仕事開始からの一律TTLではない。供給開始前の資料、期限内に受理した未決事件、未履行の供給、回収と復元に必要な資料は元契約に従う。供給開始の再掲、再取得、再起動で起点を更新しない。

平均当選率を毎秒 λ、正常な公開窓を H 秒とすると λH は窓内在庫の平均目安である。平均600秒に1件、H=21,600なら36件となるが、同時当選、供給開始前滞留、未成功処理、未決事件、旧契約、先行予約を含む上限ではない。新規受付は平均件数によらず、元契約で許される最大流入と各保持義務の同時ピークで判定する。

### 論理責任と物理コピー

「同じ資料を共有すること」と「各Claimの責任を終えること」を分離する。内容アドレス保存で物理コピーを共有しても、Claim・元manifest・担当役務・責任lot・元期限・料金・Court・選択枝の参照は個別に記録する。共有元のClaimが終端しても他の義務を解放しない。

| 会計 | 保持する内容 | 共有によって省略できないもの |
| --- | --- | --- |
| 合意上の論理予約 | 契約版、資源単位、上限、原責任、消費・解放receipt | 元の反証・配送・検証枠、独立役務、費用と一回性 |
| 保持義務の参照 | Claim/役務/case/枝とblob・範囲・元終端の対応 | 未決pin、旧reader、責任を再構成する認証情報 |
| ホスト別物理保存 | 検証済みblobの実コピー、圧縮表現、索引、snapshot、temp | 他ホストのコピー、展開/組立/再実行の作業領域 |
| 運用metrics | 実占有blocks、送受信、I/O、CPU、回収量、peak | 合意の正規条件や元署名済み容量を置換しない |

共有するのは同じ正規bytesである。内容参照には元のartifact/Root/座標/codecとの対応を保持し、異なるdomainやモデル版の正しいデータを取り違えない。ファイル名、URL、短縮hashだけで共有を認証しない。入力や中間値が変わるClaim別TRACEに、モデル資材と同じ重複率を仮定しない。

各保持者の役務能力と独立性は物理重複排除から導かない。同じ物理ホスト又は保存サービスを使う場合、その共有故障・帯域・I/Oを明示し、複数台分の供給能力と数えない。各operatorが本人の完全再実行と元の保持義務を履行する条件は維持する。

### ホスト別の上界と非共有の最悪条件

ホスト h の同時占有量を次の資源別台帳で管理する。

```text
S_h(t) = metadata_h(t)
       + sum_{b in U_h(t)} copies_h(b,t) * stored_bytes_h(b,t)
       + transfer_temp_h(t) + decode_replay_temp_h(t)
       + compaction_h(t) + recovery_h(t)
```

U_h(t)は元義務又はpinがある検証済みblobの保存表現の集合、copiesは当該ホストにある同じ表現の実コピー数とする。同じ正規blobでも非圧縮版と異なるcodec版は別の表現として計数する。hot/cold/backupを名前だけで同じ1コピーと扱わない。ファイルシステム共有blockの実測と、書換え時に分離する最大占有を区別する。snapshotや開いたfile descriptorによる未回収分も測定対象にする。

各項は安全な上界で予約する。metadataには認証経路、参照索引、旧新契約、必要journal、終端receiptを含む。一時項にはupload/download、部分取得、展開、再実行、圧縮表現の置換、IBD stagingを含み、同じ実bytesの分類を明示して二重計上と未計上を防ぐ。

圧縮を使う場合はencoded bytesとdecoded bytesの最大値、展開作業量、同時バッファを別に拘束する。平均圧縮率や現在のcache hitをhard quotaへ用いない。圧縮による削減を保証できない場合は非圧縮表現へフォールバックし、その最大値と有限の符号化・置換余裕で評価する。上限を評価できないcodecを有限容量の根拠に使わない。異なるClaimのblobが全て異なる場合も新規受付が既存義務を守れることを検査する。

既に認証され、保持期間を覆う同一blobの参照共有は物理予算で計数できる。ただし新Claimの義務が先行保持者の署名期限を超える場合、先行契約を延長しない。新Claimの元契約に基づく保持者・資源が不足するなら受付を保留する。将来の任意peerから再取得できる期待を、期限内の保持予約へ代入しない。

合意上のbytes上限を、物理dedup後サイズで自動的に増枠しない。新規契約の決定論的な計数対象を変更する場合は、何を同一物として数えるか、全Nodeが再現する入力、旧予約との合算、発効境界を明示した版を必要とする。各ホストの空き容量や圧縮結果で同じブロックの可否が変わる規則を追加しない。

新しい数値の採択前は、重複排除後に640 MiBへ収まる、又は新しい上限が十分であるとは宣言しない。通常Node、Miner、G14、Gate C、providerについて、論理bytesと物理bytes、単独・兼任・複数ホストの最大需要を別々に記録する。

ホスト別の需要導出は、同じ認証済み選択状態・契約版から、旧予約、新規に許されるslot、供給開始待ち、公開反証窓、適時未決事件、共有参照、reorg/IBD保全を列挙して行う。各資料を、そのホストの元役務、正規blob/範囲、保存表現、保持終端へ対応付け、元profileで同時に存続し得る集合からS_h(t)の上界を作る。共有参照をまとめても、異なる保存表現、別ホストのcopy、一時展開と未回収の物理領域は元の分類で加算する。保持終端が未確定の既存義務を、6時間又は平均件数で打ち切らない。

保存不足に対するbackpressureは、元profileにある新規役務への参加・署名前の資源確認と受付規則へ接続する。各ホストの空きやcold取得の成否を、新たなClaim・反証の有効性条件、block無効条件、供給者の帰責条件にしない。既に受けた資料・Court・復元義務を維持し、元契約の範囲で取得先切替、処理キューの調整、不要copyの回収と復旧を進める。

### 参照、pinと原子的な回収

保持参照は元契約・Claim・役務・case・選択枝・対象blob/範囲・終端条件へ結び付ける。単なる参照カウンタだけで、何の義務を解放したかを失わない。重複した受理・同じreceiptの再送で参照や解放を二重計上しない。

当該ホストが対象範囲を物理的に保持済みと報告する前に、そのbytesの取得・認証と永続化、参照・pinの保存を完了する。合意上の供給開始はRFC-0009の既存の両承認・有界probe・実opening・実支払receipt条件を維持し、全量取得条件を追加しない。途中crashでは未検証・未完了状態を残し、成功フラグだけからblobを復元したと扱わない。参照の追加と削除、予約の消費と解放は既存のnative状態と復旧journalへ対応付ける。

GCは次の順序を守る。

1. 元保持終端、適時未決事件、供給・回収、他Claim参照、既存reorg/IBD義務から削除候補を導出する。
2. 有効な保持参照・pin、使用中reader、未完write、並行する受理・reorgを再確認する。
3. 競合を排除した削除意図を記録し、不要な物理コピーを削除する。
4. 成功・失敗と実回収量を記録し、再起動後に同じ処理を冪等に完了する。

枝の巻戻しで必要となる資料は、既存の復元境界を満たすまで回収しない。削除後に新たな必要性が生じ、正規の再取得が完了していない場合はUnavailableとして復旧を止める。Rootの存在又は過去の成功receiptだけで必要本文を持つとみなさず、未検証の枝へ署名・確定しない。

署名lock、乱数shareの曝露、既公開情報のjournalは通常のchain undo・blob参照GCから独立して保持する。blob参照だけの巻戻しで消費済みTicket、署名権、支払いを再利用可能にしない。正規reorgにおけるnativeの可逆な消費・支払undoは元規則に従う。

専用receiptで保存できる料金債権だけを理由に、終了済みCourtの全bulkをpinし続けない。未決裁定・供給・回収に必要な資料と、金額・責任を保存する終端receiptを区別し、RFC-0009の元終端と必要範囲で解放する。

### IBDと未決容量の境界

通常Nodeの大型TRACE分離は、既存のpruned/archival IBDで必要な元本文・署名・状態の認証根拠を削除する権限ではない。採択済みモードが必要とする不変の元証跡を保持し、正規rootから参照を再構成する。ローカル索引又はhashだけを、欠落した元証跡の代わりにしない。

新たな信頼済みcheckpointや外部保管証明を、この最適化だけで導入しない。既存のGC2 bootstrapを使うモードはその信頼境界を維持し、完全再実行モードは必要な過去資料と実行検証を要求する。資料を失ったのにgenesisから完全検証できたと表示しない。

未決事件などのpinが増えた場合は、既存義務と保護Court枠を維持して新規受付へbackpressureをかける。元期限を短縮せず、未決を無罪・成功・支払可へ変換しない。解放可能なcache・終了済みcopyの回収、既存事件の進行、復旧は継続できるよう実装する。

無制限の流入、無制限の未決期間、有限保存量の同時保証は行わない。許可する最大仕事・同時件数・元の有限期限と容量を同じ受付判断で検査し、不足理由と再開条件を型付きで返す。通常系の削減量と、最遅申立・最大並行事件時の必要量を別に示す。

### 受入条件

以下を[公開判定](0020-devnet-release-and-migration.md)の証跡へ結び付ける。

| 試験 | 必須の確認 |
| --- | --- |
| 共有/非共有の同値 | 同じ正規Root・元署名・反証結果・予約/会計・復元結果 |
| 複数Claimの共有 | 物理コピー削減と個別責任の保存、一方の終端で他方を削除しない |
| cold/最悪サイズ | cacheなし、非圧縮又は最大膨張、全blob相違でも有界受付 |
| 6時間境界 | supply-start基準、適時未決pin、旧契約・追完・裁定の保持 |
| GC競合とcrash | 参照追加、reader、write、reorg、再起動に対して早期削除・二重解放なし |
| mixed profile | 旧P2の元bytes・予約・期限と新Minimalの計数を同時に保全 |
| IBD | pruned/archivalの元信頼境界・証跡・未決責任を維持 |
| 資源会計 | ホスト別copy、temp、snapshot、compaction、実回収とピークを照合 |

試験用の圧縮率や軽いfixtureの成功から公開最大容量を推定しない。ローカル保存最適化、署名・計数版の変更、実装、実測、公開発効をそれぞれ判定する。


<a id="bounded-provisional-market-storage"></a>

## 暫定市場の有界保存と再生（2026-12-12 採択・未発効）

[RFC-0016](0016-position-market-and-rewards.md#provisional-market-replay)の市場依存は全取引の祖先リストや無制限の依存DAGをRAMに展開せず、既存native journal、UTXO/EVM/market stateの認証差分、選択枝の実効順序で表す。決済済み連続prefixの認証checkpoint（block/position、profile、state/UTXO/EVM root、会計）とその後の有界なredo/undoを保存する。snapshotは既存DBの認証済みcheckpoint又はcopy-on-write差分を利用し、市場ごとに全台帳を複製する方式を必須にしない。

- 各blockの実効受理順、元取引参照、変更前後を復元できる差分、前後commitment、原資・nonce・支出記録を結合する。祖先全列挙ではなく連続prefixで派生状態の保護を判定する。
- 順次disk読み取り、bounded batch、有限cache、既存DB索引を使用。RAM上限を独立に固定し、I/O、圧縮・compaction、snapshot更新、並行reorg、候補枝、IBD、外部出金journal、署名/受理証跡の最大同時費用を計上する。
- active suffixのblock/tx数、実serialized delta bytes、変更key数、DB/temporary peak bytes、候補枝/peer資源、再生操作数と時間を別に上限化する。1 BPSなら6時間に21,600 block機会があり、確認Work待ち・未決Courtにより長くなり得る。容量接近時は市場の新規暫定実行を制限し、未終端を上書きするring bufferや古い義務の削除を禁止する。市場専用の受付上限で必須Court/controlやPALWの合意受理を拒否しない。市場を変更しない履歴は既存の有界台帳保存・再生経路に帰属させる。再生時間上限は処理単位ごとの有界化・安全保留に使い、正規の深い履歴を恣意的に無効化しない。
- 正規prefixのpromotion、旧suffixのundo、新suffixのredo、checkpoint更新は原子DB batch又は回復可能journalで行う。crash後は前後root・保留原資・外部履行journalを検証して再開。reorg/IBDに必要な差分、未決Court・資料・Bondを切り捨てず、資源不足時は市場受付を保留してcontrol/Court/正規採掘の容量を分離保護する。認証集合・必要履歴の欠落から部分的な勝者を選ばない。
- archival/pruned IBDは元の信頼境界でcheckpointとsuffix、認証仕事、外部決済境界を検査。外部履行済みprefixを破る深いreorgは[RFC-0015](0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement)の保全停止へ送る。RAM上限を超える履歴は検証済みdiskからの有界再生又は安全保留とし、不可逆履行を続けない。

N件の連鎖に対して祖先総数が二次的に増える実装を拒否する。実差分bytesに応じた保持量、有限RAM、長期未確定時の受付制限、旧新枝の全root・会計一致を検証する。T13新規市場の導入限度は以下に固定し、実測で全条件を満たす場合だけ当該版の公開判定に使用する。既存契約の上限を変更しない。

<a id="t13-market-envelope"></a>
### 11.1 T13暫定市場の保存・再生上限（設計値採択・未実測・未発効）

[RFC-0016 §11.7.1](0016-position-market-and-rewards.md#auction-controls)の `T13-MARKET-1` を明示した新規Genesis内の契約だけを対象とする。3網で同じ単位と判定を使う。以下は公開申請に用いる固定値で、標準機材での収容実績は未確認。発効には上限表全体を取引・市場・Court・P2の承認対象に含め、通常起動、正規受付、再起動、復元で同一版を検査する。旧版の省略値を補う目的では使用しない。

| MarketLimitsV1の欄 | 固定値 | 計数範囲 |
|---|---:|---|
| max_blocks | 43,200 | 決済済みcheckpointの次から選択先端までの全ブロック。市場変更のある数も別記 |
| max_orders / max_cash_flows | 各131,072 | 全市場の暫定操作数と資金移動を伴う操作数 |
| max_account_orders / max_model_orders | 4,096 / 65,536 | 口座・市場IDの先頭1 byteによる各256区分の一区分当たり。衝突を合算 |
| max_delta_bytes / max_changed_keys | 4,294,967,296 / 8,388,608 | 認証差分の実直列化bytesと各差分の変更キー件数の累積。同一キーの後続変更も計上 |
| reserve_bytes_per_order / reserve_keys_per_order | 32,768 / 64 | 1候補の仮予約。受理後は実量と未解放の義務に一度だけ置換 |
| max_ram_bytes | 134,217,728 | 市場用の同時作業領域128 MiB |
| max_disk_bytes | 17,179,869,184 | 市場用DBと一時領域の同時ピーク16 GiB |
| max_io_bytes | 34,359,738,368 | 一復元処理の読書き合計32 GiB |
| max_replay_ops / max_replay_millis | 2,147,483,648 / 120,000 | 一復元処理の論理操作と開始から全root・会計の照合完了までの経過ms |

全市場・全口座で一つの窓を共有する。市場別上場回や時計飛越でリセットしない。先端の未確定履歴、未解放義務、同時候補、新規分を合算し、認証済みprefix昇格と解放条件の成立後だけ差し引く。候補の取消時はその仮予約だけを戻す。注文数は暫定履歴全体の限度であり、板の同時保有数や1ブロックの操作数には[§11.6の別枠](0016-position-market-and-rewards.md#batch-performance)を併用する。固定費、MDC履歴、連続約定、空市場、時計、境界抽選の証拠処理、予約解放と返却の最悪費用を先取りする。各軸を独立に検査し、全軸で上限以下のときだけ新たな市場操作を採る。繰上がりや不明な費用は不足として扱う。

論理操作は選択履歴の開始、各履歴本体、対象取引、前進・逆行の差分各行をそれぞれ1、価格探索・署名等は市場の受付時の論理単位で別途計上する。キャッシュで割り引かない。一復元は同じ選択世代のcheckpoint読出しから先端の検査までとし、バッチ分割や再試行で予算を初期化しない。より短いEXEC期限を優先する。実時間や物理的な空き不足はローカルで処理を保留する条件に限る。正規履歴や選択結果の失効条件に使わない。

**最大同時使用量。** 各ホストで旧枝・新枝・候補、同時peer、待ち行列、キャッシュ、ワーカー、未完了journal、IBD、snapshot、compaction、展開と解放待ちを合算する。市場に帰属するRAMは割当・スタック・共有領域の最大同時常駐量を、diskはDB・一時ファイル・コピーを含む実割当を測る。同一実体の共有は一度、別コピーは各々数える。共有量を切り分けられなければ全量を計上する。圧縮率やcache hitを予約の原資にしない。通常ノード全体の上限、資料保持容量、Court・TB1・採掘の予約も同時に満たす。

**超過と再開。** いずれか一軸が足りない場合は超過する新規暫定受付を原子的に見送る。43,201番目以降も元の正規履歴、既受理注文、返却、係争、外部履行記録を保持し、通常の制御・採掘・償還を進める。保護中も確定prefixの前進を監視する。旧新枝、原契約、予約、外部履行境界、全rootと会計を認証し直して上限内に戻った時点でのみ再開する。資源不足から強制確定、古い差分の廃棄、出金再実行を導かない。

#### 11.1.1 公開判定に必要な測定

1. 公開候補と同じ標準機材4台で、版、CPU、RAM制限、I/O制限、DB設定、同時peer・役務上限、全入力履歴、計測方法を事前固定する。各条件を各台で冷起動と温起動それぞれ3回以上実施する。上限未設定、機材増強、別会期の好成績との合算を認めない。
2. 1 BPS相当の履歴で21,600、43,199、43,200、43,201ブロックと、未決を維持した86,400ブロックまでを通す。他の各軸にも直前・一致・1単位超過を作る。単一市場集中、全市場同時締切、取消集中、最大選択枝変更、旧新枝共存、IBD・GC・snapshot・PALW併走、圧縮不能データを含める。上限内で同時到達可能な最大負荷を検査し、先に別軸が尽きる場合はその条件と拒否位置を示す。
3. 通常処理では、正規入力の処理開始から当該市場のDB反映までを受付・取消・清算別に測り、各台・各条件・各反復でp95は250 ms以下、p99は500 ms以下とする。百分位は昇順で件数に確率を掛けて切り上げた順位を使う。伝播と正規収録までの待ちは別に記録する。PALW単独と同じ負荷で処理量の低下、p95・p99の悪化、追加の期限逸失を認めない。
4. 各台各反復の最大値と使用量の内訳、処理件数、p95/p99、外部履行回数、受付停止・再開位置、全rootを保存する。上限内で期限切れ・滞留累積・根拠のない受付停止がなく、全ピークが表以内、超過時は新規分だけを保留し、再編・中断復元・Pruned/Archival IBD後の状態と会計が全台で一致すること。[市場負荷の判定](0016-position-market-and-rewards.md#batch-performance)も必要とする。未測定、欠測、一件でも超過又は不一致なら公開を保留する。変更には再採択と同一条件での再測定を要する。

### T12 PQ境界の保存と復旧（2026-12-14）

境界直前の選択親、UTXO commitment、EVM・PALW根、認可世代、移行対応、未移行凍結・元契約責任・消費済み権利を同じ選択履歴に結び付ける。親から境界を越えるたびに照合し、detachでは可逆行と派生索引を戻す。署名済みの競合防止記録は戻さない。再起動、pruned/archival IBDとも旧方式破綻前に独立に認証した起点と鮮度条件を確認し、起点欠落・矛盾・旧reader不足で同期状態を確定しない。候補鎖自身の旧署名だけで起点を認証しない。
