# 次期PALW版の公開までに残る作業

2026年12月9日 JST。対象は次期公開testnet-12版。公開済みPre-releaseの実績は、次期候補の合格判定とは区別する。判定基準は [GOALS.md](GOALS.md) のG01〜G13、進捗と候補差分は [PLANS.md](PLANS.md)、更新手順は [リリース手順](docs/operations/releases/release-process.md)。



## 12月9日 — T12残実装の候補差分

**依頼された公開KEY06／PLAN6、有限の後続確認Work、I17の通常経路をソースへ統合した。今回の追加差分は未ビルド・未実行であり、公開配備・Fence有効化は引き続き保留する。** 操作入口、入力schema、元契約の保全条件、対象回帰と次の一括検証は [T12残実装記録](T12_REMAINING_IMPLEMENTATION.ja.md) にまとめた。

| 対象 | ソースで接続した内容 | 次の判定 |
| --- | --- | --- |
| 公開KEY06／PLAN6 | 通常CLIの公開設定prepare／inspect、実前任Params、通常Node内の4 DB・journal・material監査、公開scopeを結ぶ署名・受付・native保存／復元、RPC一致確認 | 通常featureの型検査・境界回帰・実4状態監査。公開profileとDAAの実値は未採択 |
| 後続確認Work | 既存有限series、実assignmentの後継、対象Claimのnative受賞・認証・成熟、通常P2／PLAN6／DEAL2と原資の署名前照会、署名済み義務の再開、実決済・POSITION確認 | 元の容量・期限・資金内で成立する実経路。現在の新規順次4 poolはmaterial下限で不足する |
| I17 | 明示的なSCHEDULE／RateClockと、GC2 first maturity時のExecCredit一回発行・通常delta／復元 | None互換、発効前後、二重発行・期限延長・reorg・復元の対象回帰と実経路 |
| 通常資金照会 | 公開入力だけの `wallet quote-send` と `wallet send --quote` の入力・上限・選択点照合 | native fee／各Mass／stale quote／重複入力の回帰 |
| 最終Linux候補 | 下段のbc45成果物と正規T12履歴を比較基準として保存 | 新ソース固定後のnative buildと、同じ最終digestによる履歴・更新・復旧の再確認 |

現行P2は1 Workの重み2、必要仕事量6・深度2。元targetと後続3 poolの固定material下限722,311,588 Bは640 MiB（671,088,640 B）を超える。今回の実装はこの拒否を明示し、上限・保持期限・Bondやfeeを変更して回避しない。現行profileに一律6時間の資料解放はなく、下段の過去の検討値は現行の解放規則を意味しない。

T13、未採択の600秒Final・6時間Court・7日無人運転は今回の実装に含めない。隔離4台の時計・署名・送金・ノード操作は、利用者が指定した既存運転担当へ統一したままとする。今回のビルドはAGENTSの「全実装統合後に対象を提示し、そのビルドへの明示許可を得る」規則に従う。以下のbc45合格値は追加差分の合格値へ読み替えない。

## 12月9日19:34 JST — 固定候補bc45の最新判定

**公開testnet-12への配備・Fence有効化は保留。固定候補の既定日程・ROLE引継ぎと、native Linuxでの既存T12履歴の更新・復旧は合格した。新しい同一Claimの全経路は継続検証中である。** 下段の時刻付き記録は、各時点の結果を保存した履歴である。

| 項目 | 最新の実測 |
| --- | --- |
| 固定ソース・回帰 | `bc45dc21e16bc110792a96fb3c28e9d124d7dcfa`。型検査合格、Rust 1,239合格・0失敗・9既存ignored、Python595合格・skip0。 |
| 既定日程・ROLE引継ぎ | 同じ選択親・予約から4台の472 B proposalが一致。KEY06四件、HCR、CHOを正規受理。独立した歴史state proofとaccepted transaction groupで、同じ後継authorityとEXEC/PANEL/ROLE日程を照合。[KEY06](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/four-key06-historical-20261209T100233.525032Z/result.json) ／ [HCR・CHO](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/gen5-handover-historical-20261209T102449.262187Z/result.json) |
| 第5世代のordinary Bond | 4本を通常登録し、全台の担保合計14,225,984,448,000 sompi、実手数料合計1,679,748 sompiと署名本文を独立照合。native storage massの0→計算値1だけを厳密に扱う観測器修正を確認。KEY06の別枠手数料は承認済み2,631,848 sompi。[4本の独立照合](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/four-ordinary-bonds-20261209T103025.205892Z/summary.json) |
| G09・G10／現在の固定候補 | 19:24 JST完了。通常native Linux x86_64 muslの同一バイナリで、正規T12の577本体再生、cold restart後578本体・564受理群、6認証carriageと7時点の型付き資産台帳が一致。953ファイル・6,548,965,088 Bの旧backupを照合し、元DAA24338へ復旧。更新後はDAA24620で一致。[完了index](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/linux-final-preparation/final-native-bc45dc21e16b-complete.json) ／ [独立監査](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/linux-final-preparation/historical-bc45dc21e16b/independent-history-audit.json) |
| 残る新規経路 | 同一Gen5 ClaimのOriginal・G14・GC2全段・Final・受賞・経済成熟・MOE3・POSITION、およびその未決責任を持つrestart・reorg・IBD・保持期限の実証。後続確認Workを元の容量・期限内で通せるかも照合中。 |

Linuxの埋め込みfull commitは上記bc45と一致。Node SHA256は `13ed13c6de18d23501cc4cdc2225aff2bd9e14cc614870dbed920150e5b15620`、CLIは `4d2d33bd51de1ca4b3530db0472ca4003a79c3935f212c26a4edcf3a7b556d86`。同じDB保存点でPALW・UTXO・EVM・consensus identityを比較し、26 Bond、83 Claim、194 Panel責任（予約321,846,396,012,170 sompi）、15 Panel役務、84段階別Court、既存POSITION 2行・10,198 unitsを保全した。開いたCourt sessionは0件、履歴のMOE3 market/positionは空集合であり、新規GC2の決済成功を示す結果ではない。新しい公開profile・KEY06/PLAN6入口・Fenceを採択する候補が変わる場合は、その固定commit/digestとの対応を別途判定する。


## RFC改訂後に増えた残作業（隔離R13の引き継ぎ）

**公開までの作業に、共有マーカー予約の実装3件と、その実証2件が加わった。** RFC改訂は完了。改訂した規則でGC2の全段階が収まるかは未確認。第4世代の署名済み日程と元のEXEC受付機会は保全する。1ブロック1マーカー、既存Court予約、通常処理枠、Mass上限は従来の条件を使う。[RFC-0006](docs/rfc/0006-tb1-randomness-and-release.md) ／ [RFC-0011](docs/rfc/0011-gate-c-and-consensus-credit.md) ／ [RFC-0014](docs/rfc/0014-exec-schedule-and-capacity.md)

現行の読み取り照会では通常3案と全段＋10,000 DAA案が4台とも2件／上限1件で拒否された。GC2のDAA窓からblue scoreの上端を絞れず、ROLE予約と重なり得ると判定した。ROLE後にGC2をまとめる案の最低2,010 DAAは現行候補に対する必要条件の算定で、その順序を実チェーンで試した結果ではない。[4台の照会と後置案の下限](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-marker-actual/ordering-feasibility.json)

| 区分 | 追加された残作業 | 完了の判定 |
| --- | --- | --- |
| 実装1 | **選択枝共通の枠識別と判定**。選択親を起点にブロック位置を識別し、既存TB1・Court予約を照合。合意規則からblue score・DAAの到達範囲を導出し、DAAの増分を枠数に換算せず、マーカー・Mass・bytes・検証量を検査する。 | 同じ親・契約・予約から割当または拒否理由が決定的に一致。到達範囲を保証できない場合は受付を拒否。 |
| 実装2 | **TB1の引継ぎとGC2の通常受付に接続**。ROLE・後継認証・切替の枠を優先保護し、隔離候補の7段階101単位を依存順に配置。CLI/RPCの署名前照会と合意受付で同じ計算を使い、契約版・予約起点・割当commitmentを署名に結ぶ。選択親が変わった場合も受付時に再計算する。 | 元期限内に全枠を確保できる場合だけ新規予約と資金拘束を同時に確定。重複や不足で一部だけ記帳されない。 |
| 実装3 | **永続化・復元・未成功終端**。予約と消費を選択枝の状態差分に記録し、reorgでundo・再適用する。契約が認める期限内の追完を処理し、枠が尽きた場合は元契約に従い終端する。 | 従来の署名済み予約、曝露journal、署名ロック、資料義務、未決責任、返還と精算条件を保全。枠不足だけでSlashしない。 |
| 実証1 | **候補日程の4台読み取り照会と境界回帰**。現行4案を比較に使い、DAAの据え置き・飛び、同一ブロックの重複、既存Courtとの競合、期限超過、reorg・restart・IBDでの復元を照合する。 | 同じ選択親で4台の割当・予約commitmentまたは拒否理由が一致。成立する候補を得るまでGC2担保を拘束しない。 |
| 実証2 | **隔離4台で引継ぎとGC2全段階を実行**。順序・枠・担当席を確定し、それぞれの元期限内にROLE・後継切替とGC2の全段階を通常経路で受理させる。 | 各carrierの選択ブロックと実DAA、4台の予約・消費・状態を照合。Gate C成立後は6時間保持と解放を追跡し、未決Court資料を保全できることを確認する。 |

**なお残る条件。** 正確な割当でも現世代に全枠が収まらなければ、次の未署名世代でROLE準備を前倒しし、後継選出・鍵認証の依存順を維持した日程で再照会する。別世代で受け付けるときは、その世代の正規の担当席による新規契約とする。実際に必要になるかは日程照会後に判定する。

**以前からの独立した残件。** GC2の適格ディーラー4席と資金は別条件。R13の監査点では利用可能な既存ディーラーBondは0本で、現行条件の新規4席分は最低14,225,984,448,000 sompiと算定されている。日程が通った後に資格と原資を再照合する。同じClaimの実SmolLM2計算・Final・PALW受賞・Ticket一回消費・経済成熟・MOE3実決済・POSITION配分、最終候補でのG09/G10、公開Fenceと4台への配備判断も残る。[R13の担保監査](../t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/gen4-gatec-bond-audit/summary.json)

**進める順序。** 元のEXEC受付機会を保ちながら、共有予約の実装と試験準備を統合する。許可後に同一候補で型検査・回帰をまとめ、先に4台の読み取り照会で成立日程を確認する。その後に必要な資金・署名を扱い、隔離4台で実受理と決済まで追跡する。公開候補のLinux再検証と公開配備・発効は隔離実証の後に判定する。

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

### Bond・反証権を維持する隔離候補

新規にも元のBond・資料期限とOriginalの受付機会を確保するため、上記6,144 DAAの比較案を再実行3,520 DAA・論理保管枠640 MiBへ改定した。旧保存点の予約を含め、新規2件なら検証容量に19,964,962,507単位／DAAの余裕。新規3件では検証容量が24,988,062,609単位／DAA不足する。先行分の計算義務が終了した場合の比較値は新規3件で2,485,478,240単位／DAAの余裕。旧資料は解放条件が調うまで予約する。0〜64の全65受理位置で元の実効Bond・資料・notice期限が一致し、65は両条件で拒否された。[4保存状態と実効期限](../t12-candidate-88501446/rdc-p2-live-blue3710/r11-court-preview/compat-preview.json)

過去の異なる9 Claim・21 TRACEを読み取り、同じClaimのMiner・資料提供者・G14で内容が一致すること、異なる4 Claimを比較した6組では各四Rootがすべて異なることを確認した。3件は各98位置を個別に可逆圧縮し、ランダム順での再読込み294位置が原本と全バイト一致した。符号化量は1件245,669,629〜245,773,497 B（元343,216,384 B）。元Claimの受賞観測後7時間32分でも、資料解放RPCは全4台でfalse。通常の保管CLIで複製上のGC拒否、保存済みinventoryから空のディレクトリへの完全復旧を確認した。6時間後の一律削除は現行の反証・決済・資料保持条件に適合しない。[9 Claimの実測](../t12-candidate-88501446/rdc-p2-live-blue3710/storage-rehearsal-20261209/ARCHIVE_ROLES_AND_RETENTION.ja.md) ／ [3件の可逆圧縮](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/historical-trace-frame-recovery.json) ／ [4台の解放判定](../t12-candidate-88501446/rdc-p2-live-blue3710/storage-rehearsal-20261209/live-archive-release.json) ／ [通常CLIの復旧](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/operator-archive-restore-result.json)

## 現在地

Mac Studioの既存隔離4ノードで、実SmolLM2の自然当選、Original受理、G14承認、Final、PALW原資ブロック、受賞取引まで成立。Finalはblue 3,706、原資ブロックは3,708、受賞取引3件は3,709／DAA 1,854。対象Claimは `dfdb2951…6256a971`、受賞額は320,084,650,080 sompi。[Studioの受賞応答](../mac-devnet-short-court-rolling-three/evidence/mac-devnet-short-court-rolling-three-generation2-studio-single-award.json)

受賞直後の子（blue 3,710、header DAA 1,854、virtual DAA 1,855）で、隔離4台の選択枝を再照合した。受賞coinbaseと3件の受賞取引がこの子で受理され、原資320,084,650,080 sompiの全額が同じ未使用の `MOE3LOCK` 出力にある。適格な後続アンカーは元契約の必要30件に対し0件で、Court条件・safe frontierの到達・経済成熟は未成立。市場・役務への支出は各0 sompi、受賞MinerのPOSITIONは0 atoms。[4台の決済照合](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-four-node-settlement.json) ／ [Miner・Panelの責任lot](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-responsibility-lots.json)

隔離 `devnet-1` のP2をblue 3,710の保存点から新規採択した。発効DAA **1,856**、確認仕事量 **6**、確認深度 **2**。980 Bのmanifestを同じ候補ノードで元4 DB・保存4 DBと照合し、両方で4台一致、失敗0件。12月9日に署名履歴1,234件を保全して候補4台へ切り替え、全台の同期と状態ルートを照合した。正規選択枝はblue 3,712（header DAA 1,855、virtual DAA 1,856）まで進んだ。R9で履歴参照が復旧した後、全4台で初回P2テンプレートがversion 2になり、通常投影が拒否した。この初回テンプレートを修正したR10の発効結果を次段に記録した。[切替と元の署名履歴](../t12-candidate-88501446/rdc-p2-live-blue3710/runtime-switch.json) ／ [4台の初回テンプレート](../t12-candidate-88501446/rdc-p2-live-blue3710/r9/first-active-templates.json)。[採択記録](../t12-candidate-88501446/rdc-p2-intake-blue3710/P2_ADOPTION.ja.md) ／ [manifest原本](../t12-candidate-88501446/rdc-p2-intake-blue3710/isolated-p2-blue3710.borsh)

12月9日02:19 JST、修正版R10（Node SHA-256 `03245c46b10343d10cdae041495bc4ae083e2fcb607f2766fe71781f19f4dc41`）で隔離P2の稼働切替と発効を完了した。4台すべてが同期し、blue 3,712／DAA 1,855のversion 2から、blue 3,713・3,714／DAA 1,856とblue 3,715／DAA 1,857のversion 3へ進んだ。3つの正規ブロックで、採択したprofile、SecurityParent、受理順序、PALWとUTXOのcommitmentが全台で一致した。境界のブロックはheartbeatで、新規P2 Claimの認証仕事量6・深度2は別途実測する。[発効境界前後の4台の実ヘッダー](../t12-candidate-88501446/rdc-p2-live-blue3710/boundary-result.json) ／ [R10ビルド](../t12-candidate-88501446/rdc-p2-live-blue3710/r10/build.json)

R10で、空DBからpruned設定とarchival設定の受信ノードを個別に接続した。両方とも通常IBDが終了し、発効後blue 3,715の正規ブロック、PALW・UTXOルート、停止後の同じDBからの復元が一致した。pruned設定での整合照会は初回に更新中の一時拒否を受けたため、ブロックを固定したまま再照会し、別の空DBでもP2P側の正常終了を記録した。pruning pointを進めたスナップショット取込みは今回の結果には含めない。[pruned同期](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-pruned-co2gy4_7/result.json) ／ [pruned再起動](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-pruned-co2gy4_7/reopen-result.json) ／ [archival同期](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-archival-iw1d_sva/result.json) ／ [archival再起動](../t12-candidate-88501446/rdc-p2-live-blue3710/ibd/r10-archival-iw1d_sva/reopen-result.json)

G06は、専用のdevnet-v5実台帳をR10で4台に復元し、新規LMC送金10,000,000 sompi、EVM預入39,250,000 sompi、EVM内送金、deploy・call（戻り値42）、1,000,000 sompiの出金UTXOを照合した。続いて同じ4 DBを再起動し、通常のREVERT取引についてstatus 0、gas 21,040、手数料168,320 wei、nonce 10→11、送付額の巻戻しを4台で照合した。各運転の最後に全4台が正常終了した。対象は専用G06台帳であり、P2のClaimに対する経済成熟は別途実証する。[G06結果](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/G06_R10_RESULT.ja.md) ／ [正常取引](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/positive-result.json) ／ [REVERTの会計](../t12-candidate-88501446/rdc-p2-live-blue3710/g06-r10-positive/self-revert-verified.json)

## 先に進める実装と検証

| 順序 | 残作業 | 合格証跡 |
| --- | --- | --- |
| 1 | 既存受賞の会計を閉じる（G05） | 元Ticketに対応するattempt・work・予約slotの消費、受賞receipt、拘束原資UTXO、Miner・G14 Panelの責任lotは4台で一致。同じ原資要求を4台の通常テンプレート入口で再照会し、全台で `AlreadyConsumed`・再試行 `Never` を確認。受賞前後のMinerのPOSITIONと市場の実reserveはともに0のまま。残る項目は候補ブロック受理側での重複拒否の実証、経済成熟receipt、原資から市場・役務への支出、各役務支払先の実UTXO、決済前後のPOSITIONと実reserveの増減。[Ticket消費](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-ticket-transition.json) ／ [再要求への応答](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-repeat-source-preview.json) ／ [受賞前後の市場](../mac-devnet-short-court-rolling-three/evidence/rdc-g05-dfdb2951-market-edges.json) |
| 2 | 通常経路の残接続を統合する（G02–G05、G07、G11–G13） | TB1段階ごとの署名取引・元手数料入力・釣銭・receiptを保存し、共通Panelと予約解放へ接続。実accepted historyから認証仕事・SecurityParent・選択枝を復元し、UTXO/PALW/EVMを同一状態で照合する。Courtの分割反証、裁定、実回収、報酬成熟まで通常入口を確認。 |
| 3 | 1つの候補を固定し、一括検証する（G01、G06、G08） | ソースcommit・差分・依存・feature・埋め込みcommit・SHA256を固定。許可範囲で型検査・対象回帰・候補ビルドを直列実行。LMC送金、EVM入出金・deploy/call/revert・gas/nonce/receipt、通常速度・保持資料・DB/WALの実測を記録。 |
| 4 | 同一候補を隔離4ノードで実証する（G02–G05、G07–G08、G11–G13） | [採択した隔離P2](../t12-candidate-88501446/rdc-p2-intake-blue3710/P2_ADOPTION.ja.md)（発効DAA 1,856、確認仕事量6・深度2）で、blue 3,710の既存4 DBからの同時復元・切替と境界前後は完了。採択時の旧profileは4台とも `isSynced=false`。署名履歴を保全した切替後は、4台とも同一P2 profileで `isSynced=true` を確認した。先行Claimの責任期間中に通常workerで2件連続受賞。独立したStudio利用者2人、Courtの3件以上の同時予約・超過拒否・解放、GC2の後参加反証・Slash・実回収、認証履歴と成熟を照合。restart・reorg・通信復旧・pruned/archival IBD・GC後も台帳と署名履歴が一致することを確認。 |

## 公開前に必要な外部入力と更新判定

- **G09 正規testnet-12履歴**。IBMに稼働する正規testnet-12から、元の2サイトと一致するDAA 24,338を起点に24,620までの連続した選択枝564ブロックと、側枝を含む578ブロックの全本体・受理取引IDを取得した。旧境界24,618を含む圧縮DAGをMacに保存し、SHA-256を固定した。[保存した正規DAGのmanifest](../t12-candidate-88501446/rdc-p2-live-blue3710/g09-ibm-history/capture-manifest.json)。R10での再生と復旧結果は上記G09の証跡を参照。最終公開候補で同じ基準を再照合する。
- **G10 native Linux x86_64**。Mac Studioから `ssh misaka-ibm` でnative Linux x86_64（AMD EPYC、Linux 6.8）への接続を確認した。R10の更新・復旧は上記G10の証跡を参照。公開用の最終commit・digestで配布ABIと実台帳の再現を確認する。
- **発効と配備**。G01〜G13の証跡を揃え、次期候補の境界と公開配備・有効化の承認を確認する。4台のDB・署名履歴・責任記録をバックアップし、同じdigestを配備。発効前後で選択ブロック、PALW/UTXO commitment、資産・未決契約を照合する。

## 公開4台への配備判定

**現時点の判定は見送り（No-Go）。** 隔離P2の発効を4台で確認した。新規の実SmolLM2 Claimで確認仕事量6・深度2の各境界を照合する工程、同じClaimの実決済・裁定・連続受賞、最終候補のLinux更新・復旧とG01〜G13の総合確認が残る。旧Claimは発効後のblue 3,715でも成熟0/30。受賞原資320,084,650,080 sompiは全額拘束され、市場・役務の実支払とPOSITION発行は0。公開配備・公開有効化は保留する。[発効直後の会計](../t12-candidate-88501446/rdc-p2-live-blue3710/settlement-3715-20261208T172009Z.json)

R10時点では、新規P2 Claimの通常EXEC closeは当時の条件で受付不能だった。世代3を正規に引き継いだblue 3,943／DAA 1,971の4台で、同じ確定状態（455,875 B）を取得し、候補R10のCourt受付関数を読み取り専用で実行した。最大の1運営者を除いた後もGate Cの4席を満たす最小構成は独立3運営者・各2席で、必要な完全再実行は計9回。1回は基礎サービスに含まれ、追加8回だけで219,742,025,480検証単位／DAA、9回では少なくとも247,209,778,665。採択済み上限137,344,553,588を上回る。4台とも追加分だけで `winner service verification capacity exhausted` を返した。小さい正の対照要求は全台で受付可。旧Claimもこの選択点で0/30、元UTXO全額拘束、実支払・POSITIONは0。世代3の署名履歴と資金を保全し、後継Claimの登録支出を保留した。[4台での通常受付関数の判定](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/registration-patch/capacity/native-capacity-verification.json) ／ [blue 3,943の会計](../t12-candidate-88501446/rdc-p2-live-blue3710/settlement-3943-20261208T173135Z.json) ／ [世代3引継ぎ](../t12-candidate-88501446/rdc-p2-live-blue3710/panel-intake/cohort3/role-run/result.json)

旧版による正規testnet-12の隔離比較では、元の停止DB複製から577ブロックを通常検証に投入し、DAA 24,338から24,620までの564選択ブロック・受理取引IDがIBMと一致した。旧発効前後を含む7状態で26件のBond、83件の既存Claim、84件の段階別Court記録、15のPanel役務、旧POSITION 2件を照合。開いたCourtセッションは0件。最終候補での再生結果と同じブロック単位で比較する。[旧版の再生結果](../t12-candidate-88501446/rdc-p2-live-blue3710/g09-ibm-history/baseline-replay.json) ／ [資産・契約の比較基準](../t12-candidate-88501446/rdc-p2-live-blue3710/g09-ibm-history/baseline-assets.json)

## 公開網での最終確認

1. 選択枝でTB1復旧・役務鍵とSmolLM2の状態を再照合。残っている正規署名・資金工程を承認範囲内で行い、SmolLM2の結合、MAD2認可、市場移行、資本割当とseasoning後のモデル配分を確認する。
2. 配分に初回TB1のEXEC日程を合わせ、正規登録・VSS・EXEC/PANEL・実推論・自然当選・G14・Final・PALW実ブロックを同じClaimで追跡する。
3. 4台でTicket一回消費、MOE3の原資と配分、POSITION残高増加、市場reserveを照合し、必要な購入・売却も取引IDと前後残高で確認する。commit、digest、Claim・Final・受賞block、決済ID、POSITION配分量をPLANS.mdと公開証跡へ記録する。


## 12月9日　既定日程589の検証状況と公開入口の照合

12月09日 17時01分 JST時点。固定候補は `589e9b456b707654ef71ad34deac70f3c2425479`、treeは `89847a623733ddf5a1cd597b1ee33b64c96f6f00`。全11,579入力の一致を確認した。通常コードとテストコードの型検査は終了0、306.3秒、入力変化0件。ML-DSA対応OpenSSLを使うPython回帰は595件全件合格、skip 0件。Rustの実行回帰はテスト実行ファイルを生成中で、実行合格の判定は未取得。候補589の通常Linux releaseもビルド中で、同候補によるG09/G10は未実施。 [型検査](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/cargo-default-589e9b456b70-typecheck-20261209T072603Z.result.json) ／ [Python回帰](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-native-validation/independent-default-589e9b456b70-python-regressions.json)

比較基準 `98db3b7378b9a17bd9e877bc87dc3c6a38ee2295` はnative Linux x86_64 muslの通常releaseを完成し、正規T12のDAA24,338から24,620までを照合した。保存点の1本体と通常投入577本体、564受理群、6carriage、7時点の全型付き資産インベントリが一致。cold restart後も578本体と564受理群が一致し、953ファイル・6,548,965,088 Bの旧バックアップからの復旧で元のPALW・UTXO・EVM commitmentを再現した。旧版更新前、候補更新後、候補cold復旧、旧版backup復旧の4起動はすべて正常終了。最終状態の26 Bond、83 Claim、84段階別Court、194 Panel責任、既存POSITION等を比較した。開いたCourt sessionは0件。 [G09/G10総括](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/published/native-records/g09-g10-summary.json) ／ [全gate結果](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/published/native-records/historical-gates.json)

公開入口のsource照合では、589のKEY06既定日程とGC2PLAN6は、隔離Devnet-1の固定profile・履歴anchor・第5世代assignmentに結び付くことを確認した。通常Linuxの公開T12履歴検証が覆う範囲は既存台帳の保全と更新・復旧である。次期機能の公開採択には、公開network/genesis/profile、最初の未署名後継cohort、発効条件を通常Node/CLI・署名・受付・復元へ接続した候補を固定し、その候補の実行結果と配布digestを照合する必要がある。DAA2630は隔離採択の値。公開Fenceの判定は保留を継続する。 [公開入口と検証範囲](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-held-fleet/candidate-589-public-entry-scope.md)


Linux候補589の実行状態は [継続更新する現在状態](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/plan6-linux-preflight.LVNfgU/default-589e9b456b70/canonical-current-status.json) に保存する。16時41分JSTのビルド開始、実Cargoプロセス、source照合、資源推移、再生・復旧の実行段階と各receiptへの参照を含む。転送完了時の記録には、その時点の実施状況と観測時刻を保持している。
