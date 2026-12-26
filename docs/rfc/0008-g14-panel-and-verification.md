# RFC-0008 — G14 Panel・完全再実行・肯定承認

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0008](../adr/0008-one-panel-independent-reexecution.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

## 1. G14の役割

標準のG14はproducerを除外した正規Panel 1席の承認をclaimの成功条件に含める。一席方式は他の公開検証者を排除せず、有効な反証は承認に優先する。

G14は1席とする。適格poolと除外条件は固定DrawPolicyで定める。選出外の監視者は登録や当番割当を要せず公開反証に参加できる。

## 2. 抽選と担当

元claim・対象集合・bond pool・重み・actor除外・原期限・担当義務をPANEL乱数公開前に固定する。抽選後の候補変更や有利なPanelへの引き直しを認めない。§2.1適用時は同じ抽選結果に順位・担当区間を結合する。

抽選されたbondの役務、対応model、必要資料、検査範囲、報酬、責任を同じassignmentへ束縛する。別operator除外が必要なprofileで、別addressだけを独立主体の証拠にしない。

<a id="g14-reserve"></a>
### 2.1 事前順位付き予備担当（P0・Mainnet初回必須・新規契約限定・未発効）

PANEL乱数公開前に候補集合、除外、重み、予備数、各担当区間と切替条件、必要な再実行・搬送費と証拠容量を契約に固定する。同じ認証済み抽選で重複のない全順位を一度に導出する。全順位にproducer除外、実体の独立性、モデル適合性、担保条件を適用する。担当権を持つ席は同時に1席とし、予備席は資料取得と実行準備を先行できる。

全ノードは同じ選択枝の合意時計と受理履歴で担当を導出する。担当区間は左端を含み右端を含まない。前区間までの適格な応答・異議を先に処理する。区間終了時に必要資料の供給と応答機会が確保され、期限内の正規応答がなく、未決の異議・証拠提出もなく、残る原期限内に完全再実行と承認収録が収まる場合のみ次順位に移る。正規の不一致・反証・資料不供給は元のCourt経路に送り、前席の遅着承認、順位の飛越し、再抽選、承認の重複を拒否する。反証権は維持する。全席不成立は元期限で未成功終端とする。

予備席も元Claim全体を独立に再実行する。担当区間、承認、責任lot、報酬の一回性を保存する。選択的棄権・検閲・共謀により不正承認の機会が増えるため、全順位にわたる最悪条件での誤承認リスクと正直参加率の仮定を明示し、採択済みの安全水準を満たす予備数と期限を発効前に確定する。単純な稼働率の積だけで合格にしない。

## 3. 完全再実行

元PANEL公開を認証した適格な選出1席は、producerとの分離、元duty、モデル・資料・原期限を照合して完全再実行する。一致時は元scopeで承認し、不一致時は局所反証を元Courtへ提出する。再開時も同じdutyと現行順位を照合し、未応答は未応答として保持する。

Panelは不変artifact、tokenizer、入力、数値profile、challenge、prefix origin、Stopを認証し、元claimと同じ全実行を再現する。回答y、採掘値z、四Root、実処理範囲、Ticket入力を照合する。

公式Panelは[RFC-0002](0002-tensor-ir-kernels-and-runtime.md)の共通ランタイムを使う。モデル別ルール更新後も、最新という理由で別ruleへ置換せず、元claimに固定された実行descriptorとPanel義務を使う。独自実装の同値性と署名済み承認は運用者の責任であり、その実装名又は高速性だけを不正の証拠にしない。

正常時はMinerとの追加対話を挟まず承認できる。任意の対話による局所化は実装してよいが、直接反証の前提にしない。任意質問への無回答だけで義務違反を作らない。

## 4. 応答の区分

| 検査結果 | 提出と効果 |
| --- | --- |
| 全必須関係が一致 | 元assignmentに署名した承認。なおFinal・公開Court条件・当選は別条件 |
| 計算不一致 | 適格noticeと認証された局所反証。元期限・元予約でCourtへ |
| 資料不足 | 資料case。未検証を承認に変換しない |
| local資源故障 | 原因を保持して復旧又は担当規則による失敗処理。Miner有罪と混同しない |

検証者が反証を発見したことと、その検証者の全量再実行費用をNodeが観測できることは別である。署名だけで全量再実行をした事実やコストを暗号学的に証明したと表現しない。

## 5. 肯定証拠とコピー対策

肯定資料は元claimの実行commitment、位置、model root、assignmentへ結合する。他claimの局所Courtだけを提出して元claimなしに採掘資格を作る経路を禁止する。

**追加のactor固有challenge（旧CPN1の提案部分）**を採用するprofileは元claim、actor、義務、PANEL値、generation、nonceを束縛し、同じ義務の再送は一回だけ受理する。再署名した同じ局所計算は新しい実仕事として計上しない。

局所証拠のコピーを防ぐだけでは全量再実行費用の保証にならない。反証の内容はコピー元にかかわらず客観的に裁定し、発見報酬の資格・先行性・一回性は別の正規planで決める。特定のnonce方式の新規有効化は採択されたcodec・policyを要する。

## 6. 部分検査・分割検証の扱い

認証境界からcell/shardを検証する部品、Freivalds等の直接スポットチェックは、当該profileの検出範囲と前提を明示して使う。FOW1の全量再実行義務を部分一致だけで置換しない。

新しいcell profileは、全依存境界、position範囲、weight参照、反証の構成・搬送資源を覆う。全体coverageが不足したまま正常承認を作らない。共有資料・並列検証を理由に単独の適格検証者の入口を閉じない。

## 7. 公開反証とFinal

Panel承認後も通知期間、未解決case、資料義務、依存取消、現在の停止を確認する。選出外の参加者は同じclaimの全資料を要求し、元期限内に単独で反証できる。Nodeは有効な反証を虚偽承認に優先させる。合意creditはRFC-0011に従う。

## 8. 検証項目

producer自身の承認、別claimの証拠、無資料承認、二重報酬、偽Readoutを拒否する。選出席がMinerと共謀した場合に、第三者の反証で両者の違反を個別に裁定できることを確認する。

## 9. G14 assignmentと返答責務

新規producer claimのG14一席経路では、元claimの受付profile、対象root、producer除外、必要capability、bond状態と原通知期限を同じassignmentへ固定する。受付後にPanel人数だけを切り替えず、旧claimの通知・保持を元規則で処理する。

Minerは結果commitと規定の有界応答を担う。Panelが元資料から正常・不正の局所証拠を構成するprofileでも、Minerに任意の全proof構築サービスを追加要求しない。先に反証を発見した席は、その同じ不一致と両立しない正常承認を出さない。

Panelのtrace保持・最小担保・役務期間を対象policyで固定する。shard/cell部品を利用する場合も全実行のcoverageと元境界認証を要求する。

## 10. 後発参加と承認の責任範囲

既存の検証bondを持つ者とclaim受付後に初めて鍵・資金を用意した者の双方が、選出席、Miner、BFTの許可や採掘当選を経ずに公開反証できる。入口は本人署名、対象claim、元期限内の包含、profile所定の手数料と申立担保を検査する。新規参加者用に申立時に拘束できる資金経路を用意し、成熟待ちがある場合は最遅参加時点を受付条件に織り込む。

選出席の承認はclaim、model・実行profile、実行commitment、検査した関係の範囲と承認の意味、署名者の検証bond・責任lot、適用規則と責任期限を一意に特定する。虚偽承認の裁定では、成立した反証がその署名の対象範囲に属することを確認する。

モデル別更新を適用する承認は、元rule hash/世代とPanel duty契約を同じ署名範囲へ結合する。未対応契約、独自実装のエラー、資料欠落を正常承認へ変えない。承認を安く生成できる経路のうち、虚偽の必須関係が局所立証できるものはCourtへ、全関係を満たす省略法はRFC-0007の将来ルール更新へ接続する。署名があるだけで完全再実行の物理費用を支出したと断定しない。

### 当選候補限定Panelとの接続

新policyではTicketを検査して正式受理されたOriginalだけをG14割当集合に含める。G14は選出された1席が実行と四Rootを照合する。事前ready要件は0席。 受付条件は[RFC-0004 §3](0004-fow1-execution-and-ticket.md)に従う。

## testnet-12 の新規有償契約における G14 候補順

初回の当選候補限定登録では、既存の候補3席と各重みを actor ID のバイト昇順に並べた後継 policy を使用する。提供者、完全再実行1席、最大16件は引き継ぐ。後継 commitment は `ea8f2bbbc51033cf42f5538b6d27b10b21f4ccf1c91a2a1fff13572ad7a2e8ed0089b0e00ac090736cb71b567ab23f2101808c5c8d230581bc4e204c2441fd81`。EXEC 受付で候補集合を検査し、PANEL close と certificate は選択枝の元 EXEC の契約を使用する。既存の契約と履歴は元の commitment と受付規則を保持する。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

### GC2 Panel登録に両役務を統合する

参加資格、本人のPanel ID、operator、稼働状態、世代、資源宣言、Bond残高は一つのPanel登録で管理する。G14とGate Cは、このPanelに割り当てる仕事の種別であり、別々に加入する役職ではない。

~~~text
PanelRegistration {
    PanelID, operator_id, signing_key, role_generation,
    panel_bond_source, activation_epoch, expiry_epoch,
    supported_canonical_profiles, shared_resource_envelope,
    service_schedule_commitment, retention_contract
}

RequiredDuties(profile_GC2) = { G14_REPLAY, GATE_C_REPLAY }

PanelDutyAssignment {
    PanelID, role_generation, DutyID,
    duty = G14_REPLAY | GATE_C_REPLAY,
    ClaimID, WorkKey, assignment_id,
    frozen_resource_slot, liability_lot, original_deadlines
}
~~~

RequiredDutiesはprotocol側の固定条件であり、参加者が片方をfalseにする設定項目ではない。有効登録には、両役務を含む事前の役務計画、有限の計算・保持容量、共有元本を要求する。

各Panelが履行するのは正規に割り当てられた担当であり、全Panelが全Claimを再計算する無制限義務ではない。対象model/ruleと資源への適格条件は、同じ共通Panel登録と事前固定した判定式から導出する。G14には参加できるが、同じ適格範囲のGate Cだけを外す宣言は認めない。

G14とGate Cの役務需要を合わせて新規Claimの受付量を制限する。Gate Cの予約をG14の新規仕事で使い切ってよい設計にしない。抽選後の「Gate C用容量がない」という辞退や有利な再抽選は認めない。

休止・退出申請は、両役務への将来の新規割当に同じ発効境界で適用する。freeze済みの割当、既存署名責任、資料保持は元契約の終端まで残る。明確な割当義務違反は元契約と客観的証拠で扱い、通信timeoutだけで自動Slashしない。

一つのPanel鍵を両役務に利用できる。ただし署名domainとDutyIDには役務種別、Claim、assignment、世代、四Root、元期限を含める。G14の署名をGate C票へ流用できないことをNodeが検査する。

公開Courtの立証者はPanel登録者に限定しない。後参加の監視者が単独反証を出すために、Panelの継続役務へ加入する必要はない。

公式Panelクライアントは、同じ参加設定・資格・鍵・共通PALWランタイムで両方のassignmentを処理する。開始・休止・退出は共通操作とし、画面には共通Bondの拘束合計、G14/Gate Cそれぞれの担当件数、残り資源、未終端義務を表示する。担当種別ごとの診断は提供するが、Gate Cだけを拒否できる参加スイッチにはしない。

## 最小検証GC2との接続

G14は対象モデルに適格な1席が1回の完全再実行を行う。この版では、暫定承認に別operatorの独立Gate Cによる一致承認も要する。選出・離脱時の交代と承認条件は[RFC-0011](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)に従う。

両役務の候補は元の署名済みJob版2から導出し、model、数値実行rule、元BFT世代、元selected parent、MinerのBond鍵とJob owner鍵、適格登録世代、payout、責任額、料金cap、元期限を同じsnapshotへ固定する。自然当選したOriginalの受理後にだけ、元scopeの独立TB1乱数から担当を決める。G14とGate Cの署名domain、allocation ID、実purpose lotは別であり、一方の承認を他方の役務又は旧P2の定足数証明書として使用しない。

通常の `MNRJOB02` は元Job ownerの計数事実署名を本人に帰属させる。`MNRAPR02` は実選出者の元役務署名であり、Nodeが再導出したCCU、meter、Work profile、四Rootと元実行契約の一致を必要とする。不一致の署名は成功承認として保存せず、元資料から構成した客観的局所反証を `MNRFLT02` でCourtへ提出できる。全量再実行の物理費用をNodeが計測したという意味を署名に加えない。

交代は元独立乱数・固定候補順・有限の応答幅と最大交代位置を保持する。実際に担当とlotを与えた席には、その実割当時点から元の応答幅を確保する。利用不能の候補を飛ばす場合も、元の有限時間枠が経過した位置だけを進め、元期限を延長しない。割当も署名もない位置には責任lot、成功料金、Slashを作らない。両役務の実成功署名と当該lotの同一性を保存し、再起動・reorg・IBDで同じ役務の一回性を検査する。

### 初回有償Claimの独立進行（Mainnet初回必須）

[RFC-0020の8条件](0020-devnet-release-and-migration.md#first-job-final)を適用する。Job 1のG14とFinalは当該ClaimのPANEL、再実行、承認、係争と原期限で判定する。他のJobの有無、委員の交代回数、後続受賞を要件に加えない。保存した受理記録だけで新規承認を生成してはならない。
