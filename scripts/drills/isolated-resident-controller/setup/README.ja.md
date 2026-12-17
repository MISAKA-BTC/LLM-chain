# Minimal 常駐 setup の公開入力 reader

2026-12-10 / Asia/Tokyo

## 状態

5 API の接続と通常 controller 入口の import 整合を実装した。元の61境界に8件の実 import 順序・所有者検査を加え、69 の offline 境界テストが成功した。実機の native inspector / RPC / setup install / lease 受理 / Job 受理 / 採掘 / 署名 / 送信は、この準備作業では実行していない。テストの公開 Borsh と native 境界 mock は、実際の署名・native 受理証拠ではない。

元の continuation-setup-reader-01 を変更せず、修正版を continuation-setup-reader-02 に保存した。a243b386b100a4d3d029e5e0b0182f351bcaacff の Rust 回帰、check11、Node/CLI build、実 CLI12 検証は親担当が完了済み。候補原本は /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/fixed-a243b386b100-integrated-01/candidate.json、SHA-256 は 1a8381e01d3024276825f116818e8f47dde4c79f594ec9e2748ba43c33314cbe。Python の統合後もバイナリのソース commit は a243 のままであり、後の運用ソース commit に付け替えない。

a243 の対象回帰は 1557 PASS / 5件の既知 public 条件 FAIL / 9 ignored（1571件）であり、5失敗の実結果を保存している。この候補は隔離 private owner gate の合格であり、公開網の全条件合格や Minimal の実採用・独立性を表さない。

既存 a614 の隔離 P2 same-Claim 決済を先に完了する。新 a243 の artifact/Node/CLI 検証と、新 Minimal の実 cold adoption / 常駐 setup は別の段階である。新 artifact の合格だけで既存 P2 の lineage を差し替えず、追加の P2 binary switch を要求しない。

## 正確な配置先

| staged file | checkout 内の配置先 |
| --- | --- |
| minimal_worker_setup_v1.py | scripts/drills/isolated-resident-controller/setup/minimal_worker_setup_v1.py |
| test_minimal_worker_setup_v1.py | scripts/drills/isolated-resident-controller/setup/test_minimal_worker_setup_v1.py |
| README.ja.md | scripts/drills/isolated-resident-controller/setup/README.ja.md |
| minimal_native_runtime_v1.py | activation/minimal_native_runtime_v1.py の staged 完全版。差分は runtime-rate-clock.patch の一か所のみ |
| controller_preparation_v1.py | controller_preparation_v1.py の staged 完全版。差分は controller-reader-path.patch の一か所のみ |

最後の2行の基準ディレクトリは scripts/drills/isolated-resident-controller。新 reader は変更後の両 helper SHA を pin する。候補資格確定後、独立レビューした02の5ファイルをこの配置先へ byte-identical に統合する。Git commit と GOALS/PLANS は親担当が管理する。元の candidate、native source snapshot、全入力 manifest、実バイナリ SHA は変更しない。

runtime patch は、存在しない nativeView.clock を使っていた比較を、実際の RPC フィールド rateClockElapsedMs / rateClockAbsoluteMs の比較に置き換える。controller patch は、既存 evidence 配下の読取り元に加えて、正確な HERE/setup/minimal_worker_setup_v1.py だけを許す。任意 repo パスの import は許可しない。

## 通常入口と import の修正

通常入口は scripts/drills/isolated-resident-controller/controller_preparation_v1.py であり、公開 resident_permit_v1 / runtime_clock_ack_v1 を先に import する。01 reader が同じファイルを別名で再読込みすると、正規の既存 owner と別実体になって CHANGED_IMPORT_OWNER を起こした。import-collision-reproduction.json に元版での再現を保持する。

02 reader は、この2モジュールを公開名の単一実体として再利用する。毎回の exact path/SHA に加え、module 名、__file__、ModuleSpec の name/origin、SourceFileLoader の name/path と loader 同一性を照合する。別パスにある同じ bytes、置換された loader、後からの owner 差し替え、明示的な import 禁止を拒否する。controller-first と reader-first の実 import を同じテストで確認した。runtime、packet、ACK、preparation は COMPONENTS の exact path/SHA を使い、一般的な探索先や任意の別 reader は追加しない。

旧 evidence 側のコマンド例と helper は保存する。新 reader の運用入口はこの checkout 内の明記した位置であり、旧 pending-autonomous-runtime-controller の任意コピーを新入口と見なさない。通常 runtime は既存 E/clock/evidence の権威ある原本を参照するため、それらのパスを repository 側へ変更しない。

## 公開 API

全 API の引数は、canonical absolute path と SHA-256 の厳密な2フィールド参照である。

| API | 入力 | 出力・境界 |
| --- | --- | --- |
| load_worker_startup_review(ref) | same-four-minimal-worker-startup-review-v1 | 実 plan、native inspector、handoff、公開設定原本から再計算した review と完全一致するものだけを返す |
| load_lease_setup_controller(ref) | same-four-minimal-setup-input-v1 / mode=lease-setup | 実 lease-setup install を必要とし setupOnly=true / readyForResidentMining=false / workerRuntime=null |
| load_canonical_setup_controller(ref) | 同 schema / mode=canonical-setup | 実 setup install と正規 CLI の canonical packet、現在の H/P を照合。常駐 ready には昇格しない |
| load_resident_controller(ref) | 同 schema / mode=resident | 実 resident install、同一受理 lease、公開 control 宣言、実4台の native candidate snapshot、finite authority を必要とする |
| verify_controller_runtime(ref) | 同 controller 入力 | 同じ検証を行い既存 runtime owner の実 currentCheckpoint / process / ACK / nativeCapture を返す |

コマンド入口は次の通り。出力は stdout の JSON のみで、既存ファイルへ書き込まない。

    /opt/homebrew/bin/python3.14 -B minimal_worker_setup_v1.py startup-review --input PLAN_ABSOLUTE_PATH --sha256 EXACT_SHA
    /opt/homebrew/bin/python3.14 -B minimal_worker_setup_v1.py lease-setup --input INPUT_ABSOLUTE_PATH --sha256 EXACT_SHA
    /opt/homebrew/bin/python3.14 -B minimal_worker_setup_v1.py canonical-setup --input INPUT_ABSOLUTE_PATH --sha256 EXACT_SHA
    /opt/homebrew/bin/python3.14 -B minimal_worker_setup_v1.py resident --input INPUT_ABSOLUTE_PATH --sha256 EXACT_SHA

不足・変更・期限切れ・不一致は BLOCKED / 明示 code と exit 2 になる。PASS や ready の自己申告を入力しても証拠にならない。

## 入力の責任範囲

worker-startup-plan-v1 の全必須キーは schema, phase, runtimeContext, sourceHandoff, sourceCheckpoint, sourceState, leaseSourceState, nodes, files, retainedPublic, inspections, keyIdentities, leasePreviews, controlDeclaration, publicConflictReview, canonicalPreparation。未知キーも拒否する。

controller input の全必須キーは schema, mode, runtimeContext, initialParent, nativeState, bounds, canonicalPreparation, candidateSnapshot。bounds は beforeBlue / beforeDaa / allowedChildren / maxWallSeconds の有限整数と evidence refs。bool は整数の代用にならない。controller の範囲は元の署名済み authority の期限内に制限される。

native inspection receipt は same-four-native-resident-inspection-v1。kind / binary / input / publicKeys / argv / exit / stdout / stderr を持つ。qualified CLI の exact resident-authority inspect または key-identity を実行し、保存 stdout/stderr と照合する。prepare / sign / fund / submit は allowlist にない。署名済み原本は native CLI に暗号・型・domain 検証を任せる。

native query receipt は same-four-minimal-readonly-query-v1。view / key / point / metadata / value を持つ。許可 view は minimal-resident-state-v1、minimal-resident-cycle-v1、minimal-review-candidate-snapshot-v1 の3つだけ。各 controller 読取り時に loopback の4台へ replay し、前後の selected state が同じであることを確認する。importEpoch は各ノードの局所 generation fence なので、有限な native 数値であることを確認してから共通 state 比較だけで除く。nativePostStateRoot その他の consensus 値は除かない。

control declaration は same-four-user-control-declaration-v1 / source / operators。各 operator は operator / controller / controlGroup を持ち、同一 controller を複数 control group に分割した自己申告を拒否する。宣言は実際の運用主体からの入力であり、隠れた支配関係の不存在を機械的に証明したとは扱わない。native snapshot にも Miner 除外・別 review group・双方 role の存在を要求する。

public configuration review は same-four-minimal-public-configuration-review-v1 / sourceHandoff / protectedEvidence / inspectedInputs / notes。inspectedInputs は node/name 順に整列した exact input refs と一致させる。notes や空の conflict 配列から native 資金所有・未消費を推定しない。実 UTXO、既消費枠、stock の最終可否は通常 runtime の native admission が再確認する。

canonical preparation は same-four-minimal-canonical-preparation-v1 / binary / request / candidate / packet / argv / exit / stdout / stderr。通常 prepare-mad2-model-proposal の実保存 packet と report の全 transactions、modelAdmission、commitment、reviewDaa、source parent を照合する。CLI に存在しない --json は要求しない。現在 H の selected parent P は実4台 nativeCapture の block.verboseData.selectedParentHash から得る。lease edge 後の canonical setup は現在の H/P を使い、古い install source H に固定しない。この receipt の整合性検査を native 受理証明とは呼ばない。

## 既存の承認・原本を維持する検査

- 既存 qualification / candidate / artifact / gate / source snapshot / manifest を既存 native runtime owner から読む。旧 P2 context だけでは Minimal setup を許可しない。
- 保護 manifest にある署名済み設定と元 common-fees.json は raw SHA を保持する。新 authority ID による既消費枠の reset を拒否する。
- common-fees-next は元 plan の exact prefix を保持する。ordinary-policy の cycle / randomness / Job / lease / collector / publication assignment を該当 native ID に束縛する。
- worker raw settings ID、Original base/config/template、JobTemplate、payment / publication / miner successor の base と有限 lineage を照合する。
- 初代 source は採用済み native source の assignment / authority / 4 operational keys / epoch と一致し、4席の lease preview が同一 derived body / ID を持つ。preview は受理証明ではない。
- resident install は lease-setup の元 source と CORE の原本 SHA を保持する。Original / Job / publication source は node1 だけ。
- 実 install operation を lineage から見つけ、実配置ファイルを再 hash する。adoption-only context は install として扱わない。
- signed JobTemplate の公開 Borsh framing から、model/contract/owner、全不変 Job byte、Original/review fee terms、元 input stock と cycle/slot 序数、署名済み CCU / reward 上限を照合する。
- native draft/freeze が変更する nonce、economics/target/difficulty/accounting、quote anchor/reward、expiry-policy hash の既知 span だけを比較から除き、有限上限・source を別途確認する。最終派生 hash と nonce の正しさは native JobTemplateV2.check_trial の責任として残す。Python は consensus、署名、native award を作らない。

## 未入手の実入力と残る live 証明

実 Minimal descriptor / 採用 receipt、同候補での起動と実 native metadata、exact operator ID を付けた公開 control 宣言原本、元有限 authority 原本、key-identity 公開原本、native source facts、設定の実 install receipt、受理済み初代 lease、実候補 snapshot は、この作業で作成・承認していない。Borsh JobTemplate の新規インストールは既存 runtime installer の JSON 限定対象外なので、現 reader は既に原本として配置・保護された公開 Borsh の retained ref だけを認める。対応する別の正規 install 証拠が必要である。

ユーザーは4 Node / Miner / Panel の全鍵を一人で管理していると確認した。実 control group は単一として扱い、4鍵・4台を第三者独立性の根拠にしない。同一 controller を異なる group に分割しない。lease/setup の構成検査と同一支配を拒否する negative control は、実前提が揃えば正規境界内で確認できる。Miner を除く独立 control group を要求する resident positive gate は、この確認だけでは通せない。

したがって現段階で Minimal live readiness は HOLD。後続確認 Work、同一 Claim の MOE3 決済、POSITION の4台残高一致も、この reader の offline テストから成立とは判定しない。

## 検査の再実行

    /opt/homebrew/bin/python3.14 -B /Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/continuation-setup-reader-02/test_minimal_worker_setup_v1.py

69 tests / PASS。独立レビューでも同じ69件が成功し、禁止された process/network 呼出しは0件だった（independent-boundary-tests-01.json / .log）。実行証跡 offline-boundary-tests-01.json と .log には試験前後の exact source SHA を保存した。subprocess.run/Popen/call/check_*、socket/create_connection の外側 guard と各 test の native_command guard で実呼出しを禁止し、必要な native 境界は明示 mock にする。既存 deterministic packet parser、source contract、通常 controller import は実ファイルを使う。これは native regression や fleet 実証の代替ではない。
