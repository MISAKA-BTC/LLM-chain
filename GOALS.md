# 開発目標

## 最優先目標　共通通常経路のDevnet全件合格後にTestnet12.1で新規Genesis（2026-12-28）

**Goal本文**

> 全20 RFCの採択要件をMainnet・Testnetと共通の通常経路に実装し、同一固定候補・同一隔離Devnet会期で全46項目と追加必須条件を実証する。不合格・不足を修正し、Mainnet公開に必要な実装・検証のうち隔離環境で確認できる全条件を満たしてからTestnet12.1の新規Genesisへ進む。実装と検証を単独で並行する。

### 進行順

1. [全46行](docs/devnet/verification-46.md)と[網間同値条件](docs/devnet/network-parity.md)を計画に含める。通常の起動から、採掘・市場・復元までを同じ候補で通す。短縮時計、専用許可、模擬応答は診断記録に残し、通常条件の合格に加えない。失敗時は原因と再開条件を保存し、独立項目は続行する。
2. 下記の実装条件、全46行、RFC-0020・RFC-0001等の追加条件を照合する。既存文書のT13は開発系列名。今回の次期公開網名はTestnet12.1とする。この名称からネットワーク識別子、鍵、発効点を推測しない。
3. 合格後にTestnet12.1を独立した新規Genesisで開始する。現行Testnet12のDB・履歴・残高は引き継がず保全する。事前に公開Genesisの承認、署名、資金、配備、公開発効の条件を個別確認する。Mainnet公開可否とQF1のREVIEW_HOLDは独立して判定する。

### 実装の完了条件

1. [原則](docs/PRINCIPLES.md)と[全20件の対応表](docs/maintenance/t13-rfc-implementation.md)を起点に、採択要件ごとに根拠節、通常の入口・呼出先、保存・復元、外部観測、回帰試験と結果を記録する。未実装、未接続、適用条件不明、未確認が残る項目は完了にしない。提案・延期・廃止・旧契約限定は根拠付きで区別する。
2. 同じ契約はDevnet、Testnet、Mainnetで同じ受理・検証・会計・復元処理を使う。網固有の識別子、鍵、認可、発効、資源上限を検査する。未発効・境界・発効後・巻き戻しを網ごとに確認し、隔離設定だけで通る実装を残さない。未採択の数値や公開権限を補わない。
3. 正規モデル採択から常駐役務、乱数、資源予約、有償Job、Claim、G14完全再実行、異議・Court、Final、自然受賞、成熟、報酬決済、再投資、無人後続Jobまでの通常経路を接続する。EXEC搬送、市場・入出金、クライアント、既存契約の清算、障害復旧、再起動、再編、Pruned・Archival同期を含める。
4. [実装計画](PLANS.md)に沿って対象版と差分を固定し、型検査・単体・結合・互換回帰の範囲と結果を記録する。対象実装の未解消エラー、署名・資産保護・合意上の未解決事項を残さない。未実行は合格に含めない。

### 検証の判定と以前の記録

[隔離Devnet全46項目](docs/devnet/verification-46.md)は全件を保持する。実測の合否、公開Testnet再現、Mainnet公開可否はそれぞれ別に判定する。配布バイナリの作成はユーザーが担当する。

2026-12-27の隔離実測は[固定版4本と2 Job隔離会期の起動](PLANS.md#2026-12-27-固定版4本と2-job隔離会期の起動)を参照。
`pair46b` は `e149859e2b134dad6121a4a4877a3877cabe38a8`、Blue 308・仮想DAA 154でA01のみ合格。
初回復旧と8台の観測専用再起動を確認。推論資料の保存余力不足により採掘起動は未達。全46項目のGoalを継続する。

## Testnet13候補の隔離Devnet（2026-12-26）

初回Finalの保存点と既存資産を保全し、[旧経路・PQ認可・連続運転の検証](PLANS.md#t13-isolated)を進める。RFC-0020 §11の33項目とDEL-01〜11、RFC-0001のPQ-I01〜07・PQ-01〜17、独立ラウンド、世代交代を含む連続Job、自律復旧、長時間運転、LinuxとmacOSの候補ビルドを照合する。P0の解消と再現できる実測を必須とする。公開開始・配備・公開用Fence変更は対象外。

[LLMarket-T12-AUTONOMY-P0](GOAL_T12_AUTONOMY.md) は [Agent Graph](AGENT_GRAPH.md) の13項目で個別に判定する。以下の初回公開条件の達成だけでは自律運転を完了としない。

[隔離検証結果と阻害条件](docs/maintenance/t12-autonomy-review.md)。2026-12-25の候補 cada652405 は空ブロックでの8台の枝交代と4台再起動まで確認。保存済み旧RC3のDAA 33,501で認可3/7を再照合。空き容量を回復し、有償試行paid01は隔離第3世代まで進行。前任結果の遅延でROLE確定のBlue下限に届かず停止。公開未配備。12月26日23時 JST の公開Finalを目標に、新規隔離会期の事前検査と再試験を優先する。

## P0　G14完全再実行・Final成立で公開（2026-12-25）

2026-12-26　[初回有償Jobの隔離実証](docs/maintenance/t12-first-final-20261226.md)。後続Job・世代交代を待たずに、8台で同一ClaimのG14とFinalを確認。保存点から対象工程まで独立に再照合できる。公開4台のFinalと自律運転全体は未達。

公開Testnet12で、最初の有償Claimを生成者以外の正規選出1席が完全再実行して承認し、公開4台で同一Claimの正規Finalが一致した時点で公開完了とする。[公開Testnet12の完了条件](docs/maintenance/testnet12-final-sessions.md#first-public-final)に従う。

12月20日 [Mainnet必須機能の統合表](docs/maintenance/testnet12-mainnet-integration.md)。公開Testnet12で初回配賦DAA 33,520の両枠予約と最初の有償Finalを優先し、後続の経済・市場・認証を同じ網で実証する。両更新とも未配備。

[公開FinalのS2復旧記録](docs/maintenance/testnet12-final-sessions.md) で隔離8台の第2世代起動と支払い104件を照合。Blue 1,644でDAA 821となりROLE確定条件を満たさず停止。ブロック手動中継を含むため無人判定は未達。公開初回権は未使用。

[公開Testnet12で最初の有償ClaimをFinalにする6セッション](docs/maintenance/testnet12-final-sessions.md) を進行中。S1の対象回帰は完了。S2は新しい隔離台帳で8候補の鍵委任を検証し、4台で初回復旧と4席の鍵登録を確認。全候補の費用・継続委任と8台の同期、第1世代の共同Readyを照合済み。署名状態不明の4入力は予約を保持。公開Finalと無人6世代は未達。

[TB1継続運転](docs/maintenance/parallel-1220.md) は `86432780fb` の6世代無人・第7世代準備を適用。旧隔離版で第2世代の共同Readyまで確認。新候補の実走、公開条件採択と公開4台の実証は未完了。

## TB1委員交代の4点（2026-12-30 設計採択・未発効）

[就任準備・予備順位](docs/rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)、[前任3/4の条件付き認証](docs/rfc/0006-tb1-randomness-and-release.md#conditional-handover)、[独立復旧](docs/rfc/0006-tb1-randomness-and-release.md#independent-recovery)を新版の設計とする。文書の完了条件は適用版、権限、停止条件、判断理由と[受入条件](docs/rfc/0020-devnet-release-and-migration.md#tb1-succession)の整合。実装、実証、網別発効と公開T12の初回Finalは別に判定する。

## 2026-12-20 Testnet12 次回通常Fenceの統合

[引き継ぎ指示書](docs/maintenance/tb1-next-fence-1220.md)に従い、TB1担当が統合と公開検証を一元管理する。TB1側 `ed4862d6d4` と市場側 `e01efdd7d7`（実装 `d1d60494bb`）が統合元。EVMのPQ移行だけを除外し、既存EVM署名・残高・nonce・入出金を維持する。UTXO、市場、独立したネイティブAccountの対象署名は含める。Mainnet発効は対象外。

同じ通常FenceにTB1復旧・ROLE世代交代、MAD2・全7モデルの認可、初回配賦保護、低活動時の成熟・拘束回復、上場15合意分×40回・10合意時間後の連続板、市場高速化8項目、MDC-24、旧DB移行、Pruned／Archival同期と再編復元を含める。旧債務・原期限・定足数・支出journalを保護する。独立したMAD2初回発効点は流用しない。公開規則の採択、資産・互換性・回帰検査と隔離実証後に候補を固定し、Linux配布版を一括作成。公開4台の同期・切替準備を確認し、正規selected DAA＋100を基準に発効前後を照合する。現時点で発効点未設定、公開配備・公開初回復旧署名なし。

## 2026-12-20 Mainnet初回公開

[隔離v6の起動前検査](docs/maintenance/listing-clob-1220.md#capacity)と[実行記録](docs/evidence/palw/mainnet-v6-capacity-1220.json)。`3b397f4cab` のmarket-capacityと `3083a80eaa` の検査器。Rust 3件合格、合成設定18件で成功3・想定どおりの拒否15。64注文・MDCありの上限で署名128回、変更4,888キー。実採用親への適用と本番性能は未実証。

[隔離v6の上場と連続板の履歴照合](docs/maintenance/listing-clob-1220.md#stage-audit)。`1925243d61` は指定注文の予約、予想価格・数量、返却、後続の約定から判明する優先順違反を検査。Python回帰201件合格。既存の第40回出力と合成観測を使用。実注文の4台間照合は未実証。

[口座登録・交代の通常入口と検査手順](docs/maintenance/mainnet-initial-1220.md#account-carrier)と[結果](docs/evidence/palw/mainnet-account-1220.json)。本体 `cad21c2d1f`、検査 `91d667e0af`。隔離4台で発効前の旧版DBを再開、選択枝・資金が一致。合成支払入力での登録・交代と復元を含むRust 2件、Python 195件合格。発効済み口座の送信・選択、通常支出と復旧は未実証。

[上場15分×40回からの連続板](docs/maintenance/listing-clob-1220.md#priority)の価格・時間優先の照合を強化。4台の観測器 `c40199e0cb` は同値の逆順、優先注文の飛ばし、部分約定後の不正な再約定を検出。Python 193件合格。実注文の4台一致・同時推論は未実証。

[隔離Falcon設定と手順](docs/maintenance/mainnet-initial-1220.md#falcon-trial)と[結果](docs/evidence/palw/mainnet-falcon-1220.json)。Mac隔離ビルド `15845020c1` 終了0。新規devnet-1の4台で発効前のCLI・親状態・初期資金9出力がDB再開前後で一致。`f9301ccf6d` で正常4件と拒否10件、`3e0a8b96bb` で登録・交代・復旧のオフライン署名を確認。次は口座登録の資金付き送信と発効後の取引・独立復旧。公開配備・Fenceは実施していない。

[連続板の売却可能量と内部購入単価](docs/maintenance/listing-clob-1220.md#depth)。`68d083d3e2` の合成試算で30ロット中12ロットの部分約定と、同量の買いが5件に分かれ対向上限4件で全体拒否となる場合を区別。4台の観測を入力するCLIを含めPython 189件合格。実需、発効後の実売買と同時負荷は未実証。

[初回配賦・4台のDB再開](docs/maintenance/mainnet-initial-1220.md#four-reopen)と[検査記録](docs/evidence/palw/mainnet-four-1220.json)。Rust `951c0da491`、上場・連続板の履歴照合 `49060a24ba`、隔離起動器 `d1973928cc`。core 207件、旧台帳移行とMDC長期各1件、Python 185件合格。隔離4台で別Genesisの2回ともArchivalとPrunedのDB再開前後に親状態・初期資金9出力が一致。容量監視でCargo終了−2のため、署名とcommitを確認した実行物を診断に限定した。配賦と市場は未発効。実売買・有償Job・長期同期・配布版は未合格。

[上場清算・返金・MDC計上](docs/maintenance/listing-clob-1220.md#v6-pay)と[再現記録](docs/evidence/palw/mainnet-v6-settlement-1220.json)。Rust `7496b937f3`、照合器 `07af05155b`。第40回の清算、返金100・売却代金9,025 sompiのキュー消費、Burn 975からCredit 780、次の120秒で追加予算1、巻戻しと再適用を確認。連続板復元時の両側手数料内訳と順位を検査。容量監視でリンク後にCargo中断、同一試験実行物の直接実行206件、旧DAA 22933移行とMDC 60日各1件、Python 181件合格。4台のRPC・Coinbase・UTXOは模擬。実ノードでの支払い、追加発行、両同期と公開発効は未達。

[隔離v6の実装・検査](docs/maintenance/listing-clob-1220.md#v6)と[コマンド・ログ指紋](docs/evidence/palw/mainnet-v6-checks-1220.json)。Rust `3eaa4ff311`、照会器 `53a6e26b2b`。BFT新設市場の第40回清算・予約解放・空板への移行、取消優先と価格・時間優先、復元、最適化8項目を対象に検査。core 206件、MDC長期と旧台帳移行各1件、CLI 45件、EVM 2件、Python 172件と型検査が合格。64注文の合成負荷で清算p99 5.7685→0.4880 ms、連続板照合0.2010→0.1755 ms。連続板DBは0.2625→0.7463 ms。乱数欠落時の750秒受付終了を使用。認証済み乱数、既存市場の明示移行、実推論、実ノード4台・両同期の確認は未達。公開配備・発効は行わない。

[現行の市場計画](docs/maintenance/listing-clob-1220.md)を `dc61764c97` に更新。市場ごとに上場15分×40回から価格・時間優先の連続板へ移行する。最適化8項目は両段階で必須。以下の6分版の数値は旧契約の記録に限定する。

[隔離v5の実装・再現手順と実測](docs/maintenance/mainnet-market-1220.md#mdc-rolling)。Rust `4cb13cbe74` と照会器 `df5579fc6a`。MDC-24の累計件数制限を世代管理・時刻別集計へ変更。core 201件、旧台帳移行、型検査とPython 164件合格。市場の清算p99は6.180 → 0.628 ms。4台照会は模擬。実モデル併走・実ノード・発効は未達。

[候補 `040bba0cd1` の検査記録](docs/maintenance/mainnet-market-1220.md#round-checks)を追加。後続Jobの費用上限、注文群の独立再計算、返金・売却代金をUTXOまで追う照会器を実装。型検査、core 196件、DAA 22933移行、上限2件、Python 157件が合格。清算p99は5.812 → 0.477 ms。4台応答・実出力は模擬。実ノードでの通常運転と初回公開判定は未達。

[旧6分市場と最適化8項目](docs/maintenance/mainnet-market-1220.md)は旧版の検査記録。単体比較と公開判定を分離する。実運転の合格、公開配備と発効は未成立。

[LLMarket初回公開の必須5項目と同期](docs/maintenance/mainnet-initial-1220.md)を独立worktreeで実装し、ローカル・隔離Devnetの証跡を公開担当に渡す。

## 2026-12-20 公開Testnet12のTB1

12月20日 [隔離v4の支払元分離](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-split-1220.json)。新規委任の席別原資と共同搬送原資を分離。旧台帳Blue 741は上限3件、模擬分離後12件、2席の再編後6件。運用197件合格。新規隔離4台で分割4件受理。Blue 92で再起動後にHolder 4席と69出力を照合。Blue 293・DAA 146で初回復旧、4鍵登録、計9件の会計を4台照合。Blue 628で共同Ready成立。共同用の不確定予約1件を保全、ROLE Ready支払い上限12件。隔離台帳のBlue 878でROLE Ready 16件と4台の定足数成立を確認。隔離版 `7a95936a64` でBlue 902・DAA 450のROLE freezeを4台で確認。支払いは1件、250,000 sompi。Blue 908・DAA 453で短期freezeを1件収録。統合版 `9c6c51e718` で隔離4台を再起動。Blue 909でrelease、910でROLE publicationと後継日程導出を確認。Blue 912で後継鍵2/4。追加4台をIBDし、Blue 922で4/4、923で前任認証を8台で確認。旧候補が残るためef4193a1c6で選択枝の検査を追加。後継開始と無人4世代は未達。公開署名・配備なし。

12月20日 [ROLE入口の支払元検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-role-bound-1220.json)。隔離4台はBlue 741・DAA 370で正常停止。3席の予約により3ディーラーへのReadyは最大3/必要9件。`721ebd4ad5` は原資上限と短期freeze重複候補の検査を追加。原本保全、4世代と公開署名は未達。

12月20日 [共同Readyの候補選別検査](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-producer-1220.json)。`fded1ab5af` の隔離4台でBlue 627・629・630の追加支払い候補は計0/36。`fb11a5c381` で再編の受理履歴を照合。支払済み役務の復元と無人4世代は未達。配布・公開署名保留。 同じ隔離版の再接続で3台が各333・334・338本文をIBDし、4台一致。合流後は支払い1件・役務未成立が再現。

12月20日 [再編後の追加支払い保留](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-joint-fee-guard-1220.json)。`c4c5718ef9` はHolderの署名前・送信前検査を追加。単体3件と型検査を確認。4台の実動と支払済み役務の回復は未達。公開保留。

[隔離4台の共同Readyと再編](docs/maintenance/tb1-generation-1220.md)。第1世代でPANEL・EXEC各16件と共同Readyが成立。再編後の合流で支払い1件に対し役務受理なし。P0未解決。無人4世代・公開初回復旧は未達。

[隔離初回受理](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-admission-1220.json)。前任3席の承認と後継4席の鍵が受理された。支払後の復元、空DBからの短履歴同期、3用途のVSS交換まで確認。無人4世代と公開実受理は未達。

[新規の世代日程、通常運転・復旧、送信の一回性](docs/maintenance/tb1-generation-1220.md)を検証する。公開実受理は未成立。

[隔離実動の記録](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-runtime-1220.json)。専用4席で役務・費用の委任を作成し、ノードで読込と再開を確認。短い履歴でDB復元、新規同期、再編、17出力の保全を確認。公開4台はDAA 32,808で初回復旧権未使用。4世代の連続受理、実際の支出と決済、公開規則の確定は残る。 隔離DAA 141・Blue 283で4台の実候補（DAA 141・Blue 284）の署名前検査に合格。復旧取引の受理は未成立。

隔離用Holder委任v4を `841b52a4c4` に追加。公開の初回復旧・署名・配備は未実施。次は実際の4席と支払元、資料保管、後継引継ぎを専用台帳で接続する。

隔離用の規則読込を `82f71f332e` に実装。公開4台の再接続検査ではDAA 32,798・Blue 132,389で初回復旧権未使用。

12月20日、TB1の構造採択を `3f9728138d` に反映。公開RC3の4台でDAA 32,787、初回未使用、配賦は33,520待ち。登録後と配賦後の両履歴で4世代に届く起点はearly案で4/157・33/462。実台帳4世代、保管先をまたぐ無人運転、正式パラメータ採択と公開実証は未完了。初回復旧の署名を保留。

## 2026-12-19 11:18 JST MAD2 登録候補

IBM単体のDAA 32,305で初回親と不一致。公開採掘への投入は未実施。

## 2026-12-19 11:15 JST MAD2 受領後の再照合

委員未登録、認可0/7。公開4台の選択DAA 32,304、Blue 131,388。

## 2026-12-19 11:14 JST Testnet12 DNS

seeder1・3 の名前解決を復旧。採掘認可は別途追跡する。

**12月19日**　[IBMへの転送と採掘候補の読取](docs/maintenance/testnet12-mad2-first-1217.md#probe662)。隔離65件合格。IBM単体DAA 32,302、公開登録未実施。

**12月19日**　[退避後の候補を管理端末とIBMで照合](docs/maintenance/testnet12-mad2-first-1217.md#handover659)。隔離60件合格。候補受領まで。公開退避と登録は未実施。

**12月19日 11:01 JST**　[4台から初回署名時点を復元](docs/maintenance/testnet12-mad2-first-1217.md#issue656)。DAA 32,299、4席の同意と2入力の予約が当初の記録に一致。未確定のため退避未実施。

**12月19日**　[退避後の4台照合と登録候補の再審査](docs/maintenance/testnet12-mad2-first-1217.md#held651)。隔離54件合格。RC3の公開4台では10:55 JST、DAA 32,297で委員未登録、認可0/7。

**12月19日**　[初回登録の未送信原本の退避](docs/maintenance/testnet12-mad2-first-1217.md#hold649)。隔離試験済み、公開未適用。32,293の保存記録では退避不可。再発行・登録は未実施。

**12月19日 10:45 JST**　[初回委員登録の親と最初の選択子の確定判定](docs/maintenance/testnet12-mad2-first-1217.md#child648)。公開4台の選択DAA 32,293で両方未確定。委員未登録、認可0/7。

**12月19日 10:41 JST**　[初回署名前の仮想親集合の再照合](docs/maintenance/testnet12-mad2-first-1217.md#parents647)。運用コードの修正は未配備。4台の選択DAA 32,291、認可0/7。

**12月19日 10:39 JST**　[初回登録履歴の合流重複を検査](docs/maintenance/testnet12-mad2-first-1217.md#merge646)。4台のDAA 32,290で側枝5件に重複なし。委員未登録、認可0/7。

**12月19日 10:35 JST**　[公開4台と7モデルの確認](docs/maintenance/testnet12-palw-sessions-1218.md#materials644)。DAA 32,289で委員未登録、認可0/7。資料検査を強化。

**12月19日**　[Heartbeatの送信記録前後に選択状態を再確認](docs/maintenance/testnet12-mad2-first-1217.md#guard641)。e7c4b6f377は未配備。2構成の型検査と関連35件合格。

**12月19日**　[Heartbeat検証投入直前の親再確認](docs/maintenance/testnet12-mad2-first-1217.md#guard640)。2754d6de68は未配備。2構成の型検査、関連34件と模擬3条件合格。

**12月19日 10:25:41 JST**　[初回委員登録と検証席の準備取引の受理IDを照合](docs/maintenance/testnet12-mad2-first-1217.md#sources639)。公開4台の選択DAA 32,285で委員未登録、認可0/7。

**12月19日**　[Heartbeatの送信・中継時の先端観測](docs/maintenance/testnet12-palw-sessions-1218.md#trace638)。P2PのEVM有効型検査と関連5件合格。未配備。

**12月19日**　[Heartbeat合流2件の生成元を照合](docs/maintenance/testnet12-palw-sessions-1218.md#siblings637)。同じ親集合でseat7が選択側、IBMが側枝。関連12件合格。

**12月19日 10:13 JST**　[公開4台の合流と検証席の準備取引](docs/maintenance/testnet12-palw-sessions-1218.md#traffic636)。DAA 32,280で委員未登録、認可0/7。追加42区間でHeartbeat合流2件。

**12月19日**　[TB1の解放前倒しと予約容量](docs/maintenance/testnet12-palw-sessions-1218.md#early635)。現行期限で早期解放15通りも第3世代の共通候補なし。関連97件合格。

**12月19日**　[TB1第3世代の解放時刻の制約](docs/maintenance/testnet12-palw-sessions-1218.md#release634)。公開履歴2区間の反復では解放を遅らせても共通日程なし。関連96件合格。

**12月19日**　[TB1初回引継ぎの固定間隔を検査](docs/maintenance/testnet12-palw-sessions-1218.md#calendar633)。7種類の候補を照合し関連95件合格。第3世代の共通日程は未解決。

**12月19日**　[SmolLM2の4世代の日程試算](docs/maintenance/testnet12-palw-sessions-1218.md#rolling632)。2履歴共通の候補は第2世代まで139通り、第3世代まで0通り。関連78件合格。

**12月19日 10:03:24 JST**　[初回登録の手数料予約を照合](docs/maintenance/testnet12-mad2-first-1217.md#fees631)。4台の選択DAA 32,276で初回登録未成立、認可0/7。

**12月19日 10:01:07 JST**　[公開4台とLlama復元資料の照合](docs/maintenance/testnet12-palw-sessions-1218.md#materials630)。選択DAA 32,275で委員未登録、認可0/7。ファイル照合試験6件合格。

**12月19日**　[無人推論間隔の実行枠照合](docs/maintenance/testnet12-palw-sessions-1218.md#cadence624)。模擬検査159件合格。公開の推論間隔は未実測。

**12月19日**　[SmolLM2の実行時間を含むTB1試算](docs/maintenance/testnet12-palw-sessions-1218.md#smol623)。保存した公開履歴とMacの同一98位置の入力を使用。公開の推論開始間隔・受賞は未実測。

**12月19日**　[TB1のEXEC締切からFinalまでの枠](docs/maintenance/testnet12-palw-sessions-1218.md#slots622)。公開履歴284区間で比較。期限経過の判定を修正し118件合格。実際のClaim・受賞は未確認。

**12月19日**　[TB1の第3世代の締切](docs/maintenance/testnet12-palw-sessions-1218.md#service621)。実測2区間の反復では世代間隔だけの調整で両方に対応できない。原期限・署名・公開設定の変更なし。

**12月19日 09:45:05 JST**　[初回登録の合流元の親を再検査](docs/maintenance/testnet12-mad2-first-1217.md#merge620)。公開4台の選択DAA 32,270で委員未登録、認可0/7。

**12月19日 09:42:33 JST**　[初回登録の履歴と受理IDを再照合](docs/maintenance/testnet12-mad2-first-1217.md#receipt619)。公開4台の選択DAA 32,269で対象2取引未観測。委員未登録・認可0/7。

**12月19日 09:39:10 JST**　[SmolLM2配賦前の資金照合](docs/maintenance/testnet12-palw-sessions-1218.md#capital616)。公開4台で選択DAA 32,268、未配賦、認可0/7。

**12月19日 09:35:22 JST**　[初回登録の部分署名と別の親への依頼防止](docs/maintenance/testnet12-mad2-first-1217.md#partial614)。MAD2回帰474件成功。4台の選択DAA 32,266、委員未登録、認可0/7。

**12月19日 09:28:53 JST**　[元の親と確定点](docs/maintenance/testnet12-mad2-first-1217.md#anchor611)を4台で確認。選択DAA 32,264、認可0/7。元の親は選択枝上で未確定。再送なし。

**12月19日 09:26:10 JST**　[履歴再開時の合流元](docs/maintenance/testnet12-mad2-first-1217.md#anchor608)を公開4台で照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:24:01 JST**　[初回登録の手数料入力](docs/maintenance/testnet12-mad2-first-1217.md#fees607)を公開4台で前後照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:18 JST**　公開4台はDAA 32,260で初回委員未登録・認可0/7。[公開範囲と日程の確認](docs/maintenance/testnet12-palw-sessions-1218.md#status605)。

**12月19日 09:11 JST**　公開4台で未登録、認可0/7。TB1の候補変更と専用枠の競合を検出する修正は未配備。[TB1復旧候補の検査](docs/maintenance/testnet12-palw-sessions-1218.md#recovery602)。

**12月19日 08:58 JST**　RC3の4台がDAA 32,253で一致。初回委員未登録、認可0/7。[公開4台の検査](docs/maintenance/testnet12-mad2-first-1217.md#review597)と[残りの配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout598)。

**12月19日 08:51 JST**　公開4台の初回委員未登録、認可0/7。合流時の通常採掘とPANELの再取得を修正。実際の役務収録は未実証。[EXEC・PANELの検査](docs/maintenance/testnet12-palw-sessions-1218.md#exec595)と[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit591)。

**12月19日 08:41 JST**　公開4台は選択DAA 32,244で初回委員未登録、認可0/7。全7件の認可、6有償モデルの実証と横断検査が残る。[次回候補と残りの配備](docs/maintenance/testnet12-palw-sessions-1218.md#close590)と[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit588)。

**12月19日 08:28 JST**　公開4台は選択DAA 32,241で初回委員未登録、採掘認可0/7。提案・投票に進む前の収録記録の照合を修正。[登録の追跡とモデル署名前の照合](docs/maintenance/testnet12-mad2-first-1217.md#prior585)。

**12月19日 08:17 JST**　RC3の4台で初回委員未登録、認可0/7。TB1のBlue幅744は未採用。[登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit582)と[配備計画・TB1の試算](docs/maintenance/testnet12-palw-sessions-1218.md#timing581)。

**12月19日 08:03 JST**　RC3の公開4台で委員未登録、採掘認可0/7。SmolLM2 1.7Bの開示は有効な決議がなく照合未成立。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit576)と[公開4台での一括検査](docs/maintenance/testnet12-palw-sessions-1218.md#batch577)。

**12月19日 07:48 JST**　委員未登録、採掘認可0/7。最初の公開実証はSmolLM2 1.7Bから次Jobの無人開始まで。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit571)と[残りの配備と分割条件](docs/maintenance/testnet12-palw-sessions-1218.md#rollout571)。

**12月19日 07:29 JST**　4台で採掘認可0/7。登録宣言の受理と有償実行を分け、旧Qwenの3件に必要な移行条件を確認。[委員登録](docs/maintenance/testnet12-mad2-first-1217.md#audit561)と[有償Jobのモデル条件](docs/maintenance/testnet12-palw-sessions-1218.md#materials560)。

**12月19日 07:17 JST**　公開4台で選択DAA 32,215が一致。委員未登録、採掘認可0/7。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit553)と[残りの配備とTB1検査](docs/maintenance/testnet12-palw-sessions-1218.md#rollout553)。

**12月19日 07:09 JST**　公開4台は選択DAA 32,212で一致。初回委員未登録、認可0/7。隔離で後続台帳の元契約と担保を確認。[公開状態と台帳再現](docs/maintenance/testnet12-mad2-first-1217.md#audit548)と[第2回の条件](docs/maintenance/testnet12-palw-sessions-1218.md#terms546)。

**12月19日 07:00 JST**　公開4台は選択DAA 32,209で一致、初回委員未登録、採掘認可0/7。隔離で認可4件のうち2件が有効なYESと開示資料の照合に成功。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit539)と[配備計画・有償EXECの条件](docs/maintenance/testnet12-palw-sessions-1218.md#rollout541)。

**12月19日 06:42 JST**　公開4台は選択DAA 32,202で一致、認可0/7。試験委員が1.7Bと135Mを可決した隔離分岐は4/7。公開Job未実証。[初回委員の再照合](docs/maintenance/testnet12-mad2-first-1217.md#audit533)と[2モデルの検査](docs/maintenance/testnet12-palw-sessions-1218.md#models531)。

**12月19日 06:29 JST**　公開4台は選択DAA 32,195で一致、委員未登録、認可0/7。BFTの可決・否決と資本配賦を隔離で検査。[公開4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit526)と[配備計画と隔離結果](docs/maintenance/testnet12-palw-sessions-1218.md#capital527)。

**12月19日 06:15 JST**　公開4台は選択DAA 32,192で一致。初回委員未登録、採掘認可0/7。競合が続く想定ではTB1後継の受付時間を確保できていない。[初回委員の再照合](docs/maintenance/testnet12-mad2-first-1217.md#audit522)と[TB1の4世代試算](docs/maintenance/testnet12-palw-sessions-1218.md#shift519)。

**12月19日 06:05 JST**　RC3の4台が選択DAA 32,188で一致。初回委員未登録、認可0/7。次の配備前に登録の収録条件とTB1の日程を確認。[初回登録](docs/maintenance/testnet12-mad2-first-1217.md#audit516)と[残りの配備計画・競合検査](docs/maintenance/testnet12-palw-sessions-1218.md#siblings515)。

**12月19日 05:56 JST**　公開4台は選択DAA 32,185で一致。初回委員未登録、採掘認可0/7。短い日程は直近区間の試算で成立する起点あり。発効後の長い区間では2世代目が成立せず。[初回委員の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit513)と[TB1の解放時点・収録枠](docs/maintenance/testnet12-palw-sessions-1218.md#worker512)。

**12月19日 05:45 JST**　RC3の公開4台は選択DAA 32,180で一致。委員未登録、採掘認可0/7。第2回は候補固定前。残り2回を目標に予備込み2〜4回。[初回登録の追跡](docs/maintenance/testnet12-mad2-first-1217.md#audit507)と[定足数・市場移行の検査](docs/maintenance/testnet12-palw-sessions-1218.md#quorum506)。

**12月19日 05:36 JST**　選択DAA 32,178で公開4台が一致。初回委員未登録、認可0/7。[4台の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit505)と[登録後の提案検査](docs/maintenance/testnet12-palw-sessions-1218.md#opening504)。

**12月19日 05:29 JST**　公開4台は選択DAA 32,174で委員未登録、認可0/7。[初回登録の照合](docs/maintenance/testnet12-mad2-first-1217.md#audit501)と[後続の費用検査](docs/maintenance/testnet12-palw-sessions-1218.md#model503)。

**12月19日 05:24 JST**　公開4台で選択DAA 32,172が一致。初回委員未登録、認可0/7。残り2回を目標に2〜4回を見込む。[更新計画と4台の履歴](docs/maintenance/testnet12-palw-sessions-1218.md#handover500)。

**12月19日 05:18 JST**　[4台で選択DAA 32,171](docs/maintenance/testnet12-mad2-first-1217.md#audit499)。初回委員未登録、採掘認可0/7。[旧BASEの追加監査を担える稼働構成は0件](docs/maintenance/testnet12-palw-sessions-1218.md#roles498)。担当の確保と送信前の再確認を分けて追う。

**12月19日 05:08 JST**　[公開4台](docs/maintenance/testnet12-mad2-first-1217.md#pair495)は選択DAA 32,166で初回委員未登録、採掘認可0/7。[残り2回を目標に2〜4回](docs/maintenance/testnet12-palw-sessions-1218.md#plan497)。初回登録の収録とPALW-BASE-0の旧Claim 15件の監査を並行する。

**12月19日 04:54 JST**　[04:48の公開4台](docs/maintenance/testnet12-mad2-first-1217.md#audit492)は選択DAA 32,160で一致。初回委員未登録、採掘認可0/7。[TB1の後継側による世代開始と署名再開](docs/maintenance/testnet12-palw-sessions-1218.md#incoming494)を第2回の候補に追加。Macの対象14件合格。Linux未ビルド・未配備。

**12月19日 04:40 JST**　[公開4台](docs/maintenance/testnet12-mad2-first-1217.md#audit490)は選択DAA 32,157で一致。初回委員未登録、採掘認可0/7。RC3発効済み。[残りの更新計画とTB1後継鍵の検査](docs/maintenance/testnet12-palw-sessions-1218.md#ordinary489)を更新。次のLinux配布版は未ビルド。

**12月19日 04:28 JST**　[初回登録の差分・全件照合](docs/maintenance/testnet12-mad2-first-1217.md#audit486)は公開4台で選択DAA 32,153まで一致。委員未登録、認可0/7。 [TB1の未署名検査](docs/maintenance/testnet12-palw-sessions-1218.md#window485)は4台で成立。後継の時刻条件は未解決。既存RC3で観測し、配備・発効・署名・再送なし。

**12月19日 04:20 JST**　[公開4台の履歴](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-478.json)を04:15に選択DAA 32,148まで照合。RC3発効済み、初回委員未登録、採掘認可0/7。[残り2回を目標に2〜4回の配備を想定](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。[TB1の2世代試算](docs/maintenance/testnet12-palw-sessions-1218.md#cadence479)で進み方による締切のずれを確認。日程未採択。第2回のLinuxビルドは未開始。

**12月19日 04:08 JST**　[初回登録と先着ブロックの記録](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-474.json)。公開4台で選択DAA 32,146が一致。本文53件と受理ID 64件に元の取引はなく、委員未登録、採掘認可0/7。 [空のHeartbeat採掘中の新着監視](docs/maintenance/testnet12-mad2-first-1217.md#late475)は修正済み・未配備。元の親のままの初回登録は未解決。

**12月19日 04:05 JST**　[公開4台の履歴](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-471.json)は03:59に選択DAA 32,143まで一致。委員未登録、認可0/7。[1.7Bの通常有償Jobの容量検査](docs/evidence/palw/testnet12-fence-30835-rc1/smol-ordinary-limits-473.json)で入力1〜415トークンのうち1のみ下限検査を通過。CLIの事前検査修正725b03a223は未配備。

**12月19日 03:50 JST**　[RC3の4台・7モデル照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-models-470.json)。選択DAA 32,140で初回委員未登録、採掘認可0/7。 [次の配備とモデルごとの判定](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。1.7Bの直接試行は休眠により24件拒否。有償Job・Claimは未実証。

**12月19日 03:46 JST**　[初回登録の4台照合と送信記録の検査](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-468.json)。選択DAA 32,139、委員未登録、認可0/7。本文38件・受理ID 43件で元の登録・同意取引の一致0件。手数料入力2件を確認。送信直前の再検査 a7371258e9 は未配備。

**12月19日 03:36 JST**　公開4台でTB1の未署名検査が一致。[新しい日程](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-459.json)はDAA 32,134、[短い日程](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-462.json)は32,135。初回委員未登録、認可0/7、追跡残高一致。署名・送信・採択なし。

**12月19日 03:29 JST**　[RC3の履歴再生と再照合](docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-trace-456.json)。公開4台は選択DAA 32,133、Blue 131,043、追跡残高一致。初回委員未登録、採掘認可0/7。[次の統合配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)に初回登録の競合とTB1日程の検査を追加。

**12月19日 03:19 JST**　[4台の初回登録・分岐・手数料照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-448.json)。RC3の選択DAA 32,129、委員未登録、認可0/7。 2件の手数料入力は未使用。後続の投票・有償運転は未成立。

**12月19日 03:07 JST**　[4台の初回登録照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-dispatch-438.json)。RC3、選択DAA 32,124で委員未登録、採掘認可0/7。担保所有者4件の同意を確認。登録・同意取引をIBMに一度配置した後、別ノードが先に子を生成。両入力は未使用。再署名・再配置・再送なし。 最初の有償モデルの投票・採掘・決済・無人継続は未実証。

**12月19日 02:51 JST**　[初回登録と専用取引の競合](docs/evidence/palw/testnet12-fence-30835-rc1/heartbeat-room-434.json)。4台の選択・仮想DAA 32,119が2回一致。IBMの同じ先端で02:50:45は空き、02:51:00には別の専用取引1件、02:51:15に種別50（SeatReadinessProvedV2）を確認。登録時の入力検査は拒否。署名依頼・予約・送信なし。委員未登録、採掘認可0/7。

**12月19日 02:42 JST**　[第1回の発効・4台照合](docs/evidence/palw/testnet12-fence-30835-rc1/mad2-boundary-431.json)。RC3の4台で選択DAA 32,114の同一ブロックとMAD2初回登録境界32,101、その前後のヘッダー、7件の照会が一致。新監視への移行前後は32,115で一致。[参加用MAD2 RC3](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc3)を同じ実行ファイルで公開し、7ファイルを再取得し照合。main 0ab3bb21f9。初回の手数料検査は拒否。原因未確定。32,115でIBMの29照会と4台の登録前検査に合格。委員未登録、認可0/7。

**12月19日 02:35 JST**　[中継の再生完了と整理状況](docs/evidence/palw/testnet12-fence-30835-rc1/relay-429.json)。履歴18,803件の再生と保存内容の検証が完了。同じ起動世代でヘッダー・ブロックを121,000件走査中。走査総数は未確定。4台の発効一致は未確認。DAA 32,110で3台の担保記録と16公開鍵を照合。初回委員の登録、モデル別投票・採掘認可の実証は未完。 [第1回を配備済みとした残り2〜4回の計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)。次回は同期、TB1復旧、有償運転に必要な修正を統合する。

**12月19日 02:05 JST**　[第1回配備の照合記録](docs/evidence/palw/testnet12-fence-30835-rc1/cutover-420.json)。選択DAA 32,100で4台を停止。旧版で保存DBを隔離起動しチェックポイント一致を確認。MAD2境界32,101のRC3（d5390e9316）を4台に配備、起動済み。Host95は履歴再構築中（242秒で877/18,803件）。4台の発効一致・委員登録・モデル認可・有償Claimは未確認。再起動や旧版復帰は行わず、再構築後に4台の同一選択枝と境界の子を確認してから登録判定へ進む。

**12月19日 00:49 JST**　[Linux RC3公開](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc3)。main `155afc95fe`、ビルド元 `d5390e9316`。[全7ファイルを公開後に取得しサイズ・SHA256確認](docs/evidence/palw/testnet12-fence-30835-rc1/rc3-public-399.json)。通常設定でのノード参加用。公開4台の稼働版は7ad4e4638。空DBからの全履歴同期、MAD2初回登録、通常LLM採掘と有償Claimは未実証。

[12月18日 23:40 JST　旧監査の役務照合](docs/maintenance/testnet12-palw-sessions-1218.md#roles370)　[3台の観測](docs/maintenance/../evidence/palw/testnet12-fence-30835-rc1/audit-roles-370.json)で追加候補5件、該当役務の稼働0件。

[12月18日 23:37 JST　旧BASEの再実行](docs/maintenance/testnet12-palw-sessions-1218.md#base369)　[Macの結果](docs/maintenance/../evidence/palw/testnet12-fence-30835-rc1/base-replay-369.json)で15件とも3種類のrootが一致。追加監査の公開受領は未確認。

[12月18日 23:34 JST　即時受賞の時計と旧BASE監査](docs/maintenance/testnet12-palw-sessions-1218.md#award368)　通常v4の即時受賞には成熟時計の再開が必要。旧監査の追加役務と新規有償運転を別に検証する。

[12月18日 23:17 JST　旧Panel報酬と担保](docs/maintenance/testnet12-palw-sessions-1218.md#income367)　旧Panelの報酬43件は成熟待ち。新規1.7Bの決済は未実証。

[12月18日 23:04 JST　1.7Bの配賦と担保](docs/maintenance/testnet12-palw-sessions-1218.md#owner366)　[最初の有償モデル](docs/maintenance/testnet12-mad2-first-1217.md#owner366)は委員未登録で採掘待ち。登録者担保の出金は保留中。

[12月18日 22:57 JST　Linux配布記録の検査](docs/maintenance/testnet12-palw-sessions-1218.md#receipt365)　[通常版の4台点検](docs/maintenance/testnet12-mad2-first-1217.md#artifacts343)で配布前の検査を更新。ビルド機はノード停止中。

[12月18日 22:50 JST　MAD2の署名前検査](docs/maintenance/testnet12-palw-sessions-1218.md#room364)　[配備計画](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)は現在分を含め3回目標。稼働3台一致、委員未登録、認可0/7。

[12月18日 22:41 JST　TB1初回復旧の取引競合](docs/maintenance/testnet12-palw-sessions-1218.md#exclusive363)　[第2回](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)で一時DB処理と復旧証明書の競合修正を統合予定。現在のビルドには未収録。

[12月18日 22:28 JST　TB1の未署名復旧案](docs/maintenance/testnet12-palw-sessions-1218.md#preview362)　[配備の見通し](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)は進行中を含む3回目標。公開3台の2案一致、復旧未成立。

[12月18日 22:17 JST　TB1の後継準備と有償承認の時間](docs/maintenance/testnet12-palw-sessions-1218.md#successor361)　通常版234起点で実際に18位置が揃ったものは0。条件付きの比較で後継準備まで枠がある例を確認。実復旧は未成立。

[12月18日 22:10 JST　提案・投票の接続準備と変更出力](docs/maintenance/testnet12-palw-sessions-1218.md#channels360)　4席監視中。公開3台で委員未登録、採掘認可0/7。IBMの既存変更出力を2回確認した。

[12月18日 22:02 JST　モデル提案・投票の応答消失時の照合](docs/maintenance/testnet12-palw-sessions-1218.md#resolve359)　公開3台で選択DAA 32,019一致。4席監視中。初回登録未成立、採掘認可0/7。

[12月18日 21:56 JST　初回提案と署名依頼の保全](docs/maintenance/testnet12-palw-sessions-1218.md#terms358)　公開3台で選択DAA 32,017一致。初回登録と投票は未実施。採掘認可0/7。

[12月18日 21:48 JST　モデル操作に向けた登録履歴の再確認](docs/maintenance/testnet12-palw-sessions-1218.md#receipts357)　旧版の公開3台で選択DAA 32,014一致。委員未登録、投票なし、採掘認可0/7。

[12月18日 21:42 JST　初回登録前の照会](docs/maintenance/testnet12-palw-sessions-1218.md#inputs356)　公開3台でDAA 32,012一致。委員未登録、採掘認可0/7。統合版での初回登録を継続。

[12月18日 21:35 JST　初回登録の接続準備](docs/maintenance/testnet12-palw-sessions-1218.md#once355)　公開3台でDAA 32,010一致。初回委員未登録、採掘認可0/7。公開4台での実証を継続。

[12月18日 21:28 JST　VPSビルドと4台配備の見通し](docs/maintenance/testnet12-palw-sessions-1218.md#rollout354)　稼働3台は選択DAA 32,007で一致。委員未登録、認可0/7。全有償6件と全7モデル、資産・復旧・配布の実証を継続。

[12月18日 21:18 JST　初回登録前の照合](docs/maintenance/testnet12-palw-sessions-1218.md#recheck353)　稼働3台は選択DAA 32,003で一致。委員未登録、認可0/7。7モデルの反復照会を実測。

[12月18日 21:11 JST　停止中の設定反映](docs/maintenance/testnet12-palw-sessions-1218.md#install352)　通常版3台は選択DAA 32,000で一致。委員未登録、認可0/7。4台の起動設定を読取確認。

[12月18日 21:07 JST　停止保存後の検査](docs/maintenance/testnet12-palw-sessions-1218.md#stopped351)　通常版3台は選択DAA 31,999で一致。委員未登録、採掘認可0/7。保存DB2台の選択親を公開履歴と照合。

[12月18日 20:53 JST　切替記録の復元](docs/maintenance/testnet12-palw-sessions-1218.md#capture350)　稼働3台は選択DAA 31,993で一致。委員未登録、採掘認可0/7。模擬4台で切替記録を復元。

[12月18日　切替直前の資産確認](docs/maintenance/testnet12-palw-sessions-1218.md#funds349)　通常版の3台で支払い元と追跡中の残高を確認。初回委員登録は未了。

[12月18日 20:37 JST　起動検査の短縮](docs/maintenance/testnet12-palw-sessions-1218.md#native348)　通常版3台で選択子31,987が候補に一致。BFT委員は未登録、採掘認可0/7。

[12月18日　初回設定のVPS検査](docs/maintenance/testnet12-palw-sessions-1218.md#native347)　VPSの公開名簿の参照を修正。通常版稼働3台で設定検査が一致。委員未登録、認可0/7。

[12月18日 20:20 JST　初回発効候補の観測](docs/maintenance/testnet12-palw-sessions-1218.md#window346)　通常版稼働3台で31,981の事前候補と選択子が一致。委員未登録、認可0/7。4台での実切替は未実施。

[12月18日 20:11 JST　監視設定と7モデルの照合](docs/maintenance/testnet12-palw-sessions-1218.md#watch345)　通常版3台で選択DAA 31,977と7モデルの応答が一致。常駐監視4台。委員未登録、認可0/7。

[12月18日 20:05 JST　CLI検査前後の資産照合](docs/maintenance/testnet12-palw-sessions-1218.md#balances344)　稼働3台で選択DAA 31,975と追跡資産が一致。ビルド機停止中。委員未登録、認可0/7。

[12月18日 19:58 JST　通常版の4台照合と配布の予行](docs/maintenance/testnet12-palw-sessions-1218.md#artifacts343)　4席監視、通常版3台の選択DAA 31,973一致。委員未登録、採掘認可0/7。統合版はビルド中。

[12月18日 19:50 JST　4席の呼び出しと投票手順](docs/maintenance/testnet12-palw-sessions-1218.md#transport342)　監視4台、通常版稼働3台で選択DAA 31,969一致。委員未登録、認可0/7。4台の審査から投票・判定までの接続を隔離試験で確認。

[12月18日 19:39 JST　初回登録と提案の手数料照合](docs/maintenance/testnet12-palw-sessions-1218.md#index340)　通常版3台で選択DAA 31,966一致。登録・同意と提案の手数料入力を再確認した。委員未登録、認可0/7。

[12月18日 19:29 JST　4席の同意と初回登録依頼](docs/maintenance/testnet12-palw-sessions-1218.md#enroll338)　4席の名簿と担保所有者を通常版3台で再照合。選択DAA 31,962。委員未登録、採掘認可0/7。

[12月18日 19:24 JST　初回署名後の復旧](docs/maintenance/testnet12-palw-sessions-1218.md#resume337)　4台の監視稼働。通常版3台で選択DAA 31,960一致。委員未登録、認可0/7。初回登録の署名原本からの復旧を隔離試験で確認。

[12月18日 19:14 JST　初回手数料検査と通常版CLI](docs/maintenance/testnet12-palw-sessions-1218.md#fees336)　初回登録と同意の未使用入力2件を確認。旧任期の期限超過を通常版CLIで確認。初回発効・委員登録・投票は未了。

[12月18日 19:04 JST　Linux回帰と初回登録の事前検査](docs/maintenance/testnet12-palw-sessions-1218.md#inbox335)　Linux統合版327件合格、配布版ビルド中。監視4台、委員未登録、モデル認可0/7。

[12月18日 18:56 JST　初回登録前の切替・復旧準備](docs/maintenance/testnet12-palw-sessions-1218.md#cutover334)　委員の監視は4台、通常版の稼働は3台。初回登録・モデル投票・採掘認可は未成立。

[12月18日 18:50 JST　初回配賦の受理確認](docs/maintenance/testnet12-palw-sessions-1218.md#receipt333)　1.7Bの署名済み取引と選択枝の受理記録を実測。資本配賦の送信と実効化は模擬試験済み、公開未実証。

[12月18日 18:38 JST　Linux回帰](docs/maintenance/testnet12-palw-sessions-1218.md#coverage332)　統合候補のLinux回帰295/327件が成功。残る32件はリモート採掘関連。公開側は通常版を継続。 [試験結果](docs/evidence/palw/testnet12-fence-30835-rc1/linux-coverage-332.json)

[12月18日 18:35 JST　初回配賦の記録と復旧](docs/maintenance/testnet12-palw-sessions-1218.md#assignment331)　4席の読取監視が継続。認可0/7。1.7Bの初回配賦を一度だけ準備する処理を実装、公開署名・送信なし。

[12月18日 18:21 JST　1.7Bの登録者担保と配賦](docs/maintenance/testnet12-palw-sessions-1218.md#producer329)　VPSの4席を監視中。委員未登録、認可0/7。1.7Bの登録者担保は下限を満たす。配賦・採掘は未実証。

**12月18日 18:08 JST**　[登録後の提案・集約票の受け渡し](docs/maintenance/testnet12-palw-sessions-1218.md#model328)。委員未登録、採掘認可0/7。提案と集約票の受け渡しを隔離検査した。公開取引の追加なし。

**12月18日 17:58 JST**　[初回登録の受け渡しと復旧](docs/maintenance/testnet12-palw-sessions-1218.md#dispatch327)。監視4台、稼働3台。委員未登録、投票なし、採掘認可0/7。IBMに空の受信先を用意した。

**12月18日 17:46 JST**　[初回委員の任期と決定後の4台照合](docs/maintenance/testnet12-palw-sessions-1218.md#decision326)。公開稼働3台の選択DAA 31,922で7モデルの状態が一致。委員未登録、採掘認可0/7。

**12月18日 17:36 JST**　[1.7Bの提案・開示・集約票の費用と紐付け受理の確認](docs/maintenance/testnet12-palw-sessions-1218.md#fees325)。委員監視4台が稼働。公開3台は選択DAA 31,918で一致、委員未登録、採掘認可0/7。

**12月18日 17:21 JST**　[4台に1.7Bの投票資料を配置、隔離鍵の3席全4通りを検証](docs/maintenance/testnet12-palw-sessions-1218.md#ballots324)。Linux型検査成功、回帰用ビルド中。公開稼働3台で選択DAA 31,913一致。MAD2未登録、投票0件、採掘認可0/7。

**12月18日 17:09 JST**　[初回登録の署名保存と手数料予約](docs/maintenance/testnet12-palw-sessions-1218.md#fees323)。監視4台、稼働ノード3台で選択DAA 31,909一致。委員未登録、認可0/7。運用側8d2e3b224cは隔離検査済み、公開署名と送信は未実施。

**12月18日 16:52 JST**　[4台の初回切替予行とLinux統合版の開始](docs/maintenance/testnet12-palw-sessions-1218.md#build322)。seat5停止中。稼働3台の選択DAA 31,902、MAD2未登録、認可0/7。実署名・配備・投票は未了。別DBのRC2で初期同期中の停止時に異常終了。

**12月18日 16:34 JST**　[VPS 4席の監視と1.7Bの紐付けを確認](docs/maintenance/testnet12-palw-sessions-1218.md#seats321)。手数料469,687 sompi。公開4台の選択DAA 31,895、委員未登録、採掘認可0/7。次は初回発効と4所有者同意の同時収録を準備。

**12月18日 16:03 JST**　[参加用Linux RC2を公開](docs/maintenance/testnet12-palw-sessions-1218.md#main320)。main 8924d9f1a2、配布元 26398fcac8。7件の取得・照合と2台への接続を確認。初期同期は検証中。公開4台は7ad4e4638、DAA 31,883一致、採掘認可0/7。

**12月18日 15:48 JST**　[MAD2の実親と候補の照合](docs/maintenance/testnet12-palw-sessions-1218.md#cross319)。検査用バイナリを公開4台に配置、通常版の設定と過去の親による試験設定を確認。稼働版は変更なし。DAA 31,879、委員未登録・採掘認可0/7。

**12月18日 15:37 JST**　[4席・135Mと手数料の期限](docs/maintenance/testnet12-palw-sessions-1218.md#fee318)。選択DAA 31,874で4台一致。135Mの24候補とも認可待ち。TB1の手数料検査を修正、未配備。

**12月18日 15:28 JST**　[公開Testnet12の作業は全工程で継続承認済み](docs/maintenance/testnet12-palw-sessions-1218.md#grant318)。4台で選択DAA 31,871、MAD2未登録、採掘認可0/7。担保所有者の同意と合意上の受付条件は維持する。

**12月18日 15:17 JST**　[TB1の受付量と後継開始](docs/maintenance/testnet12-palw-sessions-1218.md#room317)。公開4台でDAA 31,867一致。MAD2未登録、採掘認可0/7。Qwen 8Kの資料保有取引1件を確認した。

**12月18日 14:57 JST**　[TB1の位置・容量と4台同時照会](docs/maintenance/testnet12-palw-sessions-1218.md#paired316)。選択DAA 31,859で4台一致、MAD2未登録・採掘認可0/7。通常版の実測では5案とも準備・凍結に必要な12位置が揃わなかった。

**12月18日 14:45 JST**　[公開4台復帰と135Mの照合](docs/maintenance/testnet12-palw-sessions-1218.md#pruning315)。4台でDAA 31,851、MAD2未登録・採掘認可0/7。135Mの24候補は全件認可待ち。

**12月18日 14:24 JST**　[TB1のBlue内訳と日程の依存条件](docs/maintenance/testnet12-palw-sessions-1218.md#budget313)。通常版の観測で側枝由来340点のうち338点が認可不足のBASE。日程の成立と採掘の許可は別に実証する。

**12月18日 14:22 JST**　[TB1再合流とHeartbeatの選択確認](docs/maintenance/testnet12-palw-sessions-1218.md#merge312)。3台でMAD2未登録・採掘認可0/7。BASEの青338件・赤13件が採掘認可不足で仕事を拒否された。実際の合流と報酬資格を区別する。

**12月18日 13:42 JST**　[TB1のBlue通過と有償受付](docs/maintenance/testnet12-palw-sessions-1218.md#cuts311)。3台の選択DAA 31,830でMAD2未登録・採掘認可0/7。新しい日程の試算では111起点中24起点で最短Finalまでの時間とReady各16件分の枠が揃った。公開実証は未完了。

**12月18日 13:18 JST**　[外部採掘の復旧とTB1の必要位置](docs/maintenance/testnet12-palw-sessions-1218.md#restart310)。公開3台が選択DAA 31,822で一致。MAD2未登録・採掘認可0/7。TB1は3案とも必要なBlue位置が揃わない。

**12月18日 13:01 JST**　[外部採掘の認可と再送](docs/maintenance/testnet12-palw-sessions-1218.md#quorum309)。選択DAA 31,816で3台一致。MAD2未登録、採掘認可0/7。外部採掘の照合と再送を修正、未配備。

**12月18日 12:41 JST**　[TB1の後継世代と容量](docs/maintenance/testnet12-palw-sessions-1218.md#rolling308)。選択DAA 31,808で3台一致。MAD2未登録、採掘認可0/7。準備短縮案でも全274起点にBlueの欠落があり、採用保留。

**12月18日 12:29 JST**　[TB1の候補BlueとROLE交代](docs/maintenance/testnet12-palw-sessions-1218.md#role307)。選択DAA 31,804で3台一致。MAD2未登録、採掘認可0/7。ROLEの位置判定を修正。必須のBlue位置欠落は残る。

**12月18日 12:12 JST**　[TB1の必須位置とBASE合流](docs/maintenance/testnet12-palw-sessions-1218.md#cuts306)。3台でDAA 31,798、MAD2未登録・採掘認可0/7。停止後のPANEL最初の5位置が揃ったのは6/105。全日程は未成立。

**12月18日 12:00 JST**　[TB1日程と有償Jobの復旧](docs/maintenance/testnet12-palw-sessions-1218.md#resume306)。3台でDAA 31,794。MAD2未登録、採掘認可0/7。Blue間隔を2倍にした試算でもVSSの必須位置が欠ける。両案とも未採用。

**12月18日 11:43 JST**　[未配備の統合候補](docs/maintenance/testnet12-palw-sessions-1218.md#candidate305)。MAD2未登録、採掘認可0/7。選択DAA 31,786で3台一致。通常BASEの担保再検査と新規Originalの期限検査を修正。送信元・TB1のBlue欠落は未解決。

**12月18日 11:28 JST 方針更新**　[依存関係と達成条件](docs/maintenance/testnet12-palw-sessions-1218.md#dependencies)で管理する。以下の固定回数は旧計画の記録。単独でP0のTB1・MAD2・全7モデルの認可とP1の有償経路を先行調査し、修正を集約する。進行中のLinux成果物を再利用し、次の配布版は統合候補の確定後に一括作成する。MAD2限定初回の発効点は独立。

**12月18日 11:26 JST**　[第2・3・6回の有償Final期限](docs/maintenance/testnet12-palw-sessions-1218.md#clock304)。公開設定の16 DAAと親状態の観測を初回・交代検査に反映。試験日程は3地点で容量確認、公開履歴ではBlue欠落で0/274。関連84件成功。3台でDAA 31,780、認可0/7。4台の再検査は復帰待ち。公開変更なし。

**12月18日 11:15 JST**　[第2・3・6回の送信経路](docs/maintenance/testnet12-palw-sessions-1218.md#routes303)。通常版の更新確認後に合流したBASE 277件は稼働3台で採掘認可不足により仕事を拒否。267件がBlueに加算。生成元は未特定。関連回帰79件成功。ビルド先を除く3台で選択DAA 31,776一致。公開変更なし。

**12月18日 11:05 JST**　[第2・3・6回のBlue合流](docs/maintenance/testnet12-palw-sessions-1218.md#blue302)。過去817件の加算のうち811件はBASE側枝。停止後の観測でも106件。生成元の切り分けと隔離再現を続ける。公開3台は先端差の後31,772で再一致。ビルド対象VPSのみノード停止、復帰処理を確認。全Linuxビルドの資源配分をAGENTS.mdに明記。

**12月18日 10:56 JST**　[第2・3・6回のTB1復旧検査](docs/maintenance/testnet12-palw-sessions-1218.md#shared301)。公開3台でDAA 31,769、委員未登録、採掘認可0/7。4席の共用担保は仮予約可能。容量検査を通った仮日程は過去434開始位置の全件で必須のBlueが欠ける。Linuxビルド・4台復帰と並行し、選択履歴と生成条件を検査する。回帰67件成功、公開変更なし。

**12月18日 10:40 JST**　[第3・6回の135MとTB1](docs/maintenance/testnet12-palw-sessions-1218.md#paid300)。公開3台の2地点で採掘候補24件とも認可待ち。台帳複製上の1 MISAKAの報酬枠は委員候補を除く19/20件で確保可能。登録者の初回配賦には有効YESと市場を確認する。31,762の3台でTB1初回復旧なし、手数料候補5件未使用。4台復帰後にTB1とMAD2の共用担保を照合。QF1は既設Fenceにより有効、今回の変更なし。

**12月18日 10:23 JST**　[第3・5回の7件照合](docs/maintenance/testnet12-palw-sessions-1218.md#models299)。稼働3台で選択DAA 31,756が一致。委員未登録、採掘認可0/7。初回候補135Mの登録者担保は採掘下限未満。別の適格な採掘者、G14、資本と権限を照合する。旧Qwen 2Kの同一ID認可と休眠1.7Bの復帰は未確立。MacのCLI47件成功。Linuxの配布版と4台復帰を待って再確認する。今回の修正は未配備。

**12月18日 10:09 JST**　[第3回の署名復旧](docs/maintenance/testnet12-palw-sessions-1218.md#cli298)。b342f8b985のMacノード回帰26件成功。0c3e53928bの所有者同意と手数料署名は単体14件、別プロセス15試行で復旧条件を確認。CLI結合回帰は実行中。修正は未配備。

**12月18日 09:55 JST**　[第3回の初回委員登録の再送防止](docs/maintenance/testnet12-palw-sessions-1218.md#submit297)。b342f8b985の単体5件とdb309404b2の関連145件成功。Macノード結合回帰は再ビルド中。次候補、未配備。公開3台で側枝の取引が選択子で受理された過去の実例を確認。09:52に公開3台の選択DAA 31,744が一致、委員未登録、採掘認可0/7。

**12月18日 09:32 JST**　[公開履歴と初回境界の再生](docs/maintenance/testnet12-palw-sessions-1218.md#replay296)。3台の保存状態で通常版3遷移を再現。仮の境界追加後に子ヘッダーを再計算し、状態復元・差分の巻戻しと再適用に成功。実発効・実DB再編は未検証。公開3台は31,737、認可0/7。

**12月18日 09:17 JST**　[4席の所有者と拘束の照合](docs/maintenance/testnet12-palw-sessions-1218.md#consent295)。公開3台の担保4件と初期設定の所有者・運営者の組が一致。登録後の4台検査に署名と拘束の独立照合を追加。隔離試験を含む141件成功。公開同意・発効・実拘束なし。

**12月18日 09:09 JST**　[第3回の手数料とMass](docs/maintenance/testnet12-palw-sessions-1218.md#quote294)。31,727・31,728の3台で登録と同意の手数料合計1,211,324 sompiを試算。2件単独ではMass上限内、関連130件成功。4台復帰後の再検査を監視中。公開署名・支出・委員登録なし。採掘認可0/7。

**12月18日 09:02 JST**　[第3回の4席の担保余力](docs/maintenance/testnet12-palw-sessions-1218.md#capacity293)。公開3台の31,725と31,726で、指定4席とも必要額で候補に残り、各席の見積額と1 sompi上の境界が一致。検査側124件成功。4台での再測定・MAD2実拘束・同意は未完。

**12月18日 08:56 JST**　[第3回の事前確認と第5回の受理判定](docs/maintenance/testnet12-palw-sessions-1218.md#receipt292)。31,723で公開3台一致、委員未登録、採掘認可0/7。登録と担保同意の同時収録、直後の受理と4席の照合を追加。模擬試験を含む116件成功。第2回のLinux配布版作成中。4台復帰・公開登録・発効は未完。

**12月18日 08:46 JST**　[第2回のLinux検査](docs/maintenance/testnet12-palw-sessions-1218.md#linux291)。26398fcac8で101件とWallet 72件成功、検査側105件成功。08:45配布版作成開始。公開3台31,719一致、seat5復帰・候補配備・MAD2発効は未完。

**12月18日 08:34 JST**　[公開3台の登録経路と135M実行](docs/maintenance/testnet12-palw-sessions-1218.md#r291)。初期3件、別途BFT採択が必要な4件を照合。135Mの登録IDでローカル推論・再実行一致。委員未登録、公開採掘認可0/7。第2回のLinux回帰用ビルドと第3回の準備を継続。

**12月18日 08:17 JST**　[公開PALWの12回計画](docs/maintenance/testnet12-palw-sessions-1218.md)。第1回完了。Mac 310件成功、4件除外。31,706で採掘認可0/7。第2回のLinux回帰用ビルド中。有償1モデルの決済・無人後継は第8回、全体は第12回を目標。

**12月18日 08:05 JST**　[公開採掘の認可とリモート採掘の修正](docs/maintenance/testnet12-public-cycles-1217.md#remote289)。公開3台で31,704一致。MAD2未登録、採掘認可0/7。リモート修正未配備。TB1の試験値修正後の再検査中。

**12月18日 07:49 JST**　[BASE候補の親状態と署名](docs/maintenance/testnet12-public-cycles-1217.md#authority288)。公開3台で17件すべて採用履歴と親状態一致。署名有効、MAD2未登録。作成元は未特定。

**12月18日 07:42 JST**　[公開3台の実履歴とBASE拒否](docs/maintenance/testnet12-public-cycles-1217.md#history287)。選択20件・合流元16件と報酬5出力一致。BASEの17候補は採掘認可不足。作成元未特定。Linux回帰用ビルド中。

**12月18日 07:34 JST**　[Linux型検査と試験件数の照合](docs/maintenance/testnet12-public-cycles-1217.md#types286)。26398fcac8の9パッケージ型検査成功。稼働3台は9回一致。seat5は回帰用ビルド中、未配備。

**12月18日 07:07 JST**　[Linux統合候補の開始と履歴復元](docs/maintenance/testnet12-public-cycles-1217.md#linux286)。26398fcac8でseat5を計画停止し型検査開始。残る3台は31,684で一致。Chromeの移行と復元は合成記録で確認。未配備。

**12月18日 07:02 JST**　[履歴保存と公開4台の照合](docs/maintenance/testnet12-public-cycles-1217.md#storage285)。通常版7ad4e4638は配備済み。DAA 31,682で4台の読取一致。MAD2未登録・認可0/7。Wallet 26398fcac8はMac 72件、WASM 13工程、Node保存とChromeの履歴移行成功。実口座移行・次候補配備は未実施。

**12月18日 06:15 JST**　[公開4台復帰、Linux回帰とWallet実測](docs/maintenance/testnet12-public-cycles-1217.md#recovery283)。7ad4e4638で4台一致。Linux 59e2243f3eは追加分込み101件、Wallet 58496a119bはMac 70件・WASM 13工程成功。4台で報酬5件がWalletの選択対象。次回統合候補は未配備、公開支出とMAD2は未実施。

**12月18日 05:41 JST**　[Walletの成熟度と履歴走査](docs/maintenance/testnet12-public-cycles-1217.md#wallet282)。361570f0b9のSDK3種類で表示修正確認。公開2,005件の走査は時間超過。履歴の時刻取得を128件単位にまとめ、件数不整合、通知、残高、再接続と実機走査を再検査する。

**12月18日 05:15 JST**　[公開手数料の配分と保存額](docs/maintenance/testnet12-public-cycles-1217.md#pool280)。6取引の報酬出力5件と品質プールの計算が一致。3台観測、中継保存DB、Mac回帰5件。4台復帰後の再照合待ち。

**12月18日 05:11 JST**　[公開6取引と確定3期間の照合](docs/maintenance/testnet12-public-cycles-1217.md#accrual279)。稼働3台の受理履歴一致。中継保存DBでは対象検証者0、判定時の出力0と整合。個別決済と4台復帰後の照合は未完。

**12月18日 05:01 JST**　[資産保護・市場同期・廃止時の復元](docs/maintenance/testnet12-public-cycles-1217.md#assets278)。59e2243f3eのMac対象10件、市場とモデル廃止の隔離検査成功。公開支出・全資産の実証は未完。Linux回帰用ビルド中、未配備。

**12月18日 04:56 JST**　[Linux型検査と公開3台の実測](docs/maintenance/testnet12-public-cycles-1217.md#linux276)。候補59e2243f3eは8パッケージ型検査成功、回帰用ビルド中、未配備。seat5計画停止。残り3台は連続17先端と履歴一致、全件Heartbeat。4台復帰と通常採掘は未確認。

**12月18日 04:22 JST**　[中継で一時的に容量が不足した場合の再試行](docs/maintenance/testnet12-public-cycles-1217.md#pressure274)。59e2243f3e はMac回帰32件とLinux入力検査・停止復帰の模擬7件成功。Linux本体と公開負荷での復旧は未確認、未配備。

**12月18日 03:52 JST**　[中継の実履歴66,584件と再読込をMacで確認](docs/maintenance/testnet12-public-cycles-1217.md#replay273)。47f5a1bea9 は中継と同じ論理上限で成功、回帰41件成功。Linux・他処理と同時の復元・公開実機の履歴整理は未確認、未配備。

**12月18日 03:04 JST**　[中継の実履歴で先端から60,839件を復元後、DAA 18,400で容量不足](docs/maintenance/testnet12-public-cycles-1217.md#replay271)。96b0b3f67cは未配備、T12-PRUNE-268は未解決。MAD2の候補4席と手数料候補3件を同じ選択点で再確認。

**12月18日 02:33 JST**　[通常版4台の観測と次候補の回帰](docs/maintenance/testnet12-public-cycles-1217.md#prune-268)。公開7ad4e4638は4台同期。履歴整理の修正96b0b3f67cはMac対象30件成功、Linux・実履歴未検証、未配備。MAD2の所有者確認待ち。

**12月18日 01:40 JST**　[通常版7ad4e4638を4台に配備、31,560通過と更新後31,564一致](docs/maintenance/testnet12-public-cycles-1217.md#ordinary-31560)。中継設定ID修正済み。中継の履歴整理延期、MAD2未登録・認可0/7、実取引と全6有償モデルの公開検証が残る。

**12月17日 23:55 JST**　[公開Testnet12の全機能検証と段階更新](docs/maintenance/testnet12-public-cycles-1217.md)へ移行。通常版の切替を第1回として、検証済み修正を統合し、各Fenceで資産保護・二重支払い防止・合意安全性・DB互換性を確認する。長期実測と全6有償モデルの実証は並行追跡し、最終完了条件に含める。

**12月17日 23:06 JST**　[VPSビルド時の正常停止と復帰手順](docs/maintenance/testnet12-sessions-1216.md#t12-1217-266)を追加。両OS各7件の模擬回帰成功。

**12月17日 23:02 JST**　[停止DBの互換・再起動・復帰4件が成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-265)。通常版の選択DAA 31,560通過と切替直前の実機保存は未確認。

**12月17日 22:58 JST**　[Linux通常版プレリリース](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc1)を公開。[ビルドと4台再同期の記録](docs/maintenance/testnet12-sessions-1216.md#t12-1217-264)。通常更新の目標31,560は未到達。配備とMAD2発効は未実施。

**12月17日 21:03 JST　通常版4台の条件付き配備承認**　[対象・条件・旧版の起動先照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-258)。31,560通過、Linux候補・短時間検査・復元準備の合格待ち。未配備。MAD2発効・公開署名・支出は未承認。

**12月17日 20:55 JST　初回公開の確認範囲を改訂**　[短時間確認と公開後の実測](docs/maintenance/testnet12-release-checks-1216.md#t12-quick-1217)。今回の公開判定から長時間実測待ちを外す。従来の記録・試験合否と合意規則を維持する。公開操作は未実施。

**12月17日 20:02 JST　公開保留**　[TX-09の出金保護と選択履歴の照合を修正](docs/maintenance/testnet12-sessions-1216.md#t12-1217-255)。Mac・Linuxの合成回帰は各32件成功。実支払い・同時負荷は未測定。

**12月17日 19:03 JST　公開保留**　[MacのT-N1支払権とFinalの検査が成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-253)。通常設定での支払い試験とLinux releaseを継続中。

**12月17日 18:29 JST　公開保留**　[Mac候補CLIで旧4台からDAA 31,400の親状態を復元](docs/maintenance/testnet12-sessions-1216.md#t12-1217-252)。保存済みの671,889 Bと一致。誤ったrootでファイル生成を拒否。Linuxの実行物は未確認。

**12月17日 18:20 JST　公開保留**　[旧公開4台で過去の親状態を再取得、選択DAA 31,401で報酬会計を再照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-251)。Mac・Linux各16件成功。更新後の照合は未実施。

**12月17日 18:10 JST　公開保留**　[Linux合意ライブラリ生成とMac起動前の容量確認](docs/maintenance/testnet12-sessions-1216.md#t12-1217-250)。通常release継続中。隔離35の模擬5件成功、実会期は回帰待ち。

**12月17日 18:07 JST　公開保留**　[隔離会期の32.18 GB開始条件を撤廃](docs/maintenance/testnet12-sessions-1216.md#t12-1217-249)。空き29.66 GBで事前容量検査成功。予測不足による整理を停止。回帰合格待ち。

**12月17日 17:53 JST　公開保留**　[Macの共有領域と隔離35の開始余力](docs/maintenance/testnet12-sessions-1216.md#t12-1217-248)。当初の候補だけでは約2.15 GB不足見込み。追加候補110件の参照検査完了。回帰中、未削除。

**12月17日 17:36 JST　公開保留**　[現行設定と合成FirstEnrollmentのCLI照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-247)。Mac 26件成功。Linuxは入力照合済み、通常release待ち。オフラインの旧期限表示から登録可否を判定しない。

**12月17日 17:31 JST　公開保留**　[Mac候補CLIと旧公開4台のMAD2読取検査](docs/maintenance/testnet12-sessions-1216.md#t12-1217-246)。誤設定と古い選択点の拒否24件、関連回帰60件成功。Linux実行物・登録成立は未確認。

**12月17日 17:23 JST　公開保留**　[Mac回帰の終了見込みと隔離開始条件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-245)。Linuxは型検査合格、配布用ビルド中。公開までの作業枠は今回を含め最短3回、30〜60時間。

**12月17日 17:03 JST　公開保留**　[4台の容量と停止時の復旧用保存](docs/maintenance/testnet12-sessions-1216.md#t12-1217-243)。全台で稼働中の保存を拒否。Mac・Linux模擬各19件成功。実際の停止、保存、復元、更新は未実施。

**12月17日 16:56 JST　公開保留**　[Linux修正版8パッケージの型検査成功](docs/maintenance/testnet12-sessions-1216.md#t12-1217-241)。43分01秒、終了0。通常releaseを開始。修正版のLinux回帰・実履歴復旧は未完了。

**12月17日 16:48 JST　公開保留**　[MAD2切替後の稼働確認](docs/maintenance/testnet12-sessions-1216.md#t12-1217-240)。模擬回帰はMac・Linux各38件成功。配備・発効・実登録は未実施。

**12月17日 16:39 JST　公開保留**　[Walletと4台の同時照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-238)。旧版の選択DAA 31,364で16接続成功。候補への更新後に再実施。

**12月17日 16:35 JST　公開保留**　[Linux残り54件の試験準備](docs/maintenance/testnet12-sessions-1216.md#t12-1217-237)。先行回帰の合格後に実行。隔離35はMacのノード回帰待ち。

**12月17日 16:31 JST　公開保留**　[復旧の待機と旧公開4台の再観測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-236)。選択DAA 31,361でMAD2認可0/7。起動・同期・MAD2等の検査はMac・Linux各113件成功。配備未実施。

**12月17日 16:19 JST　公開保留**　[Linux修正版の型検査と隔離35の入力固定](docs/maintenance/testnet12-sessions-1216.md#t12-1217-231)。Linux未実行54件は別途追跡。Macは全体回帰の完了待ち。

**12月17日 16:10 JST　公開保留**　[Mac修正版の実モデルと部分回帰](docs/maintenance/testnet12-sessions-1216.md#t12-1217-mac230)。実モデルを含む562件成功。ノード残件を実行中。Linuxは50/104件。

**12月17日 16:06 JST　公開保留**　[隔離35のビルド再照合とLinux保護停止](docs/maintenance/testnet12-sessions-1216.md#t12-1217-review35)。Mac隔離用4本を照合。Linux 50/104件、残り54件はコンパイル中に停止。

**12月17日 15:59 JST　公開保留**　[隔離35の事前検査とLinux残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-pre35)。修正版の再接続模擬試験8件成功。実走前。

**12月17日 15:53 JST　公開保留**　[継続承認と残り3回の作業見積もり](docs/maintenance/testnet12-sessions-1216.md#t12-1217-standing)。新規隔離会期の都度承認は不要。Linux基準版50/104件、Mac修正版の送信回帰138件成功。隔離前の新候補回帰を開始。MAD2 0/7。前回の隔離はFinal 1/2、受賞・決済0/2。

**12月17日 14:34 JST　公開保留**　[第1回の終了確認と第2回の進捗](docs/maintenance/testnet12-sessions-1216.md#t12-1217-stop34)。隔離34は上限時間で停止。8台正常終了、全資料保全。残り最短3回に第2回の候補検証を含む。追加隔離会期の未使用枠0。

**12月17日 14:10 JST　公開保留**　[隔離34の4台Final、原資要求の失効と残り会期の見積もり](docs/maintenance/testnet12-sessions-1216.md#t12-1217-award)。1/2件がFinal、受賞・決済0/2、追加承認残0。Linux基準版の回帰と復旧は未完了。MAD2認可0/7。

**12月17日 13:47 JST　公開保留**　[今回を含む残り4セッションの計画](docs/maintenance/testnet12-sessions-1216.md#t12-replan-1217)。plan34は1件目が自然落選。Linuxはメモリ下限で中断後、13:46に同じソース・既存キャッシュで再開。MAD2の起動前照合を含むMac・Linux回帰各50件成功。

**12月17日 12:41 JST　公開保留**　plan34でDAA 41の切替後、48のTB1復旧を4台で照合。モデルと4席の紐付けを確認。無人合格0/2、承認残0。Linuxの対象回帰はビルド中。[隔離の検査記録](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1241)。

**12月17日 12:29 JST　公開保留**　修正後のplan34は隔離8台で開始。承認残0、無人合格0/2。統合版WASMの6検査が終了0。旧公開4台とのWallet接続16回を照合し、選択DAA 31,270で一致。Linux回帰はコンパイル中。[検査範囲と実測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1229)。

**12月17日 12:18 JST　公開保留**　plan33はROLE切替に伴う接続交代で初回復旧の署名前に停止。無人Claim 0/2。修正後の新規隔離1会期のみ別途承認され、plan34は162入力を照合して待機。旧公開4台で先行版Walletの再接続を確認。統合版のWASMとLinux回帰は進行中。[実測と承認範囲](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1218)。

**12月17日 11:58 JST　公開保留**　plan33の隔離8台が起動し、承認残0。無人合格0/2。Macは失敗2件を含む再検査26件成功、元の終了コードは欠測。MAD2起動準備の模擬回帰は両OS各44件成功。Linux統合版の回帰・ビルドと履歴同期、停止DB復旧の実測待ち。[記録と判定範囲](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1158)。

**12月17日 11:40 JST　公開保留**　新規隔離1会期のみ承認。plan33は162入力を固定しMacの解放待ち。復旧の回帰は両OS各33件、MAD2先端観測は各25件成功。旧公開4台のDAA 31,251で履歴8分類は0。Linux統合版の実復旧、無人有償2件、公開配備と通常切替・MAD2発効は未完了。[実測と再開条件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1140)。

**12月17日 11:15 JST　公開保留**　Linux 846fca09eの型検査成功、回帰をコンパイル中。旧版4台の稼働プロセスとRPCをDAA 31,242で照合。中継の旧checkpoint設定を更新・復旧用起動処理で修正、公開側は未変更。通常切替・MAD2の実発効は未確認、PQは対象外。[実測と残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1115)。

**12月17日 11:02 JST　公開保留**　PQを除外。通常版の `--release-100` とMAD2関連の回帰は両OS各66件成功。切替起点は未設定。旧版4台はDAA 31,236で一致、採掘認可0/7、隔離Claim 0/2。[公開範囲と実測](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1059)。

**12月17日 10:59 JST　ユーザー決定で今回の公開範囲を変更**　通常版の切替・MAD2限定初回登録の発効と公開4台の更新後確認まで。PQ専用Fence・移行・復旧は別途扱う。09:29の範囲指定と以降の旧判定に優先。公開保留。[対象と残件](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1059)。

**12月17日 10:53 JST　公開保留**　確認した保存先ではPQ旧市場の全履歴を再生できず、公開時刻は未定。隔離Claim 0/2、直近の公開認可0/7。統合版846fca09eを検査中。[履歴の照合](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1053)。

**12月17日 10:36 JST　公開保留**　旧版4台はDAA 31,228で一致、認可0/7。隔離のClaim 0/2。Linux先行版で試験リンク失敗。統合版846fca09eの型検査を開始。実復旧と3つの切替・発効は未確認。[記録と見通し](docs/maintenance/testnet12-sessions-1216.md#t12-1217-1036)。

**12月17日 10:19 JST　公開保留**　plan32は無人推論2回、開始間隔609.143616秒。両方落選しClaim 0/2、8台停止・DB保全。Linux回帰とMacのWASMをコンパイル中。公開4台の採掘認可0/7。[実測と残件](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 10:12 JST　公開保留**　plan32は1件目で推論し抽選落選、Claim 0/2。後継Jobの準備に移行。2件限定のためこの会期だけで合格できない。公開の旧報酬68行は台帳から再出力して一致。[実測と対象版](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 10:07 JST　公開保留**　隔離8台の資本がDAA 1,452で有効化。事前検査通過、無人の通常workerを開始。公開旧版4台はDAA 31,217、採掘認可0/7。Linuxは72c77186eの回帰をコンパイル中、846fca09eは待機。[観測と検査順](docs/maintenance/testnet12-sessions-1216.md)。

**12月17日 09:52 JST　公開保留**　72c77186e のLinux型検査は終了0、86件の回帰をコンパイル中。PQ設定・接続の修正は846fca09eで検査待ち。旧台帳の報酬68行を確認。[実測と対象版](docs/maintenance/testnet12-sessions-1216.md)。通常版、MAD2、PQの発効後4台確認はいずれも未了。

**12月17日 09:34 JST　公開保留**　[通常版・MAD2・PQの実発効と4台確認](docs/maintenance/testnet12-pq-execution-1217.md)まで今回のGoal。公開4台はDAA 31,203で採掘認可0/7。隔離会期は配賦321/321を確認しDAA 1,452を待機、無人Claim 0/2。Linux統合版を検査中。[観測記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　目標改訂　最小ディスクでの Testnet12 公開前検証**　[必須条件・公開後の一覧](docs/maintenance/testnet12-release-checks-1216.md#最小構成での公開前判定)。旧目標の6有償モデル同時実動、大規模負荷・Archival IBD・長期保持・24時間・7日運転は公開後に移す。実走は1モデルの連続2新規Claim、4台Final、自然受賞、報酬拘束・決済と無人後継に限定。Linux型検査・回帰、4台起動条件、資産保存・二重支払い防止、Fence、最小復旧、Court・GC2・TB1は必須。既往の例外やDAA到達を合格に数えない。現行RFCの公開条件との未解決事項も同表で管理。未配備。

**2026-12-17　09:12 JST　公開保留**　[公開4台・隔離会期・Linuxの実測](docs/maintenance/testnet12-sessions-1216.md)。隔離8台、TB1鍵4件と資本組入れ、配賦確認267/321、無人Claim 0/2。72c77186eのLinux型検査中。公開4台のDAA 31,195から旧POSITION 2行を再計算。31,197でSmolLM2のコンテナ未結合、採掘認可0/7。旧設定のidentityを確定。配備・初回登録発効値・署名・資金・PQ発効は未承認。

**2026-12-17　08:59 JST　公開保留**　[再開経緯と実測](docs/maintenance/testnet12-sessions-1216.md)。plan32の同一genesisで08:56に隔離8台を起動、初期設定中。無人Claim 0/2。Linux先行版の回帰はOOM、72c77186eの86件・通常release・復旧確認を登録。65e0ca51dの両OS関連検査成功。[MAD2初回復旧方針](docs/maintenance/testnet12-mad2-first-1217.md)を採択、未発効。公開4台は選択DAA 31,189、採掘認可0/7。配備、Fence、更新後の一致は未達。

**2026-12-17　06:10 JST　Testnet12**　[分割転送の計測と未達項目](docs/maintenance/testnet12-sessions-1216.md)。a78eeff31のMac合成P2P試験で圧縮後507,228,536 Bの送受信と544件の予約返却を確認。72c77186eのMac・Linux各58件成功。実履歴の同期再開、同一候補回帰、未起動の有償会期は保留。

**2026-12-17　06:00 JST　T12-IBD-001　計測追加の試験計画**　[公開前検証](docs/maintenance/testnet12-sessions-1216.md)。分割要求を発行するpull_pruning_proof → ProofReceiver::feedの受信後に、復号成功したページのstream、位置、内側の正規protobuf長をtransport debugログに残す。通常IBDの開始と全体受領の間だけを対象に、送信側の順序・容量・予約返還と照合。途中放棄・不正ページは完了に含めない。合成再開試験と保存ログ互換を先行し、実機のヘッダー同期、本文復帰、同一DB再起動、選択点一致は別判定。既存候補は変更しない。

**2026-12-17　05:53 JST　Testnet12**　[公開前検証の進捗](docs/maintenance/testnet12-sessions-1216.md)。旧RC1の決済・Court等32件成功。8dcf31d76の追試は待機。公開4台は選択DAA 31,122一致、採掘認可0/7。Macはメモリ不足、隔離会期の新規有償Claim 0/2、公開保留。

**2026-12-17　05:39 JST　Testnet12**　8dcf31d76で手数料の選択点と仮想DAAを照合。Mac・Linux各38件成功。RPC読取世代の修正を含む候補はLinuxの型検査と48件の回帰待ち。公開4台DAA 31,116、認可0/7件。新規有償Claim 0/2件。[試験と公開判定](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　05:23 JST　Testnet12**　d09c1c98d・d7ac84b9dで同期中断時の予約拒否と再起動時の隔離維持の判定を修正。Mac・Linux各53件成功。Linuxの実機再開待ち。Macは推定メモリ約657 MB不足で新規有償Claim 0/2件。[5回計画と証跡](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　05:12 JST　Testnet12**　[Linux 03e8bfcfeの型検査](docs/evidence/palw/testnet12-fence-30835-rc1/linux-types-0512-1217.json)は終了0、対象回帰40件のコンパイル開始。Macの会期はメモリ待ち、無人Claim 0/2。公開保留。

**2026-12-17　05:06 JST　Testnet12**　Macの隔離候補でRust 1,890件成功、ノード既定除外3件。会期開始に推定メモリ約657 MB不足、Claim 0/2。e3f28a87dで同期失敗の検出を修正しMac・Linux各45件成功。Linux候補の型検査は継続。[記録と未達](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:54 JST　Testnet12**　Linux RC1で125行を復元、3種の既存WASMでWalletの成熟と担保遷移を確認。署名数の修正c62b7e271は再ビルド前。旧版4台DAA 31,100一致、採掘認可0/7。無人Claim 0/2、公開保留。[判定と残件](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:40 JST　Testnet12**　9aefe54acと1a8012c13で繰延決済2件の配分検査と停止後の再照合を修正。Mac軽量891件、両OSで対象42件成功。Linux先行35fef09fcはOOMで停止、03e8bfcfe型検査中。Mac統合回帰768件成功、未終了。無人Claim 0/2。[判定と根拠](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:25 JST　Testnet12**　b0ce022a3でMAD2とTB1の証跡の検査を修正。Mac軽量885件、Linux対象60件成功。公開旧版4台DAA 31,087一致、委員登録なし、採掘認可0/7。先行Linux型検査は当該ジョブのメモリ抑制開始を変更し継続中。[実測と未達項目](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　04:10 JST　Testnet12**　公開旧版4台DAA 31,083一致、MAD2未登録。Mac軽量880件成功。Linuxの有償受領追試はメモリ下限でコンパイル中断、先行型検査は再実行中。03e8bfcfeの試験と隔離同期診断を順番に登録。本文同期・参加再開・無人Claimは未達。[停止原因と追試条件](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:52 JST　Testnet12**　隔離LinuxのRC1は共有メモリ予約の競合で本文同期を中断。b65eeb3b0の送信再試行は単体4件成功、実機未確認。公開旧版4台DAA 31,076一致、MAD2未登録。新規無人Claim 0/2。[判定と証跡](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:46 JST　公開保留**　[Linux RC1で中断した本文同期を再開](docs/evidence/palw/testnet12-fence-30835-rc1/resume-trace-0345-1217.json)。同じDBと終点で23,540件を要求、仮想DAA 19,153を確認。30a2512eeで通常観測の拒否表示を修正、単体3件成功。全体への組込と同期完了は未検証。

**2026-12-17　03:38 JST　公開保留**　[4276a299bの移行検査と公開4台](docs/evidence/palw/testnet12-fence-30835-rc1/accounting-31069.json)。EXECを含む残高と支払区分の照合を追加。DAA 31,069は旧版4台の会計一致、EXEC 0行。移行関連27件はMac・Linuxで成功。[Linux型検査](docs/evidence/palw/testnet12-fence-30835-rc1/linux-check-0336-1217.json)は空き下限で中断。再試験は排他待ち。同期再開の送信側を起動中。無人Claim 0/2。

**2026-12-17　03:27 JST　公開保留**　[28e61374bの停止後6原票照合](docs/evidence/palw/devnet-seven-1216/follower-origins-1217.json)。次回生成分のG14・Final・受賞について標準出力、要求、署名済み資料と実行参照を照合。Mac軽量874件、Linux対象262件成功。生成と読込検査は模擬。現行plan32は未変更・未開始、無人Claim 0/2。実運転・合意確認の代替には使わない。

**2026-12-17　03:19 JST　公開保留**　[公開4台のDAA 31,063一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31063.json)。MAD2は未登録で期限超過、認可0/7。次回生成用の観測修正1d29c5072・a1cbb420eを含むMac軽量回帰868件成功。Macの別回帰は765件成功時点で進行中。Linux型検査中、同期再開・再編追試待ち。plan32未開始、無人Claim 0/2。[検証記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:12 JST　公開保留**　[有償履歴の再編不一致とMAD2対策](docs/evidence/palw/testnet12-fence-30835-rc1/archive-mad2-0311-1217.json)。RC1の再起動後の枝交代で不一致、cb73025c9追試待ち。Linux 35fef09fc型検査中。3090ec050のPythonはMac 866件、Linux対象254件成功。公開4台はDAA 31,061で一致、MAD2未登録、採掘認可0/7。新規無人Claim 0/2。[段階別の記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　03:00 JST　有償受領の再編検査を調査中**　RC1の私設試験で、正規の受領から選択承認を保存し同一DB再起動まで通過。競合枝への切替で失敗。後続35fef09fcに[試験限定の検査](consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/opv_bootstrap/paid_archive_v3.rs)を追加。分岐点のroot再現、受信側finalityの祖先関係、実累積作業量、経済優位、UTXO有効性、受信側の順位、実際の旧枝離脱、rootと承認取消をすべて要求する。EVM・PQ有効のLinuxで同じ試験と別のOPV手数料試験を実施予定。公開用の有償Claim、配備、同期回復の合格には含めない。

**2026-12-17　02:54 JST　Testnet12 第2回継続、公開保留**　[公開4台の照合](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31054.json)はDAA 31,054で一致。MAD2初回登録期限超過、認可0/7。Macは再試験763件成功の途中経過、推定メモリ約657 MB不足。新会期未起動、無人Claim 0/2。[5回の進行記録](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-17　02:44 JST　第2回再試験・第4回先行**　[ヘッダー転送の単独判定と予約の照合](docs/evidence/palw/testnet12-fence-30835-rc1/header-transfer-0244-1217.json)。105ef4da5でPython回帰Mac 860件、Linux対象248件成功。DAA 24,338の停止済みログ37頁は旧上限内。320 MiB超の実履歴、同期・復旧は未達。Linuxの有償取引履歴の回帰とMacの一括再試験が進行中。無人Claim 0/2、公開保留。

**2026-12-17　02:33 JST　第2回再試験・第4回先行**　[RC1の6時間同期失敗、正常停止と追加型検査の中断](docs/evidence/palw/testnet12-fence-30835-rc1/timeout-0233-1217.json)。本文要求220,253件のうち最後の進行ログは193,644件。再開と復元は未実証。176b03e0dのLinux型検査は空き8 GiBを割り停止。[公開旧版4台のDAA 31,046](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31046.json)は一致し、認可0/7。無人Claim 0/2。公開保留。

**2026-12-17　02:05 JST　第2回再試験と第4回の先行検証**　[同期中のRPC、CPUと再開判定の回帰](docs/evidence/palw/testnet12-fence-30835-rc1/replay-0205-1217.json)。38caa12bbでMacのPython回帰854件、Linux対象242件成功。仮想DAA 19,106、目標24,338。[旧版4台](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31034.json)はDAA 31,034で一致し、認可0/7。Mac一括再試験中、無人Claim 0/2、公開保留。

**2026-12-17　01:48 JST　第2回追試・第4回先行**　[初回回帰の2件失敗、1,314件再試験、実機37頁の集計と結合前確認](docs/evidence/palw/testnet12-fence-30835-rc1/wire-binding-mac-0148-1217.json)。139入力と制御174件成功。MacのPython回帰849件、Linux対象237件。新規ノードは仮想DAA 19,057。公開seat5のDAA 31,027でSmolLM2未結合。初回委員期限超過。無人Claim 0/2、公開保留。

**2026-12-17　01:36 JST　第2回追試・第4回先行**　[7eac788b8のPython回帰はMac 841件、Linux対象204件成功](docs/evidence/palw/testnet12-fence-30835-rc1/review-0136-1217.json)。[公開4台はDAA 31,026で一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31026.json)。実機の合意設定でMAD2登録期限超過を検出。認可0/7。新規ノードは仮想DAA 19,020まで。Mac一括回帰の通知ソケット失敗、メモリ不足、無人Claim 0/2。公開保留。

**2026-12-17　01:15 JST　第2回追試・第4回先行**　[Pruned判定のMac・Linux各27件と35fef09fcのPython回帰836件成功](docs/evidence/palw/testnet12-fence-30835-rc1/monitor-0115-1217.json)。Rust型検査・回帰は待機。[旧版4台のDAA 31,018](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31018.json)で一致、認可0/7。隔離IBDは本文処理中、無人新規Claim 0/2。未配備。

**2026-12-17　01:01 JST　第2回追試・第4回先行**　[提供者停止時のDA default試験成功と本文同期68%](docs/evidence/palw/testnet12-fence-30835-rc1/partial-0101-1217.json)。[旧版4台のDAA 31,013で観測一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-31013.json)、認可0/7で判定保留。新規無人Claim 0/2。

**2026-12-17　00:30 JST　第4回先行**　[Linuxの本文同期と同一DB再開の事前検査](docs/evidence/palw/testnet12-fence-30835-rc1/ibd-body-preflight-1217.json)。e781270f2でPython 834件、Linuxの対象9件成功。取り込み世代1、DAA 18,652。本文の同期・再起動未完、時間切れ時の再開は待機中。Mac新規無人Claim 0/2。

**2026-12-17　00:21 JST　第2回追試・第4回先行**　[公開旧版のDAA 30,997で4台一致](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30997.json)。初回登録期限超過、認可0/7。Linux隔離同期は仮想DAA 18,637、Macは回帰中で推定メモリ約657 MB不足。新規無人Claim 0/2。未配備。

**2026-12-17　00:18 JST　第1回追加・第4回先行**　[RC1の決済・再編等の11件成功と2件の残件](docs/evidence/palw/testnet12-fence-30835-rc1/award-replay-1217.json)。初回G14は試験メモリ不足、OPVは2回時間切れ。G14は再試験成功、OPVと有償受領履歴は別実行待ち。Linux本文はDAA進捗66%。無人Claim 0/2、未配備。

**2026-12-16　23:37 JST　第1回追加・第4回先行**　[RC1の履歴整理・復旧24件](docs/evidence/palw/testnet12-fence-30835-rc1/cold-replay-1216.json)、[同期中の101組505応答](docs/evidence/palw/testnet12-fence-30835-rc1/ibd-rpc-1216.json)、03c9ddf0aのPython 825件を確認。[公開DAA 30,978](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30978.json)で未登録・認可0/7。別の決済回帰は768 MiBで失敗・時間切れ、3 GiBで再試験中。無人の新規有償Claim 0/2。

**2026-12-16　23:18 JST　第2回追試2・第4回先行**　[同期の互換性と予約解放の検査](docs/evidence/palw/testnet12-fence-30835-rc1/mixed-preflight-1216.json)。6ab504043でPython 819件成功。Linuxの本文はDAA進捗65%、混在は待機中。Macの一括回帰は途中で750成功、1失敗、既定除外1。無人Claim 0/2、未配備。

**2026-12-16　23:02 JST　第2回追試2**　[Macの再試験と起動前制御](docs/evidence/palw/devnet-seven-1216/mac-relay-1216.json)の独立レビュー後、既知の単独失敗と追加失敗を区別する監視を開始。初回回帰中、承認未消費、0/2。LinuxのDAA進捗63%。

**2026-12-16　22:53 JST　第4回先行**　[DAA 24,338の隔離送信側と移行前後の照合](docs/evidence/palw/testnet12-fence-30835-rc1/pruned-control-24338.json)。Kernel 125行、旧BASE Claim 6件、担保2件、供給量、会計・決済位置が一致。df2301cf9でPython回帰816件成功。本文のDAA進捗58%。受信DBの再起動照合は同期・予約回収・後続候補の回帰終了待ち。

**2026-12-16　22:45 JST　第2回追試2・第4回先行**　[公開4台のDAA 30,961](docs/evidence/palw/testnet12-fence-30835-rc1/fee-candidates-30961.json)で手数料3候補の金額・スクリプト・選択親での成熟が一致。初回のsink不一致を棄却。重複出力の拒否を6e538b0d5で修正、1811a7172でPython回帰810件成功。実入力選定・MAD2発効・新規会期は未実施。Linux本文のDAA進捗53%。

**2026-12-16　22:36 JST　第2回追試2・第4回先行**　[02ef84b07のMac再試験準備](docs/evidence/palw/devnet-seven-1216/mac-remainder-preflight-1216.json)。通知ソケットの55バイト事前検査、Python804件成功。初回1,314件は失敗あり、終了後に同一全件の再試験を待機。新会期の予約なし。Linuxは本文126,423件、DAA進捗49%。

**2026-12-16　22:30 JST　第2回追試2**　[MacのPQ回帰13件成功](docs/evidence/palw/devnet-seven-1216/pq-mac-106253615-1216.json)。別の一括回帰で[通知ソケットのパス長超過](docs/evidence/palw/devnet-seven-1216/mac-notify-1216.json)を再現。119バイトで失敗、50バイトで成功。個別診断のため一括回帰は未達。承認未消費。

**2026-12-16　22:13 JST　第4回先行、T12-MAD-020**　[5e22000b8の4台照合と再検算入力](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30948.json)。旧版DAA 30,948でMAD2名簿順の4出力・手数料候補を確認。初回登録期限超過と認可0/7は未解決。Python802件成功。Linux隔離同期は本文93,357件・DAA進捗表示36%。

**2026-12-16　22:08 JST　第2回追試2**　[106253615の個別再試験13/13件成功](docs/evidence/palw/devnet-seven-1216/session2-2207.json)。同時運転・全件回帰・無人有償運転の合格は未判定。PQ試験用ビルド開始。LinuxのRC1隔離同期は本文82,269件、DAA進捗表示33%。

**2026-12-16　22:02 JST　第2回追試2・第4回先行**　[5ecfdd991の公開4台・選択親の照合](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30944.json)。旧版DAA 30,944、MAD2初回期限超過、履歴8分類0件、採掘認可0/7。Python797件成功。Mac旧失敗12/13件が再試験成功、推定メモリ約657 MB不足、無人Claim 0/2。隔離同期は本文66,033件、DAA進捗28%。未配備。

**2026-12-16　21:54 JST　第4回の先行試験**　[RC1の中断・再試行後の予約照合](docs/evidence/palw/testnet12-fence-30835-rc1/join-leases-1216.json)。e2630e85fで送受信4ログの6,372件解放を確認。両試行の同期は不合格。進行中の本文54,252件、DAA表示24%。軽量回帰795件成功。Linux修正版の型検査は待機、Mac全回帰未完。公開保留。

**2026-12-16　21:48 JST　第2回追試2・第4回先行**　[176b03e0dの修正と版別の実測](docs/evidence/palw/devnet-seven-1216/real92-1216.json)。T12-MINER-002のREAL担保再検査と有償Originalの停止・復帰を分離。Python790件成功。先行Linux型検査は資源競合で中断、次の検査は隔離同期終了待ち。RC1本文21%。Mac旧失敗10/13件通過、plan32は全回帰・容量の確認待ち。新規Claim 0/2。公開保留。[手順と残件](docs/maintenance/testnet12-sessions-1216.md)

**2026-12-16　21:29 JST　第2回追試2・第4回先行**　[T12-MINER-002の親状態・署名と試験記録](docs/evidence/palw/devnet-seven-1216/gate91-1216.json)。旧版41署名と73参照を検算。全件で対象モデルの採掘認可根拠なし。既存RC1の追加2試験中1失敗。45569d829で試験データ、ff754436fで推論・送信直前の再確認を修正しLinux検査中。Mac別版の旧失敗5/13成功、標準決済の二度の再読結果が一致。軽量回帰790件成功。新会期は未署名、Claim 0/2。公開保留。

**2026-12-16　21:14 JST　第2回追試2・第4回先行**　[停止判定と資源の記録](docs/evidence/palw/devnet-seven-1216/session2-2114.json)。596a07369で停止要求後の無人合格を防止し、隔離制御421c844e5を固定。会期用174件と軽量回帰784件成功。eb47bfe70の監視は模擬プロセスのみ確認。Mac全回帰とメモリ約657 MBが不足し、新規会期は未署名、Claim 0/2。Linuxの本文13,068件、同期未完了。[5回計画・引継ぎ](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　21:00 JST　第2回追試2・第4回先行**　[試験内訳](docs/evidence/palw/devnet-seven-1216/session2-2100.json)と[セッション記録](docs/maintenance/testnet12-sessions-1216.md)。Macの旧失敗13件中4件成功。1,353件の全件照合を5d92c6ad6、ca4a41877で分割実行に対応。制御入力131件固定、軽量回帰770件通過。Mac全件、PQ、資源、署名後実動、Linuxの本文同期・再起動は未判定。新規有償Claim 0/2。

**2026-12-16　20:48 JST　第2回追試2・第4回先行**　[新規同期の再試験](docs/evidence/palw/testnet12-fence-30835-rc1/join-declarations-progress-1216.json)で、送信元の宣言不足解消後にヘッダー220,274件、staging確定、UTXO 86,999件の受信を確認。本文と再起動は未判定。Macの推定空きは必要量まで656,966,626 B不足。旧公開4台は選択DAA 30,918で一致。新規Claim 0/2。署名とテスト資金は承認済・未使用。[記録と次の判定](docs/maintenance/testnet12-sessions-1216.md)。

**2026-12-16　新規同期 T12-IBD-001 と第2回追試2**　[受信量・実ノードの初回試験](docs/evidence/palw/testnet12-fence-30835-rc1/join-1216.json)と[5回計画](docs/maintenance/testnet12-sessions-1216.md)。旧版の502,155,152 B超過を確認。両端RC1の隔離実機で37頁の再構成後に試験期限到達。同じDBで再試験、同期完了は未達。Mac新会期は未署名、承認は未消費。

**2026-12-16 19:45 JST**　[第2回追試2](docs/maintenance/testnet12-sessions-1216.md#第2回追試2)。新規隔離1会期の署名・テスト資金承認を受領。plan32は準備中で未消費。bf9ba4edfと7cae6d90fで復旧・決済・ROLEの判定を修正。Linux 234件、Macはb64050568で758件成功。メモリ1.34 GB不足、Court単独追試中、Claim 0/2。旧公開4台DAA 30,895で一致。IBD-001を並行実測中。

**2026-12-16 19:17 JST**　[第2回追試1](docs/maintenance/testnet12-sessions-1216.md)。d27a808c8で決済の親DAA、7d3339ddfで観測出力上限、5aca62ab1で容量見積もりの時計を修正。保存見積もりの不整合24例を拒否。Macオフライン751件、Linux217件、隔離版Rust対象21件成功。公開4台の親DAA 30,881を照合。98位置の4枠試験は実動件数に含めない。ディスク余裕6.58 GB、推定メモリ1.69 GB不足。新会期の承認待ち、新規Claim 0/2、未配備。

**2026-12-16 19:04 JST**　[5回計画の第2回、起動前で保留](docs/maintenance/testnet12-sessions-1216.md)。7673ccc7eで原資・役務上限、d7e0aee39で8台の必要量、f5aa094e4と16f622b07で制御ソース生成・停止後判定・予約前検査を修正。Macのオフライン744件、既存Rust26件、Linuxの対象210件成功。10会期の実測基準でディスク余力6.58 GB、推定メモリ不足1.34 GB。専用Genesis分を含む隔離1会期の承認待ち。新規Claim 0/2、公開DAA 30,877でMAD2の認可0/7、配備なし。

**2026-12-16 18:42 JST**　[全5回の第1回完了、第2回の準備中](docs/maintenance/testnet12-sessions-1216.md)。固定候補d423c70c4のLinux型検査・対象Rust49件・Python143件成功。別のドリルb51c8f52cのLinux再試験171件成功。第2回は隔離候補の現行資源・起動条件・復旧準備を確認する。第3回の新会期は署名・原資の承認待ち。公開前Goalは継続中。

**2026-12-16 18:33 JST**　[公開前の5セッション計画](docs/maintenance/testnet12-sessions-1216.md)で進める。第1回は固定候補のLinux検査と基準値の確定。b51c8f52cで会計の取得点・保存則・決済境界の検査を強化。Mac監査728件成功。[公開4台の同一DAAの親子](docs/evidence/palw/testnet12-fence-30835-rc1/ledger-30867.json)で会計・Courtを照合。既存債務と新規実動0/2は別判定。

**2026-12-16 18:25 JST**　[起動前の選択枝再検査](docs/devnet/seven-model-autonomy.md#起動前の選択枝再検査)を52f88331aで修正。対象133件・監査727件成功。公開4台のDAA 30,865で一致、MAD2未登録。無人0/2。[旧ビルド62件の退避](docs/devnet/seven-model-autonomy.md#macの退避と保護対象)でMacの実空き38.76 GB。

**2026-12-16 18:20 JST**　[隔離版のROLE V2起動前検査](docs/devnet/seven-model-autonomy.md#隔離ノードと検証ツールの照合)は両経路で一致。追加Python回帰56件成功、実動0/2。[旧版4台のDAA 30,861](docs/evidence/palw/testnet12-fence-30835-rc1/preflight-30861.json)は一致、MAD2原期限超過で公開不可。Linux RC1は対象Rust回帰32件と追加8件成功、型検査中。

**2026-12-16 17:49 JST**　[旧版4台でDAA 30,851を再照合](docs/maintenance/testnet12-release-checks-1216.md#4台の再確認と初回登録の期限)。4台とも停止時保存の概算余力あり。MAD2初回登録の原期限超過で事前検査は終了1。採掘認可0/7、通常版RC1未配備。既存会期と台帳は保全。

**2026-12-16 17:42 JST**　[起動前の再確認と決済の観測期限](docs/devnet/seven-model-autonomy.md#起動前の先端移動と決済観測の期限)。30c7591e2 の対象257件、267fa3e73 の監査回帰717件成功。Mac 106253615 の隔離用4成果物と旧genesis再読を確認。新しい実走・公開配備は未実施。

**2026-12-16 17:31 JST**　[隔離版の決済観測](docs/devnet/seven-model-autonomy.md#決済観測の固定と停止時の照合)を追加。106253615 CLI の引数確認、f23a1d64a のMac回帰604件成功。新規会期は未開始、無人実証0/2。[通常版RC1](docs/maintenance/testnet12-release-checks-1216.md#最小構成での公開前判定)はLinuxのPython 143件再試験成功。Rust回帰・型検査、現行DB復元余力、実動の判定を継続。公開保留。

**2026-12-16 16:48 JST**　[単一系列の計時と受賞前後の観測](docs/devnet/seven-model-autonomy.md#単一系列の計時と受賞前後の観測)。81366208bで1モデル2 Jobの計時を早期終了から分離。4台の途中観測を追加。Python 217件成功、新規実動は0件。[公開条件と復旧容量](docs/maintenance/testnet12-release-checks-1216.md)。

**2026-12-16 16:43 JST　[Mac空きと単一モデル試験の位置付け](docs/devnet/seven-model-autonomy.md#単一モデルと同時負荷の判定)**　整理後の実空き31,569,899,520 B。旧1モデル2 Jobの見積もりを600,659,770 B上回る。新会期の署名・原資・起動審査は未実施。通常経路で1モデルの決済・無人後継を先に検証する。TX-09の複数モデル負荷と全6件同時試験の判定は個別管理。d0d1e63d6のMac回帰540件、Linux通常版の隔離DB移行成功を実動に加算しない。

**2026-12-16 16:12 JST　[オフライン実行と残件](docs/devnet/seven-model-autonomy.md)**　Rust 106253615は対象32＋5件、保存済み1.7B再実行1件、Python b59c82f98は212件を確認。DAA 30,804の選択hashを固定入力にしてBASEとSmolLM2 2件をSDKで実行。Qwen 8K・2Mは原本照合と短い整数比較、2Kは再生成診断、LlamaはGGUFまで。新会期の有償決済0/12、BASE実復旧未達。[検証記録](docs/evidence/palw/devnet-seven-1216/verification.json)。

**2026-12-16 15:47 JST　[6モデルの計時・BASE分離](docs/devnet/seven-model-autonomy.md)**　755b5410eまで、Python回帰168件成功。公開4台の選択DAA 30,804までの追加42ブロックは全てHeartbeatで、登録7件の採掘認可なし。BASE復旧は未実証。有償決済0/12、同時稼働、無人後継、障害分離は未達。通常版RC1にはこれらの差分を含めない。

**2026-12-16 15:14 JST　[7件の再照合](docs/devnet/seven-model-autonomy.md)**　既存CLIで3現物のclass IDとinventory rootが一致、公開の採掘認可は未確認のまま。決済読取99b0d03f2、再起動c884edd52、停止時監視81b67c3c1。Python回帰148件終了0。新規有償決済0/12、BASE復旧・実機並行運転未達。CLIの先行試験は1c498886cを固定し実行中。

**2026-12-16 15:01 JST　[7登録の検証](docs/devnet/seven-model-autonomy.md)**　BASE復旧未実証、有償0/6件・完了0/12周期。配布記録と現物一致3件。4台で各モデルの採択元と受賞を追跡する変更を統合。Python回帰139件成功。CLI単体試験は `1c498886c` を別checkoutに固定して実行中。後続の `142121c4b`・`cc6b97620`・`955f92456` はこの実行に含まれない。未承認の署名や搬送、Genesis作成なし。

**2026-12-16 14:46 JST　新しいDevnet目標**　[登録別実動記録](docs/devnet/seven-model-autonomy.md)。登録7件をすべて追跡。利用者指定でBASEは復旧専用として別判定し、非BASE6件はそれぞれ有償Job、4台G14 Final、自然受賞、報酬拘束と決済、後継Jobを無人で2周期以上、同時稼働で600秒周期を検証する。障害分離・IBD・再編・再起動・世代交代も対象。時限条件は以下の旧会期や通常版Fenceへ遡及しない。現状は0/6モデル実証。

**2026-12-16 12:42 JST　Testnet通常版の配備**　利用者の指示で選択DAA 30,735＋100＝30,835を切替目標に固定。ローカルタグ `testnet12-fence-30835-rc1`、ソース `d423c70c4`。[固定記録](docs/evidence/palw/testnet12-fence-30835-rc1/manifest.json)・[切替記録](docs/maintenance/testnet12-feedback-1216.md#daa-30835-の通常版切替)。公開有効化と4台配備は承認済み。今回に限りLinux同一候補回帰・4台起動条件・無人有償Claim連続2件の未達を明記して進める。検証合格への読み替えなし。旧profileと合意規則を維持。公開切替はまだ行っていない。以下は各時点の記録。

**2026-12-16　目標9の改定**　Devnet、Fence、Testnet公開前後の判定から実推論開始間隔の600秒上限と換算件数を外す。過去の会期記録には当時の判定を残す。間隔は同一Miner・同一bootの単調時計で測り、性能比較に使う。時間超過だけを理由とする再試行は不要。

同一の無人運転で新規有償Claimを連続2件以上追跡し、指定EXEC到達、Panel開始待ち・完全再実行、4台での同一G14 Final、自然受賞、報酬拘束、次Jobを確認する。元期限・合意・安全条件と公開後の24時間・7日間の連続観測は維持する。[受入条件](docs/rfc/0020-devnet-release-and-migration.md#連続するjobの推論開始と累積義務の公開前判定)・[長時間の検証手順](scripts/drills/testnet_rfc_qualification.md)

**2026-12-16　Testnet 12:18版の追跡**　公開 `2b67d21d6` の26件を継続追跡。6d1d321ccでオフライン521件成功。Macで31b1f4c99のMiner試験は容量保護でコンパイル中に停止。登録時の2入力再確認、モデル照会の時点分離、費用署名前の実template再確認を追加。75fe75833を含むa6b51e477でMacのCLI検査から直列に再開。同期中断試験の実機適用は未完。DAA 30717でMAD2未登録。1 sompi診断は実額での指定席充足を保証しない。Mac隔離用ソース `a1c82e84a` で認可再判定とCLI表示を検査。DAA 2120の保護台帳の隔離コピーを2回再起動し現行17件は一致。公開Original 2件は選択枝1,257ヘッダーの全親状態で通常Claim行を持たず、Courtで受領2件・Final 1件を確認。照会範囲の相違を記録し、当初の試験終了コード3を保存。空DBからのPruned・Archivalは別途未実証。[公開前の確認表](docs/maintenance/testnet12-release-checks-1216.md)・[検証記録](docs/maintenance/testnet12-feedback-1216.md)。Fence保留。

2026-12-16 JST　[公開監査26件と隔離候補の検証記録](docs/maintenance/testnet12-feedback-1216.md)。固定版573fed011は保全。別worktreeの候補4b6bd224dで停止・IBD・RPC・Walletの対象回帰を通過。合意46件、DAA2120の単独Archival起動・再開を通過。空DB同期・複数実機・配布SDKは未判定。隔離会期での実推論開始間隔は617.038304秒。Finalは2件中1件、自然受賞は0件。Fence・公開は保留。 [公開前の残件26件](docs/maintenance/testnet12-release-checks-1216.md)。

12月12日18:07 JST、公開4台の選択先端 DAA 28,701／Blue 118,581 で未成熟報酬68行、未払18,852,985,889,712 sompi、pending anchors 15、決済済みfrontier DAA 18,348 が一致した。旧版DB・候補・再起動・旧版復帰の照合に同じ会計読取を追加した。12月4日の停止DBにはその採取時点の値を使う。[公開会計の照合記録](docs/evidence/palw/testnet12-public-accounting-28701.json)

## 公開720 DAAの実履歴と次回Job

DAA 27,360〜28,080の1,440ブロックと331取引を照合した。4相のヘッダー経過は合計114,849.040秒。既存取引にTB1・Court 1件・通常送金2件を加えたとき、両Massに収まる位置は1,176件。TB1とCourt 2件の同位置収録は0件。公開calendarの720 DAAは資源の予約周期で、実推論間隔は個々のEXEC選出とOriginal枠に依存する。[公開実測](docs/devnet/testnet12-public-capacity-evidence.md)・[次回Jobの依存](docs/devnet/testnet12-cycle-dependencies.md)

## 16:56 JST　旧Court回帰で隔離開始条件を満たさず

固定候補 `86908e665` の `fresh_public_bond_service_native_public_prefix_inherited_convicts_all_custodians` は通常役務の搬送と通報を実行した後に失敗。全回帰は続行中で、失敗理由と件数は終了ログで確定する。修正後の検証と容量検査を通すまで新genesis枠は未使用。[回帰ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/private-regression.log)

## 公開前の連続運転判定

隔離実走の新規Claimは0/2件。実測の推論開始は1回。公開判定には、モデル・入力長・同時Claim数・同時Court数ごとに、原期限内の処理と累積義務の解放を示す。 [状態遷移と依存](docs/devnet/testnet12-cycle-dependencies.md)・[モデル別実測](docs/devnet/testnet12-model-throughput.md)・[公開枠と累積義務](docs/devnet/testnet12-public-capacity-evidence.md)

管理GCは保持中と記帳済みのClaimをIDで重複排除して累積枠を数え、未完了記録だけを起動時に復元する。元の累積承認枠を使い切ると新規受付が止まる。署名済み世代の切替、稼働中に複数受付が集中する境界、元期限における実解放は実走で確認する。配送並行化と累積枠の修正は `57c0a6aaa` で統合し、現在の検証候補 `86908e665` に含まれる。固定候補のRust回帰・Mac通常版・Linux配布物の結果は個別に記録する。[固定候補の入力](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/linux/preflight.json)

追加の隔離8ノードは条件付きで1会期承認済み。ソースのビルド・回帰・容量確認後に独立genesisを生成する。最大2 Job、setup 3,000秒、全体7,200秒、新規ROLE V2発効DAA 41、8台ACK・47,500ms・100倍上限。実行枠は未使用。[承認された費目別上限](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/approval.json)

先行候補 `d2aab30c4` のNode全回帰は1,199成功・88失敗・1 ignored。CLI 411件・ライブラリ25件は別実行で成功。通常の通知socketは短いtempパスで単独成功した。旧G14・private factoryの発効順、Panel/producerの実装配線監査、Cargo既定メンバーの整合を調査・修正して候補に統合する。新genesis・資金操作は未実行。[Node回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/private-regression.log)・[CLI回帰](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/separate-misaka.log)・[モデル実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/duty-close-verification-wbdavjab/retained-memory-direct.log)

88件の失敗を分類し、旧private/G14 profileの発効依存、実行経路の監査、既定ビルドに必要な2 crateを修正。新候補は `86908e665a50f7816b13d6e531495822007667a8`。短い隔離tempで全対象回帰を開始した。旧G14 FullのDAA 0/40は計費recordがなく拒否される。Fullの正検査は既存recordのある18,400、RouteOnlyは0/40で確認する。公開用記録表の新規発効は含まない。承認済み会期は回帰・実モデル・容量が揃うまで未使用。[固定候補のcommit照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/actual-commit.log)・[一括回帰ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/private-regression.log)

## 2026-12-12 14:55 JST　隔離35932d9e終了、新規Claim 0/2

会期は12:54:47から全体上限7,200秒まで。設定作業は1,363.795秒（上限3,000秒）、資本実効待ちは4,759.245秒。DAA 1452の資本、同一台帳のPreflight（1回目で許可）、通常worker 11本の起動を確認。初回Job `7f2d667a…` の実推論は17.147秒、元Ticketは自然落選し送信取引は0。後継の実推論開始は0。新規Claim・G14完全再実行・4台Final・受賞・報酬拘束は各0。600秒の推論開始間隔は未測定。[通常Minerの計測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/ordinary-workers/timing/events.local-paid.miner-0.5032-86f7ebfa72b759402e4d8cff55ab95de.jsonl)・[起動許可](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/lifecycle-admitted.json)・[セットアップ実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/setup-timing.json)

4台の共通枝にROLE Ready 16/16とBlue 3172があり、同ブロックのROLE freezeが欠落した。指定費用を持つnode-3には署名意図が保存されず、node-1の空heartbeatは親の出現から241 msで同位置を消費した。前回成功時は1.891秒。後継KEY・HCR・EXECに必要なこの遷移を優先して修正・検証する。両EXECの指定Blue 2962→3642の実生成時刻差は761.148秒。隔離の100倍上限下でも、通常heartbeatの120秒＋猶予20秒を62秒刻みで満たすには3刻みを要する。候補の時計見積もりにはこの140秒を使い、固定した処理速度を実走で評価する。[ROLE両会期の比較](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-freeze-3172-comparison.json)・[4台の履歴](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/read-history.log)

最後の資源標本はDAA 1939／Blue 3887。会期は元の時間上限で終了コード1、8ノードは各0で終了しDBを保全した。追加genesis 1回の承認枠は消費済み。旧会期の署名・資金・元期限を引き継ぐ再実行は行わない。ROLE V2は今回無効。次の新規会期は修正版の一括検証後、対象版・発効条件・費用と時間上限を特定して判断する。[会期終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/exit.json)・[ノード終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/native-close-1797054888127218000.json)

## 2026-12-12 13:57 JST　配布前の停止DB照合と次の検証版

Seat5・Seat7の停止DBは2台合計1,903ファイル・13,079,634,641 B。各ファイルの内容が停止時manifestのSHA-256と一致し、照合前後で稼働中の公開ノードのPIDは一致した。[Seat5の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat5-verify.json)・[Seat7の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat7-verify.json)。公開候補を用いたDB移行・復元は今後の検証項目。

隔離運転中の `1c2f9459d` を親に、次回検証用ソース17ファイルを `96177e8df6889d615ec69c0062dddb4df3366e29`（tree `f82c4a11b2020b85c5464c7cc74743e6ba680258`）でローカルに固定した。[検証用Gitリポジトリ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/candidate.git)のrefは `refs/heads/codex/t12-release-observation`。4台のROLE台帳行からのroot再計算・再起動後の照合、分岐変更後の計測、署名済み受領記録とTCP接続別バイト数の観測、停止DBの独立コピー照合を含む。PythonのROLE・fleet・計測回帰は合計14件通過。Rust一括ビルド、物理搬送の実測、新規ROLEの実解除は未実施。稼働中の会期は起動時のバイナリ・設定を使用する。

## 2026-12-12 13:15 JST　隔離 35932d9e の初期配賦完了

固定版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の追加1回は12:54:47 JSTに開始済み。4席の初期KEYが選択枝に入り、321件の異なる出力を確認した。合計410.615 BILI、分割手数料0.8025 BILI。運転スクリプトが予定の8台のholderへ切り替え、全8台が同じ時計値に応答した。モデル資本実効化、2件の推論開始・Claim・Final・受賞、600秒間隔はこの時点で未確認。[起動記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/launch.json)・[配賦](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/initial-setup/execution/all-321-allocations.json)・[段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/stages.ndjson)・[8台の応答](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/active-fresh-eight-ack.json)

次の担当はこの運転の終了記録と通常workerの計測を引き継ぐ。署名前に固定したこのgenesisではROLE解除V2は無効。解除V2の検証には発効済みの契約、元期限前後の4台のrootと拘束額、再起動・IBD・reorg後の照合が別途必要。[固定版の検査範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/private6/offline-verification.json)

### 公開前に残る3項目の実行先

| 項目 | 現時点の成果 | 合格に必要な次の証跡 |
| --- | --- | --- |
| [ROLE解除V2](docs/devnet/testnet12-role-v2-verification.md) | 次候補の隔離Node・CLI・復旧レビューで同一の発効記述とSHAを指定できるようにした。旧8 BILIはDAA 2033〜2035の4台で照合済み | 固定ビルド、発効済み新規契約で期限前後の解除額と4台のroot、restart・IBD・reorg |
| [Court・共有枠・経済容量](docs/devnet/testnet12-public-capacity-evidence.md) | 公開・隔離の計測元と単位を整理。次候補の公開GC2検査CLIでcalendar幅・位置別上限・Minimalサービス間隔を出力する変更を追加 | CLIのビルドと実出力、同じ選択親での競合、実搬送と6時間保持のピーク、実受賞後の会計 |
| [Linux配布・公開DB移行](docs/devnet/testnet12-linux-db-migration.md) | IBM・host95の停止DB計1,912ファイルの名前とサイズが目録と一致。先行候補1c2向けLinuxビルドの入力を照合 | 最終ソース固定後に通常Node・CLIをビルドし、DBの各ファイル内容、移行・復旧、配布SHAを照合 |

<!-- t12-fence-sync-72005980 -->
## 2026-12-12 12:27 JST　追加隔離 72005980 の記録

**公開判定は保留。** 別承認の隔離1回を `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で使用。旧台帳と旧8 BILIを保全し、独立した鍵・DB・テスト資金を使用した。8ノードと4観測者はMac Studio上で1人が管理する。初回・後継ともにJoint Readyを選択枝と署名要求で照合。初回の有償推論は1件完了し、Ticketは自然落選した。後継EXECでは同居ノードのheartbeatが指定Blueを先に使用し、最後の受取先手数料の署名前に安全停止。2回目の推論開始なし。Claim・完全再実行・G14 Final・自然受賞・報酬拘束は各0件。600秒間隔は未測定。4台一致のDAA 1818／Blue 3642で8台とも終了。今回の承認枠は使用済みで、再開・署名の使い回しは行わない。次の隔離1回に限り条件付きで別途承認済み。下記の条件が成立するまでは新genesisを作成しない。 [実走と停止の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/result.json)

新規ROLE解除V2を検証用 `de92771df828be922470233c14d0acbacf97d192` で固定し、同じ38ファイルの差分を作業ツリーに反映した。Rust対象483件中480件合格、失敗0件。手動容量計測3件は未実行。旧8 BILIは元の拘束を維持し、公開網の発効DAAは未設定。今回の隔離実走は従来版のためV2の現物検証には数えない。 後継EXECの競合対策を別の検証コピー `86d8a07a676158d26e92893e18ac40f4f1d125e9` で固定し、2ファイルを反映。関連12試験が通過。実ノードでの再検証は未実施。 後継のVSS通信後の待機を含む統合版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の同じ43ファイルを元の作業ツリーで照合した。通常Mac版ノード・CLIはROLE版 `de92771df` でビルド済み。統合版は運転スクリプト663件、実装に関連する13件、隔離時計12件、保存済みのMetal 3件が通過した。新genesisでの追加1回はビルド、回帰、実モデルの短縮確認が前提。現時点で未使用。 [検証範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/scope.json)

[初回復旧と321件の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/checkpoint.json)・[実走の段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-fence-sync-01/runtime-eight-1797038263820667000/stages.ndjson)

<!-- /t12-fence-sync-72005980 -->

<!-- t12-c320-role-v2 -->
## 2026-12-12 09:26 JST　隔離実走 c320e23a の停止と新規ROLE解除の採択

**公開判定は保留。** 固定版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で承認済み新genesis 1回を使用した。隔離8ノードの起動時は4観測者の選択点が一致した。DAA 9／Blue 19で接続を再確立する間に、4台一致を待つ20秒の制限に達した。観測3台へのブロック伝播は採掘側の記録から21.461〜21.540秒後。最終的な4台一致は未確認。273.302秒で8台とも終了し、初回復旧の署名、初期配賦、推論開始、Claimは各0件。600秒間隔は未測定。[停止記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/result.json)

新規ROLE限定の解除を採択した。旧8 BILIの拘束と全履歴は維持し、発効DAAの設定と公開配備は保留。[実行計画と最新の停止条件](docs/devnet/testnet12-resolution-and-release-plan.md)を先に確認する。

<!-- /t12-c320-role-v2 -->

## 2026-12-12 08:27 JST　隔離候補 7d6dfb8b1 の検査、実走は未達

**新規Claim 0/2件、実際の推論開始0件。600秒間隔は未測定。** 実走したのは `ead948754250f05a70be3263909ca36e5263e1a1`。4台でDAA 2053・Blue 4119の停止時点を照合。下の[実走記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json)と[後継交換の集計](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/successor-exchange-counts.json)を参照。個別の起動枠は使用済み。既存の台帳、鍵、DB、署名履歴と拘束を保全する。旧Job・旧資金の再利用、再送、同じ開始票での再開をしない。

修正後の検査用コピーは `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e`（親は `6b5291628a1fc9df33ae8579bc749931d590294c`）。[Mac Studioの統合検査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/offline-verification.json) はオフラインで計1,109件合格（Python 663、CLI 410、ライブラリ 25、ノード関連の抽出試験 10、SmolLM2実モデルの別試験 1件。別モデルQwen2.5の拡張試験1件は対象外）。この版での新規genesis・ノード起動・署名・送信は未実施。主作業ツリーの既存差分を維持し、外部へのpush・公開配備は行っていない。

## 2026-12-12 07:59 JST　bb5862d1 は全台停止、2 Claimと600秒間隔は未実証

[実走結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json) は初回起動06:06:36から07:59:21まで6,764.619秒。上限7,200秒以内。初期setupは資本の有効化待ち3,255.025秒を除く1,953.226秒で、上限3,000秒以内。実走版 `ead948754250f05a70be3263909ca36e5263e1a1`、独立DBの隔離Devnet、運用者1人。承認済みの1回の枠は使用済み。終了点は4観測者共通のDAA 2053、Blue 4119。ノード8台は終了コード0、worker 11本と監督プロセスは終了。DB、鍵、署名journal、未コミットの既存作業を保全。既存のgenesisを再起動・再送しない。

合格条件は2件それぞれの新規Claim、完全再実行、G14 Final、自然受賞、報酬拘束、次Job、同じ実走での推論実開始2回の差が600秒以内であること。今回は初期設定の途中に手動復旧が入り、無人worker起動後の実開始とClaimは0件。初期設定からの全自動運転も未達。詳細は [引き継ぎ](docs/devnet/testnet12-next-codex-handoff.md) と PLANS.md を参照。

## 2026-12-12 06:25 JST　隔離実走 bb5862d1 の初期設定と復旧条件

実証対象は同じ隔離台帳で通常経路を通った2件の新規Claim。4台同一選択点でのPreflightを経て、2件それぞれの選出席による完全再実行、G14 Final、自然受賞と報酬拘束、後続Jobを確認する。推論開始間隔はMinerの実イベント2件のCLOCK_MONOTONIC差が600秒以下なら合格。加速時計の機能試験として記録し、公開環境の判定は分離する。

[追加の隔離1回の承認記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/review/decision.json) に基づき、固定ソース `ead948754250f05a70be3263909ca36e5263e1a1` を独立したDB・鍵・テスト資金で起動した。[元の開始票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-panel-exec-01/one-shot-start.json) は06:06:36 JST、上限は08:06:36 JST。setup上限3,000秒、合計7,200秒。元の2 Jobと費目上限を維持。既存ランへの書込み、別genesisの追加、公開操作は対象外。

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

### 2026-12-11 07f13 新規2 Jobの隔離承認

ユーザー承認は正規の第1・第2後継を用いる同一隔離台帳での新2 Jobに限る。旧Job0を再開せず、原資・署名履歴・正規後継の確認、同一4観測点のPreflight、通常無人実行で2件の推論・選出席完全再実行・4台G14 Final・自然受賞・報酬拘束・次Job、同一起動中の実推論開始間隔と600秒目標の比較を行う。1回の承認につき新会期は1つ。公開更新と新genesisは対象外。

### 2026-12-12 07f13 時間枠の変更

前回の停止を確定した上で同一2 Job用の実行枠を1回だけ承認。setupは既消費1,292秒を含めて累積3,000秒まで、今回の全体は開始から最長7,200秒。全台停止後の待機のみ除外し、起動後の再計時はしない。DAA・Blue・配賦と署名上限は変更しない。

## 2026-12-12 02:55 JST　旧HCR期限到達と登録競合の修正

旧07f13の8台は停止。DAA 1629、3席のKEY未登録、追加208出力確認済み、新規Claim 0件。通常テンプレートの競合防止を修正した。新しい隔離eb73ca4eの作成は承認された1回を消費済み。再作成と旧台帳の再使用を禁止する。候補 2d2dd1379124 の検証と初期設定を進める。[経緯と証跡](docs/devnet/testnet12-next-codex-handoff.md)

## 2026-12-12 03:31 JST　隔離eb73ca4eの初期KEY署名後に停止

初期復旧とモデルコンテナ結合が成立。初期配賦は14件送信、12件出力確認。DAA 75で全8台停止。席0のKEYは署名後、送信・保存前に先端が変化した。支払いを重複させずに同一署名を復元できるかの判断が必要。CLI保存順序の修正は作業ツリー内で型検査と試験12件に合格した。公開判定、無人運転、推論間隔は未達。[停止状態と証跡](docs/devnet/testnet12-next-codex-handoff.md)

## 2026-12-12 03:53 JST　隔離eb73ca4eの初期設定完了

同一内容での署名再生成は席0だけに実施し、4席の登録、321件の配賦、モデル採択、資本の収録を確認した。後継208入力と初期未使用61入力を照合済み。実効化と無人運転の結果は[引き継ぎ](docs/devnet/testnet12-next-codex-handoff.md)の最新記録を参照する。

## 2026-12-12 04:47 JST　初回EXECが原期限を通過、全台停止・再起動不可

初期KEY4席と321件の配賦後、隔離genesis eb73ca4e… はDAA 1452で資本実効化を4台で確認した。[起動審査](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/lifecycle-preflight-1.json) は起動許可あり、合格16、条件付き1、実動確認待ち8。setupは2,903.037秒、実効化待ち3,219.337秒を除外。04:47:05に有償運転枠を使用した。初回EXECの唯一の受付ブロックBlue 2962（DAA 1475）を通過。04:47:33にDAA 1478、Blue 2968で4台一致、8プロセス終了。新規Job登録・Claim・推論開始は各0件、600秒間隔は未測定。

[ワーカー0のエラー](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/ordinary-workers/worker-0.stderr)はPANELの支払先承認のgenesisまたは先端不一致。設定と権限上のgenesisは一致し、先端移動が有力。要求した親の記録がなく厳密な失効箇所は未特定。Miner登録のowner、funder、2つの資金入力の署名処理を通過したがパケット未保存。拒否を記録したPANEL子は署名前、並行する他2子は不明。初期KEYの限定許可を適用せず、署名再生成も期限延長もしない。4台の選択枝で運転前から停止まで23ブロックにJob用40入力の使用なし。[停止時の記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-role-singleton-01/runtime-eight-1797012303341330000/resume-02/stop-obligations.json)ではCourt・資料保持義務の全件解除は未確認。DB・署名記録・証拠を保全する。

元の契約は第3世代への代替を許さない。残りのJob単独起動、既存枠の再使用、旧台帳の巻戻しは禁止。通常経路の修正と試験を進め、新しい隔離genesisの追加承認を得た場合だけ次の運転へ移る。既存2世代の日程・費目上限を守る。

## 2026-12-12 05:12 JST　初回EXEC失効後の通常ワーカー修正とオフライン検証

隔離genesis eb73ca4e… はBlue 2968、DAA 1478で停止中。初期KEY4件、資本実効化と起動審査は成立した。旧実行枠は使用済み。新規Job登録、Claim、推論開始はいずれも0件。推論開始間隔、2件の完全再実行、G14 Final、自然受賞、報酬拘束、次Jobを未確認。初回EXECの唯一の受付点はBlue 2962、DAA 1475。既存の署名や契約を巻き戻さない。

[停止・差分・試験一覧](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-exec-stop-and-validation.json) と[4台の保存記録照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/exec-stop-four-wal.json)を再検証した。稼働版は 2d2dd1379124f7cb4ed71a446b173f2bbb27c83a、停止後の修正は作業ツリー 5262e95ee17374b18310115d6e678c88ef8b32a8 の未コミット差分。新規隔離genesisの追加1回を照会済み。明示承認と修正版の固定ビルド、実行ファイルの照合、新しい台帳上の事前審査が揃うまで起動・新規署名・送信を行わない。既存の公衆網、台帳、資金、署名journalと保持資料を保全する。

## 2026-12-12 05:45 JST　EXEC修正版のMac隔離ビルド合格、追加実走は承認待ち

**保存済みgenesis eb73ca4e… は終了。再起動不可。** 初期KEYは席0の同一本文の再生成を含め4席とも収録。DAA 1452で資本実効化を4台で確認し、初回起動審査は通過した。setupは2,903.037秒、全体は6,150.605秒で停止。初回EXECはBlue 2962、DAA 1475で収録なし。4台の最終点はBlue 2968、DAA 1478。署名後にPANELが拒否した登録の再署名・再送、次の世代への代替、旧入力の再使用を行わない。初期KEYの承認は別の署名に適用しない。登録・新規Claim・実推論開始は各0件。完全再実行、G14 Final、自然受賞、報酬拘束、次Jobと開始間隔600秒の実証は未達。[元ランの証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/same-genesis-exec-stop-and-validation.json)と[4台の台帳](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-singleton-verification-01/exec-stop-four-wal.json)を保全した。

最終候補は独立した検証用checkoutの ead948754250f05a70be3263909ca36e5263e1a1。[ビルド結果とハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/offline-verification.json)、[運転状態](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-panel-exec-verification-02/final-state.json)。元の作業ブランチは 5262e95ee17374b18310115d6e678c88ef8b32a8 のまま。候補の12ファイルが作業ツリーに一致した。元台帳を動かさず既存profile・genesisと8件の保管権限を再検査した。候補での初期設定、実動、署名・送信、公開操作、Linux配布版の検証は未実施。

## Testnet12 統合順の改訂
初回専用枠と安全に統合できるTB1・P0を優先し、最初の公開有償Finalを4台で照合する。残P0と無人継続、次にMDC-24・市場・Falcon・Slashを同じ公開網で実証する。互換性と初回機会を守れる場合に更新を集約する。採択済み機能は発効と公開実証まで追跡する。

2026-12-26 23時（日本時間）の目標は公開Testnet12で同一の有償ClaimのFinalを4台で確認すること。初回専用枠の隔離確認は途中経過。公開G1の正式条件・実証・監査、実際の配備と発効を維持する。

2026-12-25 公開4台は19時11分DAA 35,639、Blue 138,156で一致。初回復旧なし。隔離paid03は初回Joint受理子で起動前停止。 [記録](docs/maintenance/t12-autonomy-review.md#初回jobの原資と選択履歴)

2026-12-26 03時29分 JST。初回1件の隔離実証は同一ClaimのG14・Final、[停止後の復元と初期同期](docs/maintenance/t12-first-final-20261226.md#post-final)まで確認した。後続Job・世代交代を初回判定の前提にしない。公開4台はBlue 138529・DAA 35823で一致。初回復旧なし。公開Final未達。

2026-12-26 04時04分 JST。独立ラウンド版を初回Job監督と統合し、[同期途中の停止による選択停滞を修正](docs/maintenance/t12-tb1-recovery-20261226.md)。旧契約のFinal復元・通常IBD・再接続前の復旧は隔離合格。新規独立契約の有償実証と公開4台Finalは未達。03時59分の公開4台はDAA 35834で一致、初回復旧なし。

## 2026-12-27　隔離Devnet全46項目（pair46c、継続）

[同会期の判定](../evidence/pair46c/結果.md)は合格1、部分12、失敗1、前提不足18、未実施14。初代共同Readyと第2世代まで確認。空き容量の不足は解消。準備上限でworker起動前に停止。初代Job、6交代、自然受賞、決済、再投資、無人後続Job、全体完成、公開再現は未達。[再開点と固定版](../evidence/freeze22/handoff.md)参照。

## 2026-12-27　隔離Devnet全46項目（award46c・award46d再照合、継続）

[会期別の結果と再開条件](../evidence/follow41/結果.md)。award46cで8台Final、自然受賞なし、5行合格。次のaward46dは準備時の固定ファイル変更で停止、合格0行。会期の合算はしない。全RFC実装後の固定候補で新規会期を開始し、全46項目を同一会期の証跡で判定する。公開再現は別に扱う。

2026-12-27 続報　[全46行の会期別判定](../evidence/hold42/全46項目.md)を維持。[A09の準備時間](../evidence/parent45/結果.md)、[B05の並列進行](../evidence/parallel44/結果.md)、[C05の再投資](../evidence/watch43/結果.md)の観測を追加。実機合格は増えていない。全46件の合格まで継続。
