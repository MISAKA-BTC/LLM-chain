# Testnet12 第4担当の統合・検証手順

対象は次回統合の基点 `6ba440861628b9420ab12abfb0170c57a97ae126` とその後継。第1候補 `d153a6f22a` の結果と区別する。[統合表](testnet12-mainnet-integration.md)、[原則](../PRINCIPLES.md#palw-independence)、RFC-0001 §3.1、0007 §16.1、0016 の配分、0017 の既契約、[0020 の並列比較](../rfc/0020-devnet-release-and-migration.md#parallel-acceptance)を適用する。実装と静的検査まで。配備・発効・公開実測の判定は担当1に集約する。

## 既存実装との接続

| 入口 | 再利用と今回の処理 | 逐次で確定するもの |
|---|---|---|
| `palw_gossip` | `63169a7e8c` の同一資料読込共有・遅着精算を維持。各要求は最大16 MiBを予約し、読込、分配、受取待ちまで全体16枠、ピア別3枠。resolver交代時は古い応答を破棄 | ピアごとの送出枠・窓、同一ピアとclaimの重複禁止 |
| `palw_snapshot_chunks` | 同一point・root・長さ・個数の検証済み接頭部だけ再開。2セッション内の1本を保持。再開・差替時に古いタイマーを解除 | 作成時からの期限、世代、次index、最後の全体照合 |
| body検査、`tx_validation_in_utxo_context` | `b96e288147` の128件事前検査・通常script検証を再利用。登録鍵入力も既存pool内で32件ごとに照合。pool外・1スレッド・単一入力は逐次 | 選択済みregistry、最小の失敗index。鍵保管・実署名・journalの順序は維持 |
| `utxo_validation` | 同一bodyの独立入力だけ128件単位で検査・MuHash集約。coinbaseを除き元のindexに戻す | mergeset順、共有予約、競合支出、返金、burn、手数料 |
| `processor`、`utxo_commitment_v2`、`private_tb1_close` | 受信分と保存済み表を別々に同一方式で並列集計。後者の走査中はmetadataを固定し、virtual書込ロックを短縮。既存poolで同じblockのheaderとbodyを並行取得 | import世代・対象再照合、保存、全表root照合後のvirtual反映、header優先の失敗分類と欠落時の復元 |
| `local_mad2`、`mad2_profile/t12`、`palw_state_v2` | `ad2dfa6b35` の任意の移行境界を使用。初回登録履歴・現世代、旧役務plan、認可・停止を復元。境界後の初回登録packetと解除を拒否 | 元の受付契約、決定時の資格・原期限、source DAA、既存市場と受取人 |

`ecb9e1de84` の常駐採掘と管理側の分離はそのまま使う。Jobの構成・発行・再試行は担当3。常駐設定、予算許可、署名済みintentが束縛するparams・schedule・configuration IDは担当1と3で切替前に確認する。別IDの許可を流用しない。

## 担当1が固定候補で行う回帰

同一の共有target、既定の資源上限とfeaturesを使う。下記はリポジトリ直下でのフィルタ。各対象が実際に列挙・実行されたことと終了コードを保存する。第4担当はCargoを実行していない。

```sh
cargo test --locked --offline -p kaspa-consensus -p kaspa-consensus-core -p kaspa-p2p-flows -p kaspad --lib --features evm -- \
  palw_gossip palw_snapshot_chunks history_read_tests validate_body_in_isolation_test \
  parallel_scripts_report_the_same_first_error_with_multiple_failures \
  rotated_native_owner_requires_the_selected_keys_even_if_scripts_were_cached \
  ordered_spends_match_serial_root_fees_and_deadlines unreserved_buy_does_not_spend \
  import_commitment_matches_serial_across_persisted_chunk_boundaries utxo_commitment_v2 \
  rfc12_utxo_import_target_and_completion_are_generation_bound \
  palw_v2_the_pruning_point_import_verifies_the_root_before_it_writes \
  first_enrollment_exact_boundary_cold_replay_undo_and_wrong_history \
  autonomous_t12 autonomous_archive_only autonomous_missing_service \
  restored_legacy_cash_and_service_rights_follow_the_source_period \
  mad2_conflict common_admission moe3_award local_mad2 resident_mining --test-threads=1
```

UTXO試験は検査済み入力を模した259件で、窓をまたぐ欠落と両方式のroot・採用順・手数料・注文原期限を逐次参照と1、2、4スレッドで比較する。署名検査、実際の会計遷移、原期限到達、4台復元はそれぞれ独立に確認する。

## 移行直前の照合と停止中の実動

1. 担当1が同一選択点の4台の出所、時刻、genesis、起動profile、各原本のSHA256、選択子headerに対応する親のPALW rootを照合する。資料はcheckout外に置く。採択済み前版の完全なOverrideParamsを `prior.json` に置く。`palw_mad2_first` と既発効の `palw_first_lead_t12` 等を含め、今回の `palw_t12_model_authority` は未設定とする。
2. `anchor.json` は `CapacityAnchorV1` の4項目 `block, daa_score, blue_score, palw_state`。同じ親の各台のBorsh形式 `PalwStateCarriageV2` を `car0.bin`〜`car3.bin` に置く。`models.json` は継続対象の全既認可・稼働モデルIDの非空JSON配列。停止中・未認可分の一覧は別に記録する。試験単体では出所の独立性、一覧の網羅性、選択枝の新しさを保証しない。
3. 担当1が固定した将来のDAAを使う。MAD2初回専用点、他の既定の発効点との重複を拒否する。次の第1試験の内部値は前版に対する互換確認専用。第2試験の出力も署名・設定書込を伴わない候補値。実際の設定変更前に選択枝・世代・原期限を再照合する。

```sh
export T12_AUTHORITY_CAPTURE="${CAPTURE_DIR:?}" T12_AUTHORITY_DAA="${REVIEWED_DAA:?}"
export T12_FIRST_PROFILE="$T12_AUTHORITY_CAPTURE/prior.json"
cargo test --locked --offline -p kaspa-consensus-core --features evm --lib -- \
  --ignored --nocapture --test-threads=1 autonomous_t12_pins_existing_ledger_without_genesis_activation autonomous_t12_selected_preflight
```

4. 境界直前・当点・直後と旧任期満了後を確認する。4台で委員サービス停止、管理RPC遮断、定足数喪失を個別に再現し、既認可モデルの通常worker起動、Job受取、Claim、G14、公開資料・Court、Final、自然受賞、拘束・決済、次Jobを別々に追う。既存停止、未承認、期限切れを自動許可しない。復帰した有効な委員による追加YES・停止の各正規定足数と期限を確認する。旧Claim、未決の旧案件、役務債務、署名履歴は元の契約で追跡し、境界をまたぐreorgと両IBD後に照合する。
5. 配分は元のsourceとperiodに固定する。事前確定したplanが移行前の世代交代をまたぐ場合、世代履歴を確認し元の役務期限内の元受取人を使う。新委員へ移さない。plan未設定の5%は元の残余へ一度だけ残し、後付け請求・増発・再配分を拒否する。回帰例は発行100＋手数料3、Panel 5、reserve 90、残余8。確定planに5を支払う場合は残余3。旧sourceは旧判定を維持する。

担当1の判断事項は、実台帳の直前profileと発効点、移行前に交代した世代の既定planの扱いの確認、任期満了後に追加・停止を担える有資格世代の確保。RFC-0001 §3.1とRFC-0016の既得分保全に従い、移行による任期延長や交代権限は付けていない。委員不在の継続運転と、新規の追加・停止が成立することを別に判定する。

## 同一負荷の採取と比較

[測定形式と判定式](../../scripts/ops/mainnet_parallel_compare.md)の全11対象について、下記の3組を採る。比較対象間で変わる合意規則は発効させず、BFT移行の実動は上記の別試験とする。

1. 基点の既定最大幅、固定候補の幅1、同じ候補バイナリの既定最大幅を用意する。計測用ハーネスで対象ごとの同時処理数を制御する。body・virtualは各poolの幅、P2Pは受信後の独立要求の実行枠も制御し、実測した並行数を記録する。投入を直列化して待ち時間を消さない。幅1を強制・確認できない対象は未測定とする。ビルド・機材・資源上限・profile・計測器・初期状態と入力の原本を固定する。
2. arm64、10 CPU、32 GiB、4ノード。同一初期状態に戻し、各対象に遅延側と独立側の組を毎秒1組と4組、各60秒投入する。10秒時点の遅延側に100 msの待ちを入れ、遅延・逆順・切断再開を各5回。版の順を交互にし、各組330試行。競合入力も同じ正規順に固定する。障害が実際に起き、残件がゼロになるまでを同じ単調時計で測る。
3. 各台のプロセス別user＋system CPU時間差、連続サンプルのCPUピークとRSS最大、DBごとのread/write byte差、ピア別の送受信byte差を記録する。再送と再開分も含める。OS全体のI/Oは代用不可。接続・キューの最大は増減時、署名等の検証量は実行時に既存予算の単位で計数する。計器・標本間隔・再起動前後の累積方法を固定する。各要求の投入・開始・完了・拒否・原期限逸失、実PALW完了数、署名保管先ごとのjournalを保存する。
4. `schema=t12-parallel-v2` とし、各nodeに `verification_units` を追加する。各pointに `utxo`（選択状態のUTXO commitment）、`accounting`（原資別の支出・未払・残余・burn・reserve・報酬UTXO）、`deadlines`（契約ID別の原期限・時計・状態）を追加する。後二者は計測前に固定した型ごとに主キー順のBorsh行列をSHA-512で記録し、元の行と型定義も保存する。各値は小文字16進128桁。dbには `points.archival_ibd` も必須。各観測点の全4台と各版の結果を照合する。
5. 同一候補の幅比較で独立側待ち短縮、基点との最大幅比較で非悪化を要求する。p95・p99、処理量、資源の総量と完了当たり、上限、欠測、署名履歴の条件は元の測定形式に従う。CPU・RSSの中央値の許容は2%、その他の資源と検証量は増加ゼロ。終了0は比較合格、1は不一致・欠測・回帰、2は基準不安定で保留。元のv1判定は独立して維持する。

```sh
python3 -B scripts/ops/mainnet_parallel_test.py
python3 -B scripts/ops/mainnet_parallel_compare.py --t12 width candidate-serial.json candidate-max.json > width-report.json
python3 -B scripts/ops/mainnet_parallel_compare.py --t12 delta next-max.json candidate-max.json > delta-report.json
```

比較器は取得済みJSONの検査用。実機データの取得、幅制御、移行の実証はこの比較器の単体試験に含まれない。
