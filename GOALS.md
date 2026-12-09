# 開発目標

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

採択した境界での更新・復旧は[隔離リハーサル手順](docs/operations/releases/release-process.md#5-t12更新候補の隔離リハーサル)を使用する。G12・G13の規範は[RFC-0020](docs/rfc/0020-devnet-release-and-migration.md#gc2新規契約)を参照する。

公開T12への配備、署名・送信、公開ピアへの接続は今回の隔離検証の対象外とする。

## 最小検証GC2・モデル別targetとCCU・無人循環（2026-12-09）

基準commit bc45dc21e16bc110792a96fb3c28e9d124d7dcfa の単一worktreeで、ユーザー指定RFCの新規契約を通常workerへ実装する。最新版を優先する明示回答により、周期ごとの一件強制選出とFinal間隔600秒の上限保証を撤回した。採掘開始周期600秒、モデル別targetでの自然当選を使い、全体の平均当選間隔600秒を目標にする。元のEXEC前にsnapshotを固定し、当選0件・複数件を許容する。

モデル登録時に共通meterで基準CCUと最大CCUをNodeとBFTが同じ規則から導出する。model targetは min(cap,floor(global_target*W_ref/W_unit))、Job原資は floor(R_base*W_actual/W_ref)。CCUをtargetと報酬へ重ねて加重しない。G14と独立Gate Cの別運営者2席が通常の各1 replayで結果・計数事実を認証し、Nodeが再計算したCCUとの完全一致を要する。旧契約の数量・署名・target・期限・資産と責任は保全する。

公開反証は両承認と認証済み供給条件を満たした開始点から6時間、適時未決事件の報酬・Bond・必要資料は解決まで保全する。算術不一致は受付拒否であり、Slashは個別責任を立証する認証済み局所証拠を要する。新規P2多重予約poolを用いず、実2役務・有限交代・保護Court・TB1・通常取引・旧義務を事前に予算化する。

24時間144、72時間432、7日1008は開始周期数であり当選数を約束しない。自然当選・Final・公開反証・成熟を別々に記録し、空振り、供給不足、遅延、停止を測定区間から除かない。実際に支出可能になった正規受取資金が後続仕事に再支出された証拠を、初期運転資金の消費と区別する。

途中の対象型検査・対象回帰・候補ビルドはユーザー承認済み。具体的な公開profile値・発効境界・実資金操作・公開配備は、この実装変更だけから許可されたものと扱わない。実装、静的検査、Rust回帰、native実受理、複数ノード、長期運転の証跡を別々に記録する。
