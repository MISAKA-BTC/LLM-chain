# Testnet12 個別 Court の回収・支払・復元監査

基点は `5db4437932`。対象は [RFC-0017 §7・8](../rfc/0017-model-stop-and-retirement.md) と [担当5の統合候補](testnet12-goal5-1221.md)。旧契約の49/51、新契約の40/60、違反単位の端数計算、既存の保存形式を維持した。公開用の `APPROVED_FINDER40` は空。複数の適格者への配分と公開設定には変更がない。

## 確認した不整合と対処

- `producer::collect_post_final` で、回収前に元の資金と Claim から正規の違反 ID を照合する。復元時は旧・新とも有罪記録、上限、実回収額、元 lot の所有者・モデル・用途と消費前の連番を照合する。2 lot の明細がある場合は、親の回収行、先頭 lot、異なる 2 個の lot、正の金額と合計を検査する。
- `PalwStateCarriageV2::into_state_v3` から呼ぶ `qf1::validate_recoveries` で、正の回収が同じ資金・lot・消費前連番を再使用していないか全経路を突合する。0 回収では連番を消費しない。通常の QF1 は元役務、違反 ID、責任額、実行根と照合する。
- `qf1::pay_finder` は保留・支払行・支払待ちキューと衝突する即時払いを拒否する。精算には保留の解消を要求する。復元では保留と支払、終端消却と支払、報酬行と支払待ちキュー、native の分割払債務と旧現金の併存を拒否する。残存する受給記録の金額、受取先、契約上固定された受給者を照合する。
- 移行時に受給者が分かる未払報酬は `native_reporter_binding_id_v1`、分からない旧現金は `legacy_queue_liability_id_v1` に記録される。後者は受給者なしのまま、実支払後の W 期間保持と期限での行削除を許容する。支払済みの行と同じ現金が再び待ち行列にあれば拒否する。旧 producer の支払完了後に消えた受取先や、単独の回収行だけから 2 lot 明細が元々存在したかどうかは復元できない。履歴の完全性は認証済みの状態 root と再生で照合する。

## 復元の作業領域

既存の `native_restore_consistency_requests_v1` に Court 回収履歴の重複検査用の個別予約はない。追加検査では、全件のキーを複製する集合を作らず、既存の lot キー参照と消費前連番を連続配列に格納する。QF1 回収行数、producer 回収行数、2 lot 明細行数の和を N とする。各行が追加する要素は最大 1 件。64 bit の配列本体の要求は最大 16 N byte。N が 0 の場合は配列領域を確保しない。

`TirNativeRequestsV1::exact_v1` と `reserve_native_requests_v1` で既存の資源管理が有効な場合に予約し、`try_reserve_exact` の前から配列の破棄まで保持する。予約・確保失敗は `NativeResource` に返す。整列は `sort_unstable` で配列内に収める。履歴索引を永続化しない。16 N は配列の要求量であり、復元全体の RSS、アロケータの管理領域や既存の作業領域を含まない。実履歴のピークは未測定。

## 検査

変更した Rust 6 ファイルで `rustfmt --edition 2024 --config skip_children=true --emit stdout` の構文読取、`accounting.rs`・`producer_award.rs`・`producer_award/tests.rs` の整形検査と `git diff --check` を実施。既存の `python3 -B scripts/sim/palw-mdc24-mixed-check.py` は終了0で Court の2分割32,768組を含む算術を確認した。Rust の復元検査はこの試算に含まれない。Cargo、公開操作、実台帳の復元は担当外で未実行。次のテストは統合時に `kaspa-consensus-core` の lib で実行する。

| テスト | 追加した確認 |
|---|---|
| `timely_post_final_filing_collects_both_retained_lots_once` | 両率の保留・終端・旧支払キューの排他、金額と受取先の改変、支払後の行削除 |
| `gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay` | 合計不変で既消費の連番や未消費 lot に差し替えた履歴を拒否 |
| `producer_finder40_live_verdict_named_award_or_expiry_replays_once` | 別 ID、2 lot の不整合、保留額の改変、旧現金と native 債務の重複、native 上限の改変 |
| `court_legacy_queue_quarantine_outlives_payment_and_expires` | 受給者不明の旧現金の支払・W 経過・行削除、支払済みキューの復活拒否 |
