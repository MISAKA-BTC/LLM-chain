# T12更新までの残作業指示（2026-12-08 JST・r12d基準後の統合候補を検証中）

## 12月9日　隔離R12の4台発効・通常TB1予約の実測

新規CourtとGate Cが共有するマーカーの位相・旧予約・元の期限を相互照合するR12を隔離4台に配備した。発効境界DAA 1,974の前後を正規ブロックで追跡し、blue 3,951／DAA 1,975で4台の同期・選択ブロック・PALW・UTXOが一致した。確認仕事量6・深度2、1ブロック1マーカー、旧契約とBondを維持。冷間バックアップと旧署名ジャーナル1,234件を照合した。[検証記録](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/R12_ISOLATED_VALIDATION.ja.md) ／ [正規境界・会計](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/prospective-boundary.json)

第3世代の通常TB1はリリースと証明を同じ期間に予約する。最小SmolLM2のCourt一時Mass 219,472、通常処理100,000、PANELの予約198,924だけで上限500,000を18,396超える。4台の実状態のネイティブ受付でも両順序が拒否された。条件付きの将来試算では元の広い期間に限り両順序が通った。新規有料登録は0件、旧受賞は成熟0/30、320,084,650,080 sompiが拘束中、POSITIONは0、手数料UTXOは61/61未使用。実Claimの6/2、決済、連続受賞、Courtの裁定・回収、最終公開候補と公開配備は残る。[発効後4状態](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-preparation/final-online-daa1975-native-preview.json) ／ [通常RPC](../t12-candidate-88501446/rdc-p2-live-blue3710/r12-operations/quote-surface-daa1975.json)

## 12月9日　隔離R11の4台発効と新規契約の共有マーカー

容量改定版R11を隔離4台へ配備し、正規のblue 3,944／DAA 1,971から3,945・3,946／1,972、3,947／1,973を照合した。新規契約のCourt再実行期間は3,520 DAA、論理資料保管枠は640 MiB。4台が同じ選択ブロック、PALW・UTXO commitmentに到達し、境界照合時の同期表示は全台true。旧署名ジャーナル1,234件と各台の現用DB・署名履歴を切替前に保存した。[採択](../t12-candidate-88501446/rdc-p2-live-blue3710/r11/P2_COURT_R11_ADOPTION.json) ／ [冷間保存](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/cold-complete.json) ／ [発効境界](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/prospective-boundary.json)

旧受賞は境界通過後も経済成熟0/30。320,084,650,080 sompiは全額が元の拘束UTXOにあり、POSITION・市場・役務への配分は0。次の手数料用の61 UTXOも全件未使用。R11のCourt単独照合では既存予約を含めて新規2件が収まった。Gate CとCourtは正規ブロックの同じマーカーを必要とするため、この結果だけでは新規Claimの受付を開始できない。[4台の会計](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-operations/boundary-custody-after.json) ／ [Courtの通常予約計算](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-court-preview/native-preview.json)

利用者承認を受け、新規の隔離契約に限って双方が空き位相と元の期限を照合するR12を別の作業ツリーで実装中。基準履歴はblue 3,947／DAA 1,973、候補の適用境界は1,974。確認仕事量6・深度2、旧予約、反証権、Bond拘束、1ブロック1マーカーを維持する。新規Claimの実受理、受賞後のPOSITION増加、二件目の連続受賞、未決Courtの裁定・実回収、公開配備は未完了。

G07では安全状態を覆う履歴を持つR10の実DBから再起動し、DAA 43,244でsafe／finalized状態と、以前の保存点で前進したpruning pointを照合した。DAA 74,922の長時間試験では、試験コードがpruningのblue scoreをDAAと同じ単位で扱い、照合できる期間を通過していた。二つの長時間陽性ケースは未完了。[実DBの照合と試験条件](../t12-candidate-88501446/rdc-p2-live-blue3710/g07-native39-frontier-review-20261209/G07_NATIVE_SETTLEMENT.ja.md)

## 12月9日　隔離P2発効後の実測と次の切替点

隔離P2は4台でDAA 1,856に発効し、1,857でも同じ状態を確認した。世代3へ引き継いだblue 3,943／DAA 1,971の固定先端を再照会したところ、4台の選択先・UTXO・PALWは一致し、先端の鮮度低下で同期表示はfalse。旧Claimは成熟0/30、320,084,650,080 sompi全額が元UTXOに拘束され、POSITION・市場準備金・役務への支出は0。凍結済み署名履歴1,234件は全件照合し、現用側では1,222件が同一、12件が元内容を保った追記だった。[発効境界](../t12-candidate-88501446/rdc-p2-live-blue3710/boundary-result.json) ／ [4台の最新会計](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/four-node-current-20261208T225402Z.json) ／ [署名履歴の照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/journal-check-20261208T230846Z.json)

利用者承認範囲は、新規契約に限る再実行期間と資料保管枠の実測・改定・採択・隔離検証まで。旧契約は元の予約と期限を維持する。最小の新規SmolLM2仕事は9回の再実行を予約し、資料予約は1件180,898,184 B。既存R10総枠134,217,728 Bでは1件も収まらない。比較対象の新規案は6,144 DAA・総枠640 MiBで、同時3件時の旧予約を含む資料使用量は562,784,112 B。旧実Claimの再実行で4ルート・Ticket・98箇所を再現し、実TRACEは343,216,384 Bだった。この同一TRACEの独立コピー1・2・3本と旧予約相当のファイルを物理書込みし、再マウント後に全SHA-256を再照合した。実登録・自然当選・経済成熟はそれぞれ別の検証項目。[設計比較](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/registration-patch/capacity-design-3943/report.json) ／ [実SmolLM2の再実行](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/offline-smol-20261208T225741Z/result.json) ／ [保管と復元](../t12-candidate-88501446/rdc-p2-live-blue3710/storage-rehearsal-20261209/measured-p31tklmx/result.json)

R10のG09はIBMの正規DAGを隔離再生。DAA 24,338から24,620まで側枝込み578本体・564受理群・7資産状態を照合し、旧版を24,338に復旧した。観測時の未決Courtは0件。G10はIBMのnative Linux x86_64上で更新・復旧、953ファイルのバックアップを照合し、旧版24,338とR10の24,620から正常起動・終了した。Linux候補の埋め込みcommitは隔離用 `1708b0dd97fb155b3f1cba04b662e1c5695f428d`。最終公開commit・digestでの再確認は残る。G07はR8のDAA 61,489の実DBからR10で再開し、pruning point前進後も元のnonceの子を受理。DAA 74,922の決済 `FrontierNotCovered` は未解決。[G09](../t12-candidate-88501446/rdc-p2-live-blue3710/g09-ibm-history/rdc-cold-resume-20261209/receipt.json) ／ [G10](../t12-candidate-88501446/rdc-p2-live-blue3710/g10-ibm/artifacts/r10-native-recovery-verified.json) ／ [G07保存点](../t12-candidate-88501446/rdc-p2-live-blue3710/native39-r10-r8-checkpoint-lcjujqfo/receipt.json)

## 12月8日の再開記録

**現行候補R8では、旧P1の4 DBを冷間保存点DAA 1,802から個別・同時に復元し、1台の停止・再起動後も全4台の選択状態・UTXO・Bondが一致した。P2採択原本が未入手のため、公開判定は保留。** [4台復元の実測](../t12-candidate-88501446/rdc-g06-r11-20261208/p1-repeat-final-candidate/20261208T134051Z-cb4db670f504-imarwsy_/final.json)

- R8のCargo入力は6,286件、digest `7ffb2c7ade3cc1f8cfcfe3adf7e9d3f250c42e12108d61f0fa17b356a3ce6a6e`。通常PALWのテンプレートが親状態を読めない間は再取得を要求し、復元後に正しいルートで子を受理することを確認した。Rust回帰893件と実DB保存点からの復旧1件が重複なしで合格。独立Claim・決済・2量子の長時間3件は同じ実行体で22:36〜22:39 JSTに開始し、経過と終了判定は集約証拠に記録する。[R8集約](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/result.json) ／ [長時間3件のDAA・pruning進捗](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r8/observed-progress.jsonl)
- 12月9日02:40 JST、2量子版はDAA 61,489で終了101。選択親を固定している間にpruning pointが正規に前進し、1,200件の差分を反映した。監視用の試験コードが同じ選択親でのpruning point変更をエラーにした。RocksDBの公式保存点と親・UTXO commitment・時計・nonceを保全した。決済版と独立Claim版はこの観測時点で継続中。[保存点の記録](../t12-candidate-88501446/rdc-g06-r11-20261208/fixed-native39-r8/two-quantum/attempt-1/failure-checkpoint.context.txt) ／ [試験別の終了結果](../t12-candidate-88501446/rdc-g06-r11-20261208/r8-candidate-verification/result.json)
- 現用旧P1は別プロセスが運転しており、12月9日00:57 JSTに先端の鮮度低下で全台同期false、01:42 JSTにDAA 1,856へ進んで回復した。02:46 JSTには4台の選択先端DAA 1,971、接続3/1/1/1、全台同期trueを確認した。22:21時点に元journal 1,148ファイルの全バイトが保持され、8ファイルに正規追記、43ファイル新規を確認した。候補比較には別の凍結DB・時計を使用する。[journal照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/legacy-fleet-restore-20261208T0650Z-complete/external-journal-prefix-and-format-20261208T1320Z.json)
- R8で旧G06の正規4 DBの複製を個別・peer 0で起動し、1 LMCの移転、5件×4台のEVM receipt、正規ブロック・過去残高・nonce・出金UTXOを当時の実送金記録と照合した。[4 DBのRPC読戻し](../t12-candidate-88501446/rdc-g06-r11-20261208/g06-r8-v5-closed-reads-20261208T154348Z/result.json)
- P2は採択済みmanifest・発効DAA・確認仕事量・確認深度、G09は旧保存点24,338から24,619までの正規履歴、G10はネイティブLinux x86_64公開環境を要する。公開配備・fence発効には別途明示承認が必要。[G01〜G13の条件と証跡](../t12-candidate-88501446/rdc-g06-r11-20261208/gate-evidence-map.md) ／ [検証記録](PLANS.md)

## GC2 通常経路の実装と固定候補の検証（2026-12-08 JST）

新規の隔離profile 2用に、通常CLIの入場と資金確保、公開workerと共通Panel、選択履歴、Court、成熟・精算を接続した。候補は既存の作業ツリー上で固定した。下記の証跡はMac上のテストとビルドの結果である。既存4 DBへのprofile 2導入とG01〜G13の実動受入は保留中。

| 通常経路 | 固定候補の実装 |
|---|---|
| PLAN3・DEAL2 | `palw gc2-plan` で元条件と5件の承認を用意し、`palw gc2-deal fund-plan` で入場料を用意する。受理後は `inspect`、4席のdealerとBond所有者それぞれの `sign`、8署名を照合する `fund` に進む。新規PLAN3と該当するDEAL2は実際の収録元ブロックのSecurityParentに署名し、後続の受理時点でも元のBondと選択枝・残高・期限を再照合する。 |
| 公開段階・Panel | VSS、PREP、CLOSE、CONSENT、release batch、CERTの各署名イベントを元の窓と用途別予算へ結び付ける。実UTXOの消費額と同一スポンサーのお釣り・receiptを受理時に同時保存する。独立workerが支払済みCERTを発見し、選択された仕事を登録済みHEX64で再実行する。署名journal、票の収集、C1の通常手数料取引と、元期限後の拘束解除を接続した。 |
| 履歴・Court | 認証済みの受理履歴からSecurityParentとconfirmed headを選択する。選択枝の経済receiptと観測済み証明を区別し、確定先端をUTXO・PALW・EVMと同じ永続更新で保存する。Courtは元期限内の同一証明に実署名した席の和集合から重複回収を除き、元の申立に49%を通算する。新規契約で元容量に予約した1,195 Bを最初の有効なFaultReceiptへ振り替える。 |
| 成熟・復旧 | 元の報酬UTXO・Claim・仕事・自分のC1を再照合し、選択された独立の確認仕事量と深度を満たすと成熟する。長い履歴は元の読取り上限内で複数回に分けて保存済み差分を戻し、受理済みSecurityParentと状態rootを段ごとに照合する。4 DBの事前診断は元のBMR1 lot・用途別拘束・期限、署名登録、実資料と欠損をDBごとに列挙する。 |

**検証対象**はGit HEAD `88501446af6a73820979581c89bbf532aecb8577` の作業ツリー。追跡済み・未追跡の対象全体 11,550 ファイルのSHA-256一覧digestは `34466dfe4b90229399e216e1b3461fca11b553cc5318d6dff6e44ce96e365a43`、Cargo入力 6,285 件のdigestは `d81829d1d5757a9d176a4f02ca85bceba1d7791b8bfffc571d2424b88c74ca04`。ビルド・回帰前後に照合した。検証後は結果を記す PLANS.md と T12_CODEX_HANDOFF.md の2文書を更新した。旧版での221件＋14件は、今回のテスト実行に含まれる。

- 隔離Node・CLIと関連Rustテストの型検査、プログラムのビルド、CLIコマンド入口の確認が合格。固定したテスト実行ファイルで 682 件が合格、失敗0件。内訳はnative 32件、core 252件、grpc 1件、flows 2件、p2p 2件、rpc 5件、wrpc 1件、daemon 7件、private 2件、cli-library 8件、cli 349件、remote 21件。標準実行で測定用 2 件を除外し、このうち実SmolLM2による既存HEX64回帰1件を追加実行して合格。実Qwen2.5 A16ファイルを必要とするモデル登録回帰1件は未実行。CLIのRustテストスレッドには16 MiBを指定した。
- 4人の署名者による重なる2証明から仕事を1回だけ計上し、裁定時に4席の合計400を回収して申立人196・焼却204を検証。別の成熟回帰では2つの異なる確認仕事を選択履歴から開き、報酬UTXOの支出、MuHash更新、元の親への巻き戻しを検証した。数値は隔離テスト用。
- Studio UIの型検査・204件の回帰・67ファイルの本番用ビルド、Studio Rustランタイムの型検査・ビルド・起動ヘルプ確認、報酬のRust回帰2件が合格。Studio UIのdigestは `d7f340f7e8fe61c769872a4e77c465e64e0f22b74430869aa29787d557a41392`。
- 署名済みjournalは4台で292/280/291/285件、全1,148件の元ファイルを再照合。稼働中の旧4台は同じtip、DAA 1802 / blue 3605、PALW・UTXO一致、全台 `isSynced=false`。profile 2の発効DAA・確認仕事量・確認深度は未指定。4 DB起動、Studio独立2利用者の実受賞、重複責任3件・実回収・成熟後支出、実運転の再起動・reorg・IBD・GC・容量/通常速度は未検証。G09の正規履歴、G10のネイティブLinux x86_64証跡も未取得。

[固定候補の一覧](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/gc2-verified-r11-summary.json) ／ [Rust回帰の個別結果](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-20261208T055002Z-tests/result.json) ／ [実行ファイルとCLI確認](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-bin-20261208T061326Z-artifacts/result.json) ／ [実モデル再実行](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/t12-remote-gc2-verified-r11-20261208T055002Z-tests/cli-registered-smollm2-real-model.json) ／ [Studio runtime](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/studio-runtime-candidate.json) ／ [旧4台の再観測](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/four-existing-before-after.json) ／ [署名journal](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/final-original-journal-integrity.json)

### 隔離GC2の4 DB事前診断ログ

既存の入力JSONに任意の `inventoryReport` を追加すると、指定した新規ファイルに version 1 の JSON Lines を出力する。未指定時は標準エラーに出力し、成功時の標準出力は従来の集計 JSON を保つ。入力ファイルの SHA-256 ピンは、その変更を含む実ファイルから計算する。例は `"inventoryReport": "/absolute/path/predecessor-inventory.jsonl"`。各行の `database` は 1〜4、全体比較は 0。最後の `inventoryComplete` が存在するか、4 DBの比較と運用者が指定した bootstrap が一致するかを別々に読む。

`bmr1Principal`、`bmr1Lot`、`bmr1PurposeLock` は元の出資出力、用途、残高または上限、保持状態と終了期限を記録する。`nativeAuxiliaryRow` と `nativeAuxiliaryBytes` は各ネイティブ行の実キー・値を保存する。各チャンクは subject、part、byteOffset と totalBytes で並べ、hex を復号すれば元の格納 bytes を復元できる。`signedExecRegistration` と `signedExecBytes` は実行開始期限、登録者、funding、accepted close とそのキャリアを記録し、登録本文・所有者署名・存在する資金提供者の署名を同じ方法で再現できる。

QF1 の期限と未決Court、各 provider の同意・manifest・実ファイル・所有者証明、通常の claim capture、署名ジャーナルも個別に出力する。missing、unavailable、invalid、blocked は個別の診断であり、別のDBや他の obligation の検証も続ける。チェックポイント、必要な原資料、または元の登録記録を読めなければ、成功の証拠は発行されない。JSONLは観測記録で、manifest やDBへの投入データではない。内容は公開前の保管資料を含み得るため、既存証跡と同じ場所で管理する。

## 固定候補の検証前に記録した実装経緯（12月8日）

新規の隔離契約で採択した条件は次の5件。

1. 新規契約の元容量の内側に FaultReceipt の恒久記録を最大1,195 B予約し、最初の有効な裁定で振り替える。
2. 共通Panelは本人とBond所有者がGate C席数にも署名する。総担保を席数で割り、端数は席番号順に配る。G14の1件と各Gate C席を元期限まで予約する。同じClaimのG14承認者は当該Gate Cから除く。
3. PLAN3の条件付き予約は実DAAの進行に従い、署名窓の重なりを7項目すべてで計上する。選択された実ブロックで支払が成立した段階だけを消費に数える。
4. 隔離profile起点は4つの既存DBごとに元契約・未決責任・用途別拘束・資料の実体と元期限を同じ版で再検証し、全台と既存commitmentが一致して採択する。
5. 回収対象は元期限内の選択枝にある同一証明の実署名者の和集合。重複署名・同一席を1回だけ数え、49%配分は元のCourt申立ごとに通算する。

実装中の候補には、PLAN3受付から実ブロックの手数料差額・お釣りを引き渡す8パッチ、P2署名と席別責任、合意履歴・confirmed headの保存、GC2成熟の証跡と4 DB監査入口が入った。コードの導入と候補による実行結果を区別する。以前の221件＋14件は以前のソースに対するもの。

既存バイナリの4台では異なるRocksDB IDとpeer IDを確認し、全台 blue 3605 / DAA 1802、同じtip・PALW・UTXOで importStable=true、isSynced=false。4台の元署名journalは292/280/291/285ファイル（計1,148件）を既存の台帳で照合した。新バイナリによる4 DB起動・成熟後の実支出・実回収・Studio独立2ユーザーの受賞はまだ実証されていない。[4台の観測](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/four-existing-dbs.json) ／ [journal照合](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/original-journal-integrity.json) ／ [統合パッチのハッシュ](../t12-candidate-88501446/rdc-gc2-completion-20261208T0330Z/publication-integration.json)

以下を新しいCodexチャットの作業指示として渡す。G01〜G13の合格条件は GOALS.md「T12更新候補の隔離検証」を正本とする。目標は単一の隔離4ノードで通常経路のG01〜G13を検証し、公開T12の更新候補と隔離更新・復旧手順を完成させること。合否と証跡は PLANS.md に残す。公開配備・接続・送信・資金支出・fence発効・REVIEW_HOLD解除は別途承認事項。

## 12月8日 RDC実装分（既存221＋14件の後）

この節は下表の**実装状況の差分**。G01〜G13の合格を追加するものではない。最新の入力digest・変更ファイル・検証結果は [integration.json](../t12-candidate-88501446/rdc-t12-award-20261208T0304Z/integration.json)、実装と次の検証手順は PLANS.md の「RDC：GC2の通常受付・精算と観測」を参照。

| 通常経路 | 実装したこと | 合格まで残ること |
|---|---|---|
| PLAN2・DEAL2／公開worker | 元の全支払入力のロックを復元時に照合。未資金の枠が別の資金確保済み枠を止めない。PLAN2/DEAL2の通常入場料は実入力－全出力、他の役務用ロックからの流用を拒否。CLI Draft/Inspectは署名済み単価・単位・窓・予約額を表示。 | VSS、PREP/CLOSE/CONSENT/CERTそれぞれの実署名取引の支出・同一スポンサーのお釣り・receiptを同一deltaで確定。入場料をその証跡に使わない。 |
| Panel・資本 | 通常PANELのポリシーを元EXECと候補DAAに結合。保存済み署名の親から選択枝の直接の子を検査して再起動復旧。既存の責任lotを壊す競合予約を台帳変更前に拒否。 | GC2共通Panelの通常登録・元G14席を除く抽選・予約解放・再編復旧、Courtでの実回収。 |
| 履歴 | 有償TB1読取りを確認済み台帳先端・永続世代・状態commitmentへ結合。版分岐前に過去headerのhash/DAAを照合し、同一端点でも受理リンクを要求。 | 実署名を再認証するresolverからP2P・再選択・SecurityParent・confirmed head保存までを通す。 |
| 受賞・Court・Studio | GC2は64バイトAttemptに対応する(Claim, work)消費記録で受賞・D分失権・復元・終端解放を照合。旧契約は旧形式を維持。選択枝の自分の証明書、Court裁定後の精算待ち、実際のD分没収を区別。 | 深度・認証仕事量・SecurityParent・受理位置付きFaultReceiptを成熟と結ぶ。4台・Studio独立2利用者で実受賞、反証・精算・再起動までを実測。 |

Studio UIの型検査と報酬表示2件は終了0。当該Rust差分は構文確認まで。候補の一括ビルド／統合Rust回帰／既存4 DBでの新候補運転は未実施。既存バイナリ4台の再観測は blue 3605 / DAA 1802、先端・PALW・UTXO commitmentおよび親状態root一致。全台 `isSynced=false`、peer数は38120番から順に3/1/1/1のため、同期条件を含む実動検証は未合格。[4台の観測](../t12-candidate-88501446/logs/rdc-fleet-checked-20261208T030359Z.json)

候補入力はNode 6,241件（`03774761912e4388051c0981dc5ed8c13149fa7b4f639059aa4d4a301dcc6b9a`）。変更36ソースのうちRust 32件は構文検査成功。連続受賞の読取り監査ではGC2の完全なAttempt、元署名と実責任lotを照合し、RPC親とSecurityParentが異なる辺では合格を返さない。[監査差分](../t12-candidate-88501446/continuous-awards-audit-20261208T031610Z/verified.json)。旧4台の先端はノード自身の時計で約3時間38分前、profileの鮮度上限2時間12分を超える。[同期診断](../t12-candidate-88501446/logs/rdc-fleet-sync-freshness-20261208T032347Z.json)。

## 現在地と最初の実行

**r12dの基準203件は全合格。新しい統合候補は検証中であり、全ゲート合格ではない。** ユーザーは本チャットでの継続と別チャットの追加作業停止を選択した。同じMacのソース編集・同targetのビルドは主担当へ集約する。

- r12d後の初回統合回帰は **213 PASS / 1 FAIL / 0 ignored（214件）**。旧203件と元funding再認証6件は全合格。追加したGC2成熟保留試験1件は、fixtureのcanonical Final/Work/一回消費owner不足でcold restoreが失敗した。本番検査と全状態比較を維持してfixtureを修正済み。結果: `../t12-candidate-88501446/logs/funding-maturity-verified-regressions-20261208T004026Z.json`。
- PLAN2通常受付・原子保存・元署名再認証、typed historical owner、GC2 virtual publication v2、上記fixtureを同じ候補へ統合した。旧PLAN1へ新保存条件を遡及しない互換修正を含む。現在の6,238入力ファイルのsource digestは `b403bb96839a6da060a65cee777eaf32f244e07b2383181ab5dd7d50caf121b8`。Node型検査は終了0（約112秒）。core/remote対象回帰は **221 PASS / 0 FAIL / 0 ignored**、実行中のsource/binary不変。結果: `../t12-candidate-88501446/logs/funding-maturity-verified-regressions-20261208T012453Z.json`。native保存・復元テストはビルド中であり、実行成功とはまだ記載しない。直列実行記録: `../t12-candidate-88501446/logs/plan2-history-validation-batch-20261208T010320Z.json`。稼働中にソースや同targetへ追加変更しない。
- Studioの報酬照会を接続先ごとに無効化・再取得するUI差分は型検査終了0。Runtimeの同時受付制限・キャンセル/設定エラー後の解放は対象2件合格、source/binary不変。結果: `../t12-candidate-88501446/logs/studio-paid-rewards-verified-20261208T004225Z.json`。実Claim・reorg・独立利用者2名の受賞実動は未合格。
- G09は保存host95/IBM両DBともDAA24338までで、24339観測点・24618 headerが無い。24619以降までの正規DB/DAG取得元はユーザー確認でも未確認。G10はnative Linux x86_64端末/CI未確保、Macと既存Linux VMはARM64。両ゲートは未合格のまま、依存しない作業を続ける。
- 既存4 DBの新候補復元、通常worker実動、G01全体は引き続き未検証。公開配備・fence発効の承認手順へは進まない。

- HEADは `88501446af6a73820979581c89bbf532aecb8577`。多数の既存差分を引き継いだdirty開発候補であり、配布用の最終commitではない。
- r11の型検査・core/remote対象テスト用ビルドは終了0。入力目録6,229ファイル（.rs/.toml/.lock/.py/.sh）のdigestは `51fc8bd330232a716f1a4d1eca4a6b32c76b6e14e4469c5442f129880919f020`。2026-12-08の再開時に現ソースとの一致、生成パス、mtime、Cargo fingerprint、現存binary SHA-256を照合した。ビルド時点のbinary SHAはr11記録に無いため、過去digestと一致したとは記載しない。
- r11の既存core/remote binaryで対象203件を実行し、**201 PASS / 2 FAIL / 0 ignored**。ソースとbinaryは実行中不変。結果は `../t12-candidate-88501446/logs/t12-r11-verified-regressions-20261207T194323Z.json`。旧117件は引き続き旧候補の証跡に限る。
- 失敗1は正規LockedAwardの最大Borsh長が5,921 Bなのにproduction capとprofile受付を5,905 Bとしていた16 Bの算定不足。共通定数・profile検査・5921/5920と旧不足範囲の境界試験・RFC-0016/0020を訂正した。既存codec・署名済みmanifestのbytesやIDは変更していない。失敗2は試験fixtureがSourceTermsのsubsidy額へsource DAA=40を誤挿入したもの。元のcoinbase=100/subsidy=100の予約を保持し、検査・保存則を維持した。
- 修正は3 Rustファイルと2 RFC。pre/postimageと差分は `../t12-candidate-88501446/r11-regression-fixes-20261207T195106Z`。この時点の入力目録digestは `f2314cad6d534f41ec9fe2da6417ff6c7e6b9d2275d8d4af614234b3d48cd373`。r12/r12bは12 GiB容量guardで中断したが、非incremental設定のr12cビルドは終了0（1192.95秒、source変更なし）。203件は **202 PASS / 1 FAIL / 0 ignored** となり、custody上限の修正は合格した。結果は `../t12-candidate-88501446/logs/t12-r12c-verified-regressions-20261207T204202Z.json`。
- r12cで残ったworker forfeitureの再生比較は、fixtureに通常cold restoreと同じ `rebuild_v15` を適用して解消した。本番会計・replayと全状態のapply/revert比較は維持。初回r12dは容量ガード停止、再試行は同一入力digestで終了0。
- 基準r12dの対象回帰は `../t12-candidate-88501446/logs/t12-r12d-verified-regressions-20261207T233632Z.json`。同じ入力と成果物を照合できる場合は再利用し、通常経路の残接続を進める。12 GiBの実空き下限を維持し、同一targetの重いCargo処理は直列にする。
- r12d再試行のソースdigestは `eea6c0db0361d8a031ef5c08f6d1cb8c5e85f90dc957128d44f4627b88b26b3f`。core SHA-256は `939fb2450b9c284a28f0d554389d10b0407b7e799ae358ca3fb4bbc50afdb7eb`、remoteは `196bc5d6b592629e653d044de10f1daed66b606ddefa90b8c064091c656c701a`。ソース・バイナリは回帰中に不変。

## 再開監査で確定した接続状態

- **G05の既存v5処理は接続済み。** 実入口は `moe3_award/maturity.rs::advance_deferred_maturity`。通常processor・templateはrules検査→PALW/Court/成熟→UTXO commitment検査の順になっており、cold startとpruned importにも照合入口がある。旧説明の「非manifestでUTXO commitment検査が先行」「成熟sweepそのものが未接続」は現ソースに合わない。実動合格は別に必要。
- **完全なGC2成熟述語は未接続。** GC2 source/Openingを認めた場合は旧成熟経路へ降格させず、D-only処理後も原資をロックするguardを追加した。自分のGate Cだけでは解除しない。 自分のGate C認証、認証済み後続仕事量・深度、同じSecurityParent系列、合意FaultReceiptの判定が成熟入口へ入っていない。現通常extrasの `gc2_selected_certification` は `None`。RFC-0015の成熟述語を満たす接続が必要で、旧G14アンカーとsafe_frontierだけの処理を新GC2の成熟合格としない。実動での前払い発生を確認したという意味ではない。
- **GC2認証のP2P/履歴選択/保存は未接続。** 4つのcertificate APIとpublication/freezestatement/withpublicationの3 APIは既定 `Unsupported`。Observed/CertifiedCreditIndex、select_certified_head、stage_gc2_batch/publish_gc2_committedの通常consumerが不足する。Original入力は通常検証・templateへ接続済みで、accepted-link保存とconfirmed-head/virtual sidecar保存を混同しない。
- **通常公開workerと共通Panel登録も残る。** PLAN2の通常受付・保存・元fundingの再認証は統合候補へ接続済み。通常CLIでの生成、元fee消費・お釣り、公開VSS・Ready・資格確定・PREP/CLOSE/CONSENT/CERT、共通Panel資格と予約選定を引き続きつなぐ。現workerのprivate exchange/cross-checkを公開処理完了と数えない。
- **Studioの第2世代試験driverを接続済み。** `drive_generation2_shared_studios.py` は元の有限fee認可を `--close-authority` で常駐archive providerに渡し、封印済みpacketと4台のmempoolを読み取り観測する。旧CLIの `--close-authority` 未搭載による認可・時計進行前の停止を確認済み。別チャットが開始していたCLIビルドは09:13 JSTに成功終了したが、その後の本チャットの全差分を含む成果物ではない。最終統合CLIを一括ビルドし、候補CLIでの4台実行でG02/G11を評価する。報酬表示も暫定受賞・認証待ち・認証済み未成熟・成熟・Fault停止・確定不能へ接続する。

## 最初に確認すること

- Node作業ツリーは `/Users/wata/Downloads/palw-testnet-work/mac-devnet-2b67d21d6`。HEADは `88501446a` で、多数の作業中差分と未追跡ソースを含む。先に AGENTS.md、GOALS.md、PLANS.md末尾、現行PRINCIPLES・RFC・ADRを読み、git statusと既存の変更を確認する。作業をresetしたり別の版へ置き換えたりしない。
- 実行環境は同じ親ディレクトリの `mac-devnet-short-court-rolling-three`。2026-12-08 04:39 JSTの読み取りでは4台のblue 3605／DAA 1802、tip・PALW/UTXO root・identityが第2世代合同PREPAREDのbaselineと一致したが、全台isSynced=falseで厳格fleet検査は未合格。**04:47:25 JSTに4台はSIGTERMを受けてshutdownし、04:56 JSTには旧PID不在・RPC全拒否を確認した。送信者・理由は未特定。今回の作業ではnode停止操作を行っておらず、後のr12容量ガードとも別事象。** 06:13 JSTにも対象node停止を再確認した。その後、08:46 JST台に既存バイナリで同じ4 DBを起動し、blue 3605、PALW/UTXO root、時計、virtual DAAが保存基準と一致し、全台RPC同期済みを確認した。証跡は `four-node-generation-2-prepared-restored.json`。EXEC closeはblue 3642、PANEL closeはblue 3690。再開時はプロセス・時計・同期・tipを再照合する。比較基準は `evidence/generation2-candidate-handoff-baseline.json`。
- Studio利用者3名の費用入力54件、後継ROLE復元、PANEL・EXEC Ready、登録前の接続復旧は証跡あり。新しい候補での登録・Original・G14・Final・受賞は未合格。過去のblue 2972は取引本文に入っても正規PANEL受付が0件だった。
- 同じ4 DB、鍵、署名journal、share曝露記録、旧Court予約、モデル資材、Cargoキャッシュ、証跡を引き継ぐ。重いCargo処理は直列、実空き12 GiB下限。Studioは既存checkoutまたは1つのcheckoutを使う。Node作業ツリーやDevnetを増やさない。
- 既存 `local-nodes.json` の4台argvには `--gc2-isolated-profile FILE SHA256` が無い。GC2実装・復元条件を揃えた後に、元DB/契約を保全して独立manifestを明示的にpinする。過小capの既署名manifestを同一profileのまま自動改訂しない。
- 2026-12-08の容量整理では、12/6生成の旧2 group・512個の単独 `.rcgu.o` だけを、保持rlibの同一object・SHA・inode・非使用を照合して除去し、実空き約2.74 GiBを回復した。現行binary、rlib、rmeta、fingerprint、incremental、DB、鍵、モデル、journalを保持。証跡は `../t12-candidate-88501446/logs/r11-rebuild-cleanup-20261207T195301Z.json`。追加整理は同じ事前照合を要する。
- r12/r12bではr11と異なるincremental設定が約5 GiBを追加した。未完working 259 file・未完object 1件と、保持rlib内の同一bytesを確認した旧consensus 512 objectを整理し、さらに実空き約4.03 GiBを回復。完成済みcacheを保持した。証跡は `../t12-candidate-88501446/logs/r12b-verified-capacity-recovery-20261207T202111Z.json`。以後、今回のcore/remote対象ビルドは `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` を明示し、同target・featuresを使う。`run_remote_validation_recorded_env.py` はenv・runner SHAを記録し、開始時14 GiB／実行中12 GiBを要求する。
- 初回r12dでは開始条件を満たした後にも実空きが急減し、停止時11,176,374,272 B、06:13 JSTには10,288,365,568 Bとなった。原因は未特定。未完working/tmpは残っておらず、対象testの未完object 1件（割当4 KiB）だけでは不足を解消できないため追加削除は行っていない。完成済みcacheの圧縮・削除も行っていない。その後、不要な旧incrementalキャッシュ2件を整理し、再試行は容量ガード作動なしで完走した。終了時の実空きは約23.84 GiB。初回急減の直接原因は未特定のため、次の一括検証でも実空きの時系列を採取する。

## 分担と実装順

主担当は統合・ビルド・4ノード運転を一元管理する。独立する実装は必要に応じてエージェントへ分担し、ファイル所有範囲と受入条件を先に合わせる。共有箇所の編集は主担当へ集約する。実装と試験準備を並行し、担当ごとのビルドを繰り返さない。以下①〜⑤は担当分類であり、順次完了を要求するものではない。GC2対象のG05最終合格は、後述の「GC2の次接続順」④に依存する。

1. **通常採掘とStudio（G02・G03・G11）**
   通常mempoolとtemplateに統合済みのOriginal 4取引の候補供給・一括選択をレビューする。初回選択漏れ、複数ユーザー、Mass制約、補充、再送、reorg、他用途のreferenceと資料応答の優先を確認。Studioから通常RPC・workerで、PREPARED、有償登録、EXEC証明書、実SmolLM2推論と自然抽選、Original、PANEL、G14選出1席による完全再実行、Final、受賞、Ticket一回消費、報酬表示まで接続する。4台のPANEL受付を本文包含と独立に照合し、先行予約と後継ROLE認可を同じ台帳で確認する。まず連続2件、続いて先行責任が残る3件以上と容量上限での正常拒否・解放後再受付を確認。独立した2利用者が別の鍵・認可・journalを使用し、誤network/profile・古い証明書・異なる受取人を拒否する。Studioの鍵・mnemonicは利用者側に保持し、受賞後のRPC切断・再起動・接続先変更・重複・期限・reorgでも報酬帰属を照合する。
2. **Courtと経済（G04・G05）**
   通常の資料搬送・要求応答・元期限による裁定・責任Bondの減額・実回収・配分・責任解除・資料GCを接続する。元契約内の分割申立と二重回収の拒否を実台帳で確認する。期限別共有容量は最遅の適格申立、段階依存、マーカー、compute/transient/storage Mass、検証量、保持stock、応答資金を使って検証する。G05は `moe3_award/maturity.rs` を実入口とする有界cursor・継続探索、通常processor/template、PALW/UTXO/MuHash候補、cold start/pruned照合までソース接続済み。`maturity_candidate.rs` と `paired_fill.rs::unique_settlement_slot` を利用する。残りはGC2の合意認証receipt・仕事量/深度・SecurityParent・FaultReceiptを成熟gateへ接続し、通常受付/再生での同一結果、部分残額・失権・実支出・pruned復元を同じ4台で実証すること。原資版v1とv2はCourt v5と別軸。旧v1にv2期限後burnを遡及せず、元期限・役務plan・未配分額を保全する。会計は実支出・POSITIONまで確認する。失権は採択済みD-onlyの範囲を検証し、追加legへ拡張する場合は別途判断を求める。
3. **GC2の通常経路（G12・G13）**
   接続済みの通常Original入力と、認証receipt・可逆journal・snapshotの部品に、採択仕様で認証した通常のWorkContext、Original/G14、認証票および残る通常認証経路を接続する。選択carrierへの包含に依存しない認証伝播と、実効acceptance order・SecurityParent・認証済み仕事による履歴選択・復元を接続する。通常processorまでの認証入力は、実ブロック・署名・accepted historyに接続したことを呼び出し元と実動で確認する。既定 `Unsupported`、`None`、scratch差分は未接続として扱う。PLAN2スポンサー、元手数料予算、VSS相互検査・異議・READY・資格確定、PREP/CLOSE/CONSENT/CERT、Panel参加と予約選定を通常workerでつなぐ。初回の3/4 FreezeConsentは新規契約の割当固定に限定し、確定や経済成熟の代用にしない。公開処理の支払い予約と通常受付時の入力・お釣り確定、再起動時の元採用取引と署名の再照合まで通す。認証の厳格な履歴解決、再選択、confirmed-head sidecarの原子的保存・起動監査、pruned IBD搬送を接続する。旧Original/G14から暗黙に昇格させない。現行RFC-0011/0015/0016/0020を正本とする。`../t12-candidate-88501446/g13-header-preimage-preflight` は過去の検討資料であり、既採択のheader・順序・認証形式・Court処理順の再承認は不要。初稿の `T12_PENDING_PROTOCOL_DECISIONS.md` にあった不足記載を現在の保留理由へ戻さない。wire番号、採択済みprofile・境界、取得順とCourtとの適用順で正本に定義がない場合は根拠を明示して判断を求め、独立作業を継続する。G12は同一GC2 Claimの暫定受賞から独立した後参加者の反証・裁定・責任Bondの実回収と配分までを4台の選択枝で追跡し、G13はGC01〜GC26・該当CTと4台の再起動・reorg・IBD後一致を確認する。旧Gate Cは旧契約互換、現行GC2の扱いは採択済み正本に従う。
4. **復元・容量と関連回帰（G06・G07・G08）**
   既存LMC/EVM成功証跡を使い、最終候補の関連回帰を行う。送金・入出金・deploy/call/revert、gas・nonce・receiptを台帳と照合する。各工程途中のrestart、通信切断・再送、reorg undo/redo、archival/pruned IBD、非genesis pruning、複数GC周期を確認。4台のtip・root・UTXO・会計・予約・責任lotを照合し、署名journalとshare曝露記録は非巻戻し。実ブロック生成速度、容量、CPU/GPU/RAM、ディスク・WAL・TRACE、P2P・保持stockを測り、長期負荷での容量飽和と元期限での解放を確認する。100倍設定のVSS区間は実効73.66倍だった。高速区間と実計算・搬送区間を別に計測し、最後はT12の通常時計・features・容量で確認する。
5. **履歴と配布候補（G09・G10）**
   公開T12の保存済み2 DBはDAA 24338で状態・資産の比較済み。24339以降から旧発効DAA 24618を越える正規履歴の再生入力は未確認。保存済み設定評価や点の観測JSONは履歴再生の代替にしない。履歴を隔離して再生し、採択fenceの前後でgenesis・parameter/schedule IDとUTXO・EVM・Bond・TB1・MAD2・POSITION・報酬予約・旧契約を照合する。最終commitの通常featureでLinux x86_64候補を配布対象ABIに合わせてビルド・照合し、ネイティブ環境で実行する。ARM64上の変換実行は別証跡。隔離時計・試験資金・専用source・短窓profileの混入がないことを確認し、更新・発効・復旧手順を隔離で演習する。


### 担当へ渡す残実装チェックリスト

各担当は、割り当てられた行を一つずつ現行コードと照合する。納品には編集ファイル、通常の呼び出し元、保存行と再起動経路、追加または再利用する試験、未採択事項を含める。実装済みの行は入口と既存証跡を返し、未接続の行を実装する。共有ファイルの変更案は主担当に渡し、主担当が同じ作業ツリーに統合する。

| 担当 | 実装・接続対象 | 完了を確認する観測点 |
|---|---|---|
| A1 採掘受付 | MAD2とモデル配分からPREPARED検出、有償登録、期限別Court容量・EXEC close、証明書観測、実推論・自然抽選、Originalの4取引一体受付を通常CLI/RPC/workerへ接続。登録・close時に証明書公開、観測、実行、Original包含が元PANEL close未満に収まるか再判定する。 | 期限前後、入力重複、他人の予約、compute/transient/storage Mass、複数Originalと予約資料応答が競合するケース。4台で同一PANEL受付。G01・G02・G03 |
| A2 PANEL〜受賞 | 常駐archive providerへ元認可と有限feeを渡し、監視driverは読み取りにする。選出1席の完全再実行、正規Final、自動原資依頼、通常producerの受賞、元Ticket一回消費・失効・解放を接続する。通常設定で起動し、工程ごとの手作業を除く。 | 同じ4 DBで先行責任中の連続受賞2件、責任が重なる3件以上、採択上限と解除後の再受付。元期限、役務、費用、Ticketを4台照合。G02・G03 |
| A3 Studio | 共通の認証・RPC・合意経路にNode不要の実推論、署名、Claim、報酬照会を接続する。暫定受賞、認証待ち、認証済み未成熟、成熟、Fault停止、確定不能を表示と永続状態へ反映する。 | 独立利用者2人以上の実受賞、元受取先と残高、鍵非送信、誤network/profile/受取先、再起動・RPC切断・接続先変更、期限・重複・reorg後の復旧。G11 |
| B1 Court | 元Originalに保存した入力で旧形式とGC2を再実行する。資料要求・応答、局所直接反証と分割申立、最遅の適格申立、搬送不足と帰責、裁定、責任BondのSlash・実回収・配分、解放・資料GCを正規受付からつなぐ。 | 正常な他Claimが並行受賞する間に同一Claimの裁定・回収を4台照合。無効な反証、二重回収・解放を拒否。ローカル資源・履歴不足は保留して復旧。G03・G04・G12 |
| B2 経済・市場 | 接続済みv5成熟経路にGC2の選択済み認証、確認仕事量・深度、同じSecurityParent、合意FaultReceiptを接続する。元v1/v2原資契約と役務plan、残額、採択済みD-only、成熟frontier、MOE3役務配分・実支出、POSITIONの既存発行・購入・売却を候補・検証・undo/redo・IBDで揃える。 | PALW/UTXO/MuHashを同時確定。同batch Courtが先行し、未成熟・資源保留では支出しない。元期限、残額、一回性、通常送金での支出、資産合計を照合。G05・G12 |
| B3 モデル・旧契約 | 通常のMAD2 BFT採用、停止・解除・廃止、モデル別資本配分とepoch、TB1 ROLE交代、旧世代の未決義務、G14認証済みアンカーを最新候補で照合し、未接続だけ修正する。 | 元Bond・資料・予約、源泉と配分、旧世代継続、未受賞Ticketの失効・再受付。G02・G03・G05・G09 |
| C1 GC2公開・支払い | PLAN2スポンサー権限と元fundingを採用記録から解決する。公開VSS相互検査・異議・READY・資格確定、署名済み窓のPREP/CLOSE/CONSENT/CERT、明示Panel登録と予約選定を接続。元入力を拘束する予約と、取引受理時の支出・お釣り確定を連動する。 | 同じ受付取引・本文・署名を再起動時に再認証。相反freeze、二重予約・支出、旧権限の流用を拒否し、同じ署名bytesを安全に再送。G12・G13 |
| C2 GC2認証・伝播 | 厳格resolverで版付きOriginal/G14、WorkContext、資格、seed、実行履歴からassignmentと証明書を認証。通常P2P取得・再送・archive復元・選択枝の認証receiptへ接続する。 | 未取得履歴を再試行し、不正認証を拒否。別carrier、署名subset、到着順でも同一仕事は一回。G12・G13 |
| C3 GC2履歴・復元 | 認証仕事index、版付きheader・実効順序、SecurityParent、head再選択とconfirmed-head sidecarの通常consumerを接続。UTXO/PALW/EVM/sidecarの原子的保存と起動監査、reorg、pruned/archival IBDを通す。 | commit失敗時にLKGを進めず、再起動・到着順変更後に仕事量、選択枝・root・会計が4台一致。GC01〜GC26と該当CTを記録。G07・G13 |
| D 検証・運用 | 型付き停止理由・次動作、正規状態からの自動再送・失効、非巻戻し署名journal、可変時計再起動、保存stock/TRACE/WALの計測へ未接続部分を結ぶ。通常LMC／EVMの関連回帰と復元driverを最終候補へ接続する。 | 各工程の停止・復帰、重複・reorg・複数GC周期、Gas/nonce/receipt/会計、容量飽和、通常時計での運転。G01・G06・G07・G08 |
| E 移行・リリース | 保存済みT12履歴の隔離再生・差分照合、発効前後の互換、Linux配布検査・更新復旧手順を現候補へ合わせる。欠けている正規履歴とnative x86_64は外部入力として追跡する。 | 資産・旧契約の継続、通常feature・配布ABI・digest、隔離更新/復旧。外部入力未確認の間はG09・G10保留。 |

次のCodexは、作業開始時に表の全行を PLANS.md のG01〜G13へ対応づけ、担当・依存関係・実装状態・実行結果を更新する。既存成功証跡を再利用する場合は対象commit・profile・適用範囲を明記する。検証で不足を見つけたら通常入口と保存・復元まで修正し、残項目から外すのは合格証跡が揃ってからとする。

### GC2の次接続順と共有ファイル

`api/mod.rs`、`consensus/mod.rs`、`processor.rs`、`palw_accept.rs`、`palw_candidate_v3.rs`、`template.rs`、`utxo_validation.rs` の編集は主担当へ集約する。

1. 元funding取引をacceptance indexで解決し、PLAN2スポンサー・元fee・共通Panel資格と予約を通常受付へ接続する。PREP/CLOSE/CONSENT/CERTは検証済みown-candidateから保存し、workerの公開VSS・Ready・資格確定・FreezeConsent・releaseまで通す。元G14除外、二重予約拒否、同じ署名bytesの再送、相反freeze拒否を確認する。
2. 同じ厳格resolverでOriginal/G14・WorkContext・資格・乱数からassignmentを再認証し、certificateのP2P受付・archive復元へ接続する。別carrier・署名subsetでも一回計数し、遅延履歴取得・不正署名・未知履歴の再試行を確認する。
3. 認証仕事のindex、head再選択、SecurityParentと実効順序を接続する。UTXO/PALW/EVM/sidecarを同一batchへstageし、commit後のみLKGを公開する。commit失敗、起動監査、reorg、到着順変更、pruned IBDで照合する。
4. 選択枝の決定論的認証receiptをCourt後のG05成熟へ接続し、G12/G13を通常経路で実証する。経済判定へローカルgossipや初回受信時刻を入れない。同batchの有効なFaultReceiptを成熟・支払い・責任解除より先に反映し、ローカルSafetyFaultフラグだけで合意状態を変えない。Gate Cなし・確認量/深度不足では支払い/POSITIONを進めず、正常成熟と同一共謀Claimのcredit 0・後参加Court・実回収・D-only失権を対照する。


## 一括ビルドと合格判定

- ソース固定前にG01〜G13の各条件を通常入口、担当worker、保存・復元の観測点、試験手順と対応付ける。Rust変更を統合した後に、既に許可された型検査、対象回帰、隔離Node release（高速時計・EVM）、CLI/worker debug（paid-devnet）、Studio候補を一括作成する。公開Linux成果物は通常featureで作る。使用する各バイナリのcommit、SHA-256、feature、genesis、parameter/schedule IDを記録する。
- 同一候補で、4 DB復元、Studioの通常採掘、共有Courtと経済、障害復元・負荷、履歴移行を検証する。仕様・設定・worker・P2P・producer・合意受付・会計・復元を切り分け、修正はまとめて影響範囲を再検証する。
- 署名済み期限の事後変更、DB直接書換え、既知seed再利用、強制当選、架空署名、合意検査の無効化は禁止。T13向けPQ専用化・ECC廃止・Crypto Agilityは対象外。モデル計算の暗号学的正当性証明は使用しない。
- PLANS.mdに各ゲートの合否、commit、digest、実行環境、試験結果、残存リスク、発効境界、更新・復旧手順を記録する。G01〜G13が揃った時点で候補完成を判定する。


## 公開更新の判定と実施

1. G01〜G13の証跡を確定し、検証済みcommit・配布digest・fence値・互換条件・復旧手順をまとめて提示する。G09の履歴とG10のネイティブ実行が不足している間は最終判定を保留し、他の項目を進める。
2. 公開操作の明示承認後に、承認された配布物と環境だけで更新する。更新前のtip・DAA・genesis・parameter/schedule ID・資産および未決契約を保存し、署名journalを継続する。
3. 承認された更新手順で各ノードの同一digest、接続・同期、選択枝と状態rootを照合する。採択されたfenceの前後で旧契約と資産の保全を確認し、異常時は発効前後に対応した隔離演習済みの復旧手順を用いる。公開Claimや資金操作は個別の承認範囲に従う。

## 最終候補の未完了一覧（2026-12-08 JST）

この一覧を再開時のチェックリストにする。各行の完了判定は最終候補の実行証跡で行う。GOALS.mdと採択済みRFC・ADRの条件を併用する。

| ゲート | 残実装・統合 | 残検証と提出する証跡 |
|---|---|---|
| G01 統合候補 | 通常Node、CLI、worker、Studio間の呼び出しを統合。GC2の未接続箇所は下表を参照。 | ソース・依存・feature固定、型検査、対象回帰、Mac開発候補の一括ビルド。各コマンド・終了コード・対象テスト・バイナリSHA-256を保存。 |
| G02 自律連続受賞 | 有償登録からEXEC close、証明書、実推論、Original、G14一席の完全再実行、自動Final、原資取得、通常producerの受賞まで接続。期限成立性、Ticket消費、原子的会計を通常入口で揃える。 | 自然当選による2件以上の連続実受賞と4台選択枝での受理、元Ticket一回消費と原資拘束を記録。 |
| G03 共有Court | 期限別予約の受付・消費・解放と、他Claimの予約、資料応答資金、検証量、保持stock、各種Massを統合。 | 責任期間が重なる3件以上と採択済み容量上限、上限での拒否、解放後の再受付。最遅の適格申立と段階依存込みで検証。 |
| G04 Court回収 | 資料要求・応答、直接・分割反証、正式裁定、Miner・Panelの責任Bondから回収と配分まで接続。 | 通常の裁定・Slash・実回収、無効反証と二重回収拒否、搬送不足と帰責の区別、正常解除とGC、他Claimの並行受賞を記録。 |
| G05 経済・市場 | 接続済みv5成熟経路へGC2認証、深度・仕事量、SecurityParent、FaultReceiptを接続。MAD2・TB1世代・モデル配分・旧契約、MOE3・POSITIONの通常経路を照合。 | 成熟frontier、役務・残額・D-only、発行／購入／売却、報酬の実支出、失効Ticketの解放、UTXO・PALW・MuHashと資産合計を照合。 |
| G06 LMC・EVM | 最終差分の既存受付・会計との接続を確認し、関連不具合のみ修正。 | 既存合格証跡を再利用し、最終候補で関連回帰。LMC送金・二重消費拒否、EVM入出金・送金、deploy/call/revert、gas・nonce・RPC・receipt、資産整合。 |
| G07 復元 | 各workerの未完義務検出、型付き診断・再送、非巻戻しjournal、sidecarの起動監査とIBDを接続。 | EXEC・Original・G14・Final・受賞・Court途中の停止、遅延、再開。reorg/undo/redo、pruned/archival IBD、pruning・複数GC周期、二重処理拒否と4台状態一致。 |
| G08 容量・通常速度 | 最終候補の資源計測と負荷試験の通常入口を揃える。 | 採択容量での長期運転、CPU/GPU/RAM・ディスク・WAL・Court stock・TRACE・P2Pを測定。高速時計の実倍率を記録し、通常時計・feature・容量でも自律採掘を確認。 |
| G09 T12移行 | 保存履歴からの隔離再生と新旧契約の比較。候補fence・parameter ID・schedule IDを照合。 | 保存2 DBはDAA 24338。24339と旧発効24618を通り24619以降まで再生できる正規履歴を入手し、UTXO・EVM・Bond・TB1・MAD2・POSITION・報酬予約・旧契約を照合。取得元未確認。 |
| G10 公開候補 | 最終ソースから通常featureのLinux成果物と隔離更新・復旧手順を作る。 | ネイティブLinux x86_64・配布ABIでbuild/run。digestと発効境界を確定し、隔離時計・試験資金・専用sourceを含まないことを確認。利用可能なネイティブ環境は未確認。 |
| G11 Studio | 共通認証・RPC・合意受付で実LLM／Claim／報酬を接続し、受取先照合と鍵のローカル管理を維持。 | Node不要の独立2ユーザー以上の実受賞・報酬計上。再起動、切断、接続先変更、誤network/profile、重複、期限切れ、reorg後の復旧。 |
| G12 GC2と事後Court | 同一Claimの通常公開・認証・暫定受賞・事後裁定・実回収をつなぐ。 | 正常成熟と独立後参加者の適格反証を対照し、信用・決済停止・回収・配分を4台で照合。 |
| G13 GC2履歴選択 | 厳格resolver、通常P2P、版付きheader、実効順序、認証仕事indexと再選択、原子的confirmed-head保存をつなぐ。 | GC01〜GC26と該当CTを記録。順序変更・重複・履歴未取得・不正データ、commit失敗と再起動・reorg・IBD後の4台一致。 |

### GC2通常経路の統合順と受入条件

1. **公開と支出** — 採用済みPLAN2と元fundingの署名・役務・入力を解決し、段階別の元窓・費用枠を通常workerへ渡す。公開VSS・異議・READY・資格決定とPREP/CLOSE/CONSENT/CERTの実取引を通常受付につなぎ、実入力・費用・お釣り・receiptを同じ台帳更新で確定する。別予約の入力、期限外、予算超過、重複支出を拒否し、復元後の再送は元の署名bytesを用いる。workerの発効済み枠探索とbounded pending-plan読取りの直近変更は構文確認まで。
2. **Panel** — 採択済み契約の通常登録、実Bond・資本lot、共有stock・calendar、元G14席除外、選出・解放を同一ownerで揃える。途中失敗は一部予約を残さず、restart/reorg/IBD後に元の資格と役務を再認証する。P2 draftの新wire・資本配分を用いる場合は、採択済み仕様の根拠を先に確認する。
3. **認証・履歴** — 実accepted historyから元Original/G14、WorkContext、seed・資格・assignment・署名を再構築し、通常P2P受信、archive、再選択で同じresolverを使う。履歴不足の再試行と不正の拒否を区別し、同一仕事の別carrierや署名subsetを一度だけ計数。SecurityParentと実効順序を通常processorへ渡し、UTXO/PALW/EVMとconfirmed headを同じ保存バッチで確定する。commit前にlast-known-goodを進めない。
4. **Courtと精算** — 元Original・選択済み認証・実裁定を結び、受理位置付きFaultReceiptを裁定と同じ更新で保存。同batchでは成熟・支払い・解除より先に反映する。FaultReceipt draftの保持stockは元の保管容量からの予約・恒久owner移管・解放が未接続。旧契約へ遡及させず、採択済み根拠が不足する境界は明示する。成熟は同じ選択枝の証明書、確認量・深度、SecurityParent、元の会計条件を使い、支出と会計を原子的に確定する。

### 証跡の基準と再開時点

- 既存の固定ソースに対する対象回帰は **221件合格**、native履歴・保存・復元は **14件合格**。その後の公開処理差分はNode・CLI型検査まで合格。直近のGC2探索・bounded reader変更を含む統合回帰は未実施。[回帰221件](../t12-candidate-88501446/logs/funding-maturity-verified-regressions-20261208T012453Z.json) · [native 14件](../t12-candidate-88501446/logs/plan2-history-native-verified-regressions-20261208T014201Z.json) · [Node・CLI型検査](../t12-candidate-88501446/logs/publication-checked-validation-batch-20261208T014448Z.json)
- 既存4台の **blue 3605 / DAA 1802**、署名・share記録1,148件の基準を切替前後に照合する。Studioの読み取り専用切替4回は確認済み。新候補の4 DB復元とStudioの実受賞は未確認。
- 既存DB・鍵・非巻戻しjournal・証跡・旧バイナリ・モデルを保全。単一のNode worktreeと隔離4台・既存targetで重い処理を直列化し、実空き12 GiB下限を維持する。追加の実装後に一括ビルドし、試験は同一候補で実行する。
- G09/G10の外部入力待ちの間も独立工程は進める。全ゲートの証跡、残存リスク、発効境界、更新・復旧手順をPLANS.mdに記録する。公開操作とfence発効は別途明示承認を受ける。
