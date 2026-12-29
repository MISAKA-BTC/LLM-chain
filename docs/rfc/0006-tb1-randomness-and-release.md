# RFC-0006 — TB1：用途別乱数・公開・復元

- 文書日付：2026-12-03（Asia/Tokyo）
- 文書区分：**ADOPTED_DESIGN_NOT_ACTIVATED**。TB1の用途別秘密・suite・freeze・公開規則を維持する。
- 判断理由：[ADR-0006](../adr/0006-threshold-randomness-and-custody.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

**2026-12-30 設計採択・未発効**　[抽選前の就任準備と予備順位](#role-candidate-intent)、[前任3席の条件付き引継ぎ](#conditional-handover)、[通常の認証が尽きた場合の独立復旧](#independent-recovery)を新規契約に限って採択した。公開T12の既存契約、発効点、未決義務を変更しない。[判断理由](../adr/0006-threshold-randomness-and-custody.md#tb1-succession)

## 1. 故障モデルと閾値

MUST、MUST NOTは本RFCを使用する新profileの要件である。

\[
n=3f+1,\qquad t=f+1,\qquad q=n-f=2f+1.
\]

| 記号 | 意味 |
| --- | --- |
| n | round前に固定した保持者slot数 |
| f | 悪意・秘密漏洩・停止を含む故障slotの総予算 |
| t | 正しいshareから秘密を私的に復元できる閾値 |
| q | 公開certificateに必要な、同一多項式上の相異なる署名付き点数 |
| Q | 完全VSSが準備完了したdealerの固定集合。`|Q| >= q` |

`t`と`q`を混同しない。q件の公開証拠が揃うより前に、f個の悪意shareと最初の一つの正直shareで秘密が復元され得る。fault budget fとは別に、無制限の正直offlineを許さない。同一運営者の複数slotは全て故障予算へ数える。

添付参照例は `n=7,f=2,t=3,q=5`。容量候補例 `n=64,f=21,t=22,q=43` は本番parameterの決定ではない。基礎論証は静的腐敗集合を対象とし、量子・適応/mobile侵害・並行session・nativeへの合成は別の検証義務とする。秘密保護期間の累積侵害を、瞬間的なf以下という観測で代替しない。

完全VSS、独立した正直entropy、PQ署名・秘匿channel、hash、native stable broadcast、期限内包含、rosterの故障上限を明示した前提として置く。正直なLLM Panelが一人いるという条件から、TB1保持者のf上限は導けない。

## 2. Purposeと全consumerの対応

論理purposeは `EXEC`、`PANEL`、`SCHEDULE`、`ROLE`、`ADMISSION`、任意評価の `MODEL_AUDIT` とする。未知purposeは拒否する。各purpose／roundは**独立した秘密・多項式・VSS session・公開gate**を持つ。公開済みseedのdomain再hashを、新しい未来未知性の代用にしない。各purposeのwire tagとsuite版は有効化時に一度だけ固定する。

| consumer | 乱数・処理 | 最初の正直share公開前に固定する対象 | 新profileでの扱い |
| --- | --- | --- | --- |
| FOW1の実入力 | TB1 `EXEC` の `sigma_E` | 完全C、owner、全nonce候補、model/job/profile、target、会計、上限・原期限、EXEC/PANEL参照 | 必須。sと実token入力へ結合 |
| 選出Panel | TB1 `PANEL` の `sigma_P` | 署名済みOriginal、受理集合、pool、重み、DrawPolicyId、担当義務・原期限 | 必須。EXECと別秘密・後続gate |
| PositiveNonce・担当別局所challenge | 正規PANEL値からdomain分離した決定論的派生 | 元Originalと固定担当規則 | 別の未来乱数を主張しない。各actor/義務へ束縛 |
| 決定論的生成sampling | EXEC/sと登録済みPRNG規則からの派生 | 入力・生成profile、PRNG・消費順・丸め | 追加beacon不要。生成用Rとtrace Rootを混同しない |
| 採掘Ticket | 登録された実行依存Ticket式 | 入力・実行・出力・trace・targetの同一文脈 | 追加のTB1 Ticket purposeを設けない |
| FOW1の候補処理順 | 正規Ticketとslotによる固定順 | ready集合、cursor、全資源契約 | 独立ADMISSION抽選や二重Dを追加しない |
| seed順位を使う別の新受付control profile | TB1 `ADMISSION` の `sigma_A` | 候補集合、事前D、順位規則、容量・対象epoch | 当該profileが明示採択された場合だけ使用。未設定なら無効 |
| EXEC生成権schedule | TB1 `SCHEDULE` の `sigma_S` | 適格credit集合、予約、割当規則、未来slot範囲 | 未認証仕事からseedや権利を生成しない |
| 次epoch保持者roster | 前epoch保持者によるTB1 `ROLE` の `sigma_R` | 共通候補集合・既存担保の利用可能量、抽選規則、n/f、次suite/schedule | 自分のrosterを自分の未生成乱数で選ばない |
| negative、資料要求・応答、Court、取消・終端 | 新乱数を要求しない | 元claim、元予約、元期限 | TB1停止中も既受理救済を進める |
| 任意評価の実用評価入力 | 独立TB1 `MODEL_AUDIT` | 不変candidate/descriptor、suite、生成規則、予算、期限、test集合規則 | 非報酬用途。最初の正直share前に固定。採掘Ticketを生まない |
| 任意評価の再実行担当 | 別のTB1 `PANEL` | 非報酬評価の元提出物、pool、義務、原期限 | 評価提出後に固定。通常採掘PANELと別round |
| モデル安全停止 | 新乱数なし | 事前確定roster、MODEL_STOP権限、risk case | q署名の停止証明。TB1 share証明の代用や再利用を禁止 |

### 2.1 追加抽選を作らない境界

[RFC-0014 §6](0014-exec-schedule-and-capacity.md#6-受付難易度と資源制御)のFOW1受付順序 `(ticket, slot_id)` は維持する。RFC-0014の旧受付順位案のseed由来受付順位を、この同じFOW1経路へ追加してはならない。その旧順位機構を別の新control profileへ適用する場合だけ、`ADMISSION`としてTB1へ移す。これは採掘Ticketの第二抽選ではなく有限候補の処理順位であり、D合格・正当性・creditを単独で与えない。

旧SWC1の第三の `R_ticket`、Final後の旧receipt lottery、署名乱数・証明subsetの差からの再抽選は、新FOW1へ採用しない。AN1互換のTicketはRFC-0004の固定式、FOW1のTicketはRFC-0004の固定式に従う。`sigma_P`、`sigma_S`、`sigma_R`、`sigma_A`、MODEL_AUDITの値、停止証明又は可変proof bytesを、その式の追加saltへ入れてはならない。

### 2.2 Panel抽選policyとの分離

TB1は乱数源を定義する。Panel人数、stake加重、復元/非復元抽選、同一operator除外、予備担当は、freezeした `DrawPolicyId` が一意に決める。添付原稿の「重複なし抽選」を、既存の復元抽選を許す全profileへ暗黙適用しない。非復元方式を選ぶ新profileには、その母集団・重み・停止・人数条件を明記する。m枠をm人の独立主体とみなさず、一人の能動的な正直Panelという前提を別に評価する。

### 2.3 識別子と非循環性

```text
RoundRef = {
  chain_id, suite_id, role_epoch, purpose, logical_round,
  roster_root, schedule_id
}
VssSession = { RoundRef, dealer_slot }
Qualification = {
  RoundRef, ordered_dealer_slots, public_transcript_root,
  ready_records_root, resources_ref
}
FreezeRecord = {
  RoundRef, qual_root, stable_anchor, consumer_set_root,
  policy_roots, original_timing_plan
}
```

`consumer_set_root`は用途ごとに、登録集合、Original集合、credit集合、roster候補集合等を指す。poolや重み等の全policy rootを含め、別用途の同形recordへのすり替えを拒否する。Cには先に決まるRoundRefだけを入れ、Cをleafに含む閉鎖集合Root、QualRoot、将来seed、署名、slot結果を同じCへ戻す自己参照を作らない。

一つのRoundRefを一つの固定用途・一つのFreezeRecordに割り当てる。同じ秘密を複数のconsumer batchへ後付けしない。既知seedを見て新しいpool・target・候補を作る経路は拒否する。

モデル別ルール更新を適用する新profileでは、EXEC登録Cに正規選択したrule hash/世代・実行descriptor・選択根拠を束縛する。更新後のruleを既知のEXEC値に付け替えない。PANEL側も元claimのruleとPanel義務を公開前に固定し、未来のPANEL値を元Ticketへ戻さない。旧新契約の切替は[RFC-0007](0007-bft-model-admission.md)のcut・有限drainを検査する。

## 3. suiteとcanonical値

| 要素 | 採択した設計要件 |
| --- | --- |
| 有限体 | `p=2^521−1`。66byte big-endian、`0 <= value < p` |
| 座標 | roster slotに対応する相異なる非0 field値。indexと鍵をnativeが固定 |
| 秘密・係数 | 理想モデルでは独立一様。実装では適切なentropyでseedしたCSPRNGとrejection sampling |
| VSS | Asharov–Lindell ECCC TR11-036 revision5 §5 Protocol5.6の完全手順 |
| 認証 | ML-DSA-87（検証鍵2,592 B、署名4,627 B）。鍵登録・所有証明・context・正規符号化を検査 |
| 私信 | ML-KEM-768、認証・鍵確認・用途別sessionを組み合わせたchannelとAES-256-GCM |
| context/commitment hash | SHA3-512、64byte |
| seed | SHAKE256、32byte |

ML-KEM単独を認証channel、ML-DSA単独をVSSとして扱わない。KDF、認証handshake、鍵確認、AEAD nonce/counterの永続化と再起動、送受信方向・sequence、標準訂正、wire vectors、資源上限を固定し実装検証するまで有効化しない。rejection samplingは剰余偏りを除くが低entropyを高entropyへ変えない。

認証の実suiteは `misaka/palw/tb1-channel` とnativeのML-DSA-87に一致させる。旧表の65表記は修正するが、実装で固定された87のwire長、署名context、message domain、鍵identityを変更しない。nativeの通常検証とTB1 holderの認証は同じportable検証backendを用い、署名者を別CPU/backendで認識し直す経路を作らない。

private channelはrecordごと・再試行ごとに新しいephemeral KEM材料を生成し、送受信者、用途、round、record digestを認証transcriptへ束縛する。非canonical KEM公開鍵は署名済みでも拒否し、fresh encapsulationに対するreceiver confirmationが成立する前に秘密payloadを送らない。一つのderived AEAD keyで固定nonceを再利用するsession拡張や、過去confirmationによる継続を認めない。これらの実装検査を§11.2の合成評価の代わりにしない。

TB1の64byte context digest、32byte seed、既存64byte native beaconは異なる型である。旧値の先頭32byteへの切詰め、暗黙padding、旧codecへの詰替えを禁止する。既存attempt IDの幅は当該実行profileに従い、新しいBeaconRefを含む正規codecとして版付けする。

固定長unsigned integer、長さ付きbyte列、tag付きrecord、規定順序vectorを使う。float、boolの整数扱い、数値文字列、重複/逆順index、範囲外値、末尾byte、無制限vectorを拒否する。`authenticated=true`、`stable=true`や渡されたroot属性を根拠にせず、実bytesとnative記録から検査する。

## 4. membership、ROLE、bootstrap

### 共通参加者のTB1役務（採択済み・公開有効化前）

以下は共通方式の基準規則。新版では[§4.1](#role-candidate-intent)が候補集合、選出と欠員処理を、[§9.7–9.8](#conditional-handover)が認証の順序と復旧条件を改定する。専用Bond・専任登録を設けない。

新規epochの母集団は、同じ安定した台帳状態で既存Bondを保有する全operatorのうち、元本・所有鍵・役務適格性・拘束余力を確認できた集合とする。TB1専任Holderへの加入、TB1専用Bond・leaseの新設を選出条件から除く。§4.1の適用前は担当希望の申告を求めない。本文のholderは当該roundのshareを保持する選出席を表す。

testnet-12 の初回再始動を設定する際は、共通役務への移行境界を初回再始動と同じ DAA またはそれ以前に置く。両境界を fork schedule で識別する。これにより初回再始動が有効な期間に専任 Holder の新規 lease・専用後継計画の受付窓が開くことを防ぐ。既存 lease の終端と既発生の責任には元の条件を適用する。

Nodeは候補の資格、共通参加者の識別子、役務期間を覆う既存担保の未拘束額、既存参加者の認証済み所有者鍵、既存の役務と容量を選択枝で検査する。複数役割を兼ねる同一参加者は一候補とし、同じ元本を二つの義務に充当しない。候補集合・選出規則・用途・有効期間をROLE公開前に固定する。必要席数を確保できなければ当該新規roundの開始を保留する。

TB1HCR01の候補判定では、genesisの正規登録にBond所有鍵と別のoperator鍵がある場合、同じoutpoint・所有鍵・operator IDを選択台帳と登録原本で照合する。役務鍵を認可する署名は元のBond所有鍵で検査し、候補の重複排除には登録済みoperator IDを使う。この照合後も未使用UTXO、担保余力、凍結と役務適格性を確認する。

ROLEで選出された時点で共通役務台帳に当該roundの義務が発生する。担当はVSS、認証されたshare配布・受領、Ready、所定のrelease、証拠とjournalの保持を元期限で履行する。Nodeは§5〜§8の公開VSS記録、署名、freezeと公開証明を検証する。役務失敗時は§9の未成功終端を使用し、処分は帰責可能な証拠、元の義務、対象担保を照合してRFC-0012の共通処理に渡す。同一違反の二重回収を拒否する。

新方式は対象networkで事前に固定した境界以後の新規契約に適用する。旧版のplan、署名、専用lease、未決義務には成立時の検証・期限・清算規則を保持する。§9.1の旧4席中3署名は初回失敗からの一回限りの復旧認可に限る。共通方式の初回後継計画は共通候補・既存担保を束縛する版付き本文を用いる。旧版の署名や専用lease IDを新規の共通役務契約として読み替えない。

新profileの次roster選出は、前epoch保持者が準備した**独立ROLE round**を使用する。次epochの共通候補集合・全順位規則・n/f・次suite/scheduleを、そのROLEの最初の正直share公開前にfreezeする。canonical順の候補とSHAKE streamから、固定policyに従う偏りを避けた抽選を行う。担保lot二重使用を拒否するが、実運営主体の集中は別に評価する。

添付TB1で許容した「前epoch PANEL値から次rosterを派生する方式」は、対象集合を同じ公開前に閉じた場合だけ成立する設計だった。本統合では用途と公開gateの混線を避けるため独立ROLEへ置換する。公開済みPANELからROLEの未来未知性を作るfallbackはない。この追加sessionのVSS・通信・保持・復元・容量・合成を評価する。

初回rosterは、明示したnative bootstrap設定で固定する。その集合の故障上限を外部前提として開示し、恒久的な特権validatorへ昇格させない。初回rosterを自身の未生成ROLEで選ばず、genesis定数をEXEC用の予測不能seedにしない。起動構成・fault仮定が未確定なら新TB1受理は無効のままとする。

辞退・不参加を見て別seedへ再選別しない。予備slotを設ける場合は全順位・義務・選択条件を同じfreezeに含め、別profileとして評価する。準備不成立は対応epochの新規受付停止へ接続する。未公開秘密を新rosterへ再共有して延命する方式は採らず、新roundに新秘密を準備する。

testnet-12の共通方式では、`TB1CRF01` は元ROLEのReady cut、次epochのsuite・schedule・役務開始/終了・証拠期限・一席の拘束額・候補上限を搬送する。Nodeは当該選択親から全候補を再導出し、受理したfreezeに候補、資格、期限を束縛する。本人が複数の適格なBondを持つ場合はcanonical outpoint順の先頭を用いる。現行のMiner配分、G14 roster所属、MAD2委員会所属はTB1候補の受付条件に含めない。役務を引き受けてもモデル採用への投票権は増えない。

`TB1CRA01` は同じReady cutと選択枝のrelease batchを参照する。Nodeはbatch公開前の選択親でfreezeの安定性を検査し、ROLE専用署名・閾値・多項式から元のseedを再構成する。選出4席の義務と共通担保の拘束を同じ台帳遷移で記録する。既存の役務や正規Courtに拘束中の元本は再度使えない。各種controlの通常の取引手数料とMass制限を適用する。

`TB1CHO01` は元のROLE roundと、その候補固定時にcommitした400 Bのscheduleを開示する。EXEC・PANEL・ROLE各128 Bにblue scoreとDAAの増分各8 Bを続ける。ROLEのpolicy欄はゼロで固定し、Nodeが次回の役務条件から実際のpolicyを導出する。4席の鍵束縛、旧3用途の公開期間終了、次計画の準備猶予を照合し、選択枝に次epochを記録する。増分・容量・期限の具体値は事前に認可したscheduleに従う。

共通役務の採掘roundでは、EXECとPANELの `schedule_id` が同じ役務assignmentを、`role_epoch` が初回復旧の世代番号または直前の担当世代に1を加えた値を指す。役務交代の際は世代番号をhandoverとともに台帳へ記録する。証明書を履歴から再検証するNodeはそのassignmentの当時の4鍵と両用途のjoint Readyを解決する。生成側は用途別の秘密shareと永続公開journalを使い、対象closeの安定、受付期限、全qualified dealerを確認してから公開する。旧ROLE専用journalに新しい採掘用途の既公開履歴を推定追加しない。

### testnet-12通常後継のROLE順位案（設計レビュー中・未有効化）

§4の全順位を相互運用できるようにするための提案。初回復旧の3/4署名は通常後継の選出には関与しない。以下の方式を採択するまでは、任意の64 BをROLEの実装済み順位policyとして扱わない。

- 初回の通常後継では4席、f=1とする案。上記の共通候補集合を使い、一参加者一候補とし、複数役割・担保額による重複加重を行わない。候補識別子のcanonical byte順を初期配列とする。
- 元ROLEのFreezeIdはRoundRef・QualRoot・安定anchorに加え、この完全な候補集合、順位規則、席数・f、次suiteと次scheduleを束縛する。次scheduleの事前固定部分に未選出のroster rootを含めない。安定化と用途別予約の検証を済ませた元ROLEの正規公開から32 Bのseedを取得する。
- SHAKE256への入力を ASCII `MISAKA/TB1/testnet12/ROLE/rank/v1`、元ROLEのRoundRef (64 B)、元ROLEのFreezeId (64 B)、元ROLEのseed (32 B) の連結とする。先頭から8 Bずつunsigned little-endian整数 x として一度だけ消費する。i=0から候補数−2まで、m=候補数−i、L=⌊2^64/m⌋×mを数学的整数で求め、x≥Lなら次の8 Bを読む。x<Lなら位置iとi+(x mod m)を交換する。m=1の段は入力を消費しない。この順序で全順位を保持する。 相互運用例としてRoundRefを0x01の64 B、FreezeIdを0x02の64 B、seedを0x03の32 Bとすると、先頭8 Bは `d82e2b1072cc929b`、整列済み9候補の最終順位は元位置で `[1,4,5,3,7,6,8,0,2]` となる。
- 集合を凍結する前にoperatorを一意化し、順位の先頭4席を固定する。担保lotや兼任する役割の追加による選出確率の増加を防ぐ。4席分の独立した適格候補と容量を確保できない場合は新規受付を保留する。辞退・容量不足で順位を引き直さない。
- 順位計算単独の照合値。RoundRefが0x01の64回、FreezeIdが0x02の64回、seedが0x00から0x1fの昇順で、初期配列を0〜7とすると、stream先頭8 Bは `abbe09515af4133e`、全順位は `[3,2,1,5,7,6,4,0]`。これは正規ROLE公開の実測値とは別のcodec照合用入力である。

<a id="role-candidate-intent"></a>
### 4.1 抽選前の就任準備と予備順位（2026-12-30 設計採択・未発効）

**適用単位**　新版の規則IDを元の役務契約に固定した世代に限る。対象は共通Bondを用いるTB1の4席。旧版の先頭4席、署名済みの鍵・日程・責任は元のまま検証する。§4の順位計算例、隔離版の定数、T12の事故専用条件を新たな公開値にしない。

1. **抽選前に本人が準備する。** 全適格者に同じ受付条件を公開する。所有者と運転者はnetwork・genesis、規則版、対象世代、ROLEの用途と回、operator、Bond、役務署名鍵・用途別通信鍵の拘束、就任可能期間、責任と繰上げ条件に同意し、鍵の所持を示す。支払者は別に用途・入力・手数料と累計上限を認可する。選択台帳で検証できる同意と、用途ごとに分けたML-DSA-87署名を要求する。申請は代理署名、秘密の公開、無制限の支出を許可しない。
2. **同じ集合を固定する。** 正規の安定した選択状態で、共通Bondの適格者と期限内の有効な引受記録の共通部分を求める。所有者、operator、鍵、未拘束額、現役・旧役務との競合を照合し、一運転者一候補とする。撤回は所定の締切前に選択受理されたものに限る。通信応答の順、管理者の名簿、ローカルの死活監視は使わない。
3. **一度のROLEで全順位を確定する。** 最初の正直shareの公開前に、候補と鍵の一覧、順位規則、正席数、予備の範囲・順序の導出法、各登録窓、欠員判定、優先順、義務と予約、終端を同じfreezeに拘束する。元の正規ROLE公開後、全ノードが同じ完全順位を導いて保存する。先頭4人を就任予定者、以後の対象者を予備とする。4人未満なら成立しない。順位を見て候補や予備枠を追加せず、別seedでやり直さない。
4. **就任前の欠員だけを補う。** 各登録窓は開始を含み終了を含まない。各席の本人による鍵登録・就任同意の選択受理をその窓の履歴で照合する。締切までに有効な登録のなかった席だけを欠員とする。複数なら席番号の昇順に、未使用の予備を順位の先頭から一人ずつ対応させる。繰上げ対象にも本人の新規登録、元の同意と資格・原資の再照合を要求する。期限内は任意に飛ばせない。遅着した元候補は復帰せず、予備または認証済みの時間・容量を使い切れば未成立で終える。履歴不明は欠員の証拠にならない。
5. **4席を確定する。** 正規の4登録が揃った時点で席順、鍵、担保、元順位、各欠員の根拠を固定する。新版では順位の決定と選出の確定を区別する。4席の確定時に選出義務と役務拘束を同時に記録する。開始取引の受理までは新規業務を行えない。準備期間の予約と責任も[既存の会計](0012-bonds-budgets-and-slashing.md#tb1-succession)で追跡する。固定後は離脱しても繰上げを再開しない。特にVSS開始後の構成変更、秘密の引継ぎ、同じJobの再抽選を禁止する。独立した新しい割当には新しいroundと秘密を用いる。

例として順位が A・B・C・D・E・F で C の登録だけが期限内に成立しなければ、E が元の第3席に進む。E が正規に登録すれば席順は A・B・E・D となる。F が先に応答しても E を飛ばせない。これは順位の例であり候補数の規定ではない。

## 5. 完全VSSの準備

各dealerは各purpose/roundについて独立した秘密 `z_d` と次数f以下の多項式 `P_d` を用い、`P_d(0)=z_d`として完全BGW VSSを実施する。悪意dealerの乱数まで一様独立とは仮定しない。

全messageをRoundRef、dealer、sender、recipient、phase、sequenceへ束縛する。配布、cross-check、complaint、原典が定める公開・訂正、整合判定、outputを省略してはならない。Shamir＋暗号化＋多数ACKへ置換しない。private資料の欠落と値不一致を区別し、欠落を0で埋めたり、正直者の全row/columnを便宜公開して回復したりしない。

原典の同期private channel/broadcastをnative phaseへどう写すかを明示する。署名だけで一貫したbroadcastを実装したとみなさず、正直者が同じphase受付集合・期限・終了記録を検査できることを要求する。非canonical/過大record拒否を原典のどのinvalid/missing分岐へ写すかも検証する。任意timeoutを挿入した版へ原典のprivacy定理を自動適用しない。

VSS終了時、正直holderはRoundRef、dealer、VSS終了までの公開transcript root、終了phase anchorに束縛したReadyへ署名する。そのrootへReady自身、QualRoot、FreezeRecordを含めない。q件の同一context Readyと規定のVSS終了判定を満たしたdealerをqualifiedとする。Ready多数は、Nodeが全私信の正しさを直接証明したという意味ではない。

準備期限までにqualifiedとなった**全dealer**を固定slot順でQへ含める。都合のよいsubsetを選ばない。`|Q| >= q`、Q・資料の可用性・全容量の固定を満たして初めてPREPAREDとなる。FOW1のユーザー仕事はEXEC/PANEL双方のPREPAREDと予約完了後に受理する。SCHEDULE/ROLE/ADMISSION/MODEL_AUDITは、それぞれのconsumer契約に必要なroundが準備できるまで当該用途を受理しない。任意評価はMODEL_AUDITと結果提出後のPANELの双方の計画・容量を事前予約する。

<a id="tb1-vss-resilience"></a>
### 5.1 役務間の資料交換と障害時の継続（2026-12-21 設計採択・公開未発効）

**目的**　遅い相手、未着の資料、再起動による待ちを、その資料に依存する仕事に限定する。EXEC・PANEL・ROLE の全割当に適用する。通信処理の順序は各席で異なってよい。受理集合、適格判定、原期限、公開順序、既存の責任は §3–§9 と当該割当の契約に従う。通信上の推定や BFT の代行で Ready を補えない。

#### 処理の分離と待ちの上限

| 段階 | 進めてよい条件 | 不成立時の処理 |
|---|---|---|
| 準備 | 選択枝上の割当、世代、用途、RoundRef、席、鍵の拘束、import 世代と元の窓を照合する。公開チャネル鍵の取得と保存、送信に必要な自席の資料検査を接続前に済ませる | 未着の dealer 行を必要とする送信だけを保留する。自席の必須資料欠落、保存済みと判明した行の消失、認証・形式異常を未着扱いしない |
| 選択 | 元の Blue と DAA の両方が開いている経路から準備済みの仕事を選ぶ。締切の早い用途を優先しつつ、他用途と復帰した相手に有限回で処理機会を戻す | 欠けた行を同一巡回内で繰り返し読まない。別の dealer、相手、用途を先に進める。新しい到着で保留を再評価する |
| 接続・受信 | 各席は有界な巡回で送信と受信の双方に機会を与える。自席の必要処理後に送信候補が無ければ、同じ巡回で受信できる。接続前後と転送前に選択状態を再確認する | 接続、ハンドシェイク、部分読取りには経過時間の上限を設ける。応答しない相手への再接続を一時的に抑え、健全な相手を先行させる。待ちに入っても受信と旧義務の処理を維持する |
| 保存・確認 | §3 の認証を満たし、同じ論理レコードの保存と耐久化を確認してから受領を通知する。重複は保存した原本と照合する | 切断・応答消失を成功とみなさない。同じ資料の再試行にも新しい通信セッションを使う。矛盾する資料の上書き、秘密の再生成、料金の重複予約を禁止する |
| 公開・引継ぎ | 選択履歴上の VSS 終了、同一文脈の Ready、資格、予約、必要な共同 Ready を検証する | 閉じた窓への遡及、次世代への票の持越し、タイムアウトだけを根拠にした処分を禁止する。未成立とした用途とその依存先を明示し、独立した役務と保存義務を継続する |

巡回は用途・相手・段階ごとの有限な状態で管理する。今の4席構成では、1席が1用途で交換する論理経路は他の3席について双方向の配布と4 dealer 分の相互照合で計30件となる。全件が集中する席も容量見積もりに含める。30件という数は運転診断に限る。初期実装では1巡回1接続を上限とし、既存の同時接続・メモリ・検証・保存予算内で待ちを減らす。無制限のタスク追加、一斉再送、停止時間分のまとめ実行をしない。

#### 受信記録と再送の扱い

1. 行の未着で複数の相互照合を開始できないとき、当該接続を開く権限のある席は、最初に保留した時点でその行の取得を1回だけ先行させる。接続方向と再試行の上限を守る。未着が続く場合は通常の巡回に戻る。
2. 受信側は認証後の保存直前と受領通知直前に選択状態を再確認する。新しい選択親が元の親の子孫であり、同じ割当、発効ブロック、import 世代を維持し、Blue と DAA の両方が元の範囲内なら継続できる。確認不能なら受領を通知しない。既に永続化した資料を取り消さず、同じ内容の再送と照合する。
3. 同一保管領域で暗号化済みの受信原本に別名を設ける場合、両方の名前を耐久化してから受領を通知する。片方だけを失った場合は残った原本を再認証する。異なる記録・認証失敗を正常な複製で隠さない。複数名を独立した証拠として数えない。同一領域の障害、両方の消失には独立した復元資料が必要になる。
4. Ready と訂正は署名の予約、署名開始、署名済み原本の保存、公開を区別する。再開時は文脈、座席、本文、順序、署名を照合し、未公開の原本も再利用する。署名済みか判定できないときは自動再署名を禁止する。自席の Ready は費用の予約、初回送出、再告知の前にも、同じ割当・用途・dealer・終了点に対応する秘密の保管記録を読み直す。欠損時は当該送出を保留する。

#### 中断、再開、判定の境界

- 再試行の間隔は端末の単調時計または巡回数で上限を設ける。相手別の失敗履歴は割当を越えて引き継がない。再起動後は永続記録、選択履歴、元の期限から作業を再構成する。揮発性の完了ビットを失っても原本を再利用する。未着か消失かを証拠から判断できない場合は未確認として保全する。
- tip・import 世代が変化したら古い観測からの新たな署名・提出を止め、割当と期限を再照合する。再編で失った受理と、既に生成した署名・曝露・支払の記録を区別する。受理の不明な取引を作り直さない。
- 4席のとき同じ dealer の同じ文脈に異なる3席の Ready と所定の終了判定が必要であり、適格 dealer も3件以上を要する。別 dealer・別 round の票を合計できない。例えば1組に2席だけなら適格数は0件。EXEC と PANEL を個別に照合し、片方の不足だけでも有償 Job の共同準備は不成立となる。
- [RFC-0020 §4.1](0020-devnet-release-and-migration.md#tb1-vss-trials) の同条件比較と障害試験を行う。実時間不足が判明した場合は新規の未署名計画を §9.2 に従い再審査する。選択済みの窓の延長、特定の席への例外承認は認めない。

## 6. Release gateと時間順序

### 6.1 EXECからPANELまで

有償計画のPREPAREDは、close安定性の選択親辺、freeze、share公開、release batch、certificateの用途受理、Minerの認証付き観測、規定実行、Original包含を依存順に検査する。独立holderのshare生成は並行できる。headerが親状態をcommitするprofileでは、certificateを収録したblockの処理後状態を認証する後継headerと、その観測後のOriginal候補を別の位置として数える。候補blueは元PANEL close未満を要する。登録とEXEC closeでも残余窓・既予約を再検査する。成立しないときのバッチ拒否は全予約を変更しない。

親状態を認証するMiner用の短時間freeze契約では、EXEC closeの後に既定の安定深度を満たす親、freeze carrier、release batch、certificate、認証用header、Originalの順で選択位置を必要とする。share交換は並列であり、holder数を位置数に加算しない。既存の3辺深度では最小OriginalはEXEC closeのblue + 8であり、これと等しいPANEL closeは受付不能である。この下界を満たしても将来のblue飛越・通信遅延・実行時間・既予約による不成立は残る。

新しい短時間freeze契約では、検査位置の同じheaderのblue・DAAを用いる。公開下限までのDAA差を各選択辺の最大DAA増分で割り、切り上げた辺数がfreeze収録までの下界となる。その位置からOriginalまでにさらに4辺を要する。安定深度の確保はDAA待ちと並行し得るので、両下界の大きい方が元PANEL close未満に収まることを要求する。DAAが停滞した場合の期限内供給は別途実績で確認する。

元assignmentのholderは受理済みcloseから元round・freeze・公開窓を復元する。世代交代またはOriginal失効の後も元の公開義務を履行する。公開区間は認証状態のDAA、Original締切は候補blueで判定する。

| 順序 | nativeで確定する事実 |
| --- | --- |
| A | EXEC/PANEL双方のPREPARED、roster/Q、TimingPlan、容量と担保 |
| B | 完全Cと全nonce候補、model/job/profile、target、会計、原期限、両RoundRef、登録集合を閉鎖 |
| C | Bのanchorの所定native安定性。初めてEXECの正直share放出を許す |
| D | EXEC certificateを検査しsigma_Eを受理。Minerが規定実行と署名済みOriginalを生成 |
| E | Original/ready集合、元claimの予約・受理集合、pool、重み、DrawPolicy、担当義務・原期限を閉鎖 |
| F | Eのanchorの所定native安定性。初めてPANELの正直share放出を許す |
| G | PANEL certificateからsigma_Pを受理し、固定対象についてPanelを選出 |
| H | 完全再実行、資料case、Court、成功又は未成功終端 |

登録・Originalが0件でも、所定のcanonical空集合と原scheduleを使う。空batchを理由に予定された公開を恣意的に省略しない。独立ROLEの進行を仕事件数へ依存させない。前段やnativeが不成立なら成功を捏造せず、元の未成功終端と明示回復へ進む。

#### 短時間公開profile案（EXEC・PANEL・ROLE、新規登録限定、未有効化）

共通役務のVSS・Ready・復元閾値を維持し、C・FおよびROLEの公開ゲートを以下に置き換える案とする。短縮の対象は対象集合を閉じてからの待機である。過去契約は登録時のprofileで再生し、既に期限切れのroundには適用しない。

1. 次の用途・roundごとに独立した秘密と通信、有限のVSS準備枠を先に予約する。選出済み同一rosterで準備できる範囲に限る。EXEC登録、PANEL当選候補、ROLE適格候補は従来どおり各closeで固定する。準備済みpoolから都合のよいroundを選べないよう、仕事・世代・用途から参照するroundを公開前に一意に固定する。
2. 深度候補は、同一選択枝上のcloseからselected-parent辺3本以上、blue差3以上、DAA差1以上の全条件とする。Holderは自ら再構成したnative状態で候補集合、QualRoot、round、元の期限・役務鍵を確認する。上限を超えた過去走査や壁時計での成功判定は行わない。
3. 共通4席中3席のML-DSA-87個別署名を必要とする。専用contextは `MISAKA/TB1/common-duty/short-freeze/v1`。本文はnetwork、profile ruleset、assignment（各64 B）、purpose（EXEC=0/PANEL=1/ROLE=2の1 B）、RoundRef、close block、FreezeId（各64 B）の順。FreezeIdは用途に固有の集合・qualification・policyを束縛する。証明は `TB1SFR01`、本文385 B、席番号1 Bと署名4627 Bの3行を席昇順に並べた計14,277 B。署名の選び方、署名値、証明の包含blockはseedに混ぜない。
4. 署名前に同一network・投入済み秘密セッション・用途で唯一の本文を耐久的にロックする。競合枝でも再利用不能な識別子とし、close・候補集合・署名鍵の差し替えで新規ロックを作れないことが必要。roster、鍵、秘密セッションの由来が枝間で変わる場合は別委員会にも同じ抽選権を与えない。先行役務と候補鍵の固定を証明できない状態からの短時間公開を停止する。並行署名、再起動、過去snapshotからのcustody再開について復元できない席は署名しない。
5. NodeとHolderが同じnative closeと深度で証明を検証し、選択枝に証明が受理された後に限り正直席はshareを送る。送出前に曝露journalを永続化する。証明の3署名は公開許可だけを表す。share復元閾値、VSS検証、DAG選択、Court裁定は元の規則に従う。
6. 同じcloseを保つ枝では同じ本文・同じ秘密だけを使用できる。closeが失われた場合は署名ロックと曝露履歴を保持し、別freezeへの再署名・再公開・既存Claimの移し替えを拒否する。新枝のNodeは孤立枝の秘密漏洩を推定できないため、履歴の不存在を受付条件に使わない。競合freezeの3署名を防ぐ保証には同一4席・故障1席以下・正直席の非巻戻しロックが必要。同じ試行権の再始動は禁止し、未成功終端後は事前固定された次の独立roundだけを使う。ROLE後継が確定できなければ新規受付を停止する。公開拒否は期限と元のDutyに従い証拠をCourtへ渡す。停止だけから悪意を推定しない。
7. 必要資源は証明3署名の検証・伝播・保存と、release・復元certificateを含めて既存の段階別Mass枠に予約する。元のCourt義務を維持する。公開採択前に、選択枝の再構成・二重署名防止、1席停止、期限切れ、漏洩後reorg、同じ試行権の再割当拒否、restart・pruned/archival IBDでの鍵と証明再生を試験する。

DAA 23,346時点の3区間（各64 selected-parent辺）では平均79.61〜82.49秒/辺。3辺×2用途の確認だけで7.96〜8.25分、証明包含に各1辺を加えると10.61〜11.00分。署名収集、別のshare・certificate搬送、LLM、Court、ROLEの所要時間は別途計上する。10分での公開完了は未実証。深度は運用候補であり、短距離reorg確率の上限を示すものではない。[観測窓](../evidence/palw/testnet12-common-tb1-clock-23346.json)

候補実装では、各世代の割当と4席の鍵登録が選択枝のpruning point以前にあることをHolderとNodeが確認する。この待機は同じ世代の3用途で共有する。独立ROLEで選んだ次世代には新しい割当と鍵登録がある。上記の約10分には、この世代準備を含めていない。DAA 23,346の観測lag 75,098 blueと同じ3区間の速度なら、新しい鍵登録からの待機だけで36,972〜37,549 DAA、約69.2〜71.7日と推定される。初回認可の署名前レビューでは、この準備待ちと各用途の元期限を照合する。推定は運用上の判断材料に限り、実際の選択枝上の祖先検査で公開を判定する。

短時間公開の容量表は既存の6次元・9段階の符号化を使用し、表の識別domainを `MISAKA/TB1/stage-capacity-policy/short-freeze/v1` とする。これにより復旧認可の署名本文が短時間公開用の表を識別できる。各用途のclose後、元のDAA公開窓内のcertificate段階（index 7）に3署名証明1件を同一ブロックに収録できる枠を予約する。標準の1入力・釣銭1出力では32,478 compute Mass・87,072 transient Mass、payloadは14,277 B。署名検証work、保存・再送、他役務との競合および実取引の総Massは別途照合する。

受理する候補ブロックの親状態からEXEC・PANELの元PREPARED、または当該ROLE freezeを解決し、署名本文を再構成する。受理ブロック自体も元のDAA窓内にあり、一つのroundに対する最初の有効な証明だけを保存する。保存行はroundをキーにして証明受理block、元close、FreezeIdを各64 B記録し、通常の台帳差分でundo/redoする。署名前のローカルロックはこの差分の対象外である。

#### 世代の短時間引継ぎ（設計採択・公開未有効化）

世代ごとの長期安定待機を外すため、以下の方式を採択する。変更単位は新しい公開profileの新規assignmentである。既存の短時間freeze証明は用途別closeを認証するもので、後継委員の認証には使えない。

- **初回**　失敗計画に固定した4公開鍵のうち3席が、一回限りの復旧本文の新版で後継4席の鍵資料のcommitmentも認可する。対象は順序付きのoperator・共通Bond outpoint・ML-DSA-87検証鍵・3用途のVSS通信鍵、元計画、後継計画、network/genesis、policy、世代と期限。鍵資料は署名前に用意する。鍵資料のcommitmentに、そのcommitmentから導出される新assignment IDを含めない。選出本人による現行の鍵登録と資金・資格検証は別途必要であり、Nodeは実際の登録と認可内容を照合する。旧形式で既に認可・消費した復旧を再実行しない。 TB1RCV03の収録時にも、収録ブロックのblue scoreから後継鍵4件を別々の選択子孫に収録できる最小の余裕を要求する。各用途の最初のVSS交換締切は収録blue score＋4より後とし、加算不能または締切到達なら一度限りの復旧を適用しない。
- **通常交代**　以下は個別の4席を認証する版である。条件付き計画の版は[§9.7](#conditional-handover)に従う。元の独立ROLEで確定した選出結果と、後継本人が登録した鍵資料を、直前の認証済み4席のうち3席が専用domainで認証する。本文には親の認証済み世代ID、ROLEの元round・freeze・公開結果、後継世代番号、選出順の4席・Bond・鍵資料、後継計画・容量policy・期限を固定する。Nodeは選択枝のROLE、資源予約、担保、鍵所有者の認証から本文を再構成する。署名値・席の部分集合・包含ブロックによって後継の識別子や乱数は変わらない。前任者には候補者の差し替え権を与えない。
- **分岐時の一意性**　各署名者は、初回なら固定bootstrapの一度限りの枠、通常なら認証済み親世代の唯一の後継枠をキーに、署名前に本文を永続ロックする。ロックのキーに後継候補・鍵・ROLE結果・枝のblock hashを入れない。旧profileでも同じ復旧枠を消費できる場合は、両profileで初回ロックを共有する。最初の異なる後継の直前には同じ親4席がいるので、3票同士の交差2席に少なくとも1正直席がいる条件下で、異なる後継への二重認証を防ぐ。この仮定は退任後にも適用する。過去鍵の累積侵害やjournalの巻戻しを許す環境ではこの保証は成立しない。
- **公開と復元**　選択枝で後継認証・鍵登録・元の準備とReadyを照合してから用途別closeを固定する。NodeとHolderは同一の親世代・後継ID・鍵資料へ到達した場合だけ§6.1の短時間公開を進める。reorgで同一内容を復元する場合も曝露記録は保持する。別内容しか復元できない場合は停止し、別ROLE結果による再抽選を認めない。pruned IBDでは台帳commitmentで認証された親世代・後継の対応と、未決役務の鍵・期限を復元する。ローカル署名者のjournalをノードsnapshotから再作成しない。
- **公開有効化前の条件**　前任者の引継ぎDutyを鍵登録・引継ぎ提出期限まで予約する。欠員・資料不足・reorg時の停止、過去鍵の保護期間、後継認証1件に含む3署名の検証と搬送・保存のMass、旧profileとの同一枠競合を確定する。両枝で異なる鍵を登録した場合、前任3席不足、旧版署名の再利用、退任後restart、pruned/archival IBDを対象試験に含める。準備・ROLE・VSSを含む世代交代時間を公開前に独立して実測する。

- **先行準備と停止後の回復**　現世代の終了前に元ROLE選出、後継本人の鍵登録、前任署名、証明収録を終えられる容量と各期限を計画に固定し、workerが選択枝の状態から自動で進める。前任の応答が一時的に不足した場合は、元の枠・元の本文・同じ後継についてのみ、元期限内に保全済みの署名を再取得し、追加復帰席と合わせて正規3署名を提出できる。再送は冪等とする。有効な3署名を入手できないままの期限切れ・永久鍵喪失では、新規受付を停止して既存責任を保全する。期限後の例外回復には別途明示採択する手続きが必要であり、定足数の引下げ、抽選のやり直し、旧初回認可の再使用を許可しない。
- **退任後**　公開鍵・認証済み本文と証明・非巻戻しjournalと署名ロック・未決責任を保全する。秘密署名鍵が必要なのは元の署名・再提出役務の期限までである。署名済み証明の再送や過去署名の検証には公開資料を使用する。未決役務が鍵を必要とする場合はその元期限まで保護し、すべての該当役務の終了後は秘密鍵を廃棄できる。証拠保管期間を秘密鍵の永久保存へ読み替えない。

新profileの初回carrierは `TB1RCV03`。元の1,452 B計画に席順の64 B鍵commitmentを4件連結し、専用domain `MISAKA/TB1/testnet12/common-duty-rebootstrap/v3` で署名する。初回ロックは従来の一回枠を共有する。各席のcommitmentはSHA3-512で、domain `MISAKA/TB1/successor-duty-keys/v1`、PALW network domain、席番号u8、operator、Bond outpoint、ML-DSA-87公開鍵、EXEC/PANEL/ROLE順の既存channel commitmentを結合する。後継がowner署名と鍵所持を示して元資料を開く。通常の `TB1HCR01` は事前固定の400 B schedule openingと、席番号順の異なる前任3署名を運ぶ（計14,292 B）。親世代の認証IDごとの先行記録と、実際の交代時の選択枝照合を別段階とする。既存の用途別close証明・VSS公開・元期限を引き継ぐ。

#### 通常交代の期限後に対する個別の回復案（未採択）

元の認証窓が閉じた後に、稼働ノードがローカルの不通時間や鍵喪失の自己申告から認可を生成する経路は設けない。期限前に正規の証明が台帳で受理済みなら、その履歴から通常の後継を復元する。署名済みファイルだけが残った場合は元期限内の受理を示せない。

**対象**　初回再始動後の世代で、元のROLE選出結果と後継4席の鍵登録が選択台帳から復元でき、前任証明の未受理のまま元期限を過ぎた場合に限る。応答不能という事実そのものを合意判定に使わない。ROLE未成立、選出席の鍵欠落、既受理の競合後継がある場合は、この案で席を補充できない。

**認可境界**　推奨案は、対象の事故を特定して別途採択するtestnet-12限定のプロトコル更新とする。更新の合意パラメータにgenesis、元の親世代とassignment、元ROLEのround・freeze・結果、選出順の4席と登録済み鍵commitment、旧計画・元期限、後継の新計画と容量policy、新たな有効化DAA・適用期限を固定する。採択者が再選出する余地を排し、各ノードは元台帳から導出した値との完全一致を必要とする。正規更新を採用したノードに限ってこの固定値が権限の根拠になる。常設の復旧鍵、MAD2への権限付与、前任3署名を取得したという記録は作らない。

**適用**　元計画は未成功終端のまま保持する。新計画は独立した世代・用途別round・新規VSS材料を使用し、元の試行・Claim・公開済みseed・未決Court・既存支払の条件を移さない。後継本人の役務適格性、担保・容量、既存責任との競合を適用時に再検証する。既存の親世代から後継への一意な消費枠を通常認証と共有し、例外の出典と旧計画・新計画の対応を台帳へ記録する。次の交代から通常ROLEと前任3/4認証に戻る。

**枝替えと停止**　元のROLE結果を固定した履歴についてnativeの長期安定条件を満たしてから一度限り適用する。この事故時の待機を通常のEXEC/PANEL公開へ持ち込まない。reorg後は同じ固定値と元の適用窓に対してだけ再評価する。曝露済み秘密のjournalは保持し、対象履歴が失われた枝では新規受付を停止する。restart、pruned/archival IBDでは更新パラメータと認証された元履歴・消費行から同じ状態を復元する。

本案が必要とする追加の信頼は個別のプロトコル更新の採択である。前任2席以上が永久に失われ、元の3署名も存在しない場合に、元の鍵だけから通常交代の認可を復元することはできない。具体的な事故・計画・適用境界の採択と公開有効化は、この設計案の判断から独立する。

### 6.2 SCHEDULE、ROLE、ADMISSION

- **SCHEDULE:** 未失効・未消費・未予約の適格credit集合、予約ID、割当policy、未来slot範囲を閉じ、安定化後にsigma_Sを公開する。割当を見て集合・区間を選び直さない。現在生成中のscheduleのpermitを、そのseedを運ぶcarrierの前提にしない。
- **ROLE:** §4の次roster候補とpolicyを、前epochの独立ROLE公開より前に固定・安定化する。次rosterが準備するEXEC/PANELは選出後の別sessionである。
- **ADMISSION:** seed順位を使用する別control profileについて、対象候補集合、target/D、順位policy、容量と原期限を閉じ、安定化後にsigma_Aを公開する。登録前か実行後かというstageをTimingPlanで固定し、未来の未生成Rootを仮置きしない。FOW1の既存 `(ticket,slot_id)` 順へは追加しない。

各用途の依存DAGをTimingPlanに固定する。未来のconsumer、未発行credit、まだ決まらないroster、自己生成中のseedへ循環依存する計画は拒否する。purposeを増やしたこと自体を容量確保やliveな実装と扱わない。

任意評価のMODEL_AUDITは候補・suiteのfreeze後に独立して公開し、その結果で非報酬testを実行する。評価提出物のfreeze後に別PANELを公開する。評価が自分の採掘権利又はその権利で生成するblockに依存しないcontrol経路を使う。停止・資料・反証の処理にはこの新しいbeacon待機を追加しない。

### 6.3 共通の予測不能性境界

**最初の正直share放出が境界**である。公式発表・certificate完成・Nodeの受理時刻ではない。holderは自分で認証したnative状態からfreezeと安定性を検査し、外部boolean、mempool受付、未安定block、ローカル時計を代用にしない。

Original受付期限は、EXEC certificateの正直者への最遅許容配信位置に、実行・送信・包含の予約時間を加えた位置より後に置く。PANEL releaseはOriginal閉鎖anchorの安定化後とする。公開開始後の先行受信・計算開始差や選出後DoSを、この乱数だけで排除したと説明しない。native停止時の壁時計経過を成功や確実な返金と同一視しない。

## 7. 公開shareとcertificate

```text
ShareRelease = {
  RoundRef, qual_root, freeze_id, holder_slot,
  [(dealer_slot, share_value) for dealer_slot in Q],
  owner_signature
}
DealerCertificate = {
  dealer_slot, coefficients[0..f], supporting_share_release_refs
}
BeaconCertificate = {
  RoundRef, qual_root, freeze_id, certificates_for_every_dealer_in_Q
}
```

holderは自分が保持するshare値へ署名する。最初に提示された候補多項式へ投票を固定する方式を採らない。誰でも公開資料からcertificateを組み立てられる。署名bytesを乱数出力へ含めない。

Nodeは各dealerについて次の全条件を直接検査する。

1. 認証native記録から解決したRoundRef、Q、FreezeRecord、release gate、原deadlineとの一致。
2. roster内の相異なるq人以上の有効署名、固定されたindex、同一context。
3. 正規なf+1係数、次数f以下、全支持点が同じ多項式に乗ること。
4. 固定Qの全dealerを一回ずつ含むこと。
5. 各資源上限、資料可用性、固定consumer、使用状態、同値再送との整合。

復元は誤り・欠落を扱うReed–Solomon等を用い、最初のt点を無条件に正解としない。Nodeには候補多項式とq点を渡せばよく、全subset探索を必須にしない。certificateは全私信の検証証明でもLLM計算のvalidity proofでもない。

## 8. 一意な出力

全dealerの `z_d=P_d(0)` を固定順に含める。

```text
sigma = SHAKE256(
  Enc("PALW-TB1/beacon", RoundRef, QualRoot, FreezeId,
      [(dealer_slot, z_d) for dealer_slot in Q]),
  32
)
```

署名、提出者、support subset、到着順、transport nonce、コメント、可変metadataを含めない。無応答dealerの除外、途中の部分Qによる出力、別roundへの付替えは禁止する。同じ正しい秘密列を別の証明で搬送しても同じseedになる。

EXEC/PANEL/SCHEDULE/ROLE/ADMISSIONの秘密材料を共有しない。同じseedからの公開後のdomain派生は、§2で認めた固定consumerの処理に限り、独立した未来乱数とは表示しない。hashだけで漏洩、適応攻撃、選択的停止が解消したとはしない。

## 9. 失敗・reorg・一回性

通常状態は `PLANNED → PREPARING → PREPARED → FROZEN → RELEASING → READY → CONSUMED`。失敗は `PREPARE_FAILED`、`BEACON_UNAVAILABLE`、`EXPOSED_ABORTED` の未成功終端とする。論理状態名であり、native enum値を無断割当しない。

定数、block/header hash、旧work-fold、旧seal-reveal、BLS、別suite/key/roundへの自動fallbackはない。同じslot/attemptを新seedへ無料移送しない。明示回復では新材料、新round、新登録、元の資金・責任の決済を区別し、旧claimを復活させない。

公開済み秘密はDB undoで未公開にならない。holderは曝露したRoundRef、QualRoot、FreezeId、share contextを耐久journalへ記録し、再起動/reorg後も別freezeへ公開しない。深いreorgでfreezeの安定性が破れた未完了attemptは停止し、既知seedを別対象へ使わない。cold importだけで非canonical fork上の秘密漏洩が存在しないと証明できたとはしない。復旧の停止範囲・曝露記録伝播・再開native条件が未設定なら再開を無効とする。

batch共有は固定consumer/slot単位で使用を記録する。最初のclaimがseedを使った時点でbatch全体を消費済みにしない。対象の全consumerが成功又は失敗で終端し、所定の保持状態へ移った後にroundを閉じる。消費対象の後付けは不可。

不正shareの処分は同一context/indexへの二重署名、又は成立したq点certificateの多項式と署名付きshareの不一致等の公開証拠に限定する。最初のt点や未成立候補多項式との不一致だけでslashしない。私的早期漏洩を常に検知できるとはせず、金銭罰を秘匿性の代替にしない。

### 9.1 testnet-12初回ROLE失敗からの回復（3/4の認可方針採択済み、未有効化）

対象はtestnet-12の次の旧計画に限る。

```text
d352aa5b91b37314bc090e4eae41d2e40c346a1223af980df986cd4cb5d5b5fa7393f018c7b0e4d6c87b5c05a80accc16da30b84abe4f15c85b18924b0e0999f
```

1. nativeが安定した親状態から、旧計画のEXEC/PANEL準備期限満了、初回ROLEによる後継の未成立、有効な通常後継の不在、当該復旧世代の未使用を確認する。旧計画は未成功終端として残す。既受理Claimの期限、反証、bond、精算を旧計画の文脈で継続する。
2. testnet-12では旧計画のcanonical rosterに固定された4席のML-DSA-87公開鍵へ、この一件の後継認可権だけを付与する。検証者は上記IDから計画bytesと順序付き鍵を再検証する。相異なる3席による同一本文への署名を要求する。これはshareの公開証明・モデル採用票とは別の権限である。MAD2 enrollmentのplan ID、roster、署名domainを保持する。
3. 署名する本文は版付きで、署名domain `MISAKA/TB1/testnet12/rebootstrap/v1`、genesis hash、ruleset、旧plan ID、復旧世代1、安定anchor、後継plan ID、後継round一覧のcommitment、有効化下限DAA、受付期限（exclusive）を束縛する。後継planはsuite、roster、purpose別round、VSS段階、freeze条件、blue位置、DAA両端とROLE計画を一意に束縛する。署名集合を計画IDに含めない。v1の署名本文は列挙順に genesis hash (64 B)、consensusParamsId (32 B)、旧plan ID (64 B)、世代 (u64 LE)、anchor・後継plan ID・round一覧commitment (各64 B)、下限DAA・期限DAA (各u64 LE) とし、全376 B。domainはML-DSAのcontext引数に渡す。席番号は旧plan内の0始まりで昇順。署名は席ごと4,627 B。後継plan・round一覧自体のcodec、署名vectorと有効化境界は実署名前に固定する。
4. 認可を台帳に一度だけ適用する。同じ世代で複数候補を署名しないよう各署名者は送信前に本文digestを永続化し、異なる本文を拒否する。認可後はその後継だけを準備できる。各purposeの秘密・多項式・VSS sessionを新規に生成し、旧seed・既存consumerを移さない。失敗は未成功終端とし、同じ認可で別候補やseedを選び直さない。
5. 次epochは§4の独立ROLEで選ぶ。通常運用では現epochのうちに次ROLEの候補・担保・suite・scheduleをfreezeし、control容量、実際のVSS各段の所要時間、stable inclusionの余裕を予約する。計画署名前に同一selected chainのblueとDAAを別々に測り、準備・EXEC・PANEL・ROLEが順に収まるかを見積もる。見積もりは包含保証ではない。通常後継を用意できなければ対応する新規受付を停止する。この復旧権を別世代に継承しない。それ以後の全停止からの回復には別の明示採択を要する。
6. restartでは台帳の世代・後継・消費状態とローカルの署名・曝露journalを照合する。reorgでは台帳の効果だけをundoし、曝露したroundを別freezeに再利用しない。IBDは認可本文、署名、安定anchor、旧状態、後継commitment、使用世代を再検証する。署名・曝露履歴を復元できないholderは役務を再開しない。
7. 有効化前に、認可の正常系、2署名、重複席、異なる本文・網・世代、期限両端、通常後継との競合、再利用、曝露後reorg、cold restart、IBDを照合する。合意状態に基づく拒否とholderローカルの停止を区別する。

新規の初回復旧は、後継4席の鍵を固定する `TB1RCV03` を使用する（§4、署名domainは `MISAKA/TB1/testnet12/common-duty-rebootstrap/v3`）。以下の2段落は旧共通役務形式 `TB1RCV02` の履歴解釈に適用する。

旧形式では、独立ROLEがまだ存在しない初回に限り、旧4席中3席以上が、共通候補集合から選んだ4組のoperator・既存Bondと計画を同じ本文で認可する。Nodeは元計画、初回世代の未使用、安定anchorと受付期限、4席の適格性・担保を選択枝で検査する。専用署名domainは `MISAKA/TB1/testnet12/common-duty-rebootstrap/v2` とし、次epoch以降は§4の独立ROLEへ移る。

`TB1RCV02` の署名本文のruleset（32 B）は、ASCII `MISAKA/TB1/testnet12/common-recovery-ruleset/v2`、基準consensusParamsId（32 B）、初回復旧の有効化DAA（u64 LE）、共通役務の有効化DAA（u64 LE）、§10の段階別容量policy ID（64 B）を順に連結したSHA3-256とする。基準consensusParamsIdは初回世代の容量profileとともに採択時に固定し、後の版が旧計画を再生する際も同じ値を使用する。署名者と台帳は採択済み構成から独立に再計算する。認可窓の開始は両方の有効化DAA以降とする。未設定の値に既定値を代入しない。

初回案の候補は読み取り専用の `tb1-common-candidates` で確認できる。指定した選択親、拘束額、候補上限で全候補を導出し、上限超過の場合は一覧を切り詰めずエラーを返す。未有効化時の試算にはその状態を表示する。

運用上、初回案は `scripts/drills/tb1_common_recovery_request.py --stage-policy <採択済み容量表> --review-out` で署名本文と公開manifestを含む確認資料にする。候補資格は選択枝の台帳と未使用Bondから再構成し、追加witnessの長さは0とする。TB1HCR01では `--successor-public-keys` に後継4席の公開鍵資料を席順で指定し、各席のoperator・Bond・鍵commitmentと署名対象digestを照合する。初回の署名本文・確認資料の作成時と署名集約時は、`--role-continuation TERMS_JSON SCHEDULE_BORSH` に初回ROLE freezeで開示する `CommonRoleTerms` と、そこにcommitした通常交代の `ScheduleOpening`（400 BのBorsh）を渡す。レビューは両方のcommitment、次世代の役務期間、EXEC/PANELの順序、次々世代へのstrideを照合する。有償採掘を再開するTB1HCR01の運用では、初回計画と通常交代の計画の双方でEXEC closeからPANEL closeまでのblue score差が8以上必要である。全用途に同じblue strideを加算するため、この差は次々世代にも引き継がれる。8は最速包含の構造上の下限であり、実推論や搬送待ちの所要時間は別途見込む。TB1HCR01の署名前レビューでは、現世代のROLE freezeから次世代の最初の交換締切までのblue score差も検査する。最速でも確認3辺、freeze証明・release batch・ROLE公開の3ブロック、後継鍵登録4ブロック、前任認証と世代切替の2ブロック、切替後の準備余裕2で合計14が必要となる。初回から通常交代への境界と、その後の反復境界の両方で検査する。DAA期限、署名収集、実際の収録余裕は個別に確認する。後日のROLE選出結果とその3署名は当該世代の選択台帳で確認する。各保有者は `--t12-sign-recovery ... common-authorize` で自ノードの選択枝と確認済み計画digestを照合する。集約者は元席の署名を検査して `--carrier-out` でcertificateを生成する。`--t12-fund-common-recovery` はcertificate・digest・手数料UTXOを再確認して取引JSONを出力する。実際の送信と有効化には各々の承認が必要である。

選出後の `TB1KEY02` は役務IDと席に、共通Bond所有者が認可した役務署名鍵とEXEC・PANEL・ROLE別の通信認証鍵を束縛する。Nodeは所有者署名、各鍵の用途別所持署名、鍵の一意性と期限を確認する。鍵の束縛は参加希望の登録手続きではなく、既に義務を負う担当者による履行の一部である。私信の機密性には別途、suite所定の秘匿channelを使う。

以下の専用leaseを参照するwire記述は初回復旧の旧方式v1に限定する。

復旧計画v1の公開encodingは512 B固定とする。先頭はsuite commitmentと順序付きroster commitment（各64 B）。続くEXEC、PANEL、ROLEの各128 Bは、exchange・complaint・reveal・consistent・ready・freezeのblue位置、release開始DAA、排他的期限DAA（各u64 LE）、freeze policy commitment（64 B）を格納する。後継plan IDはASCII `MISAKA/TB1/testnet12/successor/v1` と全512 Bの連結のSHA3-512、round一覧はASCII `MISAKA/TB1/testnet12/rounds/v1` と末尾384 Bの連結のSHA3-512とする。署名者はsuite、roster、各freeze policyの元資料と日程を照合する。commitmentの一致のみではrole資格、容量予約、native上の適用条件は成立しない。

testnet-12のこの後継計画では、PANELのfreeze policyに現行の一席完全再実行のpolicy root（ASCII `MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1` と席数1のu32 big-endianを連結したSHA3-512）を格納する。候補・重み・材料割当はPANEL closeのconsumer commitmentで照合する。EXECとPANELの両Ready期限を観測した親の後に、両用途の準備を記録するブロックが必要となる。そのブロックをEXEC freezeより前に収録できるよう、EXEC freezeのblue scoreは両Ready期限の大きい方より少なくとも2大きく取る。これは包含に必要な最小間隔であり、実運用の日程には別途余裕を見込む。

後継の共同Ready記録要求は、lifecycle payloadにASCII `TB1JRD01` と後継計画ID（64 B）を格納する。候補の選択親から、計画に固定したEXEC・PANEL両Ready期限のブロックを特定する。各用途で全4 dealerの公開VSS終端、同一終端への相異なるReady署名席を再構成する。各用途で3席以上のReadyを得たdealerが3以上あり、包含時にも全holder leaseの担保が裏付けられる場合に、一度だけ記録する。記録には親・収録block・計画、各用途のRoundRef・期限block・全dealerの終端と署名席bit集合を保持する。署名者・dealerのsubsetをcarrierで指定できない。これは共同の資格記録であり、役務容量・資料可用性や後続のfreeze・releaseにはそれぞれの受付条件を適用する。

後継EXEC/PANELの各QualRootは、共同Readyの当該用途のcutと、選択状態にある4席の役務leaseに束縛する。resources参照のdigestは、ASCII `MISAKA/TB1/testnet12/lease-resources/v1`、RoundRef、roster順に各席のlease IDと当該用途のcontrol予約ID（各64 B）を連結したSHA3-512。QualRootはASCII `MISAKA/TB1/testnet12/qualification/v1`、当該cutのBorsh encoding（RoundRef、期限block、dealer順の4件の任意終端、それぞれtranscript rootとend anchor、4席分の署名を表すdealer別mask 4 B）、resources参照digestを連結したSHA3-512とする。各予約の実体・役務容量・資料可用性はPREPARED記録時に別途検証する。

初回後継計画のVSS用RoundRef v1は、ASCII `MISAKA/TB1/testnet12/successor-round/v1`、genesis (64 B)、consensusParamsId (32 B)、suite (64 B)、role epoch（初回復旧世代1、u64 LE）、purpose名の長さ（u8）とASCII名、logical round（EXEC=0、PANEL=1、ROLE=2、u64 LE）、roster commitment・後継plan ID（各64 B）を順に連結したSHA3-512とする。日程は後継plan IDが固定する。同じ計画の再包含で識別子を変えない。各roundはこの識別子で独立した秘密材料を準備する。

復旧carrier v1のpayloadはASCII `TB1RCV01`、署名本文376 B、後継計画512 B、元計画10520 B、後継roster開示8064 B、後継4席の所有署名13236 B、旧席番号昇順の3または4個の署名行（席u8と署名4627 B）を連結する。署名行数は全長から一意に求め、余剰byteは拒否する。検証時は元計画bytesから固定plan IDを再計算する。包含DAAは受付区間の下限を含み、上限を含まない。

共通役務では、鍵登録 `TB1KEY02`、公開VSS `TB1VSP03`、Ready `TB1RDY03`、release batch `TB1REL03`、矛盾証拠 `TB1CEV02` を使用する。選択枝の割当で署名方式と用途別domainを確定する。署名付きReadyの全長は4,839 B。4席・4 dealerのrelease batchの全長は20,472 Bである。

**旧形式の記録（2026-12-02改定）**　以下の4段落は旧後継形式の符号化を識別するために残す。新規共通役務の正規形式は、役務鍵・通信認証鍵・VSS公開記録・Ready・releaseをすべてML-DSA-87に統一する。新旧の鍵・署名・署名対象をバージョンで区別し、新形式で旧長や旧方式を受理しない。新規の容量・手数料計算には87の全長を使用する。

後継rosterは席番号順の4行。各行は役務lease ID（64 B）とML-DSA-65検証鍵（1952 B）。roster commitmentはASCII `MISAKA/TB1/testnet12/successor-roster/v1` と全4行の連結のSHA3-512。各席は復旧本文376 Bと自席番号u8を連結した本文に、専用context `MISAKA/TB1/testnet12/successor-holder/v1` で署名する（3309 B/席）。旧席の認可は旧rosterで別に検証する。所有署名で確認できるのは後継鍵の所持と当該計画への同意であり、leaseの存在、担保、容量、期限、通信鍵との対応は選択親の台帳に照合する。

後継leaseの用途別通信鍵commitmentはASCII `MISAKA/TB1/testnet12/holder-channel-key/v1` と当該ML-DSA-65通信公開鍵1952 Bの連結のSHA3-512とする。EXEC・PANEL・ROLEの順に固定する。配布時は送受信双方が認可済みrosterのlease IDと各用途の鍵を照合し、この鍵で一回のML-KEM交換を認証する。初回4席のfield座標はroster順に1〜4、dealerの配布本文は受取席座標で評価したrowの2係数、columnの2係数の順とする（各66 B）。

testnet-12初回後継のEXEC/PANEL ShareReleaseの署名contextは `MISAKA/TB1/testnet12/ShareRelease/v1` とする。本文は既存release本文の正規符号化を用いる。RoundRef長(u32 BE、64)、RoundRef、QualRoot、FreezeId、holder slotと件数(各u32 BE)、各dealer slot(u32 BE)とfield値(66 B)を順に連結する。各行を後継rosterの当該席のML-DSA-65鍵で認証し、dealer列は共同Readyでqualifiedになった全dealerの昇順と照合する。収録位置、QualRoot、FreezeId、安定性、原期限は署名者とは独立にnativeで解決する。

後継公開batchのlifecycle payloadは `TB1REL02`、行数(u32 BE)、各行の本文長(u32 BE)・上記ShareRelease本文・3309 B署名の順とする。coinbase markerはASCII `MISAKA/TB1/testnet12/release-batch/v1` と全payloadの連結のSHA3-512。引用はbatch内の行番号順。公開blockのDAA・blueから包含位置を求める。旧batchと後継batchを同じ公開blockで混用しない。

<a id="tb1-generation-clock"></a>
### 9.2 世代ごとの日程と時計の分離（2026-12-20 構造採択・公開未発効）

**DESIGN_ACCEPTED_NOT_ACTIVATED**。公開Testnet12の新規割当向けに、次の一世代だけを確定する。既に後継日程を拘束したROLEでは、その日程を最後まで使う。新方式の最初の対象は、後継日程の決定方法をまだ固定していない世代とする。隔離TB1KEY06の形式・係数・権限を公開網に流用しない。

| 基準 | 判定対象 | 境界での処理 |
|---|---|---|
| 選択履歴のBlueスコア | VSS段階、用途別freezeの指定位置 | 完全一致を要する位置を飛び越した場合は未成立。直後のブロックで代用しない |
| 合意規則が指定するDAA | 役務期間、公開・受付・証拠の各窓 | 下限を含み上限を含まない。DAAが据え置かれても複数の選択辺を一つにまとめない |
| 実際の選択辺と受理記録 | 先行処理の成立、確認深度、後続処理が参照できる状態 | Blue差から辺数を推定しない。本文収録、受理、親状態への反映を区別する |
| 端末の経過時間 | 推論・再実行・通信の見積もり、監視と再接続 | 署名前の運転可否に使う。合意結果、期限、乱数の入力には使わない |

**日程の導出。** 新版のROLEは、後継の日程そのものを確定する前に、規則版、導出点の選び方、各用途の外枠、探索範囲・順序・上限、必要な予備枠を拘束する。導出点はそのROLE結果が規定の安定条件を初めて満たした選択辺で認証される状態点とし、署名者が任意の先端を選べないようにする。選出や公開に依存する値を後から選び直さない。

1. 全ノードは同じ導出点の席、保護済み予約、未決義務、役務期間を読み、規則版の整数順序で候補を列挙する。用途内の順序、公開可能期間、搬送・検証容量を満たす最初の候補だけを返す。将来のBlueとDAAの進み方を固定比率で換算しない。探索を尽くしたら不足した段階と制約を返し、当該割当への新規受付を止める。
2. EXEC公開からOriginal受理、PANEL公開、選出者の再実行、元契約のFinalまでの依存関係を確認する。ROLEについては後継選出、4席の鍵登録、前任の証明書、次世代開始取引の順で、各処理が参照する親状態と専用枠を別々に数える。[RFC-0014](0014-exec-schedule-and-capacity.md)の共有予約と既存Court義務を控除する。履歴試算で窓に収まっても実受理を省略しない。
3. 割当ID、前任計画、導出点、規則と全定数のdigest、日程の全バイトを同じ署名対象に束縛する。初回受理時に再導出し、実際の受付親でも容量を検査する。最初の署名意図を記録した後は、先端交代、再起動、失敗による別候補への変更を禁止する。次世代の日程に前世代の固定間隔を自動適用しない。

**世代交代。** 前任の認証と後継の起動を別の遷移とする。前任の原期限内に後継4席の所定の同意・鍵登録と前任3/4席の同一計画への認証を受理する。後継はその記録を認証でき、全公開期間の終了、役務開始下限、予約と支払権限を満たした時点で開始取引を作成できる。満了済み前任の再稼働を起動条件にしない。開始の実受理前には新世代の仕事を受け付けない。役務が交代しても旧世代の証拠保持、照会応答、反証、精算は元の期限まで続ける。

<a id="receipt-calendar"></a>
#### 受理から導く日程（P0・Mainnet初回必須・新版契約限定・未発効）

既存の固定位置と以下の規則を契約版で分ける。新規割当は各工程の前提、絶対外枠、必要な親子確認数、資源上限、最遅の開始条件と終端を選出・乱数公開より前に一意に拘束する。次の世代を準備しながら現世代を運転できる。世代間で同じ予約を重ねて使わない。

1. 実行の起点は、全前提の受理を初めて確認できる選択親。受理ID、親と受理子、割当と用途、規則版、選択状態のrootを照合する。収録だけの取引、未確定の先端、RPCの観測順は起点に使わない。VSSの各段階は必要な鍵と直前の段階、共同ReadyはEXEC・PANEL双方の準備、EXEC公開は共同Readyと正規登録・締切・freeze、PANEL公開は元のOriginal受付窓の終了とfreezeに従う。個別のOriginalの遅延で同じround全体の選出を動かさない。
2. 適格な最初の選択辺で、前提の親への反映、必要な確認辺数、用途別Blue条件、DAAの半開区間、予約を独立に検査する。DAA据置でも別の辺は別に数える。Blue飛越を不足辺に充てない。可変なのは事前に許された搬送位置だけ。署名済みの完全一致点を飛び越した場合は未成立とし、直後への繰上げ、期限の付替え、選出・乱数の再計算を禁じる。
3. [原期限からの逆算](0014-exec-schedule-and-capacity.md#deadline-admission)で残りのOriginal、G14、反証・Finalを保護できない場合は当該新規Jobを保留する。次の適格な未署名機会を再評価し、既署名の計画には元の終端を適用する。親の交代時は受理記録から再導出し、署名意図と曝露履歴は保持する。

固定周期やBlue差分の調整だけで合格にしない。恒久的に選択辺が進まない場合や、必要な公開機会がすべて失われる進行に対して完了は保証しない。

<a id="selected-edge-contract"></a>
#### 実受理を起点とする選択辺契約（12月22日、構造採択・公開未発効）

**問題。** 正規の選択親子でBlueが複数進むと、中間のスコアには選択ブロックが存在しない。後継の起点を正しいROLE結果に直しても、そこからの完全一致点を一つ失えばVSS記録を再構成できない。固定差分の調整、通信待ち、タイムアウト延長だけではこの条件は消えない。

**Mainnet初回必須の新規契約。** 既存のBlue完全一致契約の読替えを禁止する。別の規則IDを持つ新規契約で次を全て事前に拘束する。

1. 用途ごとに選択台帳で確認した起点の受理ID、割当、親子、状態rootと、各段階の終了までの選択辺数、必要なBlue下限、DAA外枠、最大辺数を拘束する。各親子を一辺と数える。並行Blueは辺を増やさない。DAA据置中も最大辺数を超えて待たない。実時間は診断に限る。
2. 先行記録の確認と段階別の所定辺数を満たし、事前指定のDAA下限に達する最初の適格辺でのみfreezeできる。公開下限に到達済みならfreeze不可。記録欠落、枠不足や占有でその辺を失っても別の辺で再抽選・再署名しない。公開結果や検閲による時点選択への耐性は採択前に検証する。
3. 予約は[共用容量](0014-exec-schedule-and-capacity.md)に従い、各用途の競合し得る区間、既存Court義務、単独搬送が必要な枠、検証量、費用UTXOと資料保管を同一の選択状態で検査する。最悪時に両立しない新規Jobは署名前に保留する。既存の予約を上書きしない。有償業務の不成立が独立したROLE継続の原資・搬送を奪わないよう、ROLEを先に保護する。予約してもブロックへの実収録は保証されない。
4. 新規の有償経路では共同Ready収録、受理を観測できる子、登録を含められるEXEC締切の順に別の辺が必要。OriginalもPANEL締切の親状態で観測できることを要求する。Finalの成立と後続ブロックでの観測を分ける。選択枝や取込世代が変化したら署名前に再検査し、元の署名意図と証拠を保持する。復旧は§9.3〜9.6の認証範囲に限り、BFT代行を用いない。
5. 事前検査で失敗した箇所は用途、段階、Blue飛越、DAA超過、観測資料不足、搬送競合を分けて報告する。固定済み署名の書換え、旧世代との成績合算、少数の成功例による公開採択を禁止する。

[無署名の試算](../../scripts/ops/testnet12_tb1_edge_review.py)は選択辺、DAA、段階別処理量、占有の感度だけを比較する。認証、実予約、配布、合意移行の実装ではない。G1からの反復運転、再編・再起動・IBD、遅着・欠落・競合、BFT停止下の有償ClaimとG14を隔離で照合した後、公開用の規則、日程、適用境界を別途採択する。

**起点と原期限。** 後継開始の選択受理が初めて観測された子を辺番号0とする。前任結果、後継開始の収録、最初の受理子、現在の観測を区別する。開始までの辺数を s、4段階の長さを d1〜d4 とし、五つの境界を s、s+d1、…、s+d1+…+d4 とする。各段階の取引は直前境界の次の辺から当該終了辺までに限る。各境界のブロックID・親・Blue・DAAを保持し、実在する境界でVSS原本を再構成する。選択子が並行ブロックを取り込んでも一辺と数える。段階末で所定のBlue下限・資料・定足数を満たさなければ当該用途は不成立。乱数を見て日程を選び直せない。Jointには将来のBlue予想値を入れず、規則ID、割当、起点、用途、各境界の導出条件と最初の適格辺を拘束する。署名済みの旧Jointは転用しない。

**Readyと凍結の分離。** 各用途でReady終了辺より後の凍結開始辺と最終辺を事前固定する。PANELのReadyはEXECより早く準備できる。各用途で辺番号・Blue・DAAの全下限を初めて満たす選択辺だけが凍結候補となる。予定範囲の全辺で必要な枠を予約する。取引の到着、他の処理による占有、結果を理由に次の辺へ移さない。選択枝が変わったときは元の受理子と署名意図を照合して再計算する。新規の各ラウンドIDは起点・割当・規則版・期間・各段階の必要量を拘束する。EXECとPANELは互いの規則も拘束し、ROLEには有償処理の有無を混ぜない。

**事前予約と進行。** [RFC-0014の一括予約](0014-exec-schedule-and-capacity.md#tb1-selected-reservation)を使う。ROLEの資源は有償経路の成否から独立させる。EXECとPANELは両方を確保できたときだけ開始する。通常の固定割当で安定確認3辺を要する場合、EXEC締切からPANEL締切までに安定3辺、短縮凍結、公開バッチ、証明書、その観測、Original、その観測、PANEL締切の合計10辺以上を要する。各役務の開始DAAは搬送親で既に成立していること。待ちと安定確認の重複は一度だけ数える。10辺はこの経路の必要条件であり、当選やG14承認の保証はない。

**PANELからFinalまでの観測。** 同じ安定確認3辺の新規契約では、最も遅いPANEL凍結辺を P とする。短縮凍結は最速 P+4、公開は P+5、証明書は P+6、その受理を観測する子は P+7。選出された1席が完全再実行して承認を収録できるのは最速 P+8。承認の収録辺を G とすると、その受理を観測する子を経てFinalは最速 G+2 とする。いずれも選択辺の下限で、Blue差分やDAAの経過から代用できない。受理が遅れた場合も締切は動かさない。署名済み旧契約には遡及しない。

**分岐と無人復旧。** 選択変更では共通祖先以後の境界・所有者別予約・使用記録を逆順に戻し、新枝の受理点から同じ入力で再適用する。起点が外れた場合はその世代全体を無効化する。再起動・IBDでは新規受理と同じ検査で復元し、親・起点・規則・状態rootが一致するまで署名しない。原本保管、開示歴、競合署名防止は巻き戻さない。役務停止時は§9.5–9.6の事前認証済み復旧期間内で同じ後継を一度だけ開始できる。これらの権限が尽きたときは、§9.3で当該契約に適用できる復旧根拠を検査する。BFTの介入、期限延長、旧権限の再発行を認めない。必要な根拠や定足数がない場合は理由と再開に必要な証跡を保持し、安全停止する。

**導入境界。** 構造の採択は公開用suite・EXEC・ROLE・日程値・復旧窓・署名許可・Fenceの採択を意味しない。隔離での連続6交代、競合からの復旧、BFT全席停止下の有償Job・Claim・G14完全再実行・同一Final、再編・復元を別々に照合する。起点欠落、Blue飛越、DAA据置・急進、同時支出、容量不足を含める。ROLEだけの合格を有償経路の合格に含めない。

### §9.2 実装候補の固定条件（12月20日・未発効）

公開T12で新規の署名が明示的に拘束する規則を対象とする。初回は新Fence以降に準備した初回復旧だけが対象。規則を選ばなかった既存契約は v1 のまま存続する。ROLEの短期freeze認証と正規の公開を検証した選択辺を安定条件の最初の成立点とし、その辺のBlue、DAA、親の予約状態と選出4席で次の一世代を決定する。再編でこの辺が消えれば導出行も巻き戻し、既存の署名意図や曝露記録は巻き戻さない。

規則のBorsh符号化は前版params・schedule、genesis、発効DAA、EXEC/PANEL/ROLE順の各6個のBlue差分（ROLE結果基準）、各2個のDAA差分（後継役務開始基準）、共通Blueシフト上限を順に格納する。上限は15以下。シフト0から1ずつ増やし、最初に通常の容量審査を通る候補で止める。各窓・順序・鍵4件と認証1件・開始1件の最小余裕を要求する。実際の辺・公開・受付・期限は通常検査で再確認する。全候補失敗時は結果を保持し再探索しない。時計比や端末時刻を使わない。

新規日程のopeningは400バイトのうち末尾16バイトを0と役務長に固定し、固定間隔を足す旧openingから分離する。規則digestをROLE termsのnext_scheduleとし、前任認証のrole_resultは従来の選出マーカー、結果ブロック、前任割当、規則digest、全openingを新domainで束縛する。前任認証・後継起動の両方で保存行との一致と実容量を確認する。公開定数・発効点は未設定。

#### 公開Testnet12用の署名条件候補G1（数値・識別子は未採択）

初回と後継に同じsuiteとEXEC・PANEL方針を用いる。以下は相互運用試験用の候補であり、署名を許可しない。HはSHA3-512、文字列はASCIIで終端・長さなし、連結は左から順とする。共通入力CはTestnet12のgenesis（64 B）、初回共通復旧のruleset ID（32 B）、採択済み段階容量policy ID（64 B）の生バイト列を連結する。

| 項目 | 候補の拘束内容 |
|---|---|
| suite | H(`MISAKA/TB1/testnet12/generation/suite/v1` ∥ C ∥ `AL-VSS/p521/4/1/ML-DSA-87/ML-KEM-768/AES-256-GCM/SHA3-512/SHAKE256`)。§3、4席・f=1、既存の認証・曝露制限を適用 |
| EXEC | H(`MISAKA/TB1/testnet12/generation/EXEC/v1` ∥ C ∥ suiteの64 B ∥ `MOE3/FOW1/unique-ticket/short-freeze`)。受理済みの仕事、唯一Ticket、準備とcloseの集合・消費側policy rootの一致、元の短期認証を必要とする |
| PANEL | §9.1のG14一席完全再実行のpolicy rootを維持。元のEXEC、Original、公開反証とCourtの条件を引き継ぐ |
| ROLE | `CommonRoleTerms` の164 Bにsuiteと§9.2の規則ID、役務開始・終了・証拠保持終了・曝露上限の各u64 LE、候補上限u32 LEを固定。連続する後継でも期間長と保持余裕を保ち、前任の認証3/4と後継4件の鍵登録を独立に検査 |

保管予約は1 MiBのまま、3,300件を初期検証値とする。導出行と必要な索引を加算し、超過時は新規受付を拒否する。保管先の実空き、未決義務、署名原本、アーカイブは別途検査する。時計差分と公開定数、発効DAAは未決定。診断用のsuite・EXECとこの候補のどちらにも公開初回署名を行わない。

#### 公開Testnet12の採択規則 G1-316（2026-12-26、未発効）

公開TB1規則の正式採択についてユーザー承認を受け、Testnet12 の新規初回復旧とその後継に次の規則を採用する。上記候補表の G1 の suite・EXEC の導出式、既存の PANEL、ROLE の符号化を固定する。未採択とした記載をこの範囲で更新する。RC3 比較用・隔離用・診断用の出力は引き続き署名禁止。既存契約、Mainnet、他のネットワークに適用しない。

実装側で選定した日程は公開履歴に対する commonSpare3 試算に基づく。A を初回復旧の安定した選択起点の DAA、B を対応する Blue とする。初回復旧の受付は [A,A+16)、初代の役務は [A+16,A+316)。後継は直前の終了から316 DAA、証拠保持は各終了から144 DAA以上とし未決義務を維持する。初代の公開窓は A、後継の公開窓は当該役務開始が起点。全て右端を含まない。

| 用途 | 初代の B からの Blue 差分 | 後継の実際の ROLE 結果からの Blue 差分 | 公開窓の DAA 差分 |
|---|---|---|---|
| EXEC | 148,204,225,244,263,269 | 172,224,244,262,278,331 | [136,143) |
| PANEL | 36,88,108,128,148,286 | 71,120,139,155,172,347 | [144,152) |
| ROLE | 287,341,358,375,391,564 | 350,404,422,438,454,625 | [284,316) |

後継は世代別 v1、共通シフト上限15。最初の容量適合だけを選び、未来の ROLE 結果を仮定しない。初回復旧の初代計画 ID と ROLE terms の後継規則 ID を区別する。曝露上限100,000,000 sompi、候補上限3,300件とし、索引・既存義務・実予約を含め1 MiB枠に収まらない場合は受付を止める。

**発効と実証**　上記は採択した規則の定義。配備可能な版で旧契約再生・容量・署名経路・再編復元・上記導入境界と RFC-0020 の実証を確認する。隔離の選択辺試験だけで公開固定Blueの適合とはしない。公開4台が同じ genesis、正規前版と選択状態であることを照合し、準備完了時の selected DAA＋100 を通常の発効点として別途固定する。発効点を含む規則ID、初回起点、役務4席・委任、原資、実予約、native再計算が揃うまで署名しない。準備不足なら未署名のまま保留する。過去の試算の ID・仮起点を流用しない。

<a id="t12-edge316"></a>
**T12-EDGE-316-v1（2026-12-26、Testnet12限定の移行候補、未発効）**

初回有償Jobは隔離 first13 と同じ第1世代で開始する。共同Readyの選択受理、EXEC、Original、PANEL、生成者と異なるG14一席の完全再実行・承認、元契約のFinalを確認する。初回の時計はこの実証と同じ固定Blueである。初代から選択辺を用いるMainnetの要件は別に残る。初回の指定Blueを飛び越えた場合に別の辺で代用しない。

- 公開前版はG1-316と同じT12 genesis・MAD2・容量表・suite・EXEC・PANELに固定する。初回起点を A、署名対象の基準Blueを B とする。受理期限 A＋16、役務終了 A＋316、資料保持 A＋460、曝露100,000,000 sompiを維持する。初回の各Blue差分は EXEC `[135,189,206,224,240,269]`、PANEL `[36,85,101,119,135,286]`、ROLE `[287,341,358,375,391,564]`。公開DAA窓はそれぞれ A＋[136,143)、[144,152)、[284,316)。予約と復旧索引を含め候補上限は3,246件。実台帳の収容確認を省略しない。
- 後継ROLEの署名には[固定した契約](../../consensus/core/src/palw_tb1/common_rebootstrap/g1/edge316.json)の時刻0を実発効点に置き換えた規則ID、後継役務 A＋[316,632)、資料保持 A＋776、同じ候補上限を含める。時刻0のままでは無効。後継の受理・選択辺・予約・復旧窓を順に拘束し、連続試験と同じ後継窓 [156,162)、[163,170)、[284,316) を用いる。後継PANELは旧試行の162から163に変更し、受理子を確保する。選択辺の契約が台帳にある後継ではBlueは下限であり、実際の収録可否は選択辺、全予約、元のDAA期限で判定する。
- 今回のみ準備完了時の公開4台の同一 selected DAA＋20 を採用する。候補時刻が境界以上なら未署名のまま取り直す。初回復旧の起点は発効後に実際の親で再計算する。起点・日程・署名・予約の流用は禁止する。旧契約、既存市場の予算と既得債務、G1-316従来版と他のFenceは変更しない。Devnetの空履歴、秘密鍵、時計倍率、権限は移植しない。公開の有償EXECは公開履歴で成立した枠だけを使用する。各役務の原資・委任・容量、再編復元と同期、同一配布物での整合を確認する。設定読取だけで実発効と判定しない。

<a id="tb1-autonomous-recovery"></a>
**後継世代の先行準備（P0・Mainnet初回必須・未発効）。** 現役世代の運転中に後継の最早開始点から逆算し、前任の残存義務と後継の鍵登録、ROLE、VSS、搬送・保管の所要枠を重ねて検査する。席別役務と共同送信の原資を分離し、未採用の署名済み入力を空きに数えない。割当確定前は候補に依存しない準備と、適用版が[§4.1](#role-candidate-intent)で定める本人の就任準備に限る。前任認証と正規の開始条件が揃うまで後継に権限を与えない。準備不足を期限前に通知し、独立した現役処理を続ける。引継ぎ不能時は対象役務を保留し、§9.3の適用版に従う。原期限の延長、二世代の同時行使は禁止する。

### 9.3 初回起動と停止後の自律復旧（2026-12-20 構造採択・公開未発効）

**DESIGN_ACCEPTED_NOT_ACTIVATED**。Nodeは選択枝の計画・使用世代・期限・後継認証を返し、Holderは各保管先の署名、曝露、資金予約の記録と突き合わせる。起動時、再接続時、選択枝の変更時に同じ判定を行う。以下は運転状態であり、§9のround状態を変更しない。

| 観測した状態 | 自律処理 | 再開の条件 |
|---|---|---|
| 初回起動 | genesis、profile、計画、各席の権限、通信相手、手数料原資・上限、資料保存先と空きを照合 | 同じ選択点で照合が完了し、通常準備期間内なら元計画を開始 |
| 初回計画が失効 | §9.1の適用条件と通常後継の不在を再確認し、対象なら未署名候補を作成 | 現行の初回復旧形式、正規の旧席3/4の認可、後継4席の鍵・適格性、台帳での一回限りの受理が成立 |
| 運転中に通信停止・再起動 | 送信を保留し、同期後に未完了の義務を元の割当と期限で復元 | 同じ枝の根拠と保管記録が整合し、元の受付条件を満たす段階から再開 |
| 前任満了・後継認証済み | §9.2の開始条件を後継側で再検査 | 正規の開始取引を選択枝で受理 |
| 新版で通常の引継ぎと同じ後継の復旧がともに終端 | [§9.8](#independent-recovery)の独立した根拠を検査する | 有効な復旧順位・新規同意・安定した履歴・未消費と全資源を確認できる場合のみ復旧専用役務を開始 |
| 利用可能な後継・復旧根拠なし、相反記録、曝露履歴欠落 | 影響する新規受付と署名を停止し、未決義務を保全。原因と不足資料を報告 | 元記録から安全に復元できるか、当該状態に適用できる別の回復規則が明示採択された場合だけ再判定 |

初回復旧権を通常の世代交代や後続の全停止に使わない。Heartbeatによる先端進行、MAD2の採掘認可、鍵の所在確認をTB1成立に数えない。原期限に間に合わない仕事を新規に受け付けず、既存の仕事は元契約の終端規則に従う。[署名済み取引の復旧](0019-clients-rpc-and-diagnostics.md#signed-action-recovery)と[導入試験](0020-devnet-release-and-migration.md#tb1-recovery-tests)を共通に使う。

<a id="continuous-handover"></a>
### 9.4 第5世代以降も続く無人世代交代（Mainnet初回必須・設計採択・未発効）

初期設定後、任意の世代 g で同じ手順を繰り返す。通常運転の前提は、選出可能な参加者の有効な事前授権、必要な署名者と通信、使用可能な原資、合意時計の進行、期限内に収まる搬送・保管容量である。停止条件と既受理義務の保護は§9.3と§10に従う。

#### 1. 未採用署名と世代別の原資

Holderは席別役務、共同送信、次世代の準備に使う入力を分ける。共同案件は割当・用途・ラウンド・支払原資・署名対象を送信前に固定し、正規の同一案件について複数席が別々に支払いを作らない。担当と交代順を事前に定め、別の支払候補へ移る前に旧候補が重複成立しない根拠を確認する。

署名前に入力を排他的に予約し、署名原本と送信履歴を永続化する。受理後は消費と釣銭を照合し、確定した使用可能な釣銭・委任済み残高から次の独立入力を自動補充する。再編で支払いだけが残る場合は役務成立と費用消費を別々に復元する。未採用、プール消失、役務期限切れだけで署名済み入力を解放しない。元取引が合意上再受理不能で入力が未消費と確認できた場合に限り再利用する。再編で根拠を失えば再予約してから送信を再判定する。

未解決の予約件数・金額に席別と全体の上限を設ける。次世代の保護枠を侵食する追加署名を止め、既存原本の照合と正規の終端処理を優先する。新規契約の発効前に、未採用の支払署名が有効性を失う合意条件と安全な解放手順を版に固定し、予約残高が世代数に比例して増えないことを実証する。

#### 2. 全候補の待機と選出後の自動起動

候補参加時に本人が鍵保管先、許可する役務・ネットワーク、支払元、費目別・累計上限、有効期間、取消条件を登録する。控えを含む全候補のHolderは選出前から同期し、通信、署名権限、鍵の利用可否、独立入力、資料保管と期限の余裕を点検する。選出前の検査結果を抽選結果の差替えに使わない。

正規ROLE結果と選択親を照合した各選出席が、割当ごとに接続先・役務設定を導出し、本人の授権内で必要な所有者署名と運用署名、鍵登録、VSS、Readyを所定の順で実行する。前任3/4の認証、後継4席の鍵登録、前任満了、開始条件を独立に検証する。既存認証・消費済みROLEを各選択親で再確認し、競合候補の再送と二重起動を防止する。開始後はEXEC・PANELの実受理を記録する。

#### 3. 繰り返し可能な引継ぎ

g の開始時に g+1 の準備を起動し、現役・後継・保持中の旧世代の最大同時負担を再計算する。役務鍵、通信、委任、支払入力、資料容量、日程を個別に検査し、確定した依存条件から順に準備を進める。所有者が明示した継続授権の範囲で世代別委任を自動作成し、親の失効・取消・残額・累計上限を毎回継承する。世代交代による上限のリセットや権限の自己延長は禁止する。既存の有限委任には元の期限を適用する。

g+1 の開始を選択枝で確認したら、同じ処理を g+2 に適用する。固定長の世代一覧や第4世代専用の終端に依存しない。割当、前任認証、開始位置、署名・支払履歴、残存義務と次の処理位置を保存し、再起動・再編・IBD後は選択枝と各席の永続記録から再開する。保持義務が終わった資料と予約を順次解放し、再署名防止に必要な履歴を保全する。資源不足や定足数不足では不足理由と再開条件を返し、条件回復時に元期限内で自動再検査する。

<a id="tb1-continuity"></a>
### 9.5 初回復旧権使用後の非常復旧（P0・Mainnet初回必須・未発効）

通常の交代が停止した場合に備え、前任の権限期間内に、元ROLEで決まった唯一の後継、後継4席の登録と同意、前任3/4の認証、開始可能範囲と失効点を選択台帳へ記録する。通常開始と復旧開始は同じ計画、同じ消費キーを使う。起動資料を複数の独立した保管先から復元できるようにする。保管先に鍵の再生成や新たな署名の権限を与えない。

1. 旧世代が満了し、規則版に固定した通常開始の猶予境界を通過し、開始受理がなく、認証済み計画の開始期限内であることを全ノードが同一の選択親で検査する。ローカルの通信断や独自の時刻判断で発動しない。
2. 復旧搬送枠は前任の運転中に通常の搬送予算内で事前確保する。元契約で許可された中継者が保存済みの開始資料を再提示する。新しい仕事や停止中の乱数の生成を復旧の前提にしない。現時点の署名、適格性、鍵、曝露、資源、支払権限および残り日程を再検査する。受理と消費記録を原子的に確定し、重複開始を拒否する。
3. 前任が失われても有効な認証を検証できれば再開する。再編時は同じ計画の受理を照合し、相反署名防止の履歴を保持する。通常開始の期限を過ぎた新版は§9.6を検査する。利用可能な認証がない場合は§9.3に従い、適用できる独立復旧の根拠がなければ安全停止する。資料欠落、定足数不足や相反が解消できない場合も既存義務を保全する。初回権の復活、乱数の再抽選、期限延長、BFTによる代行は禁止する。

<a id="expired-handover"></a>
### 9.6 通常開始期限を過ぎた世代の自律復旧（P0・Mainnet初回必須・新版契約限定・未発効）

§9.5の通常開始・再提示の期限までに起動できない場合に備える。前任の権限内に、正規ROLEで一意に決まった同じ後継4席について、独立した有限の復旧用開始期間と新規業務用日程をあらかじめ認証する。前任3/4と後継4席の同意・鍵登録を選択台帳上で必須とし、原計画、network、規則版、前任割当、ROLE結果、後継鍵、開始期間、原資と累計上限、保管・搬送予約を同一認証に拘束する。承認のない旧契約には適用しない。

| 選択親での状態 | 自動処理 |
|---|---|
| 通信断・再起動 | 同期後に受理済みID、署名原本、曝露・支払履歴を照合し、原期限内の同一処理のみ再開する |
| 通常開始可能、または§9.5の再提示期間内 | 通常計画を優先する。復旧専用の開始は受理しない |
| 通常期間満了、開始の不在を確認、復旧期間内 | 有効な事前認証、現時点の席の適格性と権限、残りの容量と原資を再検査し、許可された中継者が一意の開始資料を搬送する |
| 開始済み | 受理された世代を復元する。別の開始を作成しない |
| 履歴欠落・競合・定足数不足 | 影響する新規受付を保留する。元の認証を検証できる状態に戻った時だけその有効期間内に再審査する |
| 通常開始・再提示・同じ後継の復旧認証が全て失効 | 本節による開始を禁止する。独立復旧を有効にした新規契約だけが[§9.8](#independent-recovery)を別に検査する |

復旧の下限は通常開始の排他的上限以上、上限は別に署名した排他的期限とする。通常・再提示・復旧で消費キーを共有し、network、前任割当、元ROLE結果と後継世代から導く。配送経路、再送回数や選択親の変更で別キーを作らない。選択枝上の開始受理、予約の移管と一回消費を同時に記録する。再編で台帳上の記録だけを巻き戻し、相反する署名を作らない。旧窓の署名が再度有効になり得る枝で相反する開始を署名してはならない。

復旧資料は複数の独立した保管先に保存する。復旧は新規業務に限る。旧Job・旧乱数・旧証拠・支払義務の期限、資産の帰属、初回復旧権を変更しない。既発行の乱数や失敗を見て新たな候補を選べないようにする。未認証の新世代、失効した権限の復活、ローカル時計による起動、BFT委員や管理者による代行は禁止する。

新版の復旧期間を持つ契約では、保存状態の再読時にも開始・一回消費・段階予約の有無が一致することを検査する。開始済みなら、同じ割当の選出席と順序、認証された日程から導いた計画、予約の規則ID・受付DAA・各段階の区間・保管終端を開始記録と元契約に照合する。片側の欠落や不一致を未開始とみなさず、整合した履歴から再取得する。現在の有効予約一覧から外れた過去の割当についても、保存済みの原予約を参照する。現在の開始記録は保存した復旧世代より古くてはならず、現世代の割当は有効予約一覧に存在する。索引だけを書いた開始差分を受理しない。再適用と取消では元の選択枝の前任と有効予約一覧を照合し、通常の受付と同じBlue・DAA・未決Courtによる保持条件で次の一覧を検査する。保存状態から復元するときは、最後の割当以降にCourtが閉じても次の割当まで一覧に残り得る。

<a id="conditional-handover"></a>
### 9.7 前任の条件付き引継ぎ（2026-12-30 設計採択・未発効）

前任が稼働中に[§4.1](#role-candidate-intent)の通常ROLEを完了し、個々の後継登録を待たずに後継の決定手続きを認証する。この版では§6.1・§9.4–9.6のうち、前任の任期中に4席の本人登録を済ませてから個別の認証を得る手順を以下に置き換える。前任の認証後も登録は計画に拘束した各窓内に限る。既に特定の4席へ出した従来版の認証は、この計画に読み替えない。

- **前任が認証するもの。** 同じ認証済み前任4席中の相異なる3席が、同一の版付き本文に専用domainでML-DSA-87署名する。本文はnetwork・genesis、規則版、前任割当、後継世代、ROLEのRoundRef・FreezeId・公開結果、全順位と各鍵の拘束、欠員の証拠と補充手順、各期限、開始・再提示・同じ後継の復旧範囲、担保・費用上限・容量予約、一回消費の対象を固定する。前任の権限内に選択受理する。各署名者は同一移行に対する本文の拘束を署名前に永続化し、再編後も異なる条件には署名しない。自由に4席を指定できる委任、異なる本文の票の合算、候補ごとの複数計画を拒否する。
- **Nodeが開始時に検証するもの。** 認証した計画と選択履歴から、登録期限ごとに§4.1を再実行する。唯一の席順、4席全員の本人同意・登録鍵・資格、前任の3署名、元の任期と開始窓、未消費、全予約が一致した場合だけ開始する。事前認証だけで就任・Job受付は成立しない。選出済みの後継が確定した後は、§9.5・§9.6の再提示と通常期限後の開始もこの同一の4席に限る。
- **再開の順序。** 開始済みならその割当を復元する。未開始なら通常開始、再提示、同じ後継の認証済み復旧の順で各窓を検査する。正規の認証を保存済みなら前任停止後も原本を使い、開始の度に再署名を求めない。4席が成立しない場合も、通常権限が残る間は独立復旧を開始しない。開始子を辺0とし、以後のJoint Ready・公開・原期限は[受理起点の規則](#receipt-calendar)を守る。

<a id="independent-recovery"></a>
### 9.8 通常認証の全失効後に限る独立復旧（2026-12-30 設計採択・未発効）

**権限の根拠。** 平時の現任が、通常後継とは独立した復旧専用のROLEを用意する。同じ移行対象に対して復旧用の回を一意に指定し、候補、鍵、順位規則、用途、開始条件、有効範囲、資源上限を事前に固定する。通常用と復旧用の一方の結果を見て他方の母集団や規則を変えられないよう、両方の条件をいずれの公開よりも先に拘束する。秘密、VSS、RoundRef、freeze、署名domain、公開証明を分離する。平時に選択受理した復旧順位とその証明を保存する。復旧用の登録窓、順位の有効期間と通常経路の最終期限は、前任の条件付き計画が成立しなくても元の契約から一意に導出できなければならない。通常ROLEの出力の再利用、既知seedの再ハッシュ、block hash、失効署名を根拠にしない。

| 選択履歴上の条件 | 許す処理 |
|---|---|
| 現任の新規役務権限が有効、開始可能な通常・再提示・同じ後継の復旧窓が残る、または後継が開始済み | 独立復旧の開始を拒否する。未着の原本、ローカルの停止や通信断から失効を推定しない |
| 元世代の通常経路が全て終端し、開始も競合もないことを規定の安定した選択履歴で検証済み | 対象世代に固定された有効な復旧順位を照合する。期限までに計画自体が成立しなかった場合も、規則で定める全ての通常経路の最終期限経過を要する |
| 復旧条件成立後、規定順位の4席が新たな同意と鍵所持を示し、資格、既存Bondの余力、原資、保管・搬送枠、残存期限、未消費を検証済み | 復旧専用の4席を一度だけ起動する。順位だけで本人同意や資産使用権を得ない。欠員には復旧専用の順位と窓で§4.1を適用する |
| 復旧順位が未成立・失効・枯渇、4席不足、履歴欠落、相反、安定性や資源の不足 | 依存する新規処理を保全停止する。期限内で解消可能な不足だけを再照合する。旧義務、独立案件、既存Courtの処理を保護する |

**復旧委員会の権限。** 通常のHolderが本人の授権内で復旧登録と開始資料を自動送信し、各Nodeが復旧順位、4席全員の新規登録と開始条件を検証する。前任の新たな署名は求めない。復旧委員会は§1の4席の条件（`n=4, f=1, t=2, q=3`）を維持し、新規VSS、一度の新しい通常ROLE、その結果への§9.7に従う3/4の引継ぎだけを行う。新しい通常ROLEの候補と条件も§4.1に従い公開前に固定する。凍結済みの失敗回とは別の契約・新しい材料を使う。自己の選出に自分の乱数を使わない。通常委員会の開始受理または復旧任期の満了で新規権限は終了する。復旧委員会によるEXEC・PANEL供給、任期延長、再帰的な復旧、旧Job・Claim・Ticketの振替、モデル認可、台帳確定、資産の強制移転を禁止する。モデルBFT、管理者、開発者に指名・代理署名・時刻変更の権限を与えない。

**一回性。** network・genesis、元の認証済み割当、対象世代で一つの移行を識別する。互換版、通常開始、再提示、同じ後継の復旧、独立復旧で競合を検査し、経路や候補、枝、署名集合が変わっても別枠にしない。通常開始なら移行は完了し、同じ移行用の復旧順位を以後使えない。独立復旧開始ならその移行を復旧中に固定し、元の通常開始を閉じる。以後はその復旧委員会の唯一の引継ぎで完了するか、期限切れで未成功終端する。開始・消費・予約移管は原子的に記録し、終端で同じ権利を復活させない。[再編・IBD](0018-storage-pruning-and-ibd.md#tb1-succession)でも照合する。

**発効の前提。** 新規契約専用の版、wire・domain・署名対象、候補と予備の上限、各窓と安定条件、復旧順位の有効期間、資源・費用の上限、移行と網別Fenceは別途確定する。異なる4席の間に署名者の交差を仮定しない。選択的辞退・検閲・共通支配と競合枝での二重起動に対する条件を[受入試験](0020-devnet-release-and-migration.md#tb1-succession)で検証できるまで有効化しない。復旧順位まで失われた場合の無認証の再募集・先着採用は採択しない。

## 10. control容量と既受理救済

VSS私信・公開資料・cross-check・complaint・訂正・Ready・release・certificate・終端・保持・journalの全工程を事前予約する。全用途を同時に動かす場合は合算し、EXEC/PANEL二用途だけの添付容量例をSCHEDULE/ROLE等を含む総量として流用しない。

新規TB1準備は既受理negative、資料case、Court、取消・終端の容量を消費しない。これらの救済に新beacon、新しいTicket、D、未発行creditを要求しない。control carrierは現在生成中のseedや、そのseedを必要とする未完了仕事から独立に成立しなければならない。予約recordがあることと、nativeの実際の進行・期限内包含は別の要件である。

多数claimでroundを共有してよいが、全対象とpolicyを公開前に固定する。署名一個のbeaconと同じ通信量とは扱わない。private/publicの増幅、最大complaint、再送、復元CPU、保存複製、cold検証、包含遅延を測定するまで本番throughputや1 BPS達成を主張しない。

## 11. 条件付き安全性と保証限界

### 11.1 公開値の一意性

完全VSSが全正直holderの点を一つの次数f以下の真の多項式Pへ揃えると仮定する。偽多項式P'はPと高々f点でしか一致しない。正直支持は高々f、悪意支持も高々fなので、合計2fでq=2f+1に届かない。

\[
P'\ne P\quad\Longrightarrow\quad\operatorname{support}(P')\le 2f<q.
\]

全Qの値とcanonical出力は一意になる。これは完全VSSと署名・fault仮定の下での論証であり、単なるcertificate集合交差の議論ではない。

### 11.2 freeze前の予測不能性

Qはq人以上、故障はf以下なので正直dealerを含む。その独立秘密がf share以下と公開準備viewから隠れ、正直releaseがfreeze後だけなら、予測利得をVSS、通信、認証、hash、native、roster、entropy、合成の仮定に結び付けられる。ただし、未実装suiteの全失敗を無根拠に小さなepsilonへまとめた完成定理とはしない。

限定した古典idealモデルで、一つの未知座標が体上で一様、独立random oracleへの異なる照会がQ_H回という条件なら、未知座標を含む完全入力への先行照会項をQ_H/pで評価できる。実際のSHAKE256・PQ channel・nativeへ移すreduction、rushing、公開view、適応・量子・並行sessionを含む定量的評価は未完である。古典RO式をQROMへ流用しない。

### 11.3 公開拒否と活性

故障f以下でn−f正直holderのshareが元期限内に包含されれば、悪意dealer本人の協力なしに全Qを復元できる。固定Qを後から縮小して別の有効値を選ぶ自由は与えない。

native停止・検閲や閾値以上の共謀まで含め、公開された値だけを条件付けても無偏りであるとは主張しない。未成功終端は誤った成功を防ぐが、全選択的停止を暗号だけで除去しない。beaconの一意性は、LLM関数の出力非衝突性、GPU秒・電力・金銭費用、Panelの正直者存在を証明しない。

## 12. モデル採用との分離

モデル追加はBFT YES/NOだけである。MODEL_AUDITは評価を行う場合の非報酬用途であり、その実行・成功・timeoutを採用条件や自動採用の根拠にしない。MODEL_ADMISSION、MODEL_STOP、RETIRE、BurnResumeの署名権限とTB1 share公開を分離する。BFT採用票から新しい乱数を作らない。

## 13. 移行と検証

全consumerが同じcertificate、Qualification、FreezeRecord、roster、suite、purpose、原期限を確認する。既知seed・別round・旧beaconへfallbackしない。曝露journalを通常のDB undoで消さず、深いreorgや取得不能時は新規成功を保留する。公開済み秘密の未公開化をsnapshotだけで保証しない。

完全VSS、認証私信、悪意dealer、公開拒否、空batch、全用途の容量、native stable条件、再起動、曝露reorg、既受理Courtの継続を同じ構成で検証する。fixtureの補間成功を実ネットワークの全合成保証と扱わない。

### 当選候補限定Panelとの接続

新policyのPANEL freezeは、元EXECの登録に束縛され、Original cutまでに当選候補として正式受理された集合をcommitする。空集合でも既受理義務と独立ROLEの期限を維持する。 受付条件は[RFC-0004 §3](0004-fow1-execution-and-ticket.md)に従う。

### 共通役務の段階別予約台帳（実装候補・数値未採択）

共通役務の初回後継計画と通常 ROLE handover の受理時に、各 assignment の EXEC・PANEL・ROLE の交換、苦情、公開、整合確認、Ready、準備・凍結、release、certificate・終端、資料保持の各窓を予約する。合意 profile は各窓の compute Mass、transient Mass、検証作業、I/O、通信、保存量と同時 assignment 上限を固定し、ruleset はその digest を含む。全体枠は通常の台帳処理と既存 Court 義務を保護した後に TB1 が使用できる分に限る。

容量表はprofile単位で一度採択し、同じpolicy IDの再始動・通常世代交代で再利用する。各Nodeは選択親の既存予約、期限、署名済み計画の固定長・人数・最大件数から同じ受付結果を導く。論理I/O・保存量は規範encodingのbytesで扱う。VPSの空き容量、DBの書き込み増幅、CPU・RAMの観測値を受付条件に含めない。運用監視とバックアップに必要な物理資源の管理は各運営者が行う。

4席の共通形式では後継計画512 B、通常交代schedule開示400 B、TB1RCV03の完全な初回carrierは最大30,749 B（旧席4署名）。EXEC・PANEL・ROLE各用途の公開VSSで保持対象となる相異なる苦情・訂正・整合・Readyのpayloadは、最大48×4,908＋16×5,040＋16×4,772＋16×4,839＝470,000 B／用途。これら4種の3用途合計は1,410,000 B／割当。署名済みの元資料を共有する場合も、その資料を参照する最後の責任が終了するまで保持する。公開VSS以外の資料、既存Courtの予約、同時保持する世代も各上限に含めて比較する。保持世代数の上限に達したときは新規割当を保留し、既存資料・元期限・Bond拘束を保全する。

同じ時計上では半開区間の重なりを合算する。blue score と DAA の将来の進み方は独立に扱い、それぞれのピークを資源次元ごとに加算する。保持期限後も当該 assignment の未決事件がある間は資料保持枠を残す。予約行と有効索引は選択枝上の計画受理と同じ差分に書き、同一 assignment の二重予約を拒否する。各用途の予約 commitment はその行と用途を識別する。

後継認証を含む新規profile（TB1HCR01）では、公開carrierの各段階でcompute Mass・transient Mass・搬送bytesのすべてを満たす整数件数を用いる。blue幅Wの窓で最大N件の記録を扱う場合、1ブロックあたり少なくともceil(N/W)件の完全なpayloadが搬送枠に収まる必要がある。release batch・証明参照・共同Ready・ROLE freezeには、各々の段階で少なくとも1件分を予約する。このpayload下限に私信の再送、ネットワークヘッダー、既存Courtの資料供給量は含まれない。

TB1HCR01の段階8は、各用途について4種類の公開VSS資料の最大件数を同時予約する（470,000 B）。ROLEには初回認可証跡の最大31,073 Bも加算する。各下限を設定読込・新規割当受付・署名前レビューで検査する。これらの値は公開VSSと初回認可の下限であり、公開profileの保持枠は他の有界な保持義務も収容する。

ROLEの段階8には、候補を固定する台帳行と後継4席を記録する台帳行の両方を予約する。前者は署名対象の候補上限を N として 489 + 132 × N B、後者は784 B。設定読込時は最小構成の4候補、署名前の継続計画審査とROLE freeze受付時は当該freezeの上限Nを使う。適格者集合が上限を超えると従来どおり受付を停止する。 さらに4席の運用鍵登録は1割当につきROLEで一度予約する。各席のbinding本文3,045 Bと受理block・blue scoreの72 B、4席合計12,468 Bを同じ段階8に加える。初回の鍵commitmentと後続の鍵登録本文は別々の台帳行である。

TB1HCR01では、各用途の私信交換、苦情、訂正、整合確認、Ready、release、certificateの各段階で署名検証または復元を行うため、検証作業列に正の予約を必要とする。EXECの準備・凍結段階では共同ReadyがEXECとPANELの選択履歴を再検証するため、この段階にも正の検証作業枠を確保する。設定の読込時と割当の受付時に検査する。あるroundで苦情が生じなかった場合も、その計画が許容する苦情の処理枠は事前に確保する。検証作業の単位と十分な予約量は採択時に対象処理に基づいて定める。

testnet-12のTB1HCR01では[採択済み段階表](../evidence/palw/testnet12-tb1-stage-policy-ready-replay-candidate.json)を使用する。stagePolicyId は `c1667795e9b7244945c5b42ec80a86d42800b05a661d6b19572bd44939609774a78cd8399158210039bb7891fefef4c32dbc4bc8a3a8ebf31236b84b0501b830`。開いた割当は最大3件。partition は compute Mass 100,000、transient Mass 260,000、検証作業16,384、論理I/O 128 MiB、搬送4 MiB、保持9 MiBとする。既存Courtを含む予約を保持し、新規割当が上限に収まらなければ受付を待つ。有効化DAA・対象anchor・後継計画の認可は別途確定する。

初回testnet-12の共通役務、初回復旧、現行プロトコル（`palw_current_protocol_v1`）には同じ発効DAAを使う。MAD2・MOE3市場移行、旧DNS投票終了、Finalの公開資料検査、旧POSITION償還、新規受賞原資照合がこの切替に従う。既発行原資には元契約が適用される。実装統合・ビルド許可時に4台から観測した最大virtual DAA＋512を固定し、試験・配備が間に合わない場合は境界を再審査する。具体値と公開有効化は未確定。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

Gate C用途のTB1はEXEC・G14 PANELとは独立の秘密材料と用途別domainを使う。対象Original、元G14承認、母集団、割当・費用・期限を最初の正直なshare公開前に固定する。abortも一試行を消費し、公開済みの他用途seedや対象Claim自身の将来creditで代替しない。凍結・曝露journalは元世代に保持する。 [RFC-0011](0011-gate-c-and-consensus-credit.md#gc2新規契約)。


### 隔離R13の新規TB1役務契約

対象は隔離P2のR12保存点（blue 3,951、DAA 1,975）を祖先とする新規後継契約である。候補境界は隔離DAA 1,976。既存の外枠、6個のblue cut、登録期限、Bond、証拠保全、前任3席の世代引継ぎ承認を従前の署名で検証する。次世代に選出された各席は、Bond所有者と役務鍵で元の鍵登録内容と細分日程のdigestに署名できる。元の外枠での役務を引き受けた4席すべてが同じ内容に同意すると、初回の新規予約でその細分日程を拘束する。1席でも従来の日程を選ぶと元の外枠を全量予約する。署名済みの既存世代・成立済みの予約は元の記録で処理する。

EXECとPANELは元のrelease開始を起点に、short-freeze証明、release batch、publication証明の順で非重複のDAA半開区間を使う。境界オフセットはEXECが3・10、PANELが3・12。ROLEは3・11・21で分け、最後の区間を後継認可に用いる。short-freeze、publication、後継認可は元のstage 7資源を、batchはstage 6資源を使う。固定した外側の期限までに全役務の区間を取れない契約は細分方式に同意できない。候補の本体を載せるDAAと祖先の元batchを個別に検証する。窓の幅から選択ブロック数を推定しない。前段の正規証拠・選択祖先・署名者数・資金を従来どおり必要とする。将来の実履行は実際の選択履歴で測る。

一時Massの物理上限500,000、通常処理分100,000、1ブロック1マーカーを維持する。公認した各窓の予約量と既存TB1・Court・Gate Cを照合する。4席分の新規同意行を元ROLEの保管枠から確保できる場合にのみ新版を使用できる。再起動と同期では選択された鍵登録、元の前任・割当・外枠、同意digestと正規化した予約を照合する。

### GC2の段階別搬送予約

short-freeze、release batch、publication certificate、必要な後継認可は、署名済みの順序・依存関係に従い個別に予約する。別の選択ブロックで期限内に履行できる段階は、非重複の半開区間に割り当てられる。各窓に実取引、付随署名、検証・保持の上界を含める。同時に使える窓の需要はRFC-0014に従い合算し、通常処理と既存Courtを含めて受付時に検査する。独立乱数、元の外側期限、近接する窓での包含条件は維持する。隔離R13の数値は当該隔離契約に適用する。

### GC2と共用するROLE・世代引継ぎの枠

選択枝共通マーカー予約を採用した新規契約は、[RFC-0014の共有暦](0014-exec-schedule-and-capacity.md#tb1gc2の選択枝共通マーカー予約)にROLEのfreeze、release、publication、後継認証、切替に必要な搬送枠を段階別に確保する。各段階のblue条件、DAA区間、前段の実受理、後継鍵登録、前任3席による同一計画の認証をそれぞれ検査する。予約済みの枠があっても、選出や鍵認証に先行して秘密材料を公開しない。

第4世代の署名済み日程と元のEXEC受付機会は元契約に従う。共通暦への新規受付に必要な保護枠を確保できない場合は、その契約を受け付けない。次の未署名世代を準備できる場合は、後継選出・鍵認証の依存関係が許す範囲でROLE準備を早め、後継切替までの枠とGC2完了までの担当席の有効期間を署名前に照合する。署名済み外枠、選出結果、定足数、用途ごとの乱数と曝露journalを維持する。


### 隔離TB1KEY05のEXEC・PANEL公開条件

保管済み第4世代の次の未署名割当から、選出された4席がTB1KEY05を選択できる。各席のBond所有者と運用鍵は、選択枝の前任、割当、席、元日程、役務条件、GC2PLAN6の方式に署名する。旧方式の鍵登録がある割当に新方式を適用することはできない。前任3/4席は元計画と4席の同意digestから算出した後継計画IDに署名する。後継の役務開始にはこの認証と通常の世代切替の実受理を要する。

EXEC・PANELの元freezeは元のblue cutと一致し、元のrelease開始DAAより前であることを要する。short-freezeは元のfreezeに続く実際の選択祖先3辺を確認した後に搬送できる。releaseには同じ枝のshort-freeze、certificateには先行して受理した有償batchが必要である。最も早いblueは順にcut +4、+5、+6となる。先行役務の受理が遅れた場合や実ブロックの共通枠に空きがない場合、元のDAA上限未満の後続の候補で再検査する。DAAの増加を各辺の必須条件にしない。元の厳密なfreeze blueを飛ばした場合に別のblueでfreezeを作り直すことはできない。

1入力・1出力の有償取引について用途別payload、ML-DSA-87署名、計算・一時Mass、実UTXOからのstorage Massを検査する。storage Massの上限はその用途・phaseの署名済みcompute/transient Massの大きい方である。実際の搬送時にTB1の専用分、通常処理、Court、他の有償枠を差し引いて照合する。将来の空きブロック全てにこの役務のMassやマーカーを計上しない。ROLE・後継鍵・HCR・切替は従来の有償日程を持ち、既存TB1KEY02・TB1KEY03は署名時の条件に従う。復元では同意、元予約、後継の元計画と3署名、前任からの選択枝の辺を検査する。


### 隔離TB1KEY06の既定日程と実受理による進行

2026年12月9日のユーザー承認に基づき、隔離P2の保管済み第4世代を引き継ぐ新規の未署名割当へ適用する。新任の4席を選ぶROLE結果、前任契約、前任者の責任期間と元期限を検証した上で、profileの既定規則が導出した一つの後継日程に、4席の所有者と運用鍵が同意する。既存割当の履歴再生・精算は当該割当の署名済み形式を用いる。

隔離既定規則V1はDAA 2,630から使用する。最初の対象は選択済み第5世代割当 `1733a011e38aaa170c957be1a1396daa42a8be3297c5cf7facb55d169be673c54b860e1c289fdd61860709d9ce163935c8c91694707a42a170dfb7f3ac719747` である。blue 5,259／DAA 2,629の4台照合で、この割当に関する鍵4行・鍵受理点4行・同意4行・提案・authority・予約の15行が未登録であることを確認して採択する。対象割当と発効DAAをrules_idへ含める。この割当には発効前の旧形式による新規鍵登録も認めず、発効まで待機する。以後は認証済み前任割当がKEY06提案を保持する後継へ同じ要件を引き継ぐ。系統外の既受理契約は元の形式で処理し、全世代を遡及してKEY06へ変更しない。前任の提案と同意は後継の責任・復元に必要な間保持する。

TB1KEY06は新規鍵登録本文と472 BのDefaultScheduleProposalを含む。提案は導出元の認証済み状態点source_parent（64 B）、rules_version（u64、8 B）、ScheduleOpening（400 B）の順にBorsh符号化する。ScheduleOpeningは3用途の各6個のblue cut、release開始DAA、終了DAA、用途別freeze policyおよびblue／DAA strideを含む。所有者と運用鍵の署名は新版のdomainを使い、隔離profileのfamilyと履歴anchor、前任のauthorityと割当、選択済みROLE freezeと抽選結果、後継世代、元のcommitted opening、提案openingの全バイト、GC2PLAN6の役務条件へ結合する。運用鍵の証明packetはTB1KPF06を用いる。3用途のchannel所有証明には元の鍵登録本文を用いる。

**署名前の日程導出。** 一つの版付き既定規則をprofileに定める。許容するblue・DAA範囲、探索上限、各段階の余裕と候補の決定順はprofileが持つ。通常の利用者、役務者、CLIによる段階別の日程指定を設けず、同じ選択親と予約状態から一つの日程を返す。元のsuite、freeze policy、正のstride、各用途の終了DAA、世代の役務期間と証拠期間の範囲で、既存予約と併存し、用途内の順序と最小搬送機会を満たす最初の適格な日程を導出する。成立条件を満たす日程がなければ理由と再照会条件を返す。DAAの観測速度を合意上の保証に使わない。[RFC-0014の既定日程と共有枠](0014-exec-schedule-and-capacity.md#tb1後継契約の既定日程と共有枠)

**署名と受付。** 新任4席と前任3/4席は同じopeningを認証する。導出元の認証済み状態点、profileの規則版と全探索定数のrules_id、元割当、openingを契約に結び付ける。通常RPCの選択tipとその認証対象状態点を区別し、状態点が当該tipの選択祖先であることをNativeで確認する。署名前照会と合意受付で導出元を確認し、受付時は実際の選択親から署名済み日程の容量を再照合する。前提が失われた日程は受理せず、別の日程に署名を付け替えない。新規EXECのOriginal、別ブロックのG14、その後の独立GC2までの順序も署名前に照会する。

**実受理後の進行。** blue cut、release開始DAA、終了DAAは、元契約で定める段階の開始条件・境界として検査する。厳密なfreeze blueを持つ契約はその位置で集合を固定する。Releaseは同じ選択枝でのfreeze・short-freezeの実受理、所定の確認深度、元の公開条件を満たしてから進める。Certificateは対応する有償release batchの実受理後に進める。通常workerは最初に利用できる適格な搬送候補を使い、各段階の実受理を記録する。枠不足時は元期限内の後続候補を検査する。成立せず期限に達した場合は元契約の未成功終端、資料保持、責任、返還・精算に従う。公開済みshareを別freezeに再利用せず、署名・曝露ロックを維持する。

最初の有効なKEY06は割当IDに対応する一つの不変な472 B提案行を保存し、後続3席も導出元・規則版・openingの全バイトとdigestを共有する。初回受付は選択枝上の導出元状態から既定探索を再実行し、最初の適格候補と一致することを検証する。受付親が進んでいる場合も、元の認証済み導出状態を参照し、実受付親で容量を再検査する。後続の席は既受理提案を再導出・差替えしない。既に別形式の同意を持つ席、同じ割当への異なる提案、成立済みのauthorityまたは予約を持つ割当は拒否する。元ROLEの保存予約には472 Bの提案行とキー・符号化overheadを計上する。署名journalは同一割当・席の元の識別子でロックし、再送は同一本文を照合する。

前任3/4席は、4席の同意と既定規則で導出したopeningに基づく後継計画にHCR01の認証を行う。署名対象のplanは新版の同意digestを含み、scheduleは既定規則で導出したopeningのcommitmentと一致する。通常CHOと容量予約は同じ日程を選択枝で受理する。4席の同意、前任3署名、実引継ぎ、実予約がそろった時点から、その新任割当はGC2PLAN6と条件付きEXEC／PANEL公開を使用する。

復元・reorg・IBDでは、KEY06本文、4席の同意、提案行、元の前任開示、選択結果、HCR署名、CHOと予約を双方向に照合する。各変更は既存のreversible deltaに入れる。署名・曝露journalは通常のDB巻戻しに含めず、既存の責任資料を当該契約の終端まで保持する。公開testnet-12のprofileとFenceはネットワークごとの公開採択に従う。

## 最小検証GC2との接続

最小検証GC2の600秒周期では、EXEC・PANELのroundを役務世代から区別し、通常のROLE引継ぎと並行して次の仕事の準備を進める。GC2再実行席の1席化は、TB1のVSS・freeze・独立用途・公開証明・後継認証に必要な定足数を変えない。採掘周期と容量は[RFC-0014](0014-exec-schedule-and-capacity.md#最小検証gc2の600秒周期と容量)に従う。

## 共通ROLEの新規割当と期限索引 V2（2026-12-12 採択）

共通ROLEの初回復旧と後継の各割当は、選択枝で当該割当を受理した時点の合意規則で識別する。新しい版の発効条件を明示した場合に限り、境界を含む以後の新規割当に、受理時点・元の割当・各席の責任lotを結び付ける版情報と専用の期限索引を作る。受理前の準備、現在の先端時刻、後から到来する満期を版の判定に使わない。

旧割当とその係争は、境界を越えた後にも元の規則と索引を維持する。新規則の対象に移し替えない。後継を新規則で受理しても前任の責任を引き継いで解除しない。旧契約だけの状態・署名・state rootの再生を維持する。公開網の発効DAAと有効化は別に決定する。未指定のprofileは従来どおり動作する。

各席を元の証拠期限、割当ID、席番号の昇順に検査する。適時に開始した事件が残る席は期限索引から除き、最後の事件が終端した際に元の版と期限に戻す。新規則の事前検査、受理順再生、空ブロックを含む確定処理は同じ親・同じ順序で1遷移につき最大4席を処理する。残りは以後の遷移で処理する。解除の会計は [RFC-0012](0012-bonds-budgets-and-slashing.md) に従う。

### T12 PQ境界と役務の継続（2026-12-14）

RFC-0001 §10・§11の方式・用途・世代を選択親のpolicyと照合する。新sessionの秘密通信にはML-KEM-768とAES-256-GCM、用途別認証を使用し、既存session、元のVSS、席、抽選、独立性、期限、原本を変更しない。ML停止下で事前の独立資格だけを使う限定復旧の通信・TB1・包含を検証する。必要な役務を実行できない場合は保全停止し、定足数変更・平文への切替を許さない。

### §9.2 補足　Ready不足と凍結失敗の区別（検証手順、公開規則は未発効）

1. ROLE、EXEC、PANELごとに、選択枝上の割当・用途別round、実際の整合性段階の終端、各dealerの同一transcriptに対する異なるholderの受理票を追う。同じ席の再送、異なる終端・異なるtranscript、未受理の原本を合算しない。4席構成では3席以上が揃うdealerが3者以上必要。件数から算出する値は適格数の上限。正式判定にはネイティブの署名・資料・受理・原期限照合を要する。
2. 交換打切り、Ready受付終了、凍結候補の生成、原資予約、署名、伝播、収録、受理子の観測を別々に記録する。空のpoolから残高不足や資料欠落を推定しない。再編、取込世代変更、親変更時には古い観測を送信許可に流用しない。
3. 隔離の加速時計だけは、部分受理後で受付中の同一親に限り、空の許可を出す前に既存の伝播待ち時間内で一度だけ到着を観測できる。通常取引は妨げず、親・期限・監視条件を再検査する。公開ノードの時計やチェーン進行を止めない。受付終了後の延長、署名の作り直し、定足数の緩和は禁止。
4. 失敗時には、資料未到着、原本未作成、未伝播、未収録、未受理、観測不足を区別する。公開相当の進行でも必要なReadyと凍結が両立しない場合、日程の採択を保留する。次版の検討対象は、各段階に必要な独立入力と検証・搬送枠の事前予約、親に依存しない資料準備、受理済み義務を優先する役務処理である。成立不能時は既存の認証済み後継・非常復旧の条件に従い、BFTによる代行、任意の再抽選、初回権の再発行は認めない。
5. 開発用の搬送試験は世代番号に依存させない。実台帳の有償Jobは配賦発効、実額予約、役務の実受理と原期限を検査する。短期試験での通過は6交代、BFT停止下の完全再実行、同一Final、再編・再起動・IBDの代替にならない。

### §9.2 補足　役務資料交換の進行性と検証の分離（実装候補、公開未採択）

- 開始時の割当、用途・round、整合終端、取込世代を区別する。4席では自席分を除く配布12方向と相互確認48方向を分け、打切り前後の欠落、検証失敗、再送、処理時間を記録する。席ごとの封印ファイルの存在は診断専用。中身の検証、原本、受理子、定足数の代用にしない。
- 選択親が頻繁に更新されても新着処理で未完の送信を飢餓状態にしない。受信・送信にそれぞれ処理機会を割り当て、送信先とdealerを巡回する。全役務を合わせた同時接続数、転送量、CPU、保存上限を維持し、同一資料は原本を冪等に再送する。署名済み原本、既存義務、期限のある受理処理を保護する。
- 親変更をまたいで利用できる候補は親に依存しない不変の交換資料に限る。保存前に同一取込世代と選択枝上の祖先関係、元の割当、認証された両端の席・鍵、用途、round、契約、現在の段階と原期限を再照合する。確認できなければ隔離して再取得する。異なる枝、期限切れ、取込中の資料を採用しない。Ready、署名、予約、送信許可、台帳書込は当該選択親で再検査する。
- 隔離の比較試験では空の親に限り既存の交換枠の残時間を開始直後に使える。取引到着で譲り、観測件数で時計を制御しない。通常速度と親が更新され続ける条件で再検証し、再起動、再編、取込、重複、欠落を比較する。親固定時のみの成功は公開条件の達成に含めない。
- 開発時のClaim搬送・G14状態遷移、正規の有償推論・選出1席の完全再実行・Final、六交代の連続性を別々に判定する。開発検査に固定世代の到達を要求しない。実走は配賦発効、資金・検証容量予約、EXEC・PANELの期限を満たす最初の機会を使う。異なる会期の成功を無人一貫実証として合算しない。

### §9.2 補足　隔離検証の時間予算と再試行判定

1. 準備開始、原資確保、役務起動、各世代の受理子・交換打切り、最初の有償機会、worker起動、Claim、G14、Finalを分ける。各時点の正規選択先、Blue、DAA、合意時計、起動からの単調実経過、準備・運転の残時間、停止理由を対応付ける。再起動で準備予算を再設定しない。
2. 署名や送信を伴わない入力・受付境界、模擬搬送、ローカル再実行、隔離実台帳、公開4台を別の証跡にする。合意時計の倍率を機械の実処理速度に換算して実走可能と判定しない。実経過に通信、選択確認、再構成、署名、支払・役務競合を含める。DAA停滞時や不十分な標本では到達時刻を未定とする。
3. 同条件で準備上限を超えたときは、目的と変更した要因を明記して再試行する。単一段階の比較試験はその段階の実測を目的とし、前段の速度から後段の成立を保証しない。不達の理由を合意の待機・検証側の処理時間・機能不成立に分類し、判定不能は保留する。元の合意期限、準備上限、終了余裕を変更しない。

#### 新規隔離会期の後継日程検査（2026-12-25、公開未採択）

前任ROLE結果のBlueを R、後継開始の受理子を辺0とする。Rと辺0の距離を過去の実測値に固定しない。正規の選択辺ではBlueが1以上増加するため、辺 n のBlueは R+1+n 以上。新規の隔離316 DAA試験で使う各用途の開始・4段階終了・最早確定の6境界は、署名前に相対下限 b と規則上の最大shift s が b+s ≦ 1+n を満たすよう事前検査する。全用途と全shiftを検査し、成立しなければ開始を拒否する。整数の表現範囲は実際の親でも再検査する。

これは隔離試験用の十分条件であり、実際の成立には元の鍵登録・引継ぎ、各段階の容量、Ready、選択受理子、独立したDAA窓が必要。Blueの飛越、DAA超過、応答不足、搬送競合で成立しない時は原契約のまま停止する。前任結果の再選択、確定後の日程補正、原期限延長、旧世代の責任・支払いの解放は行わない。

<a id="independent-rounds"></a>
## 継続する独立ラウンドの設計（2026-12-25、隔離検証案・未発効）

[判断理由](../adr/0006-threshold-randomness-and-custody.md#independent-rounds)。
委員会の任期、乱数の公開、Jobの進行を分ける。任期内に複数のラウンドを処理する。
用途ごとの第n回は、前回のseed、証明書、成功、タイムアウトのいずれも入力に取らない。
既存の§1〜6の故障予算、完全VSS、独立した秘密、署名、公開前の対象固定、安定性検査を維持する。
本節は旧TB1の解釈、既署名の日程、現行FastFinal600の定数や旧wireを変更しない。

### 誰が、いつ、何を一意に決めるか

1. **任期**。正規選択台帳にある有限の役務契約が、ネットワーク、版、委員・鍵・任期、担当する半開の通番範囲、準備期間、期限、原資、容量を拘束する。用途と通番ごとに有効な担当は一つ。後継は任期中に準備し、元ROLE選出、鍵登録、前任認証、資源の裏付けが揃った境界で新規担当を切り替える。準備期間は重ねても担当範囲は重ねない。旧契約は元の担当、公開義務、責任と期限で完了させる。任期の自動延長は禁止。
2. **準備**。合意時計と採択された原点・周期から通番を直接求める。加減乗算の範囲外、空の期間、権限外を拒否する。既存の CycleLeaseV1、CyclePlanV1::round_refs、ExecutionRoundRefV2 を参照し、用途・通番・元の割当・選択起点・文脈・窓を固定する。選択起点と文脈は最初の準備前に確定し、後から別の親で差し替えない。新しい意味には別profileと署名domainが必要。各用途の有限な先読み範囲を不足順に補充し、不足回の再送を待たず別の回も進める。空の回を埋めるための過去分の生成は禁止。
3. **受付**。Jobの正規受理位置と固定規則から最初に対象となる未来のEXECと後続PANELを一意に算出し、両方のReady、原資、担保、通信・収録・検証・保管・Court容量、元の上限を同じ選択親で照合して原子的に予約する。範囲は半開、境界の同値は次の窓、同じ位置では合意順を使う。Ready到着順やローカル時計で決めない。両方を保証できなければ新規受付のみを保留し、同じ受付位置から他の候補を探索しない。未受付の再試行と受理済みの再抽選を区別する。
4. **公開**。各回の状態は準備中 → Ready確定 → 対象凍結 → share公開 → 証明書受理。各段階の実受理を確認して進め、元の期限を越えた未成立分は失効させる。Blue完全一致待ちを置かない。EXECでは入力と候補、PANELではEXEC後の署名済みOriginal、候補集合と重みを固定する。後者の対象はJob受付時には未確定であり、PANELの予約は公開許可にならない。両方とも安定した正規freezeの確認前に正直席はshareを出さない。G14再実行、異議、Court、Finalは元の契約に従う。
5. **局所停止**。失敗回は元の期限で処理し、同じJob・Ticket・Claimを他の回へ振り替えない。原因が特定回の不調に限られるなら、別の正常な回と既存決済を進める。共有の鍵・台帳・担保の矛盾や安全性違反では影響する範囲を全て停止する。全席失効時は既存の事前認証済み復旧計画を一度だけ消費する。条件不足では新規供給を停止し、BFT票、過去seed、block hashによる代替を禁止する。

### 受付窓と進行の分離

隔離案では固定原点 O、周期 P > 0、受付終了オフセット 0 < C ≤ P とする。T は正規受付位置の合意時刻であり、T < O なら受付前。k = floor((T − O) / P)、T < O + kP + C なら対象は k、それ以外は k + 1。末尾の空白に受け付ける場合も次回分を先に予約する。先の対象を重ねて予約できないprofileはその空白で受付を閉じる。計算は全て検査付き整数で行う。EXECとPANELは同じ通番に別々の秘密と公開窓を持つ。各回の受付終了以降にだけ対象を凍結し、公開開始後の追加入力は拒否する。実受理の遅れで固定済みの上限を越える場合は次回へ移さない。

未来の通番だけで新しいJobを許可しない。正規の任期、選択起点、Ready、署名済み契約と全資源が前提となる。新規需要がない期間は過去の空回を追い掛けず、再起動時は当期の有限窓と未決義務を別々に復元する。期限の近い既存公開・Court・後継の保護枠を先に確保し、余力で独立した回を公平に処理する。欠落した私信の待機中に他回の送信枠を保持しない。既存ノードの上限を超える並列度や、同一席の回数に比例する無制限キューを認めない。

### 乱数の成立条件と障害の境界

- 各用途・通番・dealerに独立した新鮮な秘密と多項式を用いる。準備するのは未公開の材料。準備時点の既知の値、前回のseedや公開IDの再ハッシュから未来の乱数を作らない。ROLEと他の用途も分離する。秘密の保護期間は先行準備開始からであり、準備を増やすほど同時侵害・保持量の評価範囲が増える。
- §1の4席例では f=1、秘密復元 t=2、公開証拠 q=3。正直な寄与を含む適格dealer集合全体と終了記録を選択枝で一意に固定する。最初の正直shareより前に対象を変更不能にする。3件目の到着まで秘密とは仮定しない。署名と公開位置を検査済みの相異なる席だけを数え、全適格列の整合する復元を要求する。到着順、提出部分集合、署名バイト列をseedの選択肢にしない。証拠の集合が違っても同じ正当な復元ならseedは一致する。
- 必要な正直席が元の窓内に通信・収録でき、十分な容量がある場合に進行を求める。1席の離脱時でも必要なVSS交換の完了と有効な3席の証拠が条件。準備前の離脱、閾値割れ、選択枝の停止や全体検閲での常時供給は保証しない。複数回の同時実行における漏洩、選択的な公開拒否、偏り、再編は独立の審査事項。
- 署名・曝露は送信前に永続化する。再起動では元の原本だけを再送可能とし、再編時は台帳上の予約と受理をundo/redoする。既曝露の秘密と署名履歴は巻き戻さず、同じ回の別freezeへの署名や材料の使い回しを防ぐ。旧回の未決・証拠維持期間が終わるまで先読みで上書きしない。

### 検証と導入

[独立回の検査](0020-devnet-release-and-migration.md#tb1-direct-round)を先行する。現行候補の600秒周期・2回先準備を比較の基点とする。24時間任期、半期で後継準備、30〜60秒周期、8回先準備・残り4回で補充は隔離比較案に限る。周期短縮はVSS各段階と推論、PANEL、資源の同時上限を再計測してから判断する。署名条件・採択・移行検査と新規契約向けFenceを満たすまで公開無効。

#### 隔離用の実装対応（未発効）

有償DevnetのMinimalGC2を前提に、既存profileに署名済み役務版2を組み合わせる。委員4席のownerとworkerは専用domainで署名する。plan版3の用途別文脈は基底profile、任期ID、通番、用途に固定する。任期の選択起点とJob集合の選択親を別に検査する。従来の役務版1、plan版1、Original後のreview版2を再解釈しない。

隔離比較のため P=600,000 ms、C=540,000 ms、Oは基底profile原点とする。受付窓kの実行通番はk+1、締切同値ではk+2へ移る。準備開始は実行の2周期前。現時点で交換可能な回だけを生成する。両Readyの受理後、同じ選択親で全拘束を検査し、1通番1件に制限する。最終60秒を集合固定とEXEC closeに残す。計画段階のregistration_setは担当の識別に限り、EXEC契約のregistration_setは後段の実Job列から作る。原期限切れの入力を別の回で復活させない。

PANELは当該JobのOriginal支払、署名済み実行記録、候補・重みの固定後に公開する。G14はこのPANELだけを使用する。既存のMinimalGC2のGateCはOriginal後の独立した役務を維持し、同時に準備される旧G14側には公開権限を与えない。失敗時の代替抽選はない。公開用の版、周期、任期、発効点を決めるものではない。

隔離候補の版2では、署名前に任期の受付行、4席の役務拘束と索引、最初のEXEC・PANEL両方の準備枠を同じ保持量上限に収める。受付行は既存の符号化、準備枠は通常の開始判定の上限から計算する。運転中は実使用、保護残、未記録の準備予約、残余を分けて観測する。これは最初の準備に必要な条件であり、後続Jobの受付や進行を保証しない。署名済みの旧履歴の受理条件は変えない。

#### 独立回のJob受付における検証数と期限（隔離版2、未発効）

Jobの検証枠は受付から確保する。独立回の受付または独立回の未引継ぎ予約がある場合、次の和を、参加する各契約の max_active_reviews の最小値以下とする。①選択枝上の実行中の検証数、②検証費口座が有効でWork未結合のJob数、③今回の新規Job数。②は同じサービスを使う旧版も含め、EXEC未成立が確定したJobとOriginal手数料解放済みのJobを除く。Originalの支払いだけでは解放せず、Work確定で②から①へ一度だけ移す。支払残だけの口座を①と重複計上しない。検証枠の解放は経済責任を解放しない。

受付とEXECのDAAが候補凍結の署名済み期限以上なら、以後の凍結が成立しない。通番開始時刻をSとしてPANEL公開下限 S＋240,000 ms と、最早Original S＋210,000 ms を起点にしたGateCの証明書上限がともに検証期限より早いことを要求する。実際の凍結でも固有時刻で再検査する。Original用coinbaseは検証手数料と同じく、短縮を前提にせず両成熟下限を満たすものだけを新規予約する。公開条件と旧役務版1の契約は変更しない。

<a id="tb1-progress"></a>
### 初回から継続して進行するための境界（2026-12-26、P0・Mainnet初回必須、公開未発効）

[選択辺契約](#selected-edge-contract)を初回復旧の最初の割当にも後継にも適用する新しい版を要求する。固定Blueを必要とする採択済みG1-316、既存の同意、旧割当、旧履歴は元の規則で検証する。新しい規則ID・署名対象、初回・後継の日程、予約形式、発効境界を揃えて別途採択する。隔離用フラグの公開許可やG1-316の暗黙の置換を禁じる。

1. 初回は初回復旧、後継は後継開始の正規受理子をそれぞれ辺0とする。起点ID、選択親子、状態rootと割当を記録する。以後は選択親子を1辺ずつ数える。Blue下限、各段階の辺数、DAAの半開区間、最大辺数を独立に守る。Blueが複数増えても1辺、DAA据置でも1辺。指定Blueの出現待ち、欠落辺の補間、結果を見た後のfreezeの選び直しを禁じる。
2. [収録の事前保護](0014-exec-schedule-and-capacity.md#tb1-carrier-protection)に従う。共同Readyの実受理を観測した後でのみ、受付窓と全資源が揃った最初のJobを開始する。EXECとPANELの秘密・対象固定・公開順序を分離する。
3. 初回の完了は同一JobのOriginal、正規選出された生成者以外のG14一席の完全再実行・承認、元契約の異議・Court条件を満たすFinalの選択受理で判定する。後継準備、交代回数、受賞、第二のJobを条件にしない。ROLEの有効期限内で後継準備を並行する。交代後も未決の責任・担当・鍵の有効範囲・原期限を元の契約に固定し、新担当による代行や再抽選を認めない。
4. 役務、資金、容量、選択履歴のどれかが未確定なら依存する新規受付を止める。独立して成立するROLEの保護を維持する。復旧には既定の認証と一回性を要求し、BFTの代理署名や手動の期限延長を認めない。再編時は取り消した辺と受理・予約を同じ履歴へ戻し、既署名・曝露記録を保持する。

開発中の差分検査、公開復旧前の統合検査、公開Finalは[RFC-0020](0020-devnet-release-and-migration.md#tb1-stage-recheck)に従って別々に判定する。

[3網の同値検査](0020-devnet-release-and-migration.md#palw-network-parity)では同じ公開履歴の進行パターンに対し、新規版とG1-316を別の試験にする。指定Blueが欠ける例で、G1-316は完全一致を要する段階を未成立とする。新規版は初回・後継とも実受理からの辺数と上記の全条件で判定し、Blue飛越だけで未成立にしない。凍結辺の欠落や原期限超過は救済しない。網名で二つの規則を切り替えず、各版の適用範囲と発効を検査する。

<a id="resident-service"></a>
## 常時稼働する役務と最初の適格ラウンド（2026-12-26、Mainnet初回必須、未発効）

[ADR-0006の決定](../adr/0006-threshold-randomness-and-custody.md#resident-service)に従い、[独立ラウンド](#independent-rounds)と[初回からの選択辺](#tb1-progress)を通常の有償経路に接続する。**常時稼働とは、有限の任期内に次の仕事を受けられる状態を保つこと**。初回と後継に同じ状態遷移を使う。任期開始から一定数のDAAが経過することや、第n世代への到達を新規Jobの受付条件に加えない。必要な共同Ready、対象凍結の安定性、各公開窓と原期限は必ず検査する。

### 実装の責務と取引順序

| 担当 | 仕事の到着前 | 選択台帳で進める処理 |
|---|---|---|
| 役務ノード（Holder） | 期限内の委任と鍵を照合し、EXEC・PANEL別に未公開の材料を有限個だけ補充。完全VSS、通信と保管の検査、共同Readyを先行する | 任期・用途・通番・対象が一致する凍結を検査後、その回のshareだけを公開。ROLEの後継準備は並行する |
| Miner・Job受付 | 対象モデル、資金、担保、検証・搬送容量の不足を先に検出する | 正規の受理位置で未来のEXECと後続PANELを一意に決め、[全資源を一括予約](0014-exec-schedule-and-capacity.md#resident-latency)。入力凍結後のEXECで推論し、署名済みOriginal・Claimを提出する |
| 検証候補 | 対応するモデル・実行規則の版と内容を照合し、資源上限内で事前ロードする。選出前に担当権限を与えない | Original・Claimと適格集合・重みの固定後、独立したPANELを公開。生成者を除く正規選出のG14一席が対象を完全再実行し、一致した場合のみ承認する |
| 検証ノード・Final提出者 | 未処理の義務と提出費用を復元する | 正規の署名、対象、期限、公開資料要求、異議・Courtと未決義務を検査し、元契約で許される最初の位置でFinalを提出。選択受理を確認する |

通番の予約と乱数公開を分ける。Job受付時にPANELの通番と容量を固定しても、対象確定前に乱数や担当者が判明する材料を公開しない。最初に規則で定まる組が不足ならその受付を保留し、観測後に別の組を探さない。モデルのロード完了やローカル時刻、RPCの到着順は合意入力にしない。モデル版の差し替え・再編ではキャッシュを再照合する。多数のノードによる投票や同一生成者の再計算をG14承認に代用しない。

### 常駐開始から受付可能になるまで

起動しただけの役務と、対象の仕事を引き受けられる役務を区別する。各ノードは次の段階を用途・通番ごとに報告する。ローカルの進捗表示に合意上の効力はない。

| 段階 | 確認する事実 | 不足時の処理 |
|---|---|---|
| 起動・権限照合 | 選択枝上の割当、鍵、委任、残り期間、担当範囲が一致する | 旧設定での送信・署名を止め、正規の割当を再取得する |
| 資料交換 | 配布者ごとに必要な行と相互照合資料が揃い、既存のVSS検査に通る | 未着と検証失敗を区別し、開いている窓で不足分だけを再送する |
| 共同Ready受理 | 正規の適格者・閾値・対象文脈とEXEC・PANELの共同Readyが同じ選択履歴で確認できる | ファイル数や相手の応答だけで受付に進めない。閉じた窓を再開せず、独立したROLEと他の回を進める |
| Job受付直前 | [G14の署名権限](0008-g14-panel-and-verification.md)と全資源を再照合する | 委員の席IDを署名者IDとして代用しない。候補や支払先をその場で差し替えず、当該受付を保留する |

通信処理は、履歴の再構成やモデル読込みを接続ごとに待たせない。検査済みの状態を再利用する場合は選択先端、取込世代、割当、鍵と用途・通番を照合し、送信・保存・署名直前に権限と窓を再検査する。再編や取込の交代で無効になった結果は破棄する。受信、再送、既存義務の提出、後継準備にはそれぞれ処理機会を残す。低速な相手への再試行が他の席やROLEの期限を使い切らないよう、接続数・待ち行列・再試行を既存の資源枠内に制限する。

<a id="resident-retry"></a>
### 常駐する受付処理の再開条件（Mainnet初回必須、既存契約には未適用）

受付処理は選択先端の更新、共同Readyの受理、予約の解放、再起動を契機に、影響する要求だけを再照合する。同じ要求への通知はまとめる。通知は処理を起こすためだけに使い、通番と受付可否は毎回同じ正規選択状態から導出する。通知を取りこぼしても、選択履歴の差分を追って復元する。委員交代の通知を待つ必要はない。

| 永続記録と選択履歴 | 再開時の処理 |
|---|---|
| 未署名・未予約で、必要なReadyまたは資源が不足 | 不足した用途・通番・資源と再照合位置を記録する。要求の有効期間内に条件が揃えば、現在の受付位置に対して一意に決まる組で再検査する。前の窓を遡って使わない |
| 署名済みで受理の有無が不明 | 署名原本、入力、送信記録を保全し、元取引の選択受理と競合を照会する。応答の欠落や再起動だけでは資金を解放せず、別通番に署名しない |
| 受理と一括予約を確認済み | 元のJob・通番・署名条件・期限を復元し、最初の未完了工程から続ける。後続のReadyや交代を理由に割当を変えない |

再編で受理を失った場合は、元の契約による巻戻し、既署名・曝露と予約の照合を先に行う。未署名の要求として再投入しない。受付保留中も独立したJobとROLEの処理機会を確保する。

### 継続運転と故障時の境界

- 任期、用途別ラウンド、Jobの進行を個別に永続化する。委員・鍵の更新では後継を並行準備し、新規受付の担当は一意な境界で切り替える。既存Jobの原契約、旧委員の資料・署名義務を保持し、現任権限の自動延長や二重行使を認めない。
- 役務停止時も正規閾値・必要資料・予約が揃う回は続行する。不足時は依存する処理を保留し、期限満了時は元契約に従う。選出者が不在でも任意の代役、再抽選、無検証Finalを禁止する。独立した次Jobは別の資金・容量があれば先行できる。
- 再起動・再編時は選択親子、割当、用途・通番、予約、凍結、署名原本と送達記録を突合し、同じ処理の未完了部分だけを再開する。巻き戻した会計と再使用禁止の署名履歴を区別する。未確認の送信を再署名せず、選択受理を再照会する。
- MainnetのBFTはモデル追加と対象モデルの新規受付停止に限定する。乱数、日常の受付、G14、Final、交代・復旧にBFTの稼働や再承認を要求しない。閾値喪失時は対象契約の事前認証を検査し、新版では[独立復旧](#independent-recovery)もその固有の根拠を要する。該当する根拠がなければ安全停止する。

実装は新規則ID、署名対象・ドメイン、契約版、合意時計、予約上限を固定し、[性能・故障検査](0014-exec-schedule-and-capacity.md#resident-latency)を経てFence以後の新規契約に限定する。隔離用の版2をそのまま公開しない。T12-EDGE-316の初回EXEC・PANELの窓、固定Blue、既存の署名と期限は変更しない。

<a id="resident-scope"></a>
### 常駐中の規則変更と署名済み委任の引継ぎ

委員交代と設定変更を別の事象として扱う。設定を先に配布すると、発効前でも起動時に署名済みの設定IDと合わず、進行中の役務を失う場合がある。新旧の設定で起動時と署名直前の両方を照合する。旧契約の処理を継続できない切替は保留する。

T12のG14候補鍵だけを変更する場合、以下をローカル委任の移行条件とする（実装候補、未発効）。

1. 発効点、G14方針、変更前後の設定・日程ID、genesis、旧役務・費用委任IDと使用履歴の照合値を一組にする。変更点を除いて旧設定を再現できることを確認する。
2. 旧署名を検証した上で、所有者・実行者・支払者が同じ移行内容を用途別に承認する。所有者を別ホストで運用する場合も署名原本と移行IDを照合する。これは既存の運用権限の確認であり、BFT決議やG14の承認を代行しない。
3. 元の委任ID、期限、通算上限を保持する。署名済みの割当件数、予約件数、予約原本の順序と内容を照合し、照合点以降に追加された消費も復元する。未確認の送信・記録欠落・他の発効点への差替えがあれば新規署名を止める。移行を理由に既存の原資を再使用しない。
4. 選択台帳で発効境界以後に新規受理したEXECにだけ新しい選出規則を使う。境界をまたぐ既存案件は受付時の規則で完了させる。再編で受付位置が変わった場合は選択履歴から再判定し、同じ受付に対する再抽選を認めない。

<a id="resident-standby"></a>
### 常駐候補の不足を交代前に検出する（2026-12-27、Mainnet初回P0、未発効）

[役務の常時稼働](#resident-service)を[委員交代](#tb1-progress)の前後で継続する。役務の運用者は次の三つを別々に記録する。運用報告で合意上の候補集合を変更してはならない。新版の[本人の引受けと繰上げ](#role-candidate-intent)は選択履歴で判定する。引受けの署名と許可された準備費用は、選出席の役務署名・支出と区別する。

| 観測点 | 検査と出力 | 許される処理 |
|---|---|---|
| ROLE凍結前 | 同じ選択親の候補一覧と管理下の待機設定を照合する。候補ごとに鍵・委任・接続先・支払入力・資料保管・期限の不足と未確認を区別する | 公開情報の照合、同期、資料を受け取る準備。未選出の席としての署名・支出・share公開は禁止 |
| ROLE凍結・選出 | 凍結位置、適格集合、正規の選出結果、担当範囲を再取得し、準備時の見込みと別に記録する | 選出された本人だけが、元の授権を再検査して登録に進む。運用者が不在席を別候補に置き換えない |
| 引継ぎ・再編 | 前任認証、後継の登録と開始、各用途の共同Ready、旧案件の残存義務を選択履歴で照合する | 任期境界と各受付条件を満たす案件から進める。選出の撤回時は当該権限による新規処理を止め、署名原本を保全する |

同一ホスト上の複数候補には、候補別の鍵、接続先、支払入力、署名記録、保管領域を割り当てる。パスの別名による重複も拒否する。同じ候補の所有者が自費で支払う場合も所有と支払の同意を分ける。共用ホスト・管理者・回線の停止で同時に失われる席をまとめて記録し、別鍵の数から独立した運営者数を推定しない。外部候補の未観測は失格の根拠にしない。

受入試験では、現任だけが起動した状態、待機者が選ばれた状態、非選出者の再起動、共用ホスト停止、選出の再編を区別する。未選出者による選出席の署名・二重予約がゼロであること、既存義務が保持されること、閾値と予約を満たす独立案件が進むことを照合する。公開T12の現行契約と使用済みの初回復旧権には遡及しない。

<a id="t12-expired-keys"></a>
### 公開Testnet12の後継鍵欠落に対する一任期の復旧例外（2026-12-27、契約固定・条件付き公開承認済み・未発効）

**対象となる事実**　初代ROLEはDAA 36,506で後継4席を選出した。認証期限36,536未満に登録されたのは席番号2のみで、前任認証は成立しなかった。§9.5、§9.6は既に認証された計画を要求する。§9.2の通常交代の期限後の案も、後継鍵の欠落時は利用できない。旧計画の失敗を維持し、[この事故に限定した判断](../adr/0006-threshold-randomness-and-custody.md#t12-expired-keys)を採択した。新しい規則が公開Fenceで発効するまで、新規受付を停止する。

**適用の限定**　旧Testnet12のgenesis、合意設定、日程、初代復旧、ROLE凍結・結果、両世代の役務拘束、4件の初代鍵・後継の鍵登録状況、前任認証辺と後継権限と交代履歴の欠如、初代の共同Readyの欠如を[公開4ノードの照合値](../../consensus/core/src/palw_state_v2/t12_expired/public-36537.json)に固定する。台帳表212の対象18キーを生バイト昇順にし、各キーと任意の値を Borsh (Vec<u8>, Option<Vec<u8>>) で符号化し、専用ドメインでSHA3-512を計算する。欠落の照会に失敗した場合、行の欠損・追加、認証済み後継、既消費、別の契約、競合する選択履歴のどれかがあれば当該候補を拒否する。部分照合資料だけでブロック受理や長期安定を認定しない。

**採択範囲**　今回の公開Testnet12の失効に一度だけ適用する。DAA 36,852以降かつ期限ブロック36,536の確定後に限り、初代と同じ4担保を新規の一任期に使用できる。全4所有者の新規同意と新鍵を必須とする。36,852は下限で、発効点の指定ではない。今回の決定は契約本文・鍵・日程の固定、公開署名、送信、配備、Fence発効を含まない。

**新契約の条件と実装候補**

1. 旧後継契約は失効したまま維持する。元の役務終了DAA 36,852より前は新契約の開始を禁止する。元の証拠期限36,996、未解決Court、費用、署名記録、担保と役務の全責任を元の規則で維持する。重複する資源を使い回さない。初回復旧権、元の乱数、元の署名・委任を再使用しない。
2. 新規の一任期について、初代契約の担保4件と順序を公開規則で一意に固定する。旧第2世代の4席の権利や負債は移さない。既存の署名条件を満たせない旧契約は開始できない。新しい契約の権限根拠は本例外を実現する規則の発効と4件の新規所有者同意に限定し、失効した前任署名、代理署名、現場での席差替え、BFT代行を認めない。契約通番3を使用する。これは、第2世代が運転したことを意味しない。
3. 規則版、事故ID、将来Fence、安定した選択履歴の起点、全日程、担保・席順、新しい4席の鍵commitmentを契約IDに拘束する。各席の所有者は新ドメインで契約ID入りの鍵登録本文に署名し、運転者は新しい署名鍵と独立したEXEC・PANEL・ROLEの各通信鍵の所持を示す。全4件、計20署名を検査する。旧役務鍵、登録済み後継鍵、所有者鍵、他席・他用途との再利用を拒否する。新しい秘密分散材料を使う。
4. 比較試験にはEDGE-316の時計と既存のG14方針を維持する。候補起点をAとし、受理窓は[A,A+16)、新しい役務終了はA+316、証拠期限はA+460。受理遅延を理由に移動しない。署名前に接続経路、相互の到達、資料保管、支払原資、全役務の容量を確認する。契約の担保と収録枠は同一選択親で再評価し、4件の拘束と消費行を一括更新する。消費キーは元の認証IDで固定し、異なる日程・署名・手数料での再取得を禁止する。再編では差分を巻き戻し、相反署名防止記録を保持する。
5. 本案を恒常的な世代交代やMainnet救済には転用しない。通常の新規Job、EXECとPANELの独立性、G14完全再実行、異議・Final、報酬制限には既存の検査を適用する。継続交代は正規ROLEと全後継鍵、前任3/4を要求する。

**条件付き公開決定（2026-12-29再指定）**　公開Testnet12専用の[契約本文](../../consensus/core/src/palw_state_v2/t12_expired/fence/enrollment-37616.borsh)を次の値で固定した。[配布時の照合](../../consensus/core/src/palw_state_v2/t12_expired/fence/release.rs)は指定された1件だけを許可する。

| 項目 | 固定値 |
|---|---|
| 契約ID | `c06fbde9bb53c4d95e9c7e5a6965ab0816a42973c6b4e4b72d7c67877c5358f4435db452264cd2e1eba7671020ff33e7526e9e4b55544d63c7a84150da710a9a` |
| 合意設定ID | `26d73ba0fff2cf38c3ef16de16188bd053b14ab951d4b4d019a8c7edcf373578` |
| 日程ID | `99ce068606b894324178df04f1b3fc2415e7c28425aaf560db061e6d58f0b1dd` |
| Fence・受付開始 | DAA 37,616、基準Blue 142,147 |
| 登録・開始の受理窓 | DAA 37,616以上37,632未満 |
| 新任期 | DAA 37,632以上37,932未満、証拠期限38,076 |
| 席順・新規役務責任 | 初代担保7、0、5、6の順、各100,000,000 sompi |

検査合格後の4台配備・発効、新4席の署名・送信に限る。運用上限は専用原資の移動272,000,000 sompi、補充手数料1,000,000 sompi、登録・開始手数料合計2,863,010 sompi、任期の役務手数料は各席56,077,332 sompi。上限を合意による自動支出と解釈しない。元の証拠と責任を維持し、36,536の確定・安定履歴、接続、保管、署名、搬送、支払い容量、未消費、再起動・再編・IBDを確認する。公開操作の承認は所有者同意の代用にならない。各段階で条件不足なら署名・開始を停止する。日程や契約の自動変更は行わない。

旧案 `01ee52e10804…` は発効も新規署名もなく受付期限36,936を通過した。旧案の指定は拒否する。新しい契約は今回の事故に限り同じ一回消費キーを使う。旧期限や過去の受理履歴を変更しない。

**実行順序**　管理4台の正規選択DAA 37,516を基準に＋100で固定する。検査合格と旧証拠保全を条件に4台の切替と発効を先行する。発効後は親・対象とも規則が有効な選択点で、同じ契約と4席の新しい正規同意を照合してから登録送信と開始に進む。同意不足時は送信しない。基準Blue 142,147に対し最初のPANEL準備点は142,183であり、2以上の余裕を要するため142,181を超える対象では開始できない。DAAとBlueの両方、残る搬送と受理余裕を署名前に確認する。

**実装境界**　[判定処理](../../consensus/core/src/palw_state_v2/t12_expired.rs)と[新契約の検査](../../consensus/core/src/palw_state_v2/t12_expired/proposal.rs)による未署名の審査は役務権限を与えない。実際の発効・4席の登録・開始・一回消費は公開選択台帳で各々確認する。

**履歴と搬送の境界**　期限の選択ブロックを `283e69a9ea932c7d93868300a22eff51ba33e33d5377b414e45e6b630438dc7caac9bf9b77dd6d0755e0db87ad07e6e8fc075b3fc8daa16e8637ac32740dee77` に固定する。審査の前後で同じ選択親、同期取込世代と確定点を確認し、既存のネイティブな `palw_tb1_recovery_anchor` によって当該ブロックが確定点の選択祖先であることを要求する。検査用状態の部分再生はこの確認の代用にしない。

現行形式の同意資料は1席33,956バイト、4席135,824バイトである。これを既存の一回復旧パケットに載せない。公開発効前に、個別の資料の受理と全件を参照する開始処理を分離し、全件揃う前の役務権限・費用の二重消費・無制限の資料保持を防ぐ。実際の搬送量、署名検証負荷、費用と期限を含む受理手順を検証するまで新設の公開経路は無効とする。

[候補資料の分割審査](../../consensus/core/src/palw_state_v2/t12_expired/parts.rs)では、対象契約ごとに4席各1件の固定長資料を順不同で受け取る。一致する原本の再提示は追加で数えない。異なる原本を上書きせず、不正・不完全な資料で他の席を使用済みにしない。復元時は保存済みの全資料を選択状態に対して再検証する。全4件の受領後にだけ契約IDと席順の資料ID計320バイトを生成し、再審査後の作業コピー上の消費記録と結び付ける。参照だけでは権限を与えない。各資料の公開収録、費用の予約と実際の署名はこのローカル審査に含めない。

**分割搬送の事前検査案（非発効）**　[搬送見積もり](../../consensus/core/src/palw_state_v2/t12_expired/transport.rs)では、4件の同意資料と、署名対象の契約本文・全資料の参照を含む開始1件を別取引として試算する。すべての資料を先に手元で検証し、同一の選択親にある別々の支払原資5件、本人への釣銭、各上限と総額を照合する。未確定の釣銭を後続原資に使わない。Coinbaseは当該親で通常の成熟期間を満了したものに限り、将来の開始予定日や確定の加速を見込まない。親の交代時は見積もりを破棄する。既存の拘束、旧予約、保留中の送信と競合する入力は呼出側で除く。

1件の同意資料は接頭辞込み33,964バイト、Compute Mass 52,165、Transient Mass 165,820。T12のTB1総枠100,000 / 260,000を使っても同一ブロックに2件は入らない。全資料を収録した選択親を開始処理の前提とする案では最低5回の収録機会が要る。5 DAAでの収録を意味しない。既存義務を控除した各機会の空き、保存・検証費用、全資料の正規受理と再編復元が確認できるまで、手数料見積もりを収録保証としない。旧契約の権限・支払委任は流用しない。

**署名前の担保検査と開始時の再検査**　[担保の検査処理](../../consensus/core/src/palw_state_v2/t12_expired/proposal.rs)は同じ選択親で全候補の適格性と、初代4担保それぞれの所有者・運転者・未使用額を確認する。4件とも旧拘束の上に新規の役務負担が丸ごと加算され、裏付けUTXOが担保全額を支え、全日程の容量を残せることが必要である。1件でも不足する場合は停止する。他席の余剰や旧拘束の解除見込みで補わない。事前検査では契約ID・親・各拘束額の前後・容量予約ID等の診断値だけを返す。開始時は当該親で再計算し、全所有者・役務鍵・通信鍵の同意検査を通したものに限り、役務・容量・一回消費・開始の各記録を一括で適用する。再編時は同じ単位で取り消す。

**第三者による取引検査（候補審査のみ）**　各席の取引には契約全文が含まれない。最初の提出より前に、規則ID、Fence、契約IDと正規形式の契約本文を全検証者が同じ内容で参照できることを求める。規則IDは個別の契約IDを含めずに定める。契約IDは規則IDを含む本文から導出する。先着取引、運転者の設定、終了後の申告から契約を選ばない。契約を変更する場合は元の同意を引き継がない。

[第三者の事前検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/wire.rs)は選択親の状態から既受理資料を復元し、各取引の署名、原資の成熟と拘束、本人への釣銭、正の手数料、格納量を照合する。提出者の見積額と総支出上限はウォレットで別途照合する。受理済みの同一原本の確認は提出側の再送防止に限定し、新規収録を認めない。仮想UTXOを読む先端での審査は過去ブロックの合意判定に使わない。発効には固定した規則の配布に加え、通常のブロック検証で受理点の入力・拘束・収録容量を照合し、同期と再編でも同一の状態差分を導出できることを要する。

**ブロック単位の再検査（候補審査のみ）**　[ブロック検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/block.rs)には、通常処理が決定した選択親、当該親の状態、支出前のUTXOビュー、候補ブロックと合意上の処理点を渡す。現在のウォレットや仮想先端を参照しない。候補の親・状態ルート・ヘッダ・本文を照合し、当該親で期限ブロックの確定を確認する。対象ブロックの役務取引は1件とし、同一入力の重複と同ブロック内の釣銭利用を拒否する。同ブロックで消費する担保を新しい役務の裏付けに数えない。既存の予約と報酬処理への貸出を控除し、次の6項目すべてが残りの枠内に収まることを求める。

**[容量の試算](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/capacity.rs)（候補審査のみ）**　計算Mass、一時Mass、検証量、論理I/O、搬送バイト数はブロック単位、保持量は同時に保管する全量で扱う。開設時には新任期の3用途の予約も含めて再計算する。

- 計算Massと一時Massには通常の支払付き取引の上限を使う。搬送本文は各席33,964 B、開設2,180 B。検証量は支払確認1件と4席の各5署名の確認で最大21単位。開設時には全署名を再確認し、適格性にかかわらず走査する担保をN件として41＋N単位を見込む。
- 保持上限Sは専用7行の138,821 B、取引本文5件、各取引の長さを含む追加枠8,192 Bを合わせた317,817 B。論理I/Oは各席2S、開設時は2S＋16,384Nバイトで試算し、枠を超える署名済み原本や担保行を拒否する。これは審査用の係数で、機器の実測値ではない。
- 登録中は毎回S全体の空きを要求する。開設後の試算ではSを新任期のPANEL証拠枠の余裕から一度だけ差し引く。PANELの既存証拠、ROLE候補3,246件、索引、再開資料、予約記録12,680 Bがすべて残ることを検査する。既存枠の拡大、前任枠からの転用、公開設定の書換えを行わない。

**[台帳への反映](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/fold.rs)（未発効）**　候補ブロックの検査で得た結果を、その選択親、親の状態ルート、処理点、役務解放規則、既存4席の原本の有無と内容に拘束する。通常の台帳処理では同じ親と処理点を照合する。登録時は当該席の原本1行だけを追加する。開始時には、処理中の台帳で4件の担保拘束と容量予約を再実行し、検査時の差分と一致することを要求する。続けて契約参照、消費記録、各席の鍵と登録点、権限、開始記録の順で合計12行を追加する。既存行への上書き、競合、差分の不一致があれば当該遷移全体を破棄する。ウォレットの見積結果や外部から渡された差分をこの処理の入力にできない。

[復元検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/rows.rs)では、専用の台帳領域に登録中は席番号0〜3の原本のみ、開始後は4原本と消費・契約参照・開始の3記録を許す。開始後の審査では各原本を開始直前の受理記録と照合する。欠落、別契約の混入、同じ長さの差し替え、末尾への追記があれば再開を保留する。現行の公開スナップショット形式にはこの領域を追加しない。審査用の試算だけでは保管枠は確保されない。公開適用には検証量・I/O係数の実測と固定、未完了の登録や未解決Courtを含む保持期間全体の予約と解放、固定した公開規則に基づく取引振り分け、保存・同期経路への接続、実台帳での再編試験が残る。

**発効境界とブロックの検証**　[復旧契約の設定](../../consensus/core/src/palw_state_v2/t12_expired/fence.rs)には、事故を特定する旧設定・旧日程、規則版、将来の発効点、契約IDと契約原本の一致を要求する。契約が異なると合意設定IDと日程IDがともに変わる。発効前に書き込んだ役務記録は書込時の設定で解釈する。配布済みの設定に復旧契約はない。DAAの到達、取引の受信、ローカルの審査結果だけで発効させない。

**履歴取得前の設定（未発効）**　[起動時の契約照合](../../consensus/core/src/palw_state_v2/t12_expired/fence/release.rs)では、設定ファイルの `palw_t12_enrollment_id` は配布版に固定した契約を選択するためにだけ使う。未指定では旧設定を維持する。指定時は旧合意設定・旧日程、事故ID、固定した初代受理記録、規則ID、契約IDと本文、発効点を照合する。新しい合意設定IDと日程IDの両方が選択台帳による独立審査の結果に一致することを求める。配布版に該当契約がない場合や不一致の場合は起動を拒否する。設定値から鍵や日程を任意に作る経路は設けない。

開始前に実行物のSHA256と導出した両IDを全参加ノードで確認する。旧版が未知の設定項目を読み飛ばす場合があるため、同じ設定ファイルを配った事実だけでは切替の証拠にならない。初代受理記録は日程の再構築だけに使う。期限ブロックの確定、選択履歴、所有者の同意、担保と未使用の復旧権は実際の台帳で確認する。

[候補選別と本検証](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/native.rs)を区別する。候補選別は対象契約・席・登録済み原本を確認する。ブロック作成時と受信時の本検証では、同じ選択親、その支出前の資産状態と確定履歴から検査し直す。登録・開始を他の役務制御、報酬確定やEXEC終了と同居させない。不正な原本は拒否し、ローカル履歴の読出し失敗・検証資源の不足では判定を保留する。料金見積もりでは受理記録を書き込まない。

**中継とテンプレート作成（未発効）**　[中継検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/relay.rs)は、復旧契約を固定したノードのローカル方針とする。支払取引の通常検査の後に、単件・一括受付とテンプレート作成で同じ検査を行う。受付窓外、登録済みの席、原資の再使用、契約や鍵の不一致、未登録席が残る開始取引を拒否する。選択親の読出しが遅れている場合は履歴の更新後に再検査する。先端の差で起こる拒否は相手の違反に数えない。

受理済みの席は選択親で鍵と支払の重複を照合し、新しく提出された席について所有者・役務・通信鍵の全署名を確認する。開始取引が参照する4件の原本を席順に復元する。ブロック検証では中継時の結果を信用せず全件を再検査する。中継は原資・収録枠の予約や席の登録を伴わない。再編によって登録が取り消された場合は、新しい選択親の状態に従う。

原本の準備は初代台帳の席番号・担保出力・運転者に従う。運転資料の配列順やホスト番号から席を推定しない。所有者と役務担当が別の場合は両方の本人確認が必要である。初代の署名や委任を再利用しない。署名前に4担保の適格性と5件の支払元を同じ選択親、同期取込世代および仮想親集合で照合する。

[保存状態の再検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/checkpoint.rs)では件数と長さを制限し、登録中・開始直後・次の選択子で受理原本と選択履歴の整合を確認する。この検査は保持済みの履歴を必要とする。公開スナップショットへの収録、履歴を持たないノードの同期、再編を伴う実運転は別途検証する。

**保存した選択先端と剪定点の再読込（未発効）**　[ノードの保存処理](../../consensus/src/model/stores/palw_state_v2.rs)から[保存台帳の復元](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/local.rs)を行う。復旧契約を固定した設定でのみ、登録前の従来形式、1〜4席の登録途中、4席と開始記録3行を含む台帳を扱う。読み込み前に全体の長さ、席の一意性、必要なメモリを検査する。復元時には正規符号化、保存された状態ルート、登録先の契約・役務鍵と受理位置を照合する。拒否されたデータを別の設定で読み直して採用しない。

過去の状態の再現に現在の未使用原資を要求しない。再読込の成功だけでは役務や支払権限を与えない。実行を再開する前に選択履歴、原本、現在の担保と期限を再検査する。外部からの同期には保存済み台帳の読込許可を流用しない。

**ピアからの剪定点同期（未発効）**　復旧契約を固定したTestnet12ノードに限り、[受信処理](../../protocol/flows/src/ibd/palw_snapshot_chunks.rs)が[復旧記録の読込規則](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/snapshot.rs)を選択する。圧縮・厳格な非圧縮・行単位の各転送で、受信側が同じ規則を構造検査と復号に使用する。設定のないノードや旧式転送の受入範囲は変えない。送信側が指定した規則や、読込失敗時の形式変更で受入範囲を広げない。

受信側は復旧記録を含む状態の正規符号化、対象契約、実際の席と所有者、各登録に含まれる5署名、鍵・原資の重複、受理位置、開始時の4件の対応を照合する。既存の選択子ヘッダーの状態ルート、行単位転送での収録集合、宣言、資源制限、取込世代の検査を維持する。受信した記録だけで新規の署名・支出や役務再開を許可しない。実運転には別途、選択履歴からの登録4件と開始取引の受理確認、担保・期限の再確認が必要である。実履歴が欠けた場合に代替の役務権限を発生させない。

**開始後の役務選択（未発効）**　[担当の復元](../../consensus/core/src/palw_state_v2/t12_expired/origin.rs)では、4件の登録だけで現任を変更しない。開始取引と同一の台帳差分で書き込む開始行に、発効DAA、日程起点DAA、起点Blueを各8バイトで加える。規則ダイジェストのドメインを `MISAKA/T12/expired-keys/native-enrollment/v2` に更新する。旧審査用の入力に新しい意味を与えない。固定した事故履歴と当該3値、4鍵の登録内容から契約を導出し直し、消費記録、開始ブロック、署名原本4件の参照、4席の役務と容量予約を照合する。最終的な通常交代があればその現任が優先される。過去のROLE参照は元のラウンドに限定する。不完全な開始記録を初代の権限復活に使わない。

[役務ノードの事前検査](../../consensus/core/src/palw_state_v2/t12_expired/fence.rs)では指定された復旧契約だけを専用に検査する。登録4件と開始1件について、選択子での受理と取引位置、選択履歴、4席の現在の担保、同じ同期世代を確認してから元の固定日程を使用する。開始の選択子が見えない場合は保留する。旧世代の委任状や運転鍵は流用しない。この確認で新しい署名権限や送信許可は生じない。

[共同Ready](../../consensus/core/src/palw_tb1/common_role/handover/generation/receipt.rs)は発効済みの対象契約で、役務開始以降かつEXEC解放前に限る。EXEC・PANEL双方のReady締切を越え、EXEC凍結点までBlueで2以上残す。初回有償EXECの予算判定はこの契約自身の共同Readyと準備記録、元の解放期限を使用する。先代の準備、時刻の経過、開始取引の受理だけでは有償Jobを開始できない。

**新鍵の事前照合**　[未署名の事前検査](../../consensus/core/src/palw_state_v2/t12_expired/parts.rs)は初代の席順を固定する。元の登録にある担保所有者の公開鍵を選択台帳の所有者鍵と比較し、登録された運用者の公開鍵から別に運用者IDを導出する。これを当該席と台帳の双方に照合する。各席の役務署名鍵とEXEC・PANEL・ROLE通信鍵を用途順に拘束し、保管先で独立に計算した席別の値と照合する。空鍵、旧登録鍵や所有者鍵の流用、席間・用途間の重複を拒否する。未割当鍵の準備や照合だけでは同意・所持署名・委任・手数料の予約は成立しない。

**登録途中のRPC読取**　[op 243の受信側](../../consensus/core/src/palw_state_carriage_rpc_v1.rs)はローカルで固定済みの対象設定だけに、登録途中の行を含む形式を適用する。通常形式での拒否を契機に別形式で再試行しない。資源上限と正規符号化を検査し、固定した子ヘッダーが拘束する状態ルート、親のハッシュ・DAA・Blue、契約と席別の受理記録を照合する。ヘッダーが内部ルートを直接拘束する場合は追加の開示資料を付けない。RPC読取の成功は選択履歴・署名の再検証、同期元の認証、役務開始の判定を代替しない。

**役務側と担保所有者の同意手順**　[復旧専用CLI](../../misaka/apps/cli/src/paid_submission/replacement.rs)の `mining t12-replacement` は公表済みの固定契約IDをローカル設定と照合し、同期済みの自ノードで期限ブロックの確定、現在の選択先端と親の状態を確認する。公開入力は席順に各64バイトの鍵commitmentと、役務署名・EXEC・PANEL・ROLEの順で各2,592バイトの公開鍵を連結した計41,728バイト。[同意前検査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/consent.rs)で全席の契約と台帳を検査し、4席の原本を揃えてから最初の1件を提出する。既に席が収録されている場合の再開は保全した原本を使う。

- `review` は秘密鍵を開かない。未発効、別契約、同期中、確定前、期限外、使用済みの契約では署名に進まない。
- `possess` は役務側で本文3,045バイト、役務署名4,627バイト、各通信公開鍵・所持署名3組の計29,329バイトを作る。所有者にはこの公開資料だけを渡す。
- `consent` は所有者側で同じ内容を独立に復元し、上記4署名をすべて再検証する。本人の新しい同意署名を役務署名の直後に挿入し、5署名を検証した登録用本文を接頭辞込み33,964バイトで出力する。鍵や署名原本の保存先を席間で共有しない。両者の操作は取引の原資選択、費用負担、台帳への送信、役務委任を含まない。
- 署名前に意図を保存し、署名後は結果を永続化してから選択先端を再確認する。先端交代時には出力を保留する。再実行時は新先端で前提を再検査し、同じ契約・席・鍵・要求に対する完了済み原本だけを再利用する。未完の署名意図、異なる要求、原本の破損を再署名の許可にしない。

**4登録と開始の費用手順（未発効）**　[合意側の照合](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/payments.rs)と[支払側のCLI](../../misaka/apps/cli/src/paid_submission/replacement/payments.rs)は、同じ契約、4席順の同意原本、5件の異なる原資、各上限と合計上限を使用する。公開鍵の準備、未署名の見積、支出の承認、選択枝上の受理を別々に記録する。

1. `mining t12-payments review` で発効中の契約、期限ブロックの確定、同期した選択先端、4席の計20署名を確認し、開始本文を導出する。各支払元、入力、金額、釣銭、手数料と取引IDを検査し、契約・合意設定とともに一つの計画IDに拘束する。未受理分は各回、UTXOの成熟・予約状態・mempoolの競合を確認する。見積は原資の予約にならない。
2. 承認された計画IDに限り、登録が一つも受理されていない間に `fund` で支払元ごとに原本を保存する。席0〜3と開始用4を区別し、支払元の保管先で計画と各操作の意図を永続化する。秘密鍵は移動しない。5件の検証を終えるまで1件目を送信しない。
3. `submit` は都度5件の署名原本を検証し、指定した1件を当該支払元の記録と照合する。既に選択された入力は、選択枝の受付行と原本の署名込みハッシュを照合する。4席すべてが選択された後に限り開始取引を送信できる。送信意図はRPCの前に保存し、応答喪失・中断・再編時は選択枝と原本を照合する。自動再送、代替署名、RPC応答だけでの受理判定を禁止する。

**日程の照合と残る制約**　起点をDAA A、Blue Bとする。[登録と開始](../../consensus/core/src/palw_state_v2/t12_expired/proposal.rs)はDAA `[A,A+16)` かつBlue `≤ B+34`。役務開始は A+16 である。PANELの B+36 は資料交換の起点で、[最初の公開段階](../../consensus/core/src/palw_tb1/vss_public/funding/clock.rs)のBlue範囲は `(B+36,B+85]`。各段階で別途、契約上のDAA、役務資格、搬送と原資の条件も満たす。

復旧候補の[共同Readyの再構築](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/history/joint.rs)は[既存の選択履歴照合](../../consensus/core/src/palw_tb1/vss_public/successor_ready.rs)を呼ぶ。PANELとEXECを合わせた B + {36,85,101,119,135,189,206,224,240} の各点に実在する選択ブロックを要する。Blueの飛越しで該当点が欠けると、この経路では共同Readyを構成できない。枠の空きや日程の事前検査だけで継続運転を保証しない。欠落点を近傍のブロックで補完せず、選択辺方式へ移す場合は対応する契約版で資料のアンカー、Ready、凍結、再編時の復元を一貫して検査する。旧契約の解釈は変えない。

**現在の日程と指定済みの契約**　[日程の参照処理](../../consensus/core/src/palw_tb1/common_role/calendar.rs)を委員会の状態表示、ノードのブロック作成と採掘開始前の期限確認で共有する。通常交代の受理記録があればそれを優先する。本例外の開始が受理されていれば、初代の承認記録を残したまま新任を参照する。4席分の登録だけでは切り替えない。開始記録が不整合なら初代への代替を禁止する。開始が選択枝から外れた場合は巻き戻し後の台帳から再解決する。既存Jobの照会は指定された割当だけで解決し、現任の期限を転用しない。日程の参照は署名許可を与えない。

[作成時の飛越し抑制](../../consensus/src/pipeline/virtual_processor/processor/tb1_template_cuts.rs)は、既存の合意時計・DAA・選択親を保ち、空の採掘試行だけを後で取り込める場合に限定されたローカル方針である。Heartbeat同士の合流、他ノードから受信したブロック、既に飛び越した境界には適用できない。これを完全一致の代替や収録保証に数えない。

[収録比較](../../scripts/ops/testnet12_tb1_carrier_screen.py)では初代と本例外の順序を区別する。復旧の比較では選択親を観測した後、別々の位置で4登録と開始を行い、各受理を次の子で観測してから後続を提出する。これは逐次送信を想定した試算条件である。元の上限、独立した各段階の最大需要、ROLEの保護、共同Readyと最初のJobからFinalまでの搬送を同じ選択列で照合する。資料の同居に必要な計算量・一時保存量だけが足りても、資産の予約、他の処理との同居、期限内の実収録は未確認として扱う。

**選択受理記録の復元案（未発効）**　[分割資料の審査](../../consensus/core/src/palw_state_v2/t12_expired/enrollment.rs)は、事故IDと座席番号で一意の保存位置を4件まで使う。契約本文は提出者から受け取ったIDだけで確定せず、あらかじめ固定した候補との一致を確認する。受理ブロック・DAA・Blue、支払取引ID・全体ハッシュ・入力と、同意資料原本の組を保存する。1行はヘッダー276 Bと資料33,956 Bから成り、4行で136,928 B。これには索引、差分、支払原本の保全、受理後の鍵行や他の台帳の費用を含めない。

支払側は最初の親で5件分の入力と釣銭を含む取引IDを固定する。各提出時には元の親が選択祖先であること、当該入力の未使用、成熟、担保拘束、釣銭、Mass、署名を検査する。既受理の同じ資料と同じ署名取引を再観測しても再送を許可しない。入力や支払署名が違えば同じ資料でも拒否する。再編が原本を選択枝から外したときは台帳上の受理を取り消し、手元の署名記録は保持する。再送の可否は元の期限と原本で再判定する。

開始処理は直前の選択親から4件の原本を復元し、本人・役務・通信鍵の署名、座席、原期限、受理順と入力の一意性を再確認する。開始と同じブロックに含まれる最終席を先取りしない。契約本文と席順の全参照が一致した場合に限り、新契約の担保・容量・消費を一括審査する。試験用台帳への差分の適用・巻き戻しだけでは、ネイティブの資産移転やPruned IBDの成立を認定しない。

**新しい役務起点の接続条件（未採択）**　新しい契約IDは規則版・事故・Fence・鍵を含むため、初回の `CommonRecovery::assignment()` と交換できない。初代受理行を上書きせず、前任認証のある通常の後継としても扱わない。新契約の発効には、4席の受理記録・一回消費・担保と容量の予約・固有の認証根拠を同じ開始ブロックへ拘束し、次の全読取元が同じ起点を解決することが必要となる。

| 読取元 | 必要な照合 |
|---|---|
| [共通の乱数役務](../../consensus/core/src/palw_tb1/vss_public/successor_ready.rs) | 契約ID、役務鍵4件、各鍵の受理位置、開始ブロック、認証根拠。過去のROLE照会は元の起点を維持する。 |
| [有償EXECの予約](../../consensus/core/src/palw_bond_budget_v1/first_exec.rs) | 同じ契約の日程とJoint Readyだけを用いる。初代のReadyや未使用枠を新契約に移さない。 |
| [役務開始の選択履歴](../../consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/initial.rs) | 初回専用検査を通すために初代の受理として偽装しない。新しい開始の受理とその選択子を独立に照合する。 |
| [後続ROLEの認証](../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs) | この新契約のROLE結果と正規の前任認証を要求する。初代への暗黙の復帰、同じ特例の再適用を拒否する。 |

この表は実装の受入条件である。提案段階の審査処理は現行の合意受付、署名権限、常駐worker、IBDを変更しない。

**開始記録の審査範囲（未採択）**　[復旧専用の開始記録](../../consensus/core/src/palw_state_v2/t12_expired/origin.rs)は、直前の選択親、4席それぞれの受理ブロックとBlue、開始取引のIDと署名込みハッシュ、開始ブロックの情報を結び付ける。起点の認証IDは専用の識別子、新契約ID、収録容量規則IDから導出し、旧契約の後継認証欄は使わない。新しい起点は4席の鍵、担保責任、容量予約、一回消費を同時に照合できる場合だけ有効とする。開始を取り消す再編では、その開始に伴う変更を一括で戻す。選択されたままの先行4件は保持する。

開始の成立だけでは有償Jobを受け付けない。新しい契約のEXEC・PANELに対応する共同Ready、役務期間、EXECのBlueとDAAの両締切を照合する。ROLEの結果をPANELの代用にしない。審査用の集計結果は署名や公開の受理権限を与えない。公開適用には、上表の選択履歴と後続ROLEを含む通常経路の接続、復元、版付き発効条件の別途確認を要する。

**選択履歴の再照合（未採択）**　[復旧起点の読取](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/history.rs)では、4件の鍵登録と1件の開始について、各原本を含むブロックと、その直後の選択子をたどる。各原本の選択親で期限ブロックが既に確定していることを要求する。後から確定したことを過去の資格に読み替えない。

- 取引ID、署名込みハッシュ、収録位置、本文とヘッダ、選択子が受理した取引IDのルートを照合する。受理前の状態は収録ブロック、受理後の状態は選択子の台帳ルートに対応させる。Blueの飛び越しや同一DAAを許容し、選択子をスコア差から推定しない。
- 開始の選択親で全4件の署名を検査し直し、同じ収録枠を再計算する。EXEC・PANEL・ROLEの時刻と後継規則を元のEDGE-316から再導出する。日程の一部を変更してハッシュを計算し直した候補は受理しない。
- 直後の選択子がない間は開始を認定しない。履歴の取得不能、再編、先端・取込世代・処理世代の変更では再照合する。過去の検査に現在の残高を流用しない。現在の資金・役務の適格性は実行前に別途検査する。

この読取には現行の初代登録と同じ選択履歴照合を用いる。初代の新規登録、消費済み権利の回復、現行公開版での新規則の採択を意味しない。

**復旧後の共同Readyの照合（未採択）**　[準備候補と受理済み記録](../../consensus/core/src/palw_state_v2/t12_expired/enrollment/history/joint.rs)の審査に同じ検査を使う。候補は選択親、承認された役務鍵の受理位置、開始、原期限を照合し、EXECとPANELをそれぞれの署名済みVSS履歴から組み直す。既存の各用途3配布者、各3保有者以上の条件を維持する。両用途が揃い、後続の登録・EXEC締切に必要な位置が残る場合にだけ組に対する識別値を返す。

受理後はその時の選択親から再計算し、共同Readyの取引が1件であること、支払入力、Coinbaseに記録された値、直後の選択子での受理、受理前後の状態、開始契約ID・ROLE・識別値の3項目を保持するPREPARED行に結び付ける。保存された席数や共同Ready行だけで受付を開かない。検査で得る値はJobの認可、稼働中の原資確認、公開同意を代替しない。

**時計方式の比較条件**　この提案の初回日程は固定Blueを含む。[公開履歴を用いた比較](../../scripts/ops/test_testnet12_tb1_expired_timing.py)では、選択子の順序で各準備区間の長さを数える案も検査する。比較案では4登録、開始、開始を確認する子の最短6位置を前提に、EXECの最初の区切りを確認後129辺、PANELを同30辺に固定する。後続区間は元の隣接Blue差分を必要辺数とし、元の最小Blueと絶対DAA期限を維持する。開始確認が遅れても必要辺数や期限を動かさない。凍結は最小Blueと公開開始2 DAA前の下限をともに満たす最初の位置で評価する。これは日程比較に限る。署名済み日程を読み替えず、新規の規則、取引、認証対象、資源予約が採択されるまで公開の固定Blue検査は維持する。
