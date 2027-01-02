# RFC-0020 — Testnet12 PQ発効・安定確認・Testnet13移行と旧経路整理

**2027-01-02 決定・新規隔離Genesis W15限定。** Genesis原本にクラス、inventory、実行仕様とコンテナを固定した有償モデルは、Genesis自体を認可根拠とする。モデル追加の提案とBFT採決は不要。架空のYES票、投票報酬、登録者は作らない。Genesis後の追加は従来のBFT決議を必須とする。旧モデルを現行TIRへ移す際は同一モデル・版・コンテキスト長の確認後に新しいクラスIDを固定する。2Kは対象外とし、8Kを一度だけ登録する。BASEは復旧専用。委員会の役務登録、停止、技術互換、原本照合、市場・資本・担保・費目別上限、選択枝の照合は維持する。旧会期の契約、公開網の発効条件は変更しない。


- 文書日付：2026-12-14（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。旧暗号認可の撤去と§12.7はT12公開条件。その他のT13固有部分は移行案。削除実施・実測合格・公開発効を宣言しない。

**2026-12-14改訂**　§12.7でTestnet12 PQ公開条件を先に判定する。§11の旧暗号認可の撤去を前倒しする。その他のT13固有の削除と移行は分離する。

<a id="gc2-cache"></a>

## 初回構成の受入条件と互換性（2027-01-01 正式採択・未発効）

[設計原則](../PRINCIPLES.md#gc2-cache)に従い、既存の6時間公開反証と合意Workの算入条件を維持する。専用の二段階保管の初回試験をHFと共有キャッシュの試験に置き換える。旧契約の互換試験、全46行、TB1追加6群、網間同値、自然受賞・決済の実機判定は維持する。

| 対象 | 合格条件 |
|---|---|
| A05・B09〜B11 | 実G14と独立Gate Cの完全再実行から通常Finalを記録する。実供給未成立なら起点なし。起点、6時間（21,600,000 ms）の直前・一致・直後、有効な最遅申立と窓後の追完、不正な重複、供給不能と帰責不明を分ける。正しい局所反証を全Nodeが認証・再計算し同じ結論に達する。 |
| B04〜B07・B10・D11 | HF登録版、同名別版、取得障害、削除、Miner停止、BFT不在、正規停止の前後と再編を試す。公開後の第三者が空のキャッシュから正規原本を取得でき、HF停止中は引受済みの代替経路が供給する。全経路欠落時は安全に保留・終端。HFの見え方で合意を変えない。専用Hot・Cold・分割復号なしで起動し、旧保管契約は再生できる。 |
| B08・B11〜B13・C01〜C07 | [既存の後続Job](0015-dag-blocks-and-settlement.md#job-pipeline)が稼働中も、通常Finalと合意Workへの算入、後続確認量・深度、成熟、決済を区別する。未決時の加点・二重支出を拒否する。再編・再起動・両IBDの前後で結果が一致する。 |
| B10・B13・C06〜C07 | 提出直後、裁定採用直後、別事件の参照中、最後の参照終了、回収中断、再編を分け、必要な証拠の残存と実容量回収・二重解放防止を照合する。 |
| B04・B14・D11 | 反証なし・1件/日相当・最遅の最大並行申立で通常転送と追加分のbytes、ピーク帯域、遅延、転送失敗、再送、裁定負荷を分けて測る。[暫定市場上限](0018-storage-pruning-and-ibd.md#gc2-cache)と6時間に未決分を加えた必要量を比較し、連続売買不能なら不合格を記録する。旧上限を超えた実行や未決の切捨てで通さない。 |

**検証枠。** 承認済み12時間の同一会期で、実供給開始から6合意時間の満了と、その後の成熟・支払・再投資を個別に観測する。満了や決済を保証せず、未達の場合は理由と再開条件を残す。境界回帰は実時間の証跡と分け、時計短縮や別会期の合算をしない。

<a id="court-p2p"></a>

### Court資料の配信範囲と精算の受入条件（2027-01-01 正式採択・未発効）

[直接取得の5項目](0010-materials-and-funded-delivery.md#court-p2p)を既存の全46項目・TB1追加6群に組み込む。全6有償モデルで通常取得と争いのある取得を分け、[通信量の内訳](0014-exec-schedule-and-capacity.md#court-p2p)を同じ候補で記録する。未観測をゼロとしない。

| 優先度・対象 | 合格条件 |
|---|---|
| P0 B09〜B11・D11 | 空のキャッシュから第三者が直接取得し、代替先への再要求も含め正常な要求・応答の全体配信は0件。無関係なNodeに本文が届かず、供給開始の必須開示・支払と6時間窓を全Nodeが同じ位置で確認できる。 |
| P0 A05・B09〜B11 | 探索中の候補を配信せず、確定した局所反証を全NodeがHF・私的履歴なしで再計算し、同じ裁定を得る。別Root・別枝・依存不足で誤認定せず、最遅noticeと合法な追完を受け付ける。 |
| P1 B04・B08・B10〜B11・B13 | 個別処理と一括処理で履行別の支払・返金・残高が一致する。順序改変、重複、別権限、部分応答、直接から公開への切替、再起動・再編・両IBDで不正支払や二重消費がない。 |
| P1 B09〜B11・B14 | 拒否、欠落、異版と通信断を区別し、原期限内に必要範囲だけを公開要求できる。直接経路のタイムアウトだけで処罰せず、公開応答と客観的な供給義務違反を全Nodeが同じ基準で判定する。 |

<a id="model-registration"></a>

## 登録担保なしの起動と初回Finalの受入条件（2027-01-02 正式採択・未発効）

[初期収録と後発追加](0007-bft-model-admission.md#model-registration)の確認を既存の46行に記録する。試験台帳は会期の計画と実績の記録に使い、合意入力やモデル別の起動許可に使わない。会期前の対象版、モデル一覧、支出上限、署名権限と共通資源の事前検査は維持する。

| 対象 | 合格条件 |
|---|---|
| B01・B02 | 登録者担保とモデル別の原資分割がなくても、固定した初期モデルと市場が一度だけ成立する。[HF申請](0007-bft-model-admission.md#hf-bft-only)は単独で市場を作らず、原期限内のBFT YESだけで追加と市場開設が同時成立する。Genesisの複数件は通常登録枠を消費しない。単独TIR登録、任意URL、可変版、YES後の再登録を拒否する。初期収録の偽装、決議不足、鍵の差替え、重複市場を拒否する。 |
| A01〜A05・B03〜B05 | 初期モデルのうち1件が引受可能で、別モデルのJob原資や容量が不足する場合、準備済みの1件で初回Finalを独立に記録する。実行対象の原資・担保・予約不足は拒否し、準備完了後の再開、競合時の二重拘束防止を確認する。 |
| B08・B13 | 再起動、再編、Pruned／Archival IBD後に登録由来・権限・市場・実際の拘束額が一致する。旧契約に残る登録者担保の復元と回収、新契約での登録分の回収ゼロを区別する。 |

初回Finalの成立時点と全モデルの合格を別々に報告する。B01は各会期の承認済み対象一覧で判定する。W15の有償5モデル構成では全5件の実走を確認し、復旧用BASEと対象外のQwen 2Kは数えない。1件の初回Finalで全5件を合格にせず、旧6モデル構成の実績にも換算しない。実行中のGenesisを書き換えず、別会期の成功を合算しない。

<a id="developer-fee"></a>

## 開発者配分付き市場の受入条件（2027-01-02 正式採択・未発効）

既存の全46項目に[開発者確認](0007-bft-model-admission.md#developer-fee)と[手数料の内訳](0016-position-market-and-rewards.md#developer-fee)を組み込む。Genesisモデルだけの実績では後発追加の支払を合格としない。

| 対象 | 合格条件 |
|---|---|
| B01・D01 | 初期収録、開発者確認済みの後発追加、配分なしの後発追加を区別する。本人と代理申請、転載、別revision、受取先差替え、署名再使用、決議不足を検査する。市場と配分の原子的な一回成立、開発者への初期在庫の無償付与ゼロを確認する。 |
| C04〜C06・D03・D05 | 開発者確認済み市場で、報酬の内部購入・永久LP追加・報酬付与・自動再投資だけなら登録者・開発者への未払と支払、売買手数料Burn、これに基づくMDC-24算入の増分がすべて0。同じEXECに内部購入10,000 sompiと利用者の対プール買い約定10,000 sompiが混在しても、利用者分の消却400・開発者100 sompiだけが生じる。決済後の本人による新規売却は通常課金する。再編・再適用・両IBDで同じ内訳を再現する。 |
| D02〜D04 | 両側の総額が異なる§11.4の例と、0・19・20・99・100・101 sompiの計算境界、部分約定、取消、未約定、内部購入、直接移転を照合する。手数料を分割前後で比較し、受取先の実際の支払、未払・消込と残高の保存を追う。 |
| D05・D06 | MDC-24が確定・成熟した適格な消却分だけを計上する。開発者と取引主体が同一支配下・独立の場合を分け、還流を含む損益を再検算する。5%全額消却時の結果を流用しない。 |
| B08・B13・D03 | 未払中・支払後の再編、再起動、Pruned／Archival IBD、HF停止、原本欠落・再取得を試す。旧2方式の互換、新版の受取先固定、再適用時の二重払い・二重消却防止と各クライアントの一致を確認する。 |

## 1. 開発の目標

実LLM推論から正規claim、Panel/Court、Final、公開Court条件、Ticket当選、権利一回消費、PALW受賞block、通常合意受理、報酬決済までを同じprofileで接続する。環境管理や観測器の拡張だけを完了としない。

## 2. 実装と試験の順序

1. 入口から受賞・決済までのcall graph、状態遷移、各阻害条件を一覧にする。
2. 未接続の正常経路と拒否・予算・一回性を実装し、必要な短時間試験で確認する。
3. 正規の短時間devnet設定で実LLM由来の受賞まで通す。
4. 初回受理、P2P伝播、3peerの同一状態、決済を確認する。
5. 二重消費、restart、reorg、pruned復元を確認する。
6. 最後に対象公開profileの期間・難易度・容量による総合試験を行う。

修正対象に関係しない成功済み試験を理由なく繰り返さない。長時間DAA待ちを未接続コードの調査・実装の代替にしない。

## 3. ローカル環境

Node、Studio、Miner、Panel、公開監視、TB1、BFT投票、テスト資金、bond、資料をローカルで用意する。test用鍵・genesis・network・署名domain・データ領域を公開環境と分離する。

Node3台は状態一致の検査用であり、必要operator/署名者数とは別である。G14 1席、公開Court条件、TB1/BFTの定足数を各profileから導き、不要な席数を固定の慣習として持ち込まない。必要な故障前提を減らして公開安全性を主張しない。

genesisに正規modelがある場合は再追加せず、実行artifact・tokenizer・layoutと必要なbondを準備する。新規追加を試す場合はBFT YESからmodel/marketの原子登録までを別に確認する。

## 4. 高速化と待機の削減

Fastでは決定論的fixtureと短い期間を、実LLMの短時間devnetでは隔離genesisに事前固定した期間・難易度・時計を用いる。通常のblock生成・検証・状態遷移を使い、既存台帳の途中で規則を変えない。

heartbeat、次slot通知、イベント駆動、準備済みcheckpointを利用する。DAAやFinalの直接書換え、架空当選、認証省略をしない。元の期間でのFull結果と高速化した結果を区別する。

既存TFO3等の経路を用いる回帰試験は元familyを明示し、新FOW1/TB1の成功として数えない。新規公開profileの成功はそのprofile自身で確認する。

<a id="tb1-vss-trials"></a>
### 4.1 TB1の役務間通信を検証する手順（2026-12-21）

[RFC-0006 §5.1](0006-tb1-randomness-and-release.md#tb1-vss-resilience) の変更では、実装差と時計の加速による影響を切り分ける。試験前にバイナリ、席数、接続構成、世代別の規則、元の各締切、資源上限、負荷、計測条件、終了条件を固定する。独立会期では鍵、genesis、DB、署名・支払履歴を分離する。

1. **比較**　既存版と修正版を同じ進行条件で比較し、次に同じ修正版で進行速度だけを変える。過去記録を使う場合は異なる条件を併記する。既存版と修正版の双方で通常速度・加速条件を得られない場合は因果判定を保留する。加速中も実際の通信と保存は経過時間で測る。Ready の到着を見て選択履歴を止めたり、後から窓を広げたりした試行は無人合格に含めない。
2. **計測**　世代、割当、用途、各席ごとに準備開始・資料交換・公開・受理を記録する。Blue、DAA、選択親、import 世代、異なる成功経路数、未着、接続失敗、再試行、保存待ちを区別する。端末間で時刻を引き算しない。同一端末の単調時計で初回準備から締切までの実時間、交換完了までの実時間、余裕を求める。欠測・中断・枝の不一致をゼロ時間や成功として補完しない。秘密の行、鍵、通信平文を報告に含めない。
3. **障害**　隔離環境で行の遅着、1席の無応答と復帰、受領通知の消失、重複、破損、保存不足、再起動、再編、Pruned/Archival 同期を検証する。正常席の進行、復帰席の再試行、未確認時の保留、締切越えの拒否、再署名・二重支払の不在を確認する。故障中の成立を仮定せず、必要資料が届かなければ不成立を期待値とする。
4. **判定**　受信と永続化、署名済み原本、ブロック収容、選択履歴での受理を分ける。dealer 別の Ready 席集合・VSS 終了・適格集合、EXEC と PANEL の共同 Ready、ROLE と後継の開始を各観測ノードで照合する。隔離での連続世代の合格と公開4台の同一有償 Claim の Final は別々に記録する。試験用の時計、空ブロック許可と取消は隔離専用とする。

## 5. 試行予算と資源

試行数、wall time、RAM、disk、保存世代、最大Job、必要報酬・bondの支払可能額を開始前に検算する。落選を確認した同じ固定Ticketを繰り返し再評価せず、必要なら予算内で新規の正規試行を作る。

進行が止まったら期限待ち、入力拒否、モデル未承認、資料不足、当選落選、受賞不能、容量不足を区別する。保存台帳を保ったまま同じ原因を繰り返すのではなく、必要な実装又は設定を修正する。

snapshotは有限数とし、複製の実容量を確認する。不要な生成cacheを除去しても、活動中のclaim・署名・責任・曝露の保存を壊さない。

## 6. 完成の証拠

初期鍵・モデル・認可・有限費用設定を固定し、通常workerが登録から実受賞まで進み、先行責任期間中に後続登録も受賞することを確認する。controllerの担当は時計・障害注入・観測に限る。close、share、certificate送信の途中でrestart・通信遅延・reorgを与え、4ノードの同一選択枝・root・予約・責任lot・Ticket消費・原資と会計を照合する。manifestにはbinary、features、digest、genesis、params、時計を固定する。通常時間profileと隔離高速時計の結果は別に記録する。

Mainnetの新規genesisで上記の日程下界を選ぶ場合は有償TB1 trailerを `FOW1TB02` とし、authenticated-original/v1 の容量policy digestを署名対象に含める。旧 `FOW1TB01` は元のdigestと受付規則で読み取る。Testnetの既存genesis・署名済みassignmentへの適用には別の明示fenceを要する。

合意結果が変わる新日程・予約方式は、新規受付時に署名された契約版とnetwork policyの発効境界で選ぶ。発効値と公開操作は別決定とする。発効前に受理した義務は元契約で履行・復元・精算する。ローカルの診断と同一bytes再送は既存合意に適用できる。

claim ID、受付block/DAA、Panel承認、Court終端、Final、公開Court条件、正規当選Ticket、受賞block hash、初回submitBlock、P2P伝播、3peerのroot、仕事キー所有、消費index、予算差分、報酬UTXO、settled frontier、終了codeを保存する。

claim Finalと台帳確定を混同しない。通常block、heartbeat、fixtureだけの受賞、既受理blockの再提出は実LLM受賞の証拠ではない。E2E、容量・負荷、合意安全性の分析を別の結論として報告する。

## 7. 変更管理と公開

文書採択、code接続、短時間試験、Full試験、互換性・移行確認、公開activationを順に判定する。必要な署名codec、wire、policy、roster、fence、旧claim cut/drain、rollbackと停止条件を確定する。

既受理claimの受付時規則、署名、元期限、依存、責任を保持する。旧新consumerの二重発行、旧AUTOからBFT承認への偽装、旧beacon fallback、モデルroot差替えを禁止する。旧readerの維持は新規旧方式の入口を許すことではない。

リリースは固定commit/binary/設定を対象にする。既知失敗を隠して全成功と表示せず、公開の阻害条件を具体化する。VPS・配備・公開設定・実支払いは、ローカル検証とは別の明示的な作業として扱う。

## 8. 文書の再編と参照

現行RFCとADRはそれぞれ0001〜0020の20本である。同番号のRFCへ数式・形式・状態遷移・制約・受入条件を、ADRへ背景・判断理由・代替案・帰結を置く。旧71RFC・235ADR本文とその改訂複製をこのdocsに保持しない。対応表は旧参照の解決に限り、旧ルールの再採用やruntimeの自動移行を意味しない。

RFCの番号を変えてもwire・署名domain・既存enum値・block/claim IDを改番しない。残された実測ログは当時の構成の結果として読み、現行profileの完成証拠へ昇格させない。

## 9. 後発検証者による共謀claimの公開受入試験

隔離3ノードで、正規登録モデルに対しMが署名・commitmentの形式を満たす不正traceを提出し、選出Pが同じ実行を虚偽承認する。承認包含後に独立Hを起動する。Hにclaim ID、故障層、位置、使用するcheckerを教えず、通常の公開取得・独立再実行から不一致を局所化させる。通常取引・P2P・CourtでMとPを個別裁定し、両責任lotの実減額、Hへの支払い、burn、受取UTXOとrootの3ピア一致を記録する。検証省略や有罪状態の直接注入を用いない。

証跡は元claim・署名、選出表とHの参加時点、取得rootと再実行結果、notice包含のblock・DAA、各裁定理由、各lotの前後残高、受取先と決済位置、各consumerの期間中の寄与を同じ仕事IDで結ぶ。最大仕事で取得量・時間・証拠サイズ・処理容量を測定する。

境界試験は承認前後、新規bond参加、最後の適格noticeと直後、期限内notice後の継続、承認・Final・受賞との同時処理、正常claimへの虚偽告発、別claim・model・位置の証拠、資料遮断、担保逃避、大量の偽異議、無当選の提出、コピーと重複、途中crash、reorg、Pruned IBD、監視者の停止・復帰を含む。監視者ゼロの対照では検出の成否と実際の効果を記録し、監視の仮定が欠けた条件を識別する。

接続、短時間の敵対的試験、実モデルの隔離3ピア試験、全consumerの移行監査の順で判定する。初回申立期間・係争中の不可逆利益がゼロであることと、正当な後発者への実回収の両方が公開条件である。

### 当選候補限定Panelとの接続

新policyのcutはEXEC公開前の登録で決まる。境界の前後で旧登録・新登録を並行再生し、当選・落選・境界値、空PANEL集合、全slot当選、予約の付替え・解放、既存Court、元Ticket一回消費をrestart・reorg・pruned/archival IBDで照合する。 受付条件は[RFC-0004 §3](0004-fow1-execution-and-ticket.md)に従う。

## 10. 共通ランタイム・独自実装・モデル別更新の受入試験

対象はRFC-0002の実行契約と運用者責任、RFC-0007のMODEL_RULE_UPDATE、RFC-0012の個別責任である。以下は実装時の合格条件であり、表を設けたことを実行済みの証拠にしない。MODEL_RULE_UPDATE固有の試験はMainnet初回公開前の必須条件から除外し、具体的な修正案件に対応する実装の発効前に行う。

### 10.1 短時間の必須境界

| ID | 入力・操作 | 合格条件 |
| --- | --- | --- |
| RT-01 | 同一契約を公式CPU/GPU・独自同値実装で実行 | y/z/四Root/Ticketが一致し、実装名を理由とする拒否・slashなし |
| RT-02 | 独自実装の丸め、weight位置、Stop又はReadoutを改変 | 元契約の有界反証で不一致を裁き、署名した責任lotだけを処理 |
| RT-03 | 正しい独自出力と、規範に反する公式実装の出力 | ブランドによらず前者を正常、後者を元契約の違反として扱う |
| RT-04 | 元契約にない解釈を公式最新版又はBFTが後付け | 遡及有罪を拒否。未定義・矛盾は正規の停止・upgrade経路へ |
| RT-05 | local OOM、未対応契約、資料取得失敗、Root相違だけ | 自動有罪にしない。客観的提供義務違反は別の元条件で検査 |
| RU-01 | 技術互換な新ruleに専用権限のq YES | 固定epochでだけ発効。モデル市場・既存残高を再作成しない |
| RU-02 | q未満、q NO、期限切れ、採用票の転用、別model/chain | 新ruleを有効にせず、停止を解除しない |
| RU-03 | 未対応checker、任意nativeコード、無限資源の新rule | YESがあっても拒否。明示upgradeなしの意味追加を許さない |
| RU-04 | 同じ前世代の競合、二重票、crash・reorg後の再署名 | 競合更新を同時有効化せず、署名journalを保持 |
| RU-05 | 発効直前・同じ処理単位・直後にEXEC候補登録 | nativeが一意にruleを選択。cut後の旧候補追加・新freezeを拒否 |
| RU-06 | 旧ruleを先行freeze、新ruleを既知seedへ付替え | 旧集合は有限drainだけ。変更・再抽選・無制限先行登録を拒否 |
| RU-07 | 当選後だけ追加traceを用意、runtime版だけを変更 | 新必須関係の束縛欠落又は重複仕事を拒否。追加Ticketなし |
| RU-08 | 新rule発効後に旧claimを検証・反証・決済 | 元rule・署名・期限・lotを維持し、新checkerで遡及有罪にしない |
| RU-09 | 停止中に更新、又は廃止後に新世代を登録 | 更新は停止解除にならず、RETIREDから復活しない |
| RU-10 | Panel承認だけ旧rule、又は他claimの追加証拠を添付 | 元claim・rule・Panel duty・責任lotへの不一致を拒否 |
| RU-11 | 発効前後のsnapshot復元・pruned IBD・undo/redo | 各peerのrule選択・権利・責任・市場・rootが一致 |
| RU-12 | 署名更新承認の包含が遅れて最低告知期間を確保不能 | 固定発効を勝手に移動せず、ActivationWindowMissedで終了 |

### 10.2 省略経路への対策を検査するfixture

旧ruleでは正しい採掘値を安く求められることを明示した小規模モデルを用意する。その省略法、元の正しい値、追加する必須関係、旧新契約、費用の計測単位を固定する。新ruleで省略実装が必要な関係を欠落・偽造すれば、独立Panelと公開Courtが元署名の範囲で拒否・裁定できることを確認する。単に実行ファイル名を変えた対照実装は拒否しない。

新ruleの全関係も安く正しく作れる対照では、その結果を不正としてslashしない。省略法が残存する事実を記録し、BFT再評価・必要な安全停止へ戻す。この対照を欠いたまま「独自ランタイム排除」又は「LLM費用下界の証明」と報告しない。Panelの物理的な全量再実行費用も、署名や一致だけでは検査できない。

### 10.3 実モデル・通常経路の結合

短時間の契約・状態遷移試験の後、正式対応の実モデルと隔離3ノードで旧世代の正規claim、新ルール決議・発効、新世代の正規claimを通す。公式と独自同値実装の結果、Panel独立再実行、Court、Final、正規Ticket、受賞・一回会計・決済を同じ契約で照合する。旧世代の保留claimを残した更新、資料・義務保持、停止優先、再起動、reorgも確認する。G14と新規公開Courtの条件を使い、旧claimだけのGate Cを新経路の必須条件にしない。

最大許可jobで推論・Readout・trace書込・再実行・材料配送・Courtの時間と容量を分けて測り、追加ルールが元の期限・予約を破らないことを確認する。費用測定はその条件での実測であり、BFT票へ普遍的な数学証明の提出を再要求しない。

署名domain、wire/codec、rule選択、最低告知期間、旧freeze集合のcut、有限drain、旧reader、資源上界、全consumerと仕事キーの移行が確定するまで新更新経路を有効化しない。試験はローカルで行い、公開activationは対象ネットワークの別判断とする。

<a id="legacy-paths"></a>

## 11. testnet13前の旧経路削除と監査対象の確定

本節は2026-12-09の指示に基づくtestnet13用の設計草稿である。表の記載は実装削除、試験合格、公開有効化を意味しない。
既存の01〜28を追跡IDとして維持し、29〜33を追加する。IDは文書上の整理番号であり、wire tag、署名domain、DB番号ではない。
現行のG14、GC2、直接Court、TB1、MAD2、MOE3を正規経路とし、使用されない旧生成器・受付・実行系をtestnet13配布物から削除する。
本節の新方針はtestnet13新規契約に適用する。testnet12で成立した旧契約の署名、原資、期限、反証権、責任、決済を遡及変更しない。

### 11.1 処分の分類

| 判定 | 意味 | 完了の条件 |
|---|---|---|
| `REMOVE` | 対象profileで不要な実装、入口、専用依存を物理削除する | 生成から復元まで参照を追跡し、配布物・公開API・設定から除去した証拠がある |
| `MOVE_SHARED` | 現行用途もある部品を現行の所有moduleへ移す | 型・意味・domain・符号化・資産会計を保存して現行呼出元を接続し、旧wrapperを削除した |
| `HISTORY` | 既受理契約の完結又は履歴再生に必要な最小処理を保存する | 対象network・契約版・受付境界・削除可能条件が固定され、新規旧契約の生成に使えない |
| `KEEP` | 現行の規範を実装する機能を保持する | 担当RFC、通常入口、資源上界、保存・復元、受入試験が監査索引から追える |

同じファイル内に複数の判定が混在してよい。ファイル名、古いRFC番号、`legacy`、`dns`、`gate_c`、`bisect`という文字列だけで処分しない。
`None`、`false`、未発効fence、feature無効化だけでは`REMOVE`完了としない。旧wireを明確に拒否する最小の識別子・errorは、理由を明記した残存物とする。
専用型を消した結果、Borsh enumの番号が詰まること、予約済みtagを別用途へ再利用すること、既存fingerprintを黙って変えることを禁止する。

### 11.2 削除マトリクス

表の「処分」は機能単位の目標である。`HISTORY`の有無は、対象台帳の棚卸しと§11.4の条件で確定する。
コードパスは添付ソースにある調査起点であり、単独ファイルの削除命令ではない。通常の呼出元と共用依存も同じmanifestに含める。

| ID | 対象・コード起点 | testnet13の処分 | 維持する境界 |
|---|---|---|---|
| 01 | MAD2 authority不在時のActive fallback：`consensus/core/src/palw_state_v2/common_admission.rs` | 旧認可fallbackを`REMOVE`。有効な採用recordと明示genesis登録を共通判定へ接続 | 現行MAD2の採用・停止・解除・廃止、凍結roster、共通市場を`KEEP` |
| 02 | DNS/BFT投票・confirmed anchor・reorg veto：`consensus/src/pipeline/virtual_processor/dns_bft.rs`、`processor/dns.rs` | testnet13の独立投票・新anchor・veto・専用報酬を`REMOVE` | 退役前の旧履歴と未決bondを`HISTORY`。共用決済関数は`MOVE_SHARED`。peer discoveryのdnsseederは`KEEP` |
| 03 | 所有者だけによるmodel lineのRetired化：`consensus/core/src/palw_model_lines_v1.rs` | 単独writerを新規入口から`REMOVE` | 現行の専用BFT制御とBMR1を`KEEP`。旧事件は元権限で再生 |
| 04 | compact V4：`palw_claim_compact_v4.rs`、`palw_claim_compact_v1.rs`、kernelの`claim_compact_v1` | 常時拒否された生成・検証本体・policy・専用fixtureを`REMOVE` | 非V4 round検査を`MOVE_SHARED`。旧tag/table番号の拒否識別を保全 |
| 05 | 旧多数receiptによるlicence：`palw_panel_v2.rs` | 新規多数receiptの成功・受賞経路を`REMOVE` | G14選出1席の完全再実行を`KEEP`。既成立licenceの責任は`HISTORY` |
| 06 | S1部分coverageによる承認：`kaspad/src/palw_panel.rs`、`palw_panel/collector.rs` | 部分coverageを肯定承認へ変える経路と専用collectorを`REMOVE` | 現行公開監視の部分検査・局所化を`KEEP` |
| 07 | S2 optimistic licence：`palw_panel/batch_licence.rs`、旧Panel検証分岐 | 省略再実行・楽観的licenceの新規生成と受付を`REMOVE` | 元契約の既成立報酬・責任だけを`HISTORY` |
| 08 | shard licence：`palw_shard_licensing_v1.rs`、`palw_shard_panel_v1.rs`、`palw_panel/tir_shard.rs` | shard多数決でG14を代替する処理を`REMOVE` | 局所演算の分割、Merkle opening、現行搬送は`MOVE_SHARED`又は`KEEP` |
| 09 | Vertex票集計：`kaspad/src/palw_panel/vertex.rs` | 旧licence用の票生成・集計・状態を`REMOVE` | 使用中のP2P共通輸送、責任署名の再生を維持 |
| 10 | Panel=0/OPV成功Final：`palw_panel_free_v1.rs`、`palw_panel_free_gate_v1.rs`、`palw_opv_bootstrap_v1.rs` | Panel省略の新規Final・credit・報酬・有効化設定を`REMOVE` | 自由参加の公開Court、現行資料要求、監視者の立証権を`KEEP` |
| 11 | 旧独立Gate C：`palw_security_certification_fold_v1.rs`、`palw_rfc0018_v1.rs` | 旧契約を新規発行する抽選・受付・workerを`REMOVE` | 旧held reward・責任・署名を`HISTORY`。現GC2一式は`KEEP` |
| 12 | Final後receipt lottery・quantum別Ticket | 新規の追加当選権・追加仕事計上・再抽選を`REMOVE` | RFC-0004の元Ticket、一回消費、元の不変仕事キーを`KEEP` |
| 13 | audit meshの追加当番：`palw_mesh_v1.rs`、`palw_mesh_fold_v1.rs`、`palw_panel/mesh.rs` | 専用当番・新規拘束・旧報酬sweepを`REMOVE` | 自由参加の監視、正規Court、客観的違反の立証報酬を`KEEP` |
| 14 | Capped onboarding：旧model registry、`palw_onboarding_fold_v1.rs` | 試験採掘・追加席・準採用を作る経路を`REMOVE` | 登録artifactの技術互換検査とMAD2決定recordを`KEEP` |
| 15 | interactive paid rounds V3：`palw_claim_interactive_v3.rs`、`palw_claim_challenge_fold_v2.rs`、SDK `claim_paid_v2.rs` | StageMessage/FundRound/LockRound/RoundReceiptと新規対話Finalを`REMOVE` | 旧enrollment・lock・原資・refundの完結を`HISTORY`。共有署名検査を`MOVE_SHARED` |
| 16 | trap-or-nullと専用bounty：`palw_paid_claim_trap_v1.rs`、`palw_paid_claim_trap_fold_v1.rs` | 新規trap登録・deposit・抽選条件・専用報酬を`REMOVE` | 既受理deposit・held feeを元契約で清算。通常の不正反証・40/60回収を`KEEP` |
| 17 | SWC1/CAD1等の追加抽選 | 新規の別consumer・追加credit・再当選を`REMOVE` | 共通仕事identity、一回会計、使用中の算術・符号化部品を保全 |
| 18 | WorkBeacon・opt-in・seal-reveal：`palw_beacon_source_*`、`palw_claim_challenge_fold_v2.rs` | 新規の代替乱数source・専用役務・workerを`REMOVE` | 現行TB1・VSS・ML-KEM・公開復元を`KEEP`。旧releaseと資金義務は`HISTORY` |
| 19 | MAS1全PASS自動採用：`palw_mas1.rs`、remote `tb1_exposure/qf1.rs` | 全PASSによる採用と常時不成立の旧NewMining入口を`REMOVE` | 現行技術互換・MAD2採否を`KEEP`。旧停止証明の型・domainは用途分離 |
| 20 | Probation/Eligible/Lapsed・更新試験：`palw_model_eligibility_v1.rs`、同`_fold_v1.rs` | 封鎖済み試験・draw・fee・quota・更新sweep・grantを`REMOVE` | 旧Gate Cが共用するattestation型は`MOVE_SHARED`、未決支払は`HISTORY` |
| 21 | model-epoch多数票の補助金gate：`palw_econ_contracts_v1.rs`、同`_fold_v1.rs` | 廃止済みの補助金判定・専用writerを`REMOVE` | 現行MOE3と成立済みの元支払条件を維持 |
| 22 | 旧tier 0.3係数・年次昇格：`palw_model_tier_v1.rs` | 新規係数・昇格・専用状態更新を`REMOVE` | 全モデル係数1.0。旧状態の当時の値は`HISTORY` |
| 23 | MOE2直接払・旧whole単位：`palw_model_market_v1/moe2.rs`、`palw_state_v2/moe3_migration.rs` | 新規旧注文・旧報酬writerを`REMOVE` | 残高・reserve・注文・受取権・単位変換を保存して移行。`moe2`名の現行共用関数は`MOVE_SHARED` |
| 24 | 同一model lineの上書き・巻戻し | 新規artifact差替え・履歴再定義を`REMOVE` | 不変instanceと版付きルール更新、元Claimとの結合を`KEEP` |
| 25 | 延期中の画像・動画採掘 | 専用受付・worker・報酬・配置設定をtestnet13配布物から`REMOVE` | text共用runtimeと有効だった旧区間の必要再生を維持 |
| 26 | 延期中のモデル改善：`palw_improve_*`、`palw_panel/improve.rs` | 専用評価・昇格・新規資金拘束・workerを`REMOVE` | 現行推論・Courtの共用数値部品を`MOVE_SHARED` |
| 27 | 旧private burn-pauseのgenesis免除・登録者限定解除 | 新規例外writer・設定を`REMOVE` | exact markerで特定した旧契約を`HISTORY`。全モデル共通MAD2制御を`KEEP` |
| 28 | CourtOpenedから始まる対話二分探索：`palw_state_v2/objects.rs`、`palw_validate/court.rs` | 新規の二者往復・応答待ち・専用timeout裁定とworkerを`REMOVE` | 数値分割checker、直接証拠、資料Open/Part/Finish、独立分割搬送を`KEEP`。既存事件は`HISTORY` |
| 29 | ECDSA/secp256k1 EOA・session・permit認可：`misaka/evm/contracts/pq-account/src/MisakaPqSmartAccount.sol`、EntryPoint | RFC-0001のPQ-only境界に従い、新規EC認可・session selector・ERC1271の旧EC sessionを`REMOVE`又はPQ版に置換 | 所有者の正規PQ登録、PQ認可、旧資産の凍結・照合を`KEEP`。旧blockだけ当時の署名を再生 |
| 30 | Nodeの不要な全TRACE予約・Claimごとのモデル重複保管 | 正常時にGC2署名検査へ重ねた全量再実行・重複保管の算定を`REMOVE` | Panelの完全再実行、元契約のTRACE保持、共有資材refcount、Court保護容量は`KEEP` |
| 31 | 廃止設計本文・改訂コピー・旧運用手順 | 旧RFC/ADR本文、v1/v2/archiveコピー、現行入口からの誤誘導を`REMOVE` | RFC20本・ADR20本、小さな旧参照対応表、原本の実測証跡を`KEEP` |
| 32 | 廃止経路専用の設定・CLI/UI/SDK・fixture・依存 | 01〜30に属する再有効化入口と専用補助物を`REMOVE` | 現行の正常系・攻撃系・履歴互換試験は`KEEP`。旧fixtureの再利用理由を索引へ記載 |
| 33 | 退役済みPALW V1 credit overlay：`consensus/core/src/palw_credit.rs` | 既存の実行系削除を確認し、不要な公開設定を`REMOVE` | Borsh/fingerprintの予約型だけ残る場合は理由を記録。新genesis/schema分離時に最終判定 |

29にはEOA取引だけでなく、代理送信、bridge、permit、session key、ERC1271、管理者・proxy変更、委任先を含める。
ECRECOVER precompileを停止しただけで29を完了としない。任意bytecodeが旧検証を実装できることを前提に、RFC-0001・0015の全EVM認可境界と未審査コードの永続実行拒否を検証する。
30は新規契約の不要な義務と二重算定を外す方針であり、既受理資料の物理削除や保持時間短縮の許可ではない。
MWA1、新認証state map、未採択の保持期間・容量案を、未発効という理由だけで削除対象に追加しない。

### 11.3 生成から復元までの追跡

削除対象ごとに、次の各面をmanifestで列挙する。対象なしの場合も、検索範囲と根拠を記録する。

| 面 | 必須確認 |
|---|---|
| 生成 | wallet、SDK、CLI、Studio、template、fixture、daemonが旧payloadを新規生成しない |
| 受付 | RPC、mempool、P2P、block本体、merge-set、内部queueが同じ版境界で拒否する |
| 実行 | fold、worker、scheduler、timeout、報酬、slash、資金解放に旧新規効果が残らない |
| 搬送 | message種類、gossip、request/response、outbox、再送、bulk供給の専用経路を追う |
| 公開面 | CLI help、RPC schema、SDK export、UI導線、診断・設定例を更新する |
| 設定 | preset、後段setter、feature、環境変数、private overrideに再有効化入口を残さない |
| 保存 | row、table、index、commitment、journal、snapshot、pruning、readerを分類する |
| 復元 | restart、crash recovery、undo/redo、archival/pruned IBDの旧新境界を再検証する |
| 依存 | module宣言、Cargo workspace/crate/features、生成コード、専用assetを追う |
| 試験・文書 | 旧機能を成功させる専用fixture、期待値、説明、リンクを削除又は履歴試験へ限定する |

複数用途の部品は現行の呼出元を列挙してから移す。新旧の同名wrapperを並置しただけで統合完了としない。
名前の変更で合意IDが変わる場合は改名を行わず、意味を明確にするコメントと型境界を用いる。
廃止機能のfixtureを通常回帰から外す場合、同じ入口で旧入力を拒否する負例と必要な履歴再生試験を残す。

### 11.4 既存義務と履歴reader

旧経路の受付停止と、既受理義務の完結は別遷移とする。
移行manifestに、契約版別の未決Claim、Court、資料要求、release、Bond、注文、返金、未払い報酬、未消費権利の件数・金額・commitmentを記録する。
「コード上は使わない」「最新画面にない」「期限が過ぎた」を残債ゼロの証明にしない。
元期限内に受理された申立て、保持中資料、係争中の担保は、当該契約の終端条件まで保持する。
対話経路を止めたこと自体を当事者の不履行として新たにslashしない。
旧資産を清算できない場合は保全状態と再開条件を記録し、burn、所有者再割当、成功Finalへの書換えで消さない。

`HISTORY` entryは、対象genesis、受理DAA、契約版、署名domain、読み出すtable、呼出元、終了条件を必須とする。
入力が対象範囲外なら旧経路へfallbackせず拒否する。通常の生成器・CLIから新契約を発行できないようにする。
履歴を読むためだけの型から、新規台帳writerへ到達できない構造にする。
署名journal、TB1 share曝露journal、未決責任の証拠は、可逆な枝状態のpruneと分ける。

旧実行系をtestnet13のbinaryから全て外す場合は、§12の移行方式でT12の再生環境と移行起点を確定する。
同一履歴をgenesisから再生する仕様なら、その再生に必要な最小readerは`HISTORY`であり、未使用実装とは分類しない。
古いbinaryで再生したという申告だけでsnapshotを信頼せず、元commitment・供給量・責任・所有者・移行権利を照合する。
根拠が不足するentryは`REMOVE`完了にせず、該当する公開条件だけを未達とする。

### 11.5 現行Court・GC2の維持

新規G14はproducerを除く選出1席が完全再実行する。新規GC2は同じPanel登録から独立担当を選び、元G14担当を承認数へ含めない。
GC2未成立の仕事は選択score、safe/settled frontier、追加EXEC credit、後続確認量、拘束報酬支出に寄与させない。
Node正常時は元Claim、四Root、割当、資格、署名domain、定足数、期限、責任Bond、一回計上を検査する。
GC2証明書に全TRACE・全モデル重みを添付させることを正常経路の条件にしない。

監視者の直接取得、相手と対話しない自己完結した局所反証、Nodeの決定論的局所裁定を維持する。
資料不足時の有界な公開要求と、公開資料Open/Part/Finishは、旧二者対話とは別機能として`KEEP`に分類する。
独立した分割反証の保護容量を通常資料要求から隔離し、先着要求で元の反証権を失わせない。
Court判定・個別実回収・40%立証報酬/60%burn・二重回収拒否を削除前後で照合する。

共通モデル資材はartifact root等の正規identityで共有し、参照中の別Claimがある間は削除しない。
Claim固有TRACEは元Originalのcommitment、保持義務、期限、責任主体と結合する。
Node資源予約の削減は新規契約から適用し、Miner/Panelの全再実行や資料供給を削除したと扱わない。
`palw_gc2/registration.rs`の未採択TRACE保持policyや試験用の幅を、公開保持値として使用しない。

### 11.6 監査索引と文書整理

現行RFC20本・ADR20本を維持する。RFCには実装契約、ADRには選択理由を置き、同じ規範を両方に複製しない。
旧RFC/ADR本文のarchive、RFC-v1/v2、改訂コピーは作らない。削除履歴はGitと小さな対応表で追跡する。
技術補助資料は現行の担当RFC・適用profile・用途を持つものだけ現行入口へリンクする。
過去の生ログ、失敗結果、実測データ、署名済み原本は監査証跡として保存し、現在の成功証拠とは区別する。
旧証跡内の本文を現在仕様へ書き換えない。参照先の削除は固定commitへの参照又は対応表で解決する。

監査索引は次の最小schemaを持つ。これは文書用metadataであり、新たな合意wireではない。

```text
AuditEntry {
  id, subject, disposition,
  normative_refs, affected_networks, contract_versions, activation_ref,
  source_paths, symbols, callers, producers, acceptance_entries,
  workers, transports, rpc_cli_sdk_ui, config_features, dependencies,
  wire_ids, signature_domains, db_tables,
  shared_owners, historical_reason, pending_obligations_root,
  removal_conditions, tests, evidence_refs,
  source_commit, candidate_digest, result, unresolved
}
```

`result`は`NOT_STARTED / STATIC_ONLY / REMOVED / BUILD_PASS / RUNTIME_PASS / RELEASED`を区別する。
`HISTORY`は保存理由と削除可能条件が空なら監査未完とする。`KEEP`も担当RFCと通常呼出元が空なら監査未完とする。
実装がない提案、未実行の試験、採択済みだが未発効のpolicyを成功へ自動昇格させない。

機械検査はmanifestの全entry、現行module/依存、RPC schema、設定、禁止された新規生成器、参照切れを照合する。
検索結果ゼロだけで到達不能としない。通常入口からの呼出関係と、設定組立・復元時のdispatchも確認する。
文書検査は `docs/maintenance/generate_indexes.py`、`check_design_docs.py`、`check_docs.py` を使い、既存欠落と今回追加の欠落を分ける。

### 11.7 削除の受入表

| ID | 必須試験 | 合格条件 |
|---|---|---|
| DEL-01 | 旧wireをRPC/mempool/P2P/block/merge-setへ送る | T13新規受付は全入口で拒否し、資産・予約・creditを作らない |
| DEL-02 | 対話相手なしの正常Claimと直接反証 | G14→Final→一回受賞、GC2→credit、Court裁定・実回収が通常経路で進む |
| DEL-03 | 旧pending契約の清算 | 元期限・署名・Bond・返金・支払が保存され、二重支払と強制失効がない |
| DEL-04 | 旧Gate C証明の転用、同一G14席のGC2算入 | 新規GC2の資格・domain・定足数・一回性で拒否する |
| DEL-05 | 旧DNS投票・anchorをT13へ投入 | DAG選択・creditへ影響せず、現MAD2・TB1・peer discoveryは動作する |
| DEL-06 | 旧市場・注文・残高の移行 | UTXO/EVM/POSITION、reserve、総供給、未払い責任が一致する |
| DEL-07 | 共通資料を複数Claimで参照し片方だけ終端 | 他方の義務中は削除せず、合法な終端後だけ解放する |
| DEL-08 | restart/crash/reorg/undo-redo/archival・pruned IBD | 同じ選択枝のroot・残高・責任・Ticket消費先を再現する |
| DEL-09 | EC session/permit/relay/proxy/旧selector | 全EVM資産・権限の旧EC認可は失敗し、正規PQ経路は成功する |
| DEL-10 | 配布feature・binary・CLI/RPC・依存の照合 | 不要な旧worker・生成器・公開設定・専用依存が残存しない |
| DEL-11 | RFC/ADR/補助資料/証跡の索引検査 | 正本各20本、新規参照欠落ゼロ、削除理由と保存理由が追跡できる |

各試験は対象commit、profile、境界、入力、期待結果、実測結果、証跡digestを記録する。
旧契約の再生成功とT13新規経路の成功を同じ件数に合算しない。削除完了は表の静的・実動条件を共に満たした時だけ記録する。

### 11.8 添付ソースから確認できた削除上の注意

- compact V4は設定・オブジェクト受付で常時拒否されるが、`validate_paid_round_v4`はnon-V4検査にも使われる。
- `CourtOpened`は`held_context_ladder`がある場合だけ拒否され、全profileで無条件に死んでいるわけではない。
- `palw_claim_challenge_fold_v2`にはinteractive roundの通常dispatchが残る。実装の存在と実台帳の利用件数は別である。
- `dns_finality::coinbase_spend_settled`はTB1のfunding/ready feeでも使われる。旧投票の廃止と共用決済の削除を混同しない。
- `palw_security_certification_fold_v1`は旧受付DAAを読む。現GC2の削除対象にしない。
- `MisakaPqSmartAccount`にはsecp256k1 session認可がある。名称にPQを含むことを合格根拠にしない。

これらの静的所見は、公開網の現在値、未決契約ゼロ、削除後のビルド成功を証明しない。


### 連続受賞の4台照合

以下はT12側で引き続き確認する通常経路の観測手順である。T13の削除完了とは別に記録する。

隔離paid Devnetでは `mining review-continuous-awards --peers ADDR2 ADDR3 ADDR4 --first-claim CLAIM1 --second-claim CLAIM2` を使用する。第1ノードは通常の `--rpc ADDR1`、profileは起動時と同じものを与える。観測時は4台のsinkが一致していることが必要である。P2P IDとloopback endpointがそれぞれ4つ異なることを確認する。

第2登録を含むheaderがcommitした親状態で、先行Claimのminer lotが実際に拘束されていたことを読む。第2受賞blockを選択親とする直後のheaderから、その時点の両Claimの責任lot、予約、Ticket消費先、EXECとPANEL証明書、G14承認、Final、受賞原資outpoint・会計を照合する。各ノードで専用補助金と受賞coinbaseの該当出力を認証済みbodyから照合し、2件のattempt・予約・work・原資が異なることを確認する。4台の結果と最後のsinkが一致した場合にJSON記録を出す。この観測は、起動時のbinary・profile、workerの自動動作、および障害注入・復旧の実行記録と併せて保存する。

同じEXEC closeで受付した2人の受賞は `--shared-exec` を付けて照合する。受賞順にClaimを指定し、同じ選択closeの異なるslotであること、受付前の親状態には各予約がなく直後の状態には両slotの資料保持量があること、第2受賞時点でも各予約の保持量と期限別Court日程を確認できることを調べる。独立したTicket・原資・会計は両方のClaimについて照合する。この記録はG03の同時受付とG11の複数利用者に使う。先行Claimの責任期間中に新たな登録を受け付けた証跡は、別のEXEC closeによる通常の連続受賞照合で取得する。

別々のEXEC closeでの連続受賞には、先行Claimの予約が残る同一台帳で通常のROLE後継認可と発効を通す試験を含める。直前の登録で確定していた後継scheduleを参照し、受付時に割り当てた取得・提出・裁定の位相と後継EXEC・PANEL closeが到達可能なDAAの範囲を照合する。既存の予約と衝突する場合は後継認可の拒否理由を記録し、先行受賞、Ticket消費、予約、責任期限が維持されることを4台で確認する。正常系では先行責任を保持したまま、後継の発効後に通常workerによる登録から受賞までを追跡する。

## GC2新規契約

GC2は新規登録に適用する版付き契約である。以下は2026-12-07の指示に基づく隔離実装・検証の規範とする。公開パラメータと発効境界は未採択。既受理Claimは受付時の署名、期限、責任、会計に従う。

従来のG01〜G11に、同一Claimの後参加Court・実回収のG12、Gate Cを含む正規履歴選択と安全性のG13を加える。G13ではGC01〜GC26、関連するCourt・成熟・復元試験、正常Claimの対照と継続を評価する。G12では同じClaimの受付から実回収までを追跡する。単体試験や旧profileの証跡でGC2実動を代替しない。4台と4席は独立に記録する。

### GC2 世代分離

activation network、genesis、profile、開始境界を明示し、その後の新規登録からGC2を適用する。

旧Claim、旧Gate C、現行Gate CなしClaimはそれぞれ元契約で終端する。旧signature、wire tag、expiry、lot、成立報酬を現在時刻で書き換えない。

GC2開始後に新規のG14担当を受けるPanelは、共通Panel登録の更新で両役務契約と必要資源を受諾しなければならない。更新しない旧Panelの既存義務は元契約で終端できるが、新規GC2のG14だけを続ける資格は与えない。両役務を受諾する更新であり、別Gate Cサービスへの二重加入ではない。

旧profileの未認証weightを、新しいGC2起点で認証済みと見なすことを禁止する。移行起点には明示的な監査済みcheckpointと残債一覧を用意する。未処理の旧義務は旧経済契約として保持し、新creditへ自動変換しない。

移行が難しい場合は隔離Devnetで新genesisから検証する。その成功を、既存公開網への無停止移行の成功と扱わない。

### GC2 独立隔離manifestとDB writer境界

GC2の追加規則は既存のpaid-genesis manifestと別の固定ファイルでpinする。元genesis、Params、schedule、元署名済み義務を保ったまま導入し、GC2 dealer付きの別genesis manifestへ差し替えない。公開presetはこの追加manifestを持たず、GC2は無効のままとする。

独立manifestのframingはmagic `MSKGC201` とversion1のBorsh本文とし、全体4096 bytes以下、末尾余剰なしとする。本文にはnetwork、genesis、header_version=3、activation DAA、bootstrap、history上限、certification条件、raw dealer descriptor、confirmation_workのunsigned512bit little-endian値とconfirmation_depthをこの順に保持する。全体IDは `MISAKA/PALW/GC2/isolated-protocol-profile/v1` と本文へのSHA3-512で導出する。派生した全体IDや、GC2導入後のschedule IDを自身の前画像へ入れない。

bootstrapはblock hash、DAA、blue score、PALW/UTXO/EVM、実効順序、認証index、未決責任、保持資料の各rootと、元consensus identity/schedule IDを固定する。EVM未発効時の零EVM rootを除き、必要rootの零値を欠落扱いとする。実4 DB・旧journal・元契約の棚卸しとの一致をrootで検証する。番号や高さだけを信頼起点とせず、旧weightを新creditへ移さない。

historyにはmax_merge_groups、max_accepted_transactions、max_parent_reads、max_parent_edgesを含める。certificationにはfaults、max_positions、max_population、max_reservations_per_panel、minimum_liability_per_position、max_replay_window_daa、max_certificate_bytes、max_certificates_per_block、max_observed_certificatesを含める。確認量/深度を含め、ゼロ・欠落を無制限と解釈しない。数値は隔離の役務・容量・試行予算の採択値を使い、公開値へ流用しない。

既存paid manifestにdealer descriptorがある場合は一致を要求する。ない場合は独立manifestのactivation以後に成立する新規dealer権限だけを導入する。元Paramsのlegacy identity/scheduleとgenesis/networkを照合してからprofile capabilityを作る。bootstrap DBの検証と旧義務の継承確認が済む前に有効化しない。

confirmation_depthの後にmaturity: Option<MaturityRules>、続けてforfeiture: Option<ForfeitureRules>を明示する。MaturityRulesはfrom_daa、max_original_depth、max_custody_bytes、max_progress_bytesの4つのu64とし、from_daaはbootstrap DAAより後の有限値、各上限は非零・有限、byte上限の加算・usize変換はcheckedとする。depthをdとするとprogressは150+216*d以上、custodyはmax(5921,506+216*d)以上を要し、乗加算overflowを拒否する。G05の開始境界はGC2 header activationと独立であり、同値を要求しない。Noneまたはfrom_daa未満は旧成熟経路とrootを保持する。Some以後も元source・受賞・policy・期限・旧v1残額を保存し、処分権や没収配分を追加しない。G05 terms IDは `MISAKA/PALW/MOE3/maturity-sweep/v1` とBorsh(network,genesis,MaturityRules)へのSHA3-512とする。全体profile IDはこのOptionを含むraw manifest全体をpinする。

ForfeitureRulesはversion:u16=1とfrom_daa:u64だけを持つ。from_daaはbootstrapより後の有限値、maturityはSomeを必須とし、率などの自由値を増やさない。terms IDは `MISAKA/isolated/MOE3-worker-forfeiture/v1` とForfeitureRulesのcanonical BorshへのSHA3-512である。全体profile IDは両Optionを含む。実適用は新GC2 wrapperのowner署名・正確なprofile一致・GC2 activation・maturity開始・登録open_daaがforfeiture境界以後であることを全て満たす元契約だけとする。元registration、Original、profile/rules IDをimmutable sourceに固定し、既存LockedAwardへmarkerを後付けしない。

version1が許す新規処分は、正規Courtの確定反証に対する未成熟・未市場執行のworker予算 `D = purchase - lp_cash` の一度だけの失権burnである。LPのJ+A、Panel/BFT役務P/F、fee、元v1の残額/期限、既払い分は元契約に保持する。元市場注文は終了させ、縮小注文への書換えをしない。実UTXO debit、失権receipt、用途別残額、注文終端、MuHashを同じ原子deltaへ確定し、v2の元期限後burnは既失権額を引いた元残額だけに作用する。公開fence/配備/REVIEW_HOLD解除の権限は含まない。

DB writer versionは10とする。新binaryは旧version8/9を読み、consensus instanceの書込開始前にmetadataだけを同期WALでversion10へ更新する。旧header行・UTXO行・既存世代は書き換えない。これは保存形式のwriter gateであり、GC2合意の公開発効とは別である。GC2がまだ無効でも新版writerが稼働する前にこのgateを確立する。

v0/v1/v2 header行とv3行はversion-aware serde/bincodeで混在読取する。旧prefixのHeader2互換は実key不在時の既存経路として残し、破損した新行を旧行と再解釈しない。version10を知らない旧binaryは起動前に拒否し、削除・再ラベルへ進まない。rollbackは停止時の移行前checkpoint/backupと対応binaryを組にして行う。metadata更新失敗時はconsensus writesを始めない。

Header型、Borsh、binary serde、WRPC、P2P/RPC、独自import reader、native resource scanner、historical measurementを同じ候補で検証する。旧bytesの固定、Headerの後ろのblock_level/次Headerを消費しないこと、v3固定192B、未知版・切断・混在不整合、restart/reorg/IBDで同じrootへ復元することを必須回帰とする。

### GC2 実施条件

実装・攻撃試験の段階は、**単一エージェント、単一worktree、既存の隔離4ノードDevnet**を使う。短窓genesis・高速ブロックの既存許可は隔離用途に限る。

公開ネットで攻撃しない。検証Nodeの合意無効化、架空署名、DB直接書換え、強制当選、強制Final、強制受賞、PoW/認証skipで正常経路を代替しない。

今回のRFC作成は設計作業であり、この実動試験を実施したものではない。

### GC2 Gate CとDAG安全性

| ID | 試験 | 合格条件 |
|---|---|---|
| GC01 | 正常Miner＋G14一席 | Gate C/Court満了を待たず正規暫定受賞。拘束出力とTicket消費を記録 |
| GC02 | 同一attemptで偽Rootをhash探索 | G14共謀で暫定受賞できてもGate C不成立、全安全性consumerへの寄与0 |
| GC03 | 多数の偽Claim | 通常の制限内で発行させ、不当なweight、EXEC増幅、frontier進行なし |
| GC04 | G14票をGate Cへ転載 | 割当・domain・主体の不一致で拒否 |
| GC05 | Gate C一部無応答 | qを下げず、無料再抽選せず、元契約内で終端 |
| GC06 | threshold内の悪意席 | 虚偽認証を拒否し、正常仕事は規定条件下で認証可能 |
| GC07 | 署名subset・順序・carrierを変更 | 同じWorkKeyから一件のcreditのみ |
| GC08 | 他枝のanchorへ証明を付替え | 文脈・規範入力不一致で拒否 |
| GC09 | 共通祖先のcertificateを両枝へ転載 | 両枝に共通する加点だけ。片枝の追加支持にしない |
| GC10 | ゼロcreditの子・heartbeat大量追加 | secure head、safe frontier、pruning権威を進めない |
| GC11 | private branch内の期間満了 | 時間だけでGate C・成熟・旧鍵の権威を生成しない |
| GC12 | 受賞前の仕事を受賞後に掲載 | 対象受賞の後続確認に数えない |
| GC13 | 競合枝・分断・遅延公開 | 同じ有効データ集合で4Nodeが同じ選択親・rootに収束 |
| GC14 | header/body到着順を変更 | header hintが正規選択を上書きしない |
| GC15 | 最初の認証と並行Claim | bootstrap循環なし。無関係な正常Claimが継続受賞 |
| GC16 | Gate C支配を意図的に成立 | 有効な反証でSafetyFault。自動巻戻し・偽の確定継続なし |
| GC17 | 原子登録の資源・元本不足 | 部分状態を書かず拒否。同じBondで無限責任を持てない |
| GC18 | 同じ資本を多数鍵へ分割 | 選出確率・最大授権量の増加がないことを規範式と統計で確認 |
| GC19 | abortを含む大量抽選 | 全試行をLへ計数。期間全体の誤認証リスクを報告 |
| GC20 | q署名のgossip・集約者隠蔽 | 誰でも証明を再構成。特定carrierの検閲だけで認証資料を隠せない |
| GC21 | PanelをG14専業/Gate C専業として登録 | 片方だけの有効登録を拒否し、共通登録だけを受理 |
| GC22 | 同じPanelへ別Claimの両担当を割当 | 同じ資格・鍵・Bondから、別DutyIDと責任lotで正規に履行 |
| GC23 | 同じClaimのG14担当をGate Cへ計数 | 元担当除外とdomain検証で拒否。不足時も戻さない |
| GC24 | Gate Cだけ休止・容量0でG14継続 | 新規両役務の共通稼働条件に従い拒否。既存義務は保存 |
| GC25 | 共通Bond・容量へ両担当を同時割当 | 原子的に合計予約し、過大割当・二重担保なし |
| GC26 | 非Panel監視者が反証を提出 | Gate C役務への加入を要求せず、正規Courtで受付 |

### GC2 G12：同一共謀Claimの事後反証・実回収

同一Claimについて、元のA03〜A10を連続して実証する。

1. 不正Miner・共謀G14の正規鍵、元登録、自然当選Ticket、責任lotを用意する。
2. 偽計算のOriginalから、受付可能な範囲でG14承認・暫定Final・PALW受賞まで進む。
3. GC2ではここでGate Cが拒否し、合意weightが0であることを別途確認する。Gate Cを強制成功させてG12成功としない。
4. Final/受賞後に、元Miner・G14・TB1 cohortと独立した監視者が参加する。
5. 正規経路から資料を取得し、攻撃fixtureの正解や秘密鍵を使わず完全再計算する。
6. opening・局所反証を提出し、元Panelの同意なしでCourtが受理する。
7. Miner・G14それぞれの元義務を判定し、実Bond残額を減らす。
8. 新版の発見報酬40%、burn60%、責任解除、未成熟原資の処分を全会計で確認する。最小単位で2と3に分割回収した場合、報酬増分は0と2、累計burnは3となる。発効境界前後の各100単位で旧版49/51・新版40/60を照合し、再編・再適用・IBDで支払総額と残余が一致すること。

資料隠蔽・改変・一部欠落は別branchまたは別実行で試し、計算不正と供給義務違反を区別する。ROLE世代交代後の後参加検証者も含める。

### GC2 Court、成熟、復元

| ID | 試験 | 合格条件 |
|---|---|---|
| CT01 | 無効分割2件の完了/放棄 | 枠返還後に有効な後発反証を受理 |
| CT02 | 先頭断片だけで放置 | 個別進捗期限で終端、永久拘束なし |
| CT03 | 再送・別名義・restart | 元notice/resolve/lock終端を延ばさない |
| CT04 | 最遅noticeで最大証拠を開始 | 元予約内で搬送・裁定・実回収を完了 |
| CT05 | 分割枠使用中の直接反証 | 既存直接経路で受付可能 |
| CT06 | 正常Claimへ無効反証 | 誤Slashなし、即時生成を継続 |
| CT07 | 同batchの反証・Bond解除・成熟 | 正規の適時反証が先行し、回収逃れなし |
| CT08 | 応答機会・帰責不足 | 自動有罪にせず、有限の不確定終端 |
| CT09 | 反証検閲・想定超過負荷 | 保証外を明示、未認証creditの解禁なし |
| CT10 | 同じ不正を別立証者が再提出 | 二重回収・報酬の盗用なし |
| CT11 | 正常受賞の完全成熟 | 診断フラグだけでなく実UTXOを一回支出 |
| CT12 | 攻撃者への40%還流 | 純損失0.60Sのケースを経済評価へ反映 |
| CT13 | Court中の別正常Claim | 正常採掘・認証・受賞を継続 |
| CT14 | 回収/解放途中のcrash | 原子的復元と会計保存 |
| CT15 | reorg、cold restore、pruned IBD | lot、receipt、権利、選択親、state root一致 |
| CT16 | 古い鍵・古いbootstrap | 偽歴史を現行認証として採用しない |
| CT17 | 資料GCと最遅事件 | 必要資料を保持し、無断削除なし |
| CT18 | CPU/GPU、全局所関係の不正注入 | 正常値一致、有効反証のみ採択 |
| CT19 | ROLE候補上限+1 | active集合全体を停止させず、正規待機/拒否 |
| CT20 | 公開境界、旧新Claimの混在 | 旧署名・期限・責任を不遡及で再現 |

### GC2 保存する証跡

各実行は、元network/profile/genesis、Original/Claim/Ticket/WorkKey、実行anchor、Miner/G14/Gate C席、抽選証明、四Root、再計算結果、不一致位置、Court本文・受付位置、責任lot、前後実残高、報酬・burn、認証index、成熟receipt、通常Claimの継続、4Nodeの選択枝・state root、restart/reorg後の一致を保存する。

攻撃が入口で拒否された場合は、拒否した正規条件を記録する。禁止されたfixtureで障壁を外して先へ進めない。

単体試験、署名検証だけのmock、合意skipの旧fixtureだけではG12/G13合格としない。結果・失敗条件・未実証項目・修正・再検証をPLANS.mdへ記録する。

### GC2 必須パラメータ

| 分類 | 必須の値・根拠 | 欠落時 |
|---|---|---|
| 世代 | network/genesis/profile/activation、旧新境界 | 新規登録拒否 |
| Panel | 共通登録、両役務受諾、共通容量、休止/退出境界 | 片方だけの新規担当を許可しない |
| Gate C | m、q、抽選方式、故障仮定、最大L、応答期限 | 認証・公開有効化拒否 |
| 独立乱数 | freeze、TB1 session、秘密分離、abort規則 | 再抽選fallback禁止 |
| 元本 | 役割/席/Claim別責任額、同時上限、元終端 | 予約拒否 |
| 仕事 | 入力写像、target、重み式、整数幅 | credit拒否 |
| 確認 | confirmation_work、confirmation_depth、根拠 | 外部確定・成熟を提供しない |
| Court | 最大証拠、全資源、active上限、全期限、全費用 | 受付拒否 |
| 資料 | manifest、保持者、保持終端、役務予算 | Gate C認証拒否 |
| 同期 | checkpoint手続き、最大離脱/partition期間 | 同期・確定を保留 |
| 復旧 | SafetyFault検出、保存、復旧profile手順 | 自動復帰禁止 |

ゼロ・欠落・未知値を無制限や無検査として解釈しない。公開の数値を隔離短窓genesisから転記しない。

### GC2 実装順序

1. **契約・入力結合**：新profile、WorkContext、独立乱数、wire/domain、一意性を定義する。
2. **Gate Cの正規接続**：旧部品を再利用し、公開FOW1、役務予約、完全再実行、元本、manifestを接続する。
3. **DAGと全consumer**：新しい選択式、ゼロcredit、IBD、pruning、RPCを統一する。
4. **Courtと元本**：split有限化、実回収、同batch順序、不成功終端を実装する。
5. **正常成熟と出力**：MaturityReceiptから実UTXO・EVM・外部表示まで接続する。
6. **復元・長期鍵・移行**：bootstrap、GC、journal、旧新契約の共存を実装する。
7. **G12/G13実動と容量測定**：隔離4Nodeで攻撃・対照・正常継続を実施する。
8. **公開判定**：安全性分析、パラメータ、性能、運用手順、証跡を揃えた後に別途判定する。

採掘速度を達成するためにGate Cを省略したり、公開profileのfenceを先に解除したりしない。認証費用・遅延が利用条件に収まらない場合は、未完成のまま公開せず、モデル・負荷・設計を再検討する。

### GC2 T12公開候補の完了条件

以下の全てを満たすまで、本案をT12安全性対策の完了としない。

1. Miner＋元G14共謀の偽Claimが、Gate C前に安全性weightを得られない。
2. Gate Cが元仕事・計算前履歴・独立抽選・資料・元本へ結合している。
3. 旧Gate Cのpublic待ち・循環乱数・後発weight取消しを無検討に復活させていない。
4. ゼロcredit carrier、certificate転載、履歴付替え、私的な時計進行に選択上の優位がない。
5. 採択した故障・資本・仕事・通信モデルで、common-prefix等の分析と実動結果が説明できる。
6. 正常Claimは即時生成、Gate C認証、後続確認、Court終端、実支出まで進む。
7. 後参加の独立検証者がG12の客観的反証・双方の実回収を実行できる。
8. 無効反証、枠消費、最遅申立、再送、再起動、reorgで誤Slash・永久拘束・二重会計がない。
9. Gate C自体の誤認証ではSafetyFaultが働き、既存ブロックの自動巻戻しや偽の確定継続を起こさない。
10. checkpoint依存、計算費用、署名閾値、検閲下の回収限界を公開説明から隠していない。

**本案は、一つのPanel登録にG14とGate Cの両役務を必須として持たせる。G14の即時生成を維持し、同じPanelプールの別担当によるGate Cを合意creditの前に接続する。その接続を安全にする入力・履歴・会計・同期の契約も同時に改訂する。**

### T12 隔離 GC2 のローカル保存と公開順序

旧 `VirtualState` の bincode 本体を変更せず、prefix 64 の `MSKGCV01` 固定 722 byte 行で ledger tip、secure head、実親状態の各 commitment、実 acceptance order、certified index と旧 virtual 全 field の canonical fingerprint を結ぶ。raw GHOSTDAG の selected parent は ledger tip の代替値にならない。prefix 65 の accepted-link 行はローカル codec `MSKGCL02` / version 2 / 固定 828 byte とし、core の固定 `Gc2LinkRecord` に実 SecurityParent の inner PALW root、DAA/blue、350 byte 以下の canonical committed leaf と長さを保持する。残りは零 padding に限定する。

再読出しでは、通常 UTXO 検証済み status、実 header、実 parent point、実 parent inner post-root、当該 point の既存 committed-leaf grammar、実 acceptance data と UTXO multiset を再照合する。内部 root と leaf を包んだ header commitment を同一視しない。保存された leaf の既存 Rule-E 指標を GC2 credit として利用しない。旧・未知 tag、extent、padding 不整合は拒否する。この隔離候補はまだ稼働しておらず、初期試作 `MSKGCL01` を稼働 DB の暗黙移行形式とはしない。

VirtualState と GC2 sidecar は UTXO/PALW/EVM と同じ DB batch へ stage し、commit 前には通常 cache と LKG のどちらも公開しない。commit 後に durable sidecar の全値と VirtualState の実保存 byte digest が一致したときのみ、一つの世代で LKG を公開する。バッチ破棄、commit 未実施、保存 byte 不一致では旧 LKG を保持し、後者では処理を保留する。serializer と WriteBatch の追加記憶域は実 serialized-size に基づいて事前予約し、publication capability が DB commit まで保持する。diff fingerprint の hash walk は既存 UTXO transition の所有値を読み、実 entry 数と script 長に比例した追加 local capacity を事前予約する。これらはホスト資源の admission であり、新たな consensus cap ではない。

### 隔離GC2共通Panelの新規P2発効

P2は明示採用した新規隔離manifestのversion=2、外部magic `MSKGC202`、全体ID domain `MISAKA/PALW/GC2/isolated-protocol-profile/v2` に限る。元のmanifest数量・上限・期限とdealer限定profile IDの導出を維持する。P1用の版1manifest・登録・未終端義務は元のbytesと署名で完結する。P2登録と元本・資源予約にはRFC-0011のP2規則を用いる。公開網の発効点や既存DBの移行時点はこの隔離契約から導出しない。

For a P2 close, retain the original registration, native accepted enrollment locators, complete booked common pool, combined native stock/service and separate G14 and Gate C lot indices. Replay two valid threshold subsets with overlap through selected acceptance. Observe one stable work credit, the union of actual signers, signed position multiplicity and selected receipt identities. A timely public computational ruling must debit only those proven positions. Compare the cumulative amount at the original contract rate, burn, untouched bystanders, recovered source and restored journal across disconnect and restart. A late filing, forged vote, unfinished upload, or gossip-only subset supplies no such debit.

An independent P2 replay worker uses the ordinary node option `--palw-tb1-custody-dir=<directory>`. In that directory, `gc2-panel-worker.json` contains `version` (2), `genesis`, `profile`, `panel`, `workerSeed`, and `model`. Supply the enrolled P2 panel ID and the real HEX64 TIR artifact path. For a continuous worker, substitute `workerActor` for `panel` using the public `workerActor` reported by P2 enrollment inspection. This selects the same enrolled signing identity across new registration IDs. Supply exactly one selector. The identities use the standard full-width hexadecimal encoding. The worker seed is the enrolled ML-DSA-87 signing seed in an owner-only regular file (raw 32 bytes or 64 hex digits). Relative paths resolve from the worker directory. Keep the seed and its sibling `gc2-positive-*.intent` and `.vote` files together on durable storage across restart and branch changes. Moving or cloning a seed into a different independent journal breaks the operator's non-equivocation guarantee.

For a dedicated worker also supply `gc2-panel-gateway.json` with `version` (2), the same `genesis` and `profile`, and `collectors`, an array of one to four distinct loopback socket addresses of configured common workers. A common holder can use `gc2-panel-worker.json` alongside its ordinary peer configuration and forward its own verified vote. The independent gateway requires neither a TB1 share nor a stage fee key. Both modes consult the native selected paid CERT, original registered model/class and actual O2 input. They run complete HEX64 decoding, compare all four commitments, counts and the ticket, then reopen the current assignment before signing. An ordinary head extension can preserve that assignment. An expired or changed assignment cannot authorize a new vote. The signer persists its intent before signature creation and its verified packet before export. A collector rechecks the complete inner signature against its current native assignment.

### GC2の容量分離に関する4ノード合格条件

対象commit・digest・profileを固定し、4台の同一選択点で、正規の実SmolLM2登録からG14、独立Gate C、受賞・決済まで追跡する。通常Nodeの検証量、証明書単体と取引全体のMass、選出席の再実行量、Court局所反証、保持ピークとTB1の各窓を個別に実測する。Nodeが全TRACEを通常保持しなくても第三者が元commitmentを検査して直接反証できること、取得不能・並行申立・期限後の保全、restart・reorg・pruned/archival IBDでの予約とGCの一致を確認する。6時間後の予約解放を実測し、1時間は取得・反証に必要な余裕を独立に検証するまで比較値として扱う。容量削減量は実測と前提を添えて記録する。

### 条件付きGC2の隔離4台照合

検証担当は、署名済み第4世代の既存履歴、次の未署名世代で認証したTB1KEY05、旧固定位置契約を区別して試験する。`scripts/drills/gc2_conditional_four.py` は4つの異なるノードIDについて、同じ選択先端と安定したインポート世代で通常の予約照会を行う。新契約では署名対象をBorshの並びから独立に再計算し、quota、元親、profile、PALWとUTXOのcommitment、4台の受付可否と拒否理由を照合する。採択済みでも元親または実候補のclockが違う見積りは `reviewOnly`、署名可能な候補は `conditionalOffer` として区別する。未採択の応答も記録する。同じドリルに `--reservation`、`--candidate-blue`、`--candidate-daa` を渡すと受理後の4台を照合し、消費数・上限・OriginalとG14の異なる受理ブロックを検査する。

本番の実証では同じslot・Claimが競合時に待機すること、適格な後続候補での再試行、元期限での未成功終端、元の手数料・担保・未決Courtの精算を観測する。実受理前の予定位置を成功証跡に使わない。Original、G14、七段階の搬送元・支払い、Final、元Ticket、認証、成熟、受賞原資、MOE3とPOSITIONの枝別履歴を記録し、restart、reorg、pruned/archival IBD後に同じ採用枝で照合する。

<a id="isolated-p2-prospective-capacity-v1"></a>

### T12隔離P2の将来容量契約（実装候補・未発効、2026-12-09）

本節は、既存の隔離P2で初回受賞から後続確認Work、成熟、MOE3決済、POSITION配分まで成立させる容量拡張の**実装候補**を定める。具体的な容量値・親checkpoint・発効DAAの採択、型検査・回帰・ビルドの合格、実運転、公開T12への配備を示さない。最小検証GC2、連続するJobの実推論開始、6時間Court、7日無人運転の採否・実証とは別の変更である。

base P2のraw manifest、profile ID、dealer profile ID、既存Originalの契約IDと署名を維持し、`IsolatedCapacityV1`を独立した任意descriptorとして追加する。全presetでcapacity設定は既定`None`とし、既存定数を増やしただけでは有効にしない。版1の外部magicは`MSKGC2Q1`、上限は2,048 bytes、IDは`MISAKA/isolated/GC2/prospective-capacity/v1`とcanonical BorshへのSHA3-512である。descriptorにはnetwork、genesis、base profile ID、activation DAA、採用親のblock/DAA/blue/inner PALW state root、変更直前のparams/schedule ID、最初の後継assignment、前任assignment/世代、新規Court・共有容量の全規則、period/width、独立funding policy IDを固定する。

CLIの`--gc2-capacity FILE SHA256`はpinned descriptorを読み、明示的な`palw_gc2_capacity` overrideも同じchecked installerを通す。隔離nodeは元Paramsの四DB/bootstrap監査、元P2の導入、capacityの導入の順とし、descriptor導入後も元bootstrapの監査を現在のparams hashへ読み替えない。baseのconsensus identityを保持し、新descriptor IDと発効境界を完全なparams/schedule fingerprintへ追加する。`None`の場合は従来のfingerprint bytesを追加・変更しない。公開T12の`PublicActivationV1`への重ね掛けと、通常presetからの黙示導入を拒否する。

| 項目 | 新規容量契約の制約 |
|---|---|
| 対象 | 明示導入した既存隔離P2。同じbase profileと元のtarget・確認Work 6／depth 2を保持する。 |
| periodと時計 | 旧period 4を厳密に細分する8・12・16だけを許し、widthは元の10を保持する。新規`daa_per_service_unit = period × width + 1`、新規inclusionは元値以上かつ`period × width`以上とする。period 4を新規版の別名として受け入れない。 |
| 保護する上限 | raw service総量、ordinary枠、Mass、fee、共有IO・transport、notice、証拠量・source body量・最大position tilesを元値に保持する。 |
| 新規期間と予約 | data・filing・adjudicationの保証service単位と完全reexecutionの総量を減らさない。新規hard/material/liabilityを明示し、Originalの元64 DAA機会と終端の余裕を確保する。拡張したstockは旧義務を含む合計予約に対して検査する。 |
| 旧契約 | 元period・phase、replay rate、元期限、保持、Court、Bond、未決責任、資産・署名を固定する。G14や確認が済んだという理由で残存予約を解放しない。 |
| 新規署名 | capacityに結び付く新規KEY06/default scheduleは規則版2を使う。旧署名済みKEY06/PLANは元の規則と期限で読み、現在のdescriptorで再解釈しない。 |

最初の発効blockはdescriptorが固定したselected parentを直接継承する。DAAだけの通過を採用証拠とせず、親block、DAA、blue、`PalwChainStateV2::state_root`の実値を全て照合する。このinner state rootを、headerのcommitted leafを包んだcommitmentと混同しない。元のROLE freeze・選出・前任世代を照合し、最初の後継assignmentにKEY、consent、schedule proposal、authority又は予約が既に成立していれば拒否する。署名済み世代をこのdescriptorへ付け替えず、新たな未署名後継を選び直す。

native full foldは、新規登録・enrollmentを受け入れる前に`gc2/isolated-capacity/v1`の専用行を一度書く。元protocol-profile行を上書きしない。境界前はcapacity行がなく、境界後は設定と完全一致する行があることを要求する。snapshot/import、historical reader、成熟復元、restartで同じ検査を使い、未知版、切断・余分なbytes、base行なし、公開activationとの混在、設定差替えを拒否する。行は既存のnative codec、資源計上、delta、undo/redoへ含める。境界を戻すと旧行なしの状態へ戻り、再適用は同じrootと予約を復元する。

受入条件は、旧予約を残した通常の見積りと、同一候補の通常経路で確認する。対象Originalと確認Workの全poolについて、stock、連続service、旧4と新periodの競合、Court phaseとdealerの必要枠を同時に計数する。後続候補を一件ずつ見積もれたことだけで全体成立としない。容量値を設定できること、論理上の予算検算、物理性能の実測を別に記録する。

実証では同一Claimの新規登録、Original、G14、独立GC2、Final、受賞、一回消費、後続Work、成熟、MOE3の実支払い、POSITION配分までを結び、旧契約の保全と4台のroot・予約・残高を比較する。境界前後、異なる親/root、先行KEY、capacityなし/異なる設定、restart、reorg、両IBDの拒否と復元を含める。具体descriptorの採用・配備・発効はこの実装候補とは別に明示する。

実装境界は[capacity descriptor](../../consensus/core/src/palw_gc2/capacity_v1.rs)、[Params導入・検証](../../consensus/core/src/config/params.rs)、[native profile/capacity行](../../consensus/core/src/palw_state_v2/gc2_protocol_profile.rs)とする。予約・期間の新旧共存は[RFC-0011](0011-gate-c-and-consensus-credit.md)・[RFC-0014](0014-exec-schedule-and-capacity.md)の該当契約と照合する。

## 12. testnet12の安定確認とtestnet13への移行

T12の[限定復旧手数料V1](proposals/RFC-Isolated-T12-PQ-Recovery-Fee-V1.ja.md)は隔離用の受付まで採択した。通常網での同形式の拒否、異なる選択親・期限外・重複時の無変更、取消しと再適用を検査する。隔離差分だけではPQ-07の実動合格としない。定足数の搬送と共有予約、再起動、IBD、復旧後の支出まで確認する。

[分割搬送V1](proposals/RFC-Isolated-T12-PQ-Recovery-Transport-V1.ja.md)の隔離試験は、4席中3席・7席中5席の署名検査、全票と費用の同一ブロック収録、共有予約保護、再編時の一括取消しを分けて記録する。署名だけで収録上限を超える構成は発効保留。

本節はtestnet12更新後に安定を確認し、続いてtestnet13へ移行するための条件を定める。
本草稿の作成だけで配備、chain reset、資産移転、発効DAA、安定期間の数値を採択しない。
順序はT12事前移行・PQ実装→隔離実証・監査→T12 PQ候補固定→個別承認と公開発効→安定観測→T13固有の改善と移行判定。
T13用設計・実装・静的監査はT12観測と並行できるが、T12実運転の所有者・署名者・DB writerを重複させない。

### 12.1 二つのリリースmanifest

T12安定判定とT13移行判定は別manifestを持つ。T13の成功をT12の未確認項目の代替にしない。
同じソース候補を変更した場合、変更の影響範囲を記録し、再利用可能な証跡と取り直す証跡を明示する。

| manifest | 必須項目 |
|---|---|
| T12安定 | network/genesis、source commit、Cargo.lock、toolchain、target/features、各実行binary digest、設定digest、DB schema、profile、発効境界、観測開始/終了checkpoint |
| T12観測条件 | 最低実時間、最低DAA/blue進行、最大対象責任horizon、必要ROLE世代更新回数、同時・連続Claim件数、負荷条件、許容遅延・資源上限、障害・復旧条件 |
| T13移行 | 履歴継続/新genesisの選択、chain identity、移行元checkpoint、PQ/GC2/削除profile、旧新混在規則、発効条件、残債・資産inventory roots |
| T13配布・復旧 | OS/CPU別成果物digest、最低対応client、snapshot/IBD条件、旧版復元可能範囲、発効後の復旧手順、停止条件 |
| 共通証跡 | 同一Claimの受付から終端までのID、状態root、会計、署名・元契約、テスト結果、未達事項、監査参照 |

数値未指定、未採択、欠落、単位不明の欄は公開判定を通さない。ゼロを「制限なし」「試験不要」に読み替えない。
本RFCでは安定期間を24時間、72時間等の任意値に固定しない。採択する数値は実際の契約horizon、ROLE日程、負荷、観測結果に基づく。
DAA、blue、選択親辺数、壁時計を相互代用しない。採択済みprofileの同じ単位で期限と予約を照合する。

### 12.2 T12安定判定の範囲

安定とはプロセスが稼働し続けることだけではなく、通常の依頼が資産・責任を保全して繰り返し終端し、障害から復元できることである。
各観測区間は実行中digest・設定・選択sinkと結合し、古いbinaryの成功を新候補へ無条件に流用しない。

| 項目 | 必須観測 |
|---|---|
| 基本合意 | 同じ選択親・入力・処理順で4ノードのPALW/UTXO/EVM/state rootが一致し、不明な分岐・停止・同期脱落がない |
| 複数の仕事 | 複数利用者の連続Claimと、先行責任が残る状態での同時受付を通常CLI/Studio/daemonから通す |
| 元仕事の一回性 | EXEC、Original、G14、Final、元Ticket消費、受賞、MOE3会計、成熟を同じClaimで照合する |
| GC2 | 共通Panelの両役務、同一ClaimのG14除外、定足数、資料、Bond、証明書、creditとfrontierの接続を確認する |
| ROLE/TB1 | 既存Court予約を保ったまま、通常の後継ROLE計画・署名・release・certificate・発効が完結する |
| 待機・期限 | 人数・資金・容量不足、資料欠落、期限不足で新規受付を保留し、既存義務を壊さず再開又は正規終端する |
| 反証・回収 | G12の同一共謀Claimで第三者再実行、直接/分割証拠、両責任への実回収、40/60配分、二重回収拒否を確認する |
| 原資と返金 | 受賞原資、reservations、返金、未払い報酬、未消費権利が増殖・消失せず元契約どおり完結する |
| 資料 | 共有資材、Claim別TRACE、公開要求、Court資料、保持・解放の上限と参照を確認する |
| 障害と復旧 | 再起動、異常終了、遅延、分断・再合流、reorg、pruned/archival IBDから同じ状態を再現する |

最低観測区間は、対象profileの最大責任horizonを扱える幅と、採択した複数ROLE更新・複数Claimを完了できる条件を満たす。
最長契約をfixtureで短縮した結果だけでは実日程の安定確認に代えない。長期未決がある場合はdrain状態と公開可否を個別に記録する。
全検証席を同一運営者が持つ隔離4台の一致から、公開網の独立性・正直者割合を推定しない。Node数と役務席数を別に記録する。
負荷試験では同じ原因の無益な反復を避け、最大許可job、競合する予約、連続受付で残るリスクを検査する。

### 12.3 T13候補の実装・監査ゲート

T12 PQ候補はRFC-0001の認可・暗号更新と§11の旧暗号認可の撤去を同一commitで検証する。T13では他の削除項目を含めて再確認する。
旧EC入口を閉じる操作、PQ鍵登録、BFT承認、state保存だけが個別に成功しても、通常の資産操作が接続されるまでは完成としない。

| ゲート | 合格条件 |
|---|---|
| PQ認可 | EOA/session/permit/bridge/委任/管理者/復旧を含む全EVM資産・口座・管理権限が採択済みPQ policyに従う。未審査コードの永続実行は拒否 |
| 暗号更新 | 凍結rosterの正規定足数、専用domain、元policy、告知・発効・廃止境界、未知suite拒否を全Nodeが検証する |
| 復旧 | 事前登録した独立復旧資格、nonce/世代、停止・再開、署名journalを維持し、侵害方式だけで復旧権を奪えない |
| 資源 | 新署名・公開鍵・証明書の実サイズでMass、検証量、通信、保存、最大取引を採択・測定する |
| 削除 | §11の全entryに処分・根拠・試験があり、不要な旧実行系・生成器・専用依存が配布物から除かれている |
| 歴史 | 必要最小の旧reader、元署名、未決債務、移行権利が移行方式に従って検証できる |
| 可視性 | RPC/CLI/Studioがpolicy世代、拒否理由、発効境界、未成熟/凍結/残債を正しく表示する |

BFTは既知で実装済みのsuite・policyの切替を認可する。未実装暗号や未定義wireを票だけで実行可能にしない。
BFTへ台帳finality、DAG選択、reorg veto、利用者資産の再割当権限を付与しない。

### 12.4 履歴継続と新genesis

移行方式は本草稿では未選定である。選定はmanifestの必須項目とし、いずれの方式でも所有権・供給量・未決責任を保全する。

| 方式 | 必須条件 |
|---|---|
| 同一履歴の継続 | 既存genesisと履歴を保ち、network別の明示境界で新規契約を切替。境界前の署名・DB・当時規則を再生し、境界前後のreorg・IBDを検証する |
| 新genesisへの移行 | 新chain identityを確定し、T12の監査済みcheckpointから移行対象・所有者・供給・未決義務を結ぶmanifestを作る。旧新の二重請求・リプレイ・二重発行を防ぐ |

履歴継続では、T13新規受理から旧生成・受付を外しても、旧履歴を評価する最小readerは必要に応じて残る。
新genesisではT12の既存DB・鍵・署名journal・原本・再生binaryを保全する。新DBの作成を旧データの削除理由にしない。
旧網に未決義務を残す場合はT12側の履行主体・資金・期限・検証環境を固定し、T13で同じ権利を再発行しない。
義務をT13へ持ち込む場合は、元契約との結合、担当・資料・Bond・返金・期限の引継ぎを明示し、権利者の同意が必要な変更を勝手に行わない。
旧EOAのPQ結合を立証できない資産は凍結・保全し、chain resetで消失させたり別所有者へ割り当てたりしない。

### 12.5 native Linux・Mac・4ノード検証

最終候補は固定source commit、Cargo.lock、features、profileから対象OS/CPU別にビルドする。
native Linux x86_64とMacの対象architectureを明示し、エミュレーション結果をnative Linuxの合格に代えない。
埋込みfull commitと実行binaryのSHA256を照合する。同一OS/CPU配布内の一致と、異なるOS/CPU間の成果物の違いを区別する。
4ノードでは異なるP2P ID・endpoint、同一profile・合意設定を確認し、同じ選択位置のroot・会計・責任を比較する。
MacとLinuxでbinary hashが異なることは当然にあり得る。比較対象はそれぞれの配布digestと、同じ規範入力に対する合意結果である。
検証controllerは初期設定、障害注入、時計、観測に限定し、手動certificate作成・状態注入・署名skipを成功条件にしない。

### 12.6 最終合格表と停止条件

| ID | 判定項目 | 必須証跡 |
|---|---|---|
| T13-01 | T12更新候補の正規履歴・復旧が合格 | 配布digest、実DB、履歴checkpoint、restart/reorg/IBD結果 |
| T13-02 | 採択済み安定条件をT12が充足 | 観測manifest、全期間の選択位置・資源・義務・障害記録 |
| T13-03 | PQ-onlyと暗号更新が通常経路で成立 | 正常/異常取引、凍結roster証明、policy世代、発効前後の4台一致 |
| T13-04 | 旧経路削除・現行機能維持が合格 | 削除manifest、依存/設定検査、DEL-01〜11、共用部品の照合 |
| T13-05 | 移行方式と残債・資産が確定 | 新旧identity、所有者・供給・reserve・責任roots、二重請求拒否 |
| T13-06 | native Linux/Mac候補と4台が一致 | full commit、対象別digest、実行中検査、同親root・会計比較 |
| T13-07 | 監査用資料と重要指摘の処理が完了 | 監査版digest、再現手順、内部レビュー、指摘と修正、未解決事項の明示 |
| T13-08 | 公開・復旧の条件が確定 | 発効manifest、旧新混在可否、rollback可能範囲、配備判定記録 |

既知のroot不一致、二重消費、無認可支出、未知suite受理、必要責任の消失、反証不能な新成功経路があれば公開を進めない。
観測不足、参加者不足、未採択の数値、未実行の復旧は未達として記録し、成功済みの別profileや小fixtureで補わない。
発効後の新履歴を旧binaryが理解できない場合、単なるbinary差戻しを復旧手段にしない。整合したDB・境界・前進修正を明示する。
公開配備はT13-01〜08の証跡が揃った具体候補を対象に判定する。RFCの完成、実装の完成、公開網の更新を別の状態で報告する。

外部監査を実施した場合、その対象版・範囲・結果を内部レビューと別欄で記録する。本改訂は外部監査の実施済み宣言や依頼を行わない。

### 12.7 Testnet12 専用 PQ Activation Fence（2026-12-14、未発効）

**2026-12-15 改訂**　独立復旧名簿、緊急復旧計画、旧所有者の移行記録の手動提出を廃止する。選択親に結び付く登録済み資格、事前確定した計画、受理済み同意と原資をノード側で照合する。旧権利が確認でき、移行同意がない場合は凍結保全する。原資料不足、復旧資格や計画の未確立、未精算は引き続き保留する。入力票や外部申告には発効権限がない。[移行V1](proposals/RFC-T12-PQ-Precut-Inventory-V1.ja.md)と[復旧搬送V2](proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)の採択範囲は隔離での実装・検証までとする。

T12のPQ化には§12.4の同一履歴継続を採用する。T13自体の移行方式は決めない。T12の現用Genesis・資産を保持し、既存の段階的発効で用いる選択親照合とParams識別を再利用する。既存のGC2、Minimal、Court、MAD2、ROLE、native初期署名の発効値や過去候補を代用しない。T13-03を待たず、以下をT12で満たす。

1. **移行前**　旧規則で認証した基準点を独立に確認する。正規の旧所有認可と新PQ所持を同一の移行本文に拘束し、締切前に確認した対応だけを使う。旧EOA、Native UTXO、POSITION、注文、未決出金、allowance、Bond、報酬、管理権限等を権利単位で照合する。凍結を含む全残高・供給・責任・旧契約の原期限と反証可能性を維持する。移行漏れを再割当や焼却で補わない。旧注文の精算は境界前に完了させる。選択親までの受理履歴と精算履歴を照合し、未処理注文、次の子が担うMarketSettle、繰延返金、支払待ちの返金・売却代金・手数料を確認する。残件、履歴欠落、照合不能のいずれかで発効を保留する。未移行資産の凍結は旧注文の精算に算入しない。
2. **判定入力**　専用版、network、Genesis、発効DAA、選択親のblock・DAA・Blue・状態、旧新Params ID・schedule、暗号policyと有効suite、鍵・roster世代、所有者台帳、移行・凍結・残債・許可code・独立復旧planのcommitmentを固定する。新Params IDは記述子を含む規則から算出した値を別途照合し、自己参照しない。OS/CPU別バイナリSHA-256、source、lock、feature、起動設定を同じ記述子に結合した配布記録で照合する。機種別ハッシュを台帳規則の入力にしない。
3. **境界**　選択親が境界前で受理ヘッダーDAAが境界以上となる最初の遷移で、監査した正規親と各rootを確認する。高さの飛び越しでも検査する。以後は選択親に継承された当該発効記録を確認し、別枝のcacheや壁時計を使わない。境界を跨ぐdetach・再適用では親から再判定する。元の署名履歴を消去しない。不一致や未定義を自動的に旧方式で受け付けない。候補親が確定できない限り公開を保留し、成り行きで別親・別高さを選ばない。
4. **新規認可**　RFC-0001 §10・§11を全消費先に適用し、旧暗号による新規認可・移行・権限取得を禁止する。履歴再生と旧債務の履行は元規則に限定する。統一BFTによる方式更新に台帳finalityやDAG選択の権限を与えない。ML停止後は独立資格のみで通信、費用、TB1、採掘、検証、包含から通常支出再開まで実証する。
5. **公開の判定**　PQ-I01〜07、PQ-01〜17、Studioでの鍵登録・送金・EVM・採掘、通常Miner・Panel・Nodeによる同一会期の無人運転で、新規Claimを連続2件以上確認することを必須とする。各件の選出席による完全再実行、4台G14 Final、自然受賞と報酬拘束、次Jobへの自動移行を照合する。同一Minerの実推論開始時刻と間隔を実測し、開始間隔の長短は合否に使わない。Court・GC2・TB1の共有予約、最大署名と資料のMass、gas、帯域、CPU、RAM、保持容量を実測する。両OSの固定版・全対象回帰、既存DB、境界前後・reorg・restart・両IBDで4台のUTXO・EVM・state root・会計を照合する。暗号台帳、脅威モデル、監査結果と残存リスク、更新・停止・復旧手順を公開する。未実証、旧認可への到達、復旧不能、既存義務の毀損、資源不足のいずれでも発効しない。

実装・監査・隔離実測後に承認された公開値を固定する。現時点で公開DAA・新Params ID・署名・配備は未確定。24時間・7日間と独立operatorの継続検証は公開後に行う。

## 参考資料

### ローカル根拠

以下は添付版の根拠であり、実動合格の証明ではない。

-  [RFC-0011](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0011-gate-c-and-consensus-credit.md)、[ADR-0011](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/adr/0011-independent-gate-c-certification.md)。現行Gate C撤去と条件付き公開Court、旧新契約の扱い。
-  [RFC-0015](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0015-dag-blocks-and-settlement.md) §11、[qf1_terminal_court.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、[moe3_award.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/moe3_award.rs)。即時受賞、拘束出力、後続認証・成熟。
-  [palw_security_certification_v1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_security_certification_v1.rs)、[palw_security_certification_fold_v1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_security_certification_fold_v1.rs)。旧Gate Cの抽選・承認・責任・公開待ち・取消し。
-  [palw_fork_choice.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_fork_choice.rs)。frontier、safe weight、live total、hashの現行比較。
-  [split_cases.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs)、[split_filing.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_tb1/split_filing.rs)。累積used、active、断片費、完成時裁定。
-  [bmr1/qf1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/bmr1/qf1.rs)。責任予約、回収、元契約の累積配分、解除索引。
-  [RFC-0004](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0004-fow1-execution-and-ticket.md)、[RFC-0013](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0013-model-work-accounting.md)、[PRINCIPLES.md](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/PRINCIPLES.md)。仕事・費用の区別、MWA1のPROPOSED状態、共通runtime方針。
-  [common_role.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_tb1/common_role.rs)、[tb1_exposure.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/misaka/palw/remote/src/tb1_exposure.rs)。候補・曝露journal。
-  [eth_rpc.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/kaspad/src/eth_rpc.rs)、[PLANS.md](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/PLANS.md)。確定表示と既存作業記録。PLANS記載を本RFCでの再実行結果とは扱わない。

### 外部の一次資料

-  [参考資料](https://www.avivz.net/pubs/2021/phantom_ghostdag.pdf) Sompolinsky, Wyborski, Zohar, “PHANTOM GHOSTDAG: A Scalable Generalization of Nakamoto Consensus.” https://www.avivz.net/pubs/2021/phantom_ghostdag.pdf — 仕事生成・ネットワーク遅延を含む安全性モデルの参照。GC2の安全性証明として流用しない。
-  [参考資料](https://www.usenix.org/legacy/publications/library/proceedings/osdi99/full_papers/castro/castro_html/castro.html) Castro, Liskov, “Practical Byzantine Fault Tolerance,” OSDI 1999. https://www.usenix.org/legacy/publications/library/proceedings/osdi99/full_papers/castro/castro_html/castro.html — 閾値による状態機械複製の一次資料。Gate CをPBFTそのものとは扱わない。
-  [参考資料](https://arxiv.org/abs/1809.09044) Al-Bassam, Sonnino, Buterin, “Fraud and Data Availability Proofs,” arXiv:1809.09044. https://arxiv.org/abs/1809.09044 — 反証と資料可用性を区別する背景。
-  [参考資料](https://ethereum.org/developers/docs/consensus-mechanisms/pos/weak-subjectivity/) Ethereum公式 “Weak subjectivity.” https://ethereum.org/developers/docs/consensus-mechanisms/pos/weak-subjectivity/ — 古い署名履歴と最近の信頼起点の問題。Ethereumの仕様をLLMarketの採択済み規則とは扱わない。
-  [参考資料](https://docs.pytorch.org/docs/stable/notes/randomness.html) PyTorch公式 “Reproducibility.” https://docs.pytorch.org/docs/stable/notes/randomness.html — seed固定と版/platformをまたぐ決定性の区別。

外部資料は一般的な安全性論点の根拠であり、LLMarketの攻撃成立・本案の実装完了・公開安全性を証明するものではない。

## 最小検証GC2の実装・公開判定

対象は[RFC-0011の新規契約](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)。旧P2回帰は元契約の履歴互換の証跡として保持する。新旧の契約を同じ台帳で照合し、署名・期限・資産・未決責任を移行で変更しない。発効前に時計と境界、役務交代上限、資料供給と保護枠、証拠と帰責、後続Work・creditの扱いを版付きprofileに確定する。

1. 通常Node／CLIで、実推論・元targetで自然当選したTicket、独立した2席の各1 replay、暫定承認、暫定受賞・一回消費を同一Claimで4台照合する。不一致、離脱・自動交代、候補枯渇、異なる役務の署名流用も検証する。
2. 6時間窓の開始・期限前・期限境界での受付、時計停止・reorg、第三者の資料取得と直接反証、適時申立ての窓外裁定、帰責できる実回収、未決Bond・報酬・資料の保全を確認する。
3. 公開窓と成熟条件をそれぞれ満たす前の支払いを拒否し、後続Work、MOE3の実支払い、POSITION配分、手数料・原資・残高を照合する。restart・reorg・両IBDでも同じ結果を再現する。
4. 常駐workerがROLE交代・確認Work・Court・決済と並行して後続仕事を開始することを確認する。隔離Devnetでは[同一会期の12時間判定](#devnet-12h)を使う。公開後の各網では同一候補の無人運転を24時間・7日間の各時点で検証する。実際の開始件数と間隔を集計し、経過時間から換算した件数を合格条件にしない。手動投入・署名・補充の有無、実支出可能資金の再投入、資料・未決責任の上限を記録する。資源不足・障害時の安全停止と正常復旧も測る。未実行の機会や失敗を母数から除外しない。

5. [RFC-0014の難易度調整](0014-exec-schedule-and-capacity.md#最小検証gc2の自然当選と難易度調整)について、target未満と一致の境界、当選0件・1件・複数件の周期、供給の増減、観測窓の境界、reorgを検証する。同じ選択親で4台のtarget snapshotと当選判定が一致し、既登録試行のtargetが変わらないことを確認する。平均当選間隔を600秒目標と照合する。空振り・停止・搬送遅延を含む実測から、当選と正規Finalそれぞれの件数、平均、分位点、最長間隔を記録する。

今回の設計採択はコードの検証合格、公開profileの具体値、Fence、配備を確定しない。


<a id="capacity-optimization-acceptance"></a>

<a id="trace-replay"></a>

## 全TRACEを常時保存しない契約の受入条件（2027-01-01 正式採択・未発効）

[再生成契約](0010-materials-and-funded-delivery.md#trace-replay)を同一固定候補・通常時計の全46項目とTB1追加6群に組み込む。既存の[一時spool](../../misaka/palw/tir/exec/src/node/qf1/trace/spool.rs)と[全量保存時の開示処理](../../misaka/palw/tir/exec/src/node/qf1/trace/archive.rs)を比較の出発点とする。QF1固有の実装を他モデルの適合根拠にせず、REVIEW_HOLDを維持する。

| 試験 | 合格条件 |
|---|---|
| 同一入力の比較 | 全量保存と再生成で全位置の規範葉、四Root、出力、実長、Stop、ReadoutEnd、Ticketが一致する。小さな既知例は全座標を列挙し、実モデルは全葉の逐次照合と先頭・末尾・区間外の兄弟・複数同時要求のopening照合を行う。 |
| 完全再実行と単独反証 | 全量archiveを持たない状態で本人の全工程を追う。途中交代、誤った境界、MoE同点・経路違い、誤った元Rootを含める。第三者が空のキャッシュから元資料を取得し、局所不一致を裁定できる。元開示が得られない場合は正しい実行値を代入せず、供給問題として保留・再取得・原期限終端を確認する。 |
| Finalと精算 | 最小検証GC2の二承認と一回消費、通常Final、実供給開始、受理版の公開窓境界、適時未決、合意weight、経済成熟を別々に記録する。供給未成立時や未決中の早期確定、再編後の二重計上を拒否する。 |
| 供給と復元 | 配布元停止・同名別版・担当喪失・最遅並行要求を含め、代替経路で認証済みの元版を期限内に供給する。上界超過時の新規引受け拒否、未決資料のGC防止、再起動・再編・両IBD後の復元、旧全量契約の保全を確認する。 |
| 大規模モデル | 対象revisionごとに共有重み、Claim増分の常時保持量、一時I/Oとピーク、未決時の追加量、局所反証の最大bytes、全再実行・再生成・配送・裁定の各時間を分けて記録する。未測定のモデルを他モデルの比例換算で適合扱いにしない。 |

モデル単体の適合、契約の実装、無人実証、公開発効を別々に判定する。

## 搬送・共有容量・保持の最適化を判定する条件

本節は2026-12-10の利用者指示による、既存機能を維持した実装最適化の規範とする。対象は[RFC-0009のCourt搬送](0009-court-and-claim-final.md#court-transport-optimization)、[RFC-0010の資料配送](0010-materials-and-funded-delivery.md#material-delivery-optimization)、[RFC-0014の共有資源処理](0014-exec-schedule-and-capacity.md#shared-capacity-optimization)、[RFC-0018の保存会計](0018-storage-pruning-and-ibd.md#storage-capacity-optimization)である。以下の表・試験IDは追跡用であり、新しいwire tag、署名domain、RPC又は合意authorityではない。

### 機能同値と適用境界

モデル・入力・seed・数値規則・四Root・実CCU、Miner/G14/Gate Cの担当と完全再実行、独立性、自然当選、元の公開反証機会、Bond、Slash・報酬・手数料・確認Work・MOE3・POSITION・I17の条件を維持する。推論開始間隔の比較参考値と難易度調整の平均当選目標は区別する。いずれも600秒以内のFinal・Court完了を保証しない。モジュール分離は専任役務、別市場、追加BFT、別台帳、追加の中央schedulerを作らない。

| 差分の種類 | 今回の扱い | 適用条件 |
| --- | --- | --- |
| 既存の正規bytesを保持するCAS、可逆圧縮、stream、取得再開、内部キュー・worker分離 | 意味を保存する最適化 | 同じ入力・契約に対する受理結果、状態root、責任、期限、会計が一致すること。cache・並列完了順・ローカル時刻で合意を変えない |
| 署名対象、wire、予約の計数対象、受付集合、解放述語を変える差分 | 既存契約へ遡及しない | 対応する新規契約版と互換reader、計数規則、必要なprofile/発効境界を確定してから適用。版を付けるだけでは意味変更を認可しない。受理・責任・期限・会計の意味を変える差分は別途採択を要し、本最適化の認可へ含めない |
| 上限増加、反証件数・期間の削減、担当再実行の省略、担保・料金の変更 | 本最適化の対象外 | 現行上限で成立しない場合は不足軸と量を報告し、別の判断を経ずに採用しない |

先に全入口の計数と実データ経路を追う。実装上の部品を分離する際も、通常Node/CLIのquote、実受付、template、block fold、復元が同じ契約版の計数・判定を呼ぶことを確認する。旧P2の全pool予約を新Minimalへ復活させず、旧P2側の成立済み予約は元のまま保持する。

### 通常経路と実装責務の対応

| 対象 | 再利用・照合する入口 | 最適化の完成条件 |
| --- | --- | --- |
| 期限・marker・役務上界 | `consensus/core/src/palw_tb1/winner_capacity/fast_court.rs` | 元の最大事件数・最大断片・全段階の需要と期限を共通計数へ渡す。test用値を公開値へ流用しない |
| Job受付・Court予約のClaimへの移管 | `consensus/core/src/palw_state_v2/court6h_job_capacity.rs` | 既存負荷、旧義務、未消費stockを同じ選択親で照合し、元offerから一度だけ移管する |
| 共通carrierの資源判定 | `consensus/core/src/palw_state_v2/gc2_shared_calendar.rs`、`consensus/core/src/palw_gc2/shared_court_schedule.rs` | 保護予約と条件付き役務を区別し、実候補の全資源を共通native判定で照合する |
| 資料の合意受付・供給開始 | `consensus/core/src/palw_state_v2/court6h_material.rs`、`consensus/core/src/palw_state_v2/minimal_review/supply.rs` | bulk取得は合意処理の外で実行する。供給開始は両承認、元Manifest/四Root/固定座標、認証opening、実支払receipt、元供給義務、実受理clockの現行照合で決定し、ローカル取得完了やcache命中を起点にしない |
| fault/failureの保存枠 | `consensus/core/src/palw_state_v2/fast_cycle/protected.rs` | 通常行が終端・反証の保護metadataを消費せず、元の解放と復元を維持する |
| blob・キャッシュ・GC・同期 | RFC-0010/0018に従う既存の資料reader・保存・pruning経路 | 実装時に通常の呼出し元まで対応表へ特定する。新しい外部サービスがあるという仮定で完成扱いにしない |

上記は今回照合した接続対象であり、モジュール分離や性能改善が実装済みであるという記録ではない。数値を埋めたprivate fixtureの成功と、対象公開profileの資格を分ける。

<a id="low-participation"></a>

### 少数参加での自律運転・復旧と継続費の受入条件（2027-01-01 正式採択・未発効）

T13系新規GenesisのTestnet12.1候補と初回Mainnetに適用する。新規参加者、外部からの補充、自然当選による追加収入を必要条件にしない。実在する役務、独立性、署名、予約と正規の選択進行を前提とし、いずれかが欠ける場合の停止範囲と再開を別に判定する。既存の全46項目・TB1追加6群の同一候補・同一会期に次の条件を重ねる。初回Finalは成立時点で記録する。

| 既存試験 | 入力と合格条件 |
|---|---|
| A06・A09〜A12・B06〜B07 | 新規参加なしで正席と予備を準備し、BFT全席停止、登録前の離脱、確定後の離脱、候補枯渇を区別する。[正規の引継ぎ](0006-tb1-randomness-and-release.md#low-participation)が可能なら復旧から後続Job・Finalまで進む。4席未成立・独立根拠喪失時の安全停止を復旧成功に数えない。 |
| A08・B04〜B05・B14・D04 | 同じ拠点の複数役務と共有回線を同時に制限する。[受付制限](0014-exec-schedule-and-capacity.md#low-participation)が不足する経路だけに働き、未決義務、第三者要求と保護枠を維持する。回復後は次の適格機会に無人で再開する。 |
| B09〜B11・B13・C07 | 旧二段階契約のみ。[完全複製3拠点と予備1拠点](0018-storage-pruning-and-ibd.md#low-participation)から1拠点を復帰させず、Minerの配信停止後も[第三者取得](0010-materials-and-funded-delivery.md#low-participation)、予備への自動移管、再読・再供給を確認する。予備も失った場合は不足を報告し、既存資料を守る。元の適格拠点の復帰時に重複なく再予約する。同一運営者・共通障害下の複数プロセスで独立拠点の実証を代用しない。 |
| B15・C03〜C05 | 新規収入ゼロで[7日分の費目別所要額](0012-bonds-budgets-and-slashing.md#low-participation)を見積もり、全額・最小単位だけ不足・枯渇を検査する。採掘停止時も元の復旧時計と既存役務を維持し、架空の成熟・発行を生まない。許可済みの運転時間内で実測し、12時間の隔離合格と公開後の7日間実績を分ける。 |
| A13・B08・C04・C06・D11 | [補填額](0016-position-market-and-rewards.md#low-participation)をCが0・19・20・49・50・99・100・最大値の場合と§4.5の例で照合する。期間上限、複数payer・source競合、既補填、旧版、設定なし、履歴欠落を区別する。確保・支払前後の停止、再編、両IBDで原本、実UTXO、残枠、未配分額と再開結果が一致し、二重支払・追加発行はゼロ。 |

既存Holder、供給予約、pin・journal、条件付きUTXO、[MOE3の成熟時精算](../../consensus/core/src/palw_state_v2/moe3_award/maturity_candidate.rs)と通常の支払経路を優先する。BFT planの有無だけで全額支払か全額留保かを表す旧記録から、補填額を推測しない。必要な内訳は既存の版付き精算記録に結ぶ。新しい市場、独自の発行処理、常設の中央管理者を初回要件に加えない。

公開前に、適用版と起点、独立拠点・欠損許容数と移管猶予、待機の検査条件、[plan](0017-model-stop-and-retirement.md#low-participation)の認証・期間・費目上限・件数、補填後のBFT運営費と参加継続性を確認する。未確定なら公開適合は保留する。既存Testnet12、旧契約と受理済みの権利には遡及しない。

<a id="claim-material-storage"></a>

### 公開検証資料の共通規則と参加変動の試験（2027-01-01 正式採択・未発効）

[取得契約](0010-materials-and-funded-delivery.md#claim-material-storage)・[通信予約](0014-exec-schedule-and-capacity.md#claim-material-storage)・[保管と修復](0018-storage-pruning-and-ibd.md#claim-material-storage)を次の順で検証する。[既存の46行](../devnet/verification-46.md)とTB1追加6群を維持し、同じ会期の原本を各行に対応付ける。[初回から同じ規則を検査する理由](../adr/0020-devnet-activation-and-document-governance.md#claim-material-storage)

**従来の二段階保管契約に限定。** [初回構成](#gc2-cache)では以下の専用保管試験を要求しない。従来版では完全保持と長期契約の両方を同一規則・同一バイナリで検査する。個々のJobや初回Finalに長期契約の成立を要求しない。通常の有償Claimと選択履歴を使い、既存入口から実際の呼出し先までを照合する。

| 試験 | 既存入口と合格条件 |
|---|---|
| A05・B09〜B11　第三者取得 | [供給元の解決](../../misaka/palw/remote/src/delivery/runtime/provider/site_material.rs)から[実供給開始](../../consensus/core/src/palw_state_v2/minimal_review/supply.rs)までを追う。一般Nodeが全TRACEの常時受信なしに同じ合意結果を得ること。公開後に空のキャッシュから選出外の第三者が取得し、Minerの配信停止後も別の供給元で全必要資料を復元して同じ原本・四Rootを確認し、独立再実行できること。正規担当の完全再実行、供給開始、公開要求・反証、Finalは個別判定する。 |
| A08・B04・B14・D11　競合 | [既存の予約処理](../../misaka/palw/remote/src/delivery/runtime/booking.rs)と共有暦を照合する。市場・TB1・Courtの同時負荷で低速peer、破損、途中断、再送を含む方向別の実転送量と各原期限を記録する。必要な役務を期限内に完了し、上限超過時は既存義務を維持して新規予約を拒否すること。 |
| A12・A13・B08・B13　復元 | [原本の再取得](../../protocol/flows/src/ibd/cold_original.rs)と[再評価](../../consensus/src/consensus/gc2_material_gate.rs)を照合する。欠落・異版・不正な範囲を完了扱いせず、正しい原本の再取得後に同じ選択枝と取込世代で再開すること。未決事件を窓満了後まで残し、再起動・再編・両IBD・GC後も責任、参照、費用、残額が一致し、二重支払・早期解放がないこと。 |

**B04・B10・B13・C04・D11　参加変動と長期保管。** 同じGenesis・規則・契約を維持して次を確認する。人数別の手動設定、再ビルド、Fence追加、権限の変更、手動補充を必要とする試行は自律運転の合格にしない。

- 接続数の観測が異なるノード間で、同じ選択履歴から同じ受理・拒否、責任、支払、解放を得る。未契約ノードの増減だけでは保存形式、配置世代、補填額を変更しない。長期契約のない原本も通常の保持とGCを完了する。
- 同じ長期契約のまま保管先の加入、離脱、再加入、短時間の切断反復を発生させる。異なる配置でも同じ元Root・正規bytes・取得権・支払上限を保つ。単一障害に耐える配置から別の適格な配置へ無人で移し、契約を満たせない集約を拒否する。予備不足と復帰、移管中断、資金不足、満了、再編で旧pinの保護、再取得、精算の一回性を確認する。
- 64＋32の同じ入力で4拠点と16拠点の配置例、障害範囲の重なり、異なる64と63、重複、破損、異版・別世代・別原本の混入、末尾の端数を検査する。復号結果を独立実装間で照合する。復元できることと契約上の冗長性が戻ったことを別判定する。
- 8台内の論理分割は機能回帰に限る。公開対象の契約が要求する独立性は、運営主体、物理保管先、共通障害点を実拠点で確認する。16拠点の例を全網の最低人数にしない。

### 事前に固定する容量証跡

対象commit・source差分・binary digest・network/genesis・契約版・profile・selected parentを固定し、同じ仕事集合と負荷について最適化前後を比較する。容量報告は、次の入力と計算結果を機械可読で出力する。

| 証跡 | 必須内容 |
| --- | --- |
| 仕事・並行数 | 最大許可モデル/入力/positions/TRACE、現行の同時受付・交代・事件・断片上限、旧契約・準備中Job・未決tail・元料金上限 |
| 合意資源 | marker、正規carrier bytes、compute/transient/storage Mass、署名と局所検証量、状態read/write、保持予約を元単位で計数 |
| 時間と割当 | clock種別、最早・最遅位置、先行依存、保護予約/条件付き区分、具体的割当又は実候補条件、通常枠と旧義務の控除、余裕と不成立理由 |
| 配送 | node/送信元/受信者別の実wire bytes、取得開始/終了、cold/warm、再送・再開、送信集約、peer fan-out、最大chunk・展開量、待ち行列、取得不能 |
| 保存 | Node合意資料、供給者bulk、共有blob、各Claim参照、未決pin、temp、compaction、復旧領域、hot/cold別の論理量と実物理量 |
| 時刻 | 実UTCと単調時計・process/boot識別子、合意上の受付時計を分離。ファイルmtime・予定開始を実所要時間の代わりにしない |

`transport_available`等のbytes値には、その値が適用されるcalendar位置・区間・windowと更新条件を併記する。bytesを根拠なくbytes/sへ換算せず、DAA/blue/選択辺/壁時計を同一視しない。`claim_service_interval_ms = service_interval_ms * max_active_claims` を使う版では、現在の実Claim数を代入して保証間隔を短く見積もらない。公開T12のmergeset上界と隔離共有calendarのwidthの対応は対象profileで確認し、旧公開幅不整合の回帰を本最適化で合格に読み替えない。

`21,600 / 600 = 36` は平均流入を仮定した参考であり最大在庫ではない。旧P2の約180 MB/pool、640 MiB stock、試験用service間隔を、新Minimalの必要保持量・採択上限・実効帯域へ自動代入しない。新しい計数でも上限に収まる証跡がなければ、容量問題の解消は未確認とする。

<a id="600秒の開始周期と累積義務の公開前判定"></a>

<a id="palw-liveness"></a>
### PALWの自律運転と障害時の継続（P0・Mainnet初回公開の必須7項目）

[権限境界](0001-principles-and-governance.md#palw-independence)を全試験に適用する。既存の活性・並列化試験と同じ入力と証跡を共有してよい。各行で通常経路、障害発生中の進行または正規保留、復帰後の終端を確認する。

| 必須項目 | Mainnet相当の受入条件 |
|---|---|
| 1 [TB1非常復旧](0006-tb1-randomness-and-release.md#tb1-continuity) | 初回権使用後に通常開始担当が停止しても、事前認証された唯一の後継を期限内に一度起動する。相反、失効、定足数不足、再編で二重起動・再抽選がない。 |
| 2 [G14予備担当](0008-g14-panel-and-verification.md#g14-reserve) | 正常時は正規1席、無応答時は固定順位で引き継ぐ。区間境界の同時応答、遅着、検閲、選択的棄権、資料不供給、不一致、全席停止を試す。原期限、反証優先、一回承認を照合する。 |
| 3 [工程別資源解放](0015-dag-blocks-and-settlement.md#stage-resources) | 満杯時も既受理分を処理し、解放可能分だけ一回返す。未決事件・担保・件数上限の保持と独立案件の進行を照合する。 |
| 4 [Finalの冗長搬送](0009-court-and-claim-final.md#final-relay) | 署名前後の停止、複数中継、期限切れ、同時反証、枝変更を試し、契約ごとの可否と同一ClaimのFinal・費用・責任の一回性を4台で確認する。 |
| 5 [期限内実行判定](0014-exec-schedule-and-capacity.md#deadline-admission) | 期限直前・一致・直後、BlueとDAAの乖離、通信遅延、最大入力、予備切替を含め、実行不能な新規受付を事前に検出する。 |
| 6 [TB1・PANEL・G14非同期化](#parallel-acceptance) | 低速・切断先があっても健全な宛先と別の役務が進み、合意結果・総送信予算・ノード負荷の全基準を満たす。 |
| 7 [初回専用枠の公開発効](0012-bonds-budgets-and-slashing.md#first-lead) | 発効版の実際の設定で境界前後、同時配賦、片側不足、通常2件目、期替わり、既存予約移行を検証する。無効設定での試算だけでは未達とする。 |

**共通のBFT停止試験。** ①genesisから委員サービス未起動、②追加済みモデルの稼働中に全委員サービス停止、③委員世代と報酬planの期限経過を検証する。独立したTB1・Panel・Courtの参加条件を満たし、委員の鍵・RPC・新票なしで通常の有償Job、Claim、完全再実行、Final、自然受賞、成熟、決済、後続Jobと障害復旧を追う。新規決議の不成立、既存停止の継続、権限外の解除・廃止・資産操作・規則変更・復旧票の拒否、未設定5%の有限精算を確認する。再起動・再編・IBD後に同じ選択点で4台のroot、予約と支払を照合する。

<a id="autonomy-gates"></a>
### 自律運転の必須3条件（P0・Mainnet初回公開を制約・未発効）

上記7項目の1・5・6・7を具体化する。3条件を**すべて**満たすまでMainnet初回公開を保留する。既存の受入条件も維持する。

| 条件 | 故障・境界試験 | 合格判定 |
|---|---|---|
| [受理起点の日程](0006-tb1-randomness-and-release.md#receipt-calendar) | 保全済みの公開履歴を再生し、進行比率の変動、Blue飛越、DAA据置・急進、受理子遅延、競合を隔離試験でも再現 | 全ノードの開始位置・拒否理由が一致。処理可能な範囲で第6世代までの無人交代、第6世代のEXEC・PANEL実受理と第7世代の準備開始を確認し、外枠超過時に別の日程へ署名しない |
| [停止・期限切れ後の復旧](0006-tb1-randomness-and-release.md#expired-handover) | 初回権使用後の送信前後で停止、通常開始期限超過、復旧下限・上限、重複中継、再編、全認証失効、定足数・資料欠落 | 有効な事前認証では同じ後継だけが一度起動。全失効後は[新版の独立復旧](#tb1-succession)と旧版の停止を区別し、既存義務を保全。相反署名、再抽選、初回権の再発行ゼロ |
| [Job一括審査](0014-exec-schedule-and-capacity.md#job-admission)と[予約](0012-bonds-budgets-and-slashing.md#atomic-job-reservation) | 資源ごとの単独不足、同時Jobの同一入力・容量競合、署名直前の親交代、不明送信、部分書込、再起動・再編・IBD | 不成立分の部分予約と二重使用ゼロ。予約・移管・解放・残債・rootが一致。独立Jobの進行、資源回復後の自動再判定を確認 |

同一ソース・同一規則の配布候補を使い、実台帳を保全して隔離した更新試験と、Testnet12の正規手順による移行・運転を分けて記録する。署名鍵、資金、送信先は試験網ごとに分離する。意図的な障害注入は隔離限定。モデルBFT全席停止下で既認可モデルの復旧から有償Job、Claim、選出G14の完全再実行・承認、同じClaimの4台Final一致までを追う。手作業、診断専用値、異なる会期の部分成功を一連の無人合格に含めない。

合意変更は旧契約の履歴再生、署名・原期限、資産保護、互換性、資源上限、全ノードの規則ID一致を確認した後、新しい版と将来のFenceで新規契約に限り導入する。旧契約への遡及、既存Fenceの移動、未採択の定数の有効化を禁止する。

<a id="parallel-acceptance"></a>
### 独立処理の並列化と負荷の受入試験（P0・Mainnet初回必須）

[共通規則](0001-principles-and-governance.md#bounded-parallelism)を次の通常経路で検証する。各行で遅延のある仕事と独立した対照を同時に投入し、対照の進行と遅延解消後の正規復帰を追う。

| 対象 | 障害条件と合格条件 |
|---|---|
| TB1・PANEL・P2P | 低速な資料配信と到達不能な送信先があっても、独立したVSS交換、後継準備、健全な宛先への配送が原期限に間に合う。 |
| 採掘・G14・Court | あるモデルの上限到達、重い再実行、資料欠落、係争が他の適格なJob・Claimの進行を止めない。各Claimの選出席と検証内容を維持する。 |
| 成熟・決済・BFT | 未成熟債務や未成立の決議を保留したまま、独立した支払と別案件の検査を進める。正規の決済・決議順を守る。 |
| 市場・署名検証 | 特定市場への集中時も他市場とPALWが進み、競合資金、取消、価格時間順位、発行予算の結果が逐次参照と一致する。 |
| DB・同期・復元 | 低速I/O、同期、再起動、再編、Pruned IBDで、同じ選択点の4台の状態root、予約、義務、決済が一致する。署名履歴は各保管先で重複と欠落を検査する。 |

同一の標準機材、資源上限、入力、障害時刻、観測時間で変更前後を反復比較する。試験前に負荷、反復数、計測誤差の許容幅を固定する。通常時と混雑時の双方でCPU時間・ピーク使用率、ピークRSS、送受信量、DB読書き量、接続数、待ち行列を測る。未処理分の消化までの総消費と完了件数当たりの消費も比較する。

合格には既存上限の遵守、計測誤差を超えるノード負荷増加の解消、独立処理の待機短縮、PALW処理量とp95・p99遅延の非劣化、追加の期限逸失ゼロを要する。投入数、拒否数、完了数、残件と最長待機を記録し、受付削減や未処理の持越しによる見かけの改善を除外する。並列度1と上限時、応答順を変えた場合にも同一の合意入力から同じ結果を得ること。

### Mainnet初回の活性と自律復旧（P0・6項目・未発効）

Mainnet相当の規則で次の6項目を検証する。既受理の配賦、原期限、署名、定足数、反証・成熟条件は変更しない。隔離短窓だけの成功は公開合格に数えない。

| 対象 | 合格条件 |
|---|---|
| [初回資本配賦](0012-bonds-budgets-and-slashing.md#first-lead) | 初回配賦の発効と同じ状態遷移で、通常の累積がゼロでも両枠が揃えば初回1件を予約する。同時発効、順序同点、片側不足、部分成立で全ノードの配分と不足理由が一致する。 |
| 採掘枠の累積 | 初回予約から要求予約への振替、通常枠での初回受付、2件目、競合、失効、期替わり、再編で両資源の予算超過・二重計上・初回権の再取得がない。総発行上限と適用される累積発行上限を照合する。 |
| [TB1世代交代](0006-tb1-randomness-and-release.md) | [無人継続規則](0006-tb1-randomness-and-release.md#continuous-handover)に従い第6世代まで実動し、第7世代の準備開始を確認する。条件充足時の引継ぎ空白がなく、欠員時に未認証の後継を開始しない。 |
| Claim上限 | 件数・役務・保管の各上限を個別に飽和させ、独立要求の継続と対象枠の正規解放後の再開を確認する。 |
| [報酬成熟・資金拘束](0015-dag-blocks-and-settlement.md#job-pipeline) | 前件の成熟を待つ間に独立原資の後続Jobが開始し、依存する支出は保留される。各件のFinalから決済まで追跡する。 |
| 低活動時の進行 | 少数起動、流入停止、役務離脱・復帰で不足理由と再開条件が一致し、条件回復後に手動の台帳変更なしで再開する。 |

各試験で再起動・再編・IBD後の4台の予約、残高、未決義務、終端、状態rootを照合する。各待機の開始、阻害条件、条件充足、処理再開を記録し、合意上必要な待機時間と条件充足後の処理遅延を分けて報告する。

#### TB1無人継続の実証条件

同一の初期設定・同一系譜で第4→5、第5→6の両交代を通し、第6世代のEXEC・PANEL実受理と第7世代の準備開始を確認する。第5世代以降の割当別設定や支払取引の事前作成、途中の手動署名、資金追加、設定変更、手動再送を含む会期は無人合格に数えない。初代以外の候補が実際に選出され自動起動した証跡を求める。未観測時は選出を操作せず追跡を続ける。

各世代で使用可能額、予約額・件数・最古年齢、実支出、釣銭、残余委任額、資料保持量、前任認証と開始位置を照合する。未採用候補、支払いだけが残る再編、通信断、再起動、IBD、委任失効を別途再現する。反復試験で解放可能な予約の残存ゼロ、未解決予約の上限遵守、必要原資の自動補充、重複支出・二重起動ゼロを確認する。有限の実証に加え、世代数を変えた再生で固定長配列や委任の打切りへの依存を検査する。

### 連続するJobの推論開始と累積義務の公開前判定

同一の無人運転で新規Claimを連続2件以上追跡し、同一Miner・同一bootの実推論開始イベントを単調時計で記録する。開始間隔の600秒は比較参考値に限る。測定に必要なイベントの欠落は未測定とし、手動介入した会期は無人運転の合格に数えない。元契約の期限、負荷試験の流入条件、平均当選目標は維持する。

受入対象のモデル・最大入力形状、同時Claim数、同じ期限に到来するCourt件数を明示する。各組合せで次のJobを開始できた時刻と、前世代から繰り越した義務の消化量を併記する。成立した1組の測定を他のモデル、同時数、長期の容量認定に転用しない。

- 通常Miner、選出Panel、供給者、Nodeについて、前Jobのどの確定状態が次の開始に必要かを元契約で指定する。独立して実行できる配送や計測を先行・並列化する際も、元資料、署名権限、供給完了確認、期限、実際に使用するworker数を保つ。
- 周期ごとに流入量・完了量・期末未処理量・最古の元期限を集計する。CPU/GPUの役務時間、ピークRAM、送受信者ごとの帯域、同じcalendar位置の全Mass軸、ホストごとの資料・一時領域を各単位で判定する。周期平均に余裕があっても、単一の割当先が元期限を満たせない場合はその条件を不合格とする。
- 各Bond・ROLE lot・未成熟報酬は発生元、資産、支払元、元期限、解除述語、実際の解除または没収を対応付ける。同一所有者の期首残高と新規拘束・回収・解除・期末残高を照合する。確認仕事量、未決Courtや未履行供給の終了時刻が不明なら、拘束継続時の流入と新規受付の停止境界を記録する。有限期間の試算で無限期間の安定を認定しない。
- 公開前は通常経路の短時間実測・既存証跡・容量境界の再現を用い、モデル別に成立、超過、未計測の軸を報告する。既存のOPT01以降の証跡は対応する条件で再利用する。隔離では[12時間の無人実行](#devnet-12h)を測定する。公開後の独立運営は別判定とする。

### 必須試験

以下は追加する試験要件であり、この文書更新で実行済みにはしない。各試験は通常の入口と保存・復元まで追跡し、旧契約と新契約を個別に判定する。

| ID | 試験 | 合格条件 |
| --- | --- | --- |
| OPT01 | 同じ契約・入力の最適化前後比較 | 正規bytes・四Root・CCU・当選・承認・Court判断・資産差分・root・一回性が一致 |
| OPT02 | 元profile最大の同時Claimで最遅反証、TB1/ROLE更新、GC2、通常処理が競合 | 元の保護枠と全資源の上限を維持し、予約モードでは依存を満たす具体配置、条件付きモードでは実候補の受理/待機/元期限終端が正しい |
| OPT03 | 各資源軸の境界と1単位超過 | 超過軸を特定して新規の過大拘束を拒否。余った別軸やモジュール別枠で相殺しない |
| OPT04 | 異なるpeer到着順・並列完了順・cache状態、同じ選択親 | 4 Nodeが同じ予約commitment・受理結果・状態rootを導出 |
| OPT05 | 全量TRACEを通常Nodeへ送らず、本人G14/Gate Cと第三者反証を実施 | 両席が元の完全再実行を行い、Nodeは元の自己完結局所証拠から同じ裁定・回収を行う |
| OPT06 | 最大仕事のcold取得、低速peer・供給者停止・破損・不完全chunk | 有界な取得先切替/再開と元公開要求が機能。取得不能を承認や供給済み、timeoutだけをSlashにしない |
| OPT07 | 同じblobを複数Claim・異なる期限で参照 | 物理重複は減っても責任・再実行・送受信・元費用は個別に残り、一方の終端で他方の資料を消さない |
| OPT08 | 圧縮不能・最大展開・過大展開・最大断片 | 正規byte同値を維持し、展開/組立/ハッシュのCPU・RAM・I/O・temp上界を超えない。圧縮率を安全予約の根拠にしない |
| OPT09 | 6時間境界直前の適格申立てと未履行供給 | 起点と6時間を保持し、窓後も必要な資料・Bond・報酬を元契約の終端まで保全 |
| OPT10 | 再送、同一証拠を別経路で搬送、二重Finish・二重解放 | 元IDで冪等処理又は正規拒否。追加の権利・料金・Slash報酬を作らない |
| OPT11 | GCと新規参照/裁定が競合し、restart/reorg/両IBDを実施 | pin・参照・予約・受理・元署名journalが復元。欠損を空行や検証済みと扱わない |
| OPT12 | 未決tailで容量が埋まる | 新規受付を抑え、元の保護枠・反証権・終端経路と解放可能データのGCを維持。参加・原資・適格条件を満たす処理を進め、条件付き役務は元規則の待機/未成功を許容。期限短縮や成功化で空きを作らない |
| OPT13 | 旧P2と新Minimal、旧新計数版が同居 | 元署名・旧予約・元期限・会計・復元結果を保全。境界前後と未知版を正しく判定 |
| OPT14 | 同じモデル以外の最大データ、複数受信者・複数保存ホスト | 共有・圧縮・温cacheがない場合も採択済み上限へ計上。ホスト別コピーと受信者別転送を隠さない |

### 段階別の判定と残る不足

開発段階では、モジュール接続、機能同値、静的な最悪需要検算、元期限の境界・競合・復元試験、複数の連続Jobを通す短時間統合、実測eventと自動判定機構を完成させる。時間境界を合成した試験は期限判定の機能試験として記録し、通常網で実6時間の反証機会を提供した証拠へ流用しない。

独立管理者・公開第三者・分散条件での実供給、実6時間の公開反証、24時間/7日間の無人運転と長期経済循環の実証は、Testnet側の判定として別に記録する。移行は当該試験の省略又は合格認定ではなく、試験を実施する段階の変更である。独立役務者が揃わない開発環境ではその要件を未実証のまま残し、別鍵を独立者として扱わない。

最大仕事の自己完結反証が、最適化後も元のブロック枠・期間・検証・保存・供給上限を超える場合は、不足資源、必要量、供給量、対象profileを報告する。モジュール分離やオフチェーン移設だけで数学的に存在しない余力は作れない。既受理義務を保全し、現行の新規受付制限を維持する。具体的な容量profileの選定、実装・試験の合格、公開有効化はそれぞれ別の記録とする。

3課題を解決と判断する根拠と条件は、利用者指示に従い[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md#capacity-resolution-decision)と同節から参照する各ADRに記す。本節はその判断に用いる実装・計測・試験の契約を定める。

<a id="public-t12-calendar-v2-adoption"></a>

## 公開T12 calendar V2の導入・復元条件（2026-12-10採択、未発効）

[RFC-0014のV2](0014-exec-schedule-and-capacity.md#public-t12-calendar-v2)を希望する公開T12の将来契約は、前任・資源・初代後継を確定した明示descriptorでのみ導入する。全presetの既定は無効。外部framingは `MSKT12G2`、合計4,096 bytes以下。V2の正規bodyはversion 2、元manifest、version 2のservice rules、V2拡張（calendar、変更前Params ID、発効親のblock/DAA/blue/inner PALW state root、funding-calendar ID）の順である。activation IDは `MISAKA/testnet-12/TB1-GC2/public-activation/v2` と正規bodyのSHA3-512。V1のmagic、外部・台帳のBorsh bytes、各ID、consentは旧版のまま扱う。資料不足・未知値・末尾余分・非正規値は拒否する。

通常のprepareではrules JSONの `version: 2` と `adoption_v2`（`calendar`、`prior_params_id`、`adoption_parent`、`funding_calendar_id`）を元manifest、履歴overrideとともに明示する。bootstrap監査は4 DBの合意commitment、元資産・義務と前任の選出・未署名後継の同一性を要求する。実発効の最初の子は、指定された親block・DAA・blue・inner state rootへ直接接続し、同じ未署名後継をnativeに再検査する。bootstrapに記録する合意commitmentと、発効親のinner state rootを別々に固定する。

発効の前後で、通常受付・quote・実投入・KEY06/PLAN6・支払い・RPCが同一calendarと原契約を参照すること、再起動・reorg・両IBDで原期限・全予約・未決資料・残債と決済frontierを再現することを照合する。既知5回帰では、通常T12の前任identity、同時I17、override往復、原子的な置換拒否、fence列挙、native規則変更拒否をV2で検査し、V1/幅10の通常T12への導入拒否を別途検査する。公開値・Fence・配備、独立運営と長期実測は別の判断である。[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md#public-t12-calendar-v2)

<a id="public-t12-minimal-transition"></a>

## 公開P2 V2からMinimalへの限定移行（2026-12-10採択、公開未発効）

通常の公開T12の既定は無効とする。初版では、既に発効した公開P2 V2の同じ選択枝上で、前任のnative cycle・I17 scheduleが両方導入済みで、descriptorの継承条件と完全一致するときだけ、正規の発効親から新規契約を開く。前任へのcycle・I17の同時追加、既存値の置換、隔離descriptor経由の導入は拒否する。[限定移行仕様](proposals/RFC-Public-T12-Minimal-GC2-Activation.ja.md)・[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md#public-t12-minimal-transition)

| ケース | 入力・操作 | 自動判定に使う期待結果 |
| --- | --- | --- |
| PM01 正例 | 公開T12の合成P2 V2前任、完全一致するcycle・I17、対応するdescriptorと発効親 | 設定を往復して正規bytesとdescriptor IDが一致。境界前は旧契約のみ。指定親からの有効な子で一度だけ新規受付可能。前任のcycle・I17の正規値を前後で照合する。 |
| PM02 前任 | P2なし、公開V1、隔離P2、別network、別genesis、未知版、前任activation/base profile/Params/schedule/identityの各IDを1件ずつ変える | 各入力を個別に拒否。設定・台帳に変更なし。初版のdescriptorを指定しない全presetで新規受付は無効。 |
| PM03 cycle・I17 | cycle欠落、I17欠落、両方欠落、片方のみ不一致、両方不一致。IDと実体を別々に変える | 各入力を個別に拒否。元clock・周期起点・I17のキュー、credit、消費済み記録を維持。 |
| PM04 境界 | 親block、DAA、blue、native PALW state rootの各不一致、同じ高さの別枝、遅着、適用済みdescriptorの置換・重複、壊れた符号化 | 各不正入力で新しい受付・二重の初期化・旧資産の変更が発生しない。正規の同一枝の再生では一意の導入結果を再現する。 |
| PM05 旧残高と元契約 | 旧契約の未使用出力・資金拘束・予約・未決Courtと未払報酬を持つ親に通常の新規契約を追加する | 移行処理単独の前後で旧outpoint、所有script、額、予約先、元Job/Claim ID、原期限、残債と決済frontierが一致。共存する通常取引の増減はtxidと入出力で別に説明する。旧契約は元規則で一度だけ決済し、新Jobの支払いを新Jobに紐付いた実入力から確認する。 |
| PM06 chain | 同じ入力で親→発効子→後続子を選択し、restart・発効子を外すreorg・同じ枝のredo・Pruned/Archival IBDを行う | 各方式で同じ選択点のblockとnative state rootが参照ノードと一致。親に戻すと新規受付は閉じ、両版の契約・資金・予約・原期限とfrontierを当該選択点の値に復元。redoで再発行・二重決済がない。 |

公開wireのmagicは `MSKT12M1` とし、ID計算の入力は公開専用domainとBorsh bodyとする。PM01では独立に導出した固定bytesとIDを照合する。PM04では、公開P2 V2・cycle・I17が発効済みの指定親に対して `anchor.daa < activation_daa <= child.daa` とchecked減算の `child.daa - anchor.daa <= 180` を検査する。descriptorでは親から発効DAAまでの差も当該網のmergeset上限以内に拘束する。foldのケースを境界直前・ちょうど・許容範囲内の跨ぎ・上限超過・逆順に分けて記録する。

判定器はケース・変異名ごとに入力descriptor、前任ID、合成/実網の区分、実行候補、期待/実際の受付、比較対象の前後記録、終了結果を保存する。PM05・PM06は同じ選択点の個別台帳項目とstate rootを照合する。未実行、裏付けの欠落、拒否理由を確かめられない入力を合格に含めない。


<a id="mev-and-palw-recovery-acceptance"></a>

## G14・G15 MOE3のMEV抑止とPALWの障害回復

この節のG14とG15は受入試験IDであり、G14 Panelは検証役務を指す。隔離候補の通常経路と採択済みprofileを使い、実行commit、profile、障害条件又は市場入力の上限、各ノードの観測と証跡digestを記録する。結果が不足する条件は未実証とし、公開合格へ進めない。新しいBurn率・回復規則の採択と公開有効化は別途判断する。

| ID | 試験 | 合格条件 |
| --- | --- | --- |
| G14 | MOE3売買BurnによるMEV抑止 | [RFC-0016の損益検算](0016-position-market-and-rewards.md#moe3-mev-burn-acceptance)に従い、採択候補の整数会計で同条件の正常参加と操作を対にして比較する。開発者分・旧登録者分の還流と費用を含む純利益差 ΔΠ と両経路の実効Burn負担差 ΔB を求める。Burn控除前の追加利益（ΔΠ＋ΔB）が正なら ΔΠ＜0、その他は ΔΠ≦0 を要求する。通常保有の利益は許容する。二重発行・二重決済は無条件に不合格とする。通常売買の対照、損益分岐の等号と前後、同一台帳での曲線・残高・reserve・Burn累計も照合する。 |
| G15 | PALWの障害隔離・安全な継続と再開 | [RFC-0015の回復規則](0015-dag-blocks-and-settlement.md#palw-safe-recovery-acceptance)に従い、下表の条件を隔離4ノードで確認する。健全な経路の仕事と通常送金は安全条件を満たす範囲で継続し、保全停止が必要な経路は原因除去後に承認済み手続きで再開する。停止中と再開後の選択枝、safe/settled frontier、PALW・UTXO commitment、元期限・未決Bondを照合する。 |

### G15の障害別判定

| 障害 | 観測する処理 |
| --- | --- |
| TB1乱数失敗 | 元roundを正規に未成功終端し、元の凍結・消費・署名journalを保持する。RFC-0006で許された条件で後続round又は正規回復を一度だけ適用する。 |
| 自然当選者不在 | 元Jobを規定どおり終端し、通常の次Jobへ進む。架空のTicket・報酬・合意creditを発生させない。 |
| 特定モデルの停止 | 他の適格モデルの新規仕事と、停止モデルの既受理責任・資料提供をそれぞれ進める。 |
| 全モデル停止又は適格Miner不在 | 残存する正規認証で安全に進められる範囲を測る。新規仕事を要する確定は安全条件が成立するまで保全し、適格経路復帰後の最初の通常仕事、送金確定及び4台の収束までを確認する。 |
| G14 Panel不在、又は対象契約で必要なGate C担当不在 | 元契約が認める再割当があれば元期限と抽選条件の範囲で行う。認めない契約では元attemptの保留・未成功終端と後続Jobを確認する。担当不在のまま承認・creditを付けない。 |
| Court滞留 | 元の資料、期限、未決責任、Bondを維持し、影響を受ける成熟・決済だけを規則どおり制限する。処理復帰後に裁定・回収・解放の一回性を確認する。 |
| POSITION市場停止又は実準備金ゼロ | 市場legを隔離し、支払可能額を超える売却を拒否する。reserveの不足が通常送金や独立した役務の成立を阻害しないことを確認する。 |

各ケースで、健全な対照の通常送金、Jobと認証の進捗、停止理由・開始点・再開点、再開に必要な時間とDAAを記録する。全モデル停止を含む確定保留のケースでは、通常の検証試験で競合支払いの片方だけが確定し、再起動・reorg後も二重消費が発生しないことを確認する。

事後Courtの試験では、Finalと責任確定を分離し、支出可能時期に[RFC-0015の経済成熟規則](0015-dag-blocks-and-settlement.md#11-事後court付き有償g14の受賞と経済成熟2026-12-05-採択公開未有効化)を適用する。[RFC-0012の経済評価](0012-bonds-budgets-and-slashing.md#gc2-経済評価)と照合し、実回収可能Bond B、成立確率の下限 p、別IDへの最大還流率 r（保守ケース40%）、不正報酬 R、市場等の追加利益 M を記録して `p × (1-r) × B > R+M` を評価する。複数Jobの未決lotが同じ元本を重複消費せず合計をカバーすることを確認する。この経済評価に必要な上限・下限が未確定なら抑止は未実証とし、DAG選択と二重支払い防止はG15及び既存の合意試験で独立に判定する。


<a id="reserved-control-slots"></a>

## 市場併用時の制御枠と原期限の検査（2027-01-01 正式採択・未発効）

T13系新規Genesisの[事前予約規則](0014-exec-schedule-and-capacity.md#reserved-control-slots)と[担当停止の検査](0006-tb1-randomness-and-release.md#reserved-control-slots)を、全46項目・TB1追加6群の同じ固定候補・会期に組み込む。旧固定表は比較用とし、初回・後続Finalは市場付き新版の通常経路で個別に記録する。[判断理由](../adr/0020-devnet-activation-and-document-governance.md#reserved-control-slots)

| 既存項目 | 合格条件 |
|---|---|
| A06〜A08・B15 | 64通りの開始位相、1秒・2秒搬送、停止なしと各1席停止を網羅する。通常表で足りる場合は追加ゼロ。追加時は候補列・採否・有効表が全ノードで一致し、1秒1本を超えない。63→64、窓の両端と前後1 ms、連続する独立回、異なる時刻起点を含める。 |
| A09〜A12・B04〜B07・B09 | ROLE・復旧・Courtと競合させ、EXECとPANELについて凍結、Share、証明書の収録・受理子、原期限との差を別々に記録する。署名・支払・再送・全Mass・保管を含める。受付可能と判定した計画は、どの1席が停止しても原期限内に収まること。供給不能な構成は署名前の拒否と既存義務の保全を確認し、運転成功には数えない。 |
| B05・D02・D04・D11・[TX-01〜09](#t13-tx-acceptance) | 既発行permit、署名済み予定、競合する複数Job、予約済みの中間枠、未使用・失効・二重使用を試す。予約による市場候補の減少、実取込数、注文・取消・約定の遅延を計測する。予約終了後の基本表復帰、次周期に同じbitが空くこと、同じ時計・選択履歴での3網同値を確認する。 |
| A13・B08・B13・C06 | 予約直前・直後、消費前後の停止、再起動、再編、Pruned／Archival IBDで当時の有効表、予約残量、消費、署名排他、費用が一致する。旧版との混用、予約を作った位置での自己利用、履歴欠落時の誤った空き判定を拒否する。 |

旧表の「4区間＋後続1秒」で33秒となる例と、中間枠を埋めた同じ仮定で17秒となる例は予定表の回帰に限る。実際の親時計と受理位置で最短・最悪の余裕を確認する。供給検査の通過だけで自動Finalや市場性能を合格にしない。

<a id="palw-exec-tx-market-acceptance"></a>

## EXEC_TX拡張・市場連鎖巻戻し・Heartbeat復旧の受入試験（2026-12-12 採択・未発効）

[RFC-0014](0014-exec-schedule-and-capacity.md#palw-exec-tx-expansion)、[RFC-0015](0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement)、[RFC-0016](0016-position-market-and-rewards.md#provisional-market-replay)、[RFC-0018](0018-storage-pruning-and-ibd.md#bounded-provisional-market-storage)の採択済み新profileの発効に必要な追加試験。既存T12公開条件、旧署名・元期限、既存の連続Jobの推論開始間隔の計測を削除・置換しない。対象testnetと発効点は別途確定し、稼働中のprofileへ無断適用しない。

<a id="t13-tx-acceptance"></a>
**2026-12-28 T13新規Genesisの追加条件（採択・未発効）**　[RFC-0014の発行条件](0014-exec-schedule-and-capacity.md#t13-exec-issuance)を明示選択した3網共通の候補でTX-01〜09を全て実施する。T13では下表の100枠を600枠として読み、TX-01では同じ適格仕事の発行一回と全600 indexの一回消費を原期限内で照合する。別試行で失効・取消・履歴欠落・再編を確認する。TX-03は正規Final時の発行と成熟時の非再発行に固定する。64枠中の常設制御8枠と[事前予約した中間枠](#reserved-control-slots)の実数、復旧4回前後と120・180・240秒の境界、保護容量、全負荷での正規取込みを記録する。寿命内に取込めない場合は不合格とし、期限延長や旧100枠の結果で代用しない。以下のT12条件は変更しない。

2026年12月13日改訂。Testnet12公開前はTX-01の100枠と事前固定した発行時点の単一設定でTX-01〜09を判定する。100・200・300・600枠と発行時点2通りの比較は今回省略し、公開の必須条件から除外する。他設定に合格実績を転用しない。消費・失効の一回性、成熟時の重複発行防止、復帰時間、負荷・安全性の実測は維持する。公開網の設定や発効条件に変更はない。

| ID | 隔離通常経路の検証 | 合格条件 |
| --- | --- | --- |
| TX-01 | 実モデル・正規Finalから100 EXEC_TX permitを予約・消費 | PALW受賞・報酬・認証仕事は一回、TX上限内、SLICE/Ticket/新規推論権増加なし。新block種別なし |
| TX-02 | 過去EXEC A/B交互使用、同一Workの別carrier/署名subset、重複index、期限前後、別枝、restart | 無限延伸、再発行、権利復活、付替えなし。競合枝の枠を合算せず二重署名証跡を保全 |
| TX-03 | 固定した発行時点の前後と経済成熟の境界、Court不成功、slot競合、model stop | 無効な新規permit拒否、未使用枠失効、既存反証・責任保全、成熟時二重発行なし |
| TX-04 | TX-01と同一設定、実Final間隔、空振り、複数モデル、TB1/GC2/Court同時負荷 | global上限・全Mass等・既存予約/期限保全、健全な同一Minerの後続Jobへの移行を確認し、実推論開始間隔を別途記録。認証weight/depth/frontierはTX数で増加しない |
| TX-05 | 正常時、Final不足、SCHEDULE停止、全モデル停止、partition/再合流と復旧 | 正常時はPALW/EXEC主体。Heartbeat/BASEは最小限の復旧・時計用途で、無推論高BPS/weight/報酬/成熟を作らない。正規回復後は通常運転へ戻る |
| TX-06 | Aの競合入金→B/CへのPOSITION移転・売買→Dの別モデル購入、多段swap/allowance/EVM、総手数料5%の消却・開発者配分と旧契約の支払保全・報酬配分 | 同一枝二重消費なし。旧枝派生残高/価格/reserve/fee/burn除去。署名・許容価格を保全。4観測Nodeの全rootと保存則一致 |
| TX-07 | 暫定入金/売却益/報酬からの送金・bridge・API/モデル利用、出金競合・再送・crash | 暫定資産の外部流出0、保護済み同一要求の外部履行1回、未成熟採掘報酬支出なし。深いreorg/SafetyFaultで確定保留・既払いjournal維持 |
| TX-08 | 長期未確定、最大suffix・候補枝・連鎖取引、RAM/disk/IO上限、restart/reorg/archival/pruned IBD | 有界保存・再生・RAM、超過前の受付制御、既存Court/TB1とPALW保護、全差分再生・root・会計・外部一回性一致 |

固定版・profile・実バイナリを結合し、適格Final数、実BPSと役務別割合、取引包含/決済/出金時間、rollback範囲と所要時間、未決bytes・RAM/disk/IOピーク、Heartbeat最大間隔と回復時間、Court期限、実推論開始間隔を記録する。ダミーblock、加速時計、強制Ticketを実測達成に数えない。N、寿命、global資源、market上限、復旧間隔、外部出金停止条件、移行・復旧、旧履歴readerの採択値と実証が揃うまで新profile発効を保留する。絶対liveness/finalityを宣言しない。

<a id="tx-09"></a>

### TX-09　Testnet12 公開前の生成・約定・出金時間と障害時の保全（2026-12-12 追加）

**12月17日 20:55 JST　初回公開の確認範囲を改訂**　[短時間確認と公開後の実測](../maintenance/testnet12-release-checks-1216.md#t12-quick-1217)。今回の公開判定から長時間実測待ちを外す。従来の記録・試験合否と合意規則を維持する。公開操作は未実施。 今回に限り、以下のTX-09の長時間実測は公開後に追跡する。

Testnet12 の公開前必須試験とする。TX-01〜08 と同じ通常経路の証跡を再利用する。同一の無人運転での新規Claim連続2件以上、実推論開始時刻と間隔の計測、新規モデルのBFT採用から停止までの条件も維持する。本項は受入試験の追加であり、公開発効、合意上の期限や経済規則を変更しない。

| 指標 | 計測区間と合格条件 |
| --- | --- |
| 正常時のブロック生成 | 実際の PALW Final の有限な EXEC_TX 生成権を使用する。選択履歴と消費記録に合致する PALW・EXEC_TX の生成間隔の最大値が **10秒以内**。事前固定した窓の先頭・末尾の停止も計上する。Heartbeat・BASE は停止防止・復旧専用。SLICE、未承認候補、競合枝、時計前進で間隔を埋めない |
| POSITION 上場・連続市場（次版限定） | [RFC-0016 §11](0016-position-market-and-rewards.md#batch-auction)の全40回で各900,000 ms境界と36,000,000 ms切替の前後1 ms・境界上を試験する。最終回の残額解放、旧注文拒否、同一ブロック取消優先、価格時間順、部分約定、空板、停止、複数市場の時差、切替を跨ぐ再編・再起動・IBDで4台の価格、数量、予約、手数料、準備金、順位、rootを照合する。受付・収録・約定・決済を別計測し、板寄せに10秒約定条件を適用しない。 |
| POSITION 暫定購入・暫定売却（旧逐次AMM版限定） | 各注文の最初の通常送信から同じ取引の選択枝受付と本人の保有量・実準備金の約定差分が4ノードで一致するまで、購入・売却それぞれの最大値が **10秒以内**。未約定、単なる受信、後の再送からの計時を成功にしない。暫定成立は取消可能 |
| 安全なLMC出金 | 決済済みで利用可能な専用原資からの最初の出金要求から、原資と要求の双方が同じ保護履歴に入り、確認Work/depth・Court・全holdと一回性を満たし、受取先の正しい額の新規出力1件を4台で確認する。12月13日の改訂で出金の所要時間に合否上限を設けない。保護待ちを含む時間は参考値として記録する。隔離受領証だけでは未達。危険時は支払いを保留し、時間目標のために保護を省略しない |
| 同時負荷 | 複数の採択済みモデルが実際に同時稼働し Court と GC2 が共有枠を競合する正常負荷区間も計時する。元のTB1・Court・GC2等の予約、Mass・検証量、元期限の遵守を照合する |
| 障害と復旧 | reorg、同一原資の競合支出・再送、生成権枯渇と再供給を別々に発生させる。旧枝由来の支払い0、同一原資の有効支出は最大1件、資産流出・二重出金・既存契約の期限違反は全区間で0件。既払いと矛盾する深い再編では保全停止する。枯渇時の架空の権利再発行を禁止し、正規供給後の復帰時間を記録する |

正常区間・障害注入点・負荷・全注文と原資・観測期限を事前に固定する。予期せぬ枯渇や遅延を後から除外しない。正常時の未完了は合格にせず、未成熟報酬・暫定原資など意図的な拒否試験では外部流出0を要求する。実時計の未加工証跡、選択枝と枝別差分を保存し、欠測・不一致・介入・加速・強制当選を合格に含めない。[実行と測定](../devnet/testnet12-exec-tx.md#tx-09)を参照。

## 同時当選とDAG合流の受入試験（2026-12-13）

通常Minerの同時当選に対し、登録・予約・EXECのcloseとslot・四Root・Ticket・署名者が同じ元の仕事を指すか確認する。Jobの指定値が同じでも、異なる登録やowner・nonceを含む元のJobをひとまとめにしない。実行前には署名済みprofileの周期当たり総Job上限、既存の引当、審査中の仕事と最も小さい適用上限を確認する。単一leaseの観測から全体の空きや将来の当選を保証しない。独立した到着順、同一役務の複数候補、選択台帳の時計が1ずつ進まない場合も、審査機会・原期限と上限を確認する。

Minimal契約では選出の元集合、各役務の抽選、割当、実際の承認者、承認の受理点、Finalの元識別子を照合する。同じ仕事の再掲、別Claimへの承認記録の流用、同じEXEC枠の重複は新規実績に含めない。異なるモデルの確認には元の採択・class・モデルの実体を突合する。単なる当選待ちと計算済みの自然落選を区別し、未開始、未完了、台帳で未観測のいずれも落選として補完しない。

同一EXECを評価する際には、署名済み上限と凍結済みoffer列に対して全slotを列挙する。Original未掲載、受理後の審査待ち、Final済み、Court終端、認証、実発行、生成権を別々に記録する。Minimal契約での認証仕事は、同一Claim・profileの公開窓が閉じ、正規履歴上でClosedVerifiedが成立した後に対応する認証が確認できる場合だけ集計する。後続の確認深度は異なる支持先に従う。側枝参照数、未解決義務の残数、実効合流数のそれぞれに分母と観測時点を付す。

側枝の搬送元は、実効受理順を保った取引列と元のblock本文を対応付ける。Originalは四Root・Ticket・GC2の仕事識別子・実行枠と両方の役務同意、Finalは要求・同じClaimの予約参照・開示を含む全構成取引を照合する。受理IDの並べ替えや一部取引だけの一致で合流と判定しない。別枝から同じ署名を再掲載した件数、直接合流した件数、認証仕事の支持先、受賞と予算の発行を分ける。

[試験手順と証跡](../devnet/testnet12-dag-parallel.md)に従い、2件は共通Anchor、4件は複数モデル、8件は並行負荷、16・32件は容量境界を検査する。自然当選し通常経路で送出した試行を集計し、各規模で受付・Final・実効合流・認証仕事利用・受賞と拘束額・EXEC_TX予算と消費・Court件数とbytes・実推論開始間隔を報告する。合流元のblockと実際の受理先を結び、別枝の取引を取り込んだだけでFinal合流に数えない。

同一入力の順序反転、重複、競合支払、競合Anchor、欠落履歴、容量不足、reorg・restart・IBDを含める。4台以上の同じ選択先端で順序root、状態、認証集合、権利の一回性を照合する。16・32件の境界では安全な容量拒否と全件処理成功を別に記す。既存義務や原期限を侵害すれば不合格。未観測、手動介入、強制当選、合成fixture、隔離時計を明示し、実測欠落を合格にしない。公開発効条件は維持する。

合流の測定では全親からSecurityParentの過去を引いたgroupを依存順と同順位hash順で検査し、受理0件のgroupを含める。平坦な受理TxID列だけで搬送元を断定しない。同じTxIDが複数groupにある場合はgroup別の受理証跡を要求し、特定できない場合は未実証。元署名で新しい選択親へ再搬送したFinalは、その再掲載を記録し、側枝から直接取り込んだFinalと区別する。

[RFC-0015の発行前成熟](0015-dag-blocks-and-settlement.md#最小検証gc2の発行前成熟と専用source)の適用時は、暫定Finalでの予約拘束、Court認証、後続の異なるAnchor数と仕事量、専用source、名目額・未発行額・実発行額を分ける。旧契約の貨幣拘束額へ実発行額を加算しない。認証や義務の観測窓が終了していない場合、合格実績へ含めない。

同じFinalの親切替では、旧ブロックと再掲載先の全署名済み取引、選択された子の受理順を各ノードから読む。ローカルに元取引が一部または全部残る場合も同じ一組だけを掲載する。署名だけが変わった同一TxID、別支出、支払元消尽、元期限切れでは再掲載を認めない。観測区間の末尾で子の受理が未確定の場合は保留する。旧ブロックが以前の選択枝だったことは、当時の選択記録で別途確認する。

同一EXECで同時に推論するJobの開始差と、後継EXECへの移行時間を区別する。前者は同一ホスト・同一bootの単調時計で、成功した推論の開始以上・終了未満の区間が重なる異なる予約数と重複時間を記録する。再試行を新規の予約に数えない。後者は同一Minerで各EXECの最初の推論開始を使い、元の選択履歴で後継関係と完全性を検査する。1つのEXECだけでは後継への実推論開始間隔は未測定。別枝への切替や欠測から次の周期を推定しない。

混雑試験では3取引一組のFinalの合計がMass上限に達する前後、支払上限不足、既存の一部予約からの再開、通常送金との競合を確認する。先行CourtとFinalの搬送候補が同じ位置を消費する場合、両方を同時に収録できると仮定しない。過去のヘッダー時刻・Massを用いた容量計算と実際に受理した当選数を分ける。

同じ周期に複数leaseを投入し、他の所有者、未割当Job、支払完了済みのJobが通常Minerの処理順を占有しないことを調べる。全lease合計の件数と各leaseの内訳を同じ選択先端で確認する。2・4・8・16・32件の各規模について、契約上限を超える場合、既存利用分を引くと不足する場合、件数上は収まる場合を区別し、後者でもMass、検証量、原期限を照合する。

受賞報告の保存時点までのMinerのイベント列を元ファイルの長さ・連番・SHA-256で照合する。停止時に追記分を含めても、同じMinerと起動時計、別々のEXEC、各予約の最初の推論開始と実測間隔が一致することを確認する。計測の成功から受賞・報酬拘束・独立性を推定しない。

<a id="tb1-recovery-tests"></a>
## TB1の世代交代・自律復旧・署名済み取引の受入試験（2026-12-20 構造採択・公開未発効）

**DESIGN_ACCEPTED_NOT_ACTIVATED**。[RFC-0006 §9.2–9.3](0006-tb1-randomness-and-release.md#tb1-generation-clock)と[RFC-0019 §5.1](0019-clients-rpc-and-diagnostics.md#signed-action-recovery)を対象とする。試験前に契約版、時計、定足数、探索上限、容量・費用、再送条件、期待する停止理由を固定する。

| 試験 | 合格条件 |
|---|---|
| 時計のずれ | DAA据置、Blue位置の飛び越し、同一先端での仮想親変更、合流、専用枠競合、各期限の直前・一致・直後を再生する。端末時計や到着順を変えても同じ認証状態から同じ日程または同じ不成立理由を得る |
| 世代交代 | 初代から第6世代まで起点を途中で選び直さず、ROLE選出、鍵登録、前任認証、開始、EXEC・PANELの実受理を追う。前任満了と後継開始が同時でも二重起動しない。定足数不足、遅延、予約不足では該当する新規受付を停止する |
| 初回復旧と再起動 | 通常初回、旧計画失効、復旧と通常後継の競合、復旧権の再使用、全台再起動、pruned IBDを区別する。二重適用、再抽選、曝露済み材料の再使用がなく、欠落時は該当役務を停止する |
| 取引の障害注入 | 署名意図保存直後、署名直後、送信記録保存直後、引渡し後の応答消失、部分収録、受理後の再編を再現する。同じIDで署名が異なる場合も検出し、旧経路との並行送信、二重支出・発行・決済、再起動による予算復活を認めない |
| 公開Testnet12 | 4台で同じ選択点、世代、割当、用途別の受理位置、予約残高、状態rootを照合する。同じ有償JobとClaimについて推論、G14の完全再実行と承認、資料供給・異議期間・Courtの条件、Finalまでを記録する。自然受賞、成熟、決済、後継Jobは個別に判定する |

履歴反復は開始位置ごとの不成立理由を比較する試算に限る。[配賦とTB1候補の観測記録](../evidence/palw/testnet12-fence-30835-rc1/smol-assignment-tb1-744.json)の値を既定定数にしない。未署名照会、Heartbeat進行、ローカル再生を公開実証に数えない。

**公開Testnet12の初回公開（2026-12-25 改訂）。** 公開Testnet12で、最初の有償Claimを生成者以外の正規選出1席が完全再実行して承認し、公開4台で同一Claimの正規Finalが一致した時点で公開完了とする。 [S6](../maintenance/testnet12-final-sessions.md#first-public-final)で選択枝と元契約を照合し、その場で記録する。後続Jobや受賞・決済は公開後に検証する。Mainnetおよび個別機能の発効条件は維持する。

**初回Finalの検証順。** [初回有償Jobの独立進行と再検証](#first-job-final)に従い、隔離開発では、上場直後にRFC-0012 §3.5の専用額を確認し、正規の役務・資金・検証容量を確保できる最初の受付窓で1件目を優先する。通常配賦への振替、2件目の受理、後継世代への移行を初回Finalの追加条件にしない。共同Ready、受付時の署名・原期限、選出席の完全再実行、資料供給、異議およびCourtの条件は維持する。役務専用の収録位置と競合したときはその位置を保護し、契約内で次の適格な位置を使う。

同一ClaimのEXEC・Original・PANEL・G14・Finalを追跡し、最後の取引群を受理した選択子で証跡を保存する。収録だけでは合格としない。後続Jobが先に完了した場合はJobと世代を区別する。再編時には選択枝で再照合し、孤立した記録を現行のFinalに数えない。隔離の初回受理、継続運転、公開初回復旧の適格性、公開4台のFinalは独立判定とする。

構造採択後も、公開条件の確定前に実履歴別の全シフト、実際の予約と競合を照合する。通常のHolder・remoteを通る隔離台帳で最低6世代の連続無人運転、全台再起動・再編・DB復元・IBD、資産保存と二重払い防止を検査する。署名条件と公開定数の採択、4席の自動設定・費用委任・資料保管、必須検査の完了までは一回限りの公開初回復旧を署名しない。独立Fenceは正規selected DAA＋100を原則として計画し、事前に定数として固定しない。合意変更は隔離試験、旧履歴再生、DB復元、資産保護とTestnet実証を経て、採択した版付きFenceから新規対象に限定する。既存の署名・原期限・未決義務は元契約で処理する。合意結果を変えないローカル記録・診断の変更は別に検証する。

<a id="tb1-succession"></a>
### TB1の条件付き交代と独立復旧の受入条件（2026-12-30 設計採択・未発効）

[§4.1](0006-tb1-randomness-and-release.md#role-candidate-intent)・[§9.7](0006-tb1-randomness-and-release.md#conditional-handover)・[§9.8](0006-tb1-randomness-and-release.md#independent-recovery)を既存の無人継続試験に追加する。故障注入は隔離網で行う。候補を固定し、正規workerと合意検査を通す。初期設定後に運転者が日程・席・署名原本を作り直した試行、再ビルド・追加Fenceで救済した試行は無人合格にしない。

| 条件 | 期待する結果 |
|---|---|
| 就任前検査 | 期限直前・同値・直後の同意、撤回、鍵の不一致、operator重複、同一担保や支払入力の競合を比較する。全ノードが同じ集合と順位を導き、独立ROLE間で資料を流用しない |
| 欠員0・1・複数・全4席 | 同時欠員、遅着、順序逆転、予備の失効と枯渇を再現する。十分な予備があれば規定順で4席だけが成立する。足りなければ未成立。確定後の交代・再抽選・代理署名はゼロ |
| 前任3/4 | 条件付き計画受理後の前任全停止で、本人登録が揃えば同じ計画を一度だけ開始する。2署名、重複票、別の順位・条件・世代への署名、4登録未満を拒否する |
| 通常権限が尽きた場合 | 前任の計画未成立、4登録未成立、認証後の期限切れを別々に試す。通常開始可能な間は独立復旧を拒否する。全経路終端後、有効な独立順位と新規同意から一度だけ復旧し、新しいROLE、通常4席の開始、有償Job、同一ClaimのG14・Finalまで確認する |
| 復旧根拠も失った場合 | 順位なし、期限切れ、担保不足、署名不能、安定性不足、復旧委員の越権を拒否する。旧債務を保持し、停止を復旧成功に算入しない |
| 分岐・障害・旧版 | 同じ計画から登録結果の異なる枝、通常開始と独立復旧の競合、署名・消費の前後での異常終了、両IBDを再現する。4台で確定席、消費、予約、残債とrootが一致し、相反署名・二重起動・二重支出がない。旧T12の完全一致点、原期限と一回権を再生する |

全試験でモデルBFTと開発者による代行を禁止する。BFT全席停止時の正例、検閲・選択的辞退・共通障害・候補集中の影響、PALW停止時の実搬送と安定条件を記録する。旧新混在可否、規則ID、DB互換性、資源上限、移行・復元を検証し、網別の発効判断を分離する。

<a id="reward-allocation-tests"></a>
## 低活動時の決済と初回配賦の受入試験（Mainnet初回必須・未発効）

[RFC-0015](0015-dag-blocks-and-settlement.md#low-activity-settlement)と[RFC-0012](0012-bonds-budgets-and-slashing.md#initial-allocation)の試験を旧二時計・新契約・利用者エスクローの適用範囲ごとに分ける。

| 条件 | 合格条件 |
|---|---|
| 最後の受賞後にHeartbeatだけが進む | 成熟・支払いなし。探索途中と認証不足を区別し、無関係な解除可能分を滞留させない。旧時計に新規Finalを加算しない。 |
| 残り1件の適格認証を独立原資の後続Jobで補う | 発注直後の停止・送信応答消失でも支出は一回。認証後もfrontier直前・係争中は拘束し、全条件成立後に一回だけ決済する。 |
| 旧版の生成経路廃止、役務離脱、予算枯渇 | 不足理由と再開条件を照合し、自動増額・無限発注・別版流用なし。未解消の債務は未決と報告する。 |
| 初回境界の直前・当該位置・直後 | T12の7モデルについて認可・原資種別・重み・拘束額・受付可否を比較する。単独配賦、複数同時、部分成立、第三者の先行、保留配賦の置換を試す。 |
| 期首と整数境界 | 累積0、重み比3対1、累積11、拘束各1なら残量は期首に両方0、累積11で7と1。後者の要求2は累積12で初めて枠を満たす。ゼロ重み、上限超過、旧予約、エスクローを別々に検査する。 |
| 受賞・配賦・成熟・出力をまたぐ再編、再起動、Pruned IBD | 同一選択位置で4台の状態root、時計、期別予約、成熟証跡、支払先・額、支出済み入力を照合する。旧枝の発注を再送する前に元取引を確認する。 |

通常workerの変更と合意変更を分ける。合意変更は原契約互換、資産保存、公開Testnetでの実証と採択を経て対象版のFenceで有効化する。隔離試験の成功を公開完了に含めない。

## Mainnet初回公開条件（2026-12-20）

[初回公開計画](../maintenance/mainnet-initial-1220.md)の5項目を必須とする。初回配賦保護、最後の有償Job以後も独立原資と正規認証で再開できる報酬成熟・拘束回復、通常Account／EVMのFalcon-padded-512固定、上場時15分×40回のオークションと10合意時間後の連続注文板、確定・成熟Burnに連動するMDC-24を対象とする。[MDC-24の経済条件](0016-position-market-and-rewards.md#mdc24-mainnet-v4)と[40/60の発効点](0017-model-stop-and-retirement.md#finder40-mainnet-v4)はMainnet P2 v4に固定した。Hの直前、ちょうど、飛越、切替後の旧契約回収、復元、reorg、Pruned IBDを照合する。移行元の選択親・履歴・責任方針の不一致を拒否する。経済試算の残課題、公開実証、移行履歴の承認、公開操作は別判定とする。

既存債務は引継ぎ対象を明示する。旧認証が作れない引継ぎ債務は版付き移行の実証が必須。Testnet固有債務は別台帳で追跡する。RFC-0018の信頼起点認証、Pruned／Archival同期、旧DB復元、再編一致を同じ候補で試験する。MODEL_RULE_UPDATEとGenesisから全Workを再実行する同期は将来候補。設計採択、実装、公開Testnetの4台実証、Mainnet発効を別判定とする。

上場時と連続売買の両段階で[RFC-0016 §11.6](../rfc/0016-position-market-and-rewards.md#batch-performance)の8項目すべてを初回必須とする。同一機材・入力で事前基準を満たし、4台の復元一致を実証するまで発効しない。

<a id="first-job-final"></a>
## 初回有償Jobの独立進行と再検証（2026-12-25・P0・Mainnet初回必須）

モデルの正規認可と所定の発効を経て、原資、担保、役務、検証容量が揃った最初の有償Jobを対象とする。初回の成功条件は同一Job・同一Claimの正規G14完全再実行、承認と選択枝上のFinal受理。後続Job、委員交代回数、自然受賞、成熟、決済を開始・完了の条件に加えない。これらの継続試験、未決義務の履行、公開反証・Courtはそれぞれの契約に従う。

| 必須条件 | 実行規則と反証試験 |
|---|---|
| 1. 版付き実行設定を一元化 | network、genesis、ソースと実行物、manifest、合意設定・日程、時計起点、接続先、モデル、Job、権限・予算を承認前に固定する。起動後の補完、版の推測、混在を拒否する。 |
| 2. 初回と通常の処理を共通化 | 実際の受付契約から初代の直接起動、初回復旧または通常の担当を解決し、同じJob生成・検査・監督・受理処理へ渡す。前任の有無と発効条件は契約別に照合する。 |
| 3. workerを事前起動して検査 | 署名・送信の権限を持たない検査モードで実バイナリの読取、接続設定と各役務の入力処理を試す。受付後に決まる値は実値で再検査し、失敗時は稼働権限を渡さない。 |
| 4. Jobごとに独立して進める | 単独で予約可能なJobは1件で完結する。別Jobの入力、nonce、見積、担当、署名、受理、交代を要求しない。後続の未使用原資を流用しない。 |
| 5. 事前検査を前倒しする | 既知の不足は会期開始前、台帳依存項目は選択親で検出する。権限・原資・担保・共有要求数・検証・保管・搬送の予約を一括で確定する。一部だけ確保できたときは新規予約を取り消し、既存義務を維持する。 |
| 6. 実受理で遷移する | Joint Ready、EXEC、Original、PANEL、G14、Finalの各依存を正規の受理記録で解決する。候補生成や収録だけで進めない。対象確定後の独立した乱数公開、原期限、G14選出・完全再実行、係争条件を維持する。 |
| 7. 状態保存と復旧を分離する | 選択枝、担当、実行設定、資金・署名記録、受付契約、受理親子と残義務を段階別に保存する。再検査は保存点から読取専用で開始できる。稼働再開には正規台帳との再照合、旧実行主体の失効、署名・予約の一意性を別途確認する。 |
| 8. 障害を局所化する | 個別の入力不足・係争は該当Jobと依存処理に限定する。共通の選択枝、原資の所有、閾値、履歴の整合が不明なら共有範囲を停止する。再編時は孤立した受理を破棄し、二重署名・再送・再抽選・予算復活を防ぐ。 |

**受入試験**　新規Jobを1件だけ用意し、2件目の状態を照会すると失敗する環境で、生成者を除く正規選出1席による完全再実行と承認を確認する。Final収録時、正規受理時、再起動時、再編後を区別し、公開Testnet12では4台で同一Claim、受理ブロックと状態を照合する。モデル管理BFTの追加投票を待たない。別の試験で、同時に投入した2件のうち片方だけに原資が不足する場合、役務停止、履歴欠損を検証する。単独成功で連続運転を認定しない。

**再検査の範囲**　開発中は毎回Genesisから再実行する必要はない。Joint Readyと各工程の受理時に保存点を作成し、そのハッシュを独立に記録する。例としてG14処理のみを変更した場合、同一ClaimのPANEL受理までの履歴と当時の実行設定を照合し、G14の完全再実行から検査を再開する。一般に、変更された入力の最初の依存箇所から再検査する。設定・合意・履歴が非互換なら、互換な直前の保存点または必要な範囲の再同期に戻る。診断結果に署名権限は付かない。最終候補ではクリーンな起動からの通し実証も残す。既存契約の期限、乱数ラウンド、履歴の意味を変更しない。

<a id="tb1-direct-round"></a>
## TB1の第n回を先行回なしで検証する（2026-12-25、隔離検証案）

[RFC-0006の継続型ラウンド](0006-tb1-randomness-and-release.md#independent-rounds)では以下の結果を別々に保存する。実行コストの目標は番号nに対して一定で、固定した席数と当該回の証拠量に依存する。先行回待ちは0、署名処理や実ノードでの合意時間は実測する。

| 検査 | 入口と判定 |
|---|---|
| 単一回 | [tb1-direct-round](../../consensus/core/examples/tb1-direct-round.rs)に通番のみを渡す。時刻を進めず直接参照を作り、用途別の新規VSS、Ready、freeze署名、公開署名、復元を実行する。異なる3席の全組合せが4席と同じseedを返し、2席、重複、改変、異なる用途・通番・freezeを拒む。証明書の形式と復元結果を照合する。 |
| 隣接回の障害 | 同じ委員の第102回で公開2席に制限し証明書未成立、第103回の別対象は新規材料で成立。102の遅着を103で拒否する。102の対象を移さない。 |
| 保存履歴 | A 初代の直接起動または初回復旧、B 資金確定、C Ready、D Job受理、E Claim受理、F G14承認、G Final、H 決済・交代で取得する。各点に版、バイナリdigest、genesis、選択親・受理子・root、契約・任期、目的・通番、原期限、凍結対象、責任、開会点と原資確定点の両方、未消費入力と予約、署名・曝露記録への参照を束縛する。検証済み起点から必要差分だけを読み取り専用再生する。欠落・矛盾や互換性を失った変更では前の検証済み起点に戻す。鍵や未公開材料をfixtureにせず、既署名状態から再署名・送信しない。 |
| 台帳とネットワーク | 同一選択点で全席の割当、原資とrootを照合。停止をVSS交換前・Ready後・公開途中で分け、Blue飛越・DAA停滞・収録遅延・再編・再起動・IBD・全席失効・後継遅延を注入する。無関係なJobの進行、同一Jobの再抽選なし、既存債務保全、枠の重複なしを確認する。保護枠と実負荷、失敗率、最長待ち、再開時間を記録する。 |
| 統合候補 | 固定候補でGenesisから実Job、Claim、G14、Final、受賞・決済、後継Job、委員交代を通す。無人合格に途中介入・複数会期の合算を含めない。公開実績は別の実測が必要。 |

単一回の例は合成の4席を一プロセスに置き、正常な私信交換と人工の選択点を使う。実台帳の正当性、長期侵害への耐性、預けた全資源の正規受理、分散運用での秘匿性・偏りや失効時の復旧を保証しない。A〜Hの取得と通常workerへの接続は別の実装課題である。

<a id="palw-network-parity"></a>
### Devnet・Testnet・MainnetのPALW共通化と同値検査（P0・Mainnet初回必須）

[設計原則](../PRINCIPLES.md#palw-network-parity)に基づき、以下の7項目を全て要求する。[自律運転の7項目](#palw-liveness)も引き続き適用する。ここで定めるのは受入条件であり、共通経路の実装完了、3網の同値実証、公開発効はいずれも未確認。

| 必須項目 | 合格に必要な確認 |
|---|---|
| 1. PALW合意処理を共通化 | 3網でTB1、Job、Ticket、Claim、G14、Court、Final、受賞・決済、再編・復元が同じ契約別の処理を通る。通常workerから合意受付、保存、再読込まで呼出先を照合する。 |
| 2. Devnet専用の業務ロジックを廃止 | 隔離用の準備、負荷生成、時計、観測を業務処理から分離する。試験専用の受付、強制当選、代行署名、直接の台帳更新を通さない。旧契約を再生する処理は保つ。 |
| 3. 同一配布バイナリを起動設定で切替 | [網固有の設定](0001-principles-and-governance.md#network-profile)で3網を選択する。同一配布対象内の実行物のSHA256一致、異なる網の設定混入の拒否、Fence前後の契約選択を確認する。 |
| 4. 公開履歴の進行を隔離Devnetで再現 | 下記の公開区間と隔離区間を選択親子ごとに照合する。Blueが毎辺1ずつ進む試験だけでは合格にしない。 |
| 5. 新規TB1の固定Blue依存を解消 | [実受理起点の新規版](0006-tb1-randomness-and-release.md#tb1-progress)で初回と後継の双方を検査する。T12のG1-316は採択済み・未発効の固有規則として別に検査する。 |
| 6. 公開版と同じ予約・収録処理で隔離検証 | [共通の処理](0014-exec-schedule-and-capacity.md#tb1-carrier-protection)で既存義務とROLEを保護し、同時需要、拒否、実収録、実受理と取消を追う。履歴上の空きの試算だけでは足りない。 |
| 7. 網間の状態遷移・会計を照合 | 下記の同値検査で成功、保留、拒否、期限切れ、再編、再起動、Pruned・Archival同期後の差分と残義務を比較する。 |

**進行の再現**　公開網の識別子、区間両端、選択親子列と入力のダイジェストを固定する。各辺のBlue増分、DAA増分、合意時刻の進み、合流と収録負荷を順に記録する。Blue飛越、DAA据置、複数辺の混雑を含む区間を用い、再編は観測した旧枝と新枝を区別する。隔離側は専用のgenesis・鍵・資金で、ブロックの生成と伝播、取引投入を通じて再現する。合意値の書換えを禁止する。実現した列を記録し、一致しなかった条件と未観測の条件を明記する。合成入力の回帰、公開履歴の読取再生、隔離実動の結果を分ける。

**同値の判定**　比較前に契約版、発効段階、合意パラメータ、初期残高・義務、入力順と進行条件を揃え、各網固有の主体・取引・受理点の対応を定める。各網で署名と参照関係を原本で検証する。同一網の同一履歴ではID・状態rootも一致させる。網間では識別子や署名のバイト一致を求めず、対応する入力ごとに次を照合する。

- 受理・保留・拒否の理由、担当の適格性、段階順、期限の判定、予約の所有者・残量、消費・解放回数、未決のCourt・資料保管義務。
- [受賞と決済](0015-dag-blocks-and-settlement.md)に伴う所有者・資産別の残高差、支出入力と生成出力、担保、手数料、報酬拘束、発行、burn、POSITION配分、決済frontier。[復元](0018-storage-pruning-and-ibd.md)後も整数の最小単位で一致し、重複計上がないこと。

網固有の乱数で自然当選や担当が異なる場合は、その条件ごとに同じ遷移を比較する。抽選結果を合わせる操作は禁止する。短窓と公開期間、異なる契約版などで前提が揃わない組は比較対象外の理由と未検証範囲を残し、同値合格に数えない。差異があれば最初に分岐した辺、入力、期待値と実測値を保存し、解消まで当該項目は不合格とする。

**証跡と権限**　各項目に固定コミット、実行物と設定のダイジェスト、適用規則、[段階別保存点](#tb1-stage-recheck)、試験結果を結び付ける。本検査では未発効の公開規則を隔離環境で検証し、公開台帳の参照は読取専用とする。初回Final、連続交代、公開初回復旧の資格、公開4台の同一ClaimのFinalを別々に判定する。検査結果から公開署名・送信・配備の許可や発効を導かない。

<a id="tb1-stage-recheck"></a>
## TB1の差分検査と保存点（2026-12-26、P0・Mainnet初回必須）

個別修正のたびにGenesisから全世代を回す手順を廃止する。初回Final、交代の継続性、公開初回復旧の適格性、公開4台のFinalを異なる結果として記録する。[初回の単独進行](#first-job-final)と[新規の時計](0006-tb1-randomness-and-release.md#tb1-progress)を次の単位で検査する。

| 変更の影響 | 最小の再検査 | 従前の結果の扱い |
|---|---|---|
| 記録、診断、表示 | 同じ入力で変更段階だけを再生し、受理結果と比較 | 変更のない通常経路を再運転しない |
| 初回Job、Original、PANEL、G14、Final | 直前の整合した保存点から対象段階を再現し、影響のある後続を再検査 | 再検査中の後続は未確認。交代回数を前提にしない |
| ROLE、引継ぎ | 対象交代の受理と次の準備、旧責任・予約を再生 | 初回の実績と別に記録する |
| 時計、共通予約、合意、署名対象、保存形式、対象不明 | 影響が及ぶ最初の起点まで戻り、旧履歴、失効、競合、再編・再起動・IBDも確認 | 互換性が示せない保存点を使わない。必要なら新規隔離Genesisで統合する |

共同Ready、EXEC、Original、PANEL、G14、Finalごとに収録親と実受理子のID、受理root、割当、判明済みのJob・Claim識別子、実行設定と入力ファイルのダイジェストを保存する。A〜Hの保全項目も各対象に適用する。未到達段階のファイルは要求しない。Blueは観測値と索引に限り、親子の隣接をBlue差1で推定しない。保存点のダイジェストは別管理し、異なる会期・枝・契約、履歴欠落、署名原本・入力の不一致を拒否する。再編前の記録は旧枝の診断に限る。再生は読取専用であり、署名・再送・資金再使用・稼働再開の権限を持たない。

合否を変える修正が揃った固定候補で、通常経路の統合試験を一括実施する。公開初回復旧前の連続6交代（初代から第7世代の受理・鍵登録と次の準備）、復元、資産保護等の要件は維持する。短い再生・別会期の継ぎ合わせを無人連続実証に含めない。公開初回Finalには公開4台の同じ有償Claimの選択受理、正規G14の完全再実行・承認と元契約の条件を照合する。

<a id="genesis-service"></a>
## 新規Genesisの直接起動と連続Finalの受入条件（2026-12-30 設計採択・未発効）

[起動規則](0006-tb1-randomness-and-release.md#genesis-service)・[事前検査と計測](0014-exec-schedule-and-capacity.md#genesis-service)・[判断理由](../adr/0020-devnet-activation-and-document-governance.md#genesis-service)を一組で適用する。既存Testnet12の発効点、初回権、登録窓、原期限と債務は維持する。新規Genesisに旧DB・残高・失効権を移さない。旧マニフェストの番号に直接起動の意味を追加しない。

| 対象 | 同一候補で保存する証跡と判定 |
|---|---|
| 初代の開始 | 8台が同一の構成、4登録、支払権限、予約、開始子、状態rootに一致する。旧復旧期限を待たず開始できることを示す。登録不足、別Genesis、鍵差替え、資金不足、二重開始、旧復旧の併用を拒否し、再編・再起動・両IBDで再照合する |
| 独立回 | 初代で異なる2組以上を準備する。初回の有償Finalを選択確認した後に、同じ委員会の別の適格な組で第2Jobを新規受理する。異なるJob・Claim・凍結・公開原本を保存し、各々のG14完全再実行とFinalを同じ8台で照合する。事前予約だけの案件、同じClaimの再送は後続に数えない。この順序は連続実証の条件であり、独立Jobの並列受付を制限しない |
| 交代 | 初代の2件と分けて、同じ会期で通常の6交代と第7世代の準備を実測する。独立復旧専用の委員会や準備だけの席を通常世代に数えない。[追加6群](#tb1-succession)の保全停止と復旧成功を分ける |
| 会計 | 各Jobの資金源、配賦の適用版・発効、予約・消費を照合する。自然受賞、成熟、実決済、再投資、後続Jobの選択受理はそれぞれ判定する。独立原資による連続Finalを報酬再投資の実績としない |

**二つの時計の開始と終了。** [隔離試験](#devnet-12h)では準備上限内で市場の基準点と観測者を揃え、無人運転開始時の単調時計と同じ選択履歴のRateClock・周期番号を保存する。準備開始からの原本を残し、起動手順を計測外に移さない。再起動・再開でも運転開始点や上限を更新しない。開始から上限到達時までの共通原本でC05とD05を並行判定する。満了時の観測点を記録して新規処理を止める。市場の起点が遅れた場合に準備時間を足さず、欠測、巻戻し、未到達の周期を補間しない。実時間12時間で市場12合意時間・360周期を満たせない場合はD05を未達とし、延長や時計倍率の変更で補わない。

**発効前に確定する事項。** 初代構成の認証根拠、規則ID、マニフェストと署名形式、網別の起動条件、任期・窓、資源上限、障害仮定、復元互換性を固定する。旧版の初回復旧試験は残し、直接起動だけで旧手順に合格を付けない。隔離専用の権限を使わず、3網の共通実装と各網の設定差を照合する。全46行と追加6群の個別証跡を確認後も、Testnet12.1のGenesis、Mainnet公開、配備、署名・支出、発効は網別に判断する。

<a id="tb1-control-carriage"></a>
## 新規GenesisのTB1専用搬送の受入条件（2026-12-30 正式採択・未発効）

[権限と交代](0006-tb1-randomness-and-release.md#tb1-control-carriage)と[選択・時計・容量](0014-exec-schedule-and-capacity.md#tb1-control-carriage)を[3網共通の通常経路](#palw-network-parity)で実装する。[判断理由](../adr/0020-devnet-activation-and-document-governance.md#tb1-control-carriage)を参照する。次の検査を[初代の受入条件](#genesis-service)に追加する。

| 段階 | 合格に必要な証跡 |
|---|---|
| 候補固定 | 新しい規則ID、Genesisへの拘束、署名対象と形式、担当順・予備・障害仮定、枠の時刻検証と親停止時の進行根拠、選択条件、予算、保存・復元形式を固定。未知の組合せと旧版への後付けを拒否。旧契約の再生結果が一致 |
| 起動前の供給検査 | 通常搬送のみの不足を記録。新規Genesisから初回登録、開始、最初のLease、両Joint Ready、初回と後続Jobの各窓まで、実際の生成資格、必要原本、安定確認と選択受理子を順に再計算。空搬送、未確定当選、計画上の自己申告を供給から除外 |
| 通常速度での比較 | 1秒・2秒の各候補で伝播、署名・検証、最大連続欠落、位置別の余裕、実費、既存Court・市場との同時負荷を測定。候補を混ぜず、採用する単一候補で[同一会期の基準](#devnet-12h)を満たす。両方不合格なら公開間隔を未確定のまま保つ |
| 連続Final | 同じ8台で、原本ID、親子・状態root、選択辺、Blue、DAA、確認Work、合意時計と単調実時間を別々に保存。各Jobの凍結、安定、Share、証明書、Claim、適用契約の完全再実行と承認、Finalが一致。初回Final後に同一任期で別のJobを新規受理し、別の独立回で再度Final |
| 交代と停止 | 主担当停止、予備引継ぎ、同時欠員、通信遅延、原資・容量・予算消尽、全失効を検査。資格外・空・二重予約・相反署名・期限外・消費済み原本の再使用を拒否。根拠が残れば自動再開し、失えば安全停止 |
| 互換性と復元 | 再編、署名直後の再起動、Archival再生、Pruned IBDで担当、消費、予約、費用、未決責任、原期限を照合。署名と秘密曝露の記録を保持し、履歴欠落中は依存処理を保留。復元後の二重支払い・再抽選を拒否 |
| 選択と経済の独立性 | 同じ正規Workと時刻条件で専用搬送の有無・件数を変え、競合枝の優先順位、GC2の親、Blue・DAAの算出と各期限への影響、難易度、発行、報酬成熟を比較する。搬送だけで確認・確定・発効・経済期限を進めたり遅らせたりできる候補は不合格 |

**発効境界。** 設計の採択で生成権は発生しない。新規契約に専用搬送を明示した版だけを対象とし、従来のマニフェスト番号や署名の意味を変えない。実時間短縮、合意時刻の加速、確認要件の緩和、Devnet限定の選択例外を禁止する。必要な位置が正規の選択履歴で成立することを示せない間は供給検査を解除しない。フォーク選択、経済安全性、時計と復元の独立審査を公開前に必須とする。試験合格、独立審査、網別のGenesis・公開値・配備・発効承認を別々に記録する。

<a id="tb1-capacity"></a>
## 新規Genesisの容量配分と市場原本の受入検査（2026-12-31 設計採択・未発効）

[初期権限](0006-tb1-randomness-and-release.md#tb1-capacity)・[選択辺別配分](0014-exec-schedule-and-capacity.md#tb1-capacity)・[同時上場](0016-position-market-and-rewards.md#tb1-capacity)・[保管契約](0018-storage-pruning-and-ibd.md#tb1-capacity)を[専用搬送の検査](#tb1-control-carriage)に追加する。[判断理由](../adr/0020-devnet-activation-and-document-governance.md#tb1-capacity)を参照する。

| 検査対象 | 必須の比較・拒否条件 |
|---|---|
| 版境界 | 新規Genesisの設定に配分版、時計、担当順、予約と保持の上限、履歴形式を結合する。市場有効時は市場側と保管側の両契約を必須とする。既存W11の固定分割は1秒・2秒とも元の不足を再現する。未知版、片側のみの切替、旧署名の転用を拒否する |
| 選択位置 | 登録・開始・Lease・公開を分離できる例と、先行条件、時計のずれ、欠員・再送により重なる例を対にする。前段の受理子欠落、同一位置の二重予約、同一原資の競合、Court保護分の侵食を拒否する。全軸の上限直前・一致・1単位超過と桁あふれを検査する |
| 上場と保持 | 市場規則未選択、選択済みで開設0、1・2・3・6市場同時開設、設定最大と超過、追加上場、旧新Lease重複、第40回終了直後のレーン再利用を比較する。上場数を有償モデル数から推定しない。未選択の結果を市場有効時の合格に使わない |
| 原本 | 同一義務の再読、異なる署名・期限・境界、実複製、保管者交代、未決Court、消失・不一致、最後の参照の解放を検査する。上限超過・保管不能時は新規分のみを保留し、未決原本を保持する |
| 再現性 | 生成前の見積もり、署名直前、通常の受付と選択、再編、再起動、Pruned・Archival同期後で、同一履歴の各軸の残量、原本ID、権限、支払、解放、状態rootを照合する。復元後の二重予約・二重支払を拒否する |

**旧W11との比較用の固定例。** Computeの全枠100,000に対し、登録66,834を外側に確保すると内側は最大33,166、Leaseと公開に必要な下限は56,019＋38,673＝94,692。Transientの全枠260,000では登録224,496を引いた35,504に対し、181,236＋111,852＝293,088が必要となる。この固定分割は両軸で拒否する。新版では同じ上限で各位置の全負荷を再計算する。TransientのLeaseと公開が同一位置に重なる例は引き続き拒否する。

市場の比較例は市場規則を選択した場合に限る。旧形式で初回の独立乱数1組を P＝1,223,392バイトとし、同時上場 n 市場の原本を含む下限は P＋n×39×(5×P＋9×65,536) バイトとなる。1市場で262,787,968バイトを要し、従来の段階枠9,437,184バイトには収まらない。新版では原本の保管先別内訳、役務側に残る参照と保持量、全体の同時使用量を照合する。この例に含まれない索引、後続回、履歴、複製等の費用を省略しない。

起動判定はネイティブの規則・選択状態・署名対象の実需要から導く。計画の仮定、候補間隔だけの変更、単純な最大値への置換、上限緩和、原本の早期削除で不足を解除しない。1秒・2秒の各候補で通常経路の成立を個別に検査し、[同一会期の検証](#devnet-12h)と市場の保存・再生測定を維持する。容量検査の通過と連続Final、自然受賞、決済、公開発効はそれぞれ別に判定する。

<a id="devnet-12h"></a>

## 2026-12-30　新規Genesisに先立つ隔離試験の時計

2026-12-30のユーザー決定を新規の隔離Devnet会期に適用する。準備は最大3,000秒。同一固定候補・同一会期の8台で[5統合試験](../devnet/verification-46.md)を並行し、全46項目とTB1追加6群を個別に判定する。全6有償モデルで準備後の実時間12時間（43,200秒）と、MDC-24の市場12合意時間（120秒×360周期）を別々に実測する。運転枠の満了時に未達なら停止し、理由と再開条件を残す。旧台帳の24時間・7日間の判定を遡及変更しない。12時間を7日間の実績に換算しない。手動介入、時計倍率の変更、会期の継ぎ足しで合格させない。公開網での独立実証は引き続き別判定とする。

| 対象 | 判定条件 |
|---|---|
| MDC-24 | 基礎枠・予約上限・実発行上限は7合意日。Creditは次周期から24合意時間（720周期） |
| Court・Panel・最小GC2 | 事後申立は対象契約の約6時間、旧Panel拘束は対象契約の6時間、最小GC2公開反証は6合意時間。各起点は原契約に従う |
| TB1・上場 | 6交代と第7世代の準備。上場は15合意分×40回の計10合意時間 |
| PALW・Heartbeat | 採掘開始周期600秒、自然当選の平均目標600秒、Heartbeat復旧基準120秒。DAAへの固定換算をしない |
| 報酬・責任・保管 | 成熟は後続Work・確認深度、最大責任は契約別の終端、PruningとGCは複数周期の復元まで。7日経過で打ち切らない |

配分は[RFC-0012](0012-bonds-budgets-and-slashing.md)のV4をGenesisの合意設定に固定する。新規隔離会期のマニフェストは `MSKPDW01`〜`MSKPDW09` で、末尾番号は従前と同じ日程を表す。元の識別子と全バイトのダイジェストをGenesisに結合する。既存 `MSKPDV` の試験履歴と新規契約を区別し、旧試験の再開で配分を変更しない。

## T13の条件付きUTXOとの接続（2026-12-29 設計採択・未発効）

[共通精算規則](0012-bonds-budgets-and-slashing.md#t13-conditional-utxo)を適用する。T13新規Genesisで明示した新規契約を対象とし、旧網の移行を要件にしない。3網で同じ通常処理を用いる。隔離会期の全46項目に、同一原資の競合、部分履行後の交代・終端、二重返金拒否、既払後の再支出、再編・再起動・両IBD後の出力集合と残責任の一致を含める。公開承認は別判定とする。

## T13のnative市場の受入条件（2026-12-29 設計採択・未発効）

[RFC-0016 §11.9](0016-position-market-and-rewards.md#t13-native-market)を適用する。全46項目のうちD01〜D04・D10・D11に、EVM利用者鍵・EVM RPC・Gas残高・bridge操作なしでの上場板寄せ、連続売買、部分約定、残量取消、返金、売主のnative受領と再注文を含める。通常の合意検査を維持し、注文由来のEVM処理や外部振替が不要なことを照合する。B08・B13・C06で同一入力の競合、撤回、再起動と両IBD後の板・拘束額・未払・実出力の一致を確認する。D07などの独立したEVM検証と公開条件は省略しない。

## T13の直接付与と認可の受入条件（2026-12-29 設計採択・未発効）

[RFC-0016 §5.1](0016-position-market-and-rewards.md#t13-wallet-award)と[RFC-0001の市場認可](0001-principles-and-governance.md#t13-native-market-auth)を同じ固定候補で確認する。全46項目のC01・C03・C04・C07で未成熟、責任保留、購入不成立・失権時の無付与と、成立時の正味増分・LP・原資を突合する。B08・B13・C06で再送、撤回、再適用と両IBD後の旧新残高を検査する。D02・D03・D07・D10・D11で、Falcon未登録のnative受取人が中間TransferなしでML-DSA-87の通常売り注文を出せることを確認する。手数料入力不足と署名者違いを拒否し、通常Account／EVM・独立復旧の既存試験も維持する。

<a id="finite-paid-carriage"></a>
### 有限な有償搬送権の受入条件（2027-01-01 設計採択・未発効）

[権限](0006-tb1-randomness-and-release.md#finite-paid-carriage)と[供給・予約](0014-exec-schedule-and-capacity.md#finite-paid-carriage)を併せて検査する。[判断理由](../adr/0020-devnet-activation-and-document-governance.md#finite-paid-carriage)。

- 別版と旧版の相互混用、権限の後付け、支払・署名不足、同一枠・原本の競合、活動なし、既存Court優先、最終枠の境界を同じ受付で検査する。市場ありは専用保管の実受領まで旧保持を残す。
- 最終登録からStart親までの実選択辺、Blue、DAAの各不足と成立を検査する。Original発行と支払受理の両端と1 ms超過、受理子欠落、親交代、再編、再起動、Pruned/Archival IBDで同じ資産・署名・期限と消費状態を確認する。
- Genesisの版や枠数だけでは起動を許可しない。親での実予約、通常署名・支払、連続する別の有償Jobの実測、全46項目とTB1追加6群を従来どおり要求する。自然当選は別判定。実走・独立審査・公開承認のいずれも設計採択で代替しない。

### 新規隔離Genesisでの準備と運転の境界（2027-01-02 ユーザー承認）

`devnet-1` の新規 `MSKPDW14` だけで、同一所有者の原資の事前分割と発効工程の集約を許可する。
[起動日程](../maintenance/t13-recovery-calendar.md)の4所有者・各2出力、full DAA 9、open DAA 10、
認証登録v2・予約制御v6に限定する。既存の発効、受理済み契約、総額、署名権限、費目別上限、
通常Heartbeatと合意時計は維持する。事前分割は発行や当選の権利を追加しない。

準備開始から3,000秒未満に、選択された市場基準点と8観測者が確定した場合に限り、
自動登録と共同Ready待ちを無人運転時間に含める。市場原本と8観測者を運転開始記録に固定する。
再開・Ready・初回Jobで原期限を変更しない。短時間試験は準備込み7,200秒、
長時間試験は運転最大43,200秒。市場360周期と無人連続実時間は独立判定する。
公開有効化、QF1、既存Genesisには適用しない。

### Testnet12.1以降の市場受入（2027-01-02）

[新Genesis](0016-position-market-and-rewards.md#native-only-genesis)で全46行を維持する。D群では一つの通常送金アドレスで買付、部分約定、取消、再注文、売却、返金、移転、委任、報酬受領を実行し、再編・両IBDで照合する。EVMを含む旧契約は互換回帰に限定し、新Genesisでは再有効化、EVM入金ロック、RPC・リレー・請求を拒否することを確認する。D07のnative認可と資産保護は省略しない。
