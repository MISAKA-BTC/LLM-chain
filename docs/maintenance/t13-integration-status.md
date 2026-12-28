# T13　統合状況と残件

**2026-12-28　統合57**　[最新の統合箇所](t13-rfc-implementation.md#integration-57)と[次の検証項目](../devnet/t13-market-rewards.md#market-57)を参照。Mainnet初期設定担当の[起動処理](t13-mainnet-startup-handoff.md)も統合済み。下記の進度見積もりと優先順は12月27日時点の記録。

2026-12-27 JST。対象は本体・最小GC2復元・クライアントの3担当。実装入口、静的確認、実行結果、公開可否を区別する。**ソースを統合済み。Mainnet公開判定は保留。** [原則](../PRINCIPLES.md)、[20 RFC](../rfc/README.md)、[20 ADR](../adr/README.md)を適用し、[実装入口の一覧](t13-rfc-implementation.md)と併読する。

<a id="implementation-estimate"></a>
## 12月27日　通常経路の実装見積もり

LLMarket `b48e4d7a16` とStudio `b4da89485c` が対象。[20 RFCの管理表](t13-rfc-implementation.md)のRust参照先56ファイルと統合記録から、**実装進度を約6割**と見積もる。これは今回の静的調査用の目安であり、合意・契約・公開条件には使わない。

各RFCを等しく4点満点で扱う。1点は実装入口と設定、2点は主要規則と状態処理、3点は主要な通常の呼出経路まで接続、4点は採択済み範囲の通常経路、旧契約、失敗時処理、復元までの実装確認。提案のみのMWA1や未採択のEXEC増枠を追加要件に数えない。規模や依存リスクの差があるため、要件単位の完成率、残工数、試験合格率、公開可能性はこの点数から換算しない。

| 段階 | RFC | 根拠・留保 | 小計 |
|---|---|---|---|
| 3点 | 0002、0003、0004、0007、0008、0009、0010、0013、0017、0018 | 実行・Job入力・Ticket、登録・G14・Court・資料供給、仕事量・停止・Pruned復元に通常の呼出経路がある。全モデル、全世代、分岐時の同一性や旧債務までの網羅は未確認。 | 30 |
| 2点 | 0001、0005、0006、0011、0012、0014、0015、0016、0019 | 移行時の鍵復旧、QF1の公開資格、世代をまたぐ乱数供給、契約別GC2認証、同時予約、実時間搬送、決済から次Jobへの循環、市場とクライアントの整合に接続・確認が残る。 | 18 |
| 1点 | 0020 | [配布設定](../../consensus/core/src/config/params.rs)のMAINNET_PARAMSでは有償TB1や世代設定が未指定。確定した初期値、実履歴に基づく移行、発効条件が残る。 | 1 |

合計49 / 80点。統合版の型検査と実行は別途必要。別会期の成功、回帰関数の件数、APIレビューは加点していない。

### 統合後のPOSITION連続移転

LLMarket `ab55aee259` とStudio `195662390d`。RFC-0016・0019 の一部を追加。点数は49 / 80点を維持。

[受理履歴](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)から同一モデルの全候補を取引ID単位で集め、署名者の推測で他の候補を捨てない。[SDKの判定](../../misaka/palw/sdk/src/moe3_position/movement/group.rs)は同じ一般口座から同じ別口座への直接移転2〜64件に限る。現契約ではモデルと署名者で通番を管理し、成功した1件だけが1進める。対象署名者の通番増分が全候補数と一致し、全件の通番が連続している場合に、元取引、期限、残高の減少と増加、許可残量を照合する。受理IDの列順に依存しない。64件は読取時の制限で合意上の収録上限に影響しない。

Studio は対象IDの額と全件合計を分けて照合・表示する。再編で受理が外れた場合や履歴不足では適用済みと表示しない。混在時の通番照合は次節を参照。個別の残高差額とWallet・WASMを含む追加版の明細は残件。型検査と実行試験は未実施。

<a id="mixed-actions"></a>
### 混在するPOSITION操作と注文台帳の照合

LLMarket `075c904e33`、Studio `4a7c01ef3b`。RFC-0016・0019 の通常の position-receipt に接続。[合意上の移転](../../consensus/core/src/palw_state_v2/moe3_order.rs)と[注文・変更・取消](../../consensus/core/src/palw_state_v2/moe3_order/batch.rs)は、受理時契約で同じモデル・署名者の次の通番に一致した成功操作だけが通番を1進める。[SDK](../../misaka/palw/sdk/src/moe3_position/movement/action.rs)は前後の通番の間を全候補で覆えることを確認。対象通番を通過し、同じモデルでその番号を書ける候補が対象だけなら消費、通過していなければ当該ブロックで未消費。別の支払者も含め同じ番号の候補が複数ある場合は通過しても帰属不明。欠損、逆行、読取上限超過では確定表示を行わない。

[CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)は署名原本、元ブロックと位置、受理ID根、前後の状態を照合する。注文は同一公開状態の注文ID・所有者・モデルを照合し、取消は対象ID、取消取引IDと受理ブロックを要求。変更は新しい注文と旧注文の取消を両方確認し、片側欠落時は一致と扱わない。再編による撤回・履歴不足で前の適用結果を維持しない。Studioは通番の消費と注文台帳の一致を表示し、個別の残高差、約定、決済、返金、出金を推定しない。旧応答を維持。混在時の資産明細、同一通番の複数候補の完全な区別、Wallet・WASMは引き続き残件。

### 独立した後続Jobの容量判定

[受付前の再計算](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)は、明示的なpipeline_version 1、全件が固定割当、個別EXEC、同じ候補の正確な需要が揃い下限見積もりがない場合に限定する。合計が容量不足のときに別の未着手Jobを次の当番へ送り、当番と保留できない全需要を同じ選択状態で再計算する。共同EXEC、単なる見積もり、従来の直列契約をこの処理で分割しない。割当・支払・署名済み予約やCourt期限は変更しない。

[署名前](../../misaka/apps/cli/src/paid_submission.rs)に保留したJobの記録と実際の需要を再照合する。aggregateAttempt、prospectiveJobs、deferredJobsで初回の合算結果と今回の負担を区別する。保留を含む判定では全件の成功を表示しない。B04・B05で最後の枠の競合、部分署名、再起動、再編、不足解消後の再開を観測する。C05の実再投資は別判定。

## 12月27日の追加統合

LLMarketのソースは `01318bab7a`、Studioは `b4da89485c`。前回の記録版 `4d0869d75f` との差は31ファイル。元の作業場所の試験結果と今回の差分の合否を区別する。

| 入力 | 取り込んだ範囲 | 持ち越し |
|---|---|---|
| 公開Testnet12 `72ee31b1dd` と記録 `8997f9c2fe` | `88cbd8fdf6` で[公開通信鍵の読取](../../consensus/core/src/palw_tb1/common_keys.rs)を移植。通常役務の3用途と独立ラウンドの2用途で、選択された登録点、割当、席、役務鍵、対象の全コミットメントを照合。原本からの保存前後に選択状態を再確認。 | 事故対応のT12XKP01、専用Fenceと `9415f60e20` の専用名簿・支払枠はT12側限定。T13には当該契約がなく、通常の鍵登録として受理しない。署名権は増やさない。 |
| Devnet issued37 | [即時配分](../../scripts/drills/t13_immediate_income.py)、[再投資](../../scripts/drills/t13_reinvestment.py)を含む対象22ファイルは共有版と全件一致。うち15件は当時のSHA-256と一致し、残る7件は更新後の共有版を維持。 | 過去の1,855件は今回のソースの合格に加算しない。第3世代以降も含む実受賞・成熟・再投資と後続Jobの観測が残る。 |
| Devnet共有版と候補ビルド | `d6b0bc989e` でN190までの15ファイルを追加。中断したUTXO複製の行照合、ローカル異常と通信・資源待ちの区別。候補 `7ded7775e3` と `38d2b43a8b` をマージし、Job共有枠の資源計算と承認ファイルの内容照合を修正。 | 旧版の検査と統合版の型検査を区別する。 |
| 統合版の履歴照会 `c3b3097631` | [RPC受理ページ](../../rpc/service/src/converter/consensus/acceptance.rs)は同じセッション内で直接読んだ経路に限定し、公開世代・先端・取込世代・剪定点・保持根の不変を照合。履歴の境界変更は再取得、先端の変更・外部経路は全取外しと接頭辞を再確認。 | 先端が継続的に変化する場合と並行照会での進行は未実測。 |
| V1・V2の突合 | [GC2分割読取](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)は公開の件数制限付き経路を再開して完了した場合だけ、資源予約できれば1件を最長300秒保持。完全一致時に1回渡して解放。取引明細と受理根は毎回照合。POSITIONは同じ接続の順次取得。 | 予約不可・競合・再起動時は通常読取に戻る。受理や入金の証拠にキャッシュ単体を使わない。 |

[履歴診断](../../rpc/core/src/error.rs)では既存の診断番号と再試行区分を維持し、8種類の原因をsourcesに明示する。gRPC、wRPCとWalletの支払照会に伝達。未確定時は支払原本と拘束を維持する。Studioを含む最終表示は未確認。

## 初回統合時の版

| リポジトリ | 統合したソース | 入力と範囲 |
|---|---|---|
| LLMarket | `e4c3da95b566e29f38574e989e44ee6a85d95bd6` | 共通基点 `56909e71ef`。クライアント保存点 `7713ee7759` と復元担当の作業保存点 `c6f2e653a9` を親とする統合コミット `6aecf8ce78` に、Pruning取込・通知等13ファイル（d4663fbe22）、さらに19時12分08秒までのIBD再試行・状態の一括保存等12ファイルを追補。基点から991ファイル。 |
| MISAKA-Studio | `b4da89485c05e4b44384d01dfe9eb36de5f98bf0` | 基点 `a79f6e5`、保存点 `f11b078` を継承し、clients50までの画面・実行系を含む。基点から47ファイル。 |

両リポジトリでローカルブランチ名は `codex/t13-integrated`。独立したGit履歴とCargo workspaceを維持する。統合後の確認はこの組合せで行う。元の作業ディレクトリのHEAD・index・作業ファイルを維持した。取得後に別担当が継続した変更は次の差分として扱う。試験DB、鍵、API応答、ビルド生成物を含めていない。

- 復元作業ツリーの変更742パスを共有側で全件照合。追補46の引継ぎ後に進んだ[追補47](t13-gc2-recovery-47.md)も共有側から取り込んだ。Gitの競合145パスはクライアント保存点と同じ内容が87、復元保存点と同じ内容が1、両方から更新されたものが57。競合を含む統合結果は共有ソースと同一のGit tree。共通箇所に旧版を重ねていない。
- clients50台帳のLLMarket 102件、Studio 47件を照合。19時09分53秒の保存点では148件がSHA-256一致、PLANS.mdは記録時点の8,719行のSHA-256が一致。19時12分08秒の取得版では147件が一致。残りはPLANS.mdとt13-rfc-implementation.mdで、復元追補47の更新分と統合記録を保全した。保存点以後の差分はLLMarket 315ファイル、Studio 45ファイルで、本体や復元の並行変更も含む。
- 統合時点の変更1,038ファイルの競合記号・差分空白を確認。Rust 754、Python 196、TypeScript・JavaScript 38、TOMLとCargo.lock計5の構文を確認した。型検査、ビルド、実行試験は別担当。回帰登録数を合格件数に含めない。

## 次に修正する箇所

優先順位は統合時の提案。通常経路の不足と実証待ちを分ける。

| 優先度 | 現物で確認した条件 | 修正・完了の目安 |
|---|---|---|
| P0　長い履歴のRPC（修正済み・未実行） | [受理ページ](../../rpc/service/src/converter/consensus/acceptance.rs)の旧版で read と finish が同じ開始点で経路を2回要求していた。[GC2の分割再開](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_checked_v1/rpc.rs)は完了時に読取位置を消費する。ページが上限まで埋まり、1回の親読取上限を超える場合、再確認が保留となり、再要求で最初の照会が再び進捗を消費する恐れがある。静的指摘。 | V1で確認数0、受理IDなし、追加履歴がページ上限超過、V2で同じ長さの完全な群を試す。安定した世代・選択枝・取込epoch・保持境界では有限回で返却し、変化時には取り外し全件と接頭辞を再検査する。 |
| P0　再試行理由の伝達（RPC修正済み） | [Consensus](../../consensus/src/consensus/mod.rs)の is_chain_ancestor_of、受理ページの枝変更、[RPC診断](../../rpc/core/src/error.rs)で失われていた履歴の種類を保持するよう変更した。 | 保留、資源不足、取込世代変更、確定破損をCLI・Studio・Walletから区別する。欠損を支払済みや残高ゼロにしない。 |
| P0　複数Jobの独立進行（個別EXECの受付を修正） | [一括の容量判定](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)と[後続Job](../../misaka/apps/cli/src/paid_submission/follow_on.rs)の署名前照合を接続。 | B04・B05で複数ホストの競合と再起動を含める。共同EXECは生成担当の一括検査を維持。 |
| P0　クライアントの資産照合 | [クライアント担当の残件](t13-client-operations.md)と[Walletの保全範囲](t13-client-wallet.md)に個別の移転・復旧記録、旧P2予約、複数端末の排他が残る。 | 複数操作を元取引、口座、nonce、受理位置と実効量へ対応付ける。Falcon復旧・旧資産移行の受領、外部履行提供者とStudioの照合を接続する。読取設定を署名権に使わない。 |

## RFC別の現在地

| RFC | 統合した処理 | 残る条件 |
|---|---|---|
| 0001〜0005 | モデル認可、規範実行、Job入力、TicketとWorkの同一性、QF1の再実行 | 版を固定した全モデルの実行・再実行・異議、再編時の一回性。既存のREVIEW_HOLDを維持。 |
| 0006〜0008 | [委任・独立回と受付](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)、[SCHEDULE票の再開](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/votes.rs)、BFT採択とG14選出 | [後継V4の先行契約](../../consensus/core/src/config/params/certified_successor.rs)、6交代・第7世代準備、旧役務の残責任、BFT停止中の既認可モデルのFinalを同一会期で照合。 |
| 0009〜0013 | Court、資料・認証、予約、CCUと報酬原資の固定 | 未回答・期限・回収、旧契約と最小GC2ごとの認証条件、再起動後の残責任。提案段階のMWA1は採択分に含めない。 |
| 0014 | [EXECの同一秒再照会と再収録抑制](../../kaspad/src/palw_round_producer/realtime.rs)、[後続注文の再選択](../../mining/src/manager/exec_refill.rs) | [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)の64枠周期は制御枠を保護。EXEC単独では最大連続63秒。現行の直接取込み上限は最大8件。全秒の正規売買や供給拡張には別途設計・採択と実測が必要。 |
| 0015〜0017 | 受賞観測、成熟・支払・再投資、上場40回と連続板、MDC-24、契約別のSlash配分 | 全6有償モデルの自然受賞からUTXO決済、次Jobまでの無人運転。[市場の前提](../../consensus/core/src/palw_gc2/mainnet_market.rs)、選択履歴に基づく発行・会計、新40/60と旧49/51の境界を照合。 |
| 0018 | Pruned IBD、履歴の分割再開、復元目録、管理DB v11。[復元索引](t13-gc2-regressions.md)は新規196・既存81、合計277件の定義・属性・packageを確認。 | 更新前停止世代を保全。旧DBからの中断再開、Archivalとの一致、複数GC周期のDB・RAM・I/Oと増加分を測る。最新の署名・曝露原本は独立保全。 |
| 0019 | CLI、SDK、Wallet、WASM、外部RPC、Studioの照会と原本復旧 | 上表のRPCと資産照合。再編と再接続で旧応答を棄却し、全入口の同じ選択点で実効量を比較。 |
| 0020 | 網別設定、発効前後の判定、隔離試験の観測手順 | [Mainnet配布設定](../../consensus/core/src/config/params.rs)のGenesis担保は空、初期モデルのartifact rootはゼロ。[公開EXEC v2](../../consensus/core/src/palw_exec_v2.rs)も無効。認可済み初期値、移行履歴、信頼起点と発効の承認が必要。 |

[全46項目](../devnet/verification-46.md)は同一固定版・同一会期で判定する。[今回の市場手順](../devnet/t13-market-rewards.md#exec-nonce-refill)を含める。初回Final、自然受賞、報酬決済、再投資、無人後続Job、全体完成、公開再現を個別に記録する。公開設定変更、署名、送金、配備、pushは実施していない。
