# TB1 後継の支払予約と待機席の再起動

基点 `baa0f6b1308ed246df5d06353db9197ee7f62992`。対象は [RFC-0006 §9.4](../rfc/0006-tb1-randomness-and-release.md#continuous-handover) と [RFC-0019 §5.1](../rfc/0019-clients-rpc-and-diagnostics.md#signed-action-recovery) に沿った Holder の隔離 v4 継続委任。通常workerのうち、既存の隔離用継続委任を持つ支払いに適用する。公開 G1、原期限、定足数、既存の有限委任と静的支払元は変更しない。

## 確認した問題と変更

| 観測箇所 | 従来の問題 | 変更後の判断 |
|---|---|---|
| 後継鍵登録とROLE搬送の新規入力選択 | 最初に手数料を賄える入力が未決上限や後継用の保護額を超えると、毎回同じ入力を選び直していた | `funded_duty_key` と `fund_role_packet` が同じ用途内の許可済み入力から上限内の候補を選ぶ。署名前に選択枝と金額を再確認する。元の入力が固定済みの案件には別入力を充てない |
| 支払予約の永続化と復元 | `tb1-source-v1` の内容を元の予約行に照合せず、復元した予約を支払いに使えた | 保存順に action・入力・金額を照合し、復元した順番で再試行と再送前にも照合する。元の子委任と支払原本を保全し、同じ予約を再加算しない |
| 所有者署名から支払予約の間での中断 | 最後の予約行を失っても、同じ入力の記録だけがあれば最初の支払予約前と区別できなかった | 支払Intent・支払済み原本・後続の入力記録が残る場合は保全停止する。署名前の入力だけが残った場合は当該actionに限って従来の鍵・予約・選択枝の検査を続ける |
| 未選出の待機席 | 起動時に停止要求が存在しても、次の支払検査までに取り下げられると失効記録が残らなかった | 継続委任を開く時点でも停止要求を永続化する。再起動・要求ファイルの除去で失効を戻さない |

既存の記録形式を維持する。異常時に入力記録・署名原本・予約を作り直して運転を延長しない。ローカル記録一式の巻き戻しや複製を検出する機能は追加していない。

## 検証

- `scripts/ops` で Homebrew Python による `-B -m unittest test_testnet12_tb1_continuous_setup test_testnet12_tb1_continuous_audit` が21件合格、終了0。316 DAAの隔離試算では未決上限を超える原資を手数料の供給余力から除外した。[運転記録の検査](tb1-continuous-audit.md) は `sourcePinHex` の欠落を未完、異なるaction・入力・金額を不一致とする。過去の証跡は変更していない。
- 変更したRust 4ファイルを1.93.0のrustfmtで構文確認。差分の空白検査を実施。主担当の一括検証で `kaspad` の `private-integration-config` 付き `continuation_is_scoped_latches_revocation_and_never_refills_a_parent`、`reservation_limits`、`isolated_duty_intent_requires_the_original_packet_even_before_expiry` を確認する。今回の型検査・Rust試験の実行は未了。
- 8候補による無人6世代と第7準備、再編・再起動・IBD後の原本一致、実際のEXEC・PANEL受理と費用、資源実測は未確認。公開署名、送信、配備の根拠には使えない。

## 後継準備と現役の役務が競合する巡回

基点 `9a6665e34e`。RFC-0006 §9.4 と RFC-0019 §5.1 の範囲で、通常の `kaspad` Holder の巡回順を点検した。

- `Exchange::tick` は SCHEDULE または GC2 が動くと早期受信を優先する。従来は早期処理の成功時だけ次の巡回を自席に確保し、受信後の切断、既に条件の変わった要求、後段で扱う VSS 接続が続くと、保持中の役務確認や自席の VSS 送信が止まり得た。`IngressTurns::accept_early` がヘッダー読取前に次の1巡を自席に確保する。待受に接続がない場合はそのまま自席の処理を続け、次の受信を遅らせない。受信エラーは呼出元へ返す。この巡回順には署名・送信権限がなく、再起動時に復元する取引状態もない。
- `funded_role_with` は後継鍵を先に処理し、ROLE freeze も他の役務に先行する。同じ未採用原本が毎回候補になると、外側の `reserve_funded_send` で待機・上限到達が判明した時にはその巡回が終了し、別入力の役務に進めなかった。後継鍵と ROLE 搬送の両方で、署名済み取引の完全なバイト列に対応する送信履歴を選択時にも読み、待機中・上限到達中なら別候補へ進む。追加の後継委任でも共通の Holder 直下の履歴を使う。履歴の欠番はエラー、上限到達は警告として扱う。
- この照合では送信回数を消費しない。送信直前の選択枝・期限・権限確認と送信予約、元の署名原本と入力の拘束、既存の5回上限を維持する。停止済みの案件を別入力で再作成しない。公開設定、原日程、定足数、Job と G14 の実装は変更していない。

`repeated_failed_or_pending_ingress_leaves_a_local_turn_before_retry` と `empty_listener_does_not_skip_the_next_early_accept` で接続エラー、受信済みの巡回、空の待受を区別する。`successor_retry_yields_to_independent_role_after_restart` は永続化した送信履歴だけから、時計逆行・待機中・再送可能時刻・上限到達後の2入力の選択を確認する。`corrupt_signature_and_send_journal_gap_fail_closed` に候補選択時の欠番拒否を追加した。

4ファイルの rustfmt 構文読取、`dealer_routes.rs` の整形検査、`git diff --check` を実施。Rust 回帰の実行、実接続での遅延、プロセス再起動、連続世代交代は統合時の確認に残る。担当作業でビルド、署名、公開操作は実施していない。

## 316 DAA 隔離設定での後継回数と委任期限

基点 `492a4e5fd9`。[RFC-0006 §9.4](../rfc/0006-tb1-randomness-and-release.md#continuous-handover) の事前授権と反復準備を点検した。通常の Holder は `successor_generation` で初期割当から選択枝の認証済み後継をたどり、`Worker::next_intent` が ROLE 選出、所有者と運用鍵、先行登録、保存済み intent、署名済み回数と期限を照合する。この経路に第4世代での終端は見つからなかった。旧隔離 v2 の単世代限定や既存の有限委任を拡張していない。

- 隔離 v4 の8候補の準備では `successors` に6〜255回を指定できたが、316 DAA 試算は第7世代の期限と後継6回分の支出に固定され、証跡の照合も6回以外を拒否していた。
- 未署名の準備から事前検査、証跡の照合まで指定回数を使用する。後継 n 回なら最終役務終了は開始基点＋316×(n＋1)、証拠保持終了はその144 DAA後。各候補の席別・共同・後継の最大支払件数をそれぞれ 72n、4n、2n とし、各支払元と累計手数料の予算を確認する。旧 `unsigned_seven` と既定値の6回を維持した。観測の合格範囲は引き続き第1〜6世代と第7準備で、長い委任だけで後続世代を実証済みにしない。
- 後継7回を明示した8候補の模擬回帰で、546件の予算と第8世代までの委任を照合した。545件の予算、旧6回分の費用見積、短い鍵登録上限、設置済みの委任を別の回数で読み直す場合は拒否する。`PYTHONPATH=scripts/ops python3 -B -m unittest test_testnet12_tb1_continuous_setup test_testnet12_tb1_continuous_audit test_testnet12_tb1_isolated_holders` は59件成功。CLI の出力は模擬した。`git diff --check` 成功。
- 公開設定、合意、原期限、署名と支払処理は変更していない。実鍵、実台帳、再編・再起動後を含む実際の無人継続は未確認。親の有限委任や原資が尽きた後の自己延長は行わない。
