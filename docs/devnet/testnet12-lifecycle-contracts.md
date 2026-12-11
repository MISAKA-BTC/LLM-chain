# Testnet12 の通常有償採掘における状態遷移と依存関係

対象ソースは `0be132721`。作業時HEAD `78947fd44` までの追加差分は AGENTS.md と PLANS.md。下表の基準profileは短窓の隔離paid rolling Court v7。実行記録には実際のgenesis、params、schedule、受付時の契約版、埋め込みfull commit、実行ファイルSHAを付ける。同じコマンド名でも異なるprofileで得たreceiptを接合できない。[開発規則](../../AGENTS.md)・[現行RFC索引](../rfc/README.md)・[同番号ADRの対応表](../adr/README.md)

## 通常経路の依存関係

表の番号はRFCと対応するADRの番号。左列に入力を作る段階、右列に次段階へ渡す選択枝の事実を示す。静的設定・鍵・上限は事前に照合できる。表中の選択、受理、期限到達、応答、Final、支出は実行後の観測を要する。

| 遷移と消費先 | 必須入力、署名者、費用の出所 | 原時計・資源・失敗時の分岐 | 出力・通常実装・正本節 |
|---|---|---|---|
| 初回セットアップ → 役務受付 | 4台同一genesis・契約digest、各nodeのcustody、取得元、owner/worker/channel/payer、明示額・お釣り先の固有UTXO。registrantはgenesisの指定鍵と照合 | 出所同士の重複、ロック中・未確認、台帳との鍵不一致、使用可能容量不足で保留。署名済みbytesと送信結果を別保存 | 共通の選択tip、peer ID、入金済みoutpoint、役務ごとの権限表。CLI [登録](../../misaka/apps/cli/src/paid_registration.rs)・[署名journal](../../misaka/apps/cli/src/paid_submission/signing_journal.rs)。01 §§3–6, 19 §§3–5, 20 §§4–7 |
| モデル登録 → 採択 → 採掘許可 | registrantのbond・元鍵、artifact、TIR、重み、tokenizer、descriptorのdigest。BaseCompatibleと固定rosterのMODEL_ADMISSION票。委員同意・投票と登録の費用は各指定payer | 同一proposal・open anchor、異なる委員のYESが q=2f+1、n=3f+1。原期限内のNO/未決は各終端。更新・停止・廃止をclassと実行世代ごとに確認 | 選択状態でBFT_DECISION、許可されたclass・世代・状態。取得だけでは許可が成立しない。[モデル照合](../../misaka/apps/cli/src/palw_model_ops.rs)・[委員登録](../../misaka/apps/cli/src/mad2_enrollment.rs)・[票](../../misaka/apps/cli/src/mad2_vote.rs)。02 §§1–4,11–13、07 §§2–7,11–16、17 §§4,10–11 |
| 資本配賦 → 有効化 → 登録可能 | bond所有者署名の BondCapitalAssignedV1、採択class、割当額、sequence、別の手数料payerの実入力と上限。役務と採掘の担保を区別 | 原契約の有効epoch・容量、既存予約を差し引く。配賦提出と選択台帳上の発効を別記。余力不足なら仕事を受けない | 用途別利用可能資本を次の予約へ。[capital::prepare](../../misaka/apps/cli/src/paid_submission/capital.rs)・[bond予算](../../consensus/core/src/palw_bond_budget_v1.rs)。07 §§6,13、12 §§1–4,8、14 §§2–7 |
| setup／lease・初代ROLE → EXEC開示 | 署名した元assignment、bond、seat、既存channel鍵、原schedule、役務受任・必要なready、閾値share。各発行carrierに固有原資か明示された有限grant | 用途別にBlue/DAAのfreeze・release・期限を読む。公表前にslot・target・支払方向・容量予約。無回答・不足はその窓の進行を止める。後続乱数や臨時鍵で穴埋めしない | 選択枝でEXEC certificate・closeと登録slotを特定。[holder](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[EXEC監視](../../misaka/apps/cli/src/paid_submission/producer_exec_watch.rs)。03 §§1,6、06 §§2,4–10、14 §§3–7 |
| 採択・資本・EXEC → 新規Jobの推論 → Claim候補 | 通常Minerが登録済みモデル、tokenizer、実prompt、規範生成条件・targetを照合。Job/Attemptの一意性、資料保管先、provider同意・原資と有限保管量 | 公開前登録、EXEC close、Original受付の各境界を元時計で再検査。CPU/RAM、実行step、trace・読出し・資料サイズ、供給の予約はdescriptorの上界内。落選時は元予約を原期限で精算 | 実推論開始イベント、Job/Attempt、四Root R_x/R_y/R_z/R_tau、TRACE、唯一のTicket。T < θ の受付契約でのみ適格候補を提出。[miner_series::run](../../misaka/apps/cli/src/paid_submission/miner_series.rs)・[実行](../../misaka/apps/cli/src/paid_hex64.rs)・[資料供給](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)。02 §§6–10、03 §§1–8、04 §§3–6,12、05 §§4–9（QF1適用時）、10 §§1–6 |
| Claim登録 → 伝播 → PANEL選出・担当 | MinerのOriginal署名、元登録・EXEC・四Root/Ticketと証拠、供給者・payee、受理時に予算をClaimへ付替え。producerを除くG14一席を元PANEL抽選から得る | 原Original、PANEL、応答窓。block内でMass・署名検証・受付容量・一意キーを検査。同じ仕事の同じ再送は冪等、競合Originalは拒否 | 4台でClaim ID、選択枝、選出席・assignment・bond・期限。gossip受付と台帳収載を区別。[登録復元](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)・[担当解決](../../misaka/apps/cli/src/paid_submission/assignment.rs)。04 §§3–5、06 §§6–10、08 §§2–5,9、10 §§3,8 |
| PANEL完全再実行 → 承認／反証・資料事件 → G14 Final | 実選出Panelが定められた同一モデル・入力から完全再実行。署名された一致と責任、originalの資料要求・応答・supplier費用。対象違い、無応答、不一致は承認できない | 原応答・供給・Court期限、資料サイズ・検査step、保護されたCourt/control枠。資料不足は有期限要求、正しい局所反証は決定論的裁定。Finalと事後Court可否は元契約の述語で決まる | claim IDに結合したreplay/承認・Finalまたは事件・失敗。公開反証がある時は同じ事件の終端/原責任も追跡。[selected_replay::follow](../../misaka/apps/cli/src/paid_submission/selected_replay.rs)・[Panel資料](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)・[Court](../../consensus/core/src/palw_court_v2.rs)。08 §§3–10、09 §§3–10,12–14・新規有償G14節、10 §§3–10、11 §§1–5、12 §§5–8 |
| Final → PALWブロック・自然受賞 → 拘束 | 元ticket/仕事、producer、正規source・payerと一回性、確認済み入力、元award受取方向。source供給と発行資格は別条件 | 元のtarget、受賞受付・sourceの期限、carrier/coinbase容量。通常ノードが検証・伝播、選択枝で消費。落選・期限超過は成功件数に入れない | 4台で同じClaim・Award・ブロック・一回消費および拘束額/受取人を突合。[通常producer](../../kaspad/src/palw_producer.rs)・[selected_award::follow_tip](../../misaka/apps/cli/src/paid_submission/selected_award.rs)。04 §§4–5,8、15 §§2–6,10–11、16 §4 |
| 拘束 → 経済成熟 → 決済frontier | 元award、対象Court/供給義務、元契約の確認仕事量・深度・選択履歴、各支払先と原資。元target/receiptを引き継ぐ | 未決事件、未履行、確認量不足は拘束継続。保持journalとfrontierを再構成。期限だけでは成熟としない。報酬の代替発行は禁止 | claimに紐づく成熟receipt、実UTXOと残額、safe/settled frontier。[maturity](../../consensus/core/src/palw_state_v2/moe3_award/maturity.rs)・[支払](../../consensus/core/src/palw_state_v2/moe3_award.rs)。09 §§7–8、11 §§2–4、15 §§4–6,10–11、18 §§1–8 |
| 決済 → POSITION・売買 → 再利用可能額 | 元Cを一回分割、BFT 5%、Panel 5%、LPのMISAKA側20%、LP用POSITION購入20%、Miner等POSITION購入50%と端数。通常売買は対応するowner、実準備金・手数料・丸め。POSITIONは8桁 | 正味支払い・残余、通常売買のburn/追加者配分、準備金不足・極小額・閉鎖。Court個別回収は適格者49%/burn51%。BMR1は別決議で対象資産のみ処理 | balance、reserve、burn、LP、実UTXOと原経済効果を再生照合。確認済みで再利用を許可されたchange／収入だけが次の支払元。[trade](../../consensus/core/src/palw_model_market_v1/moe3/trade.rs)・[有限payer](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)。12 §§3–7、16 §§3–10、17 §§3–8 |
| 次Job／次ROLE → 次のEXEC | 次の独立登録とモデル状態・資本・費用・資源を再検査。前Jobが拘束中でも、独立した運転原資と次窓があれば開始できる。後継ROLEは元ROLE出力・実選出席・既存鍵・担保・元期限から確定 | 初代と後継の入力は個別の有限用途。未選出、期限切れ、初期設定不足なら当該役務を保留。未署名設定を起動前に固定し、選出後に該当holderが有効化する方式は対象版の有無を確認する | 実際に異なるJob/Claim/登録、選出ROLE/authority ID、復元後も同じ署名予算を観測。[miner_series](../../misaka/apps/cli/src/paid_submission/miner_series.rs)・[duty_keys](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)。04 §§3–5、06 §§4–10、13 §§6–9（提案の適用境界）、14 §§3–9、19 §5・無人循環節 |

## 受付時のprofileが決める認証・期限・経済効果

| 台帳契約 | 追加の遷移と受理条件 | この隔離試験での扱い |
|---|---|---|
| 旧独立Gate C付きOriginal | 既存抽選・署名・SecurityCertified・責任・原期限を保存し、その契約に従って精算・undo/redo・IBD | 旧fixtureで同一性と残債を検証。新規v7のFinal数には含めない |
| 11月標準、新規有償G14／事後Court型 | 選出G14一席の完全再実行と肯定承認、公開Court。受付時の有償版に応じ、即時Final／拘束、事後反証、不可逆な効果の条件を分ける。独立Gate Cを要求しない | この表のv7では当該genesisの元契約を照合。旧fixture、GC2証明を足して完了としない |
| 12月採択の新規GC2／P2 | 共通Panel登録はG14・Gate Cの両役務を含む。元Miner・元G14を除外し、独立TB1乱数でGate Cを選出。元manifestのm=3f+1、q=2f+1、Window・人口・予約・証明bytesを確認。G14と拘束に続く認証・確認仕事量を別記 | GC2専用のOriginal/G14 opening、frozen selection、独立署名、認証weightを個別観測。v7のみでは未検証 |
| 公開P2 V2 calendar | 同一公開networkで幅180 DAA・4相、実容量・保護枠・前任ID・発効親を照合。既存の幅10署名済み隔離契約と予約を保全 | 公開値・発効は別判断。予約の二重割当や未確定容量での公開受付を拒否 |
| 版付きMinimal GC2 | G14一席＋独立Gate C一席。認証済み供給開始から6時間の公開反証、元期限内の未決事件・未履行義務・失敗の有無を照合。暫定受賞、Court確認によるweight、後続の確認Work・異なるEXEC anchor深度による経済成熟を区別。固定料金版の実sourceは元Finalを起点に成熟後に作る | 公開既定無効。公開P2 V2から同一枝の既存cycle・I17が完全一致する場合のみ限定移行。公開経済値、平均当選の実測は未判定 |

各版の署名内容・母集団・時計は元契約から復元する。600秒は推論開始周期の目標であり、各仕事の自然当選、Final、入金の時刻を指定しない。MWA1一般提案とMinimalの明示採択部分も別に判定する。[PRINCIPLES](../PRINCIPLES.md)・[RFC-0008 版別Panel](../rfc/0008-g14-panel-and-verification.md)・[RFC-0011 版別認証](../rfc/0011-gate-c-and-consensus-credit.md)・[RFC-0013 §10](../rfc/0013-model-work-accounting.md)・[RFC-0014 calendar](../rfc/0014-exec-schedule-and-capacity.md)・[RFC-0015 版別成熟](../rfc/0015-dag-blocks-and-settlement.md)・[RFC-0020 公開移行](../rfc/0020-devnet-release-and-migration.md)

## 資源・失敗・復元を判定する時点

| 時点 | 結合する値と合否 | 未成立時の処理・再開証跡 |
|---|---|---|
| 入力固定時 | genesis、class、モデルとtokenizer、容量profile、契約版、元clock、費用上限、各用途の署名者とoutpointを型付き入力で突合。入力数、payload bytes、最大Mass、署名検証数、Court・control保護枠、検証step、資料bytesと保持期限を契約ごとに列挙 | 未定の公開値はUNKNOWN。未確定seat、後続UTXO、将来target適合は選出・確定イベント待ち。署名済み授権へ候補値を埋めない |
| 起動・各quote時 | 同一genesisの4node・共通選択親と同期状況を確認。原資・同一UTXOの用途競合、出金鍵、change、未成熟・ロック、資本残額を照合。予約表の寸法、queued obligation、実ディスク・CPU/RAMと同時処理上限を測る | 資金不足は鍵の代替、他レーンの入力、将来報酬の先取りで補わない。上限・空き不足は新規受付を止め、優先される既受理義務を区別 |
| 資料失敗、Panel遅延、再送 | 元資料digest、provider ACK、同一Claimと選出席、受付残時間、retry budgetで判断。期限前だけ再取得／再送。期限終端は未承認、資料case、失敗／解放等、その契約の判定を記録 | 同一署名bytesとjournalで再送。署名intentのみ残った場合は不確実として自動再署名を止める。未応答の肯定化、期限延長・短縮を行わない |
| 再起動・reorg・Pruned/Archival IBD | 元のsigned bytes、protected資料、支払予約、未決事件、役務journalを保持し、選択親、state root、UTXO、claim→Final→reward、safe/settled frontierを照合 | 枝替わりで外れたreceiptを成功に数えず、新しい枝の同じ仕事・正規効果を再構成。同じ予約・award・支払・burnの再消費を拒否。未取得はpending |
| 2件の短期実走 | 初回Miner開始前の共通tip、peer ID、実行SHA、各推論開始の壁時計、Job/Claim/attempt、Panel再実行・署名、4台Finalとaward・拘束を同じ運転IDで採取。異なるJobの実開始差を秒で報告 | 途中の人手、復元済みclaim、合成時計のみの試験を壁時計の連続実績に含めない。設定なし、未取得、自然落選は別の結果。次のJobの登録と推論を実際に観測する |

実測の集計入口は [推論間隔](../../scripts/drills/paid_inference_timing.py)、[4台受入](../../scripts/drills/paid_autonomous_four.py)、[通常CLIの連続受賞照合](../../misaka/apps/cli/src/paid_submission/continuous_awards.rs)。集計スクリプトは署名者・提出者として数えない。障害別試験は注入時点、復旧時点、元の期限・選択親、再開時の仕事キーと残予算を成功時の証跡と一緒に残す。[RFC-0018 §§1–10](../rfc/0018-storage-pruning-and-ibd.md)・[RFC-0019 §§2–7](../rfc/0019-clients-rpc-and-diagnostics.md)・[RFC-0020 §§4–6](../rfc/0020-devnet-release-and-migration.md)

## 記録済みの範囲と残る判定

- 隔離 `03c6a519d` でコールド取得したモデルは1,866,691,136 bytes。4ノードで初代KEY4件と所定の8費用出力を確認した。委員4席の同意取引を作成した時点で、配賦先worker0とgenesis指定registrantの鍵が一致せずモデル登録が署名前に停止した。停止時DAA 276、Blue 553。委員同意取引は未送信。この停止記録からモデル採択・資本有効化・新規Claim・Finalの成立は導けない。[実行記録](../../PLANS.md)
- 対象版には通常holderによる選出後の有限scope有効化、参照済み単一入力を使うwallet送信保存がある。後者は `0be132721` で送信前の正規tx保存を追加した。対象genesis・正規registrantでのモデル採択以降、正規2件の連続Final・受賞、経済成熟・市場移転・再投資、障害からの同一運転再開は、各段階の実台帳証跡を要する。[後継holder](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/deferred.rs)・[現行試験状況](palw-release-readiness.md)
- 未観測の結果から製品機能の欠落を断定しない。通常入口・worker・receipt間の欠落を発見した際は、対象版、再現条件、欠けた受け渡し、下流への影響を残件として記録する。独立operator、第三者公開反証、24時間・7日無人運転、分散経済循環と自然当選率、RFC完全適合認定は公開Testnetで判定する。[既存の20分野監査](palw-testnet-spec-audit.md)・[公開前検証の進捗](palw-release-readiness.md)
