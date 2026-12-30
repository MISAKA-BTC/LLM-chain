# TB1隔離候補の実装と検証

採択元 `0752597b9f`、T13取込 `ec3085cdae`、基点 `8fb7ba0493`。専用の `codex/t12-devnet-succession` で[追加指示書](t12-tb1-devnet-first.md)を実施する。T12の旧契約に遡及しない。公開設定は保全する。

## 2026-12-30 の照合

公開4台への読取で選択DAA 38,100、Blue 143,124、選択先と親集合、PALW・UTXO root、旧失効アンカーの安定を照合した。前回保存時と各peer IDは異なる。全台のimportEpochは0、サービスはactive、稼働物はRC7のSHA256 `0ddaad47cd8fa715d226e62a11b97c80d79467edd3485d80fc74304035bfa901`。Ready v3成果物と異なる。DAA 36,536で1/4のまま終端した旧割当の再利用を禁止し、保全停止する。次期Testnet12.1の新規Genesisは移行候補。公開切替と公開4台同一有償ClaimのFinalは保留。

チェックアウト外の `../evidence/t12-devnet-succession/` に `rc7-monitor-1798601089785328000.json` と `unit-1798601132448707000.json` を保存した。全担当のGPT API利用は0件。共通台帳の残高5,092,032 micro-USDが1回の予約5,250,000を下回る。入力・出力0、採用なし。実空きは旧版の未使用Cargo中間物8点の整理前13,757,976,576 B、後14,295,846,912 B。内訳は `space.json` に残した。

## 通常処理の接続と判定

実装入口は `consensus/core/src/palw_tb1/common_role` 基準。各行とも新版は未発効。共通処理の単体試験と網別の実動を別に判定する。

|段階と根拠|入力、処理、保持するもの|未接続・次の観測|
|---|---|---|
|初回設定・復旧、Joint Ready、RFC-0006 §9.3|通常Holder、初回権、選択親、原資、VSS。起動前に全CLI引数と各鍵・予約・三時計を検査|新しい固定候補で初回権消費、4台の開始・Ready受理を確認|
|就任準備、§4.1・RFC-0012|intent/succession のTB1RIN02・TB1ROU02で所有者・運転者・役務署名鍵・通信3鍵・支払者、Bond余力、専用入力と累計額、撤回を検査|各所有者の有限委任、通常送信、費目別の予約競合を全writerと選択履歴で照合|
|順位・繰上げ、§4.1|handover/restart/succession の election と registration、promotion で両ROLEを公開前に固定、安定した登録集合から予備順位と欠員を再生|実VSS・通信、TB1REG01と登録索引、4席確定時の拘束移管を同じ台帳差分に接続|
|前任3/4、§9.7|handover/conditional、Holder conditional_vote、remote投票履歴でTB1CHP01を本人登録と別に認証|原本の通常交換、選択受理、前任全停止と再提示を確認|
|全失効、§9.8・RFC-0014|succession/start の共通キーと三時計で通常・再提示・同じ後継への復旧・独立復旧を分離。復旧専用4席から一回だけ新規ROLEへ進む|選択親での旧版競合と不在証明、容量各軸の実測・予約、失効、復帰後の開始差分を接続|
|再起動・再編・IBD、RFC-0018・0019|予約・開始の原本、全順位と登録root、署名履歴を照合。欠落・競合時は停止|通常台帳の可逆差分、Pruned・Archival復元と読取RPC、4台の同一rootと未決債務を確認|
|有償運転、RFC-0004・0008・0011・0015・0016|Job→EXEC→推論→Claim→PANEL→G14完全再実行→Final。自然受賞、拘束、成熟、UTXO決済、再投資、後続Jobを分ける|通常Miner・Panel・Nodeで同一JobとClaimを追跡し、初回Finalは直ちに記録する|

規則ID、wire・domainと署名本文の候補、候補・予備上限、時計窓、安定性と欠員不在の根拠、復旧順位有効期間、資源・費用の数値、DB互換と網別Fenceは未確定。試験定数を公開値に使わない。旧T12は旧受付時点の署名・窓・一回権で再生する。

## 試験範囲

版固定後の最初の一括検証はRustの型検査と対象回帰。設定、SHA256、結果、再開箇所は上記証跡先の候補別ディレクトリに保存する。実動会期は未開始。起動前に[全46行](../devnet/verification-46.md)を会期ごとに初期化し、A08〜A13・B06〜B07・D11へ[追加6群](t12-tb1-devnet-first.md)を関連付ける。開始、終了・中断、合格判定をそれぞれ ready / close / complete で検査する。全6有償モデル、6交代・第7世代準備、BFT全停止、並列・市場・会計・負荷、24時間・7日間、7合意日、網間同値を含む。現行のSmolLM2-1.7B、8台、2 Job、報酬要求3件、準備3,000秒・全体7,200秒、専用手数料見積5,554,025 sompiの範囲では長期・全モデル条件を満たせない。同一会期での拡張枠確定が必要。実績の合算はしない。

## 2026-12-30　固定版の回帰・容量・公開観測

- Rust固定版 `43ff14d38a7603dbc574c65484cc70e637039f12`。チェックアウト外の `check01` で型検査成功。初回テストビルド `node01` は実空き13,191,557,120 Bで監視停止、終了コード−2。監視スクリプトで負の終了コードが0として集約され得た点も修正した。容量確保後、同じ固定版の `node02` でテストビルドと対象回帰が終了コード0。Gitの40桁をビルド前に照合し、テスト実行物3本のSHA256を再照合した。配布物のビルド・埋め込みIDの実証は未了。
- core 189件、kaspad_lib 1件、remote 7件が成功、失敗0件。固定した有償Genesisが要る世代復元と最適化版の復元費用測定は未実施。`node02/{settings.json,probe.log,cargo.log,resources.jsonl}`、同じディレクトリの各対象の `.log`、`.exit`、`.sha256` を保存した。
- `space2.json` に再利用しない旧中間物10点の整理と、同一SHA256の保存版8点のAPFSクローン化を記録。実空きは13,702,864,896 Bから17,524,064,256 Bへ増加。`space3.jsonl` と `space4.jsonl` に使用中でない旧回帰・隔離実行物38本の透過圧縮を記録。内容のSHA256とコード署名、時刻・権限を確認。圧縮後25,114,525,696 B。原本、鍵、DB、契約、モデル、現行実行物を残した。
- RC7の追加観測は `rc7-monitor-1798603745198526000.json` と `rc7-monitor-1798604331145088000.json`。後者はDAA 38,120、Blue 143,165、4台の選択先・root・旧失効アンカー一致。RC7の別契約は37,616以上37,632未満、Blue 142,181以下で終了。T12枝 `67b8659733` の事故限定Ready v3は初回発効点37,854と、選択受理後の各試行の期限が別である。未配備のまま発効点を過ぎたことだけで試行権の有無を断定しない。旧履歴との互換、旧権利未消費、4者の新規同意、第4席の役務4入力と全席の支払上限、受付票の確認を残す。正規の経路がなければ保全停止し、12.1新規Genesisを別判断とする。

## 通常workerの初回Final検出と会期の検査

`scripts/drills` を基準とする。T12枝の推論記録照合を取り込み、通常の `paid_autonomous_four.py run` に会期台帳と初回有償Job監視を接続した。経過を以下の順で記録する。

1. `tb1_session.py init LEDGER --session NAME --commit FULL40 --binary-sha256 NODE_SHA --launch PLAN` で46行と追加6群を作る。PLANのsession、sourceCommit、nodeBinary.sha256と実ファイルのSHA256を固定する。全行に計画、profileに対象版を書き、`check LEDGER --ready` と候補・全CLI・原資・通信・三時計・容量の事前検査を通す。新規と再開は各々別会期とする。
2. `paid_autonomous_four.py run PLAN --session-ledger LEDGER` は新しい台帳と候補の一致を確認する。初回Finalを自動追跡するPLANは `firstPaidFinal` にreaderのpathとsha256、producerDirectory、panelDirectory、registration、reservation、slot、sessionSeconds、preparationSecondsを設定する。最初のJob専用の2つの空ディレクトリを使う。通常時計、8台、SmolLM2-1.7Bの2件、報酬要求合計上限3、準備3,000秒・全体7,200秒以内を照合する。監視は署名権限を持たない。従来の費目別上限、原期限、容量停止規則も別途維持する。
3. `tb1_paid_watch.py` が通常workerと並行して `t12_paid_final.py` を起動する。`original-*.jsonl` と `panel-*.jsonl` の公開後、`t12_final_discovery.py` が同じClaimとattemptを抽出し、選択親の認証済みCourt行から同一DAA内も含めて最初の収録位置を求める。4台の同じ親状態、EXEC・PANELの証明書、Original、G14署名と独立性、Court、Ticket、原期限をネイティブ読取と突合する。`t12_paid_replay.py` がGenesisと網に束縛した推論・再実行の全位置、4根、Ticket、登録・予約・slotとClaimを照合し、再度4台の選択枝・取込世代を検査する。`first-paid-final/report.json` は初回Finalの記録に限る。BFT全席停止試験は別途 `tb1_outage_final.py --worker-dirs` で事前認可・鍵隔離と非常開始を検査する。
4. `tb1_session.py check LEDGER --close` は中断時も全行の理由と再開条件を要求する。`--complete` は全行・追加6群の原本と同一候補・会期、連続世代、全6有償モデル、BFT停止、報酬から次Jobへの対応、実時間と合意時間、D11の網間比較も確認する。機械検査だけで合格にしない。初回Finalの検出は自然受賞、無人運転、全体合格、公開再現から分離する。

回帰ではD11の引継ぎ原本と追加試験の同名ファイル衝突、旧D11合成fixtureのC05・D05時計入力不足を修正した。Python 3.14・OpenSSL 3.6.3と既存の旧4台の固定読取資料を使い、関連回帰244件を確認した。合成データと旧観測は今会期の実績に含めない。初回監視はSmolLM2用で、現状のネイティブ読取に渡せない追加profileは拒否する。実運転用PLANの自動生成、実際のCLI・署名・推論・G14との一貫試験は未了。

## 次の実装順

1. `private_tb1_close.rs` のROLE公開と `qf1_terminal_court.rs` の拘束処理に新版の受付境界を設け、順位全体と登録索引を保持し、安定した本人4登録でのみ役務を移す。旧受付分は従来の4席確定のまま再生する。
2. `successor_exchange.rs` と `conditional_vote::prepare`、収録・選択受理、再編・Pruned IBDまでを接続し、通常権限と独立復旧の競合を同一消費キーで防ぐ。実UTXOと各予約の消費を同一差分で照合する。
3. 実装と試験を揃えて固定し、同一ビルドで初回復旧から有償Finalまでを実走する。現行上限の範囲で独立項目を続け、長期・全モデルの前提不足を残す。全条件合格まで公開移行は保留する。
