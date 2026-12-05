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

## 9. 受入条件

事前集合の差替え、seed再利用、二重permit、close後生成、未来authorityへの循環、公開Court条件未達の発行、複数modelでのglobal枠超過、Court飢餓、ゼロ供給epoch、restart/reorgを試験する。BPS、充足率、credit在庫、frontier遅延を別に計測する。

## 9. 時計・heartbeat・massの境界

blockの受付回数、選択DAA、slot cursor、経済的仕事量を別の値として扱う。carrier受理ごとにDAAが必ず増えるという前提を置かない。各遷移はparent状態の正規clock/slotと対象profileの更新則から次状態を導く。

heartbeatは復旧・時計進行用の条件付きcarrierであり、PALW実推論、認証済み仕事、EXEC消費又は受賞を表さない。非前進riderを繰り返しても必要な時計前進を永久に延期できないよう、対象slotと受付容量に帰属させる。通常attempt、heartbeat、EXECの難易度・有効時刻・成熟・配分枠を取り違えない。

block massはbyte、script、署名検査、native state read/write、Court資料の上限を対象profileで固定する。decode、巨大allocation、暗号検査の前に長さ・個数・境界を検査する。ML-DSAのsignature幅に対応するscript上限は当該native profileへ束縛し、旧署名方式の上限で新profileを切り捨てない。

明示的なBASE復旧やbootstrap条件は元profileの無活動判定・期間・上限に従う。モデル採用BFTやdevnet時計から、通常仕事なしの恒常的発行経路を作らない。devnet用の短期値はgenesis生成前に固定し、既存履歴の途中で適用しない。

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

公開前に、保護期間が重なる複数Claimの最遅提出と依存付き応答を同時に走らせ、全てが元期限内に裁定可能であることを確認する。各軸を一つずつ超過させて新規受付が拒否されること、restart・reorg・IBDで割当と元期限が一致することも確認する。
