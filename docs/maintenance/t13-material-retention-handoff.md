# T13　共有資料と保持の引継ぎ

[担当全体と対象版](t13-recovery-closure-handoff.md) ／ [保存の85行と受入8項目](t13-recovery-closure-0018.md) ／ [供給・実支払](t13-recovery-closure-0010.md) ／ [回帰索引](t13-recovery-closure-regressions.md)

## 原本と保持期間

- 既存のclaim別の契約、正規のmanifestとopening、供給開始receipt、支払と未決事件は独立して復元する。複数保管者、別の端末・プロセス、独立の送信、再送、異なる内容には共有率を適用しない。最小検証の6時間は元の両承認・座標・openingと実支払を伴う供給開始から数える。既存の受付期限と未決の反証資料を維持する。
- `0bbe7eb7af` の [保存形式](../../consensus/core/src/palw_material_provider_file.rs) は同一ファイル中の一致するbundle範囲だけを参照する。非共有の旧ファイルも受け付ける。署名対象の契約、実行原本、応答の正規bytesは不変。MRF1を新規保存した場合、その形式に未対応の旧バイナリへ戻すには対応する旧保全世代が必要。各保存ファイルへの外部署名は当該実体に限る。
- `d069bfa37c` は [提供者](../../misaka/palw/remote/src/monetary_material.rs) の旧世代が残る間に未共有の全長を確保する。通常更新・routed更新・GCとも同じ入口。グローバル予算があれば未計測、停止中、物理領域不足を拒否し、実割当量を再計測まで保持する。予算のない単独プロセスでは実空きだけを検査する。別ホストでの同時書込みを保証しない。
- `5a44b957cf`・`d73dfe7358` は [保持判定](../../consensus/src/consensus/material_reorg.rs) と [ファイルの退役](../../kaspad/src/palw_retention/retire.rs) を接続。現用世代、取込epoch、同じ選択点と確定点、DB sequence、元の全Claimの義務、未決事件、逆適用可能な枝、読者を照合する。意図の同期、再検査、unlink、親の同期を分離。中断時は元の許可も空きの見込みも再利用しない。署名、曝露、対立防止journalを一般ファイルの削除対象に含めない。
- `3d4499ed5b` は非Archivalの既存巡回で保管期限と最終消費後のrollbackを通過した重複rawだけを回収する。署名対象の二つの行、課金、nonce、支払と未決の責任は保持。論理削除、最終リンクの割当、実空き増加、DBのcompaction後の物理量は別記する。

## 同じJobで照合する入力

①のJob予約と③の提供者は、新しい署名と配送開始に先立ち [delivery::preflight](../../misaka/palw/remote/src/delivery.rs) に同じ原本から作る `Plan` を渡す。scopeは対象版、選択親、同一計測層、対象期間と配置を識別する。transfersはJob、送受信者、経路上の全共有回線、絶対開始・原締切、認証・再実行・提出・包含に残す時間、非圧縮bytes、frameと認証経路、元の試行数、同時接続・範囲数・in-flight・RAM・I/Oの最大量を含む。ratesに各送信・受信・回線の根拠と上限・実測bit/sを分けて渡す。limitsには既存義務控除後のhost・Job・peerの上限、失敗・交代前を含めて控除済みの残wire量を入れる。別回線の平均やキャッシュを割引根拠にしない。

`ea348bb8bd`・`8b0858e526` は重なる原期限の各区間で締切までに必ず必要な送信を合計し、必要平均帯域、上限からの所要時間下界と実測からの見積を分離。上限不明はmissing_limits、正需要で上限0ならinsufficient、実効値欠落はmissing_observations。診断の4,096枠は送受信2と各経路の合計で、超過は入力エラー。違反が出ないことは複数軸の同時達成、RTT、最遅包含を保証しない。合意の発効値ではない。

`94141b0c7f` の [palw-evidence](../../misaka/palw/remote/src/bin/palw-evidence.rs) で `delivery-preflight --delivery-plan <file>` は診断のみ。指定したfetch・publish・artifact-fetchはUnix ms窓を使用し、同じ元planの横にある `.delivery-usage` に保管した試行数と原本をI/O前に照合・消費する。失敗、並行取得、別peer、読戻し、中断後の再試行を含め、同一の使用記録が必要。変更済みplan、破損、時計逆行、試行枯渇は停止。別ファイルを配っただけでは別ホストとの消費共有にならない。自律Jobでの元plan生成、役務全体を含めた①③の接続と全配置の観測は残る。未指定の従来搬送を支払・完了の証拠にしない。

`562d0032f9` は既存ディレクトリの保持延長でも `try_extend_provider_manifest` を通し、旧chunkと新しいIDからの参照を確認してからmanifestを差し替える。使用量の永続先は正規化した計画ファイルごとの `.delivery-usage`。別の計画ファイル・別のホストの予算は自動では合算されない。複数入口で同じ原計画を共有する接続が必要。

## 常駐Jobへの接続

`f6e081b36b` の [選択原本](../../misaka/palw/remote/src/delivery/runtime/selected.rs)・[配送予約](../../misaka/palw/remote/src/delivery/runtime/booking.rs)・[Job予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_resources.rs) は統合①の `resident-job-delivery-v1.json` を共有する。[0010の実行手順](t13-recovery-closure-0010.md)に従い `.unix-v1.json` に元の在庫に対応する実行窓を指定する。見積のみでは実行枠を発行しない。署名前に元の候補と予約を照合し、選択されたEXEC、モデル、4つのrootと役務ごとの順序を取得・再開時に再確認する。

`e90d8cad52` の [delivery-usage](../../misaka/palw/remote/src/delivery/runtime/usage.rs) で原計画別の試行と実通信を突合する。directory、HTTP、curlの観測層を区別する。curlの送信カウンタの重複が不明なら大きい方を採り、TLS・IPや中断で未取得のbytesを補完しない。途中停止時も消費済みの試行は戻らない。常駐の共用配置を確認した。独立拠点での全資料種別、外部Jobと常駐側の共用、同時負荷の実測は未確認。

`24db5a1fdf`・`8dcedc8763` で同一プロセスのボリューム空きを予約し、復旧時の全件走査後に残量を再計算する。[保存と市場の照合](t13-recovery-closure-0018.md)に従い、別プロセスの空きと実割当はホストごとに記録する。

## 会期ごとの追加観測

[全46項目の対応表](t13-recovery-closure-drill.md)のB04・B05で同時予約と別Job、B08で更新直前と直後の停止、B10〜B14で第三者取得、6時間、未決、同じ高さの分岐、両IBD、複数回GCと直列結果との一致、C07で複数Claimの未決残高、D11で同じ契約に対する3網の判定を照合する。使用中の読者を残した状態と最後の義務終了後を別に記録する。役務の実績、物理削減量、時間・最大負荷、独立監査と公開再現は未測定。

## 共用配置の入力と署名前の照合

`92053abdfc` の [配置と上限](../../misaka/palw/remote/src/delivery/runtime/sites/placement.rs) は、全拠点で同じ `shared.placement` を明示した場合に使う。従来の在庫ではこの項目を省き、従来の共通digestと役務を維持する。使用開始後に配置を書き換えたり、新しい使用記録に切り替えたりしない。

1. `endpoints` に全ての送受信端点を一度ずつ記し、論理名 `name` と物理ホスト `host` を対応させる。同一機材の別名は同じhostに束ねる。`destinations` の各項目には保存先 `volume` と正の実体数 `copies` を指定する。同じ保存先の兼任や別ホスト上の複製も記す。ホスト間には共有区間を含む実回線を `plan.transfers[].links` に明示する。論理端点と物理ホストの双方の送受信速度、回線速度と根拠を `plan.rates` に、ホスト、方向別の相手の組、Jobごとの上限を `plan.limits` に含める。
2. `volumes` は保存先ごとに `id`、根拠 `evidence`、利用可能な総枠 `capacity`、互いに重複しない既存負担 `protected`、`metadata`、`retained`、`snapshot`、`compaction`、`recovery`、`pending_release` をbytesで記す。保持終了やGC意図だけで空きに加算しない。通常GCの許可・実削除・親の同期と実測後の空きを改めて確認する。`stored_max` は各 `cold` の順に、非圧縮の全長と保存形式の両方を収める上界を入れる。分割した同じcoldの保存本体は端点・方向ごとに一度、失敗後にも残り得る作業量は各範囲・各試行・各コピーに課す。実保存時のStorageBudgetと保持中の原本検査も必要。
3. `palw-evidence delivery-site-check FILE` で共通digest、`physical.preflight`、`physical.volumes`、全体の `preflight` を照合する。欠落、容量不足、別名の衝突、算術超過では新規作業を進めない。実測不明は未観測のまま残す。既存の初期化手順で独立の消費者に一つずつ原本を割り当て、常駐の行は元の常駐meterに限定する。
4. [残時間の計算](../../misaka/palw/remote/src/delivery/runtime/sites/placement/remaining.rs) は `preview_resident_job` と `bind_resident_job` の `check_slot`、配送の `reserve_range_at` で行う。spent排他中に各原期限から後工程を引く。重なる送受信・回線ごとに、各終了点以前の残りbytes×8,000が上限bps×残りmsを超えれば保留する。進行中の要求も含め、他拠点の未確認の消費で空きを増やさない。原期限の変更、試行の返却、未使用枠の他Jobへの付替えはない。静的な必要条件であり、同時配送の成功や遠隔機材の独立性を保証しない。
5. `delivery-job-usage JOB FILE...` と `delivery-collect PERIODS_OR_DASH FILE...` の `physical_axes` は観測済みの同じ層の `bytes` と内数の `repeat_bytes` を物理端点と共有回線で再集計する。`axes` と加算しない。中断、未観測、期限超過、送信失敗を保ち、実支払や完全取得としない。

### 外部Jobの合意時計とローカル時刻

`9e5786e3da` で `shared.external` を含む場合は、常駐の `priced` と `recheck_resident_job` から `check_slot → Site::review → Site::check_external_site` に接続した。各配送時も同じ検査を経る。`FILE.reviewed` は外部で評価した予約の生bytesとし、共通在庫の `external.offer` と `external.booking_blake2b_256` に対応させる。常駐のFILEは `resident-job-delivery-v1.json`、共通在庫は隣接する `.unix-v1.json` の `common` にある。外部予約の合意msと別にUnix msの実行窓を準備し、元の幅と役務順を維持する。

① `916ab62167`・③ `c004f66e77` の外部Job署名は未接続。③の `misaka/apps/cli/src/minimal_services/delivery.rs` の `assess` で選択親の `Schedule::new`・`s.assess(&bytes)` とSHA256を照合する。全拠点を明示した場合だけ、[DeliveryRun::check_external_sites](../../misaka/palw/remote/src/delivery/runtime/sites/external/admission.rs) に `paths: &[PathBuf]`、`offer: &str` として `s.job()`、`reviewed_bytes: &[u8]` として同じ生bytesを渡す。Unixで全消費者の元の記録を直接開けるときの戻り値は `io::Result<(String, BTreeMap<String,String>)>`。共通digestと、拠点IDから原計画・正規パス・spentのdevice/inodeを束ねたIDへの対応を返す。全件の排他を試み、欠落・重複、使用済みの対象turn、時間不足、原本不一致を拒否する。元の単独検査 `check_external_site` は全員の検査を代替しない。

③の `minimal_services/job.rs::run` の `a.delivery.check` 時にこの組を受け取り、署名直前と送信直前の `a.delivery.recheck` で同じ組を要求し、`a.delivery.bind` から `manual_job::sign_or_restore` の保存条件へ渡す接続が残る。未指定の既存契約の保存形式は保全する。独立した遠隔機材をコピーした台帳で代用しない。プログラム外の競合、異なる時計、実際の空きと排他の有効性、全役務の列挙と全ホストでの動作は未確認。

### 回帰と作業記録

[回帰コード](../../misaka/palw/remote/src/delivery/runtime/sites/tests/placement.rs) は `physical_aliases_and_overlapping_copies_must_fit_the_same_host_and_volume`、`elapsed_common_link_time_cannot_be_spent_by_another_unobserved_job`、`live_transfer_still_uses_the_link_until_its_lease_closes`、`physical_usage_reopens_both_aliases_without_recharging_link_or_retry`、`external_consent_needs_every_original_meter_and_unused_turn_at_the_original_deadline`。構文、差分、呼出関係、仮マージの該当ソースを静的に確認した。型検査・試験・実機計測は未実施。

②BはAgent Graphで公開可能な合成例のみを別会話で送り、どちらもプレビューと送信承認のSHA256を照合した。回答は自動実行していない。推論は出力の内数。

| 工程 | 入力SHA256 | 入力 | 出力 | 推論 | 推定USD | 結果と採否 |
|---|---|---:|---:|---:|---:|---|
| implement xhigh | `f1b555113f9d969b6aee3950691e8dc3c9223696a9940ffe017eeeb97e84ff29` | 97 | 20,481 | 10,545 | 0.820016 | 完了。未開始需要、進行中の消費と無関係な資源の分離を採用。全拠点を単一の時計・台帳で制御する方式は不採用 |
| review high | `0be5518f93023ac8c49d6d5630edc85246d43fdae30f40c8d12e544300e5f107` | 116 | 5,028 | 635 | 0.202048 | 完了。端点別名、共有保存先、失敗後の作業領域と未確認の遠隔需要を採用。実測の保証としない |

今回25,722トークン、推定USD 1.022064。[前回までの累計](t13-recovery-market-measurements.md)を含む②B累計200,736トークン、推定USD 7.938112。独立監査は未実施。
