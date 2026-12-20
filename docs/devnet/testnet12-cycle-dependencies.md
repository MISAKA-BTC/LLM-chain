# Testnet-12 の次Jobと先行Claimの依存関係

対象は公開候補worktreeの基点 `5262e95ee17374b18310115d6e678c88ef8b32a8` と調査時点の作業差分。通常の有償Miner series、選出Panel担当、TB1 holder、Nodeの選択枝処理を静的に照合した。隔離GC2/P2の明示的な決済追跡と、最小検証GC2の採択済み周期規則には各契約の発効条件を適用する。

## 2 Jobの実走を支配する経路（12月12日18時台）

最後の正式会期は `1c2f9459d`。以下の経過秒には実壁時計を使い、BlueとDAAの条件は各行で別に扱う。固定版候補への取り込み、Rust回帰、実走による再検証は別工程である。

| 工程と後続を待たせる条件 | 直近会期の実測・資源・原期限 | 通常経路での対応と実走で見る境界 |
| --- | --- | --- |
| setup、資本の実効化、起動Preflight | setup 1,363.795秒、別集計の台帳進行待ち4,759.245秒。実行枠7,200秒に両方を算入。4台で資本実効DAA 1,452 | 2 Jobを同じ選択点で見積もる。各Jobの下限はcompute Mass 87,622、transient Mass 200,460、検証量27,473,540,849、保持20,089,560 B。仮に両方が重なる保持量は40,179,120 B、当時の在庫枠134,217,728 B。後継の受付・物理ディスク・他のCourt／TB1枠を実際の親で再照合する。 |
| 初回VSS、EXEC登録、選択親での署名、Miner開始 | 通常worker起動から最初の推論開始まで54.311秒、開始時の全体残り1,022.649秒。別世代に対する署名再利用は不可 | 選択親が動いた場合の登録journal回復を修正し、同じ親と同じ署名済み登録が再選択された場合のみ処理を再開する。初回推論終了後に自然落選。落選は対象Jobの終端で、後継ROLEを自動進行する条件を追跡する。 |
| 推論、資料とTicket、Originalの選択枝への収録 | 実モデルの推論17.147秒（初回Job）。実資料つき固定入力試験は343,216,384 B／1コピー。自然受賞・Original収録・次回推論開始間隔は未測定 | 同じMinerは先行JobのOriginal受理、自然落選、元窓終了のいずれかを待つ。後継自身の推論に先行Finalや経済成熟を要求するコードはない。署名済みOriginalと配送予定の保存間の再起動を含めて確認する。 |
| Provider配送、Panel close、完全再実行、G14 Final | Providerで同一受信口の転送は直列。1ファイル・1パケットのタイムアウトは転送全体の締切ではない。必要な選択Blueを過ぎると元のcloseを新しい親に移せない | 異なる提供先への配送を最大2件並行にし、同じ提供先では順番を保持する実装を追加。元の親への固定前に通常の資料検証を行い、署名直前に選択先端を再照合する。選出Panelのモデル準備完了を同じtipでも再検査する。完全再実行・4台Final・受賞と報酬拘束は今回の実走で未到達。 |
| 先行Court、GC2、TB1と後継ROLE・VSS・EXEC | 前会期でROLE Ready 16/16の後、空heartbeatがBlue 3172を消費し後継freeze欠落。正規EXEC間のブロック実時刻差761.148秒。後継の推論開始なし | 通常Nodeの同一holderでGC2／SCHEDULE受信と後継VSS・freezeが競合する。選択枝に元のBlueが存在すること、受信混雑下で期限内に送信機会があること、Court・GC2・TB1の実予約が両Mass／保持／検証枠に収まることをそれぞれ確認する。 |
| 資金拘束と後継Job | 追加会期の配賦＋分割料412.22 BILI、委員担保806.61332052、モデル資本201.65333013、ROLE 8、2 Claim担保責任合計71,533.22890026が各上限 | 個々のUTXOと署名主体を同じ選択親で確認。初回の未成熟報酬を後継の支払いに算入しない。後継Job自身の資金と元予約で受理できる場合に並行する。 |

固定Blue方式でOriginalがPANEL closeの1 Blue前に初めて収録されると、その後のヘッダーが認証する親stateにOriginalが現れた時点で受付窓が終わる。2 Blue前に収録した場合にも、最後の1区間に配送とprovider側の検査、署名、収録を要する。343,216,384 Bの資料を転送するだけでも、残時間を1秒と仮定すれば最低2.746 Gbit/sを要する。これは生データ1コピーの下限で、実効帯域と残時間は未測定。時計の更新刻みを実ブロック間隔と同一視しない。現在の通常経路は元のOriginal・provider割当を選択枝で認証するため、遅い収録の場合は失効を記録する。受付時の採択契約がfast closeを使う場合は固有の受付述語を用いる。 [Original受付](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)・[通常の選択状態と配送](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)

[正式会期のsetup時間](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/setup-timing.json)・[起動時の2 Job見積もり](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/lifecycle-admitted.json)・[モデル規模別の計測](testnet12-model-throughput.md)・[公開Mass・帯域の実測と未測定範囲](testnet12-public-capacity-evidence.md)

| 遷移 | 入力・権限・共有資源 | 保存・観測および再開 | 根拠と実装 |
| --- | --- | --- | --- |
| 採択・採掘設定 → EXEC登録 | 採択済みmodel/rule、Miner認可、選択枝の正規準備と登録窓、予約に使う実UTXOと署名、空きMassとCourt・資料容量。初回setupでは鍵・費用入力・元窓・仕事入力を検査し、起動後は選択親の実残量と元契約を照合する。 | 静的な重複入力チェック、選択枝のunsigned quote、候補blue/DAA、登録署名journal。登録前に選択点が変われば再照合。 | [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md)・[RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)・[登録worker](../../misaka/apps/cli/src/paid_submission.rs#L1709) |
| EXEC登録 → 推論・自然当選 → Original | 同じ受付のEXEC closeと選択証明書、実モデルと入力、元target・数値規則、四Root、唯一Ticket。GC2の実当該Original枠・期限も確認する。 | 元EXECと試行をjournalへ保存。選択枝で同じ署名済みOriginalを照合する。落選は専用記録、適格受付を失えば元期限で終端し次Jobへ進む。 | [RFC-0004](../rfc/0004-fow1-execution-and-ticket.md)・[試行およびOriginal提出](../../misaka/apps/cli/src/paid_submission.rs#L2003) |
| Original → PANEL資料配送 | 選択枝の同一Original、元のPANEL intake・登録のowner、元のprovider、archive manifest、元PANEL close blueとrelease DAA。既存の署名・選択枝・空き容量チェックで配送する。 | 署名済みOriginalファイル、provider側offsetとreceipt、Miner側の配送予定`archive-pending.json`と結果`archive-delivery.json`。再起動時は元ファイルのdigestと固定providerを確認し、通常受付窓内でoffsetから再開。1実行内の配送I/Oは1件ずつ。 | [archive選択・再試行](../../misaka/apps/cli/src/paid_submission/panel_archive.rs#L43)・[seriesの配送キュー](../../misaka/apps/cli/src/paid_submission/miner_series.rs#L106) |
| Original → 選出Panel・完全再実行 → Final・Court | 受付版の選出担当、元資料と四Root、責任lot、署名、元時計と期限。独立Gate C・事後Courtは実際に発効した元契約に従う。 | Providerは許可した割当ごとに進行を保持し、再実行workerは対象Claimのroleと受付契約を照合。Final、反証、資料case、裁定は当該Claimに結合する。 | [RFC-0008](../rfc/0008-g14-panel-and-verification.md)・[RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md)・[Panel provider](../../misaka/apps/cli/src/paid_submission/panel_archive/follow.rs#L310)・[選択枝の再実行](../../misaka/apps/cli/src/paid_submission/selected_replay.rs#L124) |
| Final → 受賞・資金拘束 → 経済成熟 | 元Final・Ticket・原資・予算・元責任、受賞後の有効確認Work、safe/settled frontier、事後Court終端。成熟と決済の予算に未成熟原資を算入し、実支出の時点を分ける。 | 受賞receipt、拘束UTXO、元Ticketの消費、native maturity/settlement receipt、POSITION・支払先。reorg後は選択枝の同じ組で検査する。先行報酬を資金源に設定した後続Jobには実支出可能UTXOの検査が適用される。 | [RFC-0015 §11](../rfc/0015-dag-blocks-and-settlement.md#11-事後court付き有償g14の受賞と経済成熟2026-12-05-採択公開未有効化)・[RFC-0016](../rfc/0016-position-market-and-rewards.md)・[Node native決済](../../consensus/src/pipeline/virtual_processor/native_settlement.rs) |
| 選択ROLE → 後継Job | 元世代の認証済み後継認可・封筒・release/certificate・発効、候補位置のDAA/blue、既存Court保護予約、独立した手数料と担保残量。前任の元責任が存在する状態で共有暦の残りに配置する。 | 先行の責任・予約、後継認可/実発効、選択親、同一元承認者、登録quoteを記録。容量競合は元予約を保全して再照合し、元期限の範囲で待機または終端する。 | [RFC-0006](../rfc/0006-tb1-randomness-and-release.md)・[RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)・[RFC-0020の並行受付](../rfc/0020-devnet-release-and-migration.md#連続受賞の4台照合)・[後継解決](../../misaka/apps/cli/src/paid_submission/assignment.rs#L88)・[TB1 holder](../../kaspad/src/palw_tb1_holder/successor_exchange.rs#L526) |
| 先行Original配送と次Job | 通常seriesでは先行Original受理または落選・元窓失効までをそのJobのMiner経路として処理し、資料配送を別の継続処理に渡す。後続Jobは自身の選択枝・登録枠・資源で審査される。 | 先行Original受理の確認後、元Original SHA-256・genesis・manifest・割当・providerを永続記録してからキューに入れる。再起動時は先行の登録待ちに先立ち配送予定を復元する。配送側の失敗を記録して後続配送とMinerを進め、series終了時に失敗を返す。 | [通常series](../../misaka/apps/cli/src/paid_submission/miner_series.rs)・[最小検証GC2の実行日程と容量](../rfc/0014-exec-schedule-and-capacity.md) |
| 明示的な `follow_on` | 固定したGC2対象Original・Final・Award・当該証明書を確認してから、有限の確認Work用承認を開く。市場終端・成熟・DAA上限で新規確認Work承認を終了し、最後に対象決済を観測する。 | 対象受賞・原資・Work keyを固定するjournalと別枠のquote。先行Claimが任意の通常Jobの前提となる設定を追加しない。 | [対象受賞に限定した照合](../../misaka/apps/cli/src/paid_submission/follow_on.rs#L217)・[新規署名前の有限goal gate](../../misaka/apps/cli/src/paid_submission/follow_on.rs#L367) |

通常seriesには、選択Originalの受理後に先行Jobのarchive配送完了を待つ直列処理があった。配送は再送と元PANEL窓の終端まで続く場合がある。変更後は配送専用スレッドとTokio I/O driverで同期推論中もネットワーク配送を進める。配送は引き続き直列とし、キューの上限を検証済みmanifestの件数に固定する。復元と新規配送を合わせて、各行から最大1件を送る。ローカル結果の永続化前に停止した場合は、受付窓内の再送でprovider側の認証済み完了またはoffsetを照合する。受付窓を過ぎた再開は元契約に従って期限切れを記録する。Nodeの通常carrier、Bond、既存Court予約、署名、元期限は既存の入口で照合する。FastFinal600のresident Nodeは別途、既存の署名グループを優先しつつEXEC・Final・Original・資料供給・証拠処理を巡回する。署名済みcarrierが実際に枠を占有する場合は共有搬送の制約として観測する。[residentの選定処理](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs#L173)

回帰 `a_pending_archive_does_not_block_the_next_miner_job` は、Minerのスレッドを意図的にブロックして、配送の開始通知、キューの明示上限、先行配送を保留したままの2件目投入、先行配送の失敗後の2件目配送と最終失敗報告を検査する。 `pending_archive_is_restored_from_its_immutable_job_binding` は、配送予定の永続化後の再開、固定provider、元Original SHA-256、結果未作成を検査する。既存の `resumed_archive_outcome_binds_the_original_and_provider` は、保存済み結果を同一Originalとproviderに束縛する。固定候補でこれらのCLI回帰を実行する。Rustビルドと実網検証は未実施。

固定BlueのPANEL providerは、選択済みOriginalの完成archiveをclose前に検証する。署名時は、選択intake、元policyと資料保持期限、manifestのダイジェスト、退役記録、開いたディレクトリとpayloadのファイル同一性・サイズ・変更時刻を再照合する。検証結果はプロセス内で当該intakeの行数まで保持し、再起動後や照合不一致時は資料を再検証する。合意上のOriginalはPANEL close Blueの直前まで受理され得る。通常CLIの配送開始には選択tipの親状態にOriginal receiptが必要なので、連続するBlueでcloseの1つ前に受理されたOriginalは配送可能になる前に受付窓が閉じる。2つ前の受理でも最終の1区間に配送・必要な検証・署名・提出が収まる必要がある。この制約は固定Blueの契約に適用される。[Provider](../../misaka/apps/cli/src/paid_submission/panel_archive/follow.rs)・[配送受付](../../misaka/apps/cli/src/paid_submission/panel_archive.rs#L43)・[Original受付境界](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs#L218)

隔離統合では先行Original、実配送開始から終了までの記録、後続の正規EXEC registration・実推論開始、先行元期限と予約、双方の自然当選結果を同じrunへひも付ける。配送の遅延と中断・復旧、先行元責任が残る状態での次Job、配賦容量不足による正規拒否、4台の枝一致を記録する。実推論開始時刻は静的確認では取得できない。

## 常駐運転の停止境界

この節の監査と修正候補は固定版 `112afdd45` の検証結果と区別する。調査用worktreeのGit基点は `5262e95ee`。Rust回帰と実運転は未実施。

| 境界 | 実装の判定・再開条件 | その時点で残る義務 |
| --- | --- | --- |
| 同時保有枠 | `maximum_live_claims` は同時に見つかったClaim IDの件数。1件のJSONL、tiles、Panel資料は同じIDでまとめて件数1とし、各ファイルの長さをClaimのバイト上限に合算する。負荷満杯、上限超過、同一IDの複数管理root、不正なファイル、collectorのbusy中は新規を待機する。正規native release後に既存の資料を回収し、次の実在庫照合で空きを再判定する。 | 元Court期限、保留中の資料、元確保分。管理回収は選択枝のnative release v3と物理回収の双方を確認する。 |
| 累積回収許可 | `maximum_total_claims` は同じlocal archive authorityの累積Claim上限。回収済み行を引き続き数える。変更候補は記帳済みと未記帳liveの和集合に空きがある場合にだけ新規を開く。済・未済・liveが重なるIDは1回計上する。完了履歴は起動時に照合し、その後の回収候補は未完了journalと当回のlive在庫から作る。 | 累積枠を使い切っても記帳済みの未完了回収は進める。過去の完了記録、元契約と退避資料を保持する。 |
| 同一プロセスの後継世代 | `resident-mining-successors-v3.json` の元fee payer署名と元publication設定IDを照合する。選択枝の認証済みTB1後継edgeを署名済みの最大世代数まで追い、正規leaseのprofileとsequence範囲を照合する。通常のresident `permits_lease` がこの条件で後継の新規仕事を選ぶ。 | 元fee源、group件数、保持byte上限、署名journal、archive累積枠は世代をまたいで使用する。ROLE後継によるそれらの自動補充は導入していない。 |
| 累積枠・署名範囲の終端 | archive設定は正規化したrootと上限を不変ファイルに記録する。publicationのgroup・byte上限、payer資金、署名済み世代・sequenceまたはarchive累積枠の終端後は、その権限による新規仕事が止まる。別の権限を採択する場合は、既責任と署名済み材料を引き継ぐ明示の契約が必要。 | 寿命が残る責任と回収可能な記帳済み資料は従来の入口で保全する。 |

archiveの新規可否は、受理前に確保する原子的なClaim予約ではなく、ローカルsweepで観測した在庫に基づく。2回のsweepの間の新規発生や、資料がまだ現れていない開始済み仕事が同じ残枠に入る境界は別途計測を要する。既存の隔離Preflightは明示したJob件数とarchive計画の上限を照合する。最大同時数と累積数の両方を、それぞれの採択profileと実在庫で確認する。[管理回収worker](../../kaspad/src/palw_tb1_holder/managed_gc.rs#L159)・[resident publication](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs#L73)・[署名済み世代範囲](../../misaka/palw/remote/src/tb1_exposure/resident_authority.rs#L124)・[隔離Preflight](../../scripts/drills/testnet12_lifecycle_preflight.py#L264)

各pollのhot root在庫走査は残る。これは外部プロセスが書くファイルと選択枝復帰後の資料を再発見し、件数とバイト数を再照合する経路であり、探索上限は全root合計65,536ディレクトリエントリ。終了済み管理journalを毎pollで開く処理を除いた。resident publicationの署名済みgroup検索にも有限の線形探索が残る。候補に対する元署名・lease・現在の選択点の再照合は維持される。

## 経済成熟・POSITION配賦・累積拘束

| 遷移 | 選択台帳でそろえる観測項目 | 周期容量への反映 |
| --- | --- | --- |
| Final → 受賞・拘束 | Claim、元Final、元予約、受賞block、消費済みTicketとEXEC枠、受賞原資のoutpointと金額を `moe3-award` で照合する。 `receipt`、`fundingOutput`、`deferredAward` を同じ選択点で取得する。 | 拘束UTXOの金額と報酬用拘束額を区別する。同じ原資のoutpointと内訳を足し合わせず、原資ごとの実拘束額を集計する。新規Jobが依存する資金源はそのJob自身の選択UTXOで別に検査する。 [RFC-0015 §11](../rfc/0015-dag-blocks-and-settlement.md)・[受賞status](../../consensus/core/src/palw_user_status_v1.rs#L850) |
| 受賞 → native成熟 | `deferredAward` の `courtReady`、`safeFrontierCoversAward`、`eligibleLaterAnchorsUpToRequired`、`requiredLaterAnchors`、`maturityCommitted` を記録する。GC2では元確認certificate、確認親、必要・確定Work、深さ、faultを `gc2Confirmation` で照合する。G05のbounded sweepも元受付版に従う。 | 後続の適格anchor、選択frontier、Court終端、native receiptを個別に確認する。経過秒数、Final、次Job開始は解放時刻として扱わない。reorg後は選択点を変更して再取得する。 [候補生成](../../consensus/src/pipeline/virtual_processor/processor/moe3_maturity.rs)・[成熟と拘束status](../../consensus/core/src/palw_state_v2/moe3_award.rs#L643) |
| 成熟 → 市場fill・配賦 | 50/20/20/5/5の元配賦を `purchaseSompi`、`lpSompi`、`panelSompi`、`bftSompi` と照合し、`serviceDebitSompi`、`marketReserveDebitSompi`、失効・没収burn、残る拘束を記録する。市場状態は `moe3-market`、実配賦は `grossAtoms`・`lpAtoms`・`minerAtoms`、保有は `moe3-wallet`・`moe3-bond`、支出可能な資金は対応する選択UTXOで確認する。 | 買付費用にはMiner買付とLP買付を含む。台帳の最小単位・端数と実fillを使い、POSITION atomsとsompiは別単位で集計する。成熟receipt後も市場終端、支払、burn、残余custodyを追跡する。 [RFC-0016 §§4–5・10](../rfc/0016-position-market-and-rewards.md)・[市場fill](../../consensus/core/src/palw_state_v2/moe3_award/paired_fill.rs)・[RPC入口](../../rpc/service/src/service.rs#L5117) |
| 次Jobと先行のBond責任 | `bond-budget` の元資本、`caps`、`window`、`openClaims`、`openLiabilitySompi`、`latestReleaseDaa`、`liabilityHoldUntil`、`withdrawalHeld` を取得する。各 `claim-budget` の予約、使用、再使用開始、model/epochを元Claimに結合する。 `model-allocation` で別のモデル・epoch制約を照合する。Miner・選出検証者・資料供給者・ROLEごとに実際の元Bond、責任lot、解放条件を追う。 | Bond元本、責任lot、未成熟報酬を資金源ごとに分ける。同じlotは同一範囲内で一度だけ数え、複数の上限が同じ責任に適用される場合は各上限に対して個別に比較する。Court終端と元期限を照合し、実際の解放や選択枝の変化を反映する。 [予算status](../../consensus/core/src/palw_user_status_v1.rs#L481)・[RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md) |

`paid_cycle_capacity.py` のstock入力は照合時点から固定の `prior` に加えて、個別の既存拘束を `priorObligations` に指定できる。各行に同一単位の `amount` と、同じ時計の `remainingHoldSeconds` を指定する。時間が確定できない既存拘束には `null` を使い、保守シナリオ全体に残す。元DAAや選択条件から壁時計への換算を保証できない場合もこの扱いとする。金額が不明なら判定に不足を残す。基準点の在庫、観測期間内の最大値と周期、末尾在庫、最初の超過を別々に記録する。初回batchは時刻0に加算し、同じ時刻に期限が来る拘束は加算前に外す。ここで使う金額・解放予定は同じ選択点を根拠とし、`prior` との重複計上を避ける。将来の受賞や買付を支出可能な資金として前借りする機能はない。 [周期容量計算](../../scripts/drills/paid_cycle_capacity.py)・[回帰](../../scripts/drills/tests/test_paid_cycle_capacity.py)

既存の周期容量入力では未成熟受賞の金額・解放時刻が未観測のまま残る。今回の作業は実装経路と入力モデルの確認であり、固定候補の実走から経済成熟、実fill、解放を追加確認していない。 [既存の容量入力](../evidence/palw/testnet12-cycle-capacity-input.json)

## 公開calendarの180 DAAと同一Minerの推論開始間隔

同一の無人運転で新規Claimを連続2件以上追跡し、同じMinerの実推論開始時刻と間隔を記録する。600秒は容量の比較用に限り、開始間隔に合否の上限を設けない。元契約の期限、予約と実容量の検査は維持する。

公開GC2 calendar V2の区画幅は180 DAA、相は4つ、起点はDAA 0。区画は半開区間で、同じ相の区画の**先頭同士**が720 DAA離れる。これは共有予約・Court搬送を計算する時計である。各Jobの推論開始時刻に180または720 DAAを加算する規則はない。隔離実走の初回・後継EXEC close（Blue 2962、3642）の差680は、その会期の選択枝と指定した後継割当の値である。公開受付には採択済みprofileの正規発効と公開descriptorも要る。 [RFC-0014の実行日程と公開calendar](../rfc/0014-exec-schedule-and-capacity.md)・[公開calendarの固定値と発効照合](../../consensus/core/src/palw_gc2/public_activation.rs)

| 通常の実行単位 | 開始を制限する条件と並行できる範囲 |
| --- | --- |
| 別Jobの先行準備 | 実Ready前に候補snapshot、StaticJob、採択済みモデル資材、料金・担保・保持上限、許容Ready範囲と元期限を用意できる。実Readyを受理して初めて後続の正規EXEC closeに結合できる。複数offerを同じcarrierに収容できても、適合する実offer集合、profile件数上限、payload・Mass、全行の再導出を満たす必要がある。準備済み件数は推論開始件数に含めない。 [RFC-0014の実EXEC結合](../rfc/0014-exec-schedule-and-capacity.md#事前署名jobから実execへの結合) |
| 同一通常Minerのseries | 各行の登録・採掘を順に待つため、この実行入口で同時推論は最大1件。先行Originalの受理、自然落選または元期限での終端を経て次行へ進む。先行archive配送・Panel・Courtは並行可能。後継指定には選択枝で実在した前任割当が必要。独立した指定行も各自の認可、資金、準備と実窓が必要。通常seriesの4,096行、有限follow-onの64行は入力件数上限である。 [seriesの検査・実行](../../misaka/apps/cli/src/paid_submission/miner_series.rs) |
| 実際の開始点 | 認証されたEXEC close、slot、証明書を照合する。GC2付き登録では選択親に対するOriginal役務のRPCも推論前に確認する。条件付き予約が存在すれば、その元stageのDAA窓、close Blue、receipt、実残容量、支払原資の照合が効く。窓の終了後に次の同相が来ても元期限済みのJobは復活しない。実推論後に唯一Ticketを評価し、自然受賞の成否を記録する。 [Miner](../../misaka/apps/cli/src/paid_submission.rs#L2138)・[Nodeの候補照合](../../consensus/src/consensus/mod.rs#L1945)・[予約と実容量](../../consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs#L976) |
| 複数の仕事が重なる場合 | 別の適格JobやMinerが同じ区画内や境界の前後で開始する可能性はある。条件は各Jobの独立した登録・資金、実roundと役務席、元予約と一意の試行、CPU/GPU・保持・転送余力。全体の実並列数は選択親上の残量と同時責任の最小制約で決まる。共有native markerは候補blockあたり最大1。calendarの探索上限128 positionsは同時Claim認可数を表さない。 [通常資源の上限](../rfc/0014-exec-schedule-and-capacity.md)・[calendarの探索上限](../../consensus/core/src/palw_gc2/public_activation.rs#L36) |

公開選択枝の実測では180 DAAに約28,359秒を要した。保存ヘッダーの一例はDAA 28363→28543、Blue 117897→118261、選択親を360回辿った両端の時刻差28,357.609秒。同区間の平均速度で600秒は約3.81 DAA・約7.62選択枝ブロック、720 DAAは約31時間30分になる。これはヘッダー時刻の標本であり、壁時計上の確定した待ち時間や保証容量に換算できない。 [公開選択枝のヘッダー記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/public-cycle-history/anchor-path.ndjson)

仮に対象Minerが180 DAAにつき一度しか正規のEXEC・Original機会を得ないなら、この標本速度での平均開始間隔は約7時間53分。720 DAAにつき一度なら約31時間30分となる。比較用に同じ速度で平均600秒を仮定すると、180 DAAにつき48件以上、720 DAAにつき190件以上の開始機会に相当する。これらの件数も合格条件には含めない。開始間隔の集計はMinerごとに分ける。適格な仕事、自然選出、通信や選択枝の進行が途切れた場合の待機時間に、600秒という絶対上限はない。

判定時には同一Minerの新規2件それぞれの準備完了、実Ready、EXEC closeと証明書、Original役務の初回適格候補、実推論開始の単調時計、各Original・自然受賞を結ぶ。長い待機があれば、実Jobの原期限・区画、選出の有無、予約の競合、ローカル計算時間を個別に照合する。今回の公開ヘッダー標本には公開GC2での同一Minerの実推論開始2件の証跡は含まれていない。
