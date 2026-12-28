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
