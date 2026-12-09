# 最小 GC2・無人 worker の実装記録（2026-12-10 JST 更新）

この文書は統合 worktree の **ソース実装と、そのまま残っている検証条件** を記録する。ビルド、テスト実行、ノード起動、実鍵による署名、実 UTXO の移動、commit、push はこの作業では行っていない。以下の「接続済み」はソース上の通常経路を意味し、実ネットワークでの成功を意味しない。

対象は [引継書](PALW_RFC_IMPLEMENTATION_HANDOFF.ja.md) と [採択された5項目](PALW_MINIMAL_GC2_COMPLETION_DECISIONS.ja.md)。経済精算は別の [役務料金の判断記録](PALW_MINIMAL_GC2_FEE_SETTLEMENT_DECISION.ja.md) に従う。T12 の既存 POSITION 容量対応とは別に、新版 Job / profile に閉じた接続である。

## 1. 通常経路の対応

| 段階 | 通常の起点と出力 | 主な実装 |
| --- | --- | --- |
| Job の経済検証 | 元 Offer の model、CCU、target snapshot、報酬 quote と実 native model 証跡を照合。既署名 Job を現在 target で再見積りしない | [fast_jobs validation](consensus/core/src/palw_state_v2/fast_jobs/validation.rs)、[EXEC quote 検証](consensus/core/src/palw_tb1/moe2_exec_close.rs) |
| EXEC の完成 | 元 lease、Ready、受理済み v2 Offer 集合から native が作る FFEXE002 と実 program carriers を一組で発行 | [resident publication](kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)、[native EXEC](consensus/core/src/palw_state_v2/fast_jobs/execution.rs) |
| 自然当選 Original | 実 selected header と semantic parent を照合した ProducerWork から seed64 + 実 prompt を導出し、通常 TIR を最後まで実行。元 Ticket target だけで判定 | [producer source](consensus/core/src/palw_fast_worker_v1/producer.rs)、[数値実行・署名](misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs) |
| Miner の CCU statement | 実受理 Original を owner が独立 replay し、実 counts / Stop / last token / TopK indices を Node meter に通して MNRJOB02 を作る | [owner replay worker](misaka/palw/remote/src/tb1_exposure/minimal_miner_vote.rs)、[gateway](kaspad/src/palw_tb1_holder/minimal_miner_gateway.rs) |
| 独立 Panel / Gate C 乱数 | 候補 freeze 後の別用途 ExecutionRoundRefV2、実 holder BGW/VSS、3席 short-freeze、実 release/certificate。元 EXEC や他役割の seed を転用しない | [独立乱数 scope](consensus/core/src/palw_minimal_randomness_v1.rs)、[native review VSS](consensus/core/src/palw_state_v2/fast_vss/review.rs)、[常駐 VSS](kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs) |
| G14 / Gate C の承認 | native が割り当てた本人だけが実 Original を full replay。四つの roots、Ticket、実測 facts と元 CCU binding が一致する場合だけ MNRAPR02 を署名 | [両席 replay worker](misaka/palw/remote/src/tb1_exposure/minimal_review_vote.rs)、[canonical trace](misaka/palw/remote/src/tb1_exposure/exec_input/history_discovery/canonical_trace.rs) |
| 承認・Miner statement の送信 | loopback gateway → bounded collector → 元 native scope 再照合 → payer の通常 lifecycle transaction | [collector](kaspad/src/palw_tb1_holder/successor_exchange/minimal_review.rs)、[funding](kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) |
| Final | 実 dual approval を確認して既存 FOW1FN01 / award reference / TB1QFW01 の3 carriers を一組で発行 | [Final helper](consensus/core/src/palw_fast_worker_v1/minimal_review.rs)、[resident publication](kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs) |
| 公開供給の開始 | native が選んだ未充足座標について実 local archive の opening を認証し、通常 0x83 supplied request と reference を一組で発行。実2 UTXO receipt と全座標充足を native が確認 | [SupplyWork](consensus/core/src/palw_fast_worker_v1/minimal_review.rs)、[公開材料 carrier](consensus/core/src/palw_tb1/panel_material.rs) |
| 虚偽 CCU の客観反証 | Terminal / interior EOS / committed TopK tile の実 opening → sealed native fault issuer が成立 → MNRFLT02 通常 carrier | [facts probe worker](misaka/palw/remote/src/tb1_exposure/exec_input/minimal_facts.rs)、[native Court 関係](consensus/core/src/palw_minimal_review_v1/court.rs) |
| 役務料金 | 実 Matches receipt の未払 allocation → native quote → 元 payer の専用 fee UTXO → 固定受益人 + payer change。cap から架空の資金を作らない | [支払 authority](kaspad/src/palw_tb1_holder/successor_exchange/funding/minimal_payment.rs)、[実 fee carrier](misaka/pq/validator-core/src/palw_carrier.rs) |
| 確認 Work と精算源泉 | 実 Court-confirmed credit を GC2 の通常 submit-certificate へ再送。新報酬 source は MNRISS02、宣言 C は nominal、後続 Award が U を控除し実 output C−U を作る | [credit collector](kaspad/src/palw_tb1_holder/successor_exchange/minimal_review.rs)、[producer source branch](kaspad/src/palw_producer.rs) |
| 後続の仕事と復旧 | 有限の署名済み Job / lease / sequence 範囲を順次処理。失敗 Ticket を再抽選せず次の実 Job へ。native reorg 後も元 outbox を読み直す | [outbox dispatch](kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/dispatch.rs)、[Original duty journal](misaka/palw/remote/src/tb1_exposure/minimal_producer.rs) |

旧 P2 の票や threshold 証明を新しい承認から合成しない。新しい確認 Work は元 Original と実 Court 終端を含む native proof による。実開示がない状態、取得容量の不足、replay の不一致だけでは虚偽 CCU の罪を作らない。数値計算そのものの反証は既存の通常 numerical Court 関係を使う。

## 2. 元契約と時刻の固定

新版 Offer の三者署名は、実入力 owner、reward Bond 本人、元 fee payer を固定する。candidate snapshot、独立性境界、役務 fee source / 固定料金 / liability、元 Original 期限、fee finalization を Offer に固定した後で仕事を開始する。CLI の prepare / 三署名 / carrier 出力はこの native snapshot を再照合する。

新 lease は最遅供給開始、実6時間公開窓、署名済み tail の全体を最初から覆う必要がある。native 条件は `profile.court.stages(review.original_deadline_ms).inclusion_end_ms <= lease.coverage_until_ms`。旧 `cycle_start + 6時間` だけの lease を worker が延長したり、受付条件を緩めたりしない。

独立乱数 policy の version は2で、candidate freeze の実 selected clock を起点とする次の8 offset を明示する。

- `exchange_end_ms`
- `complaints_end_ms`
- `reveals_end_ms`
- `consistent_end_ms`
- `ready_end_ms`
- `freeze_end_ms`
- `release_end_ms`
- `certificate_end_ms`

offset は正・有限・狭義増加で、最後の時刻が元 Original 期限より前でなければならない。worker 内に採択されていない timer default はない。交代時も元 candidate order、同じ独立 seed、元 deadline、最大交代数、元費用上限を維持する。

## 3. ローカル権限ファイル

設定ファイルの配置先は既存 holder / successor exchange の operator-owned root。以下は schema の説明であり、この作業で実鍵ファイルや権限書を生成・変更したものではない。JSON は unknown field を拒否し、目的ごとに version / domain が異なる。Hash64 は128桁 hex、consensus params / schedule の Hash は64桁 hex。署名の field order はリンク先 Rust の Borsh struct が基準となる。

| ファイル | version と主な拘束 |
| --- | --- |
| `fast-cycle-worker-policy-v1.json` | 既存 version1。genesis、params、schedule、profile、holder、DAA 範囲、sequence 範囲、lease / round / action / byte / retry 上限 |
| `fast-review-randomness-policy-v2.json` | 新 version2。元 worker authority ID、genesis、params、schedule、profile、holder、明示 purposes。旧 policy 単独で新 review 乱数を署名しない |
| `minimal-review-worker.json` | settings version3。genesis、profile、operator、workerSeed、model |
| `autonomous-minimal-review-policy-v2.json` | terms version2。本人 key、exact settings commitment、profile / schedule、有限 duty / DAA / signed / retry bytes |
| `minimal-review-gateway.json` | version3。genesis、profile、最大4個の重複なし loopback collectors |
| `minimal-miner-worker.json` | settings version2。genesis、profile、owner、元 leases、ownerSeed、model |
| `autonomous-minimal-owner-policy-v2.json` | terms version3。元 owner key と exact settings、facts を含む1 duty 当たり byte 枠、有限 duty / DAA / retry 枠 |
| `minimal-miner-gateway.json` | version2。genesis、profile、最大4個の重複なし loopback collectors |
| `minimal-review-collector-v2.json` | version2。genesis、profile、maximumPackets、maximumBytes |
| `minimal-original-producer-v2.json` | version2。model、owner / producer / supplier の seed path、有限 jobs と実 prompt、各 Job の supplier 資金条件 |
| `autonomous-minimal-original-policy-v2.json` | 新しい三者署名。terms version2、exact configuration、元3 key、params / schedule / profile、有限 Job / DAA / signed / retained bytes |
| `resident-mining-publication-v2.json` | version2。有限 leases、明示 purposes、atomic packet path、group / group fee / retained bytes / tracked claims 上限 |
| `autonomous-minimal-review-payments-v2.json` | 新しい payer 署名。terms version2、fee plan、leases、params / schedule / profile、役務金額 / tx fee / input / byte / DAA / retry の全上限 |
| `common-fees.json` と `autonomous-operation-policy-v1.json` | 既存 payer の通常 transaction authority。新 purpose token を fee plan 内で明示し、その exact plan hash を payer が署名 |
| `managed-court-archives-v1.json` | 既存資料保持・解放 authority。Original producer の archive root が明示 pairs.directory に含まれることが必要 |

### 3.1 独立乱数の追加 permit

`fast-review-randomness-policy-v2.json` は snake_case の `terms` と `signature_hex` を持つ。terms は次の順番で Borsh 化する。

`version, genesis, consensus_params, consensus_schedule, profile, holder, base_authority, purposes`

`purposes` は0が G14 / Panel、1が Gate C。1〜2個、重複なし。署名は元 holder key による Borsh terms、ML-DSA context `MISAKA/PALW/MinimalGC2/randomness-worker-policy/v2`。元 policy の finite round / action / bytes を共有し、追加 permit から別枠の資金・容量を作らない。permit がない場合は旧 EXEC を保持し、新 review purpose は開始しない。保存済み review journal からの復旧にも同じ permit が必要。

### 3.2 Original の設定と署名

`minimal-original-producer-v2.json` は camelCase。各 `jobs[]` は `offer, prompt, supplier` を持つ。`supplier` は以下を固定する。

`bond, lot, principal, maximumTotalFee, maxUntilExclusive, responseInputs[2], responseFees[2], reuseResponseChange`

元 Original fee source と supplier の2つの返答 UTXO は分離し、実 native UTXO・本人 script・予約・残額を照合する。固定された owner / producer / supplier key 以外へ委任しない。実署名 packet は Original、元 registration を含む reference、Miner FastCourt consent、Supplier FastCourt consent の4 carriers。

三者 authority の camelCase terms は次の順番。

`version, genesis, profile, params, schedule, configuration, owner, producer, supplier, notBeforeDaa, expiresExclusiveDaa, maximumJobs, maximumSignedBytes, maximumRetainedBytes`

`configuration` は settings のそのままの bytes の BLAKE2b-512。署名 message は `DOMAIN || borsh(terms)`、context は同じ DOMAIN `MISAKA/autonomous-minimal-original-production/v2`。outer は `terms, ownerSignature, producerSignature, supplierSignature`。最大512個の明示 Job を扱い、同じ Offer から二つ目の attempt / input / target を作る権限はない。

### 3.3 通常 group publication

`resident-mining-publication-v2.json` の camelCase fields は次のとおり。

`version, genesis, profile, packetName, leases, maximumGroups, maximumRetainedBytes, maximumGroupFeeSompi, purposes, maximumTrackedClaims`

purposes は `exec, original, final, supply, work_fault` の明示集合。work_fault は客観証拠の publication と、その証拠に必要な単一座標の通常 public-material request を含む。purpose の追加は configuration ID を変え、payer の新しい署名済み fee plan を必要とする。欠落 field を default で補わない。

`packetName` は operator root 内の単純な .json 名。`MISAKA_HEARTBEAT_MAD2_PACKET` はその exact path を明示する。resident publisher は別 authority の既存 packet を上書きしない。新 packet は `version, genesis, profile, payerPolicy, groupId, selectedParent, deadlineExclusive, stage, transactions` を持つ。旧 PaidPacket は byte 互換のまま。

各 group は全 members の準備、実 source、合計 tx fee、元 Job fee cap、有限 payer authority を照合してから順次署名する。全 members が揃うまで heartbeat packet を置かない。実 template の native validation を通し、local packet parser の成功だけで受理を宣言しない。

### 3.4 payer の明示 purpose token

`common-fees.json` では `outpoint: "ordinary-policy"` を使う次の entry を区別する。`assignment` は該当 worker / collector configuration または base authority ID。これらの entry は payer が署名する fee-plan hash に含まれる。

| packet token | 範囲 |
| --- | --- |
| `fast-cycle-resident.packet` | 旧通常周期の VSS / release publication |
| `minimal-randomness-resident-v2.packet` | 新しい独立 G14 / Gate C VSS / release publication。元 base worker authority ID を固定 |
| `minimal-review-resident-v2.packet` | MNRAPR02 の通常 payer carrier |
| `minimal-miner-resident-v2.packet` | MNRJOB02 の通常 payer carrier |
| `resident-mining-group-v2.packet` | 明示 purposes を持つ atomic group publisher |

役務の固定支払い MNRFEE02 は別 `autonomous-minimal-review-payments-v2.json` による。旧 one-output fee authority から service principal を払わない。quote の input、payer key、受益人、固定役務額、tx fee、全 payer change を再照合し、実 Matches receipt と実 UTXO の両方がある場合だけ署名する。quote の tx fee=0 は read-only 見積りであり、実支払権限ではない。

## 4. 署名 journal・容量・分岐復旧

- Original は固定 Offer scope ごとに `.started`、`.numerical`、`.outcome` を保存する。勝敗の後で target や seed を替えない。同じ journal と元 native binding の場合だけ同じ signed bytes を再送する。
- 事前の duty journal は有限 Job 数、署名 bytes、保持 bytes を消費する。失敗 Ticket、プロセス再起動、branch の切替でこの枠を未使用へ戻さない。
- 全 Position tile archive を保存するため、四つの tree の material bytes に加えて、元 Job の最大 position 数 × signed max_position_tiles × 既存 record 上限を保持枠に含める。JSON の固定 framing、token decimal、readout hex の分も含める。
- ProducerWork が返す class / input / scratch と context / layout / base / frame / proposal の複製は native allocation lease を保持する。容量不足は retryable であり、不正判定や成功 receipt に置き換えない。
- `original-<claim>.jsonl` / `.tiles` は実数値 trace。既存 opening_journal と managed Court archive の対象として保存し、単純な wall-clock や元 DAA 経過だけで削除しない。
- G14 / Gate C は元役割・割当・source の intent と実 replay facts を先に保存し、同じ duty の異なる statement を拒否する。承認未了を理由に同一 duty の追加署名を作らない。
- collector は元 statement / credit を逐次 durable journal に保持し、native 受理が見えた場合だけ完了扱いにする。branch rollback では immutable journal から再観測する。
- FastVss の outbox index は修復可能な cache。署名済み逐次 journal の gap、別 scope、重複 action を拒否する。受理・期限切れの RAM 観測だけでは署名 bytes を削除しない。
- Resident publication は、未受理の active group を優先して再送する。他の stage が次々と packet を上書きして一度も採掘されない状態を避ける。metadata parent の更新で各 transaction を再署名しない。
- Atomic group の待ち中も role fee、review statement、VSS の通常 outbox を継続する。有限 group / byte / tx fee / source cap が尽きた場合は明示した停止理由を返す。

## 5. CCU 反証 worker の範囲

facts worker は元 native Original と署名 facts、元登録 TIR を取得し、1回の poll につき一つの局所関係を確認する。終端は Answer 最終 token と Trace End、途中 EOS は非終端 Answer、route は該当 occurrence/node の64-lane tile を扱う。

直接または local archive から得た bytes は元四つの root へ認証する。公開材料が足りなければ、通常 QF1PREQ1 mode0x82 の単一座標 request と元 award reference を quote する。native が既に受付済みの request を重複で作らない。欠落した supplier 応答を CCU の罪へ変換しない。

MNRFLT02 は native の `verify_native_work_facts_fault` が sealed fault を発行したものだけを通常 payer group へ渡す。最終的な受理時にも Court の時刻、元 source、各署名者の本人責任 lot、客観関係を native が再確認する。署名していない役割へ責任を広げない。uncommitted TopK や既存 proof サイズを超える program を局所証明に偽装しない。

## 6. 観測と解放

成功の観測元は native accepted Original、両席 receipt、実供給 receipt、実 Court 終端、実 fee debit、実 maturity receipt。ローカル送信成功、推論終了、source quote は成功 receipt ではない。

自然当選 Final の間隔は実 native Final の selected clock を使う。同じ block / blue score に複数の異なる Final がある場合の間隔0を許し、同じ claim の再観測を重複計上しない。target の変更や強制的な当選によって測定値を作らない。

資料解放は元 terminal / pending-pin と managed archive authority を参照する。6時間公開窓や timely 未決 filing が残る資料を、新しい Job の領域確保のために削除しない。容量が不足すれば新 Original の開始を止め、既に始めた duty と受理済み duty の drain を続ける。

## 7. source tests と残る検証

今回の worker source tests は、outbox の同一署名復旧、fork / gap / scope 改変拒否、Final 重複と同 block の0間隔、明示 purpose 追加による authority ID 変更、旧 VSS authority 単独での新乱数署名拒否、単一座標 request の claim / nested-coordinate / mode 固定、Original duty の retained budget と再抽選拒否を対象とする。**これらは作成済みで、実行していない。**

parse-only は rustfmt `--emit stdout --config skip_children=true` で行い、ソース SHA-256 の前後一致を検査する。結果は [worker parse audit](PALW_WORKER_PARSE_AUDIT_20261209.json) に記録する。これは構文確認であり、型・依存・feature・リンク・動作を保証しない。

ビルド許可後に必要な検証は以下。

1. core / remote / kaspad / validator / CLI / RPC の通常 feature と採択 profile による型検査。特に追加 native proof の寿命、Borsh codec、ML87 引数、薄い read API の対応を確認する。
2. 認可済み隔離環境で、実 v2 Offer → EXEC → 自然当選 Original → owner facts → 独立両席 replay → Final → 実供給 → 実6時間 Court → credit / maturity / reward を一巡させる。
3. 各 durable boundary の直前・直後で再起動し、同一 signed bytes、元 source、有限費用、atomic group、branch rollback の復旧を確認する。
4. 正常 CCU を誤拒否しないこと、虚偽 Stop / EOS / route には実 opening が必要なこと、成立した反証が Miner と実 Matches 署名者の native lot だけを回収することを確認する。
5. supplier の未供給、片席無応答、交代上限、元 deadline、fee-finalization 後の遅延 payment、0 issued source 不要、資料未決 pin、容量不足時の drain を確認する。
6. 複数の自然当選 Final を実 native receipt で観測し、最大間隔と0間隔・重複除外を確認する。平均目標10分は乱数上の期待値であり、測定前に達成と記載しない。

## 8. 名目 source と既存 coinbase 配分の接続

MNRISS02 の名目 subsidy C は、新 profile と source marker を native が認証した mergeset 内の source に限り、旧 subsidy carve を適用せず worker base の全額として扱う。Award の native proof で再確認する U を発行前に控除するため、実出力は C−U となる。使われなかった source は C 全額を withholding する。通常 fee と finality fee の既存配分、他 source の既存配分は維持する。

[coinbase renderer](consensus/src/processes/coinbase.rs) の既存公開関数は空集合を渡す wrapper として残す。新しい expected / compare / validator-pool 関数には同じ `MinimalSourceBlocksV1` を借用して渡す。この集合は一時 workspace の NativeDemandLease を保持し、永続化される BlockRewardData の codec は変更しない。通常 template、UTXO compare、template projection、receipt template を同じ経路へ接続した。

[coinbase source tests](consensus/src/processes/coinbase_minimal_sources_v1.rs) は、92/8 と従来の複数役割 carve の両方で、blue / red / non-DAA / round が混在する場合の名目 C、U 控除、旧 fee 配分、旧 wrapper の一致、build / compare の一致を固定する。複数 source の u64::MAX 名目額を先に withholding してから加算するケースも作成した。これらも実行していない。

名目 C が 0 の正当な floor result では、source / Award を作らず、元 Original の期限に従う既存未発行予約の解放を待つ。worker は quote を読み、template 作成・署名・fee 送信の前に source 処理を止める。request は元 selected parent に限定され、親が進むと旧 request は無効になる。resident の後続 Job 巡回は Award を待たず継続する。予約解放を報酬発行や新しい I17 成功権限として扱わない。
