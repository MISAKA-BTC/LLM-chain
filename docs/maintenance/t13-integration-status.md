# T13　3担当の統合状況と残件

2026-12-27 JST。対象は本体・最小GC2復元・クライアントの3担当。実装入口、静的確認、実行結果、公開可否を区別する。**ソースを統合済み。Mainnet公開判定は保留。** [原則](../PRINCIPLES.md)、[20 RFC](../rfc/README.md)、[20 ADR](../adr/README.md)を適用し、[実装入口の一覧](t13-rfc-implementation.md)と併読する。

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
| P0　複数Jobの独立進行 | [一括の容量判定](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)の不足で[後続Job](../../misaka/apps/cli/src/paid_submission/follow_on.rs)も待つ場合がある。新規Job単体の予算保留とは別経路。 | 署名済み・未決の予約を全て差し引き、共同枠の超過を避けつつ独立して収まるJobが進めるかを判定する。B04・B05で競合と再起動を含める。 |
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
