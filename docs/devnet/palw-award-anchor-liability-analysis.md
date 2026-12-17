# G14 Final 後の PALW 受賞と責任解除の不整合

2026-12-05 JST。現行 RFC・ADR と Mac Studio の隔離 Devnet 候補 `ebf9a3030037ed22d88fed733e725611d37adb83` を対象に、ソースと保存済み4ノード証跡を照合した。以下の修正候補は未採択。

**結論。** この枝では、元 Ticket が受賞可能になる前に、元の Miner・Panel 責任 lot が解除された。認証済み後続アンカーを必要とする受賞処理、後続 Claim を締め出す Court 予約、Final 時刻を基準に解除する責任台帳が、それぞれ独立に進む。今回の設定では、元の責任を保ったまま受賞に必要な後続仕事を成立させる経路がなかった。DAA を加速してもこの順序は変わらない。

## 1. 受賞で後続アンカー30件を要求する根拠

[現行 RFC-0011 §3](../rfc/0011-gate-c-and-consensus-credit.md) は、成功 Final を新規仕事の認証根拠とし、各効果に必要な成熟を引き継ぐ。[RFC-0015 §2・§5・§10](../rfc/0015-dag-blocks-and-settlement.md) と [ADR-0015](../adr/0015-dag-awards-and-settlement.md) は、受賞時の成熟、受賞ブロックの原子的な会計、後続認証による決済 frontier を区別する。これらの節から、事後 Court 付き FOW1 の**受賞時**に一律30件を課す数値根拠は確認できなかった。

実装上の30は [`PALW_T12_SETTLED_ANCHOR_DEPTH`](../../consensus/core/src/config/params.rs#L11541)。コメントは、旧方式の当選 attempt と licensed Panel による認証を前提に、heartbeat だけで経済期限を進めることを防ぐ試験用の初期値だと説明する。旧 fleet の約10 DAA／Final という実測も根拠にしている。G14 一席方式の認証頻度・安全性や、事後 Court 契約の受賞可能期間から再導出した値は確認できなかった。経済効果に認証済み後続仕事を要求する目的は現行設計に残る。30件の値・適用先・起算点には新契約向けの明示的な決定が必要になる。

## 2. FOW1・G14 Final がカウンターを更新する経路

- G14 承認と Final は別の段階。選択枝の `SuccessFinal` が公開 Final receipt と attempt・work の一回帰属を書き、work receipt に `settled_attempt_finals` の基準値を保存する。同じ attempt・work の再帰属を先に拒否する。[公開 Final の fold](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs#L3408)
- 対象 Mac 候補では、事後 Court 契約の公開 G14 成功 Final に限り、`G14SettledAnchors` が有効なら、基準値を保存する前に `settle_anchor(daa, true)` を呼ぶ。カウンターを1増やし、アンカーの DAA を ring と可逆差分に記録する。対象は特定の隔離 genesis の DAA 261以降。元 Final は DAA 258なので基準値0のまま。コード接続は確認済みで、後続 G14 Final による実台帳上の増加は未観測。[発効条件](../../consensus/core/src/config/paid_devnet.rs#L87) · [規則選択](../../consensus/core/src/config/params.rs#L5607) · [更新処理](../../consensus/core/src/palw_state_v2/transition_builder.rs#L4319)
- 同コミットの通常ネットワークでは当該フラグが `Disabled`。事後 Court 付きの公開 G14 Final 分岐には、この隔離差分に相当する通常網向けの加算がない。従来の attempt の license・basis 到達と、互換 FOW1 の `commit_fow1_final_v1` に加算経路が残る。後続アンカーが必要な効果について、現行 G14 を認証根拠にする RFC-0011 の要件と実装の接続に不足がある。[旧認証の fold](../../consensus/core/src/palw_security_certification_fold_v1.rs#L785) · [従来の license](../../consensus/core/src/palw_state_v2/transition_builder.rs#L9761)

## 3. 旧成熟条件が新規受賞へ残る位置

`Fow1CertificationSubjectV1::certified_payment` の事後 Court 分岐は、選択された元 Final、Miner、受取先、仕事・attempt、一致する Court と認可を照合し、`bonded_final_daa` を設定する。これにより `check_release` の旧経路の責任期限経過待ちは適用されない。一方、`moe3_award::apply` は新契約にも共通の `check_anchor_maturity` を親状態と適用中の状態の両方に適用し、その先で原資・予算の消費と出力の会計を行う。決済完了を検証範囲から外しても、現行コードの受賞入口には成熟検査がある。[支払い認証](../../consensus/core/src/palw_security_certification_v1.rs#L536) · [成熟検査](../../consensus/core/src/palw_security_certification_v1.rs#L409) · [受賞の fold](../../consensus/core/src/palw_state_v2/moe3_award.rs#L581)

深度が設定された場合、基準値との差、DAA 上限、直近アンカーの有無を共通の vesting 述語で評価する。無アンカー期間によって有効深度が `None` になったときは、受賞側が明示的に拒否する。アンカー差による拘束には `2 × window_court` の上限があるため、常に30件が絶対条件ともいえない。今回の解除境界 DAA 4,042 は Final DAA 258 から6,000 DAA以内で、かつ後続アンカーは0。解除前に上限や件数を満たす余地はなかった。[有効深度](../../consensus/core/src/palw_state_v2.rs#L2636) · [二時計の上限](../../consensus/core/src/palw_panel_var_v1.rs#L261) · [vesting 述語](../../consensus/core/src/palw_vesting_v1.rs#L492)

**判定。** 旧方式に由来する30件の成熟述語が、新方式の受賞に共用されている。現行 RFC は受賞にも成熟を要求するため、検査全体を不要と断定する根拠はない。設計上の未解決点は、新方式で受賞時にどの成熟を要求し、後続認証で保護する効果をどこまで決済側へ移せるかにある。

## 4. Court の専有予約が後続アンカーを妨げる経路

[RFC-0014「分割反証の予約」](../rfc/0014-exec-schedule-and-capacity.md#分割反証の予約) は native Court マーカーを1ブロックにつき1件とし、保護区間が重なる登録を Mass に余裕があっても待機させる。CLI が事前検査し、EXEC close の fold が選択枝上で容量を予約する。既存予約の hard 当日まで、または資料義務が残る間、`remaining_winner_rates` は専有マーカー競合を返す。Final は事後申立の終端と責任の早期解放時点を更新するが、このサービス区間を短縮しない。[CLI の登録検査](../../misaka/apps/cli/src/paid_registration.rs#L404) · [受理時の容量予約](../../consensus/core/src/palw_state_v2/private_moe2_settlement.rs#L89) · [専有検査](../../consensus/core/src/palw_winner_service_vector_fold_v1.rs#L214)

元 Original は DAA 250、hard は 12,489。次の非重複 DAA は **12,490** で、残存義務や正規 EXEC 日程によってさらに遅れる。資料取得枠6,872 DAAはこの契約では 859 opening × 2申立枠 × 2手順 × 2 DAA。前の応答への依存を許すため、in-flight 16でもこの下限は縮まらない。heartbeat は DAA を進め、成功 Final のカウンターは増やさない。これにより、新規 FOW1 をアンカーに数える隔離版でも、元の責任期間中にその通常経路を利用できなかった。これは Court 保証のために採択された制限の処理能力上の帰結。[局所資料の期限検査](../../consensus/core/src/palw_tb1/winner_capacity/local_evidence.rs#L52) · [DAA 702で4ノードが確認した予約](../../../mac-devnet-final-calendar/four-node-award-service-clock-1409.json)

## 5. Ticket が未消費のまま責任 Bond が解除される理由

元 Final は DAA 258、事後申立の最終包含は 258 + 3,783 = **4,041**。成功 Final で `schedule_final_release` が Miner・Panel の期限索引を4,042に移す。`sweep` は適時の申立に伴う追完権、未決義務、対象レビュー、未回収を検査し、継続理由がなければ `release` を実行する。この解除判定に受賞 receipt、元 Ticket の消費、後続アンカーの成熟は含まれない。元の責任と別の EXEC 予算上の liability 数値が残っても、Panel を含む元の責任 lot が復元されるわけではない。[責任の予定更新](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs#L36) · [解除判定](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs#L526)

4ノードのヘッダーに結合する実台帳では、DAA 4,042・blue 8,089が直前の拘束を参照し、直後のblue 8,090が両 lot の解除を参照した。各拘束は1,778,248,056,000 sompiから0になった。DAA 5,305では元の EXEC close・Original・Final が選択枝内、アンカー0/30、Ticket 未消費、元の報酬予約444,562,014,000 sompiは open/live。SmolLM2 の現行 epoch 配分は有効で producer の手数料候補も見つかった。これは責任終端と報酬予約が独立して進んだ実例。ソース上の成熟拒否と元 lot の解除を確認したが、成熟を通過した場合にこの状態でどの後段検査が最初に失敗するかは未実証。[解除の証跡](../../../mac-devnet-final-calendar/original-bond-release-boundary-4042.json) · [元予約の証跡](../../../mac-devnet-final-calendar/original-ticket-unused-at-5305.json) · [4ノードの成熟・配分](../../../mac-devnet-final-calendar/original-award-recheck-5304.json)

[RFC-0009 の事後 Court 契約](../rfc/0009-court-and-claim-final.md#新規有償契約のg14-finalと事後court2026-12-04-採択公開未有効化) と [ADR-0009](../adr/0009-bounded-court-and-verification-gated-final.md) は、正常時の早期 Final、約1週間の申立可能期間、その後の義務に応じた責任終端を定める。各規則単体では実装の動作を説明できる。組合せでは、少なくとも今回のプロファイルで、同じ契約のもとで「受賞後にも元の責任を維持する」正常経路に到達できなかった。責任終端を前倒しで待つことや、解除済み lot の再予約でこの不整合は解消しない。

**実装の拒否条件と今回の実証条件。** `fow1_public_final_cut` は Final 受付時に `post_final_lots_backed` を呼び、元の両 lot の保持、残額、名義、責任期限を確認する。受賞時の `qf1_award_court_ready` と事後 Court 版の `certified_payment` は、保存済み Final と現時点の Court を確認する。そこで両 lot の検査を再実行する経路はない。成熟通過後の `moe3_award::apply` の担保検査は、元予約の資金 Bond の総担保、他の債務、予算エンジン上の拘束期限を調べる。予算行に open claim があればその拘束期限は `u64::MAX` と扱われ得る。Panel の元 lot が解除された事実をこの検査が直接拒否するとはいえない。したがって、確認済みの実装上の受賞拒否は成熟、現在の Goal を満たせない根拠は元の両 lot の解除。成熟成立後の受賞可否には、原資・予算・Court・選択枝での検証が別途必要になる。[Final 受付](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs#L491) · [役割別担保の検査](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs#L214) · [受賞時の Court 検査](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs#L2520) · [受賞時の予算担保](../../consensus/core/src/palw_settlement_liability_fold_v1.rs#L155)

## 6. 受賞できない場合の現行終端と修正候補

| 対象 | 現行経路 |
| --- | --- |
| 元 Ticket・報酬予約 | 元の quote 終端は DAA 33,013。 `Moe2ExecBound.expires_at = 33,014` 以降、`reservation_status` が利用を拒否し、`release_due → forget → close` が元期限の索引に従い live/open の予約を終端する。別の会計窓はその窓の規則で解放する。期限切れを受賞による消費として記録する必要はなく、本件で消費記録はない。失効は現行コードからの予測で、実台帳では未到達。 |
| 責任・資料・Court 容量 | Miner・Panel の解除は上記のとおり。未決義務がある場合は元期限まで延期し、必要に応じてその後も継続する。資料は hard と資料終端、未決義務、受賞等の参照条件に従う。容量枠と保持 stock は別々の終端に従う。 |
| 報酬・POSITION | 未受賞のため受賞出力・配分は未生成。受賞済みの保留市場 leg を扱う MOE3 の期限処理は受賞 receipt を必要とする。未受賞 Ticket の予算失効を、その市場 leg の burn として扱わない。 |

[予約の利用条件](../../consensus/core/src/palw_model_market_v1/moe2/award_reference.rs#L87) · [予算の期限処理](../../consensus/core/src/palw_bond_budget_v1.rs#L2207) · [Court 枠の解放](../../consensus/core/src/palw_court_capacity_fold_v1.rs#L822) · [資料解放](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs#L2757) · [受賞済み市場 leg の期限処理](../../consensus/core/src/palw_state_v2/moe3_award/market_expiry.rs#L149)

### 修正候補

1. **受賞資格と後続認証による経済確定を契約版で明文化する。** 30件の具体的な安全性目的を fork choice・受賞・発行・外部支出ごとに割り当てる。後続認証を不可逆な経済効果の条件とする設計なら、受賞は正規 G14 Final、元 Ticket 固有の成熟、未決 Court・責任・資格・資金を検査したうえで、元 Ticket を一回消費し、原資を拘束済みの出力として原子的に計上する。保護対象の出力や POSITION の支出可能性は認証済み frontier まで保留する。二重消費、reorg、後発の裁定、第三者への影響まで規定してから採択する。現在の検査を単純に削除する案ではない。
2. **受賞自体にアンカーが必要なら、通常の G14 から接続し、時間制約を受付前に検査する。** 受付時の契約と発効境界を固定し、同じ成功 Final を一度だけ加算し、reorg・IBDで同じ差分を再現する。先行枠、必要な後続仕事数、認証停止時の扱い、元責任期間、賞の受付上限が整合するかを確認する。責任の約1週間を経過待ちにせず、必要な成熟が責任期間内に到達し得ない構成の新規受付を防ぐ。30の数値は新しい認証頻度・安全性を基に検証する。
3. **Court の共有容量は期限別に確保する。** Claim 別の責任と資料保持を維持し、反証の最大分割数、前後依存、搬送マーカー、Mass、検証量、包含余裕を別々に見積もる。最遅の適格申立を含め、同時に発生しても期限内に収まる非重複の搬送枠を予約する。同一ブロックの単一マーカー制限を維持するなら枠の重複を拒否し、複数マーカーを採るなら順序、検証予算、部分失敗を仕様化する。
4. **未受賞の正規終端を明示する。** 将来の契約版では、有効な責任を必須とする受賞可能期限と、未受賞の明示的な終端理由を定義する。期限に達した未消費権の受付停止と予約解放を一回記録し、賞・市場 leg を発行せず、未決異議・資料・回収は元契約の期限まで追跡する。同じブロックでの受賞と失効の優先順、undo/redo、pruned import、再送拒否を検証する。既存の署名済み契約と lot を事後に変更する根拠にはしない。

候補1と2は、どの効果に後続認証が必要かによって選ぶ経路。候補3と4はどちらにも必要になり得る。検証では、事後申立期間内の正常受賞、後続認証が成立しない場合の終端、並行する正当な最遅反証、同一 Ticket の再消費拒否を対象とする。

本分析で行った変更はこの Markdown の追加のみ。実装変更、ビルド、ノード操作、ブロック生成、新規 Claim 発行は行っていない。
