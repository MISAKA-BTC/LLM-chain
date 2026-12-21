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
