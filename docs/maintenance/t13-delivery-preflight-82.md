# 統合82　常駐Jobの資料配送事前検査

[RFC-0010の配送と期限](../rfc/0010-materials-and-funded-delivery.md)と[担当台帳D](t13-recovery-closure-0010.md)のうち、常駐版の新規最小検証Jobを対象とする。統合元は `43c1d5ccf5`、配送側の追加は `94141b0c7f`。

## 入口と運転条件

[JobSource::supply_once](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) は支払見積もりの直後、予約・署名前に[delivery::ready](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/delivery.rs)を呼ぶ。担当ディレクトリに任意の `resident-job-delivery-v1.json` がある場合、次の3項目を1個のJSONオブジェクトとして読む。最大4 MiB、通常ファイルのみ。

- `plan` は[delivery::Plan](../../misaka/palw/remote/src/delivery.rs)の全在庫。scopeは `resident-review-v1/<Genesisハッシュ>/<profile ID>`、転送とJob上限のjobは `<署名済みテンプレートID>/<ordinalの10進表記>`。正規化した送信者・受信者、共有回線、同時稼働する他のJob、再送、認証とframe、検証・再実行・収録の後工程、保護義務を差し引いた残予算と帯域の根拠を含める。制限値は元の総予算を新しい試行ごとに再付与しない。
- `turns` は転送と同じ順・同じ長さの配列。対象転送に `[役務順, 開始byte]` を指定する。例として、交代上限1の各役務が全体を1件ずつ取得し、最後の1件が他Jobなら `[[0,0],[1,0],[2,0],[3,0],null]`。各役務の本席と全交代を順番に置く。同一役務の複数経路は受信者を共通にする。
- `cold_bytes` は当該テンプレートで各再実行者が必要とする最大正規資料の合計長。役務ごとに先頭から末尾までの範囲を照合する。重複する範囲や再送は転送費を消費し、未取得の範囲に充当しない。

時刻は合意時計の絶対msで記した運用計画。元の周期のOriginal最終位置、乱数証明書の終端、2役務の応答窓と全交代、供給開始窓、元の終了時刻とDAAを照合する。実際の凍結・指名・応答は引き続き選択台帳で判定する。ローカル実時刻で取得する `DeliveryRun` の実行許可を生成しない。

配置なしは未確認として従来の動作を維持。明示設定時は不一致・不足・上限不明なら新規候補を保留し、支払見積もりを通常の経路で破棄する。実測なしは別に報告し、既知の上限との比較を維持する。既存の署名済みJob、反証権、合意処理、予約台帳は変更しない。

## 静的確認と残件

回帰定義は `retries_never_cover_a_missing_review_or_partial_cold_inventory`、`cold_roles_never_borrow_the_following_turn_or_startup_window`、`other_jobs_share_delivery_limits_even_with_missing_observations`、`overlapping_routes_charge_wire_but_never_cover_an_unplanned_suffix`、`a_split_review_must_cover_one_receiver_on_all_provider_routes`。Rust構文・差分を静的確認した。実行は別担当。

供給者・配置・回線・cold量・残予算は運用者が与える。実在庫と実際の役務選出後の経路を使った自動再構築、同時Jobの全数とホスト名寄せの保証、実転送との突合・計測、外部CLIの新規署名入口は未確認。担当台帳Dは接続待ちを維持。次回は[全46項目](../devnet/verification-46.md)を保ち、B04・B05・B08で同時Jobと再編・再開、実署名前の見積もり破棄と既存義務の継続を追う。
