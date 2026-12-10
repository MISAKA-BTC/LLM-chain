# 変更案　公開T12のGC2共有calendarと既存契約の継続

2026-12-10 JSTの提案時点の記録。**採択後の正本は[RFC-0014](../0014-exec-schedule-and-capacity.md#public-t12-calendar-v2)と[RFC-0020](../0020-devnet-release-and-migration.md#public-t12-calendar-v2-adoption)。公開の具体値・発効は未設定。** 以下は当初のレビュー内容を保存する。対象は公開T12のP2・KEY06・PLAN6を導入する経路。規則採択、実装、公開profileの具体値選定、発効は個別に判定する。本案による発効高さ、出荷設定、公開受付は未設定。既知5失敗は実修正後の再実行まで未解決とする。

## 1. 解決する不一致

通常T12の前任Paramsではmergeset上限が180である。現行の公開activation検査と資金予約は、ともに隔離R11の幅10との一致を要求する。台帳からcalendarを復元する経路もcapacity行がなければ幅10を選ぶ。そこで、**公開T12の前任Paramsを維持し、公開用の新規契約に別版のcalendarを明示的に束縛する**。通常T12の最大親数、DAA、blockrate、Mass、難易度、確認条件、担保、Courtの元期限、抽選・採掘の合意規則は従来の値を使う。最小検証GC2の新規採択や公開有効化は本案の対象外である。[通常T12の上限](../../../consensus/core/src/config/params.rs)・[公開activation](../../../consensus/core/src/palw_gc2/public_activation.rs)・[共有calendar](../../../consensus/core/src/palw_gc2/shared_court_schedule.rs)・[資金予約](../../../consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs)

## 2. 提案する符号化と発効条件

公開activationをV2とし、V1のraw bytes・ID・意味を保存する。新しいframingとcommitment domainの候補は `MSKT12G2` と `MISAKA/testnet-12/TB1-GC2/public-activation/v2`。V2は既存のnetwork/genesis、監査済み前任Params/schedule/identity、bootstrap block/DAA/blue、元manifest、前任assignment/世代、未署名の初代後継assignment、Court・共有容量に、calendar規則版、DAA幅、相数、探索・保持上限を束縛する。固定順・固定整数幅のcanonical Borshと既存commitment関数を用い、未知版、重複・余分なデータ、規定最大長を超える入力を拒否する。V1の最大符号長4,096 bytesを維持できることを固定vectorで確認する。funding policyと後継規則はこの公開calendarのIDに束縛する。ID相互参照は避け、calendar規則の正規符号を先にhashし、そのIDをfunding policyとactivationの双方へ入れる。独立した旧IDを新しい規則に再割当てしない。

全presetでV2は任意かつ既定は空。配置時に前任4 DBの実選択履歴・資産・残債を照合し、nativeに前任identity、実親のblock/DAA/blueとPALW state root、発効境界、選出・未署名の初代後継を再検査する。検査成功時にだけ新行・Params・scheduleを単一の変更として反映する。検査失敗・I/O中断・重複・置換では前任状態を維持する。I17の同時追加は既存の許される遷移だけを受理する。実値を固定する主体・手順は現行の公開発効手続きに従う。[RFC-0020](../0020-devnet-release-and-migration.md)・[ADR-0020](../../adr/0020-devnet-activation-and-document-governance.md)

## 3. calendarの計算と受付

**候補値は1相幅 W = 180 DAA、相数 P = 4、原点DAA = 0とする。** この値は試験で評価する新公開契約案である。Wは発効対象の通常T12 Paramsが許すnative mergeset上界と等しいことを検査し、異なる上界には別版の審査を要する。Pを変える規則をこの初版に設けない。周期単位はDAAで、600秒のworker時計とは別に扱う。

* DAA座標 d の相は `(d / W) % P`（整数除算）。通算区画 k の予約範囲は `[kW, (k+1)W)`。W=180では179と180、719と720が別の区画になる。旧契約の両端を含む期限との交差は、`[kW, (k+1)W-1]` に変換して元の比較演算を適用する。起点、乗算、加算、減算はchecked演算とし、表現範囲外なら新規予約を拒否する。
* 同じ相の180 DAAは180個の確定markerを生まない。共有のnative markerは実候補blockあたり最大1。複数親のPALW semantic parent上で、次のblue・DAAの増分を常に180以下とは仮定しない。固定予約を主張する場合は既存のselected-parent boundsが許すすべての到達座標で、先行source・搬送・選択枝受理と**元期限**の成立が必要である。多親で上界を確定できない区間を固定予約として受理しない。PLAN6の条件付きquotaは元の7段階・元署名・先行receipt・原資を保持し、当該候補の実座標でのみ消費する。[selected-parent bounds](../../../consensus/core/src/palw_gc2/selected_calendar.rs)
* 入力する資源軸は既存の `SharedSupply` のmarker、carrier bytes、compute/transient/storage Mass、work、保持bytes、I/O、transport。marker上限は1、native Mass上限は前任Params以下とし、ordinary保護、既存Court、TB1、旧dealer/ROLE、未決材料を控除する。候補ごとに元の役務負担を一意な予約IDで照合し、軸ごとに「既存予約・保護枠＋新規需要 ≤ 対象区間の供給」をchecked演算で検査する。実候補の通常取引が保護枠を超えた軸では実使用量を優先する。保持は同時在庫、I/O・transportは明示した会計区間の量を用いる。幅を10から180へ変えても、1位置の予算や実在庫を18倍にはしない。[RFC-0014](../0014-exec-schedule-and-capacity.md)・[RFC-0018](../0018-storage-pruning-and-ibd.md)
* 旧予約のphase番号を新calendarへコピーせず、元の原点・幅・相数・範囲、又は認証済みselected edgeから実座標の競合を求める。探索は既存のCourt保護とdeterministicなphase選択順に従い、必要な全期間を覆う。最初と最後だけの空きや標本による近似を使わない。全体の計算量を制限するため、呼出し当たり最大65,536のphase検査、最大65,536 selected edges、最大128の予約位置を候補上限とし、個別profileの既存上限がより小さい場合はそちらを適用する。各旧予約と候補相の交差照合にも計算を課金し、探索上限超過や未知の旧契約では新規受付を拒否する。[phase選択と探索上限](../../../consensus/core/src/palw_state_v2/gc2_shared_phase/planner.rs)
* 実サービス不足、反証・未決資料の保全、元契約の未成功終端は通常の判断に従う。全量の所要サービスを元期限に収容できない候補は、過密区間と各軸の必要量・供給量を添えて不成立とする。幅180を選んでも、元の最遅ケースと競合を解いた結果、通常の有償Claimを受理できなければ本案の容量成立は未証明である。

## 4. 呼出し元、保存、復元の一貫性

| 境界 | V2で揃える検査 |
| --- | --- |
| config/CLI/RPC/template/native受付 | 同じcanonical descriptorと前任を参照する。quoteの対象親が変われば再検算する。既存のnative limit検査をV2の選択済みcalendarで実行する。 |
| KEY06/PLAN6、fundingとworker | 元の署名domain・契約版を尊重し、新版は新rules commitmentが対象の後継世代と元資金を結ぶ場合だけ使用する。旧署名を移植しない。実到達前の段階は消費不可。 |
| 受理・DB・reorg | 受付時のcalendar IDとその規則・前任との対応を可逆な状態行に残す。同じblock中の複数提出も単一資源を二重予約できない。undoは新規行・差分のみを戻し、redoは元blockと前任から同じID、予約、責任、金額を得る。 |
| 再起動・Pruned/Archival IBD | 未決契約が参照する全版のdescriptor、未履行予約、未決Courtと期限、支払frontierを保全し、受理時の版を再現する。欠損・hash不一致で新規受付を止める。現在の既定値で履歴を補完しない。 |

## 5. 必須の回帰と採択時の判断

1. 公開T12の通常前任Paramsと合成V2 descriptorで、既知5件の検証内容をすべて実行する。対象は前任identityとfence、完全なoverride往復と同時I17、設定置換・解除の原子性、fence列挙の非破壊性、native mass/旧common規則の改変拒否。旧V1/幅10と通常T12の組合せは別ケースで従来の拒否を固定する。公開試験をpaid-devnetへ切り替えず、元assertionをskipしない。
2. 幅179/181、不明な版、改変descriptor、異なる親・genesis、署名済み初代後継、発効直前/直後、phase切替、DAA停止・飛越、整数上限、探索予算枯渇を検査する。前任の幅10は隔離または履歴としてのみ再生する。
3. 旧・新契約の競合、Court先行/dealer先行、ordinary最大負荷、条件付きquotaの同時提出と再送、再起動・reorg・両IBDを検査する。4台で同じ親における予約/拒否理由・資産・PALW root・UTXO commitmentを照合し、発効前後で旧契約の元署名・期限・債務を照合する。
4. 採択の判断材料は、現実の最大Job、署名済み最大並列数、資料保持・移送、最遅反証、通常予約と旧債務を含む有限需要表、同じ親における最悪区間の実効供給、通常経路での正の収容例。**判断事項は W=180/P=4 の可否、計算量上限の妥当性、各資源の供給量・計数区間、公開descriptorの承認と移行起点**。判定に必要な測定値が未確定なら、隔離値や平均件数から公表値を決めない。採択後に固定版を実装・検証し、公開発効は別の判断とする。[RFC-0020の容量証跡](../0020-devnet-release-and-migration.md#capacity-optimization-acceptance)・[公開5失敗の既存記録](../../devnet/RDC_NATIVE_QUALIFICATION_20261210.ja.md)
