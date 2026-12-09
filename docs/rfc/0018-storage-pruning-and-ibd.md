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

T13の暗号suite・policy・account世代・専用BFT決定・認可済みcode・復旧nonceは[RFC-0001 §11.8](0001-principles-and-governance.md)に従って既存の可逆stateへ結合する。署名journalの非巻戻しと、認証済み移行起点を保全する。旧readerの物理削除は[RFC-0020 §11・§12](0020-devnet-release-and-migration.md)の履歴継続/新genesis条件を満たす場合に限る。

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
