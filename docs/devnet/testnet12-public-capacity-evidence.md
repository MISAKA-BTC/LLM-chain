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

Minerの通常系列が呼ぶprovider uploadと、観測者の `palw trace-cache fetch`／`collect` が、TCP接続試行ごとに `paid-archive-tcp-attempt-v1` を標準エラーへ出す。成功・失敗、genesis・Claim、接続元と接続先、開始UTCミリ秒、PID、経過マイクロ秒、読み書きしたTCPストリームのbytesを照合できる。経過は単調時計で、接続、署名・検証、ディスク処理を含む当該操作の所要時間。read/writeのbytesはアプリのフレームを含む。アプリの値にOSによる再送・ACKやリンク層ヘッダーは入らない。[TCP計測](../../misaka/apps/cli/src/paid_submission/panel_archive/tcp_meter.rs)

uploadの `initialProviderReceipt` は選択済みproviderの署名を検証した最初の受領記録。両offsetがゼロなら新規、途中offsetならその位置から再開、completeならproviderで既に検証済み。最初の有効な受領記録より前に失敗した場合はnull。読み取り側のTRACE fetch/collectは毎回全量を取得して検証する。成功結果の `verifiedCacheAlreadyPresent` は比較対象の有効なローカルコピーの有無を示す。OSページキャッシュ、受信者の永続コピー、転送再開は個別に記録する。[通常upload](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)・[TRACE取得](../../misaka/apps/cli/src/paid_submission/trace_cache.rs)

配布候補向け追加差分では、同じ記録の `kernelTcp` に、自分の接続ソケットの交換前後と差分を追加する。Linuxは `TCP_INFO`、macOSは `TCP_CONNECTION_INFO` を使う。kernelが返した長さに含まれる送信・受信bytesとローカル再送bytesを個別に採取し、欠落値とカウンターの逆転は `null` とする。uploadでは送信元側の再送を読める。downloadのリモート送信元側の再送を知るには、その送信元が同じ接続の自分のソケットで計測する必要がある。交換前後の差分は終了スナップショットまでで、TCP handshakeや終了後の再送、IP・リンク層overhead、他接続の通信は含まない。専用集計はOS別、成功・失敗別に有効なカウンター件数を残し、旧ログの欠測をゼロにしない。[ソケット計測](../../misaka/apps/cli/src/paid_submission/panel_archive/tcp_socket_stats.rs)・[Linux UAPI](https://github.com/torvalds/linux/blob/master/include/uapi/linux/tcp.h)・[XNUの接続統計](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/netinet/tcp.h)

今回確認した保存資料の範囲には、公開Court転送のpacket原票と対応するOS socket counterが見つからなかった。macOSの自己所有loopback試験では、アプリとkernel差分がともに送受信5 B、ローカル再送0 B、交換全体366 µs。Linuxの構造体offsetはx86-64、arm64、x86の生成済みUAPI定義と照合した。公開回線での実測とLinux上での接続実行は未取得。

物理配送の実測は、別ホストを結ぶ経路で同期した観測を行い、接続4-tuple・開始時刻と突き合わせる。取得interface・方向・link type・offload条件、カーネルやキャプチャでの欠測、再送を記録し、観測した層のパケット長を合計する。OSのloopbackやTCPストリームだけで物理回線の利用可能帯域を認定できない。

### 600秒周期で義務が重なる場合の算定


[公開前のLifecycle Preflight](../../scripts/drills/testnet12_lifecycle_preflight.py)に `--cycle-capacity-input` を渡すと、`cycleCapacityEvidence` に比較入力のSHA-256、対象model・profile、流入条件、各資源の測定根拠と結果が出る。Qwen3-8Bの比較入力では600秒に1件から生成・完全再実行がいずれも `exceeds` となり、body保存先の供給は `unknown` と表示される。この計算は私設QF1の実測を使った条件付き比較で、公開600秒周期の判定 `public600SecondQualification` は `unmeasured` のまま。Preflightの `startAuthorized` は元の起動前検査で判定し、通常Minerの実測開始間隔と公開継続運転の容量評価はそれぞれ実運転の証拠で確認する。[Qwen比較入力](../evidence/palw/testnet12-cycle-capacity-qwen8b.json)・[原測定](../evidence/palw/pgm1-qf1-runtime/max-combined-8192.json)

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

### 公開ブロック上で見た共有Massの上限

IBMで確認済みの公開選択枝DAA 23,484〜23,579の記録を、両Mass列について再集計した。193ブロックのうちcoinbase以外を含むものは23件、取引48件。1ブロックの観測最大はcompute 145,663、transient 496,972で、transientの余裕は最小3,028。同じ取引を元の位置に残し、TB1 94,407／249,108、Court 1件52,203／165,972、通常送金1件18,998／30,312を、当該形状の追加需要として引いた。既存取引を入れ替えず、GC2へ残りを渡す場合の上限である。標本SHA-256は `107e1185660c2f39cdb9da937e1d1fd5cd79b96bedbc889677d4ca202a40818d`。[保存済み公開原票](/Users/wata/Downloads/palw-testnet-work/claims-evidence/tb1-block-mass-23484-23579.json)・[専用集計](../../scripts/drills/testnet12_public_capacity.py)

| 同一位置に仮定した追加負荷 | 元取引が空の位置でGC2などに残るcompute／transient | 既存取引も残して両列が非負の位置 | 42 DAA窓当たりの同位置数 |
| --- | ---: | ---: | ---: |
| TB1 | 405,593／250,892 | 172／193 | 72〜77 |
| TB1＋Court 1件 | 353,390／84,920 | 170／193 | 72〜75 |
| TB1＋Court 1件＋通常送金1件 | 334,392／54,608 | 170／193 | 72〜75 |
| TB1＋Court 1件＋通常送金2件 | 315,394／24,296 | 170／193 | 72〜75 |
| TB1＋Court 2件 | 301,187／−81,052 | 0／193 | 0 |

窓は両端のDAAが標本で欠け得るため除いた53個。同じDAAの別ブロックも数えた。Court 1件を加えた各例の170位置は全て元の非coinbase取引が空で、台帳に収録されたGC2はこの標本にない。Court 1件＋通常送金2件のtransient残余24,296は、係数4なら追加carrierの課金サイズ6,074 B以下という必要条件になる。符号化・署名・取引全体・検証専用枠が未確定のため、GC2の許可payloadや収録保証には使えない。候補のGC2取引の両Massを取得できた場合は、同じ集計に `--gc2-mass COMPUTE TRANSIENT` を渡して位置ごとの残余と比較できる。marker、carrier bytes、storage Mass、検証、論理I/O、保持、搬送はnative quoteの同じ署名期限と選択親で別途照合する。[GC2のnative計数](../../consensus/core/src/palw_tb1/winner_capacity/gc2_budget.rs)

別の公開選択点DAA 23,689には旧契約21行があり、受付DAAは21,613〜22,921、通常hard deadlineは24,733〜26,041、予約hard deadlineは31,613〜32,921、1手は42 DAA。位相はreceipt licensed 13、voided 7、panel bound 1。21行の存在と21件の同時申立て・搬送需要は区別する。また、別の公開標本DAA 23,968〜24,064では64 DAAの66窓が、ヘッダー時刻で10,021.092〜10,372.341秒だった。両標本は連続していない。180 DAAの実窓、4相720 DAAの全競合、物理回線の実転送をこれらから埋めることはできない。[旧Court時計](../evidence/palw/testnet12-legacy-court-clocks-23689.json)・[別の公開ヘッダー標本](../evidence/palw/testnet12-post-final-clock-24064.json)

専用集計は保存ファイルだけを読み、`--tcp-log FILE --genesis GENESIS` を加えると成功・失敗、loopbackか両端が非loopbackか、初回受領offsetの区分ごとに接続試行のbytesと単調時計の経過を合計する。重複ログ行は除く。出力のbytes/秒は試行時間の総和を分母にした方向別の値で、同時試行が消費したリンク帯域やpacket-levelのwire throughputとは定義が異なる。確認した保存ログには公開genesisでCourt・TB1・GC2が重なるこの形式の配送計測が無く、当該帯域の欄は未計測。現時点で記録できる値は、既存公開位置の二つのMassと仮定した追加需要との差までである。

### 通常経路での位置分離と不足時の判定

上の「TB1＋Court 2件を同じブロックに載せられない」という計算に対し、公開P2 V2が発効した選択状態では、各Courtに重複しない収録位置の範囲を割り当てる。各位置で必要な両Massと元の期限を満たす候補がなければ予約を拒否する。元の契約による未決義務は計数に残る。

| 通常入口 | 位置・期限と資源の検査 |
| --- | --- |
| 署名前の登録見積もりと複数Jobの確認 | `paid_registration` の完全な選択P2見積もりと `follow_on_capacity` の同一選択親の合算は、EXEC受付と同じ `preview_shared_court_admission` を使う。候補ごとのcomputeとtransientを、旧TB1と通常枠を控除した上限に比較する。別位相を割り当てるCourtのMassは位置ごとに検査し、検証量と保持量は生きている義務を合計する。選出・受理位置が決まっていないJobには `future-demands-pending` を返す。見積もり自体は予約を作らない。[登録見積もり](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/misaka/apps/cli/src/paid_registration.rs#L904)・[複数Job](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/misaka/apps/cli/src/paid_submission/follow_on_capacity.rs#L217)・[EXEC受付](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/private_moe2_settlement.rs#L125) |
| Courtの位相選定とcarrier受付 | `preview_court_with_dealer` が既存予約の位相を除外し、`match_public_batch` が公開V2と旧幅の実DAA範囲の交差を調べる。`placement_after` は予定または既存TB1 closeの後に必要数の完全な窓を探し、最終窓の末端が各段階の署名済み期限に収まり、段階期限がhard期限以下の候補だけを残す。実carrierも元Claimのmarkerと期限を再照合する。未計数の旧serviceは排他扱いで、未決post-Finalの責任は元の保持条件に従う。[共有Court見積もり](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_winner_service_vector_fold_v1.rs#L702)・[公開V2の交差検査](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_shared_phase/calendar.rs#L80)・[署名済み窓](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs#L81)・[実Court受付](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/qf1_terminal_court.rs#L4148) |
| TB1後継の見積もり | `tb1-handover-preview` の認可レビューは `Allocation::review` を呼ぶ。分割後のcarrierが入るか検査し、未決Courtのmarkerとclose、既存dealer、追加後のTB1それぞれのcompute、transient、検証、I/O、搬送、保持を比較する。既存義務を壊す場合は `CourtMarkerConflict` または `SharedResources` 等で拒否する。[承認前の入口](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_tb1/common_role/handover/authorization.rs#L206)・[TB1の割当](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_tb1/stage_capacity.rs#L859)・[既存dealer/Court控除](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs#L211) |
| GC2予約・実ブロック組み立て | 位置を予約する契約は既存Court位相と元のstage期限から残りを探し、元位置を維持する。条件付きPLAN6が保有するのは有償の保持枠と有限の処理単位。実candidateで予約済みTB1/Court、通常枠、6軸、I/O、搬送に残りがあるか検査してsourceを選ぶ。空きがなければtemplateからcarrierを外し、native受付も候補を再検査する。ブロック本体はcompute・transientを全取引で合計し、各 `max_block_mass` 超過を拒否する。[予約と条件付き受付](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs#L627)・[実位置の空き](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs#L917)・[通常template](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/src/pipeline/virtual_processor/processor/template.rs#L1035)・[native候補再検査](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs#L900)・[両Mass上限](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/src/pipeline/body_processor/body_validation_in_isolation.rs#L204) |

二つのCourtを別位置に置き、各位置に仮定のTB1負荷が重なる場合、各位置のtransient需要は415,080、残りは84,920。予約器が別位相を選べても、実際の物理ブロックの出現、GC2の残余、元期限までの通信は別条件として残る。今回のソース監査では、位置が見つからない場合に通常見積もりが既存の拒否を返す経路を確認した。

既存の回帰は混在幅の実DAA交差と署名済み終端（`mixed_widths_compare_interior_daa_and_signed_endpoints_with_one_budget`）、旧Courtの原期限（`public_quote_preserves_legacy_marker_through_its_original_deadline`）、候補の独立した各残余（`native_group_must_fit_all_independent_residual_limits`）を対象にしている。今回はソースを追跡し、固定候補のリビルドや試験会期の操作は行っていない。[位相の回帰](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_shared_phase/calendar.rs#L165)・[旧期限の回帰](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_winner_service_vector_fold_v1.rs#L1353)・[残余の回帰](https://github.com/MISAKA-BTC/LLM-chain/blob/b7daab75dce04cac3679979889d2d4b651bd79bd/consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs#L1072)

Linux x86_64の既存試験機（kernel 6.8.0-147-generic）上で、自己所有のloopbackソケットを用いてTCP_INFOの該当3項目を照合した。送信5 B、受信5 B、ローカル再送0 B、取得間隔185,545 ns。これはカーネルcounter読み出しの実測で、Linux版CLIの転送や公開Court帯域は未計測。[Linux実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/linux/own-socket-linux.json)

### 公開選択枝の180 DAA各相と720 DAA周期

各相の境界ブロック、ヘッダー時刻、評価した取引形状と残余Massをリポジトリに収録した。[4相の機械可読計測値](../evidence/palw/testnet12-public-capacity-27360-28080.json)

RFC-0014の原点0に合わせ、移行前の公開4台照合点DAA 28,669より下で直近の完全周期となる `[27,360, 28,080)` を選んだ。採取はIBMの通常JSON wRPCに限定し、同時1要求、発行間隔0.215秒以上とした。選択親をたどり、範囲の上下に観測ブロックを残す。各DAA境界を初めて満たす選択ブロックのヘッダー時刻の差を秒で示す。過去のブロックについて同期した独立壁時計の観測は無いため、この物理時間欄はヘッダー時計による測定である。 [RFC-0014](../rfc/0014-exec-schedule-and-capacity.md#public-t12-calendar-v2)・[観測コード](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/public-cycle-history/collect.py)

以前の原票と同じ、非coinbase取引ごとの `[transactionId, subnetworkId, compute, transient]` を記録した。computeはRPCの `verboseData.computeMass` を正規の課金式と照合した。transientはRPCの `mass` から取らず、署名済み取引の項目長から正規の課金サイズを再計算して4倍した。coinbaseの二軸は正規式で0。取引・必要項目の欠測は0に置き換えない。残余は各ブロックのcompute／transient上限500,000から軸ごとの使用量を引く。両軸を別々に照合し、位置間の容量の合計は一つのcarrierに使える値として扱わない。 [正規Mass計算](../../consensus/core/src/mass/mod.rs#L273)・[ブロック検査](../../consensus/src/pipeline/body_processor/body_validation_in_isolation.rs#L203)・[既存の集計](../../scripts/drills/testnet12_public_capacity.py)

| DAA範囲 `[開始, 終了)` | ヘッダー経過秒 | 選択ブロック／非coinbase取引 | 観測最小残余 compute／transient | TB1＋Court 1件＋送金2件を加えて両軸が非負の位置 |
| --- | ---: | ---: | ---: | ---: |
| 27,360–27,540 | 29,016.481 | 360／82 | 369,468／63,552 | 304 |
| 27,540–27,720 | 28,588.723 | 360／82 | 370,041／65,844 | 291 |
| 27,720–27,900 | 28,884.835 | 360／83 | 361,563／31,932 | 291 |
| 27,900–28,080 | 28,359.001 | 360／84 | 370,140／66,240 | 290 |
| **27,360–28,080** | **114,849.040** | **1,440／331** | **361,563／31,932** | **1,176** |

移行前照合点からDAA 27,359までの2,620ブロックで親の連続性と選択状態を照合した。照合点と下端外側のブロックは終了時に再読し、IBD/import識別子とgenesis・params・scheduleは前後で一致した。2,626要求で最短発行間隔0.233696秒。対象内のMass欠測、ヘッダー時刻の逆転は0件だった。上表の軸別最小値はそれぞれの最小で、両方が同じ位置で発生したとは限らない。 [採取記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/public-cycle-history/collection.json)・[相別集計と原票SHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/public-cycle-history/summary.json)

同じ位置にTB1とCourt 2件を重ねる仮定では4相すべて0位置だった。Court 1件＋送金2件を加えた場合、各相のtransient最小残余は順に−412,152、−409,860、−443,772、−409,464。両軸が非負の位置でも、GC2実需要、元の予約markerと期限、検証・保持・搬送の制約は別に残る。これは既存公開取引を動かさない仮定の余裕であり、新プロファイル発効後の同時受理・収録は未観測。 [位置ごとの原票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/cycle-gc-verification-hje9wd5l/public-cycle-history/selected-blocks.ndjson)

## 公開4台の未成熟報酬と決済境界の短時間観測

12月12日18:07:25から18:17:48 JSTまでの622.925秒に、公開4台は両時点とも同じ先端・会計を返した。IBMの選択親7本をたどり、DAA 28,701／Blue 118,581 から DAA 28,705／Blue 118,589 への連続性を確認した。未払18,852,985,889,712 sompi、未成熟報酬68行、pending anchors 15、safe frontier DAA 18,348は両端で一致した。期間内の流入・解放を個別に追跡していないため、収支が同じでも処理件数や長期累積率は未確定。通常Job・Courtが継続して発生する負荷条件の測定が残る。[両時点の会計と親ヘッダー](../evidence/palw/testnet12-public-accounting-28701.json)
