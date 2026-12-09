# RFC-0020 — ローカルdevnet・公開条件・移行

- 文書日付：2026-11-30（Asia/Tokyo）
- 文書区分：**DESIGN_SPECIFICATION**。採択済みの規則を統合する。提案に限る部分は該当節で明示する。
- 判断理由：[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)
- 規範入口：[設計原則](../PRINCIPLES.md)／[RFC一覧](README.md)
- 本文は実装の設計を定める。実装・実測・公開有効化の完了を示すものではない。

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

対象はRFC-0002の実行契約と運用者責任、RFC-0007のMODEL_RULE_UPDATE、RFC-0012の個別責任である。以下は実装時の合格条件であり、表を設けたことを実行済みの証拠にしない。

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

## 11. 新規契約から廃止する経路と旧契約の完結

新規受付の規則は対象networkの発効境界と契約世代で決める。下表の番号は整理候補の照合用である。表は実装を削除する際の規範であり、削除済みファイルの一覧や公開網での利用実績を示すものではない。

| 番号 | 対象 | 統合後の規則 |
|---|---|---|
| 01 | MAD2 authority欠落時のActive fallback | 新規Attempt・モデル別配分ではRFC-0007の有効な採用recordを検査する。明示したgenesis登録は固定artifactと照合する。既存classのActive表示だけで新規採掘を許可しない。旧fallbackを読む範囲は明示した境界前の履歴に限る。 |
| 02 | DNS/BFTのconfirmed anchor・reorg判定 | **現状維持で統合する。** RFC-0015 §1に従い、有効なprofileの検査と評価順、退役境界、既存履歴を保全する。今回の廃止対象から除外する。 |
| 03 | 所有者によるmodel lineの単独Retired化 | 新規の停止・解除・恒久廃止はRFC-0017の権限と事件手続に従う。所有者だけの旧writerによる採掘停止・市場閉鎖を新規経路から外す。 |
| 04 | compact V4 | 常時拒否する旧生成・検証本体を除去する。旧wireを識別して拒否する境界と、現行Courtが直接使用する検査部品を保全する。 |
| 05–09 | 多数receipt、S1部分coverage、S2 optimistic licence、shard licence、Vertex票集計 | 新規G14の承認はproducerを除く適格1席の完全再実行に限る。旧licenceの生成・受付は、その方式を固定済みの旧Claimの完結・再生に限定する。 |
| 10–11 | PanelなしのOPV成功Final、独立Gate C | 新規Claimの成功経路から除外する。旧Gate Cの抽選・署名・精算は元の契約で検証する。private設定で新規公開契約の合格条件を変更できない。 |
| 12・17・18 | Final後のreceipt lottery・quantum別Ticket、SWC1/CAD1の追加抽選、旧WorkBeacon・opt-in・seal-reveal | RFC-0004の元Ticketを一回消費し、用途別乱数はRFC-0006に従う。旧方式による追加当選・代替乱数の生成を新規経路から外す。 |
| 13–16 | audit meshの追加当番、Capped onboarding、interactive paid rounds V3、trap-or-nullと専用bounty | 新規の役務・検証・資産拘束を開始しない。自由参加の公開監視、資料供給契約、客観的な違反に対する実回収と立証報酬は維持する。 |
| 19–21 | MAS1全項目PASS、試験・Probation・Lapsed、model-epoch多数票による補助金gate | 新規採否はMAD2の決定、支払は適用中の経済契約に従う。封鎖済みの試験・更新・補助金判定本体は共有呼出と旧債務を確認して除去する。 |
| 22–24 | 旧tierの0.3係数・年次昇格、MOE2直接払・旧単位、同一model lineの上書き・巻戻し | 新規は全モデル係数1.0、不変instance、共通MOE3市場とする。旧注文・残額・受取権は元の単位と契約で精算する。現行のatoms・quote型は引き続き使用する。 |
| 25–26 | 画像・動画採掘、モデル改善protocol | 延期機能として現行公開profileの新規受付・worker・報酬から外す。text共通処理を維持する。過去のtestnetで有効だった区間は当時の設定で再生する。 |
| 27 | 旧private burn-pauseのgenesis免除・登録者限定解除 | exact markerを持つ旧契約に限定する。現行の停止・解除権限はRFC-0017による。 |
| 28 | CourtOpenedから始まる対話二分探索 | RFC-0008・0009で許す任意の局所化として扱う。正常なG14承認と直接反証は対話なしで受理する。旧往復を削減する場合も、共有の数値分割・局所checker・公開資料のOpen/Part/Finishを維持する。 |

整理は01・03の認可入口、04・20・21の封鎖済み本体、旧Panel・抽選・経済の世代分離の順で行う。入口にはworker・RPC・CLI・設定組立・台帳writerを含む。presetの初期値と後段setterを照合し、発効した旧区間を特定する。新規受付と旧契約の完結が同じ関数を使う場合は、受付時に固定した契約で分岐し、新規生成だけを閉じる。

移行試験では同じ境界の直前・当日で新規受付を比較し、旧Claimの署名・元期限・未決責任・Bond・支払を照合する。restart、reorgのundo/redo、pruned・archival IBDで同じ選択ブロックの状態commitmentと資産会計が一致することを確認する。DNS/BFTは既存profileの退役前後で候補枝の採否が統合前と一致することを確認する。MWA1などの未発効提案や現行共通部品は、名称や未発効という理由だけで削除しない。

### 連続受賞の4台照合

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
8. 発見報酬49%、burn51%、責任解除、未成熟原資の処分を全会計で確認する。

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
| CT12 | 攻撃者への49%還流 | 純損失0.51Sのケースを経済評価へ反映 |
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

## 参考資料

### ローカル根拠

以下は添付版の根拠であり、実動合格の証明ではない。

-  [RFC-0011](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0011-gate-c-and-consensus-credit.md)、[ADR-0011](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/adr/0011-independent-gate-c-certification.md)。現行Gate C撤去と条件付き公開Court、旧新契約の扱い。
-  [RFC-0015](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/docs/rfc/0015-dag-blocks-and-settlement.md) §11、[qf1_terminal_court.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、[moe3_award.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/moe3_award.rs)。即時受賞、拘束出力、後続認証・成熟。
-  [palw_security_certification_v1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_security_certification_v1.rs)、[palw_security_certification_fold_v1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_security_certification_fold_v1.rs)。旧Gate Cの抽選・承認・責任・公開待ち・取消し。
-  [palw_fork_choice.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_fork_choice.rs)。frontier、safe weight、live total、hashの現行比較。
-  [split_cases.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs)、[split_filing.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_tb1/split_filing.rs)。累積used、active、断片費、完成時裁定。
-  [bmr1/qf1.rs](sandbox:/workspace/scratch/d6d86c4a0975/review/LLM-chain-pre/consensus/core/src/palw_state_v2/bmr1/qf1.rs)。責任予約、回収、累積49%、解除索引。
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


### T12 隔離 GC2 のローカル保存と公開順序

旧 `VirtualState` の bincode 本体を変更せず、prefix 64 の `MSKGCV01` 固定 722 byte 行で ledger tip、secure head、実親状態の各 commitment、実 acceptance order、certified index と旧 virtual 全 field の canonical fingerprint を結ぶ。raw GHOSTDAG の selected parent は ledger tip の代替値にならない。prefix 65 の accepted-link 行はローカル codec `MSKGCL02` / version 2 / 固定 828 byte とし、core の固定 `Gc2LinkRecord` に実 SecurityParent の inner PALW root、DAA/blue、350 byte 以下の canonical committed leaf と長さを保持する。残りは零 padding に限定する。

再読出しでは、通常 UTXO 検証済み status、実 header、実 parent point、実 parent inner post-root、当該 point の既存 committed-leaf grammar、実 acceptance data と UTXO multiset を再照合する。内部 root と leaf を包んだ header commitment を同一視しない。保存された leaf の既存 Rule-E 指標を GC2 credit として利用しない。旧・未知 tag、extent、padding 不整合は拒否する。この隔離候補はまだ稼働しておらず、初期試作 `MSKGCL01` を稼働 DB の暗黙移行形式とはしない。

VirtualState と GC2 sidecar は UTXO/PALW/EVM と同じ DB batch へ stage し、commit 前には通常 cache と LKG のどちらも公開しない。commit 後に durable sidecar の全値と VirtualState の実保存 byte digest が一致したときのみ、一つの世代で LKG を公開する。バッチ破棄、commit 未実施、保存 byte 不一致では旧 LKG を保持し、後者では処理を保留する。serializer と WriteBatch の追加記憶域は実 serialized-size に基づいて事前予約し、publication capability が DB commit まで保持する。diff fingerprint の hash walk は既存 UTXO transition の所有値を読み、実 entry 数と script 長に比例した追加 local capacity を事前予約する。これらはホスト資源の admission であり、新たな consensus cap ではない。

### 隔離GC2共通Panelの新規P2発効

P2は明示採用した新規隔離manifestのversion=2、外部magic `MSKGC202`、全体ID domain `MISAKA/PALW/GC2/isolated-protocol-profile/v2` に限る。元のmanifest数量・上限・期限とdealer限定profile IDの導出を維持する。P1用の版1manifest・登録・未終端義務は元のbytesと署名で完結する。P2登録と元本・資源予約にはRFC-0011のP2規則を用いる。公開網の発効点や既存DBの移行時点はこの隔離契約から導出しない。

For a P2 close, retain the original registration, native accepted enrollment locators, complete booked common pool, combined native stock/service and separate G14 and Gate C lot indices. Replay two valid threshold subsets with overlap through selected acceptance. Observe one stable work credit, the union of actual signers, signed position multiplicity and selected receipt identities. A timely public computational ruling must debit only those proven positions. Compare the cumulative 49 percent amount, burn, untouched bystanders, recovered source and restored journal across disconnect and restart. A late filing, forged vote, unfinished upload, or gossip-only subset supplies no such debit.

An independent P2 replay worker uses the ordinary node option `--palw-tb1-custody-dir=<directory>`. In that directory, `gc2-panel-worker.json` contains `version` (2), `genesis`, `profile`, `panel`, `workerSeed`, and `model`. Supply the enrolled P2 panel ID and the real HEX64 TIR artifact path. For a continuous worker, substitute `workerActor` for `panel` using the public `workerActor` reported by P2 enrollment inspection. This selects the same enrolled signing identity across new registration IDs. Supply exactly one selector. The identities use the standard full-width hexadecimal encoding. The worker seed is the enrolled ML-DSA-87 signing seed in an owner-only regular file (raw 32 bytes or 64 hex digits). Relative paths resolve from the worker directory. Keep the seed and its sibling `gc2-positive-*.intent` and `.vote` files together on durable storage across restart and branch changes. Moving or cloning a seed into a different independent journal breaks the operator's non-equivocation guarantee.

For a dedicated worker also supply `gc2-panel-gateway.json` with `version` (2), the same `genesis` and `profile`, and `collectors`, an array of one to four distinct loopback socket addresses of configured common workers. A common holder can use `gc2-panel-worker.json` alongside its ordinary peer configuration and forward its own verified vote. The independent gateway requires neither a TB1 share nor a stage fee key. Both modes consult the native selected paid CERT, original registered model/class and actual O2 input. They run complete HEX64 decoding, compare all four commitments, counts and the ticket, then reopen the current assignment before signing. An ordinary head extension can preserve that assignment. An expired or changed assignment cannot authorize a new vote. The signer persists its intent before signature creation and its verified packet before export. A collector rechecks the complete inner signature against its current native assignment.

### GC2の容量分離に関する4ノード合格条件

対象commit・digest・profileを固定し、4台の同一選択点で、正規の実SmolLM2登録からG14、独立Gate C、受賞・決済まで追跡する。通常Nodeの検証量、証明書単体と取引全体のMass、選出席の再実行量、Court局所反証、保持ピークとTB1の各窓を個別に実測する。Nodeが全TRACEを通常保持しなくても第三者が元commitmentを検査して直接反証できること、取得不能・並行申立・期限後の保全、restart・reorg・pruned/archival IBDでの予約とGCの一致を確認する。6時間後の予約解放を実測し、1時間は取得・反証に必要な余裕を独立に検証するまで比較値として扱う。容量削減量は実測と前提を添えて記録する。

### 条件付きGC2の隔離4台照合

検証担当は、署名済み第4世代の既存履歴、次の未署名世代で認証したTB1KEY05、旧固定位置契約を区別して試験する。`scripts/drills/gc2_conditional_four.py` は4つの異なるノードIDについて、同じ選択先端と安定したインポート世代で通常の予約照会を行う。新契約では署名対象をBorshの並びから独立に再計算し、quota、元親、profile、PALWとUTXOのcommitment、4台の受付可否と拒否理由を照合する。採択済みでも元親または実候補のclockが違う見積りは `reviewOnly`、署名可能な候補は `conditionalOffer` として区別する。未採択の応答も記録する。同じドリルに `--reservation`、`--candidate-blue`、`--candidate-daa` を渡すと受理後の4台を照合し、消費数・上限・OriginalとG14の異なる受理ブロックを検査する。

本番の実証では同じslot・Claimが競合時に待機すること、適格な後続候補での再試行、元期限での未成功終端、元の手数料・担保・未決Courtの精算を観測する。実受理前の予定位置を成功証跡に使わない。Original、G14、七段階の搬送元・支払い、Final、元Ticket、認証、成熟、受賞原資、MOE3とPOSITIONの枝別履歴を記録し、restart、reorg、pruned/archival IBD後に同じ採用枝で照合する。

## 最小検証GC2の実装・公開判定

対象は[RFC-0011の新規契約](0011-gate-c-and-consensus-credit.md#最小検証gc2の新規契約2026-12-09採択)。旧P2回帰は元契約の履歴互換の証跡として保持する。新旧の契約を同じ台帳で照合し、署名・期限・資産・未決責任を移行で変更しない。発効前に時計と境界、役務交代上限、資料供給と保護枠、証拠と帰責、後続Work・creditの扱いを版付きprofileに確定する。

1. 通常Node／CLIで、実推論・元targetで自然当選したTicket、独立した2席の各1 replay、暫定承認、暫定受賞・一回消費を同一Claimで4台照合する。不一致、離脱・自動交代、候補枯渇、異なる役務の署名流用も検証する。
2. 6時間窓の開始・期限前・期限境界での受付、時計停止・reorg、第三者の資料取得と直接反証、適時申立ての窓外裁定、帰責できる実回収、未決Bond・報酬・資料の保全を確認する。
3. 公開窓と成熟条件をそれぞれ満たす前の支払いを拒否し、後続Work、MOE3の実支払い、POSITION配分、手数料・原資・残高を照合する。restart・reorg・両IBDでも同じ結果を再現する。
4. 600秒周期の常駐workerがROLE交代・確認Work・Court・決済と並行して後続仕事を開始することを確認する。同一候補で24時間144周期、7日1,008周期を無人運転の検証点とし、手動投入・署名・補充の有無、実支出可能資金の再投入、資料・未決責任の上限を記録する。資源不足・障害時の安全停止と正常復旧も測る。未実行の機会や失敗を母数から除外しない。

5. [RFC-0014の難易度調整](0014-exec-schedule-and-capacity.md#最小検証gc2の自然当選と難易度調整)について、target未満と一致の境界、当選0件・1件・複数件の周期、供給の増減、観測窓の境界、reorgを検証する。同じ選択親で4台のtarget snapshotと当選判定が一致し、既登録試行のtargetが変わらないことを確認する。平均当選間隔を600秒目標と照合する。空振り・停止・搬送遅延を含む実測から、当選と正規Finalそれぞれの件数、平均、分位点、最長間隔を記録する。

今回の設計採択はコードの検証合格、公開profileの具体値、Fence、配備を確定しない。
