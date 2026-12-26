# Testnet12 TB1 初回復旧と316 DAA候補の公開移行

対象ソースは `16ca53a05c`。公開4台の同一選択点で初回復旧・旧bootstrap準備がともに `absent`、前任計画の準備・EXEC窓がともに `expired`、採掘認可3/7という観測を前提とする。観測は [PLANS.md](../../PLANS.md) と [公開確認点](testnet12-final-checkpoint.json)。

## 現行公開設定で通る範囲

- 前任計画の準備には元の厳密な Blue と EXEC 開始前の DAA が必要。期限通過後の状態は通常の `ReviewInitialRecovery / ExpiredUnusedBootstrap`。棚上げされた準備を現在の時計へ移す経路はない。4台で前任manifestを検証し、peer・import世代・選択親・候補Blue/DAA・仮想親集合・状態rootを固定して、先行準備／復旧の不在と資金・担保候補を再照合できる。`unavailable` や再編で見えなくなった記録を未使用と扱うと手続きが異なる。[起動分岐](../../scripts/ops/testnet12_tb1_startup.py)・[初回在庫観測](../../scripts/ops/testnet12_tb1_initial_review.py)
- 通常nodeには TB1RCV03 の初回復旧、鍵拘束、共同Ready、EXEC/PANEL/ROLEの選択受付が既にある。現行の公開復旧 ruleset は同じ common recovery・common roles・current protocol の固定有効化点、公開T12 genesis、前任plan、stage policyを使う。今後の候補位置を使った `tb1-common-recovery-preview` で、親のfinalityに結び付くanchor、初回未消費、元の準備不在、4つの資金付き独立席、段階別予約、子での受付窓、4鍵搬送余地を検査できる。preview 成功から前任3/4のML-DSA承認や受理は確定しない。合意は receipt、候補位置、予約、前任署名と4つの鍵commitmentを実物で確認する。公開初回復旧権は正式条件採択と必須検証が完了するまで保留。[復旧契約](../../consensus/core/src/palw_tb1/common_rebootstrap.rs)・[通常node受付](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs)・[読取RPC](../../rpc/service/src/service.rs)
- MAD2認可はこの復旧とは独立。既認可3件からTB1の席・共同Ready・正規EXEC準備は導出できない。一般ブロックとモデルの照会は可能。通常新規有償HEX64の公開Finalには、当該モデルの有効YES、資金付きEXEC予約・元期限、同一Originalと選出G14の承認が必要。316 DAAのタイミング設計だけではこれらの成立を判定できない。[公開登録の選択検査](../../misaka/apps/cli/src/paid_registration.rs)・[EXEC必要報酬枠](ordinary-paid-path-1221.md)

## 採択後の実装・検証の不足

| 境界 | 隔離と公開の差 | 公開へ進む条件 |
|---|---|---|
| Genesisと起動入口 | 隔離用 `--tb1-generation-rules FILE SHA256` はpaid devnet manifest組立後専用で、そのgenesisと前任params/scheduleを拘束する。通常公開nodeは既存 `OverrideParams.palw_tb1_generation` で同型を受けられる。既存の起動入口を使えるため、316の数値だけで新規decoderや公開genesisの作り直しを要する根拠はない。 | 隔離のBorsh・descriptor・署名原本を持ち込まず、正式採択された相対窓から公開T12 genesis、最新の正規前版params/schedule、将来の発効DAAを拘束する公開 descriptor と配布設定を生成する。既存の公開reviewは主に未署名または旧368 DAAの診断。公開用の固定成果物・全4台の読み取り事前照合・新旧起動と実byteの検査の接続が残る。 |
| 発効位置 | `Rules::valid` は公開MAD2有効化以後、同一genesis、正確な前版ID、同一DAAの既存Fence・年次カタログとの衝突なしを要求する。既設generationの上書きや前版にpublic GC2/Court/PQがある組合せも拒む。許容済みの合成は明示の前版検査に依存する。 | 最新4台の選択DAAから通常の+100を基準に別途承認された将来位置を決める。他のoverlayとの順序が実際に受理されることを固定成果物で確認。採択された組合せの受理仕様に不足があれば対応する検証・互換回帰を追加。既存の common recovery/current protocol の起点は移さず、MAD2専用初回Fenceと共有しない。 |
| 初回と後継の署名対象 | 初回復旧receiptの `terms.next_schedule` は初回plan自体のhash。後継 `Rules::id()` は別の ROLE terms の `next_schedule` に入り、その `policy_root()` が初回ROLE roundの `freeze_policy` に一致する。さらに復旧receiptの `valid_from_daa` がgeneration発効以後でなければ新版の探索が起動しない。 | 正規候補Blue/DAAと実anchorから初回planを再生成し、別の後継termsのcommitmentと紐付ける。採択された初回窓・後継窓、同じsuite、4鍵commitment、実親のcapacityとVSS/ROLE/Original/Finalの順序をnode previewとテンプレートで照合。発効前に消費した初回権を新版へ転用できない。 |
| 判断の保存と旧履歴 | 旧DBのネイティブ行は作成位置のIDで識別され、`consensus_params_id_at_role_cut` はgeneration発効前の設定を再計算する。復旧ではreceipt・鍵・証明書・権限とstage予約を同じ選択状態に保存。後継の合否は `TB1GEN01` に書き、後日の空き容量で拒否を再抽選しない。 | 既存DB・4台同一状態を保全したうえで、発効直前後の再生、選択枝切替、再起動、Pruned/Archival IBD、旧契約の元期限・予約・rootを照合する。欠損は読取エラーとして保留し、再署名や世代作り直しの根拠にしない。 |
| Holder/Miner実動 | 隔離用の候補8席、継続委任、支払・鍵journal・生成手順は専用権限で起動。通常nodeのコンセンサスがprofileを受け付けることと、公開Holderによる継続資金・役務・正規成果物が揃うことは別。 | 316候補を専用隔離genesisで8席・6世代連続と第7準備まで実動し、通常のEXEC/Original/G14/Final、同行の実費・予約・復元を照合する。公開を採択した後は同じ数値を公開の承認範囲・独立鍵・確定UTXO・通常Holderの起動/再開入口に接続。隔離専用v4入力の実績を公開委任として扱わず、既存の公開許可で表現できない継続委任は別途実装・受理確認が必要。 |

[採択前316試算と実測の残件](tb1-clock-limits.md)・[隔離descriptor](../../scripts/ops/testnet12_tb1_isolated_rules.py)・[公開未署名review](../../scripts/ops/testnet12_tb1_generation.py)・[generation検査](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)・[overlay検証](../../consensus/core/src/config/params/validation.rs)・[記録時profileの復元](../../consensus/core/src/config/params/identity.rs)・[選択済み履歴の読取](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs)・[世代・資金journal監査](audit-tb1-1221.md)。

今回実施したのは静的照合と文書差分検査。316の隔離実走、公開descriptorの実バイナリ検査、履歴復元と4台発効は未確認。
