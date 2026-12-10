# 開発目標

2026-12-10の変更により、開発完了はMacでの実装・回帰・通常経路の統合機能試験、およびTestnet実証を自動実行・計測・判定できることを条件とする。独立運営、第三者反証、長期無人運転、分散環境での経済循環と自然当選率、RFC完全適合の最終認定はTestnetで判定する。[段階別完了条件](docs/devnet/palw-testnet-spec-audit.md#mac-testnet-qualification)

## testnet-12 PALW 完成検証

今回の新規採掘登録はRFC-0004の当選候補限定Panelを適用する。実LLMからの元Ticketと同じClaimをG14・Court・Final・PALWブロック・一回消費・MOE3決済まで追跡し、4ノードの同一DAG状態とPOSITION配分・実売買を照合する。旧登録の精算は登録時の規則を維持する。

TB1の新規役務はMiner・Panel・Validatorの共通候補から独立ROLEで選出し、既存担保と役務台帳で管理する。新規の耐量子署名はML-DSA-87に統一し、鍵登録・通信認証・VSS・Ready・releaseの全経路で87の長さと署名domainを確認する。切替後の新規受付、既存義務の終端、選出・公開証明の4ノード一致までを検証する。

[開発目標と完了条件](PALW_TESTNET_GOAL.md)に従い、BMR1 復旧後の実台帳で PALW ブロック、報酬、POSITION 決済と売買を追跡する。

最終配布候補を固定する前に、採用済み条件をコード入口・試験・運用表示と照合する。仕様ごとに現行と互換を分け、実行済み試験と未検証事項を[対応表](docs/devnet/palw-testnet-spec-audit.md)から追跡する。新規ClaimにはG14の適格な一席、公開Court、Final、唯一Ticketを用いる。MAD2定足数、モデル配分、Court容量とepochは独立に確認する。

### 公開Finalへ向けた担当Goal

| 担当 | 完了を示す証跡 |
| --- | --- |
| TB1容量・境界 | 既存Courtを保全する段階別Mass・作業・通信・保存枠と有効化DAAの採択記録、初回profileの識別子 |
| TB1後継計画 | 同じ後継計画・採択profileへの元4席中3席の正規署名と、認可が選択枝で一度だけ受理された記録 |
| 有償FOW1認可 | 登録済みモデルの正規委員会・開示・正式投票、選択枝の有効な採択blockとdescriptor・配分行 |
| 主担当 | 各担当の選択枝・境界・署名対象を照合し、同一有償Claimが公開Courtを経てFinalに達した記録を4ノードで確認 |

## 耐量子性の修正・アドレス導出の固定（2026-12-03）

ユーザー指定のEVM預入LMCに対するECDSAアカウント署名を例外として、native送金、モデルBFT、Miner/Panel/Court、UTXO commitment、ウォレット新規生成、TB1の対象実装を修正する。**既存の鍵・アドレス導出、domain、network/account/change/indexの符号化、payload、version、prefix、address codecを一切変更しない。** 既存12語からの復元も同じ鍵・アドレスを返す。

既存UTXO履歴を検証可能なまま、完全な要素をSHAKE256へ入力する版付きcommitmentと全UTXO再計算による切替を実装する。旧状態と新状態を混合せず、restart、reorg、pruning importにも同じ発効判定を適用する。新規ウォレットは256-bitの元エントロピーを必要とする。TB1の実suiteとRFCを一致させ、不正署名・不正定足数・通信の再利用を検査する。

合格証跡は変更前から独立に得た固定値、アドレス非変更の比較、実行したテストとビルドの結果、既存DB/履歴の互換条件とする。公開activationは設定しない。稼働ノードの操作・配備・公開はこのソース修正に含まれない。TB1の量子・適応・並行sessionを含む合成評価やLtHash構成全体の量子安全性を、部品変更や単体試験だけで証明済みと表示しない。

## 完了した testnet-12 BMR1 修正の記録

直前の同一実台帳から旧版・修正版で障害ブロックを比較し、正当な旧予約の解放と新予約の厳密な検証、資産保存を実証する。関連経路の回帰、restart・reorg・隔離IBD、複数ノードのcommitment一致を確認する。P4の合格と配備承認を別々に記録する。今回の配備対象は管理下の4ノード。停止前に全台でバイナリを照合し、旧状態を復元できることを確認して協調切替を行う。

Hotfix Pre-release の合格条件は、最終バイナリによる障害ブロック受理、資産と履歴の整合、mainへの反映、4台の同期、同一DAG点のcommitment一致、Court・Producerの実測、公開assetと実行バイナリのSHA256一致とする。

実PALWブロック生成からTicket消費・報酬決済までの全経路検証は後続Goalで実施する。正式Releaseには現行ADR・RFCの正常系・異常系・資産会計の検証を、Mainnet Releaseには外部監査と指摘修正後の最終検証を要する。

## 継続するTestnet公開目標

PALW実装完成、Pruned Node対応、Testnet公開準備を進める。保存すべき台帳と実装・検証順序は [PLANS.md](PLANS.md) に従う。

## 新規当選候補の局所証拠契約

登録slot全当選時の予約、当選者だけのG14、台帳外TRACEの取得、直接反証・有界搬送、客観的な未供給時の未成功終端、局所裁定・回収を同じ契約で検証する。SmolLM2最短jobの旧13.13 GiB・全座標の直列取得期限は履歴比較用とする。新しい公開設定の採択、ビルド、実動検証は別工程。

分割反証の運用確認では、通常資料枠が満杯のClaimに直接反証を提出し、独立有償枠での初回受付、後続断片、決定論的裁定、実担保回収まで同一事件で照合する。未完成申立ての期限終端、専用枠自体の枯渇、reorg・restart・IBD後の支払・保持量を別ケースで確認する。実行証跡は未取得。

### Court契約の実装・静的確認範囲

| 検証対象 | 通常経路・参照先 | 境界条件 |
|---|---|---|
| 当選候補とG14 | [Original受付](consensus/core/src/palw_tb1/qf1_original_carrier.rs)、[Court](consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | 登録と凍結targetを照合してから割当。成功には選出Panelの承認、元期限と公開Courtの終端を要する |
| 台帳外TRACEと公開資料 | [監視worker](misaka/palw/remote/src/tb1_exposure/exec_input/registered_audit.rs)、[資料認証](consensus/core/src/palw_tb1/panel_material.rs)、[保存・復元](misaka/apps/cli/src/court_archive.rs) | 直接取得した資料は四Root・親recordと照合。cold復元は独立して控えた目録digestに結び付ける |
| 直接反証、分割、責任 | [局所演算](consensus/core/src/palw_qf1/hex64_history.rs)、[分割受付](consensus/core/src/palw_tb1/split_filing.rs)、[BMR1決済](consensus/core/src/palw_state_v2/bmr1/qf1.rs) | 本体と参照の署名支払・各軸のMass・同一証拠を照合。未完成申立ては元のhardで終端 |
| 全slotの受付・割当・解放 | [容量台帳](consensus/core/src/palw_court_capacity_fold_v1.rs)、[搬送・検証予約](consensus/core/src/palw_winner_service_vector_fold_v1.rs)、[状態遷移試験](consensus/core/src/palw_state_v2/tests/claim_court_admission_workspace_v2.rs) | 全当選・未割当失効、一回付替え、重複、他slotと重なるマーカー、責任中の保持 |
| 新旧契約と復元 | [署名済み登録](consensus/core/src/palw_tb1/exec_registration.rs)、[事件と断片](consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs)、[snapshot読込](consensus/core/src/palw_kernel_route_v1.rs) | 新契約は登録時に固定。復元は所有者・事件数・断片・両手数料を照合し、期限後の保持義務も再構成する |

料金、容量、期限の採択候補とSmolLM2の算定根拠は [PLANS.md](PLANS.md) に記載。試験ソースの追加と静的確認までを記録した。ビルド・実機復元・公開testnetの結果は未取得。

## 通常workerによる有償登録から連続受賞まで

[Goal全文](GOAL.md)を適用する。初期設定後に元の担当が自動で進み、先行責任期間中に後続登録が受賞すること、restart・reorg後も4台の予約・責任・Ticket・会計・rootが一致することを合格条件とする。文書、ソース、コンパイル、回帰、隔離4台の各段階をPLANSで追跡する。

共有Court（RFC/ADR-0014）の第2回実装。新規の段階別slotの競合を、登録CLIと通常のtemplate/refill・EXEC closeで検査し、別位相への再配置をバッチ受付へ接続した。対象回帰はclaim_court_admission_workspace_v2とpalw_winner_service_vector_fold_v1。第2回時点の記録は静的確認まで。以後の結果はPLANS.md。

RFC/ADR-0018・0019・0020 の隔離検証入口は [4台の起動manifest](docs/devnet/palw-autonomous-four.md) に記載。`--award-report` は通常builderの受賞出力を入口に、4台の選択履歴で先行責任・後続登録・2件の受賞・Ticket消費・原資・会計を比較し、その結果を保存する。公開網の操作は含まない。この起動入口の文書化時点の証拠はソースと静的確認まで。実行結果はPLANS.md。

### T12更新候補の隔離検証

単一worktreeと単一の隔離4ノードを使う。更新候補の完了には下表の全条件を満たす。試験の合格範囲、使用したbinary、実動で未確認の項目は [PLANS.md](PLANS.md) に記録する。

| 判定 | 必要な証跡 |
| --- | --- |
| G01 ビルド・対象回帰 | 候補のソースと実binaryの同定、通常workerと隔離ノードの対象回帰 |
| G02 自律連続受賞 | 通常workerによる先行責任期間中の後続有償登録、Original、G14、Final、2件のPALW受賞 |
| G03 Court共有容量 | 3件以上の同時受付、期限別予約、容量超過の拒否、元期限到達時の解放 |
| G04 Court・実回収 | 元契約内の分割申立、裁定、Slash、選択枝での資産回収 |
| G05 経済・市場 | 受賞原資、Ticket一回消費、原子的会計、経済成熟、POSITION |
| G06 ネイティブ送金・EVM | 送金、入出金、deploy/call/revert、gas・nonce・receiptの台帳照合 |
| G07 障害復元 | restart・reorg・通信回復後の署名済み処理の再開、pruned/archival IBD・GC、4台の照合 |
| G08 容量・通常速度 | 実ブロック生成速度、役務・保持資料・DB/WALの実測、通常プロファイルでの成立性 |
| G09 既存T12履歴 | 保存済み公開履歴の隔離再生、発効境界を前後した資産・未決契約の保全 |
| G10 Linux公開候補 | 配布対象ABIでのビルド・照合と、採択した境界に対する隔離更新・復旧リハーサル |
| G11 Studio | 2ユーザーが別の鍵・認可・journalで通常Studioから実推論し、同一隔離網で受賞と報酬を取得。再起動・RPC切断・peer変更・期限・reorg後の帰属照合 |
| G12 GC2事後Court | 同一のGC2 Claimを暫定受賞から独立した後参加の反証、裁定、責任Bondの実回収と配分まで4台の選択枝で追跡 |
| G13 GC2認証仕事・履歴選択 | 通常受付で認証した仕事、SecurityParent、選択履歴、成熟条件を照合し、再起動・reorg・IBD後にも4台で一致。GC01〜GC26と該当するCT試験の結果を記録 |
| G14 MOE3のMEV抑止 | 実整数会計で必要Burn率と最大純利益を算定し、採択対象範囲でBurn前の正のMEVを実効Burnが上回ることを確認する |
| G15 PALWの障害回復 | 影響を隔離して安全に進められるPALW仕事・送金が継続し、確定保留を要する場合は正規回復後に4台で再開・収束することを確認する |

採択した境界での更新・復旧は[隔離リハーサル手順](docs/operations/releases/release-process.md#5-t12更新候補の隔離リハーサル)を使用する。G14・G15は[RFC-0020の追加試験](docs/rfc/0020-devnet-release-and-migration.md#mev-and-palw-recovery-acceptance)に従う。G12・G13の規範は[RFC-0020](docs/rfc/0020-devnet-release-and-migration.md#gc2新規契約)を参照する。

公開T12への配備、署名・送信、公開ピアへの接続は今回の隔離検証の対象外とする。


## testnet13の耐量子認可・暗号更新・旧経路削除（2026-12-09 設計準備）

ユーザー方針はtestnet12更新→安定確認→testnet13移行。全EVM口座・資産・管理権限のPQ-only化、共通BFTの専用暗号更新、旧PALW対話等の不要実装の物理削除を対象とする。主仕様はRFC-0001 §10・§11とRFC-0020 §11・§12。T12の現在の署名済み契約と公開設定をこの文書作業で変更しない。

完了条件はPQ-01〜17、DEL-01〜11、T13-01〜08を候補commit・通常入口・保存復元・実測へ結ぶこと。設計文書の完成を、実装削除・資産移行・4ノード・配備の完成とは扱わない。移行方式・発効DAA・安定観測数値・suite registry・費用・復旧roster/plan・認証起点は公開候補固定までに確定する。

## 2026-12-09の依頼 — T12残実装のみ

対象は公開KEY06／PLAN6の通常Node・CLI・復元経路、初回決済のための有限の後続確認Workと予約・資金照会、I17の明示SCHEDULE／RateClock／ExecCredit接続である。T13と未採択の600秒Final・6時間Court・7日無人運転はこの依頼に含めない。詳細は [実装記録と検証入口](T12_REMAINING_IMPLEMENTATION.ja.md) を参照する。

- 公開設定は実T12のnetwork／genesis、正確な前任Paramsと4状態bootstrap、実際の未署名後継と採択規則を束縛する。新しい公開値を暗黙に選ばず、通常署名・受付・snapshot／restart／reorg／IBDで同じscopeを照合する。
- 後続Workは元Original・Claim・Awardと実選択assignmentを固定し、通常のROLE・P2・PLAN6・DEAL2・資金・capacityで受理する。署名済み義務の再開を優先し、native first maturity、実決済とPOSITIONが揃うまで完了と数えない。
- I17は既定Noneの互換性を維持し、明示発効と通常成熟時の一回発行を検証する。過去の成熟へのbackfill、expiry延長、現在の権限から過去の適格性を推測する処理は認めない。
- 元の容量・署名済み期限・担保・支払上限を守る。新規順次target＋3確認poolのmaterial下限不足は、ソース接続の完了と分けて記録する。
- 上記G01〜G15の実動条件を弱めない。ソース・静的確認・型検査・回帰・候補build・4台実証を別々に報告する。bc45の合格は新差分の合格に流用しない。

公開配備とFence有効化は保留を継続。隔離4台の実運転は既存の切替開始担当へ統一し、本セッションは実装と独立検証を担う。対象ソースと一括検証範囲を具体化してから、AGENTSに基づく今回のビルド許可を得る。


## 2026-12-09の依頼 — POSITION配分に必要な容量問題の実装

既存P2の確認仕事量・独立性・元期限を維持し、旧契約と新規後継capacityが同じ選択状態で共存する通常経路を実装する。詳細は [容量実装記録](T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md)。

合格条件は、同一親で全pool・旧Court・TB1・dealer・ordinary・stockを計上し、旧targetが先に成立した場合も元rate/phaseを保持すること、exact未署名後継だけが新設定を使うこと、署名前と復元時のscopeが一致することとする。未来jobの下限を全体成立と報告せず、native maturity・MOE3・POSITIONまでの実受理と区別する。

ソース・回帰準備・構文解析を完了。型検査以降のビルドはAGENTSの具体的範囲に対する明示許可を待つ。現在の容量値と4台運転は変更していない。


## 2026-12-10 — 最小検証GC2・CCU・通常無人経路の統合

[RFC・実装引継ぎ](PALW_RFC_IMPLEMENTATION_HANDOFF.ja.md)に基づき、利用者が最小GC2の5項目と役務固定費の5%精算を採択した。仕様、通常入口、元契約、復元、試験準備は[実装記録](PALW_MINIMAL_GC2_IMPLEMENTATION.ja.md)へ対応付ける。既存T12/P2の容量実装と署名済み契約は別の版として維持する。

合格条件は、元モデル／CCU／targetで自然当選した同一Claimが、独立G14・Gate C各1席の完全再実行、実供給から6時間と適時義務の終端、元確認Work・EXEC深度を経て、C−Uの実発行・元payerへのR精算・POSITION・適格I17一回処理まで成立すること。虚偽CCUは元署名と局所openingから本人の実lotへ一回回収し、容量飽和、失敗、0額、reorg、restart、IBDでも旧義務と保存則が一致すること。無人24時間／7日は同一候補で別途観測し、空振りや手動介入を隠さない。

今回のソースと試験準備を固定してから、[一括検証範囲](PALW_MINIMAL_GC2_BUILD_SCOPE.ja.md)に対する明示build許可を得る。静的解析、型検査、回帰実行、候補ビルド、4台実証、公開配備を別々に報告する。新しい公開profileやFenceはこのソース統合で有効化しない。


## 2026-12-10 — 同一Claim実決済までの実行依頼

利用者の今回の指示「remotedesctopを使用して同一Claimで実決済まで完了して」により、既存P2の所有者不一致修正の統合、必要な固定候補の型検査・回帰・Mac node/CLIビルド、既存隔離4台の後続世代・適格Panel・共有容量の照合から同一ClaimのFinal・受賞・経済成熟・MOE3・POSITION配分までを実施対象とする。旧契約の署名済み期限・責任・既存DB・鍵・journalを保全する。公開配備・Fence発効は別工程とする。

合格条件は、同じ実ClaimのID・元Original・Ticket・Award・GC2認証・成熟根拠・実決済・POSITION増分を4ノードの同一選択点と実UTXOへ結び付け、二重発行・二重支払いがないことを通常経路で確認すること。未採択の容量候補は全共有需要の実native quoteを通してから隔離用に固定する。


<!-- c462db653 historical work log follows. Current adopted behavior is described by the later integration entry, not by superseded intermediate proposals. -->

## 最小検証GC2・モデル別targetとCCU・無人循環（2026-12-09）

基準commit bc45dc21e16bc110792a96fb3c28e9d124d7dcfa の単一worktreeで、ユーザー指定RFCの新規契約を通常workerへ実装する。最新版を優先する明示回答により、周期ごとの一件強制選出とFinal間隔600秒の上限保証を撤回した。採掘開始周期600秒、モデル別targetでの自然当選を使い、全体の平均当選間隔600秒を目標にする。元のEXEC前にsnapshotを固定し、当選0件・複数件を許容する。

モデル登録時に共通meterで基準CCUと最大CCUをNodeとBFTが同じ規則から導出する。model targetは min(cap,floor(global_target*W_ref/W_unit))、Job原資は floor(R_base*W_actual/W_ref)。CCUをtargetと報酬へ重ねて加重しない。G14と独立Gate Cの別運営者2席が通常の各1 replayで結果・計数事実を認証し、Nodeが再計算したCCUとの完全一致を要する。旧契約の数量・署名・target・期限・資産と責任は保全する。

公開反証は両承認と認証済み供給条件を満たした開始点から6時間、適時未決事件の報酬・Bond・必要資料は解決まで保全する。算術不一致は受付拒否であり、Slashは個別責任を立証する認証済み局所証拠を要する。新規P2多重予約poolを用いず、実2役務・有限交代・保護Court・TB1・通常取引・旧義務を事前に予算化する。

24時間144、72時間432、7日1008は開始周期数であり当選数を約束しない。自然当選・Final・公開反証・成熟を別々に記録し、空振り、供給不足、遅延、停止を測定区間から除かない。実際に支出可能になった正規受取資金が後続仕事に再支出された証拠を、初期運転資金の消費と区別する。

途中の対象型検査・対象回帰・候補ビルドはユーザー承認済み。具体的な公開profile値・発効境界・実資金操作・公開配備は、この実装変更だけから許可されたものと扱わない。実装、静的検査、Rust回帰、native実受理、複数ノード、長期運転の証跡を別々に記録する。

## 2026-12-10 JST — c462db653の統合と後継世代の通常無人経路

利用者の「remotedesctopを使用して完成まで続けて」に基づき、`ce47982d7fff2f604847af5e3d3f02a024a16575` を統合先として、`c462db6536933345487c9575643fed273b23ea16` の未完了マージをこのworktreeで継続する。元90競合のbefore-imageは `../rdc-c462-completion-evidence-20261210/initial-unmerged.tar.gz` とGitの元commitに保全した。先の5package中間検査許可と同一Claim完了依頼、および今回の継続指示に基づき、必要な統合版の型検査・関連回帰・候補build・既存隔離4台実証を主担当が直列管理する。公開網の配備・Fence発効は別工程のまま。

`c462db653` のminimal_review v1草稿は、統合先にある元Job v2／最小GC2 v4の完了実装と同じschemaではない。未作成4moduleを重複して作らず、元候補snapshot、独立役務、既存Final所有権、固定料金、実供給起点6時間、確認Work、C−U発行とI17一回性を保つ。過去節のtargetなし一件選出、Final最大600秒、旧未接続草稿、旧検査結果は歴史記録であり、今回の採択規則・合格証拠として用いない。

| 判定 | 統合で扱う通常経路 | 現在の証拠と残作業 |
| --- | --- | --- |
| 元契約とminimal_review | native Original、snapshot、役務割当、実lot、Final所有権、料金・保存復元 | source統合中。統合候補のコンパイル・実受理は未確認 |
| 複数当選 | 同一周期のClaim×役割allocation・current・replay、bounded enumeration | 回帰source追加。実行前 |
| 0額 | 元dueで未発行予約の解放とexpired dispositionを同一deltaへ記録 | 通常expire_deferred_awardsのreplay/revert・二重解放拒否回帰source追加。実行前 |
| 世代移行 | 認証済みROLE後継と鍵、元8署名CycleLease、EXEC/PANEL準備、次Job | 有限policyの通常worker生成・署名交換・再送とsource/currentの照合を接続中 |
| 同一Claim | 承認、資料実供給、6時間反証、Final、決済、後続確認Work | 同一隔離4台での自動受理をこれから観測。旧候補の成功は転用しない |

600000msは開始周期であり、自然当選件数やFinal成立の毎周期保証ではない。完了は同じ隔離4台が世代をまたぎ、手動Job投入なしで後続の採掘と確認Workを実受理した証拠で判定する。署名済み期限・責任・既存DB・実鍵・署名journal・Court資料を保持する。新規公開profileや未認証authorityの値を推測して埋めない。


## 2026-12-10 — RDC集約後の残作業を完了する依頼

ユーザー提示の8e9826cf6から、固定候補回帰、実Node/CLIと4台設定、通常lease/setup、同一Claimの後続Work・MOE3・POSITIONを証跡で接続する。既存P2実運転と新Minimalの採択・独立性・実入力は分けて検証する。通常経路、元契約、期限、責任、実資金を維持し、過去の成功やfixtureだけを4台決済とみなさない。公開配備とpreへのpushは対象外。実行中の同じ4ノードの所有を競合させず、共有運転/検証lockを使用する。詳細と未完了条件はPLANS.md末尾およびRDC残作業記録へ残す。


### 2026-12-10 JST — 実管理関係の確認

利用者は今回、4ノード・Miner・Panelの全鍵を1人で管理していると明示した。既存P2の通常処理・同一Claim決済・4台会計一致を実証する。新Minimalのstartup/lease/setupは実descriptor・adoption・権限・installの根拠で確認し、独立候補成立の合格条件は元のまま維持する。4鍵を4つの独立した管理者として宣言しない。事実の宣言だけでnative採択・署名権限を生成しない。固定a243のnative資格結果は [検証記録](docs/devnet/RDC_NATIVE_QUALIFICATION_20261210.ja.md) を参照。

### 2026-12-10 600秒実走前の先行作業実行

rdc-600s-parallel-execution-20261210T021647Z に、P2保全・実5 reader結合・19回帰比較・世代引継ぎ形式・600秒/自然当選集計・管理関係と資金枠の成果物を保存した。readerは既存の厳密なimport owner/cache検査を維持し、DutyKeysの正常入口を追加してsourceへ統合（SHA256 db92343c7fa085958a35078d12d4c738528234fba57b9e1f26ae1364d997d028）。

先行作業は完了。候補Rust a243b386bの実回帰は1557成功/5公開失敗/9除外、readers23+61+8、実CLI公開検査15、集計器v2の22試験を記録。実4台のcold-open/旧Claim継続/正常lease/setup/複数600秒周期/実世代引継ぎは未実証。独立4者は最新の同一管理者申告から成立したと扱わない。詳細と受理条件は[実行結果](../rdc-600s-parallel-execution-20261210T021647Z/RDC_600s_parallel_execution_20261210.ja.md)。実署名・資金使用・公開配備は当該指示書の範囲外。


<a id="rfc-capacity-optimization-20261210-goals"></a>

## 2026-12-10 — Court・共有搬送・資料保持のRFC最適化方針

利用者から、複数ClaimのCourt期限内搬送、TB1/GC2/Courtの共有枠、6時間の反証機会を支える保持量について、設計機能を変更せずモジュール分離・オフチェーン分離等で最適化するRFC追記を指示された。

対応する既存RFC/ADR-0009・0010・0014・0018・0020と[仕様監査表](docs/devnet/palw-testnet-spec-audit.md#capacity-optimization-audit)へ統合する。大型資料の認証済み直接配送、有界な自己完結反証、用途別キューと共通容量計数、CASと契約別pin、最悪時の帯域・保持・期限の検算を規定する。元機能・資産・署名・独立完全再実行・6時間窓・責任・旧契約・PLAN6の条件付き性を維持する。

本タスクの完成は文書の追記・静的照合で判定する。ソース最適化、数値profileの新規採択、実動試験、fleet切替・公開発効の完了とは分ける。OPT01〜OPT14と独立・長期実証は未実施として残す。

追加指示により、「何を満たせば解決と判断できるか」はADR-0009・0014・0018と統合判断のADR-0020へ記す。RFCには既存carrierの内訳と残工程、候補内の共有消費・適格位置、保持集合の導出等の具体処理を置き、判断条件への参照を結ぶ。
