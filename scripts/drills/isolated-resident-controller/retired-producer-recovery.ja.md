# Gen5の退役済みproducerと元資金の復旧

blue 5698 / DAA 2848の隔離Macで、元owner0への資金送付が4台で受理された後、起動時に旧source producerの退役が確認された。通常の4台ランチャーで退役producerを無効にした場合は、専用の `retired-source-producer-disabled` 遷移を記録する。元の `same-profile-reopen` とその失敗証跡は別に保存する。

1. `install_retired_producer_drills.py` はハッシュ固定した元の5本を読み、新規9本のSHA-256を表示する。`--install` で専用のEV作業領域に新しい名前で保存する。再実行時は既に同じ内容のファイルを再利用する。
2. 元ランチャーの停止、標準の非source分岐での起動を担う実運転担当が、`reopen_retired_producer_fleet.py` の `intent.json`、`exec.json`、`started.json` を保全する。1〜4台のRPC起動後、EVに配置した `retired_producer_runtime_v1.py RECOVERY_DIR --out NEW_ATTESTATION_DIR` で4台の実証を取得する。実際のランチャー・子PID、バイナリ・引数・公開環境、開いたDBのLOCK、元資金と同じ選択点・clock、退役状態・空mempoolの4台一致を要求する。
3. `prepare_retired_producer_cohort_config_v1.py --runtime-context CURRENT --runtime-context-sha256 CURRENT_SHA --runtime-helper-sha256 VERIFIER_SHA --previous-config ORIGINAL --out NEW_CONFIG --receipt NEW_RECEIPT` で新configを作る。CURRENTは前項の `current-context.json`、ORIGINALはEVの `continuation-replacement-config-v6-02.json`。署名済みの元受理・元取引・レビューは固定した元configの下で読み、新しい見積もりと以降の受理をNEW_CONFIGに結ぶ。
4. `normal_owner_replacement_v3.py` の `quote-storage-topup`、`quote-consolidation`、`finish-funding-repair`、owner0の `quote-register --funding-repair` を既存の通常CLI経路に沿って使う。各送信・選択枝への取り込み・受理は従来通り一回ごとに検証し、既存pendingの再署名を避ける。worker scopeには `prepare_retired_producer_worker_scope_v1.py`、pacing planには `prepare_replacement_pacing_plan_v3.py`、通常進行には `advance_retired_producer_workers_v1.py` を使う。
5. 元owner0資金と新owner0登録の受理が確定してから `normal_retired_replacement_batch_v1.py prepare` に元受理・新登録受理を順に渡し、残る通常処理を進める。全段階に同じ親と5750/2957の既存上限、実手数料上限・担保、既存の作業予算と自然当選条件を適用する。

復旧証跡の合格はROLE・lease・新Claim・元Claimの決済・独立性の合格を意味しない。各項目は固有のnative受理と実測で判定する。

固定した sink までの owner0 資金履歴には `install_retired_history_drills.py --install` で追記する
`normal_owner_replacement_v4.py` を使用する。対応する pacing plan は v4、current・workers・batch は v2。
4台それぞれでネイティブのGC2継続応答のときだけ同じcursorを再試行し、成功したページの末尾から
次を読む。削除・重複・欠落・sink変更・予算超過で停止する。既存のv3で作成した署名・送信済み記録を
再発行しない。各読み取りは `getBlockDagInfo` と `getVirtualChainFromBlock` のみを使用する。
