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
