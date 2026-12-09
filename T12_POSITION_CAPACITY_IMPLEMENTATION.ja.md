# T12：初回受賞からPOSITION配分までの容量経路

- 記録日：2026-12-09（Asia/Tokyo）
- 対象：既存の隔離P2を維持した有限の後続確認Work。公開T12への配備・発効、最小検証GC2への移行は別の工程。
- 作業基点：`88501446af6a73820979581c89bbf532aecb8577`、既存の統合作業ツリー。
- 状態：通常経路へのソース接続と回帰ソースの準備を完了。Rust 37ファイルの構文解析を実施。型検査・Rust回帰の実行・候補ビルド・新候補のnative quote・実POSITION配分は未実施。
- この記録の数値は採択候補の算術投影であり、稼働中の設定値ではない。

## 1. 修正した問題

元Claimと確認Work 3件は別poolである。P2の独立性を維持すると、現行例では1poolあたり最低9回分のfull replayが必要になる。固定部分だけの4poolは722,311,588 Bで、640 MiBの上限671,088,640 Bを51,222,948 B超える。

既存の4台native previewでは1pool 180,898,184 B、旧Claimの保持20,089,560 Bが観測されている。この例の4poolと旧Claimだけで743,682,296 B、約709.23 MiBになる。TB1・dealer等の追加保持は別に必要である。

同じ保存観測から、4poolのverification予約と旧Court・ordinaryの合計は234,754,552,031となり、raw上限137,344,553,588を超える。stockの増枠だけでは解決しない。さらに旧4相では既存Courtを残したまま、新規poolとdealerの保護枠を配置できない場合がある。

根拠は[過去のnative preview](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-court-preview/native-preview.json)と[元の成立性記録](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/follow-on-material-20261209T103851Z/evidence.json)。これは現在の4台の再観測ではない。

## 2. 実装した経路

| 対象 | 変更内容 | 主な入口 |
| --- | --- | --- |
| 明示的な後継容量 | 元P2とは別のcapacity descriptorを追加。既定None、FILE＋SHA256、前Params・schedule、採択親、未署名後継を固定 | `palw_gc2/capacity_v1.rs`、`config/params.rs` |
| 合意状態と復元 | 発効childが実parentと未署名ROLEを照合して専用行を一度記録。境界前は行なし、境界後はexact一致。undo・snapshot・importに接続 | `palw_state_v2/gc2_protocol_profile.rs`、`palw_state_v2.rs` |
| 旧新Court | openingで元clockを選択。新契約は必要な長い期間とstockを明示。旧4相と新8/12/16相を同時に扱い、dealerの対向2枠を保護 | `court_schedule.rs`、`gc2_shared_phase`、`palw_winner_service_vector_fold_v1.rs` |
| KEY06／PLAN6 | 新KEY06を規則版2でcapacityに結合。PLANの原source DAAと元cohortでpolicyを選ぶ。前任には旧policyを維持 | `split_contract`、`shared_court_schedule.rs`、`gc2_dealer_lifecycle` |
| 通常registration quote | 実EXEC foldと同じP2全populationの需要計算を呼ぶ。fault stockの二重加算を防止。未確定人口はtyped pending | `gc2_panel_v2/booking.rs`、`paid_registration.rs` |
| 有限後続Work | 同じ選択親でcurrentの確定需要とfutureの下限を合算。各新規署名前に再検査し、既存signed resumeを優先 | `paid_submission/follow_on_capacity.rs`、`follow_on.rs`、`miner_series.rs` |
| Node／CLI設定 | capacityのprepare／inspect、private nodeとpaid-devnet CLIのpinned導入、Draft/Signのdescriptor一致、Nodeのparams/schedule一致 | `gc2_capacity.rs`、`main.rs`、`gc2_plan.rs`、private node |

将来jobの下限が収まっても `fullSeriesAdmissionProven=true` にはしない。担当・資金・実予約が揃った段階の通常見積りを必要とする。capacityは元profile ID、target、確認仕事量6・depth2、G14/Gate Cの独立性、報酬・Bond・既存期限を変更しない。

## 3. 数値候補と、旧targetが先に成立する場合

今回のコードは容量値を既定に埋め込まず、完全なdescriptorとして明示入力する。次の2案を算術例として準備した。

| 新規契約の項目 | 4poolとも新契約の例 | 元targetが旧R11のまま、後続3poolを新契約にする例 |
| --- | ---: | ---: |
| shared retained stock | 1 GiB | 1 GiB |
| 新period／width | 8／10 | 16／10 |
| service-unit DAA | 81 | 161 |
| Court data DAA | 278,478 | 553,518 |
| Court reexecution DAA | 10,240 | 32,768 |
| Court replay units/DAA | 1,716,734,575 | 536,479,555 |
| filing／adjudication／inclusion DAA | 46,494／486／80 | 92,414／966／160 |
| notice／余裕DAA | 320／256 | 320／256 |
| hard DAA | 336,354 | 680,402 |
| material／liability DAA | 336,476／336,476 | 680,524／680,524 |
| openingからのfunded span（+64込み） | 336,540 | 680,588 |

Courtの再実行budgetを減らさず、長い期間へ配分する例である。元Gate Cの署名済み再実行窓やTB1の期限をこの値で書き換えるものではない。DAAを秒や時間へ置換しない。

### 旧targetを見落とさない

8相案は、元targetも新clockで開く場合の例である。元targetが旧R11で先に署名・受理されると、旧の1pool verificationを維持しなければならない。旧target＋新3pool＋旧Court＋ordinaryは146,264,688,095となり、raw上限を8,920,134,507超える。位相も旧4相2件が新8相の4枠を占め、新3枠とdealer2枠を合わせると9枠になる。したがってこの混在へ8相案を流用しない。

16相案では旧4相の2件が8枠を占め、新3poolが3枠を占める。残り5枠から対向dealer2枠を保護できる。旧2件の異なるphase全6組合せ、batchと順次登録の両方をnative matcherの回帰ソースに追加した。

旧native観測のnon-replay上乗せを据え置く算術投影では、16相案の新1poolはverification 4,834,108,624。旧target＋新3pool＋旧Court＋ordinaryは114,397,802,555で、残り22,946,751,033をTB1・dealer等へ割り当てられる余地がある。stockは同じ観測例で743,682,296 Bとなり、1 GiBとの差は330,059,528 Bである。

これらは余裕のある候補値を作るための計算であり、全資源同時成立のnative判定ではない。現在の選択状態、登録ごとの実population、TB1・dealer、metadata、stage窓、料金・資金、実搬送機会を加えて通常quoteを通す必要がある。[算術入力・結果](../t12-capacity-implementation-20261209/candidate-arithmetic.json)。

## 4. 採択前に使う通常CLI

`palw gc2-capacity prepare` は公開入力だけからcapacityと新funding policyのcanonical bytes、SHA256、候補params/schedule IDを出す。鍵やRPCを読んで採択を実施するコマンドではない。

既存の `--paid-devnet-profile MANIFEST SHA256 ECONOMICS` と `--gc2-isolated-profile FILE SHA256` による元設定を使用し、次を明示する。

- input JSON：activation DAA、adoption anchorのblock/DAA/blue/inner state root、first/predecessor assignment・世代、Court全フィールド、retained bytes、period、width。
- funding policy：base manifestが束縛した元のcanonical FundingPolicy。
- 新規出力先：capacity binaryとfunding binary。既存ファイルは上書きしない。
- `inspect --input FILE` でcanonical hexを含む全設定を再表示する。
- 採択・導入時の `--gc2-capacity FILE SHA256` と `palw_gc2_capacity` overrideは同じchecked installerを使う。
- PLAN specの `capacity` にはhuman JSON objectではなく、inspectの `canonicalHex` 文字列を渡す。

元のbase P2導入と4DB bootstrap監査は継続し、capacityの採択は別のexact parent検査にする。最初の発効childが固定親を直接継承し、元のROLE選出にKEY・consent・proposal・authority・予約が先行していないことを確認する。署名済みの第5世代を付け替えず、その場合は実際の未署名後継を使う。

## 5. レビューと検証状況

| 確認 | 状態 |
| --- | --- |
| 通常API・CLI・Node・保存/復元へのソース接続 | 実装済み |
| 旧契約境界・cohort/policy・時刻/親・署名前設定の独立レビュー | 実施済み。見つかった未接続と型上の不整合を修正 |
| Rustfmt parse-only | 37 Rustファイル。全件exit 0、解析前後SHA一致 |
| 差分の空白検査 | 対象差分で成功 |
| 算術・phaseの組合せ検算 | 保存観測を入力に実施。native実行とは別 |
| 型検査・Rust回帰・新候補ビルド | 未実施 |
| 新候補での通常native quote・4台受付 | 未実施 |
| 同一Claimの実成熟・MOE3・POSITION | 未実施 |

回帰ソースにはdescriptorのframing、保護軸変更拒否、period4 alias拒否、旧None identity、exact unsigned parent、native rowの復元・undo/reapply、KEY06版分離、旧新funding policy、0〜64のopeningと全有効end、混在phase、P2最小需要、overflow、finite seriesのpending分類を含めた。追加済みであり、実行成功件数としては数えない。

[統合構文解析](../t12-capacity-implementation-20261209/consolidated-parse-only.json)、[変更一覧・固定入力](../t12-capacity-implementation-20261209/review-candidate.json)、[今回の差分](../t12-capacity-implementation-20261209/implementation.patch)を参照する。作業開始時のbefore imageはbaselineのSHAと照合し、他担当の変更は上書きしていない。

## 6. 次の一括検証

必要なソースと回帰準備を統合した。この固定入力を使い、通常featureの `kaspa-consensus-core`・`kaspa-consensus`・`kaspa-rpc-service`・`kaspad`・`misaka-cli` の型検査、関連Rust回帰、隔離featureの互換検査、必要なMac Node/CLI候補を一括検証する。配布候補のLinux x86_64ビルドと履歴再生は、同じソース・設定・成果物IDへ結び付けて別の結果として記録する。

通常と隔離のtarget/features、Cargo.lock、toolchain、source digest、最終commit、成果物SHAを固定する。既存2ファイル候補4a8c8821b579の許可と結果を今回へ流用しない。

[AGENTS.md](AGENTS.md)の「testnet-12 有償Claim・G14・Final Goalの実行規則」は、全実装を統合して具体的な範囲を提示した後、そのビルドへの明示許可を要する。`cargo check`・`cargo test`・補助ツールのコンパイルも含むため、今回の構文解析以後はその許可を待つ。

その後、実際の現在状態から候補descriptorを選定し、通常quoteで全資源を照合して採択・運転の判定へ進む。隔離4台の時計、鍵、送金、署名、ノード切替は既存の運転担当に統一し、今回のソース作業では操作していない。公開配備・Fenceは別判定とする。
