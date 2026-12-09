# RFC変更提案：通常経路で無人循環する採掘ネットワーク

- 状態：レビュー用提案。未採択・未実装・無人連続運転未実証。
- 作成日：2026年12月9日（JST）。Remote Desktop Commanderによる追加一次根拠の照合は19:22 JST。
- 固定調査候補：`bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`。
- 前提文書：`RFC-600s-Final-Court6h.ja.md`。同文書の `FastFinal600Court6hV1`、内部540秒周期、Ticket/NativeFinal最大間隔600秒、有限6時間資料leaseを継承する。
- 本書の目的：人が世代ごとにplan、署名、Claim、後続Work、決済、GCを指示しなくても、事前に認可された範囲で通常の実仕事と資金が循環する状態を実装する。
- 文書配置：既存RFC群を改訂する横断変更案。新しい21本目の正規RFCを作ることを意味しない。
- 本書の新しい状態名・設定・データ型は提案名。既存の関数は根拠節で区別する。

## 1. 成立させる運転

初期設定と資金・鍵・profileの採択を終えた後は、各ノードが同じ選択枝の登録・役務・予約から自分の仕事を導出する。540秒ごとに独立EXEC/PANELで正規の仕事を開始し、Ticket、独立完全再実行、NativeFinal、後続Gate C、成熟、POSITION、資料回収までを継続する。前のClaimの決済待ちで次のClaimを止めない。

無人運転とは「条件を満たす通常状態で手動操作を必要としない」ことである。無資金、実仕事なし、必要役務者なし、全ノード停止でも成功を作ることではない。そうした状態では不足を明示して新規受付を停止し、既受理義務を優先し、安全条件が回復すれば同じ認可範囲で自動復帰する。人の介入を必要とする状態と、自動で回復できる状態を機械可読に区別する。

無人循環の合格は次の全項目を必要とする。

1. 新しいROLE/EXEC/PANELの準備と公開が、正規の選択・署名・担保の経路で継続する。
2. 正規仕事が通常受付から供給され、前のawardに対する後続確認Workが自然に発生する。
3. 実NativeFinalが最大600秒間隔で繰り返し成立する。
4. Gate C認証、確認仕事量、Court、市場、POSITIONが別々に進み、資金を再利用できる状態へ戻す。
5. 6時間資料lease・実ディスク上限・計算上限が何周しても守られる。
6. 再送、再起動、ROLE交代、浅いreorgで二重署名・二重払・仕事の複製を起こさない。
7. 観測用プログラムや中央運転端末を止めても、上の仕事が続く。

本書は前提RFCの時間窓・当選規則・保持期限を緩和しない。通常試験中の欠落を後から除外して合格に変更しない。

**起動を禁止する未解決gateが2つある。** 前提RFC §7で要求する新しい決定的搬送profileと、§9.5で要求するClosedUnresolved後の全GC2 consumer遷移である。両方の規範・実装・再生/安全性検証が完了するまで、新profileの無人運転を公開環境で有効化しない。以下は完成後の制御仕様であり、現候補を設定変更だけで起動可能にする手順ではない。

## 2. 現候補の接続可能な部分と不足

現候補には常駐workerの基盤がある。`daemon.rs` はConfiguredHolderを開きAsyncRuntimeへ登録する。`HolderService` はIBD中に動作を抑止し、common exchange、役務資料、資金付きpublicationを継続処理する。common successor exchangeはSCHEDULEとGC2をpollし、journalを確認し、新cohortに席がない旧担当でも受理済みmining closeの仕事を継続する。[A01–A03]

round producerには、再起動前のlast_signed_roundを読む永続署名抑止、IBD中の停止、peerと参加資格の検査、nativeに導出されたsigning roundsの取得がある。これらを無視して外部Pythonから毎回新しい鍵や独自roundを作る設計にしない。[A04]

一方、今回確認した `ordinary-original/observe_gen5_claim.py` のsettlement分岐は、元awardとGC2を確認して `marketFilled` を待ち、通常のservice edgeを進める処理である。この分岐には、新しい独立EXEC、登録、正規仕事を補充する呼出しがない。[A06] これは当該監視経路の不足を示す。リポジトリ全体の自動機能が一切存在しないという主張ではない。

したがって改修の中心は、**既存native serviceが受理済みreceiptから次の自分の役務を自動導出し、有限の仕事・資金・資料予約を補充する接続**である。observerのwhile loopへgeneration番号を足すだけの実装にしない。

## 3. 権限と構成

### 3.1 別の合意や中央schedulerを追加しない

ROLE、登録順位、slot owner、PANEL、Gate C、共通carrierの選択は既存の正規選択枝と、前提RFCで採択する版付き決定規則から導出する。各ノードのローカルqueue順、受信速度、中央serverの指示を合意の根拠にしない。モデル採用BFTを台帳finalityや運転承認に流用せず、新しい独立BFTを追加しない。

運転用のreconcilerは各ノードに置く。これは「正規の義務と手元の状態を比較し、足りない処理を要求する」ローカル実行器であり、役務や報酬を決める権威ではない。同じjobを複数ノードが発見しても、nativeの唯一slot ownerと仕事keyが処理・資金消費を一意にする。

### 3.2 既存serviceへ追加する責務

| 実在する接続先 | 提案する追加責務 |
|---|---|
| `kaspad/src/daemon.rs` | 採択profile・運転認可・永続状態を検査し、既存AsyncRuntimeの一部としてreconcilerを起動/停止 |
| `kaspad/src/palw_tb1_holder.rs` | current+2 cycleの有限準備、close/release/certificate receiptによる次役務の発見、期限処理 |
| `.../successor_exchange.rs` と `.../schedule.rs` | 反復roundを含むROLE引継ぎ、選択枝とimport epochの照合、古い義務のdrain |
| `kaspad/src/palw_producer.rs` と `palw_round_producer.rs` | nativeで割当済みの有限jobを実行し、既存署名journal/permitと接続。local wall-clock fallbackを新profileの合意時計にしない |
| 既存PANEL/Court worker・GC2 gateway | 正規選出された役務だけを独立実行、資料応答、承認/反証/認証のoutbox化 |
| 既存資金付きpublication/outbox | 送信前の最新選択枝・資金・期限再検査と、同一署名bytesの有限再送 |
| 既存archive/retention | 前提RFCの全copy GCと復元保全、在庫減少を次受付へ反映 |
| observer/RPC | read-onlyの証跡・滞留理由・残予算・SLO表示。送信権限を持たなくても運転が続く |

### 3.3 決定的搬送を先行条件にする

前提RFCが追加確認したとおり、現ROUND/heartbeatにはWORK_LOG2 16/24の有限PoWがあり、UAI1 permit検査を通すだけでは免除されない。FOW1 target=maxは搬送の空振りを取り除かない。600秒の無空振り要件には、正規permit、有限費用、共通global slot一回性、正規選択と二重消費防止、carrierとOwn/Score/GC2仕事量の分離を備えた新しい決定的搬送profileが必要である。[前提RFC S12]

本reconcilerはそのprofileのnative許可だけを消費する。PoW失敗時に無検証headerを送る、自分でpermitを作る、同じslotを複数node分へ増幅する、heartbeatを有償仕事として数えるfallbackを持たない。実装前のPoW比較試験は空振りを含めて測定し、厳密600秒の無人運転合格とは区別する。

## 4. 開始前に固定する運転認可

自動化によって署名や支出の範囲を無制限にしない。運転者は新しい署名済み `AutonomousOperationPolicyV1` 相当の認可を事前に与える。新コードで使う提案構造であり、現候補に存在する型ではない。

必須項目は、network/genesis/profile、主体・Bond・受取先、許されるmodel/job class、開始/終了境界、ROLE/EXEC/PANEL/GC2の許可用途、支出元と資金上限、仕事数/bytes/再実行数上限、最大手数料と再送予算、資料保存先のinventory、認可更新の規則である。秘密鍵はローカルkey store等から必要用途だけに使い、観測ログへseed/shareを出さない。

次は自動運転認可に含めない。

- 任意modelへの採用投票、新profile採択、公開Fence変更。
- 任意の外部受取先への送金、認可外資金の自動探索・使用。
- quorum削減、Panelの都合のよい差替え、期限/target/保持義務の後付け変更。
- 秘密鍵の無断移送や、古い署名journalを捨てた再起動。

自動補充は、事前認可された支出元から、署名済み上限の内側で行う。認可が尽きれば `PolicyExpired` / `FundingAuthorityExhausted` として停止する。運転者が初期認可を設定することと、毎cycleを手動で動かすことを区別する。

新規受付時には、当該jobのCourt・支払・保全・復旧を含む全義務の元終端が認可期間内に収まることを確認する。失効後のdrainを認める場合は、失効前に正規受理されたduty IDだけを、既予約資金・元期限・元受取先の範囲で処理できる限定権限を事前署名する。失効後の新規義務、認可延長、追加支出枠は作らない。必要なdrain権限がないjobは受付を拒否する。

## 5. 通常jobの連続供給

### 5.1 利用者のjobと無需要時のjob

利用者jobは署名・入力commitment・model class・費用上限を持つ通常受付へ入る。選択枝上でfreezeする順位と唯一slot ownerは前提RFC §5.2と同じ規則とし、私的な優先queueを作らない。

需要が少ないときにも採掘・確認仕事を続けるには、実用途のある事前予算付きjob供給者を用意する。例えば、許可された公開データ集合に対する独立した推論jobを、版付きdescriptorと入力一覧rootから供給する。どの用途を使うかは運転認可で固定する。仕事なしのreceipt、heartbeat、既存回答のコピーを新しい有償仕事に変換しない。

job供給者は中央schedulerではない。通常の署名済み登録を配信する主体であり、枠を決める権限は持たない。複数供給者・複数peerから同じ登録を取得でき、供給者の一つが停止しても、事前に配信済みで認可済みの有限jobを使える。同じdataset項目や計算prefixを別aliasで再登録して仕事を水増しすることを、既存WorkKeyと登録文脈で拒否する。

### 5.2 有限queue

active cycleに加え準備は2 cycleまでとする。未選択の署名job待機queueは件数・bytes・TTLを別に固定し、永続保存と再起動時復元もその上限へ算入する。期限切れ登録はcompactな拒否/期限記録を残して退場させ、後の乱数へそのまま付け替えない。

sourceが空なら `NoEligibleJob`。資金・実仕事・capacityがある別の通常登録をfreeze前に選べる場合だけ補充する。freeze後はjob、入力、beneficiary、targetを差し替えず、失敗cycleを記録する。

## 6. receipt駆動の状態機械

### 6.1 状態は仕事ごとに分ける

以下は実装案である。タイマーやoutbox内ファイルの存在だけでは、合意状態を次へ進めない。

| 状態 | 進むための実証拠 | ローカルで行う次の処理 |
|---|---|---|
| Discovered | 有効な署名jobと正規class、選択枝の資金・受付資格 | 候補queueへ有限登録 |
| Reserved | slot owner、全資源・資金のnative予約receipt | 独立round材料とcustodyを準備 |
| Frozen | 元選択親、登録root、cycle/ROLE、全期限のfreeze receipt | 元roundだけを公開可能にする |
| ExecPublished | 元EXEC certificateと選択枝の公開receipt | 正規推論・TRACE・Ticketを生成 |
| OriginalAccepted | canonical Original、唯一Work/Attempt、native資金付替え | PANEL候補freezeを進める |
| PanelSelected | 独立PANEL certificateと正式な席割当 | 指定主体が完全再実行 |
| G14Approved | 独立再実行の承認receipt | 全条件がある場合にFinal payload作成 |
| NativeFinalAccepted | 実Final carrier、PublicFinalReceipt、native work/attempt行 | award・独立Gate Cの後段を進める |
| AwardLocked / GC2Certified | 各々のnative receipt | 後続anchor/確認仕事量・Courtを追跡 |
| EconomicallyMature | 2以上の別anchor、実weight6以上、Court等の正規条件 | 元条件の市場/支払手続きを要求 |
| MarketTerminal / POSITION | 約定/期限/会計の正規終端と出力 | 再利用可能資金だけを新規予算へ戻す |
| PayloadReleased | selected/finalizedと全参照のrelease証拠 | 物理GCと在庫検査 |
| PhysicalGcDone | 実占有減少とGC inventory receipt | ローカル容量を再受付可能にする |

award、GC2、Court、market、payloadは独立した列として保存する。順序上不要な依存を追加しない。とくに「後続仕事が市場成熟するまで前の確認量へ算入しない」という循環待ちを作らない。G14承認をNativeFinalやGate Cの代用にしない。

### 6.2 reconcilerの処理順

毎回、native snapshot、selected parent、import epoch、profile、合意時計、receipt cursorを同じ読取境界で取得する。まず期限・Court・既受理役務・資金の確定・GCを処理し、その後で新規受付を判断する。すでに予約した推論/G14/Gate C/Courtを、新しい仕事が奪わない。

~~~text
読み取る: 正規snapshot + native receipts + 非巻戻しjournal + ローカルinventory
照合する: 同じprofile/選択枝/import epochで使える証拠だけを採用
処理する: 期限終端、既受理役務、資金確定、資料回収
導出する: 自分に割当済みで、まだ完了していない有限のaction
準備する: capacity/資金/期限を再検査し、action intentを永続化
署名する: 用途・round・権利ごとのjournalへ記録して同一bytesをoutbox化
送信する: 通常carrierで有限再送
確定する: selected receiptを得て初めて仕事状態を進める
補充する: current+2まで次の正規job/roundを準備
~~~

event通知を通常経路に使い、取りこぼし回復用にbounded scanを用意する。全台帳の無制限scanを毎tick実行しない。cursorは台帳高だけでなくblock hash/import epochを含み、reorgでは正規祖先まで戻って再導出する。曝露/署名journalは戻さない。

## 7. ROLE交代と乱数準備

ROLE世代は前提RFCの反復EXEC/PANELと分離する。新担当は有効化前にnativeのroster、keys、Bond、役務期限、capacity、独立秘密のcustodyを検証し、正規のhandover/ready receiptを取得する。新担当がreadyでなければ、任意の旧担当へ仕事を移したりquorumを削ったりしない。

current+2の準備がROLE境界をまたぐときは、各cycleをどのassignmentが引き受けるかを登録・round IDへ束縛する。旧担当の任務がBond保護期間を越えないことを受付前に検査する。新ROLEの確定が足りなければ次cycleを `RoleNotReady` とし、開始時計を後ろへずらして欠落を隠さない。

旧担当は新cohortに席がなくても、既受理close、資料供給、Court、署名済み責任を元契約の期限まで処理する。これは現successor exchangeの既存の考え方に沿う。[A03] 未発行の不要な準備枠だけを元契約でreleaseする。公開済み秘密を旧snapshotへ戻して未公開扱いにしない。

反復roundのキーはnetwork/profile/ROLE assignment/cycle/purpose/元contextを含む。PANEL秘密の準備は先行できるが、候補集合freeze前に選出用shareを公開しない。Gate CもG14から独立した所定の順序と秘密を持つ。

## 8. outbox・署名journal・再送

提案するaction IDは、network/profile、元registration/claim、cycle、purpose、native duty ID、元契約権利、action kindの正規hashから導く。local tick番号や再起動回数を含めない。

署名前に `IntentRecorded` をfsyncし、署名の相反判定に必要なjournal entryを耐久化する。署名bytes、payload hash、資金reservation/outpoint、対象枝、期限を `Signed` として保存してから外部へ出す。送信後の状態は `Broadcast`、native受理後は `Observed`、元契約の終端後は `Terminal` とする。

署名済みbytesを失った、journalが壊れた、または他processが同じkey domainを保有している場合、別bytesを再署名して復旧しない。`SigningStateUncertain` で停止する。同一の鍵・役務directoryは排他的leaseを持ち、二重起動を拒否する。現ConfiguredHolderのmaterial workerにもexclusive leaseの基盤があるが、全新署名経路への適用を確認する。[A02]

再送は同じ正規payload・署名・一回性の範囲で行う。carrier包絡や手数料支出を更新できる場合も、元の署名規則と支出上限が認める範囲で別に記録する。再送回数で新Ticket、別WorkKey、新報酬予約を作らない。

初期実装のretry規則は、短いbackoff、上限回数、総送信bytes、総手数料、元deadlineの5つで有限化する。例の候補は最大5回、1/2/4/8秒のbackoffであり、実30秒包含予算へ収まることをprofileで測定して固定する。retryを別stageの時間から無制限に借りない。timeoutは再送・失敗検知の契機であり、正規受理やfraudの証拠ではない。

native拒否が恒久理由なら同じpacketを繰り返さない。親が変わった等の一時理由は同じ権利で再構成可能かを合意規則から判断する。期限外、既使用、相反署名、資料欠落は新規aliasへの変換で救済しない。

## 9. 資金・支払・市場を実際に循環させる

### 9.1 無人継続と経済循環を分ける

初期資金を消費しながら7日動くことと、受け取った資金を再投入して循環することは別の合格条件である。さらに、それらは需要が無い状態でも永久に収支が成立することの証明ではない。

現候補ではMiner向けD配分はPOSITION購入予算であり、そのままMISAKA現金として渡されるわけではない。virtual reserveがあってもreal reserveが0の場合があり、POSITIONの売却は実reserve、手数料、burn、価格条件に制約される。AwardLockedの各legは、役務分を含めて元の成熟条件に従う。[A07–A10]

したがって「POSITIONが増えた」「awardが出た」「quote上では売れる」を運転資金の回復と表示しない。native coinbaseにも古典maturityとsettlement側の成熟条件があるため、実UTXOを次の正規支出に使えることまで確認する。[A11]

### 9.2 actorごとに型を分けた台帳を持つ

| 台帳 | 意味 |
|---|---|
| SpendableNative | 選択枝で所有・署名・native支出条件を満たす実UTXO |
| ServiceEscrow | 推論・TB1・G14・Gate C・搬送・資料役務の予約/入金 |
| CourtReserve | 既受理Claimの最悪反証・取得・再実行・包含予算 |
| Bond / LiabilityLots | 元本と用途別拘束。空き元本は全lotを合算して計算 |
| AwardLocked | 未成熟の原資。運転費に使わない |
| ServicePayable / Receivable | 正当な役務権と、支払済み/未払い/支出可能の別状態 |
| MarketReserved / RealReserve / VirtualReserve | 購入予約、実資金、価格計算用の仮想量を分離 |
| POSITION | locked/available atoms。評価額をnative残高へ足さない |
| RealizedSaleNative | 正規売却の実約定後、支出可能になったnative資金 |
| FeeInventory | 手数料用UTXO。在庫・使用予定・outbox予約を区別 |
| RecoveryReserve | 新規停止後も既存義務の終端・回復を行える資金 |

全体のtreasuryが黒字でも、必要なworkerの手数料が尽きれば周期は止まる。上の勘定をowner/actor別に管理し、他人の役務報酬を自動的に共通財布へ戻す前提にしない。移転・再投入には各ownerの事前認可が必要である。

~~~text
FreeCash_actor =
  SpendableNative_actor
  - 未引落だが既に約束した支出
  - 現金側に残しているCourt/回復/故障reserve
>= 0
~~~

既にescrowへ移した額をwallet残高から再度差し引かない。全額を元outpoint・owner・用途・reservation IDへ結び、どこで引落済みかを固定する。

### 9.3 初回の実現金回収まで資金を橋渡しする

D_cashを、EXECから「正当な受取人が実native支払を次の仕事へ再支出できるまで」の上界と定義する。C1、後続確認、Court、市場、支払queue、native maturity、必要なら実売却までを含める。資料TTLの6時間をそのままD_cashに使わない。

~~~text
N_bridge =
  ceil(D_cash / 540秒)
  + 未消費の先行準備数
  + 失敗時にも残る予約分

SeedCash_actor >=
  N_bridge期間の先払い費用上限
  + 既存役務/反証/復旧の必要reserve
  + native手数料とUTXO分割の費用
~~~

同じ役務費を二重加算しないよう、費目ごとに支出・escrow・拘束の位置を示す。D_cashを保証できない初期pilotでは、試験期間分の前払い予算を用意する方式を認めるが、経済再利用の合格とは別に記録する。

以後も全ての期限までの資金prefixを検査する。1日平均が黒字でも最初の4時間の支払ができない計画は拒否する。

~~~text
すべての将来cutoff hについて:
  現在SpendableNative + hまでの保証された実現入金
    >= hまでの既約束支出 + 新規支出 + 現金側に残す必要reserve
~~~

このprefix式では控除前のSpendableNativeを使い、各支出・reserveを右辺で一度だけ計上する。すでにescrowへ移した資金とその支払義務は対応escrow台帳で検査し、同じwallet支出として再計上しない。9.2の控除後FreeCashとこの式を混ぜて二重確保しない。

保証されていない将来報酬、予想slash、POSITION含み益、未約定quoteは入金へ数えない。前のawardの成熟を待たなければ次の確認Workを払えない循環を、独立した起動資金で解消する。

### 9.4 再投入の経路をnative receiptで確定する

次の経路を元source/claim/receipt/outpointで記録する。

~~~text
正規仕事
→ native Final / AwardLocked
→ C1・後続確認・Court条件
→ 経済成熟
→ 元契約の役務実支払 / 市場POSITION
→ native支出条件成立 / 必要なら実売却
→ 次仕事のescrow・手数料・正規Bond
~~~

POSITIONからnativeへの変換は暗黙に行わない。自動売却するなら、ownerの認可へ対象市場、最大売却量、最小受取額、slippage、手数料、期間/累積上限を入れる。実約定だけを再投入額へ加え、仮想準備金、自己売買の評価益、未約定の資金移動を収入にしない。

初期資金の別outpointを使い続けただけでは、再投入gateは不合格となる。実受取outpointまたはその正規な残余・分割先が、次の正常仕事に実際に使われた系譜を示す。少なくとも複数回の資金再利用を証明し、単なる表示値の増加で判定しない。

新規役務escrowで前払いと履行後支払を分ける場合は、返還先、支払先、履行receipt、重複支払防止を登録前に署名する。既存P/F権を無断で即時支出可能に変更したり、前払い済み役務へ同じ権利で二重支払したりしない。

### 9.5 需要ゼロ・市場不成立・残予算

需要ゼロ時のjobは、有限のスポンサー予算から通常の実仕事として供給する。補助上限・消費額・残額・runwayを表示する。無計算のheartbeat、旧TRACE再掲、追加mintで継続を装わない。

最低運転資金を市場での即時売却だけに依存させない。市場が価格・流動性・quote期限を満たさなければMarketLiquidityMissing等を記録し、元期限で正規の未約定終端へ進む。POSITIONから直接MISAKAを払い出すfallbackや、元quoteの後付け延長を作らない。

未発行予約の取消、利用者escrow返却、既発行coinbaseの拘束/認可されたburn、成立済み役務権を別legにする。現GC2の反証でDが失権しても、LP/P/F等の残額をdaemonが自由に使えるわけではない。旧残額は元の処分権に従い、新しいrunwayへ加えない。[A10]

FiniteBudgetExhaustedになれば新規受付を止め、既存義務をdrainする。正規入金が実支出可能となり、必要reserveとhigh watermarkが回復した場合だけ、次の固定cycleで自動復帰する。認可自体の増額・更新をdaemonが作成しない。

### 9.6 無限の未払・拘束・queueを作らない

推論待ち、G14待ち、C1待ち、確認待ち、Court、成熟、market retry、支払、GCそれぞれにcount、bytes、native額、最古年齢、期限を設ける。再送・再取得で期限をresetしない。

OutstandingPayableは対応escrowの裏付け以内とし、未解決件数・拘束額が採択上限へ達したら新規債務を受けない。compactな失敗receiptと永久journalもサイズ予算へ含める。rawだけを消して無限の未払債務を蓄積する運転は不合格とする。

全資源と全期限区間について、既存義務、新規需要、最悪Court、回復reserveが実効処理能力の下界以内であることを確認する。GCも受付から発生するbytesを回収できる処理率とburst余裕を持たせる。

~~~text
任意の資源r、期限区間[a,b]について:
  受理済み需要_r + 最悪Court_r + 回復reserve_r
    <= 実測した処理能力下界_r([a,b])
~~~

1 block当たり1件等のmaturity/expiry sweepは、最大流入率・同時満期・遅い先頭案件を含めて評価する。empty queueの高速処理を実経済の処理能力として数えない。


## 10. 後続確認Workを通常運転へ組み込む

新しいcycleのEXEC anchorは、その時点の実際の選択枝から取得する。対象awardを含むこと、別EXECであること、WorkKey/Attemptが別であること、正規GC2認証があることを確認して初めて前のawardの確認量へ加算する。

新profileのtarget=maxではwork_weight=1であり、6以上の確認量には6正規Workが必要。540秒周期なら6件供給は理想条件で54分相当であるが、Court・Gate C・市場を含む54分決済保証ではない。1個の仕事を6回通知して6と数えない。

後続Workも通常job受付・資金・EXEC・推論・PANEL・完全再実行・Final・独立Gate Cを通す。GC2専用処理に追加capacityが要ることを全予約へ含める。先行awardの成熟を待って次jobの資金を用意する構造にはせず、運転capitalを別に確保する。

ClosedUnresolvedへ達した仕事の既発行GC2 certificate、Own/Score、用途別credit、他awardへの確認量、既成熟/未成熟出力の扱いは、前提RFC §9.5のconsumer別規範が必要である。reconciler側だけで既存creditを取消したり維持したり決めない。時刻超過を計算不正と同一視せず、nativeに定義された遷移をreceiptとして受け取る。未定義consumerがある場合は `UnresolvedConsumerPolicy` として当該profileを有効化しない。

全GC2をCourt hardまで保留する案を、安易な自動化の解決策へ追加しない。最遅5時間30分と6仕事×9分を単純合算すると6時間24分級となり、元の市場/解放/6時間資料期限を越える。時間契約を変えずに成立する安全なconsumer規則を先に確定する必要がある。

連続サービスの通常Workを正規条件の範囲で確認仕事として使用し、確認待ちのために別の無計算dummy laneを作らない。C1、確認weight、Court期限、marketの停止理由を別counterで表示する。

## 11. 保持・障害停止・自動復帰

6時間のt0は前提RFCの固定cycle開始T_iである。再起動、遅延C1、再取得、追加参照によって期限を延長しない。t0+19,800秒のCourt hard、20,100秒の市場/失敗会計、21,000秒のrelease witness、21,570秒の物理GC期限をそのまま使用する。壁時計の誤差を含む上限は21,600秒である。

| 検出状態 | 新規受付/署名 | 継続すること | 自動復帰の条件 |
|---|---|---|---|
| NoEligibleJob | 新規jobなし | 既存役務・GC | freeze前に有効job、全予約が揃う |
| FundsLow | 新規予約停止 | 予約済み義務、正規返却/支払 | 受理済み資金でhigh watermark回復、認可期限内 |
| DiskReserveLow | 新規資料受付停止 | 既存Court、予約済みGC | 実占有と最悪一時領域を再検査しhigh watermark回復 |
| RoleNotReady / ShareMissing | 当該cycle失敗 | 元担当の旧義務と正規handover | 必要quorum/receipt/custodyが正規に揃い次の固定cycleへ |
| ChainStalled / ClockOutsideBudget | 新規受付と期限敏感な署名停止 | 観測、既存資料、ローカル安全GC手順 | 正規同期・時計予算・全既存義務を再検査 |
| TransitionalIBD | 合意作用の送信停止 | 非巻戻しjournalと保全 | import終了、state/profile一致、receipt照合完了 |
| RetentionDeadlineMiss | 保存環境の新規受付・署名停止 | 期限管理、compact記録、前提RFCの回収 | 採択済み復元境界と正規終端を取得し資料義務整合 |
| HistoricalMaterialUnavailable | 検証できない枝への署名停止 | 状態保全、許可済みcheckpoint同期 | 採択済み新checkpointと非巻戻しjournal照合 |
| SigningStateUncertain | 当該鍵の署名停止 | 読取・記録・保全 | 確認可能な永続journal復旧。自動推測で再開しない |
| PolicyExpired / UnknownProfile | 認可外の操作停止 | 元契約の既存義務 | 新たな正規認可/採択。自動採択しない |
| CarrierPolicyUnproven / UnresolvedConsumerPolicy | 新profileの起動禁止 | 既存profileの元義務 | 正規採択された安全な規範・実装・gate完了。local switchで解除しない |

停止は新規受付と既存責任を区別する。disk不足時にCourt応答まで一律停止する実装にしない。一方、深いreorgや資料削除で検証根拠を失った場合は、欠損を無視して既存処理を成功させない。

チェーン停止中のローカル6時間回収は、合意上の無罪・返金・Final取消を意味しない。前提RFCの `LocalCopyExpired` とcompact責任を残し、復帰時は採択済みの正規終端/復元境界を要する。永続署名journalを6時間GCへ含めない。

## 12. process再起動

通常のOS service manager等はprocessの再起動だけを担当する。合意結果を承認せず、鍵・profile・認可を変更しない。連続crashには回数上限/backoffを持ち、diskをlogで埋める無限restartをしない。

restart時は次の順序で復元する。

1. 鍵/役務directoryのexclusive lease、network/profile、認可を検査する。
2. 非巻戻し署名/曝露journalとoutboxを読み、破損を検知する。
3. native同期とimport安定を待ち、selected/finalized receiptを取り直す。
4. 消費済み資金、受理済みpacket、終端Claimを照合し、未確定の送信だけを同一bytesで再送可能にする。
5. 期限超過の準備/仕事を元契約で終端し、資料inventoryと全reservationsを照合する。
6. current+2の不足分だけを再準備し、次の固定開始境界で復帰する。

途中まで実行した推論を再開する場合、canonical checkpointと入力・round・descriptor一致を検証する。再開不可なら同じ仕事を期限内に最初から実行するか失敗とし、失敗したcycleを新しいnonceで成功へ置換しない。

通常再開の準備予算は前提RFCの最大2 cycle=18分、最初のFinalまで合計27分という設計予算を継承する。初回bootstrapやmodel取得は別途計測する。再起動区間の欠落は記録し、通常600秒SLOから後付けで消さない。

## 13. 観測APIと無人運転の証拠

各nodeは、正規tip/profile/import epoch、ROLE、current/prepared cycles、stage/receipt、利用可能資金・予約・runway、実inventory、deadline、retry残数、停止理由、次の自動復帰条件をread-onlyで返す。これは提案する情報集合であり、現RPCへ実装済みとは言わない。

運転状態は `BOOTSTRAP / RUNNING / DRAINING / PAUSED_RESOURCE / PAUSED_CONSENSUS / PAUSED_AUTHORITY / RECOVERING` 等で区別する。RUNNINGでも一部ClaimがCourt中・未成熟であることを表示する。「node processが生きている」ことを経済循環の成功にしない。

cycle/Work/Attempt/ROLE、元資金、全carrier/receipt、C時計と独立wall/monotonic時計、全遷移理由を小さいイベントrecordで残す。状態機械の判断と観測集計を別実装で照合し、observerが停止していた間もnative receiptから再集計できるようにする。秘密share・seed・署名鍵は出さない。

## 14. 実装順序と受入条件

### 14.1 実装順序

1. 前提RFCのprofile/clock/反復round/target/有限Courtと、操作認可・予約・action IDのschemaを固定する。
2. daemon内reconciler、receipt index、署名outbox/journalを接続する。単一cycleで正規成功/失敗とrestartを確認する。
3. current+2の自動補充、通常jobの供給、ROLE交代を接続する。
4. 独立Gate C、後続確認Work、資金・市場・POSITION、全copy GCまで自動化する。
5. observerをread-onlyへ分離し、運転端末を切断して通常時計で検証する。
6. 同一full commitのMac/Linuxで回帰、再生、復旧を確認し、連続7日の通常時計試験を行う。24h・72hを同じ試験の中間gateとし、重複して別の10日試験を必須にしない。

### 14.2 必須gate

| gate | 合格条件 |
|---|---|
| 24h通常時計 | 160 cycleでTicket/NativeFinalの窓と全隣接gap≤600秒、欠落0。手動署名/手動carrier/手動補充なし |
| 72h中間gate | 同じ7日試験の最初480 cycle。ROLE交代、6h GC境界、実GC2/確認/複数POSITION、actor別資金・在庫上限内 |
| 7日無人継続 | 1,120 cycle。手動job投入・署名・carrier・UTXO分割・資金補充なし。全正常Ticket/Final gap≤600秒、欠落0 |
| 7日経済再投入 | 期限到来cohortの成熟・正規支払・native再支出を確認。期首/期末全勘定と複数回の実資金再利用の系譜が一致 |
| 観測端末停止 | observer/外部controllerを停止してもnative経路が継続し、後からreceiptで全結果を復元 |
| 需要枯渇 | 通常の事前予算付き実jobが通常受付から供給される。空job/偽receiptは拒否 |
| 搬送/consumer前提 | 決定的搬送のpermit/一回性/anti-spam/weight分離と、ClosedUnresolved後の全consumer遷移をnativeで検証。1項目でも未定義なら起動不合格 |
| 資金再利用 | 成熟/返却した実資金を次の正規仕事へ使う。AwardLockedの先食い、未発行報酬の循環融資なし |
| 有限予算 | runway終了で正しい停止。認可外資金の使用なし。正規補充後に自動復帰 |
| restart/reorg | 署名前後・送信前後・native受理前後・GC途中でcrashし、二重署名/二重払/失われた義務なし |
| ROLE境界 | 新担当ready、旧責任drain、独立seed、元Bond期限を維持して継続 |
| 反証・資料 | 最遅Court、最大同時役務、資料要求と通常仕事を重ね、6hの有限終端・実占有回収 |
| 故障時停止 | share/G14停止、bad input、資料欠落、clock/chain停止、disk不足で失敗を明示。偽成功なし |
| 移植 | 同一版・digestのMac/Linuxで同じreceipt/state/予約結果と復旧動作 |

7日連続の正常SLO試験（24h/72hはその中間判定）と、事前宣言した故障注入試験を分ける。正常区間で実際に発生した欠落・再起動停止を後から除外しない。故障時も600秒成功が続くと主張する拡張は、正規代替役務・独立性・追加資源を予約した別審査を要する。100倍時計の機能試験だけで通常運転の合格にしない。

費用と資本の長期性は7日だけでも証明しない。実使用料・報酬・手数料・保管・GPU費・拘束資本・未解決責任の時系列を提示し、どの資金流入に依存するかを明示する。初期資金を減らしながら回った結果は有限期間の無人運転として報告し、永久自給と呼ばない。

試験末尾の全awardが直ちに成熟済みであることは要求しない。期限到来済みcohortを全件判定し、最後の正常pipelineは件数・額・最古年齢の上限内で報告する。終わりの仕事の確認にさらに次の仕事が必要な構造を隠さない。停止ドリルでは新規受付を止めて旧義務をdrainし、新しいawardを作らずに正規確認Workを出せる経路が無ければ末尾は元契約の有限未成功終端へ進める。heartbeatを確認仕事へ数えない。

## 15. 既存RFCへの反映と未実施事項

RFC-0004へ通常job・一回性、0006へ反復roundとROLE引継ぎ、0008/0009/0010へ自動再実行・Court・資料責任、0011へ後続Gate C、0012/0013/0016へ認可済み資金・有限失敗会計・市場、0014へ分散導出・current+2・全容量、0015へ確認Workと成熟、0018へoutbox/journal/復旧/GC、0019/0020へ運転試験を統合する。採否理由は対応する既存ADRへ記録する。

今回行ったのは現候補の読み取りと設計文書の作成である。新しいRustコード、実運転認可、鍵登録、署名、資金移動、ノード停止/起動、時計操作、無人負荷試験、公開Fence変更は実施していない。

「現候補がすでに無人循環する」「新profileで600秒が実測合格した」「資本補充なしに永久運転できる」とは結論しない。本書は、それぞれを実装・計測して判定するための具体的な変更案である。

## 付録：今回の一次根拠

source root:

`LLM-chain @ bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`

| ID | rootからの相対path・読取箇所 | SHA256 |
|---|---|---|
| A01 | `kaspad/src/daemon.rs` 698–704、1597–1608、2026–2030 | `72464c9e0755b2c13daab687e1ecb5b2e73838c00d83963878e4396975eef715` |
| A02 | `kaspad/src/palw_tb1_holder.rs` 307–325、369–435、522–555 | `52d844c515dad7cae1ac57c7d32a5e7039eb39155fb21d31df2367bbbfe699a0` |
| A03 | `kaspad/src/palw_tb1_holder/successor_exchange.rs` 451–530 | `b8cdb38ebf15c23e4766cb014484cff042cbce291f9fca20a5f992083fda1e38` |
| A04 | `kaspad/src/palw_round_producer.rs` 129–205 | `d07df4361df74921b6dfb447a04db6d1c3711056637afb229958f0f0637cd8f1` |
| A05 | `kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs` 1–115 | `9ad4159f2d8df643bb930be19f211801d086271ea3ac703391b7495e20249a9b` |

A06の参照先（運用記録の保存先からの相対パス）

`default-schedule-execution/ordinary-original/observe_gen5_claim.py`

SHA256: `72a3490031edbfd3e6c2cc6d90df6d49da6a13853e4da355f13bc646495e6c25`。読取箇所1263–1325。settlement待機は現在このcopyの1310–1321行である。旧copyの1289–1300行という参照と混同しない。

ROLE/EXECの現結合、target、Final条件、work_weight、未採用clockの根拠は前提RFCのS02–S06/S11/S12と、元のRFC配布パッケージの根拠JSONに記録した。


### 資金・市場の追加一次根拠

以下も同じ固定source root配下。数式と自動化状態は提案であり、記載された既存仕様を根拠に追加している。

| ID | 相対path・該当箇所 | SHA256 |
|---|---|---|
| A07 | docs/rfc/0012-bonds-budgets-and-slashing.md 136、144–155、226–228 | 5153ab096ca10145450f9aa7a6cc0db784566dbf2d6229d78e6e2cba94ec2415 |
| A08 | docs/rfc/0013-model-work-accounting.md 94–117、140 | 9ca839d2e11b59bfb4d2128b6906aaf837b7fc417082cd4a1f6e8b67445de46a |
| A09 | docs/rfc/0015-dag-blocks-and-settlement.md 125–129、337–339 | c3246d680de2f3fdd8c114fbca7524aeae00fdfd266764a0b7d7ba7c6a330486 |
| A10 | docs/rfc/0016-position-market-and-rewards.md 58、84–96、127–143、181–201、221–249 | 162853b3482873fba79f7dfaa5544330b65872675399e5d38a4cdf9af8168ff6 |
| A11 | consensus/core/src/config/params.rs 6813–6836 | 0dcbb2d6047c19205848fef00c9a6e9fd55137ac083daea21ff2966bff76e26d |

### この文書から実装へ移す項目

実装成果を次の単位で追跡する。名称は提案である。

| 単位 | 完了条件 |
|---|---|
| AutonomyPolicy | owner別の用途・支出元・受取先・cycle/日/累積上限・失効・停止権限を署名しnativeに検証 |
| RoundReconciler | 既存AsyncRuntime/holder/producerへ接続し、同じreceiptから同じ必要actionを再構築 |
| DurableActionOutbox | intent、署名、送信、受理、終端の各crash境界で一回性を保持 |
| JobInventory | 通常jobと有限スポンサーjobを同じ正規受付へ供給し、freeze後に差替えない |
| TreasuryReservation | typed escrow、Bond、Court/回復reserve、outpointを原子的に照合 |
| SpendabilityAdapter | native成熟・settlement lock・未払/支払済み・outbox予約を確認し、実再支出を検証 |
| EconomicProgressor | 後続Work・maturity・market・役務支払を元期限内で継続し、consumer未定義を拒否 |
| LifecycleCapacity | 全queueと40件分のpayload、先行/境界、最悪Court、GCの総需要を予約 |
| RecoverySupervisor | 既存権限内の再開と、新しい認可が必要な停止を機械可読に分離 |
| AutonomyAudit | 全cycle、資金・資料の系譜、介入記録、失敗理由、残余pipelineを独立再集計 |

本書は上の実装を実行した記録ではない。公開有効化には前提RFCの設計gate、必要な資本・実資源、同一候補の通常時計試験を全て満たす必要がある。
