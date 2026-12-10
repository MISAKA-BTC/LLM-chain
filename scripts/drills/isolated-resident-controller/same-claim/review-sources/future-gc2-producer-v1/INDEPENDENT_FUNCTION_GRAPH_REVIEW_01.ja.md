# Future / GC2 producer tuple：独立したオフライン接続レビュー

## 判定と対象

固定した13本の `FUTURE_GC2_PRODUCER_SOURCE_MANIFEST.json`（SHA-256 `a717bac56c70a7a875e27bbacf31f57c92e6792633cc60784643232e3cc0ebe7`）について、下表の **176項目がPASS**。各実行で source pins の不変性を確認し、禁止した native/process/network API の試行は0だった。Operational source は変更していない。

この判定は、保存済みの公開資料と明示した synthetic transport に対する Python の境界・実関数接続の検証である。実機の native 受理、Work成立、GC2決済、POSITION残高、後続cohortでのインストール継続を証明するものではない。

| 独立実行 | 項目数 | Report SHA-256 |
|---|---:|---|
| `independent-paid-pipeline-review-01.json` | 24 | `e433f616b23142bea88a91daab9847723ac9e3fa461e537469109c27ba55b9bc` |
| `independent-policy-review-02.json` | 86 | `ab7fda71f9ba2a5c662bf648302c979c3d56c348994b96327316ee20f0bb1ec6` |
| `independent-key06-worker-hook-review-01.json` | 26 | `0a2cb1cb0ebc4a683d6f998fb4fb2ff8c950f7e34d059ae07c78cecbf07c3672` |
| `independent-gc2-source-exclusion-review-02.json` | 40 | `dba7e3b9cc7ae43106a49e97523967b45f32d67a8a067ff67e14482c42f1f570` |

Policy source は `ebcd7e15b920c361afc734504b436a9d79a8d98bb9e92a251c85dfe6c25472bc`。KEY06 verifier は既に独立レビューした `98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0` に固定されている。

## 実関数の接続

Paid側は両 controller について、実 `scope_context` → `prepare_context` → worker `observe` / `authorize` / `group_gate` / `future_boundary` → `advance_edge` → actual-body marker / inclusion → `acceptance_proof` → `history` / `past_chain` → continuation の新contextまで通した。Native/RPC/子プロセスの入出力だけを明示fixtureとし、scope・verifier・acceptanceの判断を成功stubに差し替えていない。

`nativePermitRule`、`actualIncluded`、retained primary intents、complete paid group descriptorsは最初のobserve前に結線される。子の実bodyが事前proposalと異なる順序になったケースでも、実receiptのID順序を記録し、`proposalMatchedActualBody=false` を保った。継続で失われたbody、古いproposal由来のedge index、別producer、別anchor、欠けたgroup、異なるmarker、二重inclusionを拒否した。

KEY06は両workerの実 `authorize` から、元のfunding/UTXO検証、正確なmodule path/SHA読込、実 `retained` / `replay_commands`、実 `native_four`、既存の全payload previewを通した。4枚の元packetから、1枚が実inclusion済みの後の別parentにおける残り3枚へ接続し、各parentで再度4peer previewが必要なことを確認した。未知lifecycle、opaque native-subnet payload、KEY06のordinaryへの呼び替えは拒否した。

## GC2除外を受理と混同しないこと

追加の40項目では、1つの合成reservation内にある2枚のReadyについて、異なるoriginal fee input、原本のfunded-action / legacy / input-lock journal、raw Ready記録を用意した。既存の公開fixtureから正しいnative framingでcontractと状態証明rootを構成したが、これらは実機で得た新しいcontractや受理証拠ではない。

ここでは実 worker `authorize` → `gc2_route` / `gc2_authorize` → 実4peer RPC読取関数 → 実 `public_rows` / `authenticated_rows` / 元 `read_rows` のpreimage・aux-root検証 → 実 `source_contract` / `verify_source` / `verify_journal` → policy `allowed_body` / `actual_body` を実行した。1枚だけを同じparent・clockのNode1 proposalに含め、そのcarrierをrequired anchorとした。他方は原本・現在のstage・支払元を検証してから明示的に当該edgeから除外し、`nativePayloadAdmission=false`、`currentTurnNativeEligibility=None`、`nativeInclusionAuthorizedThisEdge=false` を維持した。

予約、round、PLAN、slot、profile、holder、現在のstage/window、4peer status、current sponsor coin、pool fee、exact journal、protected inventory、native source rootの変更は拒否された。除外carrierが実bodyに入るケース、required anchorが実bodyから消えるケース、conditional statusをpayload admissionへ呼び替えるケースも拒否された。

初回report01は35/40だった。実関数の戻り値がtupleであることをharness側が辞書として読んだ点、および意図した拒否より前段で拒否された際の期待文字列を修正した。初回source snapshot、log、reportは保持した。Operational source の修正やassertionの削除はない。

## このtupleに残る適用境界

- 原本のnative候補からの有限なwitness取得であり、8回・1.05秒間隔・次read開始まで10秒の範囲で必ず全carrierを観測できる保証はない。必要なwitnessが不足すればedge前にHOLDする。個々のRPC timeoutまでを含む総経過時間の保証でもない。
- 現13本の `gc2_installed_group` は `stage.assignment == job.assignment == current calendar.assignment` を要求する。そのため後続cohortのGC2/paid/C1継続は、この固定tupleのPASSには含めない。原本のGC2 installed contractと現在の61 TB1 dutiesを別々に認証する後継scopeは別source・別manifest・別レビューが必要である。
- Source契約の変更、Gen5へのcapacity契約の後付け、署名の再作成、public5失敗のPASS扱い、実機操作は今回のレビューに含まれない。

## 再実行の入力

| Test source | SHA-256 |
|---|---|
| `review_future_paid_pipeline_v1.py` | `b0174123201295f35dafc1e3ecf9307e9e482201c1d9755ecf3f4ee2b91bd87f` |
| `test_independent_native_producer_policy_v1.py` | `d27dddb0209fa76a8e5f8d2ab54ba601bb46860e64e0743f3e54b6156bd027c0` |
| `review_key06_worker_hook_v1.py` | `2a1d3dfbf2fa2756fb1ac40eb292d1d0eda4f6e2d2a97ec08567a996a6fc168c` |
| `test_native_gc2_source_exclusion_01.py` | `4c00c518cd711baa9c4d1839c0182fb6a23df88372babdeb6fa6d772500f6de0` |

各scriptは `python3 -B <script> --out <新規reportパス>`。既存reportを上書きしない。
