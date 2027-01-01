# RFC-0014 — EXEC credit・schedule・共通容量・難易度

- 文書日付：2026-11-26（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。EXECの採択済み責務を統合する。負荷連動受付の詳細とMWA1の仕事量配分・600秒目標は提案として扱う。
- 判断理由：[ADR-0014](../adr/0014-exec-capacity-and-consensus-clock.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. EXECの責務

認証され成熟した有限の仕事からExecCreditを一度だけ発行し、未来期間のExecScheduleへ割り当て、ExecBlockが正規permitを消費する。creditは譲渡可能通貨でも追加報酬原資でもない。

claim処理、モデル推論、資料取得、次scheduleの準備を通常の1slot producer処理へ押し込まない。認証・権利の準備と、許可された取引搬送を分ける。

## 2. 発行と用途

発行には成功Final、公開Court条件、成熟、依存、停止・取消なし、資本・bond予算、一回会計を必要とする。同じroot work、snapshot、sliceを別仕事として発行しない。EXEC_TXとEXEC_SLICEは用途・消費・予約を分ける。

MWA1の仕事量Wからcreditを導く部分は**提案**である。採用する場合は同じ認証済み当選仕事を使い、量子Q、端数処理、上限を事前固定する。端数を確率配分する場合は独立SCHEDULEの固定規則を使い、剰余偏り・有限拒否回数を定義する。permit数を増やして採掘Ticketを増やさない。

## 3. 事前schedule

新規契約の計画検査はRFC-0006 §6.1の依存ごとに必要な選択位置と資源を求める。header DAA/blue、認証したstate_at、候補DAA/blue、選択親辺数を区別する。同一DAAの後継、blueの飛越を許し、時計差を搬送回数に換算しない。ローカル推論時間は運転余裕の判断にだけ用いる。

受付・close・Original付替え・template・block受付・解放・importは元契約版と同じ予約を使う。全slotの段階依存と最遅適格反証を含め、既存義務と通常取引枠を引いた各位置で共通主要marker一つ、compute/transient Mass、bytes、検証量、保持stockを各単位で確保する。周期turnを使うprofileは全段階の期限内位置と供給の進行仮定を示す。搬送機会の未供給は別途記録し、空枠の通過で役務を完了させない。

未失効・未消費・未予約のcredit集合、予約、期間、policyを乱数公開前に固定する。SCHEDULEの正規certificateから一度だけ割り当て、結果を見て集合や期間を選び直さない。

ScheduleIdは対象集合、authority、seed、割当、未来slotを束縛する。署名されたpermit/slotと取引の接続先を別に結合する。通常tip伸長では割当を変更せず、個別取消は対象permitだけを無効にする。

未発効の共通carrier実装のScheduleId v1は、ASCII domain `MISAKA/PALW/SCHEDULE/id/v1`、固定長Borshの `ScheduleFreeze`、freeze block（64 B）、独立SCHEDULE seed（32 B）、割当結果のcommitment（64 B）を順に連結してSHA3-512で求める。freezeにはネットワーク、世代、round、roster、対象credit集合、予約、割当policy、未来slot範囲が入る。同じfreeze・seed・割当を認証する署名者の組合せでIDは変わらない。公開証明とその包含先は別途照合する。割当commitmentは当該policyに従って認証済み集合からreaderが再計算する必要がある。

未発効のSCHEDULE公開codec案では、RoundRefはSHA3-512で ASCII `MISAKA/TB1/SCHEDULE/round/v1`、network、suite、世代・round（各u64 big-endian）、roster、事前timing plan IDの順に束縛する。FreezeIdは別domain `MISAKA/TB1/SCHEDULE/freeze/v1`、RoundRef、QualRoot、freeze block、固定長BorshのScheduleFreezeの順で同じhashを使う。timing plan IDはASCII `MISAKA/TB1/SCHEDULE/timing/v2` とBorshの元計画ID・資源参照（各64 B）、VSSの交換・complaint・reveal終了境界、Ready開始境界（exclusive）・終了境界（inclusive）・公開下限（inclusive）・終了（exclusive）の順のblue score（各u64 little-endian）をSHA3-512で束縛する。VSSの各終了境界からReady開始境界までは厳密な昇順とし、Ready開始境界はconsistency終了を兼ねる。Nodeは4 dealerの公開終端を同一選択枝の各phaseで受理された有入力の搬送取引から再構成する。VSSとReadyは共通の受理取引走査上限を使用する。Ready終了と公開下限のblue差は最小6とする。Ready終了と同じscoreでfreezeした最速例でも、確認3辺、freeze証明の搬送・受理各1辺、受理から公開下限まで1以上を要する。署名時にも元のfreezeがReady終了以降であり、現在tipから公開下限まで3以上残ることを照合する。holderは選択tipが公開下限に到達し、freeze証明の受理と元の資格を確認してから署名する。公開窓には、この観測tipと、その後の搬送・受理・certificateの3ブロックを収容する最小幅4を要求する。搬送blockの選択親でも公開下限への到達を確認する。署名前に論理roundのFreezeIdとrelease本文のdigestを永続化し、同一席の再送は同じ本文に限る。これは実際の包含を保証する値ではない。VSS準備時のRoundRefは後で固定するcredit集合に依存しない。このcodec案のrosterは順序付きTB1座標・ML-DSA-87公開鍵の既存Tb1Roster commitmentとする。準備では全dealerの終端とReady票を照合し、公開時は準備済みrosterと元のrelease期間・署名済みshareを再照合する。Ready票は選択親を起点に準備窓内の各受理blockのacceptance dataから取得する。搬送blockのindexと取引IDを本文と照合し、受理blockのblue scoreをReadyの位置とする。履歴・本文が欠ければqualificationを生成しない。生成・受理は、このcontextに一致するrelease certificateから復元したseedを使う。公開profileの採択と、選択枝上の計画・qualification・release gateの認証が別途必要である。

SCHEDULEのVSS・Ready走査、freeze証明、release batchには、受付block、搬送block、本文中のindex、取引IDを対応付けた選択枝の履歴を使う。受付索引を枝刈りした場合、現在の候補実装がヘッダーから復元できる範囲は次のとおり。

| 受理ヘッダーと保持本文から照合できる内容 | 走査・公開記録の扱い |
|---|---|
| 選択親のcoinbase 1件でaccepted ID rootが一致 | 走査枠を1件消費し、この区間の役務取引は0件とする。 |
| 直接親が1つで、その本文の全取引IDがaccepted ID rootと一致 | 本文順に走査する。公開記録は指定した搬送blockの一意な有入力lifecycle取引に結び付ける。 |
| 上記以外（部分受理、複数親で役務取引を含む場合など） | 元の受付座標または同じ選択枝で正規に再現した座標が必要。取得できるまで履歴欠落として扱う。 |

accepted ID rootはソート済みID列を用いるため、単独では搬送元・元の受付順序を復元できない。archivalとpruned IBDの照合では、同じ選択親における受付座標、qualification、certificateを比較する。欠落時の停止は復元成功に数えない。

未発効の4席SCHEDULE案では、安定化blockはfreeze証明取引を受理した選択blockとする。証明取引はlifecycle payload `TB1SFS01`、FreezeId（64 B）、席番号（1 B）とML-DSA-87署名（4,627 B）の3組を昇順で運ぶ。署名本文はFreezeId、contextは `MISAKA/TB1/SCHEDULE/short-freeze/v1`。資格確認済みの元rosterを使用し、証明搬送blockの選択親でRFC-0006の短時間候補と同じ3辺・blue差3・DAA差1を検査する。署名者の選び方と証明取引IDはseedに混ぜない。これらは候補codecの規則であり、公開網への採択とholder側の永続署名ロックを要する。

同codec案のrelease batchは既存の `TB1REL01` とML-DSA-87を使う。freeze、安定化、batch搬送、取引受理、certificateの順に選択枝上の異なるblockを参照する。readerは受理記録からbatch取引IDと本文の位置を確認し、各署名票を受理blockのblue scoreに結合する。事前固定した公開窓で搬送・受理された票からcertificateを再構成し、既存batch-certificate commitmentの参照欄にbatch取引IDを用い、certificate blockのcoinbaseと照合する。生成側はcandidateの選択親までに受理されたbatchと予定blue scoreから同じcommitmentを求める。予定blue scoreは親より大きく、元の公開窓内でなければならない。受理側は実certificate blockの選択親とblue scoreで再計算し、coinbaseを照合してから認証済みseedを返す。この読取処理の前提は、同じ選択枝で認証した準備記録・安定化条件・公開期限である。公開網の有効化と署名者のshare公開判断は別途必要となる。

未発効の共通carrier v1では、同じ世代・roundの予約を一つのfreeze blockで固定する。`credit_set` は ASCII domain `MISAKA/PALW/SCHEDULE/credit-set/v1`、予約件数（u64 little-endian）、次にwork ID（64 B）のバイト辞書順で各work IDと用途1 B（EXEC_TX=0、EXEC_SLICE=1）を連結したSHA3-512とする。Nodeは実際の予約行から再計算し、同じworkの重複、同じround内のfreeze内容の不一致、集合commitmentの不一致を拒否する。集合を固定する時点ではslotを割り当てない。同一freeze blockでは同じworkを別roundへ重複予約できない。同じcarrier内でfreeze集合のworkを解放・取消する変更も、記録順にかかわらず拒否する。現行形式のcold復元・pruned IBDでも、解放後に残るlockからこの条件を検査する。別blockで正規に解放済みcreditを再予約する場合は、その時点の受付条件に従う。

未発効の新形式では、同じroundで最初のpermitを消費したブロックが、認証済みseed（32 B）と割当commitment（64 B）をそのroundのfreeze行に保存する。同じroundの後続消費はこの組と一致することを要する。cold復元・pruned IBDでは、この組とfreezeから各消費行のScheduleIdを再計算し、消費記録と対応しない組も拒否する。旧形式の行は従来の符号化で読み取る。

予定表の公開先行期間、生成期間、包含猶予、closeを別に定める。 共通carrierではfreezeとその後の公開が別々のglobal slotを使う。予約する最初のslotは、freeze時のRateClockより未来で、かつ最早公開時計（freeze時のRateClock slotとfreeze署名slot＋1の大きい方）に公開先行期間を足した値以上とする。先行期間が0でも公開carrierと最初の割当は別の署名slotを使用する。公開時は実際の公開slotから先行期間を再確認する。validatorは到着した壁時計秒だけで有効性を決めず、署名slot・canonical authority・包含境界を検査する。

### 3.1 testnet-12初回の割当policy（2026-12-03 採択）

testnet-12では、事前固定したcreditと空きslotをそれぞれ独立に順位付けし、同順位を組にする。割当policy IDは `3c7f04fa23f781019845761a03ffafa8c9456ad8e5113eb774d64b10b84cf3c4d514dc91373a3372011501144988a7e861aa5104a18a42cb8ed99877c609740f`。容量、寿命、発効DAAは公開profileで別に固定する。旧quantum配分はFinal集合から仕事を発行するため、既発行ExecCreditの割当には使わない。

- freeze前に、保護済みCourt・control容量および他の未終端予約を除いた利用可能slotの昇順リストを固定する。範囲・重複・件数上限を検査し、全creditを収容できなければfreezeを受理しない。slotリストのcommitmentを予約の認証対象に含める。署名前・受付時の両方で同じ枝の予約を照合する。
- 以下で `H` はSHA3-512、domainの共通接頭辞はASCII `MISAKA/PALW/SCHEDULE/`、件数・slotはu64 little-endian、用途は既存credit集合と同じ1 byte。slot集合rootは `H(eligible-slots/v1 || 件数 || 昇順slot列)`。以下の各domainにも共通接頭辞を付ける。
- `C = RoundRef(64 B) || FreezeId(64 B) || slot集合root(64 B) || 認証済みSCHEDULE seed(32 B)`。work順位は `H(work-rank/v1 || C || work ID || 用途)`、slot順位は `H(slot-rank/v1 || C || slot)` のバイト辞書順。衝突時はwork IDの辞書順またはslot番号の昇順で決める。公開後に取り消されたcreditのslotは空け、他のcreditを繰り上げない。
- 割当rootは `H(allocation/v1 || 組数 || (slot || work ID || 用途)のslot昇順列)`。既存ScheduleIdにこのrootを渡す。EXEC_TX・EXEC_SLICEは元の用途を維持する。未使用slotからcreditを追加発行しない。

符号化例：RoundRefは全byte `03`、FreezeIdは全byte `04`、seedは `00` から `1f`。work Aは64 byteの `01`（TX）、work Bは64 byteの `02`（SLICE）。利用可能slotは101・105・107。割当は 101→A, 105→B、割当rootは `a4bc49ff6ab58555629a77d4bb08bd91b27f939e477b3704a5608f2e58e10afcc26bfff1f48bc55dbd7031459dab79eb330a1246e88ac44513562ea8492bf77a`。この例は実testnetでの当選・署名・公開を表さない。

## 4. 共通carrierと1 BPS

共通carrierの設計目標はslot幅1000ms、global slotあたり最大1本とする。EXEC、BASE/heartbeat、Court/controlを同じ搬送容量へ含め、model数やproducer数を掛けたBPSにしない。

重複候補、再送、不正複数署名は正規BPSへ数えない。空slot、credit不足、producer停止を、無認証permitや過去slotへの新規生成で埋めない。1 BPSは一秒決済の保証ではない。

共通carrierへの実際の切替は採択済みの対象profileとactivationに従う。旧ネットワークのDAA換算やCourtの3120/10000境界を1000msで一括換算しない。

## 5. Court・controlの保護

既受理反証、資料応答、case終端、beacon進行、回復の容量を先に確保する。これらを運ぶために、まだ発行されていないcreditや同じ処理から生成するseedを要求しない。

CPU、RAM、IO、帯域、包含bytes、保持stock、検査役務を合算する。共有資料があっても、認証・参照・再開費用を二重予約又は省略しない。有限global calendarとcursorで複数claimの最悪分岐を収める。

## 6. 受付難易度と資源制御

FOW1のtargetは試行前に固定する。正規Ticketで並べるprofileでは`(ticket,slot_id)`等の固定順位を用い、受付のためだけの追加Ticket抽選を重ねない。既受理救済へ新しいDやnonce探索を要求しない。

global容量・保護calendarの採択済み制約は維持する。負荷連動の全claim受付難易度・指数更新等の未採択詳細は提案として扱う。対象profileの更新式、上下限、空epoch、初期値、観測対象、閉鎖タイミングを未定義のまま有効化しない。

MWA1の初期案は共通固定targetと共通仕事単価を使う。winnerだけの仕事量を全試行供給として測らず、target低下と報酬単価の無限増加を連動させない。資本/経済floorによる拒否と単なる落選を区別する。

## 7. 生成・消費・失効

同一permitの複数block、競合取引、遅延候補、closed slotは共通の順序関数で扱う。選択済みprefixへ後から挿入しない。署名journalは合意状態とは別に保持し、restart/reorgで同一permitへ別payloadを署名しない。

authorityのreorgはcanonical branchに従って戻す。曝露済み乱数、署名済み事実、残存責任をundoで消さない。失効creditを別scheduleへ無料移送して復活させない。

## 8. 600秒決済目標

600秒はMWA1が提案する台帳確定frontierの運用目標であり、claimを600秒で強制Finalにする期限ではない。120秒計画epoch、原claim責任期間、公開異議期間、slot、報酬成熟を別々に定義する。

必要仕事供給、認証速度、schedule先行、通信・検証容量が揃わなければ目標を達成したと表示しない。600slotのうちCourt/controlが占める分を引かずに毎分60取引blockを保証しない。

### 合意判定とローカル準備の分離

Node、Court、G14およびTB1の性能改善は、既存の合意、認証、受理順、署名・資料義務、容量保護を維持し、決定から分離できるローカル準備に限って段階的に導入する。資料取得・純粋検査は有限資源の範囲で並行できる。準備結果は選択枝・元profile・認可・期限への結び付きを再確認し、既存の確定経路へ渡す。採用は旧新の状態・判定の一致と、準備待ち・実包含待ち・権限待ちを区別した対照計測で判定する。600秒はsettled frontierの平均進行目標として個別に計測し、Claimの期限、TB1周期、最短のfinalityや決済保証とは見なさない。

推論開始間隔は同一の単調時計で別に記録する。再編で無効になった準備結果を確定処理に渡さず、元契約に基づく署名履歴・未決義務・予約を保全する。

<a id="9-受入条件"></a>

### 8.1 受入条件

事前集合の差替え、seed再利用、二重permit、close後生成、未来authorityへの循環、公開Court条件未達の発行、複数modelでのglobal枠超過、Court飢餓、ゼロ供給epoch、restart/reorgを試験する。BPS、充足率、credit在庫、frontier遅延を別に計測する。

## 9. 時計・heartbeat・massの境界

blockの受付回数、選択DAA、slot cursor、経済的仕事量を別の値として扱う。carrier受理ごとにDAAが必ず増えるという前提を置かない。各遷移はparent状態の正規clock/slotと対象profileの更新則から次状態を導く。

heartbeatは復旧・時計進行用の条件付きcarrierであり、PALW実推論、認証済み仕事、EXEC消費又は受賞を表さない。非前進riderを繰り返しても必要な時計前進を永久に延期できないよう、対象slotと受付容量に帰属させる。通常attempt、heartbeat、EXECの難易度・有効時刻・成熟・配分枠を取り違えない。

block massはbyte、script、署名検査、native state read/write、Court資料の上限を対象profileで固定する。decode、巨大allocation、暗号検査の前に長さ・個数・境界を検査する。ML-DSAのsignature幅に対応するscript上限は当該native profileへ束縛し、旧署名方式の上限で新profileを切り捨てない。

明示的なBASE復旧やbootstrap条件は元profileの無活動判定・期間・上限に従う。モデル採用BFTやdevnet時計から、通常仕事なしの恒常的発行経路を作らない。devnet用の短期値はgenesis生成前に固定し、既存履歴の途中で適用しない。

<a id="t13-clock-separation"></a>

### 9.1 T13の停止・再開と時計の境界（隔離Devnet）

FastFinal600と単調なSCHEDULE時計を持つ隔離profileに適用する。公開T12の履歴、既存の署名、未決責任、残高、報酬予約、既存Fenceは変更しない。次の表にない期限は受付時の規則に従う。

| 入力 | 用途 | 消費してはならないもの |
|---|---|---|
| 選択親の認証済み経過ms | 600秒の採掘開始周期、自然当選の観測窓、時刻契約の異議期間、時間制発行枠 | ブロック数から換算した時間 |
| 対象遷移のDAA | Fence、規則選択、署名済みの外限・UTXO成熟 | 固定秒数、未実行の採掘回数 |
| 選択親子辺 | TB1の段階、親で可視になった資料の次の収録機会 | Blue差やDAA差に比例した複数の辺 |
| 元契約で認証されたPALW Work | 後続確認と報酬成熟 | Heartbeatのfork choice重み、経過時間、EXEC数 |
| Heartbeatの復旧間隔 | 搬送停止時の復旧と期限処理。基準120秒で、実際の許可は親と発効規則による | 当選、発行権、実行済みJob |

**選択遷移。** 親 P の正規post-stateから同じブロックに束縛された経過値 E(P) と、P のヘッダ時刻 T(P) を読む。起点 O は署名済みprofileとSCHEDULEで一致させる。単調時計V2の子 C では `E(C) = max(E(P), T(P) − O)`、絶対時刻は `O + E(C)`。発効前の親からの初期化だけは元規則による。起点未満、加算overflow、異なる親・policy、発効後のcursor欠落ではその時計を要する処理を進めない。候補自身のtimestamp、端末時刻、仮想先端を履歴の親の代用にしない。再起動・IBDは同じ親の状態を復元し、reorgでは分岐点まで戻して再計算する。枝をまたいで最大値を共有しない。

**供給と期限。** 周期番号は `floor(E(C) / 600000)`。平均当選目標は別の統計量である。停止後は現在の受付可能な系列から再開し、飛び越した周期のJob、当選、枠を遡及生成しない。独立ラウンドの受付先は次周期、開始60秒前の境界以降はその次の周期とする。新規の反復供給でDAA差から失効周期数を求めない。既存署名のDAA外限や期間を越える場合は元の権限で供給せず、後継の事前同意を要する。Courtは元契約の公開成立と異議窓、資料保護、終端条件を維持する。採掘停止を理由に公開成立を推定しない。

**初回収録。** [RFC-0006 §9.2](0006-tb1-randomness-and-release.md#t13-first-child)の選択辺と独立ラウンドの時刻制準備を区別する。独立Jobは両用途のReadyが親状態で可視であり、実候補のBlueがReadyより大きく、DAAが後退せず、原期限・予約・容量の全条件を満たす最初の子から検査する。新規提案、保留署名の復旧、署名済み再送で同じ判定を使う。署名・送出直前に選択親、取込世代、候補BlueとDAA、見積の適合性を再検査する。変化時は元意図を保持し再読する。親Blue、親Blue＋1、DAA増分で候補を推定しない。段階別の必要辺、占有と原外限が両立しない新規予約は開始しない。空き辺を保証できない区間は未実証とする。

**発行と成熟。** 発効済みのHeartbeat自身の補助金はゼロ。手数料と過去の支払を区別する。最小検証GC2の名目Cは元の経済条件と実CCUに固定し、[RFC-0015](0015-dag-blocks-and-settlement.md#t13-source-clock)とRFC-0016の確認、未発行額、一回消費を維持する。時間制の新規発行上限には認証済み経過時間だけを使い、同じ経過区間と初期在庫ならHeartbeatの密度で追加の枠を作らない。停止だけで受給権や未使用周期の遡及発行を生じさせない。旧DAA補助額表の置換には、対象lane、初期供給、時刻別の上限・丸め・残額、移行時の消費済み額を別版に固定し、生成・検証・再生を同時に切り替える必要がある。未定のprofileで秒換算や新規発行を許可しない。

<a id="t13-lease-admission"></a>

**独立Leaseの同意と復旧。** 隔離Devnetの独立Leaseと審査付きJobの生成担当は、仮想候補を読める同一世代の間だけ判断を再利用する。選択親が同じでも、仮想候補の更新世代、Blue、DAA、取込世代の変化を検出したら再読する。候補Blueは親より大きく、候補DAAは親以上とする。親のDAAを受付の代用にしない。ローカルな世代番号を署名対象や他ノードの受理条件に加えない。

- Lease所有者と稼働鍵の新規予約は候補DAAが `[not_before_daa, expires_daa)` にある場合だけ。元の同意対象・席・世代と完全一致する予約だけを `[not_before_daa, drain_until_daa)` で復旧できる。親が期限前でも、実候補が上限に達していれば不可。復旧期間を使って新規予約を増やさない。常駐workerの別の署名済み方針にはその方針の上限規則を維持する。
- 同意の事前検査・予約、署名、送出、手数料予約、署名済み取引の再送に至る各段階で候補を照合する。候補が変わっても元の予約・署名・費用枠は消さない。失効した独立Leaseに履歴照会を繰り返して別の役務の支払いを止めない。実際の受理は各ノードの合意検査に従う。

**EXECの再照会。** [隔離生成担当の1秒round](proposals/RFC-T13-Exec-Market-1s.ja.md#exec-recheck)は送出候補を探す単位とする。生成担当の起床、取引の到着、DAAの変化、空の候補の再選択はいずれも認証済みRateClock、割当、仕事量、成熟を進めない。再照会のたびに現在の親から権限を読み直す。親の時計が次のslotに届かない状態と、使える割当で本文が空だった状態を分けて記録する。

**公開判定前の比較。** 同一起点・同じ最終経過値と同じ認証済み仕事・支払条件で、疎な親列、Heartbeatのみ、毎秒EXEC混在、停止後の復帰を比較する。同一DAA・Blue飛越、受付境界前後、同一親の候補差替え、外限超過、restart・reorg・IBDを含める。周期、収録可能辺と実際の占有、Court資料、正の後続Work、発行可能額・実出力・未発行額・既消費IDを別々に照合する。親ヘッダ時刻の許容幅、停止中の異議搬送、後継予約の供給を実測し、未観測を合格に含めない。

### 当選候補限定Panelとの接続

新policyではEXEC公開前に全登録slotの最大需要を元期限別に予約する。候補受付で該当slotの予約を個別Claimへ原子的に移し、再送時は一度だけ計上する。未提出・終端時も既存Court、資料保持、reorg義務に必要な部分を残す。 受付条件は[RFC-0004 §3](0004-fow1-execution-and-ticket.md)に従う。

搬送する各取引とブロックには対象networkの既存Mass検査を適用する。PALW専用Gas、追加の支払資産、推定当選率に基づく予約割引は導入しない。期限までのサービス量、資料の保持量と既存Court義務はそれぞれ元の単位で予約する。単一取引がMass上限内でも、将来の役務を期限内に収容できるとは限らない。G14の完全再実行を割り当てるのはRFC-0004の当選候補受付に成功した後に限る。

### 局所証拠契約を持つ全 slot の予約

EXEC 公開前に全登録 slot が当選する条件で、各 slot の decoder・入力上限・署名済み Court 時計から需要を導く。各時点の compute Mass、transient Mass、検証量、資料保持 bytes、裁定枠の各上限を守る。受付した Original に同じ予約を一回付け替え、失効・終端・GC は対応する予約と責任だけを解放する。有償搬送の本体と参照取引は一組で検査する。独立した段階は元の期限内の異なるブロックで処理できる。既存 Court と TB1 の義務・通常取引の余裕を残す。いつ含まれるか制約できない負荷の同時ピークを勝手に割り引かない。

新契約の証拠枠は、同時反証件数に「1件の異なる座標数 × 最深 opening 搬送上界 ＋ 必要なモデル断片数 × 1断片の保存上界」を掛ける。共通断片の最後の保持者にも十分な予約を残す。Original と二つの source body は別に計上する。期限検査はモデルの探索深度、局所再実行、提出・裁定・包含を扱う。最大16座標の要求は16件の応答の同時包含を意味しない。TB1 の保持枠9 MiBは従来の用途に確保する。

### 分割反証の予約

当選可能な登録 slot ごとに、通常の資料供給・台帳上の opening に加え、独立した有償分割反証の保持量、搬送 Mass、包含間隔、終端裁定の処理量を確保する。ケースには本文、ヘッダ、各断片の索引・支払記録を含む。断片と対応する参照は同じ段階で収容し、後続断片は元 hard 以内の別ブロックに収容できる。全 slot の予約・Claim への付替え・終端後の解放には既存の予約台帳を使用する。通常要求と分割反証は独立に枯渇し得るため、運用時に両方の上限と使用状態を確認する。

旧契約はnative搬送のCourtマーカーを同一ブロックにつき1つとし、保護期間の重なりを拒否する。hard当日、またはその後も未解決義務を保持する旧予約には元の保証を維持する。

### 新規有償契約の期限別共有容量（2026-12-05 採択、公開未有効化）

新契約は保護期間の重複を許す。共有暦の各搬送枠は、選択系列上で利用するマーカー、包含bytes、compute/transient/storage Mass、検証役務を持つ。資料の保持stockとIO・帯域は搬送枠と別軸とする。各枠の上限から既予約と通常取引・プロトコル制御の確保分をchecked arithmeticで差し引く。ブロックごとにマーカー1件という制約は維持し、複数Claimには別々の枠を与える。

受付時に通常要求と正当な最遅分割反証をともに見積もる。依存順のある要求・応答・断片・filing・裁定を、先行段の最悪完了と次段の元期限の間に収まる枠へ割り当てる。共通容量から取る選択順は期限、登録順、元slot ID、段階番号、枠番号で固定する。各枠の利用可能時刻と保証できる包含間隔をnetwork policyで与える。各段階の受付可能位置以降で、元期限に収まり全資源が空いている最初の枠を選ぶ。依存する後段の受付可能位置は先行段の保証完了位置と契約上の応答間隔から導出する。同じ段階が複数の枠を要するときは、同じ順序で全枠を確保する。必要枠を配置できることをEXEC closeで選択親から検証する。全枠と保持stockが確保できたslotだけを受け入れる。バッチ内の先行slotも既予約として扱う。

予約暦は選択系列の利用可能なブロック位置を基準にし、対応するDAA上限を元契約で検査する。DAAの増分をそのまま搬送回数に数えない。前後依存を満たすために必要な枠数と、選択系列に必要枠が含まれるための検閲・進行の仮定を明示する。仮定を満たせない設定では新規契約を発効しない。実際に適時発生した資料義務は、利用予定の枠が空で過ぎたことを理由に破棄せず、予約済みの追完・裁定枠へ引き継ぐ。未決義務は元契約の終端まで残す。終端後は未使用の将来枠と保持stockをそれぞれ解放する。旧予約が存続する区間は保証済みの容量として差し引く。

周期位相を使う新契約では、元の最終Final期限とnotice幅から最遅noticeのDAAを固定する。その後に資料取得、完全再実行、提出、裁定の署名済み区間を順に置く。資料取得・提出・裁定の各区間で、開始後に全幅が入る最初の割当位相から必要数の異なる周期を確保し、最後の位相末尾が区間期限を越える場合は拒否する。各枠を識別するのは位相と周期番号であり、同一DAAの後継で同じ枠数を増やさない。選択枝が当該区間を通過することが前提となる。元登録の予約は最遅notice、各窓幅、段階別marker数を保持し、Originalへの付替え後も同じ予約から時刻を復元する。Finalで実notice期限が短くなっても、元予約を遡及的に移動しない。

段階別予約の登録とEXEC closeでは、選出1席のG14承認・参照・責任同意の3取引を同じ位置に計上する。通常受賞ではmarker・登録context付き参照・job token開示の3取引を計上する。各組のcomputeとtransientの軸別最大を既存の段階需要に重ねる。登録時に入力額が定まらない取引のstorage Massは、この見積りからは導出できない。通常クライアントは実際の署名済み取引について個別標準上限と組のstorageを含む各軸のブロック上限を送信前に照合する。

新しい段階別予約を持つClaimの資料応答は、元の割当DAAを通過しても未応答なら、同じ座標の元区間内で追完できる。選択候補より後で、当該位相に属し、他の座標と旧Courtの予約がなく、元期限までに包含遅延を確保できる最初の位置を用いる。追完受付時にも応答・参照の両入力の予約所有者と残手数料を照合し、不足時は追完枠を消費せず元の未応答と期限を保つ。元の割当・支払入力・責任条件は保持する。通常templateは候補に正規の応答と参照が揃えば、指定入力・手数料・残予算・署名済みMass・資料を照合してそのmarkerを優先する。追完位置の通過による供給履行や新たな供給者defaultは発生しない。

同じtemplate候補に複数Claimの参照取引がある場合は、予定座標の元Claim・attempt・予約・slotと資金入力に一致する参照を選ぶ。応答と参照の実取引について、各入力のUTXOからstorage Massを算出し、各取引の標準Massと必要手数料、組の署名済み保護Massを照合する。選択済みの組を補充処理まで保持し、競合する参照と主要markerを後続候補に残す。通常取引にはこの組の排他を適用しない。

固定blueのEXEC・PANEL closeと具体的な資料応答DAAは同じ主要markerを使用する。段階別契約で応答枠を選ぶときは、既存assignmentの未到来closeが入り得るDAAを除く。候補上限は、観測DAAに残りblue差と1選択辺あたりの最大DAA進行の積を加えた値と、元release DAAの直前との小さい方とする。DAA進行の正の下限を仮定しない。逆に新しいOriginal日程契約のTB1割当は、この区間に既に具体的な応答・追完の予約があれば受理しない。最新noticeに対する取得・filing・裁定の段階予約も双方向で保護する。段階内で実際にそのslotが所有する位相を占有範囲とし、EXEC closeでは全slotを台帳書込み前に照合する。これらの検査は包含や応答の実績を表さない。

同じEXEC closeの段階別slotには、既存予約に使われておらず、当該slotの全段階が期限内に収まり、既存TB1 closeと競合しない位相を列挙する。各slotに異なる位相を割り当てられるときだけ全体を受理する。決定順は署名済みslot番号の降順、各探索の候補位相は昇順とし、同一探索内では訪問済み位相を再訪しない。先に仮割当したslotを別の適格位相に移せる。既存の台帳予約は移動対象に含めない。段階別契約を含まないcloseには従来の割当順を適用する。

固定closeが取得段階の先頭枠を使う可能性がある場合、同一位相の次の完全な窓へ取得を繰り下げられる。元noticeから定めた取得・再実行・filing・裁定の各期限を維持し、最終枠まで収まる日程のみ予約する。繰下げが生じたときは実際の取得開始DAAを元予約に保存する。後続TB1割当・Original・復元もこの配置を読む。各段階の選択位置で、同じ時計のTB1役務は同時ピークを取り、相関の保証がないblueとDAAのピークは加算してcompute/transientの残量を検査する。

隔離のローリング日程profileでは、新規EXECの予約を作る際、有効なTB1割当と、profileで指定した有限世代数の後継EXEC・PANEL closeを同じ配置検査に含める。初回のopeningは隔離genesisに含め、選択済み初回ROLEのfreeze policyに一致させる。以降は選択済みhandoverがcommitするopeningから各期限を導出する。全段階の必要枠が元の締切に収まる場合に限り新規受付を行い、将来のTB1割当のため確保しているMassをCourtへ貸し出さない。受付前のCLI、template候補、通常の合意foldで同じ日程上限を使用する。既存の予約と過去の受理規則を維持する。保護した世代の範囲は試験証跡に記録し、その範囲を越える継続を保証しない。

公開前に、保護期間が重なる複数Claimの最遅提出と依存付き応答を同時に走らせ、全てが元期限内に裁定可能であることを確認する。各軸を一つずつ超過させて新規受付が拒否されること、restart・reorg・IBDで割当と元期限が一致することも確認する。

### 有償搬送の登録時と署名後の資源照合

包含bytesにはnativeの取引推定サイズを使う。slotのtransient Massを既存の1 byte当たり係数で切り捨て除算すると、1搬送枠の合計サイズ上限になる。参照と同じブロックに載せる署名済みグループは、永続化・提出前にcompute・transient・storage commitmentを軸別に合算する。ノードは包含時にstorage commitmentを実UTXOと照合する。登録時点で入力と釣銭が確定していない段階では、将来のstorage Massはこの集計からは確定しない。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 未認証仕事の増幅と起動循環の禁止

新しい合意仕事からのEXEC credit、期間発行枠回復、Gate C認証数、後続認証数は、正規GC2認証と一回receiptから導出する。偽Claimが次の偽Claimの発行能力を無制限に増やさない。

既存Bondに基づく有限登録権と、新規認証仕事により発生する権利は別台帳項目とする。元本の同時責任、期間枠、資源枠を全て照合する。

genesisから最初の認証を作るための役務・乱数・搬送は、有限のbootstrap契約を明示する。最初のcreditを得るために「既に次のcreditが存在すること」を要求しない。bootstrapを通常profileの無認証fallbackとして永続利用しない。

無認証ブロック、heartbeat、空carrierは有限の搬送・時計の用途に使えても、安全性weightや履歴の確定根拠にはしない。生成・伝播のspamは、登録費・帯域上限・資源予約・peer制限で別途抑制する。

### GC2 資源

新規GC2契約の登録時に、実行主体と資源の種類ごとに上界を予約する。

- **G14・Gate Cの役務枠**には、完全再実行の回数、時間、RAM/VRAM、取得・保管の上界を計上する。公開監視者のオフチェーン再実行量も、Node共通の検証予算からは差し引かない。
- **Nodeの検証枠**には、正規受付で実行する署名・割当・証明書の検査、局所反証の決定論的演算、openingの認証、断片の組立・ハッシュ、状態更新・期限掃引を計上する。受付で実行する再計算があればその実上界を含める。既存の再実行単位を一括で削除する前に、呼び出し元ごとに実行主体と実際に予約する処理を確認する。
- **搬送枠**には、実際に収録する全carrierのcompute・transient・storage Massと取引bytesを、元の期限ごとに計上する。Node検証、Court、TB1、Gate C、通常処理が同じ枠を使う場合は同時需要を合算し、予約を重複付与しない。
- **保存・配信枠**には、Nodeが保持する合意資料と局所証拠、供給者が保持・配信するTRACEと共通モデル資材を個別に計上する。Nodeの保持期限はRFC-0009、解放と復元はRFC-0018に従う。

旧署名・旧予約は受付時の契約で評価する。新しい資源配分は版付きprofileに結び付け、既に成立した予約や未決責任の余力を流用しない。

料金支払いは無制限のNode計算負荷を許す理由にならない。安価な構文・署名・上限検査を先に行い、重い処理へ進む前に予約を照合する。

同時に最大期限が到来する場合にも処理可能なprofileとする。容量不足時は新規登録を制限し、既受理義務を省略しない。Gate C不足時にG14だけへfallbackしない。

### TB1・GC2の選択枝共通マーカー予約

新規の版付き契約では、TB1とGC2で 期限別共有容量の同じブロック枠を使う。予約の起点は実在する選択親とし、将来枠はその親から選択親辺をたどる順序で識別する。将来のブロックハッシュを予約入力に要求しない。異なる起点の既存予約は、同じ選択履歴上の位置に正規化してから照合する。選択枝が異なる位置や、同じDAAに属する複数の位置を、一つの枠とみなさない。

各候補枠について、選択親からの到達に適用される合意規則と選択枝の履歴から、blue scoreとDAA、既予約との重なり、前段完了からの最小間隔を判定する。枠を確保するには、その枠に残る到達可能な座標が元の受付区間と期限に収まり、全ての先行条件と資源上限を満たす必要がある。blueとDAAの対応を安全に絞れない場合は、その枠を割当不可とする。観測した進行比、DAA増分、未確認ブロック数を枠数の保証に使わない。予約表が示すのは、規定のチェーン進行と包含の前提の下での履行可能性であり、実際の包含は各carrierの受理時に確認する。

成立済みの予約と通常処理の確保分を先に差し引く。対象期間内のTB1のROLE・後継認証・切替に必要な枠は、選択履歴と採択済み日程から先に保護する。後継席が未確定でも、枠の保護によって役務鍵や担当者を認可することはない。旧予約を同じ枠へ安全に正規化できない場合は、重なり得る全位置で元の上限を確保する。残りの枠に新規仕事を、元期限、登録順、元slot ID、段階番号、枠番号の順で決定論的に配置する。各枠の主要マーカーは1件とし、Court・TB1・GC2・通常処理のMass、包含bytes、検証量を軸ごとに検査する。保持stock、論理I/O、帯域もそれぞれの上限で照合する。新規契約の全枠を確保できた場合にだけ、予約・資金拘束を同一状態遷移で確定する。

予約には起点、契約版、割当、段階と枠、元期限、資源量を結び付ける。reorgでは外れた枝の予約・消費をundoし、採用枝の受付・包含を再適用する。存続する予約をずらせるのは、元契約が許した同じ段階の追完枠に限る。元期限内に依存する残りの全枠を確保できなければ、元契約に従い役務を未成功で終端する。既発生の資料義務、未決責任、露出・署名ロック、元契約の返還・精算条件は保全する。枠の喪失だけで帰責やSlashを成立させない。

隔離の受入試験では同じ選択親から4台が同じ割当と予約commitmentを返し、ROLEから後継切替までとGC2の全段階が実際に各期限内に収まることを確認する。DAAが繰り返される位置と大きく進む位置、枠不足、元期限超過、既存Courtとの競合、reorg・restart・IBDからの予約復元も照合する。日程・資源を満たさない候補は運用署名と資金拘束の前の読み取り照会で拒否し、合意受付でも選択親から再計算する。

### GC2 ROLE候補と世代交代

active候補数上限は登録・次epoch昇格で扱う。候補を1件増やした結果、既存active集合のfreeze全体が失敗する方式を採用しない。

待機キューも有限容量・期限・費用を持つ。順位・昇格は選択枝の決定的順序で定め、ローカル受信順にしない。seed公開後の候補入替え・恣意的trimは禁止する。

Gate C母集団、成熟元本、世代更新の権威は、先行する認証履歴・明示bootstrap起点から導出する。未認証carrierを多数作るだけで、成熟待ち、ROLE交代、担保解放を安全性上の有効状態へ昇格させない。

### 隔離PLAN6の条件付き共有枠

隔離TB1KEY05を認証した世代では、元の選択親、世代、担当、登録slot、料金、資源、保管量、七段階の上限単位数とOriginal・G14の各1件を署名する。隔離の段階順の上限は48・16・16・16・3・1・1。署名後に親が進んでも、同じ元契約のcommitmentをDEALで再検査する。受付時には単独の1単位が物理枠に入ること、原資、保持stockおよび契約の同時受付上限を検査する。将来のsource辺や、指定DAAまでに到来するブロック数を予約内容に含めない。

各実候補でそのblue・DAAと元の終了条件を照合する。固定予約の次回の選択辺、既存TB1/ROLEの有償区間、実Court・保護相を先に確保する。通常処理の100,000 Mass分を保ち、1ブロック1マーカー、bytes、compute/transient/storage Mass、検証量、I/O、帯域をそれぞれ照合する。条件付きのEXEC/PANEL公開は実freeze・short-freeze・batchの受理順に従う。新しい条件付き役務は署名だけでは将来のマーカーやMassを占有しない。Original・G14は実取引群と元の勝者役務に計上済みの検証量を使って残量を確認する。元の証明、期限、祖先、UTXOの資金、通常の受理は引き続き必要である。

DAAが据え置かれても実候補が異なれば、その候補の空きを再検査できる。Court相や固定予約に重なる候補は使えず、空きのある後続候補まで待つ。TB1の元freezeは正確なblueに到達したときの受理を要する。GC2PLAN6のCloseは署名済みblue上限まで、実際に準備・Original・G14が受理され、共有枠が空いた候補を使う。期限に達したときは元の未成功・保管・返還の規則を適用する。過去の署名済み契約は元の予約方式を適用する。


### TB1後継契約の既定日程と共有枠

新規の隔離TB1KEY06では、[RFC-0006の既定日程](0006-tb1-randomness-and-release.md#隔離tb1key06の既定日程と実受理による進行)を共有暦で導出する。採択するprofileに、元日程から許容する候補の生成規則、blue・DAAの探索範囲、候補数上限、段階別余裕を版付きで定める。候補を後継切替位置、各用途のblue cutとDAA境界、正規化したopeningの順で比較し、全段階の成立条件を満たす最初の一件を返す。候補の生成・順位は選択親とprofileから再現でき、ローカル時刻・受信順・利用者指定に依存しない。範囲内で日程が見つからなければ受付を待つ。既存TB1・ROLE・Court・Gate C予約と通常処理分を先に差し引く。隔離profileでは通常処理100,000、一時Mass上限500,000、1ブロック1マーカーを維持し、各資源軸と提案行の保持枠も照合する。

成立性照会では、確保する保護枠と、元の上限・期限の範囲で実受理後に再検査する条件付き枠を示す。条件付き役務の署名は、将来のマーカーやMassを占有しない。各実候補で前段の受理、blue・DAA、既存予約と実搬送の残量を検査する。GC2の単位数、同一slotのOriginal・G14各1件とその順序、署名済み終了条件は元契約に従う。

隔離試験では同じ選択親から4台が同じ日程を返すこと、競合する候補の除外、先行処理の遅延時の再検査、元期限での未成功終端、reorg後の予約・受理状態の復元を確認する。具体的な公開profileと発効境界は公開採択で確定する。


#### 隔離既定規則V1

本節の定数は新規未署名KEY06の隔離探索規則であり、公開profileの採択値ではない。元第5世代に対して作成した候補形を探索の開始形として固定する。この開始形を実測済み・成立済みの日程とは扱わず、通常受付と隔離4台の実履行で判定する。

元openingの3用途で最も早い最初のblue cutをB、導出元の認証済み状態blueをSとする。候補の追加blue遅延dを0からmin(元blue_stride, 1,024)まで昇順に調べる。最大1,025候補とし、次の一つの生成式を使う。

| 項目 | 規則 |
| --- | --- |
| PANELの最初のblue cut | max(B − 54, S + 16) + d |
| PANELのVSS準備4区間 | 元の隣接cut差を保存する |
| EXECの最初のblue cut | PANELのREADY cut + 4 |
| EXECのVSS準備4区間 | 元の隣接cut差を保存する |
| EXEC close | EXECのREADY cut + 24 |
| PANEL close | EXEC close + 20 |
| ROLEの全6 cut | 元の各cut + 16 + d |
| EXEC release開始DAA | 元の終了DAA − 69 |
| PANEL release開始DAA | 元の終了DAA − 83 |
| ROLE release開始DAA | 元の終了DAA − 32 |
| 全用途の終了DAA、freeze policy、blue／DAA stride | 元の値を保存する |

前任が既にこのblue配置を持つ場合、元の3用途全cutを開始形として保存する。認識条件はEXEC最初のcut＝PANEL READY + 4、EXEC close＝EXEC READY + 24、PANEL close＝EXEC close + 20である。最初のcutがS + 16に不足する分とdだけを全cutへ一様加算する。初回の54前倒し・ROLEの16後送りを世代ごとに繰り返さない。release開始DAAも元の終了DAAとの差で再計算し、前世代の開始からの48・59減算を累積しない。これにより後継世代で既定変形自体による日程のずれが蓄積しない。

演算のunderflow・overflow、ゼロstride、元の役務区間からの逸脱は拒否する。S + 16は4席のKEY06と認証・観測・切替に対するblue余裕であり、その間のDAA増分を定めない。DAA候補は表の一点ずつとし、blueの探索と結び付けた観測速度の換算をしない。順序は後継切替条件、各用途の数値cutとDAA境界、openingの規範符号化で比較する。この生成式ではdの昇順と一致する。すべての定数、候補順、元profile familyをrules_idに含め、source_parentとrules_versionと共に署名へ結合する。

候補ごとに既存のNative Allocationと同じ共通枠を検査し、全TB1予約、Court、GC2の既存予約、通常処理、保持stockを保全する。EXECのshort-freeze・batch・certificate・認証付き観測・OriginalがPANEL closeより先に置ける必要条件を既存の検査で照合する。ここで使うDAA進行上界はprotocolのmerge-set上界であり、将来の最低進行速度ではない。PANEL certificate後のG14からROLEの正Mass区間までに、GC2の101単位と観測余裕4を置ける整数blue位置が存在すること、および各GC2ネイティブ搬送の最小wire量が通常処理を差し引いた物理枠に入ることも必要とする。

この必要条件は将来の選択辺数、実際のDAA、実搬送の空き、資金や新規Claimの資料を確保するものではない。KEY06には未登録slotのOriginal・G14実取引群や未署名GC2の支出権限を含めない。通常のPLAN6とDEALでは元slot・署名済み各段階のenvelope・保持stock・費用・実UTXOのstorage Massを改めて照合し、Original・G14と各carrierは実選択親の予約・Court・残量・先行受理を確認する。存在しない将来ブロックを固定予約するPLAN4方式へ戻さない。

最初のNative適格候補だけを返す。範囲内に候補がない場合は理由を付けて待機し、選択状態・予約の変化後に再照会する。履歴の不整合や読出し失敗を空き不足へ置き換えない。初回KEY06受付で元状態から同じ探索を再実行し、後続席は保存済み提案の全472 Bを照合する。

### 既存隔離P2の有限決済に必要な後継容量契約

この節は元の独立Gate C・P2多重positionを維持する隔離契約の拡張に適用する。後述の最小検証GC2へ旧P2を読み替える規則ではない。新規容量値・発効点・実際の採択親は明示入力とし、既定では無効にする。容量契約のidentity・起動・履歴境界はRFC-0020に従う。

元Claimと必要な後続確認Workの有限集合について、既存Courtの保持量、全P2引受役務の再実行、TB1、dealerの既存予約、通常処理、metadataを同一の認証状態から合算する。後続Workのtarget・認証仕事量・確認深度を容量不足の回避目的で変えず、未認証仕事や未成熟報酬を追加供給に数えない。

#### 変更可能な軸と新規契約の署名

明示descriptorが変更できる軸は、新規Courtの資料取得・再実行・filing・adjudication・inclusionの期間と、それらを包含するhard/material/liability、再実行予約rate、network retained stock、既存周期の厳密な細分化である。notice、evidence bytes、source-body上限、位置上限、raw resource上限、通常取引保護量、IO・帯域、TB1/dealer料金・人数・署名条件は維持する。

旧4相・幅10の周期は、新契約では8・12・16相のいずれか、幅10へ細分化する。service-unit DAAは `period * width + 1`、inclusionは `period * width` 以上とする。段階ごとの元のservice-unit数、全再実行budget、余裕DAAを減らさず、変更後のmaterial/liabilityは元の値以上かつhard+65以上とする。公開raw limitやordinary reserveを増減させて成立扱いにしない。

新しい署名は容量descriptorのIDをKEY06のfamily・rules commitmentとGC2 orderへ結び付ける。KEY06のproposalは規則版2を使い、元の版1と混同しない。新規PLANはPLAN6に限定し、元のsource親のDAA、元cohortの世代・assignment、funding policyを照合する。発効後も前任cohortの元policyは継続する。新policyを使う初代後継はdescriptorのfirst assignmentと一致させ、以後は受理済み版2の前任proposalを根拠にする。

#### 旧新の同居と原子的受付

旧Courtのturn/period/width、保持期限、責任、実資料を変更しない。異なるperiodの交差はgcdで判定し、上限16のlcm gridで全新規slotを一括割当する。旧4相の1 turnは新8相では2枠を占める。新規capacityを使うbatchでは、Court割当後にもdealer用の対向2枠を残す。既存turnを動かすことやdealer保護を外すfallbackで新規受付を通さない。

既存pending PLANの旧policyは、既知の元ID・元shared supplyの完全一致を条件として保持し、その需要を全量加算する。元policyのstock ceilingを新しい物理総枠へ再適用して全体を旧上限へ戻すことも、任意の小さいpolicyを旧契約として受け入れることも行わない。新しいCourt clockとperiodは登録のopeningで選び、境界前に署名された登録が境界後にcloseしても元clockを使う。

新規openingの0〜64 DAAの全受理位置について、hardが署名済みend-exclusiveの前に収まり、material/liability全体がfunded-untilに収まることを検査する。旧登録は元のfunded horizonを維持する。capacity行と予約を選択状態の可逆差分で保存し、undo/redo・snapshot・restart/importで版と元予約を再構成する。

#### 見積りと完了の判定

通常registration quoteは実EXEC foldと同じP2需要計算を呼ぶ。有限seriesのquoteは同一親で確定需要を合算し、未確定の将来jobには独立性規則から導く最小需要だけを表示する。既知の下限だけで超過すれば新規署名を止める。下限が収まっても将来job全件の受理成立とは報告せず、各fresh jobの署名前に実population・元契約・実予約で再計算する。既存の署名済み仕事のresumeを、新規jobの見積り不足で破棄しない。

採択候補の算術、構文解析、型検査、Rust回帰、実native quote、同一Claimの経済成熟・MOE3・POSITION配分は別の判定とする。位相や上限の設定だけで実供給・自然当選・資金・全段階の期限内完了を保証しない。

## 最小検証GC2の600秒周期と容量

[RFC-0011の新規契約](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)の採掘開始周期は600秒とする。ROLE世代、EXEC/PANEL round、公開反証、経済成熟を独立に扱い、前の仕事のCourtや支払いを次の正規登録の前提にしない。未払い・未決責任は有界に管理する。時計停止や有効な仕事・枠の不足は診断して待機または元契約の終端へ進める。採掘開始周期とは別に、平均600秒に1件の自然当選を目標とする。元Ticketとtargetの比較は[RFC-0004](0004-fow1-execution-and-ticket.md#最小検証gc2との接続)に従う。

Claim別のP2多重positionと全候補の完全再実行を積み上げる事前予約poolは、この版の新規受付には使わない。固定した候補集合、実役務の割当・同時実行上限、Model artifactの共有、有限の資料保持・供給契約、Courtの局所反証・搬送・裁定・証拠保持の保護枠を維持する。正常時の再実行枠はG14とGate Cの各1枠を基準とし、交代が許される場合はその有界な追加負担も契約時に見積もる。TB1、通常取引、既存Courtおよび旧P2の成立済み予約を保護する。

各実候補で既存Mass、1ブロック1マーカー、転送・検証・保持の上限を検査する。Profileは必要な局所反証と最遅申立ての処理能力を、通常役務との競合も含めて検証する。新しいGas制度や全TRACEのClaim別Node予約を要求しない。容量不足時は元資料・Bond・責任を保全した上で新規受付を制限する。


### 事前署名Jobから実EXECへの結合

最小検証GC2の新規Job版2は、受付時点で候補snapshot、完全なStaticJob、料金・責任・保持の上限、Readyが許されるDAA範囲、元の最終期限を固定する。実Readyのblock hashやDAAを事前に推測して署名しない。実際に選択枝で受理したReadyを、後続のnative EXEC closeで一度だけ元Jobへ結合する。

新規Jobには元の有限PostFinal deferred policyを必須とし、許容open範囲の両端でOriginal受付期限が元Final期限内、fee確定cutoffが元quoteとaward期限内に収まることを署名前に検査する。新しい時計や期限値を補わない。新FinalではOriginal受付時のnoticeとaward dueを維持し、旧G14 anchorを合成して期限短縮を適用しない。金額0又は未受賞で終わる場合も元exclusive期限で未発行予約を一回解放し、報酬発行・新しいI17権利へ読み替えない。

GC2 registration版4はこの前後関係を明示する。事前のexpiry commitmentは ASCII domain `MISAKA/PALW/MinimalGC2/pre-EXEC-expiry/v4` と、Borshのprofile ID・登録期限・quote有効開始・quote期限・Court policy・local evidence policy・split policyをSHA3-512で束縛する。実Readyが成立した後、完全な内側契約からoriginal-contract IDを再計算する。旧版1〜3のexpiry commitmentと署名bytesは変更しない。

native closeのcarrierは `FFEXE002` とBorshのversion=2、selected parent、cycle ID、独立EXEC RoundRef、offer ID昇順の行を運ぶ。各行は元offer IDと完成したregistration contextであり、件数は元profileの上限、各contextは登録wrapperの有限上限、全体は元payload上限に制限する。同一blockには、これらのモデルについて元BFTが認証したprogram disclosureだけを同梱する。Nodeは選択状態に保持した完全なJob集合から全bytesを再導出し、行の省略・追加・重複・順序変更・未知の補助carrierを拒否する。

EXEC freezeは、同じ順序の全offer/contextをconsumer rootへ含め、元profile、実Ready、対象round、受理親、合意時計と照合する。freeze後の正規short-freeze・share・certificateを経て初めてOriginalの入力を導出できる。元EXEC seedをG14/Gate Cの独立乱数へ流用しない。旧EXEC carrierでは新しいJobの採用を認めず、旧RoundRefを新しい証明として扱わない。

元Jobのreward reservationは、実close・slotから導く新reservationへ原子的に一回だけ引き継ぐ。新しいbudget originは、close・slot・元offer ID・元Job受付DAA・元source anchor・元expiryを保持する。受付DAA、予算epoch、hold clock、元金額をEXEC受付時点で作り直さない。Originalでは新reservationと元quoteの全結合を検査し、元JobのCourt予約をClaimへ一回だけ移す。新旧双方の予約を積み増して同じ仕事を二重計上しない。

復元ではclose本文、全Job、Ready、freeze、cycle索引、各slotの有限source openingを照合する。Original入力の認証はこのsource openingと実EXEC certificateを使い、自己申告のseed、非ゼロID、ローカルJSONから合意権限を作らない。旧T12/P2は成立時のEXEC・署名・予約・元期限のまま再生する。

新規Jobの価格基準 `quote_anchor` は元Jobが署名したsource anchorであり、後から成立するReadyのselected parentへ付け替えない。通常Original・Awardの価格復元では、実EXEC closeと元offerの全quote・slot・reservationを照合し、quote anchorから現在の選択親までの認証済みaccepted linkとnative state ownerを使って元価格状態を開く。単なるGHOSTDAG到達性、現在の価格、Ready時点の価格から元Jobの価格権限を代用しない。旧registrationのReadyと価格anchorの一致条件は維持する。

### 署名前の初期保存量とCourt保護枠

新規Jobのunsigned preflightと実受付は、候補snapshot、offerと索引、専用fee account、二役の実払いslot、料金確定slot、元manifestが要求する確認証跡slot、Court book、周期pending行の実Borsh frame幅を同じconstructorから合算する。署名、責任Bond、reward reserveを拘束する前に、元leaseの未使用stockとminimal-reviewの個別上限を照合する。後払い・確認証跡の固定slotは元Job受付時に最大保持幅を課金し、後続Jobがその追加幅を消費しないようにする。

さらに、客観的faultと未成功終端の有限metadata行を元lease内に保護する。通常VSS・Job・fee行はこの未消費枠を借用できず、元Claimの実fault又はfailure遷移だけが対応する枠を一度消費する。元Originalの不成立・正規終端・義務解放で未消費分を解放する。復元は実receiptと使用bit・所有offer・元leaseを照合する。これは全TRACEのNode保管、既存Courtの反証枠削減、容量上限の自動拡張を意味しない。

### 最小検証GC2の自然当選と難易度調整

[設計原則](../PRINCIPLES.md#採掘開始周期と自然当選の600秒目標2026-12-09ユーザー決定)に従い、平均600秒に1件の自然当選を目標とする。終了済みの観測窓で、元targetを満たして選択枝で受理された一意の当選Originalを数える。再送・重複は除き、空振り・供給不足の時間は測定区間から除外しない。Finalの受理、公開反証、経済成熟は独立した観測項目とする。空の周期を補うための強制当選・Finalは行わない。

難易度は認証済み選択履歴と採択済み合意時計を用いて、終了済み観測窓ごとに決定論的に更新する。平均当選間隔が600秒より長ければ将来のtargetを大きくし、短ければ小さくする。有効な観測を得られない場合、試行の供給不足、搬送競合、役務者不足、時計停止は別に診断し、profileの有界な処理に従う。更新式、算術・丸め、無当選・観測不足時の処理は次節の採択規則に従う。観測窓、初期値、上下限、一回の変動上限は発効前に明示profileへ固定する。常時当選を生むtargetは使わない。

[RFC-0013 §10](0013-model-work-accounting.md#10-最小検証gc2のモデル別targetとjob報酬)を有効にしたprofileでは難易度調整の出力をグローバル基準targetとし、各モデルの値を認可済み基準CCUから導出する。更新後のtargetは将来の新規登録にのみ適用する。登録時のsnapshotを元試行に固定し、restart・reorg・IBDで規則版、観測窓、snapshotと元Ticketを選択履歴から復元する。複数当選の可能性を通常の予約・受理上限で扱い、受理時点で同じ元targetを再検証する。


#### 自然当選の更新式（2026-12-09 ユーザー採択）

終了済みの認証された観測窓の長さをLミリ秒、一意の当選Original数をNとする。N>0では次のグローバルtargetの候補を `floor(現在target * L / (600000 * N))` とし、N=0ではprofileに固定した一回の増加上限を候補とする。候補を共通のtarget上下限と一回の増減比で制限する。乗除は十分な幅の整数を用い、上側の比の境界はfloor、最大減少を超えない下側の境界はceilで計算する。

時計・選択履歴が不足する窓、認証観測の保持上限を超えた窓では元targetを保持し、欠損理由と実測区間を記録する。部分観測を無当選の完全窓とみなさない。明示的なglobal target 0は新規試行停止であり、無当選による更新で自動的に再開しない。空振り・供給不足の時間を除外しない。更新は将来の初回native登録にのみ適用し、受理済み試行のtarget・予算snapshotは再送・restart・reorgで保持する。初回受付前にsnapshotが失効したpacketを新targetへ自動的に再署名しない。

観測窓、初期target、上下限、増減比、保持上限と公開発効は、別途採択する必須profile入力である。この式の実装と公開値の採択、実際の平均当選間隔の達成を区別する。


<a id="shared-capacity-optimization"></a>

## 共有容量処理の共通化と帯域最適化

本節は2026-12-10のユーザー指示に基づき、既存の保護予約と条件付き役務を同じ資源計算部品へ接続する実装方針を定める。TB1・ROLE・GC2・Courtの機能、1ブロック1主要marker、各Mass、通常処理の保護、署名・料金・元期限を維持する。新しい中央scheduler、別BFT、追加Gas制度を導入しない。

### 共通計算部品と用途別キュー

受付・quote・登録・EXEC close・template・native fold・解放・復元は、同じ純粋な資源計算を呼ぶ。共通入力は、認証済み選択親とstate、元契約版、正規化した既予約、対象処理の上界、候補座標、元期限と先行依存である。現在のローカル空き容量・通信速度・cache hitを合意入力にしない。

| 分離する部品 | 責務 |
| --- | --- |
| 需要の導出 | 通常carrier、署名、参照、局所証拠、状態更新・保持の実上界を元契約から導く |
| 予約の照合 | 既存予約・通常処理保護分と、新規需要の競合を各軸で検査する |
| 用途別キュー | TB1/ROLE、GC2、Courtの準備・再送を有界に進め、元依存・期限を保持する |
| 候補組立 | 現在の実候補へ載せられる処理を既存決定順で選び、実取引群を照合する |
| 保存・復元 | 予約、実消費、解放、未決義務を同じ選択枝の可逆差分へ結ぶ |

用途別キューの分離は資源を増やさない。各キューの上限に入ることに加え、同時に使うCPU・I/O・配送・保持の共有上限も照合する。準備・署名検証・資料取得の並列化は可能だが、同じ台帳を更新する受付と元の状態遷移順を競合させない。

一つの候補を組み立てる間は、既存の選択順で採用した取引群の暫定消費と主要markerの占有を、後続の用途別照合へ引き継ぐ。各キューが同じ初期残量に対して独立に適格とした結果を、そのまま同一候補へ合成しない。候補親・契約版・既予約又は採用取引群が変わった場合は、対応する残量を元の順序で再計算する。

### 保護予約と条件付き役務を保存する

既存の占有予約、期限別保護枠、元契約の追完枠、実受理後に空き候補を探す条件付き役務を、入力・結果で明示する。PLAN6の署名だけで将来のmarkerやMassを占有しない現行条件を維持する。条件付き処理の将来成功を、保護予約と同じ保証供給に計上しない。

保護予約は元契約が固定する起点・割当・期限・資源を使う。条件付き役務は実際の先行受理、実選択親のblue/DAA、元の終了条件、既存保護分を差し引いた候補残量を照合する。両者の履行・待機・失効は元規則のままとする。

予定の「収容可能」、将来の進行仮定を伴う「保護予約」、現在の候補に限る「条件付き適格」、実際の「選択枝受理」を別の結果として表示する。予約表だけで、将来のcarrier出現、正直なproducer、通信、署名、資金、自然当選が揃ったと判定しない。

### 各軸と単位を保存した容量会計

資源ベクトルには、主要marker数、包含bytes、compute/transient/storage Mass、署名・opening・局所checkerの検証量、状態read/writeを含める。資料保持stock、物理I/O、オフチェーン配送量、役務者の完全再実行は別軸・別の実行主体として扱う。相互に換算して余剰を相殺しない。

4 MiB等のtransport上限には、適用単位が1候補、1予約区間、1契約又は単位時間のどれかを明示する。名前が帯域であることだけからbytes/秒へ換算しない。DAA差、blue差、選択親辺数、RateClockのmsは元profileの意味を維持し、根拠のない将来の最低進行速度を加えない。

実搬送分はnativeの正規取引サイズと各Massを使い、ML-DSA-87の鍵・署名、参照・入力・釣銭、必要opening、組立・索引・状態行も含める。登録時に実UTXOが未確定なら、storage Mass等の未確定部分を表示し、署名前と実包含時に再照合する。オフチェーンへ移していない検査を予約から消さない。

同じ資源の保護分を用途別・共通の両方で加算したり、共有分を二度控除したりしない。JobからOriginal/Claimへの予約付替えと終端時解放は一回の可逆更新で行う。cacheによる処理短縮は実測上の改善として記録し、元合意Massや役務費の減額へ自動反映しない。

### 期限内配置の検査

元契約が保護する処理jについて、最早適格位置r_j、最遅包含位置d_j、資源量v_j、先行処理、分割の可否を導く。元の保証区間で使用できる候補sの総上限C_sから、通常処理O_sと成立済み予約R_sを一度だけ差し引く。各軸kで次を満たすことを必要とする。

\[
C^{free}_{s,k}=C_{s,k}-O_{s,k}-R_{s,k}\ge0,
\qquad
\sum_{j\mapsto s}v_{j,k}\le C^{free}_{s,k}.
\]

検査対象の需要は、上式で既にR_sへ含めた義務と重複させない。処理の包含位置は元の[r_j,d_j]に収まり、前段の実受理又は元契約が保証する最悪完了位置、応答間隔、取引群の同時包含条件を満たす必要がある。

[r_j,d_j]は元の選択位置の外側境界であり、その間の全位置を利用可能とはしない。適格位置は、元契約の固定blue cut、DAA区間の端点条件、period/turn、選択親辺、前段の実受理又は元契約の保証完了位置、予約所有条件をすべて満たす位置に限る。候補探索はこの集合を元の順序で走査し、blue差・DAA差から中間の搬送位置を補わない。

期限境界で区切った各区間Iについて、当該区間内で実施しなければならない最大需要D_k(I)と、同じ単位の残供給S_k(I)の関係も照合する。

\[
D_k(I)\le S_k(I).
\]

この総量不等式は必要条件であり、割当成立の十分条件ではない。単一marker、分割できない取引群、複数資源、前後依存を満たす具体的な配置を、既存の決定論的規則で検証する。平均需要が平均供給以下という説明だけで最遅反証の成立を認めない。

本節は新しい割当順を導入しない。期限・登録順・元slot ID・段階番号・枠番号等の各元規則と、同一未確定batchだけを再配置できる範囲を維持する。成立済み予約を都合のよい別枠へ動かさず、許された追完だけを元期限内で検査する。

候補探索は元profileの有限範囲・件数上限で終える。探索打切り、配置不能、資料不足、履歴不整合を別々の理由で返す。根拠のない将来位置を追加して成功にせず、条件付き契約では次の適格な実候補を待つ。新規保護契約が要求する全枠を確保できなければ、署名・資金拘束前の照会と通常受付で同じ理由を返す。

### 最悪時の共有と定常運転

Courtの最大許可同時case・最遅notice・最大分割証拠を、TB1のROLE・後継認証・切替、GC2、通常処理と同じ期間へ重ねる。正当に重なり得るピークを、独立発生や低頻度という推測で割り引かない。先に確保したcontrol容量をCourtへ貸して次世代を停止させず、Court保護枠を通常要求で消費し尽くさない。

未使用予約を利用した先行取得は、元契約が許す場合のローカル最適化に限る。借りた処理に保護済み枠と同じ将来権を与えず、元予約の履行時に競合する追加義務を作らない。正規に解放された枠を再利用するときは、解放receiptと現在の選択状態を照合する。

600秒は採掘開始周期と平均自然当選の目標である。6時間で36件という平均値を、最大同時Claim数・未決件数・保持量の上限へ代用しない。元profileが許す複数当選、交代、供給開始待ち、未決Court、境界準備、旧契約を含めて上界を作る。閾値や必要検証を下げて処理量を合わせない。

`service_interval_ms * max_active_claims`等の固定turn契約は、実際の現在Claim数によって保証間隔を短縮しない。ローカルの先行処理結果と、署名済みの役務保証を区別する。配置結果が元期限へ収まらない場合は、その箇所を残存制約として報告し、モジュール分割だけを解決証拠にしない。

### 合意互換と実装・観測契約

共通化の対象は既存の需要導出・検査・キュー・保存処理である。元wireと署名対象、割当、予約量、受理・拒否結果が同一である最適化は既存契約でも利用できる。正規bytes、資源式、許容参照、割当順、予約又は受付結果が変わる場合は、対象の新規契約版と発効・旧履歴readerを別途固定する。新しい数値profileや公開発効を既定で補わない。

計測結果には、選択親・契約版・元義務・段階・資源軸・単位、保護/条件付きの区分、予約量と実消費、最遅期限、実包含、待機理由を含める。通信の実測速度やCPU時間は運転適合性の証跡であり、Nodeごとに異なる合意入力へしない。容量予約と実供給、PoW等の確率的空白を区別する。

実装の受入れでは、quoteとnative foldの同一結果、各資源軸だけを超過させた拒否、同一親からの4台の割当一致、条件付き役務と保護予約の非混同、最遅反証と世代交代の競合を検証する。restart/reorg/IBD後の予約・消費・解放と元期限も照合する。

最大仕事のCourt搬送は[RFC-0009](0009-court-and-claim-final.md)、資料配送と提供者ごとの実負荷は[RFC-0010](0010-materials-and-funded-delivery.md)、保存stockは[RFC-0018](0018-storage-pruning-and-ibd.md)、段階別の合否は[RFC-0020](0020-devnet-release-and-migration.md)へ結び付ける。

<a id="public-t12-calendar-v2"></a>

## 公開T12のP2・KEY06・PLAN6共有calendar V2（2026-12-10採択、未発効）

通常T12に新規採用する場合の規則は、原点DAA 0、幅180 DAA、4相、phase探索上限65,536、selected edge上限65,536、最大予約位置128とする。既存の契約・各入力が定める下位上限も適用する。通常T12のmergeset上限180、blockrate、native Mass、難易度、確認量、原契約の期限を維持する。既存の隔離版・署名済み予約は各自の元の幅・相・期限を使用する。公開の供給量・費用・容量profile・発効境界には別途採択した実値を要する。

1. 座標 d の相は `(d / 180) % 4`、通算区画 k の範囲は `[180k, 180(k+1))`。整数演算を検査し、元の包含期限と比較する際は両端を含む範囲へ正確に変換する。区画内にDAAが存在するだけで実markerを予約済みにしない。多親時のsemantic parentにはnative mergeset幅から導けない上界があり、全到達座標に対する固定予約の根拠が不足すれば拒否する。PLAN6の条件付きquotaは、選択枝上の先行receiptと実候補でのみ消費する。
2. 全旧予約を元の時計で解釈して新旧区間の実交差を確認する。同一予約を重複計上しない。1候補blockに最大1 marker。既存Court保護、TB1・dealer、ordinary保護、未決保持を控除し、marker、bytes、compute/transient/storage Mass、検証、I/O、搬送、在庫を対応する区間・単位ごとに照合する。180 DAAの幅は物理予算を18倍にしない。通常取引の実消費・二重予約・再送も完成候補で照合する。共通有限予算超過、時計または元契約不明時に新規役務を受け付けない。
3. calendar IDは専用domain `MISAKA/testnet-12/GC2/calendar/v2` と、正規Borsh順 `origin_daa:u64, width:u64, period:u8, max_phase_work:u32, max_selected_edges:u32, max_positions:u16` のSHA3-512。資金契約との結合IDはdomain `MISAKA/testnet-12/GC2/funding-calendar/v2`、calendar ID、元のfunding policy IDの順に連結してSHA3-512を取る。元policyの手数料や署名は維持し、新たなKEY06/PLAN6の認可は新契約の規則と選択された世代に束縛する。

V2設定の受理時に、元Courtの `notice/filing/inclusion` がそれぞれ4×180 DAA以上、`daa_per_service_unit` が4×180＋採択済み供給者搬送遅延以上であることを通常のmarker受付と同じ検査で照合する。局所資料取得・分割filing・裁定の各段階について、元契約の最大機会数 n を使った `n × 4 × 180 + 179` DAAが元の段階窓に収まることを検査する。短い原期限の再解釈で発効させない。

資源の実上限・最悪負荷・旧債務を含む期限内供給は候補ごとに実測し、正の収容例と拒否境界を示す。計算方法の採択によって当該profileの成立を認定しない。[RFC-0020の導入・復元条件](0020-devnet-release-and-migration.md#public-t12-calendar-v2-adoption)・[ADR-0014](../adr/0014-exec-capacity-and-consensus-clock.md#public-t12-calendar-v2)


<a id="palw-exec-tx-expansion"></a>

## PALW主導のEXEC_TX搬送拡張とHeartbeat/BASEの復旧限定（2026-12-12 採択・未発効）

新規profileの設計を採択。新ブロック種別・独立合意・別BFT finalityは追加しない。旧profile、既受理契約、署名済みslot、I17の現行発行条件は新profile発効後も元契約に従い維持する。

| 経路 | 方針 |
| --- | --- |
| PALW受賞 | 1適格Final・当選Ticketに対し最大1回。報酬・配分・成熟を増やさない |
| EXEC_TX | 既存ExecBlockの取引搬送permitのみ増枠。1適格Final当たり最大100枠を初期比較値とする |
| EXEC_SLICE | 元の用途・回数・費用・推論認可を維持。TX枠をSLICE、Ticket、新規推論権に変換しない |
| Heartbeat / BASE | 既存の区別と復旧資格を維持。通常のBPS向上に使用しない |

### 発行と一回性

隔離試験の第一案は最小検証GC2のG14と独立Gate Cの一致承認、正規Final、唯一Ticket、元責任、資料供給・反証保護予約が選択親で成立した時点で取消可能なEXEC_TX搬送予算を一度設定する方式。I17の経済成熟時にのみ発行する方式もある。Testnet12公開前には一つの発行時点を事前に固定し、両方式の比較を省く。T12の比較条件をT13へ転用しない。T13新規Genesisの発行条件は[本節の追補](#t13-exec-issuance)で固定する。暫定方式を採用しても6時間Court確認、確認Work/depth、経済成熟、SLICEその他の資格は前倒ししない。I17成熟時は既発行TX予算を参照し、同じ仕事からさらに100枠を出さない。元Final不成功・停止・取消・失効時は適用scopeの未使用枠を失効させ、元責任と未決Courtを保全する。

予算キーはnetwork/genesis、発効profile、正規WorkKey、元EXEC/ExecutionAnchor、用途EXEC_TXに結合し、元Final receiptも検査する。別Final包装、署名subset、carrier、再送で別予算を作らない。子permitは予算キーとindex（0以上N未満）で一意。既存TB1 SCHEDULEの事前固定集合・独立乱数・未来slot割当を利用する。集合・slot範囲を乱数公開前に固定し、子permitを区別する版付きcredit_set/allocation commitmentを定義する。旧codecに多重の意味を与えない。署名はpermit、ScheduleId、元権限、slot、親、payloadを束縛し、署名journalをreorgでも保存する。

同一実効履歴の発行1回、各index消費1回、総消費<=N。期限外使用、失効後の再予約、古いEXEC A/Bの交互利用、別anchorへの付替え、子permitからの再発行を拒否する。競合枝の候補自体は存在し得るが、選択枝での一回性を検査し、別枝の消費を合算しない。期限は認証済み合意時計に束縛し、raw block数・自己申告時刻・ローカル時計で復活させない。空slotを繰り越さない。候補枝・peer資源も別途有界化する。

### BPSと保護容量

global slot 1000ms・最大1本の共通carrier設計を維持。N=100、ネット全体の適格Finalが平均600秒に1件ならTX供給は約0.1667 BPS（受賞・control等は別）。100枠を1 BPS保証と表示しない。TX単独で1 BPSには600枠/600秒相当を要するが、公開前は[TX-01〜04](0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance)の100枠で実Final間隔・無当選・空きslot・予約・物理容量を確認する。T12の追加比較は任意。T13新規版の600枠は別に判定する。600秒の推論開始周期と自然当選/Final間隔は別計測。

Court、GC2、TB1、EXEC/ROLE close、元の保護予約、通常取引・復旧容量を先に確保する。TX枠は残余slot・compute/transient/storage Mass・署名検査・RAM/IO/帯域・暫定状態保存上限に収まる範囲で割り当てる。予約不能な子permitは未割当又は失効とし、既存義務を奪わず、次の採掘を前の市場決済に依存させない。

### Heartbeat/BASEを最小限の復旧用にする

正常時は正規PALW・有効EXEC_TX・既存controlを優先し、Heartbeat/BASEは必要な時計前進、TB1/Courtの継続、bootstrap/復旧のための条件付きcarrierに限定する。取引混雑だけで復旧資格を作らない。最小頻度・最大無活動間隔・最大連続数・復旧期間は元期限、通信と実測に基づきprofileで固定する。具体値未確定のまま発効しない。producerは正規候補を優先し、validatorは親状態と認証済み時計で復旧資格を判断する。受信者のmempoolに候補が見えるかを合意条件にしない。正規候補の回復後は通常運転へ戻す。

Heartbeat/BASEだけで受賞、TX/SLICE credit、独立合意weight、確認Work/depth、safe/settled、経済成熟を進めない。無仕事carrierでtarget更新を操作できないことを検証する。旧BASEの経済契約を遡及変更せず、新profileに恒常的な無推論発行・別採掘インセンティブを作らない。無仕事時の市場速度低下・受付保留を許し、Heartbeatで高BPSを代替しない。既存のCourt・control・bootstrapをTX発行待ちにしない。適格producer、通信、復旧資源が存在する条件内で最大進行間隔を検証し、全Node停止・partition・必要署名喪失下の無条件livenessは保証しない。

関連：[決済境界](0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement)・[暫定市場](0016-position-market-and-rewards.md#provisional-market-replay)・[受入試験](0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance)。

<a id="t13-exec-issuance"></a>
### T13新規Genesisの発行時点・供給枠・復旧時計（2026-12-28 採択・未発効）

本節をT13新規Genesis系の初回市場契約に適用する。§2の成熟前発行の例外は取消可能な取引搬送権に限定する。Devnet・Testnet・Mainnetは同じ検査を使用する。T12の100枠試験、既受理の仕事・既発行枠・既存SCHEDULE・署名済み計画は元契約で完結する。

| 項目 | 採択値 |
|---|---|
| 対象と発行時点 | 最小GC2の有償契約。元版が要求する全認証、正規Finalと唯一のTicket、元責任、資料供給と反証保護が選択台帳で成立した遷移で一度だけ発行。TxProfile.provisional=true |
| TX枠 | 適格な正規WorkKeyごとにpermits=600、indexは0〜599。allocation_policyは tx_policy_id(600,true)。発効前のOriginalに追給しない |
| 寿命 | credit_lifetime_daa=720。発行DAAをiとし、i+720を最終使用可能DAAとする。permit_lifetime_slots=63、publication_lead_slots=2。割当slot、原期限、取消・停止・失効のうち最初に制限される条件に従う |
| 予定表 | 全網共通1,000 ms単位、64枠反復、exec_slot_mask=0xfefefefefefefefe。最下位bitをslot 0とし8の倍数は制御枠。他はEXEC候補。元の署名、事前凍結、独立乱数と保護容量は必須 |
| 復旧 | idle_ms=120000、interval_ms=120000、burst_limit=4、cooldown_ms=180000、max_inactivity_ms=240000。全て同じRecoveryPolicyに固定 |

1. 上記の発行に自然当選を要求しない。評価専用Claim、証拠不備、別包装、再送、同一仕事の別Final、競合枝からの重複は発行理由にならない。後の経済成熟で新たなTX枠を出さない。支払・SLICE・安全性・確認仕事量・資本の条件は従来どおり。元Finalまたは権利の撤回時は元の有効枝に従って巻き戻し、再編前の署名履歴は保存する。
2. 600は割当可能な子permitの総上限。1つの予定表に600個を一括投入しない。既存の表ごとの上限・受理可能量・保護予約を適用し、未割当の在庫だけを元の寿命内で後の独立予定表に提示できる。割当済みの空slotを繰り越さない。全仕事を足しても物理上限は1秒1本。制御枠を除いたEXEC候補は最多56/64秒、最長連続7秒。600枠を使い切るには空き周期と適時の取込みが必要で、600秒に600本の生成・正規取込みを保証しない。売買の遅延、制御枠待ち、未取込数、重複、容量不足を別々に計測する。
3. HeartbeatとBASEの復旧回数を合算する。認証済み選択親のRateClockを基に、直近が通常なら120秒後、復旧が1〜3回連続なら120秒後、4回なら180秒後から元の復旧資格を検査する。180秒以上の隔たりで直前の連続区間を閉じる。4ヘッダーより深く読まない。元契約のより厳しい条件を維持し、履歴不明・加算不能は保留する。240秒は通信・署名者・容量が揃った条件下での進行監視上限。超過は記録と再検査を要し、永久失効や壁時計による無条件の生成許可を生まない。
4. 有効化にはGenesis・網・H・TX・板・SCHEDULE・資源上限を同じ承認済み設定に固定する。既存の公開設定に既定値を注入しない。未知の組合せ、時計不整合、役務・Courtの残枠不足、期限内に発行・公開・取込みできない計画は拒否する。[T13の適合条件](0020-devnet-release-and-migration.md#t13-tx-acceptance)と実測の充足が必要。公開するGenesis、Hの実値、配備は個別承認の対象とする。

<a id="t13-exec-realtime"></a>
## T13 隔離Devnetの毎秒EXEC搬送（2026-12-26 RFC改訂案・未発効）

以下は12月26日時点の試験案。12月28日に[発行条件](#t13-exec-issuance)を採択した。案中の制御枠同載、追加の取込み方式、1,200枠は引き続き対象外。

詳細は[T13市場搬送案](proposals/RFC-T13-Exec-Market-1s.ja.md)。適用候補は新規の隔離GC2・MinimalGC2・EXEC_TX・annexの発効条件が一致する契約。既存公開契約、旧Ticketの履歴、SLICE、報酬、署名domain、wire、DBと復旧資格を維持する。生成側の実験は明示的な選択時に限る。

1. **予定と供給**。適格な元仕事に対する一度限りの予算を、保護予約を差し引いた未来slotへ割り当て、利用前に公開・検証する。予定公開、割当、署名、正規取込み、決済を別々に追跡する。権利が切れた区間は供給不足とし、過去分の新規署名やHeartbeatの増発で穴埋めしない。
2. **リアルタイム生成**。単一SecurityParentを使うannexでは同一親でも1秒roundごとに選択状態の割当を再読する。genesis起点のroundとRateClock起点のslotは署名計画で対応付ける。生成前・署名前に当該round、親、権限、署名履歴を照合し、正規の権利があるときだけ搬送する。後続Heartbeatまで候補配信を遅らせない。元の期限内の検証済み署名の再送は新規生成と区別する。
3. **市場処理**。注文・取消の到着を候補に反映し、同一署名付き指値の再収録を有限期間抑える。別枝や別署名を根拠に注文を捨てない。[RFC-0016 §11.8](0016-position-market-and-rewards.md#t13-market-latency)の順序、予約、手数料、決済条件を維持する。暫定通知は撤回可能とし、正規受理、残高反映、外部履行を混同しない。
4. **上限と合否**。現行SCHEDULEの64枠周期には制御用slotが必要で、EXEC単独の連続生成は最大63秒。120秒全体での1 BPS、予約済みEXEC枠の使用率、取引を運べた秒数、正規取込みを別々に報告する。EXEC用slot不足を除外して毎秒売買を合格にしない。制御枠での市場同載、取込み上限変更、1,200枠への増枠は追加設計と検証を要する。いずれも現行の承認に含めない。

<a id="deadline-admission"></a>
## 原期限内の実行可能性と非同期搬送（P0・Mainnet初回必須・未発効）

**期限判定。** Job署名前、Claim受付、引継ぎ前に、元契約の各期限から逆算する。前提処理が複数ある場合はその終了位置の最大値を起点にし、同じ演算枠・通信枠を競合する処理は直列分を加算する。資料取得、モデル読込、完全再実行、全予備区間、署名、再試行、搬送、収録、反証・終端に必要な保護枠を含める。モデルと入力形状ごとの実測値は運転者の事前検査に用いる。ノードの合意判定には版固定の上界、元のBlue・DAA・合意時刻と共有予約のみを使用する。異なる時計を平均速度で相互代入しない。成立不能な新規要求だけを保留し、最初に不足する工程・資源・再開条件を返す。

**非同期搬送。** TB1のVSS交換、役務費用処理、PANEL資料配信、G14承認を依存関係ごとに進める。独立した宛先への接続と転送を有界に並行し、低速な宛先の待機中も他の役務を処理する。宛先ごとの進捗と再試行、案件全体の送信予算を永続化する。ネットワーク待ちの間は共有ロックを解放し、応答の反映前に選択親、取込世代、権限、期限を再確認する。配送成功と台帳受理を別に追跡する。[共通負荷規則](0001-principles-and-governance.md#bounded-parallelism)

<a id="job-admission"></a>
### Job開始前の共通審査（P0・Mainnet初回必須・未発効）

Job作成・署名の前と実際の登録受理時に以下を確認する。登録が複数取引にまたがる場合、必要な全件の受理を親から検証するまで推論を開始しない。正規のEXEC公開とTicket規則は維持する。

| 対象 | 照合する内容 |
|---|---|
| 同一性 | network、規則版、選択親、状態root、モデル世代と有効な採掘認可、Job・割当・slot、準備と登録窓 |
| 役務 | TB1の認証済み世代、必要なEXEC・PANELの鍵と共同Ready、公開・受理期限、G14正規席と予備用の処理余力 |
| 資金 | 署名見積の全額、原資・担保所有者の授権、利用可能な責任枠、既存拘束、開示・登録・役務・PANEL各支払の独立入力 |
| 資源 | 資料取得・保持、演算・再実行、Mass、検証量、搬送と再試行、Court・反証・Finalまでの期限別の共有枠 |

通常workerは同一の選択点と取込世代で独立した検査を有界並列に進め、結果を集約して署名直前に点と入力を再照合する。親交代または履歴の不一致時は古い結果を破棄し、既署名分を原本から照合する。事前診断の成功だけで送信・実行を許可しない。台帳では[一括予約](0012-bonds-budgets-and-slashing.md#atomic-job-reservation)を使う。将来のG14担当は先取り選出せず、処理枠を確保する。端末の空き・稼働状況や将来の応答は合意判定に使わない。

不足時は対象Jobだけを保留し、[再開条件](0019-clients-rpc-and-diagnostics.md#job-recheck)を返す。共有資源が十分なら前JobのFinal・成熟・精算を待たない。新しい専用スレッド、無制限の再試行、全Job共通の待機ロックを要求しない。

## 同時当選の予約と搬送（2026-12-13）

同時当選数を1に制限しない。各Claimの受付前に既存の共有予約へ照会し、Panelの完全再実行、原契約の追加担当、Court最大需要、保持、後継VSS・EXECを同一の期限表で検査する。引当と消費は原契約の正規順で一度ずつ行う。既存契約を押し出せない。容量外の試行は理由を記録し、当選分母に残す。

同時に届いたOriginalは、その登録とClaimに対応する参照・Miner同意・資料供給者同意を1組として審査する。FastCourtの責任を含む署名形式では、内側の役務同意、外側の責任者署名、対象Bond、元の会期・登録・Claimを照合する。候補抽出では署名対象の識別子を絞り込みに利用できる。抽出だけで署名検査に合格したとは扱わない。異なるClaimから部材を流用せず、署名済みの役務を単独で取り込まない。条件付き物理予約の対象・署名検証量は受付時の版に従う。

同時当選が局所の審査件数を超える場合、役務ごとの到着順位を同じ仕事の識別に使わない。登録やClaimを指す候補を揃え、履歴の準備と審査の間で対象を取り替えない。競合する未認証の同意を受け取ったとき、最初の到着を採用の根拠にせず、候補を一緒に審査できる範囲で他の仕事と別の処理機会を設ける。審査枠を超えた候補の採否は未確定とする。局所の巡回位置を合意入力、受付予約、期限の補正に使わない。

1候補block当たりのprimary marker上限を維持する。未準備の候補を待つ間にも、別の承認済みFinalを探索できる。未署名候補の局所優先順位に元期限を利用してよい。親・権限・資金・契約が変われば再検査する。署名済みgroupはjournalに従う。再掲載のため期限を延長しない。

EXEC_TX生成権は有効な発行profileの条件を満たす元仕事に1予算まで。既存の割当・期限・消費履歴を継承し、兄弟枝での観測、合流、復旧で再発行しない。受賞、生成枠の総数、消費済み枠、拘束報酬は別々に検査する。発行時点や枠数は本節で変更しない。

署名済みFinalの再搬送では、同じClaim、実行枠、予約、元期限と全構成取引の署名済みbytesを維持する。選択親が変わったときは未消費原資、元承認、受賞の有無を選択状態で読み直す。親とローカルな送信文脈のみを再構成できる。署名意図・署名記録・割当の欠落や矛盾から代替署名を生成しない。再試行待ちのgroupを調べるだけで送信回数を消費せず、別候補の処理機会を確保する。局所の探索件数や再試行順を合意の制約へ追加しない。

同じ署名済みFinalがローカルの未確定取引に残る場合、元の3取引の各位置で、予約した支払入力を使う取引の内容全体が保存済みの当該取引に一致するときだけ、その重複を除いて一組として搬送できる。TxIDの一致だけでは足りない。同じ入力の別支出、署名・Mass・内容の相違、支出者の参照先欠落があれば、その候補の再搬送を中止する。選択台帳での未消費確認、Bond拘束、署名権限と期限の再検査を維持する。これはローカルの候補構成規則であり、合意上の取引受付規則を変更しない。

### 同時Finalの資金予約と混雑時の候補構成

常駐Minerは新規Finalの要求・参照・仕事開示を一組として見積もる。初回の資金予約前に署名を含む形状、実際の釣銭によるstorage Mass、3取引のcompute・transient・storage各合計、元の支払権限の件数・手数料・原資・署名bytesを照合する。再開時には一致する予約を一度だけ数える。永続化の途中で停止した場合は元の記録と照合し、別支出で補わない。

通常テンプレートと一組の合計がMass上限を超えた場合、全件で競合を先に検査し、当該DAAで有効な共有設定の通常取引保護分を残せる場合に限り、元の順序で収まる独立した通常送金を選べる。対象は空payloadのnative送金に限る。依存する支出、他の役務、Court・TB1、EVM取引・system操作を排除して空きを作らない。見送った取引をpoolから削除しない。再構築後に親、marker、署名済み本文、Mass、期限とEVM内容を再確認する。この局所選択は合意の受付順・共有予約・合意weight・生成権を変更しない。

### 同時EXECの推論待ちとFinalの再掲載

通常Minerは選択台帳でEXECが割り当てられ、Original手数料が未使用かつ未解放の対象Jobに処理機会を与える。現行の三者署名で検証した所有者を使い、自分が実行するJobの間で巡回できる。各参加者の計算枠、資料の保存予約、lease、元の権限と期限を守り、実行前に選択枝を再照合する。ローカルの巡回順・終了順を当選や受理の優先権にしない。

Finalの親が変わらない場合も、元の支払入力が別の未確定支出と競合する間は独立候補に処理機会を与えられる。競合の解消後に再掲載するには、元の署名済み一組と現行の台帳で全条件を再確認する。競合待ちだけで再送回数を消費せず、同じ仕事への再署名や期限の変更を行わない。

<a id="tb1-selected-reservation"></a>
### TB1の選択辺契約での一括予約（Mainnet初回必須、公開未発効）

[RFC-0006の新規日程](0006-tb1-randomness-and-release.md#selected-edge-contract)で以下を要求する。

1. 同じ選択親・状態root・取込世代・設定で通常取引とシステムの保護分を除いた共有供給を求める。既存のCourt、旧契約、既発行の役務と保管義務を先に計上する。所有者と同一義務のIDで重複を除く。総枠と内訳を加算しない。DAAとBlueの変換率を仮定できない区間は同時に成立し得る全区間を保護する。上限が決まらない場合は新規受付を保留する。
2. 共有の絶対選択辺番号で半開区間を表し、marker数、bytes、compute・transient・storage Mass、検証量、IO、搬送量、保管量を照合する。証拠期限と未決義務を満たすまで保管を継続する。単独搬送を要する位置では他のmarkerを同居させない。UTXOと所有者の一意性、報酬上限、担保、署名権限を同じ状態で照合する。
3. ROLEの交代・復旧を先に予約する。その後EXEC、PANEL、Original、G14、Finalまでの全費用入力・全区間を一単位で検査する。不足、算術超過、競合、欠落時は当該有償要求を全て拒否する。ROLEと既存義務を保持し、未確定Jobに部分予約を残さない。並行要求は選択枝の規定順で直列化し、台帳の同一差分で一回だけ反映する。ローカル見積や予約簿の複製に支出権限はない。

   安定確認3辺の新規契約では、絶対選択辺上でEXEC・PANELの凍結可能範囲の末尾を E、P、PANELの先頭を Q とする。Original、G14承認、Finalの予約を半開区間 [o,u)、[g,v)、[f,w) とし、E+8 ≤ o、u+1 ≤ Q、P+8 ≤ g、v+1 ≤ f を全て要求する。最終収録可能辺 u−1、v−1 の次の子で受理を確認する。最初の候補だけで見積もらず、計算の桁あふれも拒否する。復元時は同じ契約版と受理起点で再検査する。

   予約の復元情報を含む新規形式では、読み込み時点で保存された絶対起点と契約上の各段階の長さ・下限・上限・資源要求から、ROLEの5区間と、有償分がある場合はEXEC・PANELの各5区間を再計算する。全区間の境界と9列の需要が保存値に一致し、残りの義務と支払入力が存在し、Original・G14・Finalの観測間隔を満たすことを検査する。未検証の起点ブロックを作って代用しない。読込検査は選択枝上の受理履歴・資金・署名権限の照合を代替しない。

   新規の選択辺契約では、各用途の相対辺番号と、複数世代の資源を重ねるための絶対辺番号を区別する。前者は各世代の最初の受理子で0に戻る。[直接起動の選択辺別配分](#tb1-capacity)では後者の起点をGenesisに置く。初回復旧を起点とする契約では従来どおり最初の選択受理子を0とする。以後、前世代の絶対起点に受理子間の選択親子の辺数を加える。両端がそれぞれの収録ブロックの直系の選択子なら、収録ブロック間を数えても同値である。前任を識別する収録点、既存の受理子、実際の選択親、ヘッダの同一性と順序を照合する。Blueの差、DAAの差、ローカルDBのインデックスで代用してはならない。前任までの履歴が不足する間は再取得を待ち、起点を初期化しない。

   世代開始時の新規予約の直前の台帳は、その世代の開始を収録したブロックの事後状態から読む。直接起動版の開始前の初期予約は[選択辺別の配分](#tb1-capacity)に従う。初回復旧直後に前世代の選択辺予約がないことは、既存のCourt、旧役務、原資拘束の不存在を意味しない。初回以外は前任割当の予約を必須とし、新しいROLEと有償分を取り除いた結果が、既存の容量、所有者、義務、支払入力を含めて前任の台帳と一致しなければならない。予約の置換だけで既存義務を解放してはならない。解放には元の契約で必要な終端、資料保管と支出の確認を別途要する。差分の逆適用時も、保存した更新前後の組を同じ向きで検査する。

   この下限と元のDAA期限を別々に検査する。通常の非繰延PostFinalでは、選択済み登録の open_daa + notice − notice_width_daa がFinal収録DAAの上限（等号可）。後でその収録を確認する子のDAAに上限を置き換えない。抽選・G14応答・資金予約等の排他的終端は別に守る。新規受付を見送っても既受理の役務、保管、反証対応と拘束は継続する。
4. 署名直前と候補生成の双方で親・状態・期限・入力と実取引全体を再照合する。同一IDの異なる証人を流用しない。既存の正規な有償グループを同じ本文で一度だけ計上する。既に署名した取引は原本から再照合し、別署名で補わない。
5. 混雑時に共有枠を使うOriginalとG14について、完全な認証済みグループが通常送金の枠超過だけで収まらない場合に限り、独立した空payloadのnative送金を元の選択順で保護枠まで残せる。競合入力、親子依存、他役務、EVM取引・system操作があれば組替えを中止する。再構成後も元の物理容量・署名・受理条件を検査する。失敗時は送金を元に戻す。poolから削除しない。
6. 並行する見積は受理子・元の状態root・絶対辺番号と、既存義務を読み取った版に固定する。台帳の規定順で反映する直前に選択先端・取込世代・読取版を再確認する。先行予約、再編、復元で変化していれば全量を再見積する。同じ内容へ戻った場合にも古い書込権を復活させない。差分の取消は逆順に限る。署名原本と開示歴は保持する。プロセス内の版識別子を合意値・署名値・再起動後の権限に使わない。

<a id="tb1-capacity"></a>
### 新規Genesisの選択辺ごとの容量配分（2026-12-31 設計採択・未発効）

[初代容量契約](0006-tb1-randomness-and-release.md#tb1-capacity)を明示した版に限り、JOINを常にSCHEDULE外、Leaseと全公開ピークを常にSCHEDULE内に収める固定分割を、以下の予約で置き換える。変更対象は共有可能な段階枠の内訳に限る。段階・ブロック・個別取引の各上限、専用搬送の制限、Court優先と[収録保護](#tb1-carrier-protection)を維持する。[判断理由](../adr/0014-exec-capacity-and-consensus-clock.md#tb1-capacity)を参照する。

**位置と順序。** Genesisを絶対位置0とし、正規の選択親から子へ一辺ごとに1進める。GC2ではSecurityParentを使う。最初の登録前はGenesisが拘束する初期配分と選択親の未消費予約を読む。開始の選択受理子の絶対位置を A とし、その世代の相対位置 r を A＋r に対応させる。交代時に絶対位置をリセットしない。起点のブロックID・親子・状態rootを照合する。時間枠、DAA差、Blue差から辺を推定しない。

**予約の決定。** 有効な署名・支払を含む各登録、開始、Lease、SCHEDULEの各公開段階に別の適格な絶対位置を割り当てる。前段を収録した位置と受理を観測できる子を区別する。選択親での成立を要する段階を同じ位置に詰めず、不可分の署名群を分割しない。既存予約・Court・通常処理の保護分を確保した上で、[一括予約](#tb1-selected-reservation)の優先順と通常の実効順で、原窓内の適格位置を昇順に検査する。同順位の未確定需要は規則版で固定した義務IDの正規バイト順で解決する。確定済みの割当を後着要求のために動かさない。先行順に各需要の位置を並べた組を辞書順で調べ、全依存処理と受理子まで成立する最初の組を版固定の探索上限内で確定し、上限到達時は新規分を保留する。

**各軸の検査。** 選択位置 e と資源軸 k ごとに、以下を桁あふれのない整数で評価する。総枠と内訳、仮予約とそれを置換した同一の実使用量を二重に足さない。

```text
保護分(e,k) ＋ 既存の未解放予約(e,k) ＋ 新規の同時需要(e,k) ≦ 元の上限(e,k)
```

- Compute・Transient・Storage Mass、署名・検証回数、I/O、搬送バイト、marker数と支払予算を独立に検査する。位置で消費する軸と、累積上限・同時保有上限を持つ軸を区別する。後者は位置を進めても回復しない。実入力・出力、署名、手数料、外枠、所有者ごとの制限も含める。
- 同時需要を分離できるのは、選択台帳上の排他予約と全ての原時計・先行条件から、許容される進行の全てで重ならないと判定できる部分だけである。Blue・DAA・合意時刻の関係が不定なら同時に成立し得る需要を合算する。単純な最大値、平均BPS、空搬送を供給根拠にしない。予備担当の引継ぎと再送も原窓内の実行可能な割当を必要とする。
- 保持量は生成・先行準備から最終解放まで重ねる。市場用原本は[専用保管](0018-storage-pruning-and-ibd.md#tb1-capacity)の有効な受理記録がある場合だけそちらへ帰属させる。役務内の参照・索引・未移管原本と全体共有上限の検査を残す。原本を別領域に置いてもStorage Massや検証量は減免しない。

**台帳への反映。** 署名前、通常受付、テンプレート生成、ブロック検証、Job受付と復元で同じ判定関数を使う。親、root、取込世代、読取版、規則、義務と支払入力を再照合し、変更時は全量を再計算する。取込世代・読取版はローカルな競合検出に限る。位置、担当、費用、保管予約を同じ台帳差分で確定する。失敗時は当該仮予約だけを取り消し、最初の不足位置・軸・必要量・残量・再開条件を返す。再編は逆順で戻し、原本・署名履歴を保全して新枝で再判定する。起点や既存義務が不明な間は新規予約を認めない。

<a id="tb1-carrier-protection"></a>
### TB1の収録位置を署名前に確保する条件（2026-12-26、P0・新規契約、公開未発効）

上記一括予約について、初回復旧・鍵登録と後継ROLE、VSS各段階、共同Ready、EXECとPANELの締切・公開、Original、G14、Finalの収録位置と受理を観測できる子を区別する。締切に必要な親状態がそのブロック内で初めて成立する配置を拒否する。

- 同一絶対辺上の既存義務、通常取引保護分、単独搬送、他用途の同時需要をまとめる。一つの空きを複数用途に割り当てない。用途別に単独で通ることや、区間の総量だけでは合格にしない。競合時に移せるのは事前合意した可動範囲内のみ。固定した凍結位置を変更しない。
- 署名前の検査結果に選択親・root・取込世代・設定・予約版を結合する。合意受付の直前に最新の同じ条件で再計算し、台帳に全量を一度に反映する。テンプレート作成は有効な予約を先に差し引いた残量だけを新規需要に使う。古い見積、部分確保、既存義務の追い出し、同一支払元の併用は不可。予約は伝播や実収録を保証しない。
- 受理・失効・再編に応じて消費・解放・復元を一度だけ行う。既存の資料保管や係争義務まで解放しない。予約不足時の停止理由には用途、絶対辺、資源、必要量と残量を残す。読取専用の履歴試算では実予約・実収録と区別する。

**3網共通の予約と収録（P0・Mainnet初回必須）** [隔離検証](0020-devnet-release-and-migration.md#palw-network-parity)でも公開版の署名前審査、予約台帳、通常の候補選択・テンプレート生成、ブロック検証、選択枝への反映を通す。試験側から収録順を指定して保護枠を迂回したり、予約成功を受理として注入したりしない。実需要が同じ排他位置を争う例、原期限内に収録できない例、再編で受理子が変わる例で、優先順位、残量、拒否理由と支払入力の拘束・消費・解放を照合する。

<a id="g1-event-capacity"></a>
### 初回役務の先行予約と待機時間（2026-12-29 採択、公開前P0）

[RFC-0006の初回独立回](0006-tb1-randomness-and-release.md#g1-event-release)を適用する。
既存の初回役務・ROLE・Court・他用途の予約を残し、追加の署名済み収録枠と実担保を確認する。
両用途の初回準備記録・索引・サービス拘束の保管量を含めて見積もる。市場併用時は既存の合算検査で
一度だけ計上する。必要量を1バイト下回る新規契約は受理しない。未使用枠を二重に予約しない。
未試行の直接搬送は依存する交差照合より先に試す。実行中の相手を飛ばして他の席を進め、
試行の永続記録・再送上限と対象ごとの公平性を保つ。役務同意の交換中に独立な選択状態の読取を進め、
署名と支出を行う直前に親と取込世代を照合する。共通の支払予約と署名記録には同時に書き込まない。

試験は毎会期全46項目を用意し、初代の開始根拠（直接起動または初回復旧）、4鍵、独立回受理、両Ready、Job、EXEC、Original、PANEL、
G14、Finalを同じ選択履歴で追跡する。未受付・失効・中断を母数に残す。単調時計の先端初出と
証跡を識別した最初の標本を区別し、最長標本間隔を併記する。後追い取得や撤回済みの先端から時間を推定しない。
DAA据置・Blue飛越、役務交代後の継続、秘密の先出し拒否、旧日程を待たずに成立する例、
同じClaimの4台Finalを確認する。公開用合意時計と加速隔離時計、初回と準備済みを別集計する。

<a id="genesis-service"></a>
### 初代の起動時間と交代周期を別々に検証する（2026-12-30 設計採択・未発効）

[初代の直接起動](0006-tb1-randomness-and-release.md#genesis-service)と[判断理由](../adr/0014-exec-capacity-and-consensus-clock.md#genesis-service)を参照する。以下は通常速度での性能目標と比較候補。合意の受付条件、署名期限、既存契約の任期、公開値には転用しない。初期化開始からGenesisの初観測までの時間も別に保存する。

| 観測区間 | 開発上の目安 |
|---|---|
| 新規Genesisの初観測 → 4席の開始受理と最初の独立回の両Joint Readyを確認 | 10〜20分 |
| 同じGenesisの初観測 → 初回有償ClaimのFinalの選択受理 | 30〜60分 |
| 準備済みのJobの選択受理 → 同じClaimのFinal | 5〜15分。初回も同じ起点で別集計 |
| 通常委員会の開始受理 → 次の通常委員会の開始受理 | 平均60〜90分を比較候補とする。初代から第7世代の6区間で6〜9時間が目安 |

**事前検査。** 旧日程と新版を規則IDで分ける。旧版は署名済みの全窓を再現する。新版は初期4登録、開始、独立回の授権、VSS、共同Ready、Job凍結、EXEC、Claim、PANEL、G14、Finalと次のJobの最早機会を順に求める。初代にも選択通番＋4と署名済み下限の大きい方、2周期先からの準備、S−30秒の受付締切、SとS＋240秒の公開下限を適用する。Readyが早く成立してもその時点で即時公開できるとは限らない。採掘開始周期600秒、自然当選の平均目標600秒、Heartbeat基準120秒は維持する。

**任期長の選定。** 6交代を一括で見積もる。各世代で通常と復旧の両ROLE、予備の繰上げ、前任3/4の認証、次世代の開始、旧Jobの残存義務と新規Jobの独立回が重なる最大負荷を検査する。通常の選択辺で得られる搬送枠と保管・検証・資金の各上限、委員の独立性、障害許容数、安定条件を満たす範囲を示す。後継の未認証期間に許されない準備を前倒ししない。任期開始後に必要な先読み下限を差し引き、実際に受理できるJob数を示す。成立しない候補は棄却し、任期の値と切替境界は検証後に別途採択する。

**残る待ち時間。** DAA、Blue、選択辺、合意時計、確認Work、実時間を別列にする。固定DAAを必要とする発効・成熟と、旧日程に由来する不要な待ちを区別する。[初回配賦](0012-bonds-budgets-and-slashing.md#initial-allocation)の受理・発効、各モデルの残枠、実支払入力、[報酬成熟と決済](0015-dag-blocks-and-settlement.md#low-activity-settlement)を個別に記録する。未成熟の報酬を次の原資に数えない。換算シナリオ、実測、未確定を分け、将来の当選や交代を保証しない。

<a id="tb1-control-carriage"></a>
### TB1専用搬送の生成間隔、選択履歴と時計（2026-12-30 正式採択・未発効）

[搬送対象と担当者](0006-tb1-randomness-and-release.md#tb1-control-carriage)・[受入試験](0020-devnet-release-and-migration.md#tb1-control-carriage)・[判断理由](../adr/0014-exec-capacity-and-consensus-clock.md#tb1-control-carriage)を参照する。通常搬送の供給を先に評価し、独立に予約できない必要位置を専用搬送で補う。既存のEXECの予約管理、署名記録、候補検証、履歴保存を共用する。市場の毎秒枠、annex、受信確認を選択辺に読み替えない。

**生成機会。** 通常時計で1秒と2秒を比較する。間隔は有効な制御原本があるときの生成機会の目標である。公開値は未確定。候補ごとに合意時計の起点 T、間隔 Δ、枠の上限、順序付き担当表を規則IDに拘束する。枠 k は半開区間 [T＋kΔ, T＋(k＋1)Δ) とし、オーバーフロー、範囲外、過去の欠落枠の一括追認を拒否する。選択親と当該版の時刻検査から全ノードが同一の枠を再現できることを要する。親が停止したときに次枠を判定できる根拠も版に固定する。ローカル時計、受信順、自己申告時刻だけで権限を移さない。

**進行の前提。** 規則版ごとに独立した運転者の数、同時に停止し得る担当数、必要な署名定足数、時刻差、伝播・検証時間の上界を明示する。上界内で、最も不利な担当の停止後にも資格のある生成者、支払原資と正規の選択機会が原期限内に残ることを事前に検査する。全員停止、分断、署名不足や時計の根拠喪失に対する進行保証は置かない。停止した専用搬送を理由に通常のHeartbeatを抑止しない。

**生成者の停止。** 同じ権限区間内は主担当に続く予備を含む確定順を枠ごとに巡回し、区間先頭を0とする枠番号を担当数で割った余りで担当を一意に求める。失効者の枠は空け、次枠の担当が選択親から未消費の処理を再判定する。欠員を理由に同じ枠へ二人目を割り当てない。権限切替は正規の選択受理後の未使用枠から適用し、同じ物理枠を世代別に重複計上しない。

**署名と選択。** 網、Genesis、規則、権限・任期、独立回と用途、絶対枠、選択親、親状態root、原本、費用・予約、原期限を署名対象に結合する。署名前に網・Genesis・専用枠・署名者ごとの排他記録を永続化し、親の差替えを含む相反署名を拒否する。初期処理は独立回の未成立を明示する。期限内の同一署名済み原本の再送だけを許し、選択枝での枠と原本の消費は各一回とする。

候補は通常のブロック検証とフォーク選択を経る。GC2では正規のSecurityParentを使い、認証した親子と受理状態を検証した位置だけを数える。専用署名で親を指定・強制したり、独立した枝の重みを付けたりしない。専用搬送の有無・回数だけで競合する仕事履歴の優先順位を変えない。選択されなかった候補、同じ親上の並列候補、単なる再送で連続した選択辺を作らない。既存の位置を持たないヘッダーの意味を変更しない。

| 観測量 | 専用搬送による扱い |
|---|---|
| 選択辺・Blue・DAA | 選択受理した親子、合意が算出したBlueとDAAを個別に照合する。枠数による加算・換算を禁止する。既存の深度、祖先性、発効・期限判定を維持する |
| 合意時計・難易度 | 元の時刻検査とRateClockを維持する。搬送件数で時刻、難易度、自然当選率、発行速度を変えない。採掘周期600秒、自然当選の平均目標600秒、Heartbeat基準120秒と既存の休止条件を保つ |
| 確認Work・会計 | 無仕事の専用搬送の追加寄与はゼロ。確認Work・経済的確認深度、当選、Ticket、報酬、TX・SLICE権、成熟・決済を生じさせない。正規の費用だけを原契約から一度支払う |

**供給判定。** [共有予約](#tb1-carrier-protection)で既存のCourtと原期限を優先し、署名回数、各Mass、検証量、I/O、保管、通信、在庫、手数料を一括確保する。Sを独立回の開始とし、[S−30秒, S) の受付凍結とEXEC凍結、[S, S＋30秒] のEXECのShareと証明書、[S＋240秒, S＋270秒] のPANELのShareと証明書にはそれぞれ最低2位置を要する。実際には親での成立、凍結の安定、受理子、伝播、再送、停止時の交代、通常搬送と競合負荷を加え、原契約どおり各位置で必要なBlue、DAA、Workも検査する。空の位置を深度確保用に埋めない。Heartbeatが各窓で0件でも、自然当選を予約せずに必要な有効原本と位置が揃うかを示す。根拠不足時は新規受付を保留し、最初の不足、必要量・残量、原期限と再開条件を返す。

<a id="resident-latency"></a>
### 常時稼働する役務の受付・性能検査（Mainnet初回P0、未発効）

[独立ラウンドの実行手順](0006-tb1-randomness-and-release.md#resident-service)と[採択理由](../adr/0014-exec-capacity-and-consensus-clock.md#resident-latency)に従う。実装要件と測定を必須とし、下表の秒数は検証前の開発目標とする。合意の期限、発効値、実測実績には使用しない。

1. 正規選択親の同一状態で、両用途の共同Ready、有限委任、原資・担保・報酬枠・手数料、搬送位置、検証・保管・Court容量、既存債務、全原期限を照合する。[収録保護](#tb1-carrier-protection)を適用し、二つのworkerによる最後の一枠の競合も合意順で解決する。全予約と受付を一つの台帳差分に記録し、一部だけ成功させない。未成熟報酬を再使用しない。
2. 候補ごとの先読み数、モデル常駐量、同時再実行数と通信量は既存上限に収める。入力の不変部分の共有、差分更新、独立キューと上限付き並列処理を使う。空回の追い掛け、全候補による全Jobの事前推論、全モデル常駐を要求しない。既存の検証・資料提供・ROLE交代の予約を優先し、新規負荷を制限する。
3. 次Jobは資源が独立し、受付規則と採掘周期が許す最初の機会に開始できる。先行JobのFinal・成熟・決済や委員交代の完了を一律の開始条件にしない。600秒の採掘開始周期・平均自然当選目標、Heartbeat、DAA、乱数公開の待ち時間をそれぞれ区別する。

| 測定区間 | 同一観測ノードでの開始 → 終了 | 通常時の初期目標 |
|---|---|---|
| EXEC待ち | Jobと全予約の選択受理 → 対応するEXEC公開証明書の選択受理 | 30〜60秒 |
| PANEL待ち | 対象Original・Claimの選択受理 → 対応するPANEL公開証明書の選択受理 | 30〜60秒 |
| 初回Final | Jobと全予約の選択受理 → 同じClaimのG14完全再実行・承認を経たFinalの選択受理 | 5〜15分 |

短い側は改善目安であり、到達まで待たない。長い側を超えても合意上の失効にはしない。窓境界、凍結の安定性、伝播・再試行を含める。初期の未準備を隠さないよう、モデル採掘認可・初回稼働要求から受付可能になるまでと、受付要求から実受理までの待ち時間も別掲する。各ノードの単調時計は計測専用とし、同一のJob・Claim・通番・受理ブロックに対応付ける。再編で消えた受理は撤回を記録し、同一の最終選択履歴で再集計する。4台すべての一致確認時刻、報酬成熟・決済、自然当選は別記する。

**検証**　同じノード資源上限で旧版と新規則を比較する。初回起動と準備済み運転、通常時と低活動時を分けて件数、中央値、p95、最大、未受付・未完了・期限切れ件数と理由、CPU・メモリ・通信・保存量を報告する。受理成功例だけから可用性を推定しない。公開用の時計と競合負荷で、必要な選択辺数・収録数・凍結条件から到達可能性を先に確認する。時計が遅い場合は必要な合意進行量と実時間を併記する。

BFT全席停止、役務1席断、閾値不足、後継遅延、同時Job、未決Court、再起動・再編、Blue飛び越し、期境界を含める。正規条件を満たす独立Jobが進み、足りない対象だけが止まること、予約と署名の重複がないことを確認する。通番指定の部分再現と、公開Testnetでの同一Claimの4台Final照合は別に記録する。

<a id="protected-key-intake"></a>
### ROLE選出直後の処理機会（T13実装候補・未発効）

[新日程](0006-tb1-randomness-and-release.md#protected-key-intake)では、結果0、観測1、独立した鍵4件を2〜5、最後の鍵の観測6、現任の承認7、観測8、切替9、観測10、最初のVSS搬送11を最短の日程として審査する。後続の独立鍵は前の鍵の観測子に共存できる。DAA下限に到達するための最少辺数と9の大きい方に2を加え、結果のBlueから最初のVSSまでの余地を調べる。実際の収録や観測はスコア差から推定しない。

候補の選択親から最大4回、ヘッダーと直接親を確認しつつ正規の選択親をたどる。結果から親までが1〜4辺で[受付保護](#tb1-carrier-protection)の対象となる鍵が未登録なら、新規の FFJOB001・FFJOB002 は署名前に待機し、テンプレートの初回選定と補充から外し、その位置での署名済み受付を拒否する。履歴不足は受理違反と区別する。再編・再起動後は同じ選択状態から再計算する。既存の役務や証拠により処理機会が減る場合がある。支払入力や他用途を含む将来の容量の一括確保と、実際に4件収録できたかは別々に記録する。

<a id="shared-job-stock"></a>
### 新規FastJobと既存役務の共有保管量（T13実装候補・未発効）

[Job受付](#job-admission)と[TB1の選択状態からの予約](#tb1-selected-reservation)に共通する保管量を、[原子的予約](0012-bonds-budgets-and-slashing.md#atomic-job-reservation)の一部として扱う。対象は候補DAAで[鍵受付保護](#protected-key-intake)と `shared_job_capacity` が有効な新規FFJOB001・FFJOB002。既存の世代設定で項目を省略した場合は無効。既存の契約、期限、受付済みJobへの役務は継続する。

- W は選択状態にある勝者資料の登録分と割当分。保留中のFastCourt、Original移管後の保管分、期限後も必要な旧債務、恒久保持分を含む。最小Courtは内数である。
- D は既存GC2の保持量と、候補DAA以降に到達可能なTB1の保管量上界の和。BlueとDAAの進行差、未解決事件を考慮する。S は既存契約による制限を反映した共有上限。
- P は1件の `work_material_cap`、L はCourtの `network_stock_bytes`。正の件数 n に対し、既存の件数・処理量条件に加えて `W + nP ≤ L` と `D + W + nP ≤ S` の両方を要求する。上限一致は許可する。必要な予約の欠損、破損、算術異常を空き容量として扱わない。

並列受付の見積りは選択親に対する参考値とする。署名前と署名済み受付は実候補の時計で判定し、合意処理は直前までの予約を含めて1件ずつ再検査する。容量不足で新規Jobを保留しても、既存の証拠提出・役務・解放を妨げない。[設計判断](../adr/0014-exec-capacity-and-consensus-clock.md#shared-job-stock)と[対象実装](../maintenance/t13-rfc-implementation.md#roleintent16)を参照。

## T13の条件付きUTXOとの接続（2026-12-29 設計採択・未発効）

[共通精算規則](0012-bonds-budgets-and-slashing.md#t13-conditional-utxo)を適用する。受付前に原資別の最大入力・出力数、継続ロック、全額終了、署名と内部再検査、各Mass、DBと再編差分、両IBDの費用を見積もる。表示件数で打ち切らず、同一枠の競合と既存債務を含める。最大構成で期限内に消費できない契約を拒否する。

<a id="tb1-succession"></a>
### TB1の欠員判定と復旧取引の搬送（設計採択・未発効）

[条件付き計画](0006-tb1-randomness-and-release.md#conditional-handover)では、選択履歴上の起点と固定した規則から、登録・補充、前任認証、通常開始、再提示、同じ後継の復旧、独立復旧の各窓を導く。登録の判定位置は当該契約の選択受理位置とする。境界と同値の遅着は前の窓に含めない。DAA・Blue・選択辺数の条件を個別に検査し、親交代や候補不足で窓を平行移動しない。前任の条件付き認証は4席の最終登録前に搬送できる。

前任の存続中に、両ROLEの独立したVSSと公開、予備を含む最大登録数、引継ぎ、復旧時の新規同意・通常ROLEと復帰までの必要量を見積もる。ML-DSA-87の実サイズ、Mass各軸、署名検証数、保管と送達を既存上限内に予約し、旧義務・Court・通常取引の保護を維持する。容量不足なら影響する新規処理を保留する。

PALW停止中も、元の生成資格・間隔・予算を満たす既存のcontrol、Heartbeat・BASEで復旧資料を運べることを検証する。空の搬送や時間経過を確認Work、履歴の安定、受賞、成熟の代わりにしない。必要な選択履歴の安全条件を失ったまま復旧しない。

<a id="finite-paid-carriage"></a>
### 新規Genesisで有限の有償搬送権を使う条件（2027-01-01 設計採択・未発効）

[初代の権限](0006-tb1-randomness-and-release.md#finite-paid-carriage)と[受入試験](0020-devnet-release-and-migration.md#finite-paid-carriage)を同時に適用する。[判断理由](../adr/0014-exec-capacity-and-consensus-clock.md#finite-paid-carriage)を参照。GC2の初回認証の循環を避けるため、新規Genesisで別の規則IDに拘束した場合に限り、通常の有償処理を対象とする有限な生成権を認める。公開値・配布・発効は別承認。

1. 旧版のTB1制御原本だけを運べる権限と区別する。実装上の版名はW13。市場なしの版4とT13-MARKET-1・保管契約付きの版5を別のdomainに固定する。既存網への後付け、W10〜12の再解釈、既存の署名や予定の流用を禁止する。3網の規則は共通。隔離用のGenesis入力だけに MSKPDW13 を使用する。
2. 既存の有償搬送と制御搬送で同一の有限な絶対枠、1秒または2秒の候補間隔、順序付き担当、時計3票と生成者の署名、選択親ごとの履歴と予約管理を共有する。異なる用途・世代で同じ枠を消費しない。元の期限と予算、授権区間、Genesisの最終枠のいずれかに達したら新規使用を拒否する。追加のWork、当選、Ticket、補助金、市場権、報酬、確認深度や独自の枝重みを生じさせない。SecurityParent、通常の選択、RateClock、Blue、DAAの各規則を維持する。
3. 4登録の最後の収録位置をLとする。Start親にLから実選択辺3以上、Blue差3以上、DAA差1以上を独立に要求する。最短でもStartはL+4、受理子はL+5、初回LeaseはL+6、その受理子はL+7。これは下限であり、空き・生成権・当選を意味しない。支払・資産拘束や原本受領の実処理がなければ位置を作れない。深度だけを稼ぐ処理を認めない。
4. Job、Original・Claim、G14承認、Finalは元の契約で検証・課金する。Originalの元の発行親と別の支払受理位置の親時計がともに同じS+210,000〜240,000 msの範囲内でなければならない。搬送署名で受付済みにしない。Job受付前に親状態から必要な各位置と受理子、両方の期限、最悪の一担当停止と再送、実原本、署名、支払、全資源を依存順に一括予約する。未確定の当選や受理待ちの出力を原資・位置に算入しない。
5. [選択辺別配分](#tb1-capacity)の全軸とCourt優先を維持する。旧義務と新規分を合算し、先行予約、取込世代、親やrootが変わったら再読する。支払後も原本と署名履歴を保持する。再編・停止・同期で既払いの再消費、署名し直し、原期限の更新を認めない。支払者の同意や個別・累計の費目上限を拡張しない。
