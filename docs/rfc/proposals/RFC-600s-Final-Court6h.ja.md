# RFC変更提案：Ticket・Finalの最大間隔600秒とCourt資料の6時間上限

- 状態：レビュー用提案。未採択・未実装・新profileでの負荷試験未実施。
- 作成日：2026年12月9日（JST）。
- 調査対象：Mac Studio上の固定候補 **bc45dc21e16bc110792a96fb3c28e9d124d7dcfa**。
- 調査方法：Remote Desktop CommanderでRust、既存RFC、PLANS.md、隔離4台の記録を読み取り。主要根拠スナップショットは18:53〜19:15 JST。運転記録の比較基準は18:54 JSTの読取時点。
- 要求：正しい仕事のTicket当選からnative Finalまでを10分以内に収め、次の成功Ticket・Finalも最大10分以内に出す。仕事ごとの重いCourt資料は6時間以内に回収する。
- 提案名：**FastFinal600Court6hV1**。本書の新しい型・状態・RPC名は実装案であり、現コードに存在するという意味ではない。
- 適用：新しい版のprofile・登録・契約だけ。現行契約の署名内容、既存資産、期限を遡及変更しない。
- 文書配置：凍結ソースの外に置く横断RFC変更提案。既存の20 RFCを改訂するための入力とし、番号付きRFCを21本目として追加しない。

## 1. 提案の要点

現行の「担当者の世代が交代するたびにEXEC/PANELを進める」構造から、**担当世代の内側で独立した実行roundを連続運転する構造**へ変更する。担当者の交代、過去のCourt、過去の報酬成熟を、新しい仕事の開始待ちにしない。[S02][S03]

本書は「10分に1回」を、**成功Ticket間隔・成功Final間隔がそれぞれ600秒以下**という上限として扱う。正確に600秒ごとに1件だけを公開する仕様では、通信・包含の遅れが変わると600秒を超える。主案は内部を540秒（9分）周期で動かし、公開窓と時計誤差に60秒の余裕を作る。利用者向けの上限は10分を維持する。内部9分であることはAPI・計測・説明でも公開する。

変更は次の一体の契約とする。

| 対象 | 提案 |
|---|---|
| 乱数 | ROLE世代と実行roundを分離。各roundのEXEC/PANELは独立した秘密材料・認証・登録を持つ |
| 当選 | 新profileのtargetを試行前に2^256へ固定。正規の実仕事は閾値で空振りしない |
| 処理 | 事前予約した1仕事を540秒ごとに開始。推論180秒、別主体の完全再実行180秒を上限候補とする |
| native Final | round開始後480〜510秒に実際の選択枝へ包含する。G14承認だけをFinalと呼ばない |
| 時計・搬送 | 新profileで共通carrierと合意上の時計を採用・検証。DAAを秒に置換しない |
| 後続確認Work | 同じ通常経路で継続生成。Finalの次にGC2認証・成熟を進める |
| Court | Final後4時間の申立機会を確保し、最遅処理・会計・復元保全・GCを6時間以内に収める |
| 容量 | 6時間TTLに加え、仕事単位bytes、同時受付、実コピー、再実行量、GC余裕を事前予約する |

**600秒の成功は、正規の仕事・資金・正直な役務者・必要な乱数閾値・通信と計算容量がある運転条件での必須条件である。** 全ノード停止、不正結果だけ、資料不供給、ネットワーク分断でも正しいFinalを作れるという意味ではない。条件が破れた周期は失敗として記録する。通常試験の失敗を後から「健全条件外」と再分類して合格に変えてはならない。

## 2. 現候補で確認したこと

### 2.1 日程・検証・運転記録

4台の日程照合は第5世代、472 Bの同一proposal、blue stride 680、DAA stride 340を示す。日程の説明自身が「blueとDAAは独立、将来の進行・搬送は保証しない」としている。これを実時間の完了証明とは扱えない。[E01]

| 記録 | 今回読めた内容 | 意味 |
|---|---|---|
| Rust回帰 | 9対象、1,239合格、失敗0、ignored 9 | 現候補の回帰結果。新しい10分profileの性能結果ではない |
| 4台の既定日程 | 第5世代、同一472 B、service DAA 2650〜2990未満 | 日程導出の一致 |
| PLANS.mdの後続記録 | 4件のKEY06受理、blue5303/DAA2651で4台の第5世代開始を記録 | 以前の「署名0件」の日程照会より先へ進んでいる |
| Linux監視 | 18:52:56 JSTの保存記録で通常releaseビルド中、台帳検証はビルド待ち | Linux完了を宣言できない |
| 6時間保持 | 採択表は空。現在のprofileで一律6時間GCは有効でない | 別の新契約・発効条件が必要 |

出典：[E01]〜[E05]。PLANSは他の作業が進む更新文書である。本書は読取時点を固定し、その後の運転結果を推測しない。

### 2.2 時間が長い主因

1. common経路のqualificationはrole_epochを担当世代、logical_roundをpurpose.ordinal()に固定し、publication・release読取側も再検査する。同じ世代で任意回数のEXECを出すには合意・符号化・保存側の変更が必要である。[S02]
2. 当選target=2^255、D=2のままでは、有限N回の独立試行がすべて落選する確率2^-Nが残る。時間割だけでは「毎回当選」にならない。[S04]
3. 共通1秒carrier/RateClockの候補コードは存在するが、当該時計のコメントは未出荷を明示する。現候補のprofileに採用済みとは扱わない。[S03]
4. 後続EXECアンカーと確認Workを作る運転接続が、既存の1 Claim監視から独立して必要である。[E05]
5. 資料期限を下げても、未決Court・責任lot・未決市場がheavy payloadを保持し続ける。現在のarchive GCはhotを削除してcoldを残す。[S07][S08]

### 2.3 前の説明の数値を修正する

- 約162.41秒/DAAは過去の隔離Devnetの通常時計観測であり、現公開T12の一般値ではない。
- 公開T12の別記録は、565ヘッダー・12時間35分の保存データから採った6時間の重複窓292個について、DAA増分133〜137、中央値134を示す。これは測定条件つきの観測であり、将来の時計保証でもない。[E04]
- 120秒は現方式の公称ブロック目標であって、「1 DAAは必ず120秒」ではない。
- 過去の18.84倍やTRACEサイズ、推論時間は、新しいprofile・現候補の性能保証に流用しない。
- 長いmarket quote期限は上限であり、その期間がすべて正常決済の必須待機時間という意味ではない。

したがって、本RFCは340 DAAを5 DAAへ縮めるだけの改修を採らない。blue・DAA・carrier位置・実時間・実計算量を別の入力として扱う。

## 3. 成功の定義

| 記号・状態 | 意味 |
|---|---|
| ROLE世代 | 乱数・署名・役務の担当者と責任を更新する単位 |
| work cycle | 新profileの内部540秒単位。ROLE世代に複数存在する |
| EXEC | 事前登録済みの仕事へ渡す新しい実行乱数の正規公開 |
| TicketQualified | 正規推論・四Root・登録targetに合う唯一のTicketがOriginalとして受理された状態 |
| G14Approved | 生産者等から独立して選ばれた1席が完全再実行を終えた状態 |
| NativeFinal | 現行native Final検証に相当する全条件を満たしたFinal取引・receiptが選択枝で受理された状態 |
| AwardLocked | 暫定受賞と元の資金拘束。支払可能残高とは区別する |
| GC2Certified | 独立Gate Cの通常経路で認証された仕事・credit |
| EconomicallyMature / POSITION | 後続確認Work、Court、価格・市場等の条件を満たした別の決済段階 |
| PayloadReleased / PhysicalGcDone | 合意上の資料義務終端と、実ファイルの回収完了 |

現コードにはpost-Final契約によりCourtの全期間終了前にFinalへ進む経路がある。ただし独立G14承認、Original・登録の一致、担保・資金、期限、安全hold等は必要である。本RFCはこの経路を使い、確認の省略で速くしない。[S05]

NativeFinalの証拠は、実Final carrier・PublicFinalReceipt・canonical workのW行に加え、元Originalから再計算した64 byte attemptをkeyとするgc2/final-attempt/v1/行を結合する。その値のclaim_idとfinal_subject_idが同一仕事に一致することを検査する。旧32 byte labelのT行、G14署名だけ、observerの表示だけで成功数を増やさない。[S11]

10分要件はNativeFinalまでとする。Gate C、POSITION、Bond全解除が10分で終わったと表示しない。新契約の申立窓がFinal後4時間なら、正常な経済成熟もそのCourt条件を満たす必要がある。

## 4. 600秒上限を成立させる時間割

### 4.1 主案の数値

以下は**新規profileへ提案する設計予算**であり、測定済みの値ではない。

| パラメータ | 提案値 | 説明 |
|---|---:|---|
| service_max_gap_ms | 600,000 | TicketとFinalそれぞれの最大実時間間隔 |
| execution_cycle_ms | 540,000 | 内部開始周期 |
| max_clock_observation_error_ms | 15,000 | 採用時計と独立壁時計観測との各イベントの最大偏差 |
| exec_release_deadline_ms | 30,000 | round開始からEXEC公開・認証まで |
| inference_budget_ms | 180,000 | モデル利用準備・推論・Readout・Root/TRACEの必要処理を含む |
| ticket_publish_window_ms | [210,000, 240,000] | 正規Ticketを含むOriginalの受理窓 |
| panel_ready_deadline_ms | 270,000 | 候補freeze後の独立PANEL選出まで |
| g14_reexecution_budget_ms | 180,000 | 独立主体の完全再実行。必要な取得・復元も予算に計上 |
| g14_ready_deadline_ms | 480,000 | 再実行、承認・Final組立、資金等の確認完了 |
| final_acceptance_window_ms | [480,000, 510,000] | native Finalの実受理窓 |
| prepared_cycles_ahead | 2 | currentに加え、次・次々cycleの有限準備 |
| max_guaranteed_claims_per_cycle | 1 | 初期profileの連続サービス枠。増設は別capacity採択 |

上限180秒はGPUカーネルだけの時間ではない。TRACE書込、serialise、必要な転送・モデルload、再実行前処理をどの予算へ算入したかをcapacity reportに示す。4プロセスが1台のGPUを共有する場合、4台分の計算能力として予約しない。

### 4.2 540秒で回す理由と上限の証明

Cを合意上の時計、T_i = origin + 540 × iを開始時刻とする。Final受理の時計位相をp_i∈[480,510]秒、独立観測との誤差をη_i、|η_i|≤15秒とする。

~~~text
W(Final_i) = T_i + p_i + η_i

W(Final_i+1) − W(Final_i)
  ≤ 540 + (510 − 480) + 15 + 15
  = 600秒
~~~

TicketのOriginal受理窓[210,240]にも同じ式が成立する。開始からFinalまでの壁時計上限は保守的に510+30=540秒で、要求600秒以内に収まる。

各ノードのローカル時計をそのまま合意入力にはしない。±15秒は、採択した選択枝時計と外部観測時計の関係として実測する運転条件である。時計ずれ、欠落carrier、再編、包含遅延等で上式の条件が破れたらSLO違反として記録する。600+δ秒へ合格ラインを黙って変更しない。

1周期600秒、Finalが毎回0〜600秒のどこかという設計では、隣接Final間隔がほぼ1,200秒になり得る。各周期の平均やP95だけでは本要件を満たさない。

### 4.3 1仕事の工程

| round開始から | 実施すること | 成立しない場合 |
|---|---|---|
| 開始前 | 有限登録集合、入力・target・資金・担当・資料量・全役務枠を固定。VSSを先行準備 | 当該cycleのAdmissionFailedを記録 |
| 0〜30秒 | 独立したEXECを正規公開・認証 | RandomnessUnavailable |
| 30〜210秒 | 正規推論、Readout、四Root、Ticket、必要TRACEを作成 | ExecutionDeadlineMiss |
| 210〜240秒 | Original/Ticketを受理。早くできても公表窓まで保持 | OriginalDeadlineMiss |
| 240〜270秒 | 候補集合freeze後に独立PANELを公開し、正規1席を選ぶ | PanelUnavailable |
| 270〜450秒 | G14完全再実行 | ReplayFailed / ReplayDeadlineMiss |
| 450〜480秒 | 承認・資金・署名・Final payloadを検査 | FinalPreparationFailed |
| 480〜510秒 | 実際のnative Finalを選択枝へ包含 | FinalDeadlineMiss |
| 540秒 | 次cycle開始。先行準備は並行継続 | 前cycle失敗でも開始時計をずらさない |

各状態の超過は未成功終端であり、後日Finalを得ても当該600秒SLOの成功には数えない。遅延Finalを許す別profileと混同せず、このprofileのFinal窓外は受付拒否とする。

## 5. 当選規則と経済上限

### 5.1 事前固定target

新profileの登録targetを2^256に固定する。現codecの33 byte表現は先頭01と後続32 byteの00であり、正規Ticketはすべて閾値を満たす。現work_weightはこの場合1を返す。[S04]

**これは50%の確率抽選を継続する案ではなく、有限の正規受付枠に対する全適格化への変更である。** 「当選」は正規の実仕事が登録条件を満たしたという意味になる。乱数は仕事文脈と独立Panelのため引き続き必要であり、固定seed・再利用seed・コピー結果は認めない。

仕事が不正、入力不整合、資料欠落、署名不正ならFinalにならない。後からtargetを変える、当たるまでnonceを増やす、同じ仕事を別名で再登録する救済は設けない。

### 5.2 有限枠と事前受付

初期profileは正規登録と資本条件を満たす集合から、各cycleに1つの連続サービス枠を事前割当する。以下の順序関数は新規profileの提案規範であり、同じ関数が現コードへ実装済みと断定しない。

EXEC用途の最初の正直shareが公開される前に、指定した選択親の登録集合rootをfreezeする。集合は署名・input・Job class・資金・全資源条件を満たす未失効登録だけとし、並びは（元受付期限、canonical登録位置、元slot ID、完全長registration ID）の辞書順で固定する。登録位置は選択履歴の位置と取引indexから導き、ローカル受信順を使わない。最初の1件に唯一のslot ownerを割り当て、全資源・資金予約を同一状態遷移でcommitする。

適格性・順位・集合root・選択親・slot owner・予約ID・元期限をcycle署名へ含める。同じ登録の再送はidempotentとし、新しい順位や枠を与えない。再編では元枝の予約をundoし、採用枝の同じ規則を再適用する。露出・署名journalは維持し、同じ権利の二重署名は拒否する。freeze後の私的なqueue変更、seedを見た後のslot差替え、無期限繰越は認めない。

空間は全ネットワーク共通とし、model数・ノード数で増幅しない。待機キューも件数・期限・bytes・費用を有限化する。先着構造による待機偏り・Sybil占有は新targetの資本・受付費・上限評価へ含める。

そのslotに十分な資金・正規仕事・担当が無ければ失敗cycleとなる。需要が無い場合にも検証を継続する運用では、事前予算を持つ通常の実推論jobを供給する。無計算のheartbeatに報酬を付ける方式は使わない。

適格候補を2件以上へ増やす場合、追加分の推論・独立再実行・資料・Courtをすべて予約する。「最大targetだから無料で誰でも無限に仕事を追加できる」という実装にしない。待機・受付とTicket判定は別の拒否理由を返す。

### 5.3 発行量を増やさない

仕事間隔を600秒から540秒へ縮めると、定常件数は約11.1%増える。報酬を件数倍で増やさず、既存の発行schedule・source・model/claim/bond capに従う累積発行可能額を予約台帳で消費する。

~~~text
new_reserved + already_reserved + paid
    <= adopted_cumulative_issuance_budget

reservation(job) >= signed_maximum_reward(job)
~~~

価格・最大報酬・失敗時の返却は試行前に署名する。既存署名済みの報酬を後から0.9倍にしない。「1件あたり0.9倍」は600秒案との定常比較にすぎず、任意の1時間窓の発行上限を証明する式には使わない。未来の未受賞報酬を同じ仕事の資金にする循環も認めない。

D=2の希少性を前提にした攻撃コスト・資本・fork choiceの評価は再実施する。経済配分比率、正当なburn、保存済み残高をこの変更に便乗して変えない。

## 6. ROLE世代と反復roundの分離

### 6.1 版付きround識別子

新しいRoundRefV2相当の構造を導入する。

~~~rust
// 提案用スキーマ。既存Rust型の転載ではない。
struct ExecutionRoundRefV2 {
    version: u16,
    network: Hash64,
    profile: Hash64,
    role_assignment: Hash64,
    role_epoch: u64,
    cycle_sequence: u64,
    purpose_domain: Hash64,
    source_anchor: Hash64,
    context_commitment: Hash64,
    start_ms: u64,
    end_exclusive_ms: u64,
}
~~~

round IDは版付きdomainと正規符号化した全fieldをhashする。用途をcycle番号へ重ねて表現せず、EXEC・PANEL・ROLE・GC2の既存用途分離を保持する。

qualification、registration、freeze、private share、release、certificate、publication、GC2 source、署名journal、再開処理のすべてが同じround IDを参照する。旧版のlogical_round=purpose.ordinal()を新規readerに誤適用しない。旧署名は旧readerで検証する。

### 6.2 先行準備と独立性

current+2 cycleまでを準備し、不要に無限の秘密・予約をためない。各roundは独立した新しい秘密材料を持ち、現在の公開seedのhashから次roundの乱数を作らない。

EXECの登録集合はEXEC公開前に固定する。PANELの秘密材料準備は先行できるが、選出に使う公開は実候補集合のfreeze後でなければならない。G14後に必要な独立Gate Cの順序も維持する。

ROLE交代で進行中cycleを横取りしない。役務範囲・資金・証拠期限が後段まで保護される担当だけを割り当て、旧ROLEのBond解放より後まで未保護の義務を作らない。交代前後を含む予約表を4台が同じ親から導出する。

reorgで予約をundoしても、曝露済み乱数と署名済み事実は消さない。旧snapshot復元で同じ権利を二重使用できないよう、既存の非巻戻しjournalを継承する。

## 7. 時計・carrier・容量

### 7.1 新しい時計の採択

共通carrierの候補NativeRateClockPolicyを、新profileに限って正式な合意入力へ接続する。[S03] origin、profile hash、activation、選択親timestampからの導出規則を署名対象とする。

選択枝上の時計は単調に導出し、採用するtimestamp検証・未来時刻・同時刻・大きいjump・巻戻し・reorgの規則を同じ版に含める。既存SelectedParentTimestampV1を使う場合も、過去timestampで窓を再度開かない単調化と境界ベクトルを追加する。別枝では当該枝の正規祖先から再計算する。

±15秒というSLO条件を、任意の自己申告header timestampで満たしたことにしない。外部壁時計とのずれを全台で測り、攻撃者による時刻の早送り・遅延を含む試験を出荷条件にする。時刻で演算の正しさを推定しない。

旧DAAベースのCourt・契約・責任は変換しない。新時間basisと旧DAAを型で区別し、暗黙castを禁止する。

### 7.2 1 BPSは先行実装項目

共通carrierの設計目標はglobal最大1本/秒である。現候補で採用済みではないため、profile選択、制御用carrier、保存、RPC、再起動・再編・IBDまで接続することが先決となる。

さらに現ROUND/heartbeatは、WORK_LOG2がそれぞれ16/24の有限PoWを要求する。FOW1のtargetを最大にしても、この搬送側の確率的空白は消えない。現UAI1のpermit検証もPoW免除へは接続されておらず、既存EXEC carrierへcontrol変更を混載するだけでは足りない。[S12]

本RFCの無空振り要件には、次の**新しい決定的搬送profile**を先行実装範囲として含める。現ROUNDのPoWチェックを単に削除する変更とはしない。

1. 先行する認証済み状態から、global slot・用途・唯一の割当・資金・予約を導出する。新しい仕事自身の未来creditをcontrol権限の根拠にしない。
2. 新profile/新header識別子の受理条件を、正規prior authority、固定slot、ML-DSA署名、元予約/費用、一回性、payload用途、全Mass・bytes・protected capacityの積として定義する。
3. 全条件をnativeに検証した当該profileに限り、追加のhash target抽選を要求しない。hashはpayload/署名の結合に残す。未有効化profile、権限なし、古いpermit、未来slot、close後の生成を拒否する。
4. 同じpermitの重複・equivocation・枝分岐に対する正規順序、二重消費索引、header/merge受理上限を維持する。carrierを増やすだけでOwn/Score・GC2仕事量・報酬を増やせない。
5. controlとEXECの適格payload・権限を分離して検査し、同じglobal容量台帳で競合を制御する。別の中央schedulerや台帳BFTを追加しない。

このprofileのanti-spam、fork choiceのweight、permit供給の循環、header/bodyの検証順序を証明・試験して初めて有効化できる。実装前の既存PoW carrierを使う比較試験では、稀な空振りも600秒違反として数える。「十分低確率だから絶対に起きない」と表示しない。

Court、beacon、回復等を、まだ発行されていない仕事creditに依存させない。既存の許可されたBASE/control経路と有限の保護枠を使う。未認証の汎用carrier権限を追加して空白を埋めない。

1 BPSは最大搬送率であり、毎秒1本の到着保証ではない。各必要処理の包含上限を最大30秒として成立させられるか、通信・署名・Mass・選択枝の実測で判定する。

### 7.3 受付前に全資源を照合する

既存の1 block 1主要marker、通常処理100,000 Massの保護分、一時Mass上限等を維持したまま、TB1・ROLE・GC2・Original・G14・Final・Courtの需要を合算する。上限変更が必要なら別の明示されたprofile差分とする。[S03]

GC2のstageUnits [48,16,16,16,3,1,1] は、その合計を機械的に「101ブロック」と読み替えない。各単位のwire bytes、packing、先行条件、1-marker制約から実際の必要候補位置を算出する。

CapacityProofV1相当の読み取り照会は、少なくとも次を返す。

- 選択親・profile・cycle・全旧予約と新規予約のcommitment。
- 段階ごとの依存、最早/最遅受理、必要marker数、必要選択位置。
- bytes、各Mass、署名検査、CPU/GPU、RAM、I/O、帯域の使用上限。
- 新規署名に使うML-DSA-87の鍵・署名bytesを含む実wireサイズ。
- 進行中Courtの最悪分岐、後続Gate C、ROLE更新、通常処理、GCの保護量。
- 後述の論理stockと実filesystem容量。
- 全条件の成立、または具体的なAdmissionRejected理由。

1つの資源軸でも不足したら署名・資金拘束前に拒否する。将来の空きや平均GPU率を予約済みの能力として数えない。必要な通常時計の容量が確保できない構成は、10分profile不適合である。

## 8. 通常の自動運転と後続確認Work

既存の通常daemon/holder/producerの処理を、受理receiptから再開できる連続state machineへ接続する。PythonやCLIに合意判定の第二実装を作らない。

~~~text
Prepared → ExecPublished → OriginalAccepted
         → G14Approved → NativeFinalAccepted
         → AwardLocked → GC2Certified
         → ConfirmationEligible → MarketTerminal
~~~

どの遷移もタイマーだけでは進めず、選択枝の実receiptを必要とする。タイマーは実行・送信の予定と期限違反の検知に使う。

後続確認Workは、通常の新しいEXEC・新しい登録・正規推論から生成する。対象awardを既に含む実際のEXEC anchor stateを確認してから、そのawardに対する確認仕事量へ加算する。同じ仕事・同じAttemptContextKeyを複製しない。[S06]

target=2^256ではweight1なので、確認仕事量6には6件以上の適格な後続認証Workが必要である。少なくとも2つの異なるEXECアンカー条件も維持する。内部9分なら6件分の供給時間は理想的には54分相当だが、anchorがawardより後である条件、Gate C認証、Court・市場の待ちが加わる。54分決済を保証する記述にはしない。

後続Workの市場成熟そのものを、前のWorkの確認条件へ追加しない。新しい循環待ちを作らない。GC2認証・確認不足・Court・市場のどこで停止しているかを別項目で表示する。

独立Gate Cは元G14承認と入力・母集団・席・閾値等を固定した後に、EXEC/PANELとは別のTB1秘密材料を公開する。元Miner・G14を同ClaimのGate C票へ数えず、必要席の完全再実行と資金を別予約する。G14の180秒枠へGate Cの全作業も収まると仮定しない。[S11]

連続サービスの資金は独立した事前予算を持たせる。残高不足で次のcycleが止まるなら、その時点でSLO違反と明示する。運用者が後で手作業で補充した成功例だけを自律運転合格にしない。

## 9. 6時間保持の契約

### 9.1 起点と対象

新契約のt0は、EXECを公開する**当該cycleの固定開始時刻T_i**とする。実際のEXEC公開はt0から30秒以内に行う。この固定起点は公開遅延を保持延長へ転用させない。保持対象の仕事資料はEXEC後に発生する。

payloadの絶対上限をt0+21,600秒とする。Original、C1、Final、再起動、再取得、追加の申立によって起点を更新しない。現行のC1起点/DAA幅のTRACE保持からの明示的な仕様変更である。[S07]

対象は仕事ごとの生TRACE、Courtの大容量資料、開示用断片、管理下の複製・一時ファイルである。モデルの共有資産と永久に必要な小さい証跡を混同しない。

### 9.2 新規契約の期限候補

| 処理 | t0からの上限 | 意味 |
|---|---:|---|
| native Final | 510秒 | 主案の受理期限 |
| 最終申立 | Final受理+4時間30秒、最大t0+4時間9分（14,940秒） | 時計差を差し引いても壁時計で最低4時間の申立機会 |
| Court case hard | 5時間30分（19,800秒） | 取得・再実行・反証・判定を完了、または未成功終端 |
| 市場・失敗会計の終端 | 5時間35分（20,100秒） | 未約定・未成熟・未使用予約も有限処理へ |
| 復元保全済みrelease witness | 5時間50分（21,000秒） | selected/finalized・全参照・会計・保存境界を一致させる |
| 物理回収の時計上の締切 | 5時間59分30秒（21,570秒） | 壁時計誤差30秒分を差し引く |
| 壁時計上の資料保持上限 | 6時間（21,600秒） | 管理対象の稼働中GCで実占有回収を確認 |

本案の最遅Finalは510秒なので、最遅申立は510+14,430=14,940秒となる。両端の時計誤差30秒を差し引いても申立機会は実時間14,400秒を下回らない。case hardまで19,800−14,940=4,860秒、81分を確保する。Final窓を後から600秒へ広げる変更はこの計算を変えるため、同じprofileとして扱わない。

この81分には、最大件数の資料取得・完全再実行・反証提出・Court処理・包含をすべて入れる。case hard後の20分は市場終端の5分と、残りの復元保全・release証拠を含む。20分を丸ごと再編余裕として二重計上しない。GCには9分30秒、時計差に30秒を確保する。

これらは未測定の予算である。既存の「9再実行」等の最悪役務を、全同時Claimと重ねて予約できることが採択条件となる。反証権や必要な再実行数を単に削って6時間に見せない。[S08]

### 9.3 期限切れ時の有限終端

Courtが完了しない場合に無期限保存を続ける設計では6時間上限にならない。新契約に次の状態を追加する。

| 状態 | 経済処理 | 資料 |
|---|---|---|
| ClosedVerified | 通常条件を満たす範囲で成熟・市場処理可能 | 全義務終端・release証拠後に回収 |
| ClosedRefuted | 証明された不正・役務違反の既存規則を適用 | 必要なcompactな証拠と会計を残して回収 |
| ClosedUnresolved | 未解決の成功報酬・新規POSITION・新しいcredit権を付与しない | 新契約の終端receiptに基づきheavy payloadを回収 |
| MarketExpiredUnfilled | 未約定の元条件・未使用資金を署名済み規則で処理 | 未決市場を永久pinの理由にしない |
| RetentionDeadlineMiss | 正常経済処理を進めず、運転失敗とする | 後述の停止・復帰手順 |

期限までの有効な反証・供給・判定を先に適用し、その後に締切sweepを行う。inclusive/exclusive境界は新wire仕様で1つに固定する。期限超過だけでfraud、無罪、全額支払、Bond没収を推定しない。

未解決時の財務規則は、登録時の署名内容へ入れる。資金の種類ごとに次を区別し、既発行coinbaseを「未発行だった」と書き換えない。[S10]

- 未受賞・未発行の報酬予約枠は、未発行取消として予約台帳だけを解放する。
- 利用者の実escrowと未使用の役務予算は、元の返還条件を満たす額だけを元の所有者へ返す。
- 既に成立した役務権・支払済み額は元receiptを保持し、支払は元の成熟・支払条件に従う。期限で勝手に取消や即時支払へ変えない。
- 既発行AwardLockedの未配分coinbaseは、元source policy・outpoint・会計版に従って拘束または期限後処理を行う。expiry-v2等で認可された市場legだけが実burn対象であり、手数料・未設定役務枠・既成立権を一括返却/消却しない。
- 証明済み賠償と、まだ確定できない金銭責任は別のcompactなlegとして残す。heavy payloadの回収は、全Bondの6時間以内解放を意味しない。

入力UTXO、残余outpoint、支払、返却、実burn、未発行取消を別項目でconservation照合する。MarketExpiredUnfilled等の有限終端は新規支出・再試行の受付終了を意味し、未解決の資産所有権が消えたという意味ではない。

既に出たFinalの履歴は削除しない。経済状態が未解決であることと、過去にFinalを受理した事実は両方保存する。未確定の金銭責任をcompactな状態で残す場合も、それだけを理由に生TRACEの保持を無期限化しない。

### 9.4 後続Work・共有資料・旧契約

同じ資料を参照する後続Claimを追加して、元の期限を延ばしてはならない。必要な資料のleaseが後続仕事の期限より短いなら、独立した新規保存と容量を予約するか、受付を拒否する。digestだけを持っていても完全再実行可能とは扱わない。

確認Workが前のawardを読む場合、compactなaward/anchor/certification証跡で足りる経路を用いる。前の生TRACEを必須入力にする追加依存があるなら、6時間profileで成立するかを受付時に検査する。

旧契約と同じblobを共有するときは旧義務を保全する。新契約のleaseだけを6時間で外し、最後の必要参照が消えてから物理回収する。旧資料が残る移行期について、全体が6時間以内に消えたと表示しない。

### 9.5 未解決終端と既存GC2効果：採択前の必須設計ゲート

ClosedUnresolvedの導入には、すでに成立したGC2効果のconsumerごとの規則が必要である。「新しいcreditを出さない」という1つのbooleanだけでは処理できない。実装前に次の遷移表を各source policyと合意版へ結び、未定義のまま公開しない。

| consumer | 維持すべき制約と確定すべき遷移 |
|---|---|
| Original/G14/C1/Finalの履歴 | 正規receiptと一回性を保持。資料のlocal timeoutだけで過去の認証を消さない |
| Own/Score・fork choice | 時間切れを計算不正と同一視しない。客観的反証と既存の合意規則による変更だけを認め、既確定prefixとの境界を明記 |
| 未消費EXEC credit/permit | 終端後の新規利用・再発行・移送を版付き状態で禁止または元期限へ失効させる。どのcreditが元Workに依存するかを記録 |
| 消費済みcredit/permit | 既存の消費receiptを保持し、ローカルGCで未使用へ戻さない。枝reorgによるundoと永続署名を分離 |
| 他awardの確認weight | 未確定候補集合の再評価、既にcommitした集計、成熟済み第三者資産を分離。削除後の再算入や二重加算を拒否 |
| award・POSITION・責任lot | 既成立取引をtimeoutだけで逆仕訳しない。証明済み回収、未決compact負債、元sourceの期限処理を適用 |

**公開blocker：この表の全consumerについて、Court終端・資料消滅・reorg・後続利用を含む安全な遷移を確定し、同一履歴から4台が同じ効果を再構築できることを示す必要がある。** 本調査では、その新規遷移のRust実装や安全性証明を完成させたとは主張しない。

単純に全GC2効果をCourt終了まで保留する代替にも注意する。6確認Workすべてが最遅5時間30分まで保留されると、6件の供給54分を足して少なくとも6時間24分級となり、元のmarket/release/6時間期限を越える。Own/Scoreも遅れるため、全体の時計・bootstrap・決済期限を再設計せず主案へ混ぜない。通常Finalを10分で出すことと、この未解決の経済整合性を別々に審査する。

## 10. 物理GC・停止・復元

### 10.1 2つの状態を分ける

PayloadLeaseExpiredは合意状態、LocalCopyExpiredはその保存者のローカル状態である。ローカル時刻だけでCourtの裁定、返金、成熟、Final取消を決めない。

通常時はselectedとfinalizedの両側で同じPayloadReleaseReceiptと全参照の解放を確認し、mark → pin再検査 → delete → fsync/compaction → 実占有回収の順で進める。現行のrelease RPCが両状態を照合する性質を保つ。[S07][S08]

GCの対象はhot、cold、管理対象バックアップ、途中upload/download、再実行一時ファイル、DBの大容量値である。現行のhotだけを消す操作を、全体回収成功とは呼ばない。APFS snapshot、開いたfile descriptor、compactionの一時複製が占有するbytesも監視する。

管理外の任意バックアップを削除できるという保証はしない。6時間profileの保存者は、heavy payloadを期限管理外の長期バックアップへ流さない設定を必要とする。

### 10.2 期限までに正規解放が成立しない場合

t0+5時間50分までに復元保全されたrelease証拠を得られなければ、RetentionDeadlineMissを記録し、その保存環境の新規受付・署名を停止する。

管理下の稼働中ストレージでは6時間上限を守ってheavy payloadを回収する。ただし、資料が必要な古い枝の検証・署名をそのまま再開しない。LocalCopyExpiredには元profile、round、claim、roots、保有していたinventory、最後の有効receipt、未決金銭責任、削除理由を残す。これは成功や無罪の証明ではない。

チェーンが再開しても、ローカル削除記録を合意済みの失敗receiptとして受け入れない。採択済みの合意時計・契約の有限期限規則から得た正規終端を取り込み、未決成功効果の復活を拒む。必要な資料がない履歴を、root一致だけで検証できたと扱わない。

### 10.3 reorg・IBD・checkpoint

既存RFC-0018はGC2の公開pruned運用に、明示的に採用した最近のbootstrap checkpointと、その提供者への追加信頼を要求する。本案はその枠内で復帰境界を版管理する。[S09]

新profileでは次をcheckpoint契約に含める。

- network、genesis、profile、block/state/certification roots。
- active lease root、全compact終端、未決責任、元資金、未使用権、一回性。
- 6時間で回収済みのmaterial frontierと、再実行可能な最古位置。
- 取得元・採択手続き・最大age・許される復元範囲。
- 曝露journalと相反署名防止journalの非巻戻し照合。

資料削除より前へ戻る深いreorg、古いcheckpoint、保全不能なpartitionにはHistoricalMaterialUnavailableを返し、外部確定・署名を停止する。モデルBFTを台帳finalityの代わりに使わない。

checkpointの最大ageと、既存のfinalized判定がreleaseまでの15分程度の予算に収まるかは、出荷前に根拠付きで採択する。時間が来たという理由で新しいfinalityを宣言してはならない。採択した復帰起点が得られなければ停止を継続する。

すべての生TRACEを6時間で捨てる運用と、何年後でもgenesisから全仕事を独立再実行できる運用は同時に提供できない。前者のpruned運用の信頼境界を表示する。後者を選ぶ別archivalサービスが資料を保持するなら、その資料は「ネットワーク全体で6時間削除」の対象外となることを明記する。

### 10.4 残すものと故障時の限界

重いpayloadを回収しても、Originalのidentity、四Root、Ticket、G14/C1/Final、award、会計・Court終端、未消費権、署名・曝露journalなどのcompactな証跡は残す。署名journalを6時間で消す変更は行わない。

電源OFF、OS停止、ディスク故障中の機器に指定秒でunlinkを実行させることはできない。物理上限の対象はGCとストレージが稼働する管理対象とする。停止中は新規保存を増やさず、復帰時に期限処理と同期境界確認を済ませてから受付・署名を再開する。

永久metadataは別に成長する。6時間payload上限を「全ディスクが永久に一定」と説明せず、journal、通常台帳、モデル資産、旧責任の占有も別の予算・観測値として示す。

## 11. ディスクと計算量の上限

### 11.1 40件分を予約する

主案の保持窓は半開区間[t0,t0+21,600秒)であり、21,600/540=40 cycle分が定常在庫となる。境界では期限処理を新規受付より先に行う。実装は境界1件・current以外の先行準備2件・GC一時領域を別枠で確保する。

旧測定値を用いた大きさの例は次のとおりである。新profileの実測値ではない。[S08]

| 仕事数 | Court論理予約（180,898,184 B/件） | 生TRACE実コピー（343,216,384 B/件） |
|---:|---:|---:|
| 36：内部600秒の場合 | 6,512,334,624 B ≒ 6.07 GiB | 12,355,789,824 B ≒ 11.51 GiB |
| 40：主案の定常在庫 | 7,235,927,360 B ≒ 6.74 GiB | 13,728,655,360 B ≒ 12.79 GiB |
| 41：境界1件込み | 7,416,825,544 B ≒ 6.91 GiB | 14,071,871,744 B ≒ 13.11 GiB |

40件のTRACEが物理的に2組なら約25.57 GiB、4組なら約51.15 GiBとなる。4ノードだから必ず4組とはせず、Miner、Panel、provider、cache、バックアップの実inventoryを数える。

過去の論理640 MiB枠では、この規模の受付は成立しない。新しい枠が予約できる構成へ変更するか、仕事単位の資料を実測で小さくする必要がある。「保持を6時間にしたから640 MiBのままで足りる」とはしない。

### 11.2 必須の容量式

~~~text
logical_stock_required =
  sum(active_claim_signed_reservations)
  + prepared_round_reservations
  + worst_case_court_extra
  + existing_legacy_obligations

physical_peak_required =
  sum(actual_unique_payload_bytes_per_copy)
  + temp_upload_download_and_reexecution_peak
  + db_wal_compaction_peak
  + controlled_backup_and_snapshot_peak
  + static_model_assets
  + compact_state_and_permanent_journals
  + legacy_materials
  + free_space_reserve
~~~

論理予約と実TRACEが重複する部分を確認せず足し合わせたり、同じblobを4台分の独立可用性として数えたりしない。実ファイルmanifestと役務責任を両方照合する。

profileには仕事単位の最大input/tokens/positions/TRACE/evidence bytes、最大case数、最大replay units、同時受付件数を入れる。ストレージ運用契約にはphysical hostごとのhard quota、GC処理量、空きreserveを入れる。無制限jobや無制限Courtを、有限の540秒・6時間へ押し込まない。

最大GPU・I/O負荷も全期限区間について計算する。各期間の需要が実効処理能力を超えないことを検査し、平均値だけで判定しない。例えば9回の役務がそれぞれ180秒の完全再実行を要する構成なら、それだけで1件当たり1,620 GPU秒となる。540秒ごとに受付するには平均3台相当の専有処理能力が必要で、推論・G14・Gate Cとの重複計上や共有を別途精査する。この例は現測定の9役務がすべて同じ180秒を要するという断定ではない。

実績のある圧縮・content-addressed共有を使う場合も、完全復元・ランダム位置読取・Court応答時間と同時アクセスを測る。圧縮後の平均サイズを最大容量として予約しない。

## 12. 実装変更の単位

以下のパスは全て固定source root配下。新しい型・module名は提案である。

| 作業 | 主な変更場所 | 必須の成果 |
|---|---|---|
| A. profileとwire版 | consensus/core/src/palw_gc2/registration.rs、palw_qf1.rs、既存Params/profile選択 | 新clock basis、target、cycle、期限、budget、abort会計を署名・hashへ束縛。旧版decodeを維持 |
| B. 反復TB1 round | palw_tb1/freeze.rs、qualification.rs、publication.rs、release_batch_carrier.rs、exec_registration.rs | cycle_sequence・purpose・assignmentを全readerと署名へ通す。旧ordinal固定を版で分離 |
| C. 日程・全段階予約 | palw_tb1/split_contract/default_schedule.rs、既存stage_capacity、palw_gc2/court_schedule.rs | 固定時間窓と実候補の容量を照合するnative導出。4台同一commitment |
| D. clock/carrier接続 | palw_unified_carrier_and_eligibility_v1.rs と schedule.rs/meter/history/receipt、consensus/src/consensus/exec_carrier.rs、header検証、pow/src/lib.rs、profile配線 | 無空振りの新搬送profile、保護control、単調時計、weight分離、timestamp/reorg/expiry規則 |
| E. Final連続経路 | palw_tb1/qf1_work_carrier.rs、palw_state_v2/qf1_terminal_court.rs、consensus/src/pipeline/virtual_processor/utxo_validation.rs | 既存Final条件に時間窓と新round参照を追加。ネイティブ成功receiptを生成 |
| F. 自動継続 | 既存daemon/holder/producer/paid submission、署名journal/再開処理 | current+2準備、次cycle補充、期限失敗、bounded資金、再起動で二重送信・二重署名なし |
| G. 後続確認 | palw_gc2.rs、palw_state_v2/moe3_award/gc2_confirmation.rs、GC2サービス | weight1の実6 Work・2 anchorを通常生成し、循環なしで集計 |
| H. 絶対6h lease | palw_tb1/winner_clock.rs、palw_gc2/registration.rs、palw_state_v2/gc2_certification.rs | C1で延長しない新契約。clock basis、t0、固定終端を保存 |
| I. 有限Courtと市場 | palw_state_v2/qf1_terminal_court.rs、bmr1.rs、moe3_awardの期限/市場処理 | ClosedUnresolved等のcompact終端、署名済み会計、payload pinと負債pinの分離 |
| J. 参照・物理GC | SOURCE_META/共有資料/prefix、misaka/apps/cli/src/court_archive.rs、paid_submission/trace_cache.rs | 最終参照確認、hot/cold/tempの期限回収、実占有の報告、GC途中crash復旧 |
| K. RPC/保存/IBD | consensus/src/consensus/mod.rs、既存state codec/undo/checkpoint importer | 版付きrelease receipt、clock/lease/terminal roots、深い復元の停止、非巻戻しjournal |
| L. 観測と受入 | 既存RPC/運用observer・検証driver | 秒単位のstage・最大gap・bytes・失敗理由。observerが合意判定を代行しない |

型変更はserde/Borsh、hash domain、length検査、DB schema、undo、RPC、CLI、snapshotの互換表を作って同時に更新する。新規署名はML-DSA-87を使い、秘密鍵やshareを観測ログへ出さない。

初期実装で選出役務が故障した場合の600秒成功保証は置かない。元の独立1席G14と必要quorumを維持し、失敗周期を記録する。1役務停止時にも600秒を保証する拡張を採るなら、事前固定の代替順、同じ仕事の権利、独立性、追加GPU/資料、切替時間を全予算へ入れた別profile審査を必要とする。timeoutでquorumを下げたり、後から都合のよいPanelを選ばない。

## 13. 正規RFCへの反映先

| 既存文書 | 反映する規範 |
|---|---|
| RFC-0004 | 事前target=maxの新profile、正規Ticket・有限受付 |
| RFC-0006 | ROLEと実行roundの分離、独立秘密、freeze/publication/journal |
| RFC-0008 | 独立G14・完全再実行と180秒classの資源条件 |
| RFC-0009 | native FinalとCourtの別期限、有限未成功終端 |
| RFC-0010 | 資料lease、最遅供給・再実行、共有blob、全copyの容量 |
| RFC-0011 | G14後の独立Gate C順序と連続roundへの接続 |
| RFC-0012 | 版付きの期限・責任・失敗会計と既契約保存 |
| RFC-0013 | 事前最大報酬予約、共通発行上限、全適格化の経済影響 |
| RFC-0014 | 540秒内部cadence、600秒最大gap、共通carrier、全資源予約 |
| RFC-0015 | Final/award/GC2/成熟/POSITIONの分離、確認Work自動継続 |
| RFC-0016 | locked coinbase・役務権・市場期限・実burnと未発行取消の区別 |
| RFC-0018 | 6時間GC、compact状態、checkpoint、停止/reorg/IBD |
| RFC-0019・0020 | 当該版のtest vectors、計測仕様、配備・復旧条件に必要な箇所 |

既存RFC-0014にあるMWA1の「600秒台帳frontier目標」と、本書の「TicketからFinal・Final間隔600秒」を明確に区別する。MWA1全体を自動採択したことにしない。採否理由・代替案は対応する既存ADRへ記録する。

## 14. 計測仕様

全イベントについて、network/profile/full commit、cycle、ROLE、WorkKey、AttemptContextKey、source anchor、実carrier、receipt hash、C時計、独立壁時計、観測者を記録する。NTP等の時計補正とmonotonic時刻を併記し、壁時計の巻戻しで結果を短く見せない。

必須指標は次のとおり。

| 指標 | 合格条件 |
|---|---|
| work cycle開始 | 540秒周期、欠落・後ろ倒しを個別検出 |
| Original/Ticket受理 | 各cycleの指定窓、正規仕事・target・一回性が成立 |
| Ticket最大間隔 | 全隣接組で壁時計600秒以下 |
| native Final遅延 | 全仕事で開始/実EXEC/Ticket各起点を保存し、要求600秒以内 |
| Final最大間隔 | 全隣接組で壁時計600秒以下 |
| clock observation error | 全対象イベントで±15秒以内 |
| G14 | 正規独立選出・完全再実行の実receipt。承認だけでFinal加算しない |
| 後続GC2・確認 | selected C1、実weight、award含有anchor、Work/Attemptの別identity |
| 保持 | oldest managed payload age≤6h。起点の後付け更新なし |
| disk | 論理予約、役割別実copies、hot/cold/temp、snapshot/compactionを上限内で循環 |
| 失敗 | cycle単位の理由と未成功終端を残す。後の成功で穴埋めしない |
| 経済 | Final・AwardLocked・C1・成熟・marketFilled・POSITIONを別々に集計 |

起動時の準備時間も別計測する。モデル・信頼起点・役務資金が揃った通常再開では、current+2準備を最大2 cycle（18分）の設計予算で行い、readyとなった固定開始から最初のFinalは最大9分の壁時計予算とする。合計最大27分の起動予算と、定常600秒上限を混同しない。この起動予算も未測定であり、ready表示の時点を遅らせて隠してはならない。

最初のモデル取得・genesis/外部checkpointからの同期は別のbootstrapとして開始・終了・所要時間を明示する。通常運転へ入った後、各cycleを「初期化中」に戻してSLO測定から除外しない。

## 15. 受入試験

### 15.1 出荷条件

| Gate | 必須の試験と合否 |
|---|---|
| G1：決定性・互換 | 新旧wire/署名/target端点、purpose/round衝突、DAA/秒混同、future/過去timestamp、4台同一導出 |
| G1b：搬送・GC2整合 | 決定的carrierの権限/一回性/anti-spamと、9.5の全consumer遷移を確定。未定義箇所が1つでもあれば公開不合格 |
| G2：native成功 | 正規入力から推論・Original・独立G14・実native Final・awardを実台帳で確認。各receiptとstate rowを結ぶ |
| G3：通常時計24h | warmup後24hで160 internal cycle、160正規Ticket/Final、全隣接gap≤600秒、欠落0。開始/終了境界も追加観測 |
| G4：通常時計72h | 480 cycleを連続運転。最大job、予約済みCourt/GC2、GC、ROLE更新を重ねても上限内。平均/P95の合格で置換しない |
| G5：成熟連続性 | 実6確認Work以上・2 anchor以上を供給。対象awardの後であることをnativeに確認し、複数Claimの成熟・POSITIONまで継続 |
| G6：6h容量 | 6時間境界を複数回またぎ、40件+境界/準備の上限に収束。hotだけでなくcold/temps/占有blocksを回収 |
| G7：最遅Court | 最終申立、最大資料、最大役務を期限直前に配置。全同時予約下でcase/市場/release/物理GCまで収まる |
| G8：未成功会計 | 当選仕事なし、worker停止、G14停止、不正計算、share不足、資料欠落、資金不足、disk満杯、包含遅延を個別に注入 |
| G9：保存・復旧 | GC各段階のcrash、restart、reorg、期限跨ぎ、pruned/archival読取り、新checkpoint、旧checkpoint拒否、journal非巻戻し |
| G10：配備 | 対象Mac/Linuxの同一full commitとdigestで回帰・台帳再生・更新/復旧。新profileの発効前後を確認 |

G8は「故障時も常に成功Final」ではなく、偽Final・timeout slash・無限保管・二重払を起こさず、失敗を正しく記録することが合格条件である。故障注入区間は事前に宣言し、通常時計の欠落を後からその区間へ移さない。

### 15.2 特に拒否すべきケース

- 公開済みseedから次seedを導く、別cycleのshare/署名を流用する。
- EXEC公開後の登録差替え、PANEL公開後の候補入替え、落選後のtarget変更。
- 同じ仕事を複製して確認量6を作る、対象awardを含まないanchorを加算する。
- 未検証Gate CをG14やFinalと混同する。後続認証の成熟待ちを新たな循環へつなぐ。
- 新targetに旧difficultyの重み2を与える。
- 遅いC1/Final、再起動、別参照追加で6時間期限を延ばす。
- 未決市場・負債の存在だけで生TRACEを永久pinする。
- 期限だけで正しい/不正と判定する。ローカルGC完了を合意receiptとして採用する。
- 再編後に削除済みrawを存在する前提で状態を進める。
- 旧契約の資料や署名journalを新しい6h掃除へ巻き込む。
- 1台のGPUや同じ物理ファイルを複数の独立資源として予約する。

100倍時計の隔離試験は境界・再編・反復の探索に利用できるが、G3/G4/G6/G7の通常時計試験の代替にしない。

## 16. 実装順序と移行

### Phase A：仕様・数値の固定

本書のround/clock/target/期限/会計を既存RFCへ統合し、新profileの正式ID、hash domain、最大Job class、資源上限、bootstrap手続き、発効境界を具体的な採択表へ記入する。空欄のまま公開版に選択させない。

通常機材で単一の正規推論・完全再実行・TRACE処理・ML-DSA検査・包含を測り、180秒・30秒・clock偏差の予算が成立するclassを選ぶ。旧候補の122秒等から現候補の最悪値を推定しない。

### Phase B：最小の連続経路

B〜Fの実装で、独立EXEC/PANELの連続round、通常carrier、正規Ticket、native Finalの連続性を確立する。短い機能ドリルで決定性と失敗状態を確認し、旧世代スクリプトの手動操作を必要としないnative経路へ収束させる。

### Phase C：Court・後続確認・全容量

G〜Kを実装し、GC2の後段と新しいCourt/市場終端、物理GC、checkpoint/復旧を接続する。Finalだけを早くして、資料・資金が無限に積み上がる状態では出荷しない。

### Phase D：通常時計の証明

G1/G2を満たした同一候補で24h・72hを実行し、各cycleの生イベント、capacity report、ディスク時系列、失敗0の根拠を保存する。共通hashと集計手順を4台で再現し、Linuxで同じ版の再生・復旧を終える。

### Phase E：発効

新規登録だけに適用するactivationを選択する。既存署名済み契約は元のreader、期限、Bond、資料義務で終了させる。旧契約分と新規の40件分を同時に収容できない時期は、新profileを開始しない。

公開Fenceは上のgateを満たすまで開かない。本書作成はFence採択・署名・資金使用の実行ではない。

障害時は新規受付を止め、既受理義務と署名journalを維持する。新schemaのstateを旧binaryへ無理に渡さず、同じstate版を読める修正版か採択済みcheckpointで復帰する。巻戻しで契約や曝露済み秘密を無かったことにするrollbackを禁止する。

## 17. 代替案と不採用理由

| 案 | 評価 |
|---|---|
| DAA strideだけ340→5 | 実時間、marker容量、VSS・再実行、blueとDAAの独立性を解決しない |
| D=2で試行数を増やす | 当選確率は上がるが有限回の空振りは残る。無制限再試行は資源上限を破る |
| 乱数を前seedのhashで連鎖 | 次のseedが予測可能になるため採らない |
| G14/Courtを省略してFinal | 正しさ・反証条件を失うため採らない |
| 厳密600秒開始・1件だけ | jitterにより実成功間隔が600秒を超える。600±δの別要件なら可能だが主案としない |
| 固定600秒round・2正規仕事 | 主案の代替として可能。別仕事2件を事前予約し、Finalを異なる窓へ置く。計算と資料在庫は最大2倍 |
| 内部540秒・1正規仕事 | 本書の主案。指定公開窓と±15秒条件で最大600秒を示せ、定常件数増は約11.1% |
| 未決Courtだけ無期限保持 | 利用者の6時間上限を満たさない |
| 6時間でrawだけrm | 未決義務、旧契約、reorg/IBD、cold copyを壊すため採らない |
| cold/外部archiveへ無期限移動 | 容量負担の移転になる。管理対象全体の6時間回収と表示しない |

固定600秒roundが業務上不可欠な場合の代替は、2つの別の正規仕事を先に予約し、各推論・再実行150秒以内、Final Aの包含窓[450,480]、Bの包含窓[570,600]とする案である。最大跨round間隔は510秒で時計・通信余裕を取れるが、6時間の定常在庫は72件へ増える。報酬総額は元の予算内で分ける。この案は主案へ混在させず、別capacity reportを必要とする。

## 18. 採択判断と未実施事項

本RFCは、現在の数値を短く書き換える提案ではなく、**周期・当選規則・実資源・有限Courtを一体で版管理する実装変更**である。

設計上の600秒上限式、在庫量、時間配分は本書で定義した。一方、次は今回実証していない。

1. 対象機材が最大jobを180秒で正規推論・完全再実行できること。
2. 共通carrierが全Court/GC2を含む負荷下で各30秒包含を達成すること。
3. 選択枝時計と独立観測の偏差を±15秒に維持できること。
4. 最遅Court・会計・復元保全が5時間50分までに終わり、全管理copyが6時間以内に回収できること。
5. 未終端資料を期限回収した後の停止・checkpoint復帰が、旧権利・会計・署名一回性を保つこと。
6. 新targetと発行枠の経済・攻撃コスト評価、長期通常時計試験。
7. 本案を実装した同一Mac/Linux候補の回帰と台帳検証。
8. 無空振りの新carrier profileと、ClosedUnresolved後の全GC2 consumerの遷移規範・安全性。ここは性能測定だけでは解決せず、追加の合意設計が必要な公開blockerである。

これらを満たせない機材・Job・ネットワーク設定は、10分profile未合格と判定する。要求600秒を緩めたり、Court資料を無期限に残して達成扱いにしない。修正は最大Job、配備資源、予約方法、正規圧縮、搬送実装の側で行う。

今回実施したのはRemote Desktop Commanderによる調査、数式・容量の検算、RFC文書作成である。新しいRust実装・負荷試験・ノード停止・時計操作・署名・資金移動は行っていない。

## 付録A. 一次根拠と再現用ファイル

固定source root：

~~~text
LLM-chain @ bc45dc21e16bc110792a96fb3c28e9d124d7dcfa
~~~

以下のS番号は同root配下の相対パス。正確な読取時刻、絶対パス、SHA256、主要抜粋は元のRFC配布パッケージのRFC-600s-Final-Court6h-evidence.jsonに保存した。動くPLANSと保存済み記録は、それぞれ取得時点のhashで区別する。

| ID | ファイル・該当箇所 | 根拠 |
|---|---|---|
| S01 | docs/PRINCIPLES.md、AGENTS.md、docs/AGENTS.md、AGENTS_PALW_ADDENDUM.md | RFC/ADR構成、独立再実行、署名、既存義務、有限資源の制約 |
| S02 | consensus/core/src/palw_tb1/qualification.rs 666–685、publication.rs 595–611、release_batch_carrier.rs 349–360、freeze.rs 15–27/50–68 | 世代・purpose ordinalとround識別の実装 |
| S03 | docs/rfc/0014-exec-schedule-and-capacity.md 66–103/191–237、consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule.rs 15–80 | 未採用clock、1 BPS目標、既存共有予約と保護枠 |
| S04 | docs/rfc/0004-fow1-execution-and-ticket.md、consensus/core/src/palw_tb1/exec_registration.rs 240–260、palw_gc2.rs 198–214 | 事前target、max target、work weight=1 |
| S05 | consensus/core/src/palw_state_v2/qf1_terminal_court.rs 955–993、palw_tb1/qf1_work_carrier.rs、consensus/src/pipeline/virtual_processor/utxo_validation.rs | post-Final契約経路とnative Finalの条件 |
| S06 | docs/rfc/0015-dag-blocks-and-settlement.md 255–271/303–335、consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation.rs | weight・別EXEC・award含有・経済成熟 |
| S07 | consensus/core/src/palw_tb1/winner_clock.rs 48–99、palw_state_v2/gc2_certification.rs 226–264、palw_gc2/registration.rs 42–73、palw_state_v2/qf1_terminal_court.rs 3090–3140 | 元期限延長、C1時計、未採択6h、未決award pin |
| S08 | misaka/apps/cli/src/court_archive.rs 314–332、PUBLIC_RELEASE_REMAINING.ja.md 43–55 | hotだけの現GC、実TRACE・論理予約・再実行容量 |
| S09 | docs/rfc/0018-storage-pruning-and-ibd.md 124–168 | checkpointの信頼境界、journal、shared refs、物理GC |
| S10 | docs/rfc/0016-position-market-and-rewards.md 181–230 | source policy別の会計、期限後burn、未発行取消、成熟・役務権の保存 |
| S11 | docs/rfc/0011-gate-c-and-consensus-credit.md 125–149/304–315/365–373 | 独立Gate Cの順序・席・再実行予約、native Final attempt行 |
| S12 | consensus/core/src/pow_layer0.rs 368–383/437–450、consensus/pow/src/lib.rs 609–637、consensus/src/consensus/exec_carrier.rs 172–228 | 現ROUND/heartbeatの有限PoW、permit追加検証とPoW免除の不在 |

E番号の参照先（運用記録は保存先の相対パス）：

~~~text
E01
default-schedule-execution/gen5-default/four-native-review.json

E02
plan6-native-validation/regression-summary-20261209T085953Z.json

E03
plan6-linux-preflight.LVNfgU/default-bc45dc21e16b/canonical-current-status.json

E04
R13作業ツリーの PLANS.md
読取時の主な範囲：3138–3149、3240–3288

E05
plan6-held-fleet/gen5-maturity-and-follow-on-work-review.md
~~~

## 付録B. 合意スキーマの必須項目

新規契約の正規符号化には少なくとも次を含める。

~~~text
profile_version, network, profile_hash, activation
clock_basis, origin, cycle_period, cycle_sequence
role_assignment, role_epoch, exec_round_ref, panel_round_ref
work_key, attempt_context, canonical_input_commitment, target
source_anchor, stage_calendar_commitment, funding_reservation
ticket_window, final_window, maximum_job_class
court_notice_end_rule, court_hard_end, market_terminal_end
payload_lease_start, payload_expire, release_witness_end
resource_vector, physical_inventory_policy, failure_disposition
issuer_and_owner_keys, mandatory_signatures
~~~

PayloadReleaseReceiptには、claim、profile、元lease、閉鎖Court/市場/会計、全参照、terminal reason、release可能なpayload一覧、compact義務root、復元境界を含める。経済的な解除とheavy payloadの解除は別fieldで返す。

各保存者のGcReceiptには、元receipt hash、inventory hash、削除対象、削除・compaction時刻、実占有のbefore/after、残ったpin理由を記録する。これは可用性監査用の記録であり、ローカルreceiptだけで合意を変更する権威を与えない。

## 付録C. 算術確認項目

~~~text
final_gap_max = 540 + (510 - 480) + 2*15 = 600 sec
ticket_gap_max = 540 + (240 - 210) + 2*15 = 600 sec
start_to_final_wall_max = 510 + 2*15 = 540 sec
physical_gc_wall_max = 21570 + 2*15 = 21600 sec

cycles_per_24h = 86400 / 540 = 160
cycles_per_72h = 259200 / 540 = 480
steady_payload_cycles = 21600 / 540 = 40
six_confirmation_work_supply = 6 * 540 = 3240 sec = 54 min

latest_notice_for_main_profile = 510 + 14430 = 14940 sec
minimum_notice_wall_window = 14430 - 2*15 = 14400 sec
case_budget_after_latest_notice = 19800 - 14940 = 4860 sec
post_case_to_release_budget = 21000 - 19800 = 1200 sec
gc_budget_without_clock_error = 21570 - 21000 = 570 sec
~~~

平均値ではなく各イベントの上界に基づく式である。式の成立と、実装・実機が各上界を満たすことは別に検証する。
