# T13 最小GC2のPruned復元と検証手順

2026-12-27。対象版と実装判定は[管理表](t13-rfc-implementation.md#t13-gc2-recovery)に従う。本文は検証担当用の手順であり、公開配備や実行結果を示さない。

## 信頼起点と入力

[RFC-0018](../rfc/0018-storage-pruning-and-ibd.md)の最近のcheckpointに対する追加信頼を明示する。既存の前身4 DB、原署名journal基準、保持資料、profileの照合が引き続き必要。発効後の世代を使う場合は、運用側が論理データ全体の目録を独立に審査し採択する。取得したchainやmirrorの自己申告、モデルBFT、古い署名、local replayだけから採択してはいけない。起点なしの完全検証、未採択の行認証方式、公開用の値は提供しない。

1. 既存の入力文書は `journalBaseline`、`journalBaselineSha256`、4件の `sources` を維持。監査報告ファイルは新規作成専用で、再起動を繰り返す文書では `inventoryReport` を省略できる。v3の `pendingNativeRestore` は目録の読込までを示す。後続の `inventoryComplete` は前身監査に限定し、承認済み世代を実際に復元できたかは起動処理で別に確認する。既存v1は原資料の監査、v2は前身blockの採択とその後の通常再生に使う。
2. 候補を作成するときは停止済みの正規世代を選び、監査専用v1に `export` を指定。絶対パスの `consensusDb` と新規の `destination`、展開後の最大バイト数 `maxBytes`、必要なら前回の `reuseDirectory` を渡す。出力は `manifest.json` と内容別のページ。出力SHA256は自動採択されない。別の運用者が同じ選択枝、各root、元の資料、版、出所と目録全体を確認する。KVはローカル保存形式を含み、異なるDB版の変換や独立DB間の物理配置の一致を前提にしない。
3. 復元入力は `version=3`。既存の `adoption` に `network`、`genesis`、`profile`、発効後の `block`、実際の `source` と `procedure`、`maximumAgeMs` を記載。`adoption.recovery` に `manifest`、採択した `sha256`、ローカルの絶対ディレクトリ `mirrors` とHTTPSの供給先 `httpsMirrors` の合計1〜8件、`maxBytes` を指定する。manifestと入力文書は別々にpinする。転送元を変更しても採択目録を変更しない。採択の期限は当該headerのtimestampから計算し、期限と同時に失効する。
4. 通常起動の入力は `--palw-gc2-bootstrap-inputs` と `--palw-gc2-bootstrap-inputs-sha256`。候補の書出しは `--palw-gc2-bootstrap-audit-only`。公開用は設定済みの明示的発効を要求する。隔離起動器は `--gc2-bootstrap-sources FILE SHA256` で同じ監査、非ノード時の書出し、ノード時のFactoryを使う。Pruned取込は世代内WAL、隔離版は既存の同期専用条件を維持する。
5. 目録最大12 MiB、65,536ページ、1ページ65,536行、通常4 MiB、大きい単一行は最大128 MiB。短い格納形式はzlibを厳密に展開し余りも拒否する。復元先の空きは論理量の3倍と256 MiB、さらに12 GiBの保全分を検査。ページは同じキー順と長さで再読込し、進捗カウンターだけからスキップしない。manifestの採択は管理DB、鍵、署名・曝露journal、安全停止の移植を認めない。
6. HTTPSは末尾がスラッシュの正規URLで、認証情報、query、fragment、redirect、proxyを使わない。ローカルで見つからないページをSHA256名で直列にGETする。接続10秒、応答全体90秒の上限。既知の長さの200応答だけを読み、展開後に検証。転送失敗・不正長・不正圧縮・digest不一致は次の取得先へ進み、期限切れと容量不足は取込を保留する。TLSを採択の根拠に使わない。各ページは読込とbatchに先立ちメモリを予約。同期書込み後にDBを閉じ、再度開いて全ページを照合する。通常の起動検査、世代切替の同期保存を経て旧世代を回収する。
7. 失敗時は元の選択世代と原journalを保全。欠落ページの補充、別mirror、容量回復、期限切れなら独立した再採択を経て再起動。旧世代のledger tipと確認済み祖先を延長しない場合や旧証明書が失われる場合は置換不可。前身そのものが選択先端かつ配信用Pruning Pointで、IBDを完了し、まだ発効前であるDBは原契約・元資料・仮想差分・配信用UTXOを再照合してから切り替える。発効済みの公開記録が消失した場合には適用しない。その他の発効前DBの更新は通常再生を使う。発効前からの受理履歴が欠けた世代は使用できない。

## 容量と再開

最小GC2のPrunedはローカルの既定予算として既存推奨の30,000,000,000 Bを使う。`--storage-cap-bytes` の明示指定が優先し、Archivalと他の契約の既定は維持する。カテゴリ別の枠は既存の `--storage-category-budget` を使う。DBを構成する前に予算を設定し、既存の上限制御と同様に削除済みブロックのRPC専用EVM索引を回収対象とする。実行履歴や未決資料の削除を早めない。この値は必要量の実測ではなく、容量不足で保留する可能性がある。

監査元DB、署名journal、元資料、目録、ローカルmirrorは世代管理先から分離する。v3復元ではDB初期化と別のverified resyncを併用しない。保全対象が世代内にある場合は回収前に停止する。

復元の上限は展開後の `maxBytes` とstaging枠の双方から決まる。中断済みのstagingは予約前に分類し直し、管理台帳では実測と予約の大きい方を計上。物理空きは既に割り当てた量を除いた残りと12 GiBの保全分を確認し、再開の作業用に最低256 MiBを残す。30秒以上経過した取得中の検査、DB再開時、確定前に再計測する。OSのハードクォータとは別の処理で、履歴を際限なく取り込めるとは仮定しない。安全に削除できない場合は空きを確保するまで保留する。

## 回帰と統合検証

担当分離によりここでは起動・型検査・試験実行を行わない。実証担当は同一の固定候補・featuresで `kaspa-consensus-core` の `portable_import_is_distinct` と `public_recovery_capability`、`kaspad` の `inventory_modes_never_downgrade`、`kaspa-consensus` の `gc2_bootstrap`、`gc2_recovery`、`utxo_index_padding`、`gc2_replay`、`moe3_maturity_restore`、`misaka-cli` の `gc2_sync_hold` を回帰対象に含める。`kaspad` の `pruned_minimal_budget`、`kaspa-consensus` の `resumed_pages_are_charged_once` も確認し、各filterの該当件数と終了コードを残す。

隔離会期は[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を毎回台帳化し、以下を関連行の追加手順とする。未実施・失敗・部分・前提不足は理由と再開条件を記録し、別会期の実績を合算しない。

- Archivalの同一profileで未決Court・資料要求・期限、旧契約と新Claim、交代中の独立回、未解放担保、未決済報酬、注文とPOSITION、MDC-24の発行IDを記録する。配信用Pruning Pointと選択先端は別に記録する。
- 空のPruned DB、前身IBD完了直後の停止DB、停止中の旧GC2 DBをそれぞれ同じ採択世代から起動する。2ページ目を欠落させ、先頭を取込後に中断。再開時は先頭ページの供給を止め、第1mirrorの不良ページを第2mirrorで補完する。HTTPS専用でも同様に再開し、redirect、長さ不明、応答中断、期限切れは未検証のまま書かれないことを確認する。世代切替直前・直後にも中断し、未検証世代への参照や二重回収がないことを確認する。
- block、schedule、元journal、資料、認証index、UTXO、圧縮長と末尾、旧証明書、祖先を一つずつ不一致にする。期限の直前・一致・直後、ディスク不足と回復を検査する。起動失敗ならactive不変、起動後の保留なら外部確定停止と再開条件を確認する。
- RPC `getPalwFenceSchedule` の `view=gc2-sync-v1`、空の `key` と `misaka palw gc2-sync --json` を比較する。採択root、原時刻・失効時刻、ページ数、必要Original/EXEC組数、import epoch、UTXOとanticone、公開世代、保留理由を照合。起動中のページ進捗はログで確認する。公開世代の観測だけで同期完了や外部確定を判定しない。
- 通常の後続ブロック、署名済みの元資料、TicketとWork、複数GC周期、共有資料の最終参照、適時申立、期限後の解放、選択替えと戻し、再起動を通す。各点で実効順序・状態root・認証index・confirmed head・会計とMuHash・未決責任・約定・決済の一致を確認。原署名と乱数曝露のjournalが巻き戻らないこと、ローカルの安全停止が維持されることを照合。論理量、実使用量、RAM、I/O、WALと一時領域のピークを別々に記録する。

## 現在の資料保持と容量の観測

- `misaka palw gc2-materials --json` は `getPalwFenceSchedule` の `gc2-materials-v1` を空キーで開始する。続きは応答の `next` を `--cursor` またはRPCの `key` に渡す。1回の走査は64行以下。期限を過ぎた行を読み飛ばすため、空配列でも `next` があれば継続する。選択先端が変わったら最初から読む。
- 各ClaimのOriginal、EXEC、保持義務、本文のbytesとowner数、元の期限、Fastの起点と未決、旧P2のTRACE時計を確認する。期限はDAAとmsを分ける。未決の場合は時刻だけで解放しない。本文のメタデータが存在しても供給者の応答は不明で、`providerAvailability=notProbed` とする。旧契約でnativeコピーを要求していない場合は署名時の原本文を照合する。
- `gc2-sync-v1` のmemoryはプロセスの予約量。storageは設定済みの容量管理の直近の観測値。計測不能とゼロを区別し、停止中は `storageHold` を確認する。実RSS・物理IOのピークは別途計測する。
- 回帰は `shared_source_count_covers_live_owners`、`shared_qf1_source_survives_cold_restore`、`material_cursor_never_crosses`、`gc2_material_pages_can_be_empty` を含める。同一EXECを複数Claimから参照し、一方の終了、再起動、解放のundoとredo後の所有数を比較する。過少なowner、署名時の上限超過、別枝のcursorは拒否する。終端済みで物理GC待ちの余分な参照は自動減算しない。

## 設計・回帰・レビューの記録

gpt-6.3-astra。公開可能な抽象契約を使いプレビューと送信SHA256を照合。実装案と回帰案を並行依頼し、レビューは別履歴。全件完答。出力は推論を含む。主担当が期限・世代順序、再開時の再読込、旧証明書と祖先、起動前後の照合を実装。回答の自動実行なし。独立監査は未実施。

| 工程 | 強度 | 送信SHA256 | 入力 | 出力 | うち推論 |
|---|---|---|---:|---:|---:|
| implement | xhigh | bf633f1b0ace3a1b5774bd90ef37efca86d686955dd8b2950c53f3c702ebe055 | 114 | 23359 | 14274 |
| tests | high | 7ccd6f342fa41dfe0f0a0844c7adb5160633f55913fc01f2f09771654b96f459 | 111 | 5809 | 2102 |
| review | high | 4bb2c6d71a2c5b3d0fabffbcb9d6b683a3222b89b682de2a6f39a5a8c097a3ea | 230 | 8624 | 409 |
| review（HTTPSの別履歴） | high | 3f852178c817d404af19dcfbf7708ed27eaaac2e9cc1705aae12d12a1931835a | 230 | 1245 | 212 |

追加レビューで受信長、圧縮終端、URLの範囲、再開と容量競合を点検。主担当が取得先の検査、連結ストリームと長さ境界の回帰、メモリ予約、実DB再読込を追加。実際のHTTPS転送、電源断、応答上限の実測は未実施。

## journalと回収領域の分離

GC2起動時にはDBと同一ネットワークの `storage-tmp` の外に、監査入力・baseline・原資料、稼働中のPanel、TB1登録・保持・待機、Court、provider、償還、capture、host ledgerを置く。v3ではmanifest・ローカルmirrorも対象。回収領域の内側から外側に向くリンクも失うため、パスの途中で重なれば起動を拒否する。管理者が検査後にパスを差し替えないローカル環境を前提とする。署名・曝露履歴は世代の転送・undoで置換しない。回帰 `missing_custody_and_aliases_cannot_enter_spill_or_generations` と、通常起動時に回収対象を指定した場合にDBを変更せず拒否することを照合する。

### 長い証明書履歴

`cold_certificate_route_retries_only_advancing_same_generation` で世代変更、停滞、後退、期限切れ、欠落と不整合を区別する。統合時は履歴の1回の読取上限よりも遠いOriginalと承認先を持つ証明書を複数行用意。後続行の距離を短くし、先頭行の進捗が引き継がれないことを確認。旧契約の有償解放先は独立した区間で再検証する。長い区間の途中で資料を遮断した場合は起動保留、復旧後は認証index・両head・市場公開状態がArchivalと一致すること。

### 切替直後の中断と失効

旧世代があれば切替と同じ同期batchで `RETIRING` に旧世代番号・新世代番号・採択digestを記録。削除後に親dirを同期し、管理行と回収印を同時に消す。途中停止した場合は、新たな独立採択の下で現役DBの公開状態・安全停止・世代所有・回収印を再照合する。失効した採択での起動や三つ目のDB作成を経ずに、既に回収許可を記録した一世代だけを回収する。回帰 `retirement_requires_the_previous_key_and_exact_verified_publication` と `recovery_intent_survives_restart_and_cannot_use_ordinary_commit` に加え、切替直後・物理削除途中・削除後かつ管理行削除前の各点で停止し、旧採択失効後に有効な新採択で再開する。現役DB欠落、別のdigest、存続するreader、異常な管理行の場合は削除不可。

### 証明書の受理と公開の間で停止した場合

新規のリレー証明書と選択枝で初めて得た証明書に限り、元フレームと同じbatchで未公開印を付ける。既存の同一証明書の別carrierでは追加しない。公開印のない旧履歴は全件を照合し、不一致を自動修復しない。未公開印を含む候補は書出し・新規取込とも拒否。既にVERIFIEDのローカルDBの再起動だけ、全証明書を再認証したうえで前回公開分のindex、両head、市場公開を別に照合する。

通常workerはbody tipsが同じでも未公開印があれば再評価する。フレームを削除せず、確認したprofileの未公開印だけを仮想状態の公開batchで消す。未公開中は参加・外部決済を保留する。履歴取得用IBDはcheckpointの検査を維持する。RPC/CLIの `creditPublicationPending`、`phase=publicationHold`、`resume=awaitVerifiedCreditPublication` を確認する。期限切れ・容量不足・取得中は対応する状態を優先する。

回帰 `pending_observations_leave_only_with_their_publication_batch`、`gc2_sync_hold_never_renders_as_published`。リレーと選択枝の両方で、受理batch直後と仮想公開直後に停止する。新しいblockを与えず再開し、公開前の旧index、新index、署名の可否、異なるprofile・元証明書の残存、重複受理、別枝の一回性を照合。欠落・不正証明書や安全停止を未公開扱いで回避できないこと。

### 旧契約の資料

時計付きのWinnerはCLOCKSとSOURCE_CLOSEが揃い、元の資料と未決義務が復元できること。両行のない旧契約では受理済みOriginalからEXECを読み、元登録、Claim、参照先、本文と署名を照合する。GC2又は署名済みの有償時計を持つ仕事の情報欠落をこの分岐で補わない。必要な旧本文がないときは保留。RPCの `execLocator=originalBody` は参照が原本文にあり、メタデータだけではEXECを表示できないことを表す。未決資料の取得可否は元の責任で判定し、再取得によって申立期限や署名条件を変更しない。回帰 `legacy_close_cannot_replace_a_funded_clock_or_another_claim` と旧登録の両本文欠落、別Claimの本文、期限内受理した未決要求の継続を確認する。

### 追加のGPT API照合

gpt-6.3-astra、high。送信前のプレビューを照合した抽象契約を別履歴に並行送信し、両件とも完答。出力は推論を含む。

| 工程 | 送信SHA256 | 入力 | 出力 | うち推論 |
|---|---|---:|---:|---:|
| review | 188f8cba7058cee384a77f04cd6e8c8b2e7f3974dbc6d736fb1d29cddb058390 | 194 | 1801 | 321 |
| rfc | b6b45e4460eecf8f99e0a1dc37ca0312c8fc2f571682eb98a3ef689fa15a4ada | 150 | 1897 | 316 |

未公開印と読者の競合、同数置換、世代の混在、範囲削除を指摘。主担当は追記時の同一IDの扱い、空値の存在検査・profile範囲の境界と旧公開rootの再構成を確認。結果の利用までの競合は別途確認する。保存方式の比較から、再読が必要な原履歴を削除する方式を除外した。低速層への履歴移動や提案例の容量値は未採用。独立監査・実証の代用にしない。

### 同じtipでの公開競合

`gc2_external_read_rejects_same_tip_credit_republication`。POSITION、決済、確定を要する常駐観測で読取の間に新規証明書を保存し、同じtipで仮想状態を再公開する。旧残高に新しい決済許可を付けない。未公開印の削除batchとメモリ上の公開の間、証明書の排他区間に入れないとき、読取前後のインスタンス又は公開世代が異なるときは再試行する。署名参加の判定では現在のインスタンスを再照合し、IBD用の起点検査とは区別する。観測は返答時点までの検査であり、将来の支出や署名を許可するものではない。

### 取込I/Oと実際の取得元

`adoption.recovery.ioBytesPerSecond` はローカル運用の正の整数。省略時は64 MiB/s。合意値・実測値ではない。逐次転送の1ページ分だけ先行を許し、ローカルの本文読込・HTTPS試行は失敗分も展開後の最大長で計上し、DBへの論理書込みを別に計上する。途中再開・再open検査でもページ走査の速度を制限する。待機時は250 ms以内ごとに期限と空きを再確認。RocksDB内部のWAL・compaction、OSの先読み、ヘッダーや会計履歴の検査は物理I/O実測で別に扱う。

`gc2-sync-v1` と `misaka palw gc2-sync` で `checkpoint.transferThisProcess` を確認。今回の取込がない既存世代の通常再起動はnull。再読込済みページ、ローカルとHTTPSからの新規ページの和を目録数と比較する。取得を試みた回数と新規の論理書込量を別に記録する。回帰 `transfer_rate_rounds_up_and_expiry_cancels_waiting`、`missing_second_page_resumes_from_another_mirror_after_reopen` で待機中の失効・破損mirrorの試行分・再利用分の区別を確認する。

### 長い分岐の履歴再生

`long_history_replays_in_order_without_allocating_a_path`、`archived_fork_replays_only_the_two_suffixes_in_contract_order`、`archived_redo_rechecks_the_join_and_each_parent`、`short_history_slice_is_distinct_from_absent_or_corrupt_inputs`。単回読取を超える受理履歴と支払い履歴を含め、再起動と次回の通常解決で同じcredit rootを確認する。巻戻しは1辺単位、反対枝は中点を再読込して順に再適用し、追加の経路記憶は深さの対数に抑える。長い分岐では読込が増えるため、両ノードでI/Oと所要時間も記録する。欠落・期限切れ・世代切替で未完成状態が外部に出ないことを検査する。

### 旧契約の再取得と保持

- 旧時計のないOriginalは、選択状態のreceiptと受理済みヘッダーから照合する。新規に取り込むOriginalのヘッダーも失われている場合は、別の認証済み履歴が必要。EXECは照合済みOriginalの参照からだけ取得し、同じClaim、署名済み登録、時計のない契約であることを再検査する。両方の取引、EVM payload、供給側の通常履歴と補助保存からの配信を確認する。古い債務・期限は元の状態を参照する。
- 旧契約の本文はDBのprefix 68にハッシュ単位で保存する。上限は旧4,096件分のOriginalと個別EXECに相当する8,192行、キー込み30,000,000,000 B、単一行はキーとフレームを含め128 MiB。全体の容量管理は別途適用する。いずれもローカル制限。上限時は保持中の本文を捨てず再試行する。配信用Pruning Pointと選択先端を再検査し、どちらにも旧契約の保持義務がない行だけを回収する。本文は通常ブロックの存在、UTXO検証済み、credit、一回性の根拠にはしない。
- `gc2-materials-v1` の `execLocator=originalBody` では照合可能なときだけ `exec` が入る。`legacyMissingSources` はこの時点で必要な本文または付随payloadが不足するハッシュ。Originalを入手後に初めて判明したEXECは、同じページを再読込して取得する。実際に旧契約を再検査するのは1 RPCにつき最大1組。時計付き契約のextentは既存のnativeメタデータを表示する。
- 回帰は `legacy_sources_reopen_deduplicate_and_require_the_last_owner_to_release`、`legacy_limits_are_checked_before_allocation`、`retained_court_rejects_stale_id_before_using_the_committed_body`、`court_sweep_rechecks_the_ledger_and_served_generation_after_yield`、`legacy_material_page_reports_only_the_bound_source_pair`。既存の `relay_material_pair` で再open直後の保存、テストDBに限った欠落注入、同じ先端での供給元交代、再編前後のrootとUTXOを照合する。追加でOriginal保存後・EXEC保存前に中断、同一EXECを共有する片方だけの満期、未決反証、誤った仲間のEXEC、EVM欠落、同期書込失敗、取込世代交代を個別に確認する。

GPT APIの追加reviewはgpt-6.3-astra、high、送信プレビュー照合済み、SHA256 `4d949592e45a2210ad2b523b492b17f0382e10e0723d98733425fd1420a78350`、入力212、出力4,389（うち推論119）、完答。公開可能な抽象契約のみ。初回プレビューは説明文中の禁止語でローカル拒否、送信なし。保持義務の変化、同期書込境界、共有参照と再開を指摘。手元でロック再取得時の再検査と回帰を追加した。障害注入、実機、独立監査は未実施。

### 資料同期保留と再開

GC2の通常起動では既存DBのCourt資料を先頭から照合する。取込epoch変更、再取得中の切断、照合失敗で外部確定・署名参加を保留する。通常IBDは不足資料を取得できる。最新の選択先端、仮想世代、取込epochが同じ走査で先頭から連続するページを照合し終えるまで、別の末尾ページだけでは解除しない。GC2で取得を待つ応答は1件ずつとし、書込前に再度採択条件と容量を確認する。期限内の履歴読取保留は再照合し、採択期限切れは独立に新しく採択した入力での再起動を要する。

`gc2-sync-v1` の `materialRecovery` は直近走査のepoch、先端、完了ページ数、現在のページの不足数、最初のClaimと資料、理由を返す。保留時の `phase=materialHold`、`resume=recheckSelectedCourtSources` とCLIを照合する。全件の不足数や第三者の応答状況を示す値ではない。

回帰は `material_hold_requires_an_unbroken_scan_and_exact_cursor`、`inventory_fault_survives_an_unrelated_successful_suffix`、`retry_unstable_failed_and_changed_imports_on_the_same_peer`、`gc2_sync_hold_never_renders_as_published`。同じepochの再欠落、EVM payload不一致、別peerでの続行、途中の世代交代、期限境界を組み合わせ、外部確定不可とIBDの継続を別々に記録する。

### EVM実行状態の再照合

v3切替前およびVERIFIED再起動時に、選択台帳先端・配信用Pruning PointのL1ヘッダー、EVM実行ヘッダー、実行器で再計算した状態rootを照合する。各点がEVM発効前なら対象外。発効後は対応featureを必須とする。通常snapshotとその点を指すflat状態が同居する場合は両方を照合。どちらも無ければ既存checkpoint、差分、コードから再構築する。新規切替では選択Court資料確認の完了も必須。既に切り替えた世代の資料欠落には通常IBDの保留・補充を維持する。

運用上の暫定資源設定は、EVM検査の同時読出し用に384 MiB、入力の計上上限は方式ごとに256 MiB、1 MiB刻みで12倍の再構築用メモリをプロセス予算から確保する。上限時は世代を公開しない。実際のピークは未計測。新しい合意値ではない。

実証担当はEVM有効構成で `executable_state_is_checked_even_with_a_valid_execution_header` と `decoded_state_and_replay_share_a_checked_limit` を実行。先端と配信点の差、206あり・退役、flat行の欠落、コード欠落、差分混入、誤root、メモリ不足と回復、非対応featureの起動拒否を確認し、失敗時の旧世代維持を検査する。TB1転送の設定ファイル、両exchange、workerのルートをそれぞれDB・spill下に置く負例も確認する。

### PublicPrefixの回収と本文の境界

旧PublicPrefixの公開用移動記録は `palw_prefix_history_request_check_v1` が元seedと受付時計で利用可否を決める。GC2の剪定あり・日数指定なしで、通常の物理保持点が止まっていても、元期限が配信点DAAより小さい行を最大64件ずつ回収する。配信点がGC2発効後で確認済み先端の祖先、確認済み先端と採択起点が選択台帳の祖先であることを通常の認証indexで検査する。転送中・未公開観測・期限切れ・検査不能・世代変更ではこの追加回収をしない。索引だけでは削除できない。各行を再認証してから同一batchで本文と期限索引を除く。旧Court本体、元責任、署名・曝露journal、受理本文、差分、認証indexはこの処理で削除しない。

RPC/CLIの `retention` は、物理本文の目標・完了点、回収中か、配信点に遅れているか、起点、SSTの論理量と推定compaction待ちを表示する。SST値を実ディスク使用量とみなさない。実効順序、EXEC、受理履歴、元状態を読み直すGC2の物理保持下限は引き続き前身側。長期運転で上限に到達し得る。認証入力を保ったままこの下限を前進させる処理は未完了。

回帰は `confirmed_prefix_probe_is_read_only_across_multiple_collection_pages`、`prefix_expiry_cannot_cross_import_or_publication_at_the_same_point`、`restored_prefix_gc_rejects_a_shortened_index_and_substituted_row_before_staging_any_delete` とCLI保留検査。少なくとも3回の回収、期限同値、取得中の枝変更、確認済み区間外、日数指定、配信点欠損を区別し、前後のcredit、未決受付、保持資料と会計の一致を実測する。EVMのGenesisは既存実行器と同じ実行前の起点として扱う。

### 保持先が使う解放判定

GC2発効後の資料解放には通常のDAG確定条件に加え、同一世代の認証indexで確定点→確認済み先端→選択台帳先端を照合する。確定ヘッダーが確約する受理済みSecurityParentの状態を復元し、その親の時計と状態rootを復旧・未使用・申立・応答確認に使う。別の親や最新の時計で代用しない。共有キャッシュと個別seedの回収候補では配信点を同じ確認済み履歴と照合する。Courtのarchive-release RPCは読取前後で同じConsensusと公開世代を要求する。保留時に保存義務を短縮しない。

`finalized_material_needs_both_authenticated_segments`、`gc2_external_read_rejects_same_tip_credit_republication` に加え、通常の親とSecurityParentが異なる履歴、未決の補充、同一先端での再公開、親時計が期限と同じ場合、別契約との共有、ACK直前の再起動、無関係な認証待ちが連続する状態で回収停止と再開を検査する。

GPT API review（gpt-6.3-astra、high）送信SHA256 `6a10b99d5895ff8fc7d09e1d0102d92879af80ff2af1f1ce7b3a85269d97444b`、入力248、出力3,236（うち推論389）、完答。初回プレビューは一般説明中の禁止語で拒否され送信なし。再プレビューで抽象契約のみを照合。主な指摘は先端同一時の枝変更、補充との競合、元期限と変更契約、回収停止の長期化。手元で同一世代・確定親・確認済み祖先・RPCの再照合を追加した。独立監査と回収性能の実測は未実施。

### 時計付き旧契約の補助本文

時計付きの旧契約で通常本文もnativeコピーも無い場合、従来のメモリ内補充をprefix 68の補助保存に統合した。通常ブロックやnative内に残っている本文は重ねて保存しない。元の受付・EXEC参照・ヘッダーと取引の同一性・保持期限・各本文の署名済み上限を検査し、付属payloadと補助本文を同じ同期batchで保存する。再起動後の入庫時は元の課金方法（native推定と実エンコードの大きい方）を実データから再集計する。過去契約との共有本文も一度だけ数え、補助在庫全体を時計付き契約の新規補充時の上限に含めるため、混在時に取得を保留する場合がある。GC2の必須native extentをこの保存で代用しない。

`reopened_source_stock_counts_shared_preimages_and_rejects_partial_payload_write` を含める。Originalの受信後に実DBを再openし、再取得なしで同じ取引を読み、EXEC・payload欠損だけを補充する。別の取得先、上限一致と超過、payloadと本文の一括失敗、片方の世代だけ期限到達、最終参照解放、欠損したGC2 extentを検査する。

### cold open中の中断

転送中のPENDINGでは、一致する先頭ページの続きだけを受け取る。同期書込み後にDBを閉じ、再open後の全件・状態照合に通った時点で、管理DBに同じ世代番号とpinのCHECKINGを同期記録する。通常の初期化や既存の移行処理が行を変えてから切替前に中断した場合は、この未公開世代に限り修復する。全既存キーを検査し、差異のあるページ以降は採択済み内容を取得し直して範囲削除と復元を同一batchにする。ローカル安全停止や非対象キーがあれば保留。再度全件と各rootを検査し、切替と同時に両マーカーを消す。CHECKINGを根拠に検証を省略しない。

回帰は `recovery_intent_survives_restart_and_cannot_use_ordinary_commit` と `missing_second_page_resumes_from_another_mirror_after_reopen`。切替前の中断点を管理DB記録前後、既存移行後、修復中、再照合後で変え、pin違い・末尾余剰・不明キー・取得先欠損・部分復旧で現行世代が変わらず、再開後の全件が採択目録と一致することを確認する。

### 補充と世代変更の競合

`epoch_zero_and_changed_inventory_cannot_cache_a_missing_page_as_complete` と `retry_unstable_failed_and_changed_imports_on_the_same_peer` を含める。genesisの照合と未接続stagingを分け、同一tip・異なる世代で資料読出しを中断して materialHold / inventoryChanged、末尾のみの再確認では保留継続、同じ接続で先頭から走査後に解除を確認する。単件のcold補充でローカル容量拒否を要求前・応答消費後に入れる。通常IBDが引き続き動き、保留中の外部確定が止まり、容量回復後に再試行すること。通信タイムアウトや不正本文と区別する。

### Original / EXECの実読込と保留

時計付きの必須資料も、メタデータの存在だけで取得済みとしない。選択状態のnative分割本文（必須時）、旧契約用の補助本文または通常DBの元本文、取引ID・取引root・ヘッダー・署名時の容量、別保存のEVM payloadを照合する。共有するEXECはIBDの同一ページ内で読込結果を再利用し、容量は各契約で再判定する。RPCは同時1読者、1回に必須の1組まで、続きは next を使う。時計付き必須行の originalRead / execRead は available、bodyMissing、payloadMissing、nativeExtentMissing のいずれか。最後は採択状態の復元が必要で、通常本文の受信で置換しない。旧契約の legacyMissingSources は従来どおり。リモートのTRACE提供可否は別で providerAvailability は notProbed。

`shared_source_reads_recheck_each_owner_and_distinguish_native_loss`、`material_observation_can_reopen_a_hold_without_resetting_active_refill`、`clocked_material_page_requires_both_local_reads_and_matching_hold` を実行対象に含める。必須本文、分割片、payloadを個別に欠落・変更し、ヘッダーだけ、異なるサイズ上限の共有EXEC、別Claimの末尾ページ、再取得中のRPC反復を照合。RPCでの欠損発見後も外部確定は全走査まで保留し、観測のみで解除しない。

### 転送DBの同一性と世代の破棄

新規PENDINGは世代番号と採択pinを記録する。最初の書込み前に空DBを確認し、RocksDBの識別子を含むPENDINGを同期保存する。再開・再open・CHECKING・切替でも同じ識別子を照合する。DB識別子はローカル取り違えの検出用で、信用起点には使わない。識別子未記録で既に行がある場合、所有権不明として保留する。転送先の圧縮前の再走査は採択時の総量、移行修復時は世代予約枠まで。非対象キーの混入時は修復書込み前に保留する。

異なる採択に切替えるときは未公開の転送先に限定し、識別子・安全停止・退避名の衝突を照合してから管理DBへ同一PENDINGのDISCARDを同期記録する。専用名へ移動し親を同期してから削除し、再び親を同期後に管理DBから外す。途中で停止してもDISCARD一致時のみ退避済みの削除を継続し、古いDBを転送先として再使用しない。現行世代や署名journalを対象にしない。管理DBと管理領域は他プロセスの無断変更を受けないことが前提。

回帰に `recovery_binds_only_an_empty_copy_and_rechecks_database_identity`、`abandoned_generation_requires_a_durable_owner_even_after_partial_removal`、`interrupted_migration_repair_preserves_prefix_descendants_and_clears_only_portable_gaps` を含める。DB取替え、承認記録失敗、退避先衝突、退避中断、接頭辞が同じキー、余剰最終ページ、途中の取得先欠損で再openを照合。

GPT API review（gpt-6.3-astra high）送信SHA256 `a20adc06685221462d4176bab7f567ddd07a22a19ba4c2ea1cefc00682441707`、入力250、出力7,103（うち推論603）、完答。公開可能な抽象手順のみ。境界・余剰行・古いマーカー・再走査上限・同期順序の指摘に対し、手元で識別子の結合と上限を実装し、中断と範囲境界の回帰を追加。独立監査、実DBでの実測、障害試験は未実施。

### 同一import内での選択枝の巻戻し

GC2の仮想公開は直近で外した枝がある世代番号を同じローカル公開に載せる。永続化された合意データは変えない。資料走査の完了がこの番号より古いときは materialHold / selectedChainChanged にして、通常のIBD補充で選択状態を再走査する。再起動時は毎回再走査。RPCの欠損通知より前に読んだ最終ページで通知を取り消せない。取得時にはepoch・指定された先端・直近の巻戻しを取得前後に再照合し、枝が変わった応答から完了判定しない。通常の追加だけで既存の全履歴を毎回再取得しない。走査を完了する前に次々に世代が進む場合の追随性は未実測。

`gc2_lkg_and_cache_publish_only_after_the_exact_batch_commit`、`detached_publication_invalidates_prior_material_checks_even_when_returning_to_the_same_tip`、`same_import_reorg_and_inflight_read_never_discharge_a_new_gap`。公開前のbatch破棄、A→B→A、新枝にだけ必要な資料、旧応答の遅延、RPC欠損と最終ページの競合を再現する。外部履行済みprefixを巻き戻す場合は既存の市場安全停止を維持する。

GPT API tests（gpt-6.3-astra high）送信SHA256 `308d30187cdb1ed329b9dd69cfda2e0986bdf1c1dc1b27bc919f68968c6f2170`、入力203、出力20,773（うち推論6,500）、完答。抽象試験案から同一epoch再編・取得中の枝変更・RPCと補充の競合を採用し、既存の公開と資料管理に合わせて手元でコードを作成。APIの模擬実装は実行せず、実ノードでの再現・監査は未実施。

### 2台の公開状態を通常CLIで照合

同一会期の同じ選択先端と仮想DAAで、まずArchival接続の `misaka palw gc2-sync --json` を1 MiB以下の通常ファイルに保存する。次にPruned接続で `misaka palw gc2-sync --compare-archival archive.json --json`。両方の元JSON、観測時刻、バイナリ識別子と終了コードを記録する。双方が published で保留がなく、網・genesis・profile・先端・仮想DAA、secure/confirmed、認証index、実効順序・仮想状態の結合、PALW・UTXO・EVMの全項目が同じなら comparison.result が equal。異なる観測点は differentView、同じ観測点での差異は differentPublication と differentFields を返す。後二者と不完全・保留・同一役割は非ゼロ終了。並行する仮想親が異なる場合も差異となるので両台の時点を揃え直す。

ローカル世代番号・保持量・import回数を合意値として比較しない。比較ファイルは未認証の観測資料であり、採択・履歴認証・外部確定には使わない。単一断面の一致は全履歴・実際の供給可能性・全46項目の合格を意味しない。回帰は `compares_every_publication_commitment_independently_of_local_generation`、`refuses_unconfirmed_incomplete_and_same_role_observations`、`the_status_subcommands_parse`。

### 配信用UTXOの再開と保持中の親情報

通常のPruning Point更新と、既に検査済みのDBの再起動で同じ `advance_gc2_serving` を使う。選択indexの往復、各辺の実効親、消費する出力の全属性、作成先の衝突、各headerのUTXO commitmentを照合。方式変更時は新しい方式で実表を読み直す。差分と進捗は同じ同期バッチ。回収位置が変わらないGC周期でも資料参照とtipsを処理し、新しいproofの窓だけを理由に保持中の親情報を縮めない。物理境界を進められることの証明ではない。

- `serving_diff_reopens_at_the_exact_cursor_and_rehashes_mapping_transition`、`serving_index_rejects_a_detached_cursor_after_equal_length_reorg`、`serving_cache_after_an_aborted_batch_does_not_authorize_the_next_edge`、`gc2_sync_hold_never_renders_as_published` を検証対象に加える。
- 同一採択点から通常選択を進め、実効親がDAGの親と異なる例で、点の更新直後・差分の途中・UTXO完了後のPALW保存前に別々に停止。再起動後に `retention.servingUtxoAt` が `pruningPoint` と一致し、`servingSnapshotMissing` と `servingPending` がともにfalseになることを確認。配信準備と現在の合意状態の公開は別判定。世代変更、不完全なanticone、位置欠落、誤った差分・枝で回収を進めないこと。2周期以上の保持後に旧証明書の実効順序・EXECと配信用の各rootを再照合する。

### 書出しの識別情報と再取得カーソル

新設した目録の `exporter` には書出し側のパッケージ版、40桁commit、実行ファイルSHA256を必須とする。今回の実装途中に作られた未収録の候補は再作成が必要。前身v1/v2の監査文書・既存契約には変更なし。これは候補の生成環境の記録で、元DBを作った全バイナリの履歴、主体の認証や採択の根拠には使わない。照合時は固定候補の実バイナリ、作業差分、DB版、params・scheduleとも比較する。

書出しは停止DBを2回走査する。1回目で再検査した実hard linkだけを新規本文量から引く。非共有分は非圧縮で見積もり、目録枠と12 GiBの実空き下限を確認。2回目でページを再照合し、目録と出力先・親を同期する。ログの論理量とリンク量はファイルシステム上の実増分とは異なる。候補の出力中断時は旧世代を残し、未完了の出力先に上書きしない。外部保管先のバックアップ世代数は運用側で管理する。

`candidate_requires_complete_unambiguous_binary_metadata`、`failed_shared_extent_is_never_counted_as_free_or_reused`、`interrupted_refill_rechecks_the_missing_page_and_never_crosses_a_publication` を追加。通常IBDで2ページ目の欠損時に取得先を変え、同一import・tip・公開版に限り直前の完了ページから再開すること。既読範囲に対する欠損報告、再編、公開版の前進、プロセス再起動では旧カーソルを使用しない。部分走査だけで最終ページを取得しても保留を解除しない。

### 切替後に旧世代を回収する条件

VERIFIEDは同期済みの新DB識別子も保持する。再起動時は読み取り専用の事前確認と、通常openした実ハンドルで照合。RETIRINGには旧先端と証明書を読んだ旧DBの識別子も保存する。通常の不要ディレクトリ回収からこの処理を外し、旧世代は照合後に専用名へ移動、親同期、回収、親同期、管理行の同期削除の順で処理する。この識別子はローカルの取違え防止用で、認証rootやDB内容の検証に代用できない。同一DBの物理複製は同じ識別子を持ち得る。

`switched_generation_never_retires_a_replacement_or_uses_a_foreign_active_db` と既存のretirement・discard・管理DB再open回帰を実行する。新旧パスの別DBへの差替え、管理行とDB識別子の不一致、改名前・直後・途中削除・管理行削除前の停止を分け、別DBを削除せず合致する世代だけを回収すること。開発途中の短いVERIFIEDマーカーは所有者を推測せず保留する。この新設形式は既存の通常DB・前身の契約形式を変更しない。

### 外部確定を保留する境界

通常のETH canonical heads、POSITIONのsettled判定、注文の公開状態、外部lockの観測は前後で同じGC2公開版・採択期限・履歴・資料・未公開証明書を確認する。供給が止まった場合は確定タグを返さない。外部受領の書込みだけは再実行不能なので、通常の市場側検査とvirtual・証明書の固定に加え、直前に取込世代、UTXO、anticone、資料、容量、期限を確認し、その場で1回だけ呼ぶ。結果不明の場合は元の受領journalで照合する。同期用の本文取得に外部確定の完了を要求しない。

回帰は `confirmed_observation_is_discarded_on_stale_checkpoint_gap_or_generation_change` と `receipt_rechecks_age_and_materials_before_one_ambiguous_journal_write`。統合時は模擬journalに対し、検査中に期限到達・資料不足・証明書追加・同じ先端への再編を入れる。古い確定状態の出力と受領書込みがなく、正常時だけ1回呼ぶこと。実資金、公開署名、外部送金は使わない。

### 保存形式と配信用の支払い

既存DBはConsensusStorageの初期化前にV2とclass carriageの保存形式を両方検査する。版が異なるか不明で対象行が残る場合は、起動時の再索引より先に保留し、旧版readerでの復元と検査済み移行を必要とする。旧契約を同じ保存形式で読む経路は維持。新設の目録は `stateSchema` と `classSchema` も採択対象とし、候補書出し・復元時に物理DB側の整合を検査する。

通常のGC2で配信用状態を保存した後、削除前と中断復帰時にその点のnative状態を新しいcacheから読み、受付時契約、担保、未決Court、独立回、報酬、実際のcoinbaseと支払順序を照合する。配信点より後に支出済みの出力を現在のUTXO表には要求しない。先端の仮想承認と支払diffは別に従来の選択状態で検査する。

- `incompatible_snapshot_delta_legacy_answer_or_class_is_preserved_before_initialization` で不明な版・旧回答と同一prefixの版行・宣言を検査。別DBでV2版とclass版を個別に変え、拒否の前後で全関連行が変化せず互換版に戻せることを確認する。
- `served_payout_uses_its_own_body_before_and_after_delta_collection` と `payout_restore_checks_installed_acceptance_even_at_a_pruned_checkpoint` を組にする。配信点と異なる先端、履歴の移動、本文欠落、重複した仮想承認、同じ支払いを異なる子のDAAで再受理するreorgを別々に照合する。

### Court保管庫の解放再確認と複製

常駐holderは保存前のrelease IDを渡す。CLIのGcManagedはその接続で読み直す。選択・確定双方で同じ解放とrollback floor、両目録の一致を計画・retirement・個別unlink・完了記録前に再照合する。旧Gcは同じgenesis、Claim、Originalと受賞ブロックの組を要求し、冷側を保持する。協調ロック下の再確認であり、ノードとファイルシステム間の原子的操作ではない。外部writerによる同時改変を許さない保管先を使う。Rustの単発応答によるcollect_json/collect_verifiedをcollect_with_releaseに変更し、gc_legacyにも再読込関数が必要。CLIの引数は維持。

- changed_release_after_inventory_or_partial_unlink_stops_until_reconfirmed と a_link_created_during_the_last_authority_read_pins_the_marked_copy で撤回・追加参照があれば残りを消さず、同じ解放でだけ再開する。legacy_archive_release_retains_exact_original_and_award_when_finality_advances と conflicting_backup_retains_source_and_restore_rebinds_the_panel_alias で旧契約を確認。
- existing_backup_is_rechecked_and_reused_without_replacing_inode で異なる実体の同一内容を再利用し、同一inodeと変更を拒否。初期長を超える入力を読まない。新規実体は長さに8192 Bを加え、組込予算があればPalwRetainedに予約して引継ぎ、単体CLIでは書込先の実空きを検査。実装上の余裕でありファイルシステムの物理割当保証ではない。保管庫ごとの全世代の外部容量は単体CLIで一元管理しない。

### 世代間の差分境界
候補の新規書出しはDBの先頭prefixごとにページを区切り、先行する種類の行の増減だけでは別の種類のページを作り直さない。復元時は採択した各ページの行数で区切り、従来の混在ページも元の長さ・件数・digestで再検証する。上限、キーの全順序、余分な行の拒否を維持。family_rotation_reuses_later_pages_and_reopens_old_mixed_inventories では2種類を1ページで読む場合、別々に書く場合、先頭側だけが変わる場合を照合する。同じ種類の中で後続ページが変わることはある。

### 候補の保存世代数
監査用exportのdestinationは、既存の専用親ディレクトリ直下に新しい名前を指定する。省略時は同じ親に最大2世代とし、ローカル方針の `export.maxGenerations` で1〜65535に変更できる。親の全サブディレクトリを数え、中断後にmanifestがないものも1世代とする。Unix上のローカル親ディレクトリで排他を取り、上限到達・競合・symlink・親の変更・65536件を超えるエントリがあれば新規作成を停止する。ディレクトリ排他を使えない環境で候補は作らない。親を跨ぐ総容量や外部コピーは運用側管理。既存の世代や中断資料を自動削除しない。保存責任と参照先を確認し同じ排他で別途世代を整理してから再試行する。

export_generation_limit_counts_interrupted_and_complete_siblings で、既存完成品と中断世代が揃ったときの拒否、上限値変更、ゼロ値と別名の拒否を照合する。実行担当は同じ親への同時書出しでも上限を超えず、元の目録とページが不変であることを確認する。

## 実行担当向け索引
[項目別判定](t13-rfc-implementation.md#t13-recovery-cases)を[回帰名・package・定義元](t13-gc2-regressions.md)に対応させた。未接続・未検証の項目を、過去の試験実績や異なる契約の結果から合格にしない。

### 通常IBDでのCourt本文の取得
gc2-sync-v1 の `materialTransfersThisInstance` に、現在のConsensusインスタンスでの要求開始数、進行中、取込を確認した回数、確認できず終了した回数を返す。最後に開始した1件だけimport epoch、tip、Claim、sourceと段階を記録する。CLIの通常表示とJSONに対応。送信中、応答待ち、受信本文の検査中、取込中を区別し、confirmedは進行中null、取込直後の範囲検査成功時true、中断時false。中断後にDB書込みが完了する場合もある。これは起動時のページ転送やproviderの外部TRACE保有、合意credit認証、全資料の再検査結果とは別の観測。再起動やインスタンス切替でリセットされる。

N74・N75に加え、通常IBDで応答待ち中に取得元を切断し、次の候補へ切替えて同じ不足資料を補充する。合計が進行中と両終了件数の和であること、再照合までは保留が続くこと、前の応答が新しい要求の表示を巻き戻さないことを確認する。

### 共有祖先の読込量と確認点
通常公開と再起動時に用いるgc2_credit_heads_v1で、同じインスタンス・profile・import・配信点・認証index rootの間に限り、検証済み祖先の重み合計を一時再利用する。正の重みを持つ地点へ入る直前の累積を、最後まで検証した候補総和から引く。合流点を一度だけ数え、未完了の総和は参照しない。合流後に勝出した候補は再利用なしで再走査して合計を照合し、元の深さと重み条件で確認点を導出する。max_observed_certificatesに件数を制限し、各行をメモリ予約する。予約不能なら再利用を捨て通常走査を続ける。元の受理リンクの削除権限は発生しない。

N76で逆順の候補、同点、しきい値ちょうど、片側未達、ゼロ重みの経由、枠0・1・2・6・8を照合。N77で未完了の合計、読取不能、桁あふれ、別索引を確認。実証では通常公開・再起動・枝替え後の両headとindex、親読取回数、最大メモリを記録する。

| GPT API工程 | 強度 | 送信SHA256 | 入力 | 出力 | うち推論 | 判定 |
|---|---|---|---:|---:|---:|---|
| review | high | fb48f4ca24b6a3779960cec25c79646b582aa6623e6c6976549057f53f9a257e | 276 | 2228 | 419 | 完答 |
| tests | high | 38ba03924e83f1f902a80115b8e349e5f544d9497f71ecf1e00ddcd21f919292 | 212 | 8209 | 2529 | 完答 |

別履歴で抽象的な親木の不変条件を照合。レビューの確定前の合計禁止、合流点の境界、確認点の独立導出を反映。回帰案の同点分岐を非負のUint512と実際の読込型に合わせ主担当が作成。出力の自動実行、独立監査、試験実行は行っていない。

### 長い履歴の再評価通知
認証祖先、証明書受理、履歴遷移と成熟の再読込で使用する内容を持たないReevaluateGc2通知は、通常のvirtual workerが受け取るまで最大1件。受信したbatchの処理前に次の通知を受け付ける。個別ブロック処理、終了通知、永続化済み観測とその再起動時の読込は従来どおり。N78で並行投入、未受信、切断と次回処理を確認する。長期停止DBからの起動時は通常worker開始前後の通知数、認証index、各head、進行再開を照合する。

### 追補41　ノード起動中の復元表示

v3目録を独立採択した再開先で、通常起動時に管理DBを所有するノードが consensus 直下の gc2-startup-v1.json に最終観測を保存する。管理DB・世代本体の外で一時ファイルと各4 KiB以下、工程変更時とページ処理時に最大毎秒1回更新する。ファイル欠落や書込不可でもDBの再開検査を変えない。取得試行は読取開始時、取得成功はDBへの同期書込完了時、再開分は既存行の再検査後に加算。起動ごとにattemptを分け、sequenceは同じattempt内だけで比較する。記録はクラッシュ後も残り得る。ノードの稼働、外部決済可否、信用起点、ページ再開位置をこの情報で判定しない。

実行担当は同一会期の全46行に次を追加する。通常と同じネットワーク・設定で `misaka palw gc2-sync --startup-dir <データディレクトリ>/consensus --manifest-sha256 <独立採択した目録のSHA256> --json` を使い、資料欠損、別ミラー再開、失効、容量停止、DB再open、切替と旧世代回収で保存値と実際のDB世代・目録を照合する。異なるpin・網・profile・壊れたJSONは拒否。RPC開始後は通常の `gc2-sync --json` と `gc2-materials --json` を取得し、同じチェックポイント、原期限、仮想状態、Pruned/Archivalの各rootを再照合する。N79–81と既存の missing_second_page_resumes_from_another_mirror_after_reopen に途中停止と再開時の件数を追加。実行未検証。

### 追補42　受理リンクの保存形式と保持下限

旧MSKGCL02と新MSKGCL03を同一DBキーで読める。後者は固定長の元行のdigest、親の実状態root、DAA・blue、元のleafだけを保存する。認証済みヘッダーとローカルprofileから展開し、元のversion・末尾ゼロを含む固定行のdigestを照合してから、従来の親・実効順・UTXO・受理内容の検査をすべて通す。圧縮済み入力単独で復元を許可しない。新規目録は maxLinkVersion=3 を明示。省略は従来の2のみ。旧バイナリへDBをそのまま戻さず、戻す場合は旧形式の別保全世代と独立journalを原条件で再照合する。

実行担当はN82–83・N66のほか、隔離46項目と同一会期に複数回のGC、取得・移行・再起動、起動中断、再編、同一ブロック再受理を重ねる。旧固定値、展開値、認証index、Pruned/Archivalの根と保護点を比較。異網、別profile、親差替、元ヘッダー欠落、未知版、別枝、容量停止を投入し、履歴照合失敗時に置換しないこと。gc2-sync の retention.acceptedLinkStorage は旧行変換のみを数える。SST、保留compaction、WAL、共有領域、使用量と実空きは別に測り、書換後の一時増加と複数周期後の物理回収を分ける。

### 追補43　履歴不足、取引と供給の再開

同一の隔離46項目会期でN84–100・R77–78を照合する。旧P2、時刻付きP2、Court確定の最小GC2を元の契約で読める履歴を使う。復元中と選択変更直前に署名本文の不足、逆引きの同数置換、重み違い、観測世代変更を別々に作り、不整合のある世代を公開しない。正しい別枝の認証だけが残る状態から再適用し、PrunedとArchivalでcredit、受賞、決済と各rootを比較。R78はprivate-integration-configの条件も照合する。

同一注文の部分約定、取消・置換、終端後の再起動、同一ブロック内の複数操作を含む再編で、FIFO・権限・手数料丸め・釣銭・POSITIONと未決資産を比較。旧契約の非記録項目は照合不能と記録する。資料は同一Claimのtrace-cacheで最初の供給者を途中切断し、別の供給者で残予算内に欠落分だけ埋める。取得中の枝変更、ACK保存直後の停止、別bond、別root、共有資料の再参照、GC中の再取得で原本、1回の精算、解放の停止条件を確認する。

### 追補44　UTXO差分と担保の照合

N101–109と同一会期の全46項目を照合。実行担当は起点、短縮1〜7段、8段目の完全値、方式変更、importと再編を挟み、各ブロックの全集計値、header、再走査したUTXO、会計、未決集合を比較する。新規短縮行と元deltaは同じbatch。書込み前後の停止、親・差分欠落、別枝、別方式、深さ異常、目録のmultisetDeltas欠落で不完全な世代を公開しないこと。旧完全行、複数周期のWAL・SST・一時領域、復元I/O、最大RAM、実空きを記録する。

原資別の拘束額、全lotの物理合計、予約と逆引き、審査期限、未決事件、Slash、旧複数担保と支払分割の総額を照合する。発効をまたぐ再編で発効前のmarkerを要求せず、発効後の重複・欠落やqueue差替えは保留。再編前後の選択UTXO、債務と受取権をArchivalと比較する。

### 追補45　保持本文と独立保全

同一会期の隔離46項目にN110–120を追加する。PrunedとArchivalで同じ元取引を使用し、同一時点の冷読込、warm cache、取引IDの射影、EXEC、課金対象bytesと各根を比較する。変換対象外の巨大行・圧縮不足・旧行も混在させる。GC中の世代変更、1回目のbatch直後のkill、別ブロックへの置換、短縮・余剰・途中破損、目録のpackedBodies不許可、容量保留を確認する。再開後に二重解放がなく、保持対象を取得できること。retention.retainedBodyStorageは同一プロセス内の旧行の変換件数と論理削減量に限る。新規書込み分と再起動以前の分を足さない。

署名前準備・開始直後・原本保存後・送信直前の各停止点を別に記録し、DBのみを巻き戻して再開する。署名済み原本と乱数曝露が元のままで、紛失・改変・相反入力・誤った世代は保留し、真正な同一原本だけを再送すること。初期化先、外部WAL、一時領域、旧outboxと暗号化受領の片系欠落も含める。独立したバックアップの真正性・新しさが不明なら復旧署名を停止する。すべて実行担当へ引継ぎ、公開署名を伴わない。

### 追補46　DB書込み版と以前の目録

新形式への初回起動前に、更新前の停止済みDBと管理情報を独立保全する。稼働中の原本は使わない。実行担当はN121–122とkaspa-consensusのpq_db_compatibilityで、v8・v9・v10の管理情報と既存世代、writer v11への同期前後の中断、読取専用DBでの失敗、未知版の拒否を確認。更新後の版番号を手で戻さない。旧バイナリへの復帰には更新前の保全世代を使い、署名・曝露原本は独立に最新のまま照合する。v10目録の再開、宣言のない短縮行、目録差替えと署名済み原本への影響も全46行の会期に記録する。N01–122・R01–78は200件の静的な参照先で、実施件数ではない。

<a id="recovery47"></a>
## 追補47の検証担当向け停止位置

[実装範囲と型](t13-gc2-recovery-47.md)に対応。実行前。ソース、lock、features、profile、実行物の識別子、網、採択目録、元時刻を記録。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を同一会期に用意し、各行に入口・発効条件・方法・証跡先と未達理由、再開条件を記す。初回Final、自然受賞、拘束・成熟、入金、再投資、無人後続Job、全体完成、公開再現の判定を分ける。

1. 移行用の停止済みfixtureにv8、v9、v10、v11を用意し、旧目録の完全行、新目録の混在行、形式誤表示、管理属性欠落を別にする。同期前後、取込中、検査後、公開前後、退役中に中断。旧版がv11再開を拒否し、管理情報と未決責任・署名原本を失わないこと。旧版へ戻す場合は更新前の停止バックアップを使い、最新の署名と曝露を巻き戻さない。
2. 空DBと長期停止DBで同じ採択点から開始。途中で取得先を変更。展開予約、DB空き、通信を個別に一時拒否し、同じ所有者で直前の同期済みページから進むこと。再検査はDBのsequenceが変わればやり直す。完全目録の必須行欠損、圧縮リンクの再構成不一致、期限切れ、別所有者では公開させない。起動記録、checkpoint.startupRetriesThisProcess、materialRecovery、phaseとresumeを記録する。
3. 読取予算Bに対し1、B−1、B、B+1、複数Bの距離と、追加件数0、1、制限なしを組合せる。Pruning起点直上、先端延長、DAGだけが交差する再編、同じ先端でepoch変更、欠落親の補充、5件巡回、再起動を挿入。retention.historyReaders と detached を採取。nullは未観測。全取り外し、追加の先頭、元root、支払額、承認子、UTXOを同じArchival履歴と比較する。
4. 未決Court、共有TRACE、担保、未決報酬、部分約定注文を残し複数GC周期を通す。受賞、決済、再投資の各境界でundo/redo。各周回のcompletedPassesThisInstance、論理削減、物理割当と空き、WAL、一時領域、RAM、読書量を採取。元期限かつ最終参照終了後だけ資料を解放する。署名・曝露記録、認証原本、未決債務を別途照合する。
5. 同じ選択点で上記の gc2-sync --compare-archival を実施。比較対象外の現物も照合し、報酬frontier、MOE3、FIFO、POSITION、MDC-24、lot、Court、予約・支払権、未決集合の差を残す。全46行の判定に別会期の結果を足さない。
6. N179–185に対応し、取込開始、位置更新、完了、Pruning起点と保持根の同期について、書込み前の拒否、WAL反映後の応答喪失、直後の再起動をそれぞれ注入する。既存の取込epochで安定印を欠く状態を旧DBと誤認しないこと。同期確認まで配信・削除を停止する。新しいブロックが来ない状態で読取予約を回復し、保存済み先端の再照合を確認する。支払状態が読めない時の未決行も確認する。
7. N186–190に対応し、1、999、1,000、1,001行と複数チャンクで受信・仮想コピー・預入索引再構築・状態とMuHashの同期を別々に中断する。保存済みの同一キーを再送しても受信前の累積値から一度だけ加算すること。途中でepoch変更、資料期限切れ、切断、PQ前身の再取得を挿入する。中断時の保存済み行を再検査し、同一セッションで一致部分を書き直さず次の行から再開すること。余分な行・中間行の欠損・金額差では完了印が立たず、容量再試行とpeerへの拒否通知がないこと。完了後はコールド再読とArchivalの同一選択点で全行、索引、残責任、状態、MuHashを比較する。

<a id="recovery48"></a>
## 追補48　復元時の保留と再開を確認する手順

2026-12-28　実装 `989d22156abaf58ca01b56173b25699b5ad53619`、境界修正 `733ca7ba7b2f0ff5365450c13c88fbcdb53f2e21`。[呼出元と返却型](t13-gc2-recovery-48.md)および[回帰索引](t13-gc2-regressions.md)のN197〜230を追補47の7手順に加える。ここでは実行していない。

実証担当は隔離会期の開始前に[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を1行ずつ新しい台帳に登録する。固定ソースと実行物、profileと発効境界、受付時契約、実装入口、前提、測定手順、期待値、証跡先を記録する。短時間、再開、中断の各会期にも適用。以下は各行で追加する復元観測で、元の合格条件をすべて維持する。中断・終了時に全行の実測と合否を照合し、未実施・部分・失敗・前提不足の理由と再開条件を残す。別会期の結果は合算しない。

| 台帳 | 追加する停止位置と照合 |
|---|---|
| A01〜A05 | 空DBと長期停止から同じ独立採択済み起点で開始。網・Genesis・目録pin・原時刻・承認が不一致なら既存DBを保全して停止。役務の元委任と独立回、担保・予約の原本を照合する |
| A06〜A13 | 提出前後と断線復帰で元の期限、実際の受理子、共有資料と役務の所有者を比較。6交代し第7世代の登録と次回準備まで追う。旧契約を含む復旧でも二重署名・二重支払がないことを確認する |
| B01〜B04 | 全7モデルの採択状態と全6有償モデルのJob、Original、Claim、G14、Finalを追跡。初回枠・通常枠・共用UTXOと複数workerの予約を異常終了の前後で比較する |
| B05〜B08 | 独立原資の並列Jobを維持し、BFT全席停止と通常・非常復旧競合、応答喪失後の再編を観測。再送前に最新の署名・曝露原本と一回性を照合する |
| B09〜B12 | 検証・公開要求・Court・PostFinalで未決責任を残す。契約ごとの定足数と原期限、認証・裁定、返金・回収を再照合し、資料不足による保留と破損を分ける |
| B13〜B15 | 下記の移行、復元、履歴、複数GC周期を実施。直列・並列の同条件の結果、資源使用量、Heartbeatと実時間の推論間隔を比較する |
| C01〜C04 | 初回Final、自然受賞、Ticket消費、報酬拘束、成熟、解放、UTXO決済を個別に判定。複数Workの合流で元の報酬frontier、配分、残高を最小単位で照合する |
| C05〜C07 | 再投資と後続Jobの無人受理を別々に追跡。B05とも分ける。支払前後に再編し同じ先端へ戻す。未成熟・未確認の資産を使わず、最大責任期間まで未決集合を保持する |
| D01〜D04 | 上場から連続板、注文・取消、部分約定、入出金、POSITIONの所有・予約と端数を照合。PALW同時負荷と4台の再編・IBD後で比較する |
| D05〜D08 | MDC-24、経済条件、混在台帳の鍵交代と旧履歴、Court配分は受付時の版・発効境界で分ける。旧債務と新規分の二重計上を防ぐ。未採択値は前提不足として残す |
| D09〜D11 | メタデータの期限と再編を含め各クライアントで表示・保留・再取得を確認。網ごとの設定差を記録。隔離での全体完成と公開網での再現を別判定とする |

1. **移行**　停止済みの専用fixtureを用い、v8〜10の更新前後で版以外の管理バイト列を比較する。v11の同期前後、切替応答喪失、旧ハンドルからの再試行、所有者違い、登録外の既存世代を含める。v10の省略は完全行のみでリンク2、差分なし、本文圧縮なし。v11は各形式の明示を確認。旧バイナリはv11を拒否すること。旧版に戻す場合は更新前の停止バックアップのみを使い、最新の署名・曝露journalは巻き戻さない。
2. **復元**　予約不足、ミラー中断と別ミラーからの再取得、完了後の必須行欠損を分離。`misaka palw gc2-sync --startup-dir <データディレクトリ>/consensus --manifest-sha256 <独立採択した目録のSHA256> --json` と起動ログを保存する。再開で同一の目録とページ境界、取込世代、UTXO、MuHash、認証index、最終確認済み世代を照合。未完の世代を公開しない。
3. **履歴**　親読取予算Lに対し距離1、L−1、L、L+1、kL（k≧2）で2件同時に照会。先端伸長、別枝経由で同じ先端へ復帰、取込epochだけの変更、ヘッダ供給中の世代交代、取得元の回復を挿入する。同期RPCと `misaka palw gc2-sync` の通常表示・`--json`、`misaka palw gc2-materials --json` を保存。原因と再開条件、予約解放、再開後の進捗を突合。別世代のページは連結しない。未観測値をゼロとせず、保留中の支払・再投資・EXECを進めない。
4. **複数GC周期**　保持下限の前後で旧契約の資料、共有EXEC、差分の親、未決責任の最終所有者を追う。各周回で同一選択点の `misaka palw gc2-sync --compare-archival archive.json --json` と実際の会計・予約を比較する。RAM、DB論理量、SST・WAL・一時領域の物理割当、空き、I/O、容量制限の作動と解除を記録。最終参照と期限を満たす前の削除、対象解放後も続く不明な増加は判定を保留し、該当キーと保存理由を調べる。

<a id="recovery49"></a>
## 追補49　起動拒否時の保全と現用世代の照合

2026-12-28。統合 `327c43d29e`、管理DBと回収 `d5c120170c`、同期RPCとCLI `39a4c73312`。[追補48](t13-gc2-recovery-48.md)の再開条件に以下を追加。対象は通常経路、[回帰索引](t13-gc2-regressions.md)は実行前。実証担当は固定版の全46項目を同じ会期で扱う。

| 入口 | 確認事項と再開条件 | 回帰 |
|---|---|---|
| [daemon](../../kaspad/src/daemon.rs)と[Factoryの共通起動検査](../../consensus/src/consensus/factory/startup.rs) | 既存の管理行、ディレクトリ、外部WALの設定先、現用Genesisの完全ヘッダと再計算値を照合。モード変更承認後にも旧版の移行前にファイルと管理DBの更新番号を再確認する。拒否時は管理版を変えず、同じ網・世代と対応するファイル一式で再開する。現用世代がない初回起動は別判定。正常なv8〜10の移行後は旧版で同じDBを開かない | N231〜234 |
| [登録済み世代の回収](../../consensus/src/consensus/factory.rs) | 登録外の世代は保全し、所有関係を確認するまで起動と容量回収を保留する。容量回収の候補は現用番号より前の登録行に限定。復元中、世代操作への再入、現用、staging、未解放の読取先を除外する。一度に最大16件。ディレクトリ削除とUnixでの親同期後に登録行を解放する。中断後に消失済みの領域を再加算しない | N166、N169、N235、N240、R82 |
| [gc2-sync-v1](../../consensus/src/consensus/mod.rs) | 前身再生と固定世代の両方で、発効後・安定状態の必須sidecar欠損は invalidDataHold。移行中、発効前、世代変更とは別判定。破損時は元の採択条件のまま対応する現用履歴と公開情報を復元して再検査する | N236 |
| [返金先の照会](../../rpc/service/src/service.rs) | 受理DAAの読取中に現用DBが交換されたら、成功・不在・取込保留とも GenerationChanged として現用から再照会。返金先の照会に送金処理は含まない | N237 |
| [gc2-materials](../../misaka/apps/cli/src/palw_status.rs) | 先頭ページからの連結には応答の nextPinned を次の --cursor に渡す。CLIがtip、generation、importEpochを毎回照合し、どれかの欠落・不一致で表示前に停止。先頭から取り直す。終端はnull。旧nextは単一ページ照会用。RPCのカーソルは従来どおりtipとclaimの組 | N238〜239 |

回帰実行とは別に、停止済み専用DBで移行拒否前後の管理行、外部WAL、未決資料、独立journalを比較する。取込中の再起動、同一tipでの現用交換、複数GC周期、利用中の世代と解放済み世代の実ディスク差を記録する。未確認の挙動や移行中の値を公開可否の根拠にしない。

### 退役記録を持つ旧世代の容量回収

`c2c9692a35` からは、通常の世代交代で旧世代のDB識別子、作成時刻、後継番号を現用切替と同じ管理DB書込みで保存する。旧世代の登録行だけで削除を許可しない。従来の登録行に退役記録を後付けしない。記録がない旧世代は容量見積もりで解放可能量に加えない。Archival設定または管理DBにArchivalの記録が残る間、容量回収のコールバックは実行を見送る。

[回収時の照合](../../consensus/src/consensus/factory/gc2_recovery.rs)では読み手の解放後、外部WALの指定を維持して旧DBを読取専用で開く。退役記録の識別子と一致し、安全停止記録がない場合に限り、退役用ディレクトリへ移動して親を同期する。中断時は同じ記録に対応する移動済みディレクトリから再開し、旧パスと移動先の両方が存在する場合は保留する。完了後に管理行と退役記録を同時に削除する。固定採択点の復元用journalと通常の世代交代の記録は別管理。

### Codex②の追加実装と引継ぎ

対象は `a4277cbb4c` → `6b05654b3a` → `7437de771b`。[担当表](t13-rfc-implementation.md)と[回帰索引](t13-gc2-regressions.md)のR82・N240〜246に対応。次の手順は実証担当向け。追補48の全46項目を会期ごとに用意し、A13・B08・B11〜B14・C03〜C06・D03・D10〜D11の該当行に追加する。実装差分から実際の消失、誤送金、運用上の成功を推定しない。

1. **退役と容量回収**　現用002、未登録001、後続stagingを置く。旧登録行が残り退役記録だけがない場合も用意する。起動、容量回収、次の通常IBDで001の内容とstagingの予約を確認。通常切替の際は旧DBの生存中に取得したRocksDB識別子、旧登録の作成時刻と後継番号を `consensus/retired/v1/` に続く旧番号の管理属性に記録する。現用更新と同じ同期書込みの前後で中断し、所有者、登録行、退役記録、未決責任を再照合する。記録が取れなかった旧世代や識別子の異なる同名DBは自動回収しない。容量には残存分を含める。
2. **削除と再起動**　旧読取セッション保持中、GC2復元中、Archival稼働中、登録行欠落・破損時の容量回収は保留。通常のPruned側で明示退役した世代は、最終読者解放と実体の再照合後に削除する。切離し前後、ディレクトリ同期後、管理行・退役記録の同時除去前後で中断し、再起動で現用とstagingを誤削除しないこと。16件超を複数回で確認。GC2の採択世代は従来の復元journalで処理する。
3. **起動検査**　停止済みv8〜10とv11で現用の欠落、リンク、別網、ヘッダ破損、旧復元所有者の不一致を個別に用意する。daemonの通常起動と直接Factoryの両方で拒否前後の管理行を全バイト比較。外部WAL設定時は世代別の既存パスを検査し、欠落時に作成しない。正常な旧版では管理情報末尾4バイトだけがv11に変わり、再起動で再更新しないこと。空DBからの初期化も確認。旧版への復帰は更新前の停止バックアップだけを用い、最新の署名・曝露原本は巻き戻さない。
4. **同期表示**　predecessorReplayとpinnedGenerationそれぞれで発効DAAの直前・一致・直後に `gc2-sync-v1` と `misaka palw gc2-sync --json` を照合する。他に保留のない安定状態で発効後の必須sidecar欠落は `invalidDataHold`、`historyRead=invalidData`、`historyResume=repairAndReverify`。発効前の正規欠如、取込中、正常公開、観測中の世代変更を分ける。資料照会CLIは単一ページ。複数ページを扱う利用側は毎回tip・generation・importEpochを比較し、一致しなければ先頭へ戻る。
5. **返金先**　同じDAAと取引IDで照会途中に現用を交換する。旧DBの返金先、TransactionNotFound、読取失敗のいずれも `GenerationChanged` とし、新しい選択履歴で再照会する。同じ現用のままなら従来の結果を保つ。回帰では照会の完了時点を制御し、実際の返金・送金は行わない。

### Agent Graph 利用記録

担当別に合成入力のプレビューと送信時のSHA256を照合。GPT-6.3 Astra、high、全件完了。推論は出力の内数。レビュー元の利用分は今回の集計に含めない。回答は静的に選別し、自動実行していない。

| 担当・工程 | 入力SHA256 | 入力 / 出力 / うち推論 | 採用内容 |
|---|---|---|---|
| 主担当 review | a9a52e728ea72a9ae7ae4790261d28bdbb38312fe7b8be3de79e47120638c7c0 | 180 / 1775 / 384 | 退役の再開、実体と読者の照合、旧版の読取専用検査 |
| GC2同期 review | bbeb43831ac4e0aa2028788dd8aaf39daf5feae2d817fba6e332fa1efa74e979 | 156 / 3259 / 185 | 公開状態検査と採択点確認の順序、発効境界と取込・世代変更 |
| 返金先 tests | 9dcb343b3c9d781b598931474a66b7b4a8fde115286b7db90f9b52934281eda6 | 116 / 2359 / 1280 | 照会待ちの交換と同値の別インスタンスを区別する回帰 |

今回の合計は入力452、出力7,393（うち推論1,849）。ローカルの型検査、ビルド、実行試験、独立再監査は未実施。
