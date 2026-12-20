# RFC-0012 — 用途別bond・予算・Court slash

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0012](../adr/0012-role-bonds-budgets-and-slashing.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. 原資と役割

miner account bond、model登録者責任bond、Panel検証bond、BFTの役務bond、手数料UTXO、報酬原資、market reserveを別勘定にする。残高があるだけで任意の役務へ拘束してよいことにはしない。

modelと用途を固定したlotを使い、同じ元本の二重担保を禁止する。兼任者でもMININGとVERIFICATIONを分け、責任中の付替え・引出し・他modelへの逃避を認めない。

RFC-0006の共通参加者方式では、TB1選出者の既存Bondの利用可能額を、元の役割・lot・用途を記録してTB1役務に予約する。専用Bondの新設や二重入金を要求しない。既存の採掘・検証・Court責任を先に保全し、未帰責の第三者の元本を回収対象に含めない。役務IDに選出epoch、round、席、元担保を結び、履行・期限・証拠・処分・解放を共通台帳で追跡する。BMR1の検証用担保保護と各違反の個別裁定を維持する。

## 2. 予算予約

受付前に、実Jobと実modelからclaim責任、検証、資料供給、受賞時支払い、未解決case、後続carrierの必要量をnative見積もりで計算する。Studio/Gatewayは同じ計算結果を使用する。

```text
reserved + consumed + closed_unissued <= authorized
```

source、model、bond、署名slotの各scopeで検査する。総bond残高、予約額、その予約から実際に支払いへ使える上限を区別する。高額な受賞に対して支払可能額が不足するclaimを、安価な実行見積もりだけで受理しない。

全額予約不能なら試行前に拒否又は小さい新Jobを提案する。実行後・当選後に勝手に上限を引き上げたり、約束した配分をclipして成功にしたりしない。

## 3. 資本上限と回復

全モデルの係数は1.0。model別の認証された配分・資本上限は、共通policyの平均bondと規範式を用いる。既存の7日相当平均bondの3/2乗を使う版は、その計測区間・正規化・端数・有効時点を固定する。

資本は機会・影響の上限であり、仕事量meterへ再び倍率として掛けない。担保能力の回復、元本解放、発行枠回復、未使用予約の返金は別の遷移とする。

genesis起動に特別な既得mining bondを必須にせず、正規BASE回復・通常のbond登録で参加可能にする。ローカルdevnetの固定テストbondを公開の特権と混同しない。

<a id="initial-allocation"></a>
### 3.1 初回配賦とモデル別の受付継続（Mainnet初回必須・未発効）

対象はモデル別発行枠を消費する契約。利用者エスクローにはこの発行枠を課さず、元の支払能力・担保・役務条件を検査する。採掘認可、配賦受理、配賦発効、個々のJobの受付可能性を別々に返す。

1. **発効前の試算**　通常の配賦作成経路は選択親・policy版・全モデルの現配賦と保留中の置換・通番を固定し、境界直前と発効期の状態を通常の期更新処理で再生する。平均窓・待機期を含め、最初に重み合計が正になる期を検出する。未知の将来収入は確定残高に含めない。境界が確定できない場合は条件付きの試算として表示する。
2. **モデル別判定**　合計ゼロの起動期には既存のモデル別枠の免除だけを適用する。合計が正なら期内累積額を E、重みを A、同一期に帰属する拘束済み額を R として、残量は `max(0, floor(E × A_m / ΣA) − R_m)`。規範の整数演算で求める。重みゼロ、期首の累積不足、予約消費、全体枠不足を区別する。要求額 q > 0 に対し、正の重みなら必要累積額 `ceil((q + R_m) × ΣA / A_m)` も返す。重みゼロは時間経過だけで解消すると表示しない。
3. **同時配賦**　運転者は継続対象のモデルと各要求額を指定する。通常workerは単一モデルだけの配賦で他の対象が無配賦になる場合、自動署名を保留し、所有者が許可した資本内で同じ期に有効になる複数モデルの完全な配賦一覧を作り直す。既存の割当を暗黙に消さない。同一bondは一つの置換で扱い、総額・件数・通番・権限を検査する。複数所有者の予定は各取引の実受理まで算入せず、部分成立時も再試算する。対象外モデルの不足で他者の正規配賦を拒否しない。
4. **発効と不足解消**　境界では正規の期更新後に受付を再判定する。既受理の予約は元の会計期・原期限・予算所有を保持し、再請求も解放も行わない。予約のない見積りに既得枠を付けない。不足する新規要求だけを保留し、追加配賦の発効・累積更新・予約解放時に再検査する。再編時は親状態から再構築する。全体上限、bond上限、モデル係数1.0、端数不発行を維持する。

これは作成・運転時の保護であり、第三者の先行配賦や資本不足に対する最低発行保証はない。既に受理された単独配賦を改変せず、残りの対象には正規の次回配賦を使う。[低活動時の決済](0015-dag-blocks-and-settlement.md#low-activity-settlement)の後続Jobにも同じ条件を適用する。

## 4. 一回消費とreorg

署名済みEXEC slotの使用、quantum/permit、仕事キー、原資消費、報酬出力を同じ受賞遷移へ結合する。一部消費・ゼロ額処理でも同一の使い切りslotを再利用しない。

rollbackは元の親状態と保存deltaへ一致させ、再適用は同じ結果を再現する。別枝で消費された記録を、そのまま現在枝の決済と表示しない。再送は新しい支払いにならない。

## 5. Courtの個別slash

個人の計算不正、署名違反、認証された提供義務違反等は、Courtで確定したoffenceと責任lotに限定して処理する。任意の未応答、BFT不採用、正しい高速計算だけで有罪にしない。

共通ランタイムへの適合責任は[RFC-0002](0002-tensor-ir-kernels-and-runtime.md)に従う。改造・独自ランタイムの選択は自由であるが、署名済みの規範違反が元契約に従って成立した場合、その実装の選択を免責理由にしない。公式ランタイムの使用申告にも自動免責を与えない。どちらの場合も、使用ソフトの証明や現実のGPU費用を有罪判定の必須根拠にしない。

実際に回収したMISAKAをSとすると、選出内外の発見・立証者の**合計**報酬は`E=floor(490*S/1000)`、burnは`S-E`。各役割へ49%ずつ支払う規則ではない。

受取資格、提出元、先行性、重複、同一offenceのsourceを正規planで固定する。不正本人・同一認証identityの自己slash受領を認めないが、未知のsybil共謀を完全排除したとは主張しない。

分割回収では累積Sに対するEの増分だけを配る。同じ回収額から繰り返しfloor報酬を発行しない。未回収の宣言額、失効した未発行予約、BFT恒久廃止資産をSへ足さない。

## 6. BFT廃止との分離

全PanelのVERIFICATION lotは、BFTによるモデル恒久廃止の一括burnから保護する。不正者もこの用途上の保護を持ち、本人の違反は別のCourtで個別slashする。

登録者責任・MINING用途・未確定mining報酬・actual market reserveの廃止効果はRFC-0017に従う。正当に成立した検証役務報酬をモデル廃止だけで消さない。BFTの通常5%と没収原資は別であり、廃止bountyを作らない。

## 7. 受入条件

同じlotの二重拘束、別modelへの転用、資本cap超過、未回収slash報酬、分割回収の二重報酬、zero/partial slot再利用、失効期限後の支払い、reorg後の残高不整合を拒否する。予算不足の理由は不足勘定と必要/利用可能量を保持する。

## 8. claim予約の分解と期間上限

以下は`palw_bond_formula_v2`を選ぶprofileの設計である。既存claimは受理DAAで選ばれた式を保持する。係数・期間・金額の単位はformula policyへ固定し、実測なしの値や本節の例を公開網へ自動適用しない。

```text
Σ_open L + existing_liability + accusation_reserve + unresolved_liability + L_new <= u*C
earliest_recovery = accepted_daa + W_mode

r_c = floor(r_day / (q_day*rho))
f_c = floor(f_day / (q_day*rho))
R_c = min(R_ask, r_c)  // 事前の削減許可がある種別・能力recordだけ
R_c = R_ask           // 上の条件を満たさない場合
F_c = min(F_ask, f_c)

L_weight = max(ceil(f_c*v_F), ceil(PWU*S*A*lambda_pwu/1000))
L_right = R_c
gain = R_c + ceil(f_c*v_F)
L_coll = max(loss_floor_type, ceil(gain*kappa_type/1000))
L_penalty = max(0, L_coll - L_right - ceil(f_c*v_F))
L_other = court_cost_type + da_retention_cost_type
L = L_weight + L_right + L_penalty + L_other
L >= L_coll >= gain
```

`kappa_type >= 1000`とし、`L_weight`と`loss_floor_type`を`rho`で割らない。利用者資金によるkernel/native役務では`L_right=0`、`L_penalty=L_coll`とし、利用者escrowをproducerの責任担保へ数えない。実行種別ごとの費用を使用し、通常Attemptの価格をすべてのFreePrompt・Kernel・NativeFundedへ転用しない。

Q、B、R、Fの期間上限は同じ資本・責任viewで検査する。Bは後続carrierへの帰属、Rは未払を含む。既存profileの`u=500/1000`、Panel=1の1日相当、Panel=0の7日相当は当該profileに限定する。日数はそのnetworkのDAA換算を使う。旧Panel=0という会計種別を、新規claimの検証省略経路として追加しない。

weight/right/penaltyの保持終端は`terminal + H_L`、otherは`max(accepted_daa + retention_hold_type, 全関連Court/DA sessionの終了)`とする。期間枠は`accepted_daa + W_mode`より早く回復させない。licence、早期Final、void、case終結だけで枠を前倒し回復しない。未解決責任はclose後も同時担保の合計へ含める。

Floor又は事前に固定した監査能力recordが削減予約を許す場合でも、最大権利と徴収可能損失を整合させる。MWA1の新しい共通target・当選時支払契約はRFC-0013の提案区分に従い、上式の削減許可を当選後のclipへ利用しない。

rule Eのparticipationは対応する同じ担保Cから計算し、同じ元本を複数accountや役割へ分割して上限を増やさない。未認証claimは担保上限内でも合意creditを持たない。

RPCの予約分解は`type, mode, weight, right, penalty, other, total, collectableLoss, gain, *Hold, capacityRecoveryDaa, rights`を返す。元profileに分解がないclaimでは未提供を明示し、ゼロ予約と区別する。

## 9. account単位の最低担保【提案】

別account担保を採る案では、既存のclaim予約と区別した責任合計を使う。

```text
required = max(100000 BILI, sum(residual_account_liability))
additional = max(0, required - current_account_locked)
```

最低額を各claimへ重ねて加えず、同時に残るclaimの責任を合計する。当選確率を掛けた期待損失で最大責任を割り引かない。既存の用途別lotと同じ元本を二重に算入しない。手数料escrow、期間枠、検証者bondもこの最低額で置き換えない。

不足時は新規受付を止め、受理済みclaimの反証・資料返答・責任解消は継続する。本節は提案であり、最低額を全networkの有効値として扱わない。仮に採用しても個別slashの分配は§5、モデル廃止はRFC-0017に従い、旧案の追加bountyを併設しない。

## 10. 後発立証者への実回収

Minerの計算違反と署名Panelの虚偽承認は別のoffenceとして、署名・検査範囲・元義務・対象lot・回収上限を確定する。責任期間と係争中の引出し・付替えを遮断する。適格な先行申立、証拠commitment、提出者と受取先の署名束縛を受付世代の正規planで検査し、自己受領、コピーによる受取先変更、同じ違反からの二重回収を防ぐ。帰属が争われても有効な反証を裁定する。

各回収で実bond減額とlot消費、累計回収額、発見・立証者の合計枠の増分、残差burn、決済済み識別子を対応付ける。各原子的な状態遷移をcrash後に再開でき、reorgで裁定と対応会計を同じ枝へ戻せることを残高と支出可能な出力で検証する。

### 10.1 Panelの承認鍵と責任元本の対応

承認鍵と検証bondの管理鍵が異なる場合、新profileの承認受付時に、両者が同じ責任を引き受けたことを検査する。署名対象はnetwork・規則版、元claimと実行commitment、model・profile、drawと承認の検査範囲、承認者、bondのoutpoint・lot番号・回収上限・元の責任期限を一意に定める。受付時の規則から一意に導ける項目は、版を固定したcommitmentで束縛できる。

Nodeは選択親の元本所有、用途、割当済み残高、未拘束枠を照合し、他の責任と同じ元本を二重に使わない。承認を有効にする時点までに当該責任の拘束を成立させ、以降は同じ受付記録を参照する。裁定時に現在の受取先から責任者を逆引きしない。役務報酬の支払先を承認した旧 `TB1PAY01` は支払指図に限る。旧claimとその元本へ新しい没収権を遡及させない。

公開判定では、正当な署名者と拘束lotの組だけが回収対象になることを確認する。同じactorの別lot、同じbondの別claim、支払指図だけがあるbondは対象外とする。これらの場合も元claimへの有効な反証とMiner側の個別裁定は継続する。

## 11. 実行ルール世代とslashの境界

裁定は元claim・元承認のrule hash/世代、当時の明確な規範関係、署名範囲、責任lot、期限、正規offenceを照合する。新しいモデル別ルールが成立したことだけでは、過去の違反又は回収可能額を発生させない。

`RuntimeVariantUsed`、`FasterThanReference`、`BftRuleUpdated`を、それだけで資金を減らすoffenceとして作らない。虚偽trace、虚偽承認、二重署名、認証された資料義務不履行等は、その元条件を満たす場合に限り裁定する。誤った証拠で他者を告発した場合も、既存の虚偽申立規則が満たされるかを個別に調べ、却下だけで自動slashしない。

モデル停止・更新・恒久廃止は異なる決議である。更新又は独自ランタイム使用からBMR1の100%burnを自動発動せず、既存の用途別資産と[RFC-0017](0017-model-stop-and-retirement.md)の手続を維持する。

新規の事後Court契約では、RFC-0009に従いMinerと承認Panelの責任額をそれぞれ元Bondの実残額からClaim別に予約する。未解放lotの合計を利用可能額から控除し、Finalや受賞で解放しない。期限内に受理した未解決事件は裁定・実回収まで元担保を拘束する。

事後Court版で計算反証が成立したとき、選択枝に決定block、Claim、署名役割、元Bondのoperator識別子を結合した採掘停止を記録する。虚偽承認が成立したPanelも、そのoperatorが新規にMinerとなる場合の停止対象となる。同じoperatorの別Bondからの新規Originalも拒否する。供給者不提出の裁定にはこの計算違反の処分を適用しない。元の裁定がreorgで選択枝から外れた場合は対応する停止を差分で戻す。他の成立事件による停止は存続する。異なる鍵の背後にいる実人の同一性はこの判定の対象外とする。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 共有元本台帳

役割ごとの責任は別lotに記録し、同一元本の空き額は全役割を通じて計算する。

\[
\operatorname{FreePrincipal}(b)=
\operatorname{LiveBalance}(b)
-\sum_{\ell\in\operatorname{ActiveLiabilities}(b)}
  \operatorname{ReservedPrincipal}(\ell)
\]

新規予約はFreePrincipalが非負となる場合だけ原子的に許可する。Miner用の元本を同時にG14・Gate C用の全額担保として数えない。市場の利用者escrow、未成熟報酬、予定Slash額を実回収可能Bondに加えない。

~~~text
LiabilityLot {
    original_contract, offence_scope, role, actor_key,
    WorkKey, SubjectID, assigned_positions,
    principal_source, reserved_amount, remaining_amount,
    notice_end, resolve_end, lock_end,
    active_cases, established_collection_receipts,
    release_receipt
}
~~~

Gate C担当Panelの計算認証責任と資料保持責任は、そのPanel自身の共通Bondから担当別lotを作って結合する。Gate C専用Bond口座の追加登録を要求しない。G14 lotとGate C lotを分けるのは、同じPanelのどの承認・元本に責任があるかを識別するためである。Gate Cが採用されたことだけで、元Miner・G14担当の責任を解除しない。

### GC2 個別の帰責

Minerの虚偽Root、G14の虚偽承認、Gate Cの虚偽認証、供給者の供給義務違反を別offenceとして判定する。同じ計算の客観的反証を使う場合も、各人の署名・義務・元契約へ結合する。

資料不供給を、LLM計算の虚偽そのものの証拠に読み替えない。誤った反証、署名のない告発、少数の否定署名だけで誰もSlashしない。

### GC2 一回回収

同一offenceとlotの組について回収receiptを一回作る。複数lotの回収は他の既存責任を侵食しない実残額に制限し、不足額と理由を記録する。

累積実回収額をS_totalとしたとき、今回の報酬増分は、

\[
\Delta R_{\mathrm{finder}}=
\lfloor0.49S_{\mathrm{total,new}}\rfloor
-\lfloor0.49S_{\mathrm{total,old}}\rfloor
\]

とし、残差をburnする。

\[
\Delta\operatorname{BondDebit}
=\Delta R_{\mathrm{finder}}+\Delta\operatorname{Burn}
\]

を同じ状態遷移で満たす。予定額・裁定フラグだけで回収成功とは判定しない。発見報酬についても正規output・支出可能性まで確認する。

### GC2 Bond解除

共通の解除述語は、元notice_end終了、適時事件の終端、成立済み回収・供給債務の精算、他責任の控除、未解除receiptを検査する。

lock_endに到達したことを理由に、既に成立した裁定を回収せず元本を返す順序を禁止する。適時事件が立証不能のまま終わった場合は[RFC-0009のGC2規範](0009-court-and-claim-final.md#gc2新規契約)のINCONCLUSIVEとし、証拠なしの没収と永久拘束を避ける。

既存claimの元期限を今回の都合で短縮・延長しない。

### GC2 経済評価

攻撃連合の外部利益・不正報酬をG、節約費用をC、実回収額をS、回収までの成功確率をp、連合へ戻る反証報酬をR_returnとする。

\[
\mathbb{E}[\Pi_{\mathrm{attack}}]
\approx G+C-p(S-R_{\mathrm{return}})-\operatorname{OtherAttackCosts}
\]

49%が別名義の共謀者へ還流し得る保守的シナリオでは、回収時の純損失は0.51Sまで低下し得る。

\[
p_{\min}\,0.51S > G_{\max}+C
\]

を一つの抑止条件として評価する。反証報酬の同一主体除外があっても、還流を0と決めつけない。

例としてG+C=1.5、S=8、p=0.30、還流49%なら期待純損失は1.224、他費用を無視した差は+0.276である。損益分岐pは約36.76%。これは仮定付きの算数であり、実際の攻撃収益や公開網のpを測定したものではない。

不正報酬が失権する場合はGをその会計に合わせて再計算する。二重支払い・外部取引・検閲利益に上限を置けない場合、この経済式だけで台帳安全性を説明しない。

Gate C費用は仕事登録時に予約するPanel共通役務escrowへ計上する。Panelの参加登録・受取先・会計を共通化した上で、担当したG14/Gate Cの実施役務を識別する。Gate C専用の検証者市場や参加報酬制度を増設しない。

追加の完全再実行費用は事前quoteへ含め、実施済みの正規役務に対して支払う。単にYESを出したことへの賞金にしない。既存MOE3の50:20:20:5:5を無断で変更せず、料金・資金源・支払証拠・失敗時精算を新しい仕事契約として採択する。

## 最小検証GC2との接続

新規契約の責任lotはMiner、G14、Gate C、供給者の実際の役務に結び付け、同じ担保の未拘束額を重複使用しない。公開窓中と元期限内の未解決事件について必要な拘束を維持する。実回収と配分は元契約に従い、[RFC-0009](0009-court-and-claim-final.md#最小検証gc2の6時間公開反証)の客観的帰責を要する。

## 共通ROLEの期限後の責任解除 V2（2026-12-12 採択）

[RFC-0006](0006-tb1-randomness-and-release.md) の新規則で受理した席について、役務と証拠の元期限に達し当該席の未決の係争・未履行責任がない場合に限り、原資、担当者、割当、元lot、回収記録と残額を照合する。解除額は元の責任額からその席で実際に回収した元本を引いた残額とする。全額回収済みの元本を再度引かない。欠損、不整合、重複する責任の解除を拒否する。他の割当と役務の拘束、供給・資料保持義務、回収済み記録、原契約を維持する。

対象lot、参照、役務別残高、原資予約と期限索引を一つの可逆な状態差分に記録する。選択枝から外れた場合は元の状態に戻し、再適用しても正規枝で一度だけ計上する。再起動、状態復元、IBDで同じ版、索引と残高を検証する。旧割当の遡及解除、署名journalの巻戻し、別用途の資金の充当は行わない。
