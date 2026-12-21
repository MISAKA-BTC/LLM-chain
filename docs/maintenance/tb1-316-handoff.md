# 担当2　TB1 316 DAA 隔離回帰の引継ぎ

担当1向け。基点は次回統合 `6ba440861628b9420ab12abfb0170c57a97ae126`、既存の [316 DAA 案](tb1-clock-limits.md) と `604836ee9c` を再利用した。第1候補 `d153a6f22a` の検証実績は引き継がない。対象は RFC-0006 §9.4、RFC-0020 の隔離検証。公開 G1 の日程、発効、初回復旧権、既存の署名文書は変更していない。

## 検証する経路

| 入口 | 保存、停止、復帰 | 観測と判定 |
| --- | --- | --- |
| `testnet12_tb1_continuous_setup.py` と既存の `unsigned_seven` | devnet-1 の8候補、v4、D+16 から初回役務、D+316 で切替。G7 終了 D+2212、証拠終了 D+2356。旧固定 opening との混在を拒否 | 3300候補の索引余白6084 B。保持枠と実空きを分離。正副保管先と鍵・原本の見込みをデバイス単位で集計。実空き12 GiB未満で停止。予測不足だけで止めない |
| `successor_exchange/funding/role.rs` と `reservation_limits.rs` | 各世代の開始とROLE公開期に未選出候補も保管鍵、通信設定、受付、残権限と後継専用入力を照合。事前見積もりで入力を予約しない | `standby generation=` の鍵手数料か失敗理由を全候補で採取。将来の選出、相手の応答、原資の存続は未保証。選出後に再検査 |
| `successor_exchange.rs` と `duty_keys.rs` | 選択枝、import、仮想親世代、ROLEの排他的期限を再検査。v4 の意図だけが残ると署名状態不明で停止。同じ署名済み原本がある場合も選択状態で署名・席・鍵を再検査 | 原期限を過ぎたら送信停止。再編で元の窓が開き元の選出が復元した場合だけ同じ原本を再使用。入力、支払い、署名枠を戻さない。欠損原本を作り直さない |
| `minimal_producer.rs` → `funding.rs` → `resident_mining.rs` → `local_mad2.rs` | 同じ Job の数値処理、署名直前の `.signing`、署名後の `.outcome` を区別。先端が動いても結果を先に保存。元の手数料拘束1件と独立3入力、累積額、署名量と3種のMassを最初の予約前に照合 | 元の署名済み4件、候補親、収録ブロック、後続の選択点を同一プロセスで追跡。署名意図と結果が矛盾する場合は自動再署名しない。旧形式の完了済み結果も照合対象 |

316の試験負荷として1候補当たり席別432件（6世代×3用途×24件）、共通24件、後継12件の計468件を見込んだ。全世代で同じ候補が選出される場合に備え、各用途の VSS・Ready は (48+16+16+16)/4、共通枠は最大3回の公開と前任証明書、後継枠は鍵と開始を見込む。単価上限と正の釣銭から分割系列ごとに払える件数を検査する。1件の KEY02 は署名と Borsh の外枠込みで41476 B。これは試験用の事前条件で、実測単価や合意上の必要件数を確定しない。競合、釣銭の確定、手数料上昇、実際の使用量を運転中に確認する。

## 担当1の集約回帰

担当2では Cargo、署名、ノード起動を実行していない。以下は担当1の固定候補、同じ共有 target と既定の追加 features で使うフィルター。個別ビルドの指定はない。

```sh
cargo test --locked --offline -p kaspa-consensus-core --lib --features private-integration-config unsigned_316_schedule_fits_native_vss_and_six_successor_plans
cargo test --locked --offline -p kaspad --lib --features private-integration-config duty_keys
cargo test --locked --offline -p kaspad --lib --features private-integration-config palw_tb1_holder::successor_exchange
cargo test --locked --offline -p kaspad --lib --features private-integration-config palw_tb1_holder::vss_exchange::frame_tests
cargo test --locked --offline -p kaspad --lib --features private-integration-config palw_heartbeat_miner::local_mad2
cargo test --locked --offline -p misaka-palw-remote --lib --features private-tb1-generation successor_dealer::inbox::common::release
cargo test --locked --offline -p misaka-palw-remote --lib --features private-tb1-generation tb1_exposure::minimal_producer
```

各対象の実行件数がゼロなら未検証。特に次を記録する。

- `isolated_316_six_role_windows_restore_exactly_six_bindings_through_g7`、`isolated_duty_intent_requires_the_original_packet_even_before_expiry`、`expired_predecessor_keeps_the_original_intent_for_a_selected_reorg`
- `isolated_relay_rechecks_the_candidate_even_on_the_same_selected_parent`、`relay_checks_the_view_after_connect_and_each_partial_write`、`each_reserved_purpose_collects_matching_peers_and_recovers_the_first_quorum`
- `isolated_release_recovery_requires_the_reserved_signed_message`、`expiry_after_freeze_reservation_prevents_signing_and_reopening`、`lost_response_restores_vote_but_orphaned_intent_never_resigns`
- `standby_routes_six_rotations_and_rejects_conflicting_endpoints`、`clock_bound_fee_needs_publication_generation`、`original_group_checks_all_four_before_reserving_and_reuses_only_the_same_prefix`
- `selected_payment_only_reduces_pending_until_reorg`、`restart_reuses_verified_bytes_and_never_reopens_signing`、`retry_count_and_backoff_survive_restart_and_backward_clock`
- `original_expiry_and_interrupted_signing_keep_the_same_reservation`、`recovery_retains_original_duty_and_never_retargets_or_releases_its_budget`

## 未実行の隔離実測

1. [既存の無人監査](tb1-continuous-audit.md) に従い通常の有償 devnet-1 で1回の連続記録を採る。検証済み8候補の `verify.json` に `isolated316.splitChecked` と実空きを含める。6世代の全席、支払・確定釣銭・未解決残高・保管、各ROLEの期限と原本を照合する。G7 の準備はG6の正規ROLE結果と少なくとも1件の受理済み次鍵を必要とする。G7の鍵数、証明書の有無とRPCの段階を照合する。選択された後継鍵の各支払いで、隔離網、割当、bond、委任された署名鍵とEXEC・PANEL・ROLE通信鍵を照合する。7代以上の反復再生ではG7の割当もこの準備記録と一致させる。G7の開始完了は別判定。介入を含む記録や複数会期を合算しない。
2. 障害再生を無介入記録から分離する。未受付、支払だけ残る再編、通信断、再起動、IBD、委任期限切れの各 `before/during/after` に `signedBorshHex`（funded-action の先頭64 Bを除く本体）、その `signedSha256`、`sendId`（先頭64 Bのhex）、`sendJournal` を追加する。配列の各要素は `funded-send-{id}-{index}` の `id`、0始まりの `index`、8 Bの内容 `leHex`。送信観測は前回からの差分。選択枝の取引をBorshで再構成し、予約サイズ、原本の完全一致、履歴の前方一致、最大5回と1/2/4/8秒の間隔、期限後の停止を照合する。鍵や秘密資料は収集しない。
3. 前任投票、短窓凍結投票、分担データの各TCP送信では、接続待ちの途中または部分書込の間に元の期限へ到達させる。次の書込が停止すること、短い受信を完全な原本として受理しないことを検査する。隔離世代規則下では、分担データの署名直後に先端を変え、再起動後に元の公開窓が復元した場合に限り、同一予約、同一メッセージ、同一鍵で検証した保存原本を使用する。原本と予約の片方だけが存在するときは署名しない。短窓凍結投票の永続予約後にも、元の署名条件を再確認する。
4. Holder の debug target `kaspad::palw_tb1_holder::successor_timing` で `successor_key_sign_or_restore_us`、`handover_vote_sign_us`、`handover_vote_exchange_us`、`freeze_vote_connect_write_us`、`release_connect_write_us` を保存する。接続と書込の時間には失敗も含む。poll 時間は通信往復全体の時間ではない。
5. 有償 Original は別途 FastFinal600 の通常経路で `PALW_RUNTIME_EVENTS_CONFIG` を有効にする。実行物と収集ファイルを別途固定し、同一セッションで数値処理開始から署名、保存、搬送、テンプレート、選択済み受領、後続選択点までを計測する。監視枠は1件。再起動、欠落、異なる原本、追跡中の上書き、別枝の記録を補完しない。

```sh
export PYTHONPATH=scripts/ops:scripts/drills
python3 -B scripts/ops/testnet12_tb1_continuous_setup.py verify --plan "$PLAN" --cli "$CLI" --out "$NEW_OUTPUT"
python3 -B scripts/ops/testnet12_tb1_continuous_audit.py "$CAPTURE/index.json" --sha256 "$INDEX_SHA256"
python3 -B scripts/ops/testnet12_tb1_original_timing.py "$EVENTS" --sha256 "$EVENTS_SHA256" --claim "$CLAIM" --build "$BINARY_SHA256" --require-margin
```

`historicalExtraMarginNs` は10.787秒から生成後の観測費用を引いた値、`historicalIntakeMarginNs` は21.944秒から生成開始以降の費用を引いた値。負値も報告する。どちらも保存時計に対する比較で、当該世代の受付余裕を保証しない。`observedOpenAfterReceiptNs` は後続観測までの経過時間、`remainingNativeReviewMs` はその時点の契約上の時計との差。対象のPANEL確定Blue、EXEC認証から生成開始までの待ち、G14とFinalは別途照合する。

`659345f66d` の後続差分で `original_worker_admitted` を追加した。推論を実際に開始したpollの入力・権限・保存枠の検査とスレッド起動待ちを含め、`historicalLocalMarginNs` を計算する。`--require-margin` はこの値と生成後の比較値が両方とも正の場合のみ終了0。ゼロ以下は3、不足は2、混在・矛盾は1。再開済みJobや6回以上の搬送を含む測定は採用しない。成功したpollより前の待ち時間は未計測であり、終了0でも316の合格を示さない。

**担当1への判断事項**　現行 `DutyKeyPolicyTermsV1::check_isolated_generation` は FastFinal600 と隔離GC2を明示的に除外する。v4世代交代と別プロファイルの搬送費用を同一会期の合格として扱えない。316と同じ会期の有償Original実測を要求する場合は適用仕様と許可される接続経路を先に確定する。今回この制限は変更していない。公開G1の採択と一度限りの復旧権消費は担当1のみ。

## 担当2の検査記録

引継ぎ5ファイルのSHA256一致。Homebrew Python の `-B`、子プロセス起動とネットワーク接続を禁止する監査フック付きで次の discovery と同範囲の255件が合格（終了0、48.996秒）。後継の網、割当、bond、署名鍵、各用途の通信鍵とG7再生割当を変更した記録の拒否を含む。模擬ログでCLIの終了0、1、2、3を確認。Rust 18ファイルは rustfmt 1.98.0 ツールチェーンで構文解析のみ。型検査、台帳上の受理、実際の余裕、公開発効と公開実証は未確認。

```sh
PYTHONPATH=scripts/ops:scripts/drills python3 -B -m unittest discover -s scripts/ops -p 'test_testnet12_tb1_*.py'
git diff --check 6ba4408616 HEAD
```
