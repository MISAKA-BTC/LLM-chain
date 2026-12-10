# 既存 P2 の容量設定・型付き実行履歴・限定読み取り再試行

## 成果と範囲

容量設定 v7、実行履歴 reader v2、および対応する14個の接続ヘルパーを新しいファイルとして保存した。加えて、既に独立56項目の検証を通った読み取り再試行 v2 を配置した。今回の型付き履歴の検証は著者・独立レビューの双方で97/97 PASS。実際の容量設定、再起動、採掘、署名、送信、受理、MOE3決済、POSITION配分はこの配布作業では行っていない。

既存のP2機能・会計試験が対象である。4ノード、Miner、Panelの鍵は同一利用者が管理している。ノード番号・公開鍵が異なることから運営の独立性は主張しない。新Minimalのbootstrap lease・canonical setupは本作業の前提に追加していない。

**後続の future/GC2 ワーカーの提案一致ポリシーは、この97項目の版では変更していない。** Gen5のv9で確認された「事前の提案と実際のnative選択が異なり得る」問題には別途、新しいfuture/GC2版を準備する。ここに保存した future_v5 / gc2_v4 とその計画作成ヘルパーは、その変更の前提版として残す。新しい版の承認前に、提案一致の問題が解消済みとして扱わない。

## 実行履歴の区別

|項目|保存・検証される主体|
|---|---|
|容量設定の入口となる実行履歴とcontextOwner|既存の restart_same_claim_cohort_locks_v6.py、SHA 522fa73e…|
|新しい容量設定のhelper / receiptProducer|activate_same_claim_capacity_locks_v7.py、SHA c240ccda…|
|各普通空ブロックの実際のclockWriter|pace_to_native_read_retry_v2.py、SHA b14bcee2…|
|wrappedClockWriter|元の pace_same_claim_capacity.py、SHA 103abf6d…|
|後続の履歴読み取りと新操作の主体|restart_same_claim_gc2_v2.py、SHA 4b52ace4…|

新readerは容量設定v6・v7の正確なpathとSHAだけを選択する。過去のGC2 v1の記録は、元のreader自身の検証関数で読む。その再帰先だけを新readerに接続するため、過去のhelper名・SHAを書き換えない。容量設定後のprocess検証・clock controller・再起動計画も、保存されたcapacityHelperを使用する。後続の同一profile再起動を経ても、capacityExecutionContextOwnerを新readerに置き換えない。

GC2のruntime install、165個の予約経路、C1の独立した指定、3つの異なるPanelノード、実際のjob/PLAN6/DEAL2、古い61経路の保持、有限の手数料、鍵のメタデータ、実際の配置ファイルと中断時の分類は、以前に承認された実装をそのまま引き継ぐ。今回の配布はこれらの実行証明ではない。

## 再試行の範囲と時間

元のdirect/capacity clock helperのどちらか一つを、元の引数で一度だけ呼ぶ。再試行するのはgetBlock(includeTransactions=False)が、既に保存されたnative root store is changingの完全一致エラーを返した場合だけである。最大8回、間隔0.2秒、次の再試行開始は2秒以内に制限する。別メソッド・別エラー・署名・送信・clock書き込み・permit・ブロック全体を再実行しない。2秒は実行中のRPCを強制中断する期限ではない。

容量設定の既存の本体は、同じbinary/DB/鍵を再起動し、普通の空ブロックをちょうど2個受理させ、実際のfirst foldと次のcommitmentを検証する。既存のnative adoption parent、内側のstate root、外側commitment、予定次DAA、元の期限・protected記録・native metadataの検証は変更していない。各childプロセスの既存wait(320秒)、計画上のmaxReopenSeconds、選択ブロックの排他的blue/DAA境界も変更していない。これらを単一の総時間保証と解釈しない。

新しいedge receiptには実際のproducer、intent参照、wrapper、元のcontrollerを保存する。履歴読み取り時は、runtime path/SHA、Python interpreter、--blocks 1、元のbefore-blue、親checkpoint、空ブロック限定、再試行方針まで完全一致を確認する。

## Root用の後続コマンド

以下は実在するCLIの引数を確認したコマンド形である。CAP_PLAN等には、その時点の実際の普通ROLE freeze後かつKEY06等の署名前に作成した、新しいcapacity activation planと、そのSHAを設定する。古い親や予想DAAで代用しない。初回のnative capacity prepare/recheckは既存render_capacity_ten_trials_sixteen_v2.pyが担当し、実際の4ノードnative adoption判定と元のv6 contextOwnerを残す。

```sh
rdc_e=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210
/opt/homebrew/bin/python3 -B "$rdc_e/activate_same_claim_capacity_locks_v7.py" review \
  --plan "${CAP_PLAN:?actual plan required}" --plan-sha256 "${CAP_PLAN_SHA:?actual digest required}" \
  --out "$rdc_e/continuation-capacity-v7-review-01"

/opt/homebrew/bin/python3 -B "$rdc_e/activate_same_claim_capacity_locks_v7.py" execute \
  --plan "$CAP_PLAN" --plan-sha256 "$CAP_PLAN_SHA" \
  --review "$rdc_e/continuation-capacity-v7-review-01/review.json" \
  --review-sha256 "${CAP_REVIEW_SHA:?actual successful review digest required}" \
  --out "${CAP_OPERATION_DIRECTORY:?exact plan operationDirectory required}"
```

容量設定helperはnative-validation→fleetの両ロックを自分で取得する。外側で同じロックを継承させない。他のbuild・署名・pacer・fleet操作との並列実行を避ける。実行後に作られるcurrent-context.jsonを、旧v6 readerではなく新しいgc2_v2 readerで読む。operation.jsonだけを現在のcontextと取り違えない。

```sh
/opt/homebrew/bin/python3 -B "$rdc_e/prepare_future_cohort_config_gc2_v2.py" \
  --runtime-context "${CURRENT_CONTEXT:?actual current-context.json required}" \
  --runtime-context-sha256 "${CURRENT_CONTEXT_SHA:?actual digest required}" \
  --runtime-helper-sha256 4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060 \
  --previous-config "${PREVIOUS_CONFIG:?retained actual cohort config required}" \
  --out "$rdc_e/continuation-capacity-v7-cohort-config-01.json" \
  --receipt "$rdc_e/continuation-capacity-v7-cohort-config-01.preparation.json"
```

その後のKEY06計画、tail funding、future ordinary fee coordinatorは別途担当中の新しい版を使う。元のphysical61計画にある旧v6の歴史的runtimeHelperを、新しいcurrent readerの参照で上書きしない。後続のfuture/GC2 pacerとconsumerの最終組合せは、追加の提案選択レビュー後に確定する。

実際のGC2 native stage/job/series configと必要なruntime reviewがそろった後はprepare_gc2_runtime_install_v2.pyの引数を使う。必要入力は--runtime-context / --stage / --job / --series-configおよび各-sha256、--operation-directory、--out。--runtime-reviewと-sha256は現在の型付きruntimeが要求する場合に指定する。生成された計画をrestart_same_claim_gc2_v2.py review→executeへ渡す。中断時は同版のstatus / review-recovery / recoverを使い、成功した旧記録を書き換えたり全操作を再実行したりしない。

## 検証の意味と残条件

97項目はhash付きの明示的な合成public receipt graphを使用する。実際の新旧current_context、ordinary_current_context、state/protected比較、wrapper.controller、新edge validatorを実行した。native stackおよびcapacity foldの検証境界は明示的な代替transportとした。実際のnative foldや受理を合成試験のPASSから推定しない。元のnative proof関数、GC2 installation関数、その他の14接続ファイルはASTおよび逆置換で意図した差分だけを確認した。

独立97試験の結果はauthor reportと決定的な同一bytesになるが、別途実行された。外部process/network/ctypesを禁止し、prohibitedCallsは0。以前の読み取りwrapperの独立56項目結果も保存した。全17ファイルをMacへcreate-newで転送し、実ファイルSHAを再照合した。旧11個のソース、特に実行中Gen5のworker_v9/fee_v4/batch_v9は前後とも同一である。

現在の残条件は、実際の元61 fee完了と普通のreplacement、実際のunsigned ROLE successor、native capacity review/activation、KEY06/HCR/CHOの普通受理、正しい同一jobのGC2 native eligibility、確認Workと同一Claim決済である。追加future/GC2 proposal policy修正・consumerの最終pinも未完了である。

## 配置した正確なソース

すべて以下のE直下に保存した。元のファイルは変更していない。

`/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`

|ファイル|SHA-256|
|---|---|
| `activate_same_claim_capacity_locks_v7.py` | `c240ccda3542d5fcf5f9f3bc17541dc236e9958663ee9eadd73fd2ff9c41cecc` |
| `restart_same_claim_gc2_v2.py` | `4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060` |
| `advance_same_claim_current_gc2_v2.py` | `e6e0f8f0dd03c41e16b112a475b5dd53a1d75934147ef7b16eacba413a1325d8` |
| `prepare_native_worker_scope_future_v3.py` | `859bf66ac99373ebf167e2990d045791dd3519ba7150cefc36568404746f4648` |
| `prepare_native_worker_scope_gc2_v2.py` | `3c9ab4158ac0b94af6e122659b0d1d1a98f182497532c36dae66dbbdb04430eb` |
| `advance_same_claim_workers_future_v5.py` | `c92fec7d10a147be1ba479eac0e28ecd009711b90867501046116ed82be1061d` |
| `advance_same_claim_workers_gc2_v4.py` | `d8118b067a8d119dd08ae156f194b0d28330a0b5fa9ea7acacd2fc3cdf70fce8` |
| `native_paid_observer_scope_v7.py` | `ffe05f7f51b21c452548905dc51742ee19adb893f2d12c8b417a6b790481028a` |
| `advance_same_claim_paid_groups_v6.py` | `a4ada3abb15174dd64fc9f4ab6a253e5f40493295ea0a6e471608446d8a82386` |
| `advance_same_claim_paid_groups_gc2_v4.py` | `1b58c75607bc444e074c0daa37762b196ad57956ef92385475068ddc70e8b122` |
| `prepare_native_paid_group_plan_v5.py` | `7c55ee6f1864ec1e4a967f7129efc4bde36547f489aadd150af48bfddd5a2466` |
| `prepare_native_paid_group_plan_gc2_v4.py` | `20489a8c41febaaafc8c58b533016edfcb16217002e1df5453d06b57b32e02bc` |
| `prepare_future_empty_plan_v4.py` | `ee2fe2e276eccda233156e75f8031b591b63a1890517368172091c3ccaed693b` |
| `prepare_gc2_empty_plan_v4.py` | `731b52dc9a547e88f9c175674826e265960a2a7bb415b5ef42ba73c0241eb95b` |
| `prepare_gc2_runtime_install_v2.py` | `51848cd95052851e967a484921c9ed7e9ecd8da386fcbf4cd2ab46719ed1f020` |
| `prepare_future_cohort_config_gc2_v2.py` | `b82eba3b2f71d28113b00bd0391ea53866f71578ee3ab91a3b54aa8aef3c2382` |
| `pace_to_native_read_retry_v2.py` | `b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19` |
