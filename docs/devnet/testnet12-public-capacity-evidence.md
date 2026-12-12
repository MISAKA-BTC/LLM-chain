# Testnet12 公開容量の計算根拠と残る測定

2026-12-12。公開P2 V2で採択済みの格子は幅180 DAA・4相、1周720 DAA。旧格子は幅10 DAA・4相、1周40 DAA。公開発効DAA、移行親、運用に使う資源供給量、Minimalの物理容量の採択・実証は保留。格子幅の比18を1位置の資源、1秒の帯域、実際の収録機会に掛ける根拠はない。[公開calendar採択仕様](../rfc/proposals/RFC-Public-T12-GC2-Calendar.ja.md)・[実装](../../consensus/core/src/palw_gc2/public_activation.rs)

## 公開履歴と署名前の容量候補

| 根拠と単位 | 算出結果 | 適用範囲 |
| --- | --- | --- |
| 既存公開193ブロック、DAA 23,484〜23,579、48取引 | 旧TB1下限249,108 transient Massを常時確保した場合の残りは500,000 − 249,108 = 250,892。標本中3件が単独で超過し、最大292,000 − 250,892 = 41,108 | 観測した取引は旧席準備42件・旧licence 6件。未使用TB1枠を戻す通常templateの挙動と、常時確保の反実仮想を区別する |
| 同じ履歴、42 DAAの重複54窓 | TB1と仮定したCourt 1件を加えた残りは500,000 − 249,108 − 165,972 = 84,920 transient Mass。各窓72〜75ブロックがこの条件内 | Courtの計算は34,002 B、1入力・1釣銭の形状。時系列上の候補を数えた値で、Courtの実収録件数は未計測 |
| TB1HCR01、旧Courtと通常送金2件を保護する未採択案 | 個別候補の余裕はcompute 500,000 − 90,199 − 94,407 = 315,394、transient 500,000 − 226,596 − 249,108 = 24,296 | 前任・後継を含む特定の日程と形状。ほかの資源軸・最遅期限も収容条件になる |
| 同案の6列の予算から重複期間の需要を控除 | compute 5,593、transient 10,892、検証384単位、論理I/O 3,145,728 B/block、搬送917,504 B/block、保持 **0 B** | 予算は順に100,000、260,000、1,024、8,388,608、4,194,304、9,437,184。3割当の保持9 MiBが埋まる例。新規受付時には残る未決義務を再照合 |

出典は[既存履歴と候補値の内訳](../evidence/palw/testnet12-tb1-capacity-adoption-review.md)と[署名前の候補JSON](../evidence/palw/testnet12-tb1-stage-policy-candidate.json)。TB1の6列とGC2の6列には別の定義がある。GC2はmarker、carrier bytes、compute・transient・storage Mass、検証量を独立に検査し、さらにI/O、搬送、保持を計上する。[GC2のnative需要計数](../../consensus/core/src/palw_tb1/winner_capacity/gc2_budget.rs)

## 隔離P2の過去4観測と6時間保持

旧P2の4観測を入力にした計算では、4 poolの最小stock 722,311,588 Bに対し上限671,088,640 B（640 MiB）。不足は51,222,948 B。履歴4 poolでは検証需要234,754,552,031単位に対し供給137,344,553,588単位で97,409,998,443単位不足。1 GiBへの増額と8相を仮定した案も、旧target 1件＋新3件では既知負荷146,264,688,095単位となり、TB1等を加える前に8,920,134,507単位不足する。これらは旧P2の条件付き計算。公開用4相の設定・単位や新Minimalの実測へ転記しない。入力SHA-256は `9f074d9b7627f62dc7ce69f6d71a60092150d2c711fe2b652e8fe58d9d94036d`。[4観測の原本](/Users/wata/Downloads/palw-testnet-work/t12-candidate-88501446/rdc-p2-live-blue3710/r11-court-preview/native-preview.json)・[比較算出JSON](/Users/wata/Downloads/palw-testnet-work/t12-capacity-implementation-20261209/candidate-arithmetic.json)

固定版 `7d6dfb8b1` の短いSmolLM2入力で保存した資料は343,216,384 B（327.32 MiB）。同じ大きさの別資料が600秒ごとに1件増え、6時間保持し、全件を1か所に1コピーずつ置く算例では、21,600 ÷ 600 = 36件、計12,355,789,824 B（11.51 GiB）。一定流入だけを仮定した算例であり、公開上限の計算には元profileの最大同時Job・未決tail・ホスト別の実コピー・一時領域が必要。同じモデルの共有度も別に計上する。[固定入力の保存量ログ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/smol-offline.log)・[RFC-0020 容量判定](../rfc/0020-devnet-release-and-migration.md#capacity-optimization-acceptance)

## 経済的成熟と資金の算出範囲

* 隔離genesis `72005980…` の初期配賦は321件、410.615 BILI＋分割手数料0.8025 BILI＝411.4175 BILI。計算単位は1 BILI＝100,000,000 sompi。モデル資本201.65333013 BILIの観測DAAは103、実効DAAは1452。配賦・資本の実績を成熟済み報酬の原資には含めない。[隔離台帳の照合](</Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/checkpoint.json>)
* RFC-0016の例では成熟済み配分額1,000 MISAKAに対し、BFT 50、Panel 50、LP MISAKA 200、LP購入200、Miner等の購入500。合計購入700から得る4,117.64705882 POSITIONをLP 1,176.47058823、Miner等2,941.17647059に配分する。これは同RFC §8の例に与えた市場状態での計算。公開合格には元受賞出力から成熟receipt、整数丸め後の5 leg、pool reserve、POSITION、支出可能残高まで同じ選択枝で追う。[RFC-0016](../rfc/0016-position-market-and-rewards.md)
* 責任lotの計算は実回収可能担保 B、検出・回収に至る確率 p、還流率 r、追加利益 R+M を明示する。保守例 r＝0.49 なら必要条件は p×0.51×B > R+M。RFCの例 B＝8、p＝0.30、利益1.5では期待純損失1.224、差0.276、損益分岐 p＝1.5÷(0.51×8)≒36.76%。公開網の p と利益上限の裏付けは別途必要。[RFC-0012 経済評価](../rfc/0012-bonds-budgets-and-slashing.md)

## 公開判定に使う次の証跡

1. 固定した公開候補の通常CLIで、未署名override、genesis、契約ID、calendar、前任profile、発効条件を記録する。実際の4ノード同一親で、旧予約・新規Job・TB1・GC2・Court・通常枠を各軸別に控除する。最遅の適格反証と後継ROLEが重なる窓について、各候補の親、時刻、需要、残余、受付・待機・満了を保存する。
2. 最大の実仕事に対し送受信者別のcold/warm・再送・再開を測り、wire bytes、単調時計の実測秒、I/O、検証量、temp、DB、コピーと未決pinを記録する。搬送B/sは実測wire bytes÷同じ転送の実測秒から求める。Claimの役務間隔は契約の `service_interval_ms × max_active_claims`。6時間境界の直前の適格申立て、期限後のpin、裁定後の一回だけの解放を追跡する。
3. 成熟・支出・POSITION配分の前後で同一資金を照合する。restart、Pruned／Archival IBD、reorgを経ても予約・元責任・会計が一致することを確認する。公開切替に使う数値と、公開後の第三者参加・長期運転で測る数値を、契約と証跡の版に結び付ける。[RFC-0020](../rfc/0020-devnet-release-and-migration.md#capacity-optimization-acceptance)

### 通常クライアントで配送を観測する

Minerの通常系列が呼ぶprovider uploadと、観測者の `palw trace-cache fetch`／`collect` が、TCP接続試行ごとに `paid-archive-tcp-attempt-v1` を標準エラーへ出す。成功・失敗、genesis・Claim、接続元と接続先、開始UTCミリ秒、PID、経過マイクロ秒、読み書きしたTCPストリームのbytesを照合できる。経過は単調時計で、接続、署名・検証、ディスク処理を含む当該操作の所要時間。read/writeのbytesはアプリのフレームを含み、OSによる再送・ACKやリンク層ヘッダーは含まない。[TCP計測](../../misaka/apps/cli/src/paid_submission/panel_archive/tcp_meter.rs)

uploadの `initialProviderReceipt` は選択済みproviderの署名を検証した最初の受領記録。両offsetがゼロなら新規、途中offsetならその位置から再開、completeならproviderで既に検証済み。最初の有効な受領記録より前に失敗した場合はnull。読み取り側のTRACE fetch/collectは毎回全量を取得して検証する。成功結果の `verifiedCacheAlreadyPresent` は比較対象の有効なローカルコピーの有無を示す。OSページキャッシュ、受信者の永続コピー、転送再開は個別に記録する。[通常upload](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)・[TRACE取得](../../misaka/apps/cli/src/paid_submission/trace_cache.rs)

物理配送の実測は、別ホストを結ぶ経路で同期した観測を行い、接続4-tuple・開始時刻と突き合わせる。取得interface・方向・link type・offload条件、カーネルやキャプチャでの欠測、再送を記録し、観測した層のパケット長を合計する。OSのloopbackやTCPストリームだけで物理回線の利用可能帯域を認定できない。

### 600秒周期で義務が重なる場合の算定

[周期別の計算入力](../evidence/palw/testnet12-cycle-capacity-input.json)を[容量計算](../../scripts/drills/paid_cycle_capacity.py)に渡すと、個々の支払元・worker・保持者ごとに流入、既存予約を含むピーク、処理後の待ち量を再計算できる。条件は各入力の `basis` と `scope` に記録した。異なる契約の値を公開設定として採用する用途には使えない。

| 毎周期に加わるClaim／Court | 観測する期間 | 6時間分の短Smol資料（1コピー） | 冷間全量搬送の下限、1宛先あたり | 1台が全Claimを担当すると仮定した再実行時間／周期 |
| --- | --- | ---: | ---: | ---: |
| 1／0 | 36周期 | 12,355,789,824 B | 572,028 B/s | 14.096秒 |
| 2／1 | 144周期 | 24,711,579,648 B | 1,144,055 B/s | 28.191秒 |
| 4／4 | 1,008周期 | 49,423,159,296 B | 2,288,110 B/s | 56.382秒 |

時間は固定入力保存fixture中央値、搬送はarchive bytes÷600の切り上げ。Courtごとの追加資料、再送、複数宛先、同時作業のRAMと一時領域は別途必要。実際は選出された席ごとに残り期限と待ち行列を判定する。最遅申立ての未決pinが残れば36世代で保持量は頭打ちにならない。公開網の実空きと原期限で解除を確認できるまで、当該軸は未認定とする。

旧公開履歴の例で、同一位置のtransient Mass上限500,000からTB1の249,108を引くと250,892。仮定した形状のCourt 1件165,972なら通常処理に84,920が残る。2件同時では81,052不足する。GC2や通常取引を加える前の値である。時間をずらせるかは各件の署名済み窓と既存予約に依存し、異なる位置の空きの合計だけでは判定できない。

隔離契約の最大担保は1 Job当たりMinerと選出Panelが各17,782.48056000 BILI、供給者が201.65333013 BILI。毎周期1件が最大額を拘束し、36周期解除できない例ではMinerだけで640,169.30016000 BILIが必要になる。未成熟報酬は選択枝の確認仕事量・深度と元Court条件を満たすまで可処分残高に含めない。ROLEは1席1 BILIの当該隔離契約で4席×2世代なら最大8 BILI。公開時の資金上限・解放所要時間・同一人への選出頻度は個別の実測項目である。

隔離8ノード会期 `35932d9e…` の資源観測は707点。Macの物理RAMは34,359,738,368 B、観測したNodeの合計RSSの最大は7,601,209,344 Bだった。RSSにはプロセス間で共有するページが重複し得る。最小SSD空き24,804,450,304 Bに対する停止基準は24,719,239,750 Bで、余裕は85,210,554 Bだった。新規Claimは0件なので、ここには2件分の新規資料・独立再実行・未決Courtのピークは含まれない。[資源観測の原本](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/resources-and-native-cuts.ndjson)

保持容量・支払元ごとの計算出力 `firstStockExcessCycleUnderScenario` は、指定した流入・保持期間で既知の拘束額が供給を初めて超す周期。0は開始時超過。解除時刻不明の義務は観測期間中すべて残る条件を置く。容量・単価未確定の場合は判定対象の未計測項目も参照する。
