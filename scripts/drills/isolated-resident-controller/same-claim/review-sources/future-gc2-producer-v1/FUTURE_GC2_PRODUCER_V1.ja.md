# Future / GC2 の native producer witness と実本文継続 — 統合説明（同一 cohort の独立 offline 承認）

## 対象

既存 P2 / live a614 の通常 native 経路に対する Python controller の新バージョンです。Gen5 の現用 v9、元の helper、元の失敗・送信・採択 receipt は変更しません。この資料作成時点ではローカル source と offline fixture のみで、Mac の helper 配送、native 実行、署名、送信、clock 更新、capacity/GC2 worker の実設置は行っていません。全 node / Miner / Panel 鍵は同じ利用者が所有する functional/accounting test であり、実管理者の独立性を示すものではありません。Minimal の bootstrap lease / setup はこの P2 経路の前提に追加しません。

固定 source manifest は `FUTURE_GC2_PRODUCER_SOURCE_MANIFEST.json`、SHA-256 `a717bac56c70a7a875e27bbacf31f57c92e6792633cc60784643232e3cc0ebe7` です。manifest の `STAGED_NOT_EXECUTED_NOT_YET_APPROVED` は凍結時の記録として保持し、後の独立承認は別 receipt に記録します。

## 必要な変更と native 側の根拠

Native の `getBlockTemplate` は node ごとの proposal です。各 node の cache は独立で、weighted selection の結果や順序を全4台で同一にする契約はありません。さらに native heartbeat miner は transaction を必須指定した permit で template cache を消して新しい proposal を得ます。そのため、review 時の Node1 proposal と後で採択された本文が常に同じという契約もありません。新 controller は proposal、当該 edge で包含を認める集合、実際に採択された本文を別々に保存・検証します。

根拠は既存 `producer_template_01` の native miner/cache source、および `future_eligibility_audit_01/FUTURE_GC2_PROPOSAL_WITNESS_BOUNDARY.ja.md`、`GC2_NATIVE_EXCLUSION_SOURCE_RULES_01.ja.md`、`GC2_PROFILE_VERSION_BINDING_01.ja.md` と各 source reference です。mining・consensus の実装を変更したり別経路で block を作ったりする変更ではありません。

### 全4台で共通に要求するもの

現在の selected parent、actual next blue/DAA、full pending wire/fee set、public funding と native UTXO read、process identity、clock/origin、native source/candidate identity を要求します。Node1 の CLI による native heartbeat producer と、他3台に同じ producer 設定がないことを確認します。既存の Darwin NUL argv/environment parser を再利用し、`KASPAD_PALW_HEARTBEAT_MINER_ADDRESS` の名前だけを追加して存在を拒否します。秘密の environment 値は receipt に追加しません。public process identity は前後でも比較します。

元 P2 profile の public 980 bytes と SHA、magic `MSKGC202` と Borsh version2、全4台の実 argv、および actual RPC profile view を結びます。RPC view の `version=1` は API view version であって manifest version ではありません。GC2 の recognized conditional service はさらに actual PLAN6 / DEAL2 / profile / reservation / slot / round / stage と結びます。

### 有限の Node1 witness

候補を包含できる TB1 worker は、その現在親・actual next clock の本物の Node1 proposal に byte-exact に現れる必要があります。単一の proposal で全候補が同時に見えることまでは要求しません。追加観測は最大8 proposal、追加間隔1.05秒、次の read 開始は開始後10秒未満です。この10秒は実行中の RPC を割り込ませる wall timeout ではありません。各 RPC の既存 timeout は残ります。cache clear は行いません。各 raw proposal は append-only に保存し、coverage 不足や drift は追加の edge を開始する前に HOLD evidence として保存します。

観測回数を増やせば必ず全候補を見られる、という保証はありません。とくに GC2 の最終 template filter は reservation / last-served / txid / stage の deterministic rank で一件を残すため、同じ parent にある全GC2を何度でも観測できるという前提は誤りです。その場合は以下の狭い native exclusion を使い、未目撃 packet を admitted にしません。

### GC2 の二つの typed mode

1. **実 proposal で目撃した GC2 を required anchor にする。** その packet の現在の full source / stage / journal / funding / actual producer witness を検証し、native permit がその ID を必須にします。native consensus の recognized GC2 service marker は一 block 最多1なので、同 edge の他GC2は allowed body から除外します。
2. **実 proposal で目撃した非GC2 lifecycle を required anchor にする。** loaded profile version2 と recognized conditional GC2 service を検証し、当該 actual lifecycle と GC2 の同居を禁止する native bandwidth rule に結びます。ROLE close は実際の ROLE close anchor を優先し、GC2への代替は行いません。

どちらも excluded GC2 の full wire、既知 family、元 sponsorship input、journal、signed stage window、reservation/round/current status を検証します。`nativePayloadAdmission=False`、`nativeInclusionAuthorizedThisEdge=False` を保持し、allowed body、accepted inclusion、paid effect の権限を与えません。native status のみを full payload admission に読み替えません。native stage waiting / eligibility / source drift は HOLD のままです。

## Primary ごとの authority

| Primary | 必須 authority |
|---|---|
| 通常の送金 | native subnet、empty payload、exact reviewed intent、現在の native/public funding、fee一致 |
| KEY06 | exact `successor-key06`、元4seatの signed packet / 12command / owner output / quote / allocation の再構成、現在親で全4台の full-payload `tb1-key-binding-preview` |
| native paid group | actual stage / observer receipt / job の元の意味検証、pending group 全体が1つの本物の Node1 proposal に現れること、native complete-group preview / marker |
| ordinary C1 | 別 C1 controller と reader の authority が必要。GC2 worker165の一件に呼び替えない。C1専用最終 consumer の独立 graph は別配送 |

KEY06 の helper は `native_key06_primary_authority_v1.py` SHA `98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0` に固定しています。4件のうち1件だけ採択された後も元の署名済み evidence を保持し、未採択の3件は次の実親・actual next DAA/root で再検証します。unknown lifecycle、opaque native-subnet payload、kind の ordinary への読み替えは拒否します。

## 実本文からの inclusion / continuation

全4台から read back した native selected body が byte-exact に一致すること、coinbase が先頭に一件であること、各 ID/wire が pre-edge の認可集合と一致すること、required anchor が実際に含まれること、既包含IDや新着未認可IDがないことを検証します。paid group は実本文で全部またはゼロであり、当該 group の actual coinbase marker を全4台で確認します。GC2の service marker は最多1です。

`actualTransactions` / `actualTransactionIds` が包含履歴の根拠です。preproposal の集合・順序は比較用 evidence として保持します。`proposalMatchedActualBody` は集合だけでなく順序も一致した場合にのみ true です。paid controller は `nativePermitRule`、mutable `actualIncluded`、retained primary intents、paid group descriptors と actual marker callback を最初の observe より前に設定します。

`past_chain` は保存された edge receipt の producer、原本 before/after、actual wire/ID/order、required anchor、全4台 selected native body、paid marker をもう一度確認して包含履歴を作り直します。観測済みだが除外された packet を `issuedTransactions` に保持することは、包含や paid effect を認めることではありません。GC2依存 input の再利用は実際の accepted lineage と同slot/reservation、後続 payment receipt の条件を引き続き要求します。

元の two-proof-child、全 primary 完了、最後の whole pool empty、4台 selected acceptance、native paid events は維持します。CHO後も proposal が空かではなく whole actual pool が空であることを要求し、実 inclusion から2 childで停止します。子の予算、fee、ROLE/CHO/GC2 signed windows と exclusive beforeBlue/beforeDaa を延ばしません。

## 固定した新 source

運用時の basename はすべて `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/` 下です。repo の同名 archive は参照用であり、runtime の exact E path を勝手に書き換えません。

| 新ファイル | SHA-256 |
|---|---|
| `native_worker_producer_policy_v1.py` | `ebcd7e15b920c361afc734504b436a9d79a8d98bb9e92a251c85dfe6c25472bc` |
| `native_worker_eligibility_future_v2.py` | `b214b601a996b64f30fe10dbd9a24065f651760f9429c1919a5378cee4a2f354` |
| `native_gc2_worker_packets_v2.py` | `597afafaeb40e2f1bd62fcbc7118e148ef34a3d92a1675c6b19a6e31d269ab57` |
| `prepare_native_worker_scope_future_v4.py` | `ecb8a5b2603e92c94ca4be9644a20f065a802aff6be49583c5b56b32a481d0cf` |
| `prepare_native_worker_scope_gc2_v3.py` | `489ebf86ccd3afb464364d1f671fe3e942165d3d41b68b4fbfc384dff1cd3f55` |
| `advance_same_claim_workers_future_v6.py` | `2c59eebe65e0d5cbe68dde09d150e6687b523a60f07b2c819ef52b597972e9f3` |
| `advance_same_claim_workers_gc2_v5.py` | `8ddb181734ead6a0f1efd88cf29151482353ab6ddd8fab1a8291eaa4dd8ea36c` |
| `advance_same_claim_paid_groups_v7.py` | `10da21098cff82a7e3385a145070ef2e51751d9b258c02fb7652940f0384c60d` |
| `advance_same_claim_paid_groups_gc2_v5.py` | `b7f874873dab8d4b74c4e082fb3ca80e6c82450a8ee951bdb2cf283b840ccc2e` |
| `prepare_native_paid_group_plan_v6.py` | `0a31ae6d0063f57b7f79df4a47103053486e0b8df872812c2e31ac3688d3efcc` |
| `prepare_native_paid_group_plan_gc2_v5.py` | `fa5aec97da442740bff17553c1905926d3b982f27cf3b9b9287ed9e5a366dabf` |
| `prepare_future_empty_plan_v5.py` | `d5b9e5abe8a029740f32a4683f30a121efd6f5b4e1dfb8c55cabbabf02469601` |
| `prepare_gc2_empty_plan_v5.py` | `af7b5521c2bd727fa01865b8077ced283c2b071cb6ed550ca5bc6948b0f4faa2` |

## 既存の固定依存

- current runtime reader: `restart_same_claim_gc2_v2.py` SHA `4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060`
- current base: `advance_same_claim_current_gc2_v2.py` SHA `e6e0f8f0dd03c41e16b112a475b5dd53a1d75934147ef7b16eacba413a1325d8`
- observer scope: `native_paid_observer_scope_v7.py` SHA `ffe05f7f51b21c452548905dc51742ee19adb893f2d12c8b417a6b790481028a`
- native read retry: `pace_to_native_read_retry_v2.py` SHA `b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19`
- wire codec: `native_worker_wire.py` SHA `034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d`
- KEY06 authority: 前記 `98fb…`。別 qualification bundle の承認済み同じ bytes が必要です。

capacity17 bundle の manifest `559daa029810925206374d67016a00c113050236c4d615a20a498e6a255a5d8b` を predecessor として保持します。この13本だけでは capacity の実採択、GC2 runtime-install の実完了、次 cohort の実 worker routes、native accepted job/Claim/Final/Ticket を作りません。

## 実行接続

worker controller の CLI は `review|execute --plan <actual-file> --plan-sha256 <actual-SHA> --out <new-E-directory>` です。execute はさらに `--review <new-review.json> --review-sha256 <actual-SHA>` を要求します。paid controller も同じ review / execute 形です。新 helper の review と receipt は新 helper の identity を持ちます。古い helper の review や operation を新 helper の成功として付け替えません。

各実行前に、実際の current runtime、actual worker scope、必要なら actual observer scope と signed stage/submit receipt を用いて新しい plan を作ります。helper 自身が validation→fleet の順に lock を取るので、親から同じ flock を保持して child helper を呼ぶ形にはしません。native/writer の所有者は root の一人だけです。

future KEY06 planner、future fee coordinator、tail-funding、C1 controller の consumer pin は別 qualification bundle でこの tuple に接続します。consumer の reference graph が一致するまではこの13本を live 経路として選択しません。特に late C1 の original installed job と current cohort は別の意味を持ちます。現 scope_gc2_v3 は同じ installed assignment の165 worker authorityを維持し、late C1用の専用 scope 接続なしに拡張しません。

## 検証範囲

- Author paid graph: 実 `scope_context` → context construction → worker observe → real policy/authorization → native group gate → one-child receipt → actual marker/inclusion → two-tail acceptance → `past_chain` / continuation。future / GC2 両方24件、現 final sourceでPASS。
- Author KEY06 hook: 両 exact worker → real funding/wire → exact helper import/hash → full retained replay → actual `native_four` の4 RPC transport → current typed proof。current4→remaining3 と未知 lifecycle等の26件PASS。
- 独立最終結果: paid graph24、policy86、KEY06 hook26、GC2 current-source/exclusion40、合計176/176 PASS。対象は前記 a717 manifest の13本、policy `ebcd7e15…` と KEY06 `98fb1db6…` です。source bytes不変、禁止API試行0。GC240は actual worker.authorize→route/source→native_four/public_rows→native preimage/aux-root decoder→journal→allowed/actual body を通し、同reservationの2 Readyのうち目撃1枚のみを許可、他方はsource検証済みexcludedと確認します。
- 独立レビューの主記録は `INDEPENDENT_FUNCTION_GRAPH_REVIEW_01.ja.md` SHA `967888d2b35de926db0c47dd378fe3b1dbd3b69323febcdcccbc13990e869edb`。各 reportの exact hash は配送manifestに記録します。初回 draft/reportも削除せず保持します。

保存済み actual public scope / 61fee source proof / profile / source bytes は `saved_scope_fixture_01` と各 manifest で区別します。paid packet・未来 block/acceptance・GC2 installed rows・KEY06 signed packet/command records は明示した synthetic transport fixture です。実 Python validator / codec / policy / replay を成功stubに置き換えず、file/runtime/kernel/RPC/single-child transportだけを fixture にします。グローバル native/process/network API は禁止し、署名・送信・clock更新は0です。offline PASS は実 native admission / acceptance / settlement / POSITION を意味しません。

## 未解決の実経路依存

次の状態は実 read-only review と通常 native action の証拠が必要です: capacity adoption と same-source current context、installed worker routes / original source / job、必要な pending source、実 Node1 witness、signed stage窓内の包含、4台 selected acceptance、paid event、same Claim MOE3 と POSITION。証拠が不足すれば HOLD し、Pythonから protocol state を補完しません。native selection の throughput や次stageへの到達は保証しません。

### 同一 cohort 承認の実際の限界

この13本で旧jobを次cohortへ読み替えることはできません。shared GC2 scope は staged jobとcurrent calendarのassignment同一、およびoriginal install proposed fee SHAとの一致を要求します。さらに既存 runtime v2 の一般fee appendはoriginal165の予約aliasを重複outpointとして拒否するため、正規の次61 route追加後のlate GC2 / Final / Award / C1はこのままではHOLDします。この制限は独立176承認の対象外であり、別の typed historical-install scope/runtime successorでoriginal165+C1/policy/source/native ancestryとcurrent61を独立に検証する必要があります。final delivery時点でその追加版は未承認・未実行です。
