# Capacity read-retry と typed lineage — 独立レビュー01

固定された16ファイルについて、ソース差分と97項目の guarded offline 再実行を確認しました。この限定された変更に阻害する所見はありません。実際の capacity adoption、native受理、fleetの再起動はこのレビューでは実行していません。

## 固定入力と結果

- Source manifest: `CAPACITY_RETRY_LINEAGE_SOURCE_MANIFEST.json` / SHA-256 `559daa029810925206374d67016a00c113050236c4d615a20a498e6a255a5d8b`。
- 独立結果: `independent-capacity-retry-lineage-review-01.json` / SHA-256 `ad2a06d3c48f80160d78fc557df15af8d784cfd8665c9dc597417391270a4dc1`。97/97 PASS、禁止されたprocess/network/ctypes呼出し0、native実行0です。決定的なJSONのためauthorの結果とSHAが同一ですが、別の呼出しと新しい出力pathで再実行しています。
- 先行して独立確認済みのread-retry wrapper v2: `pace_to_native_read_retry_v2.py` / `b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19`。元のdirect/capacity controllerを一度実行し、指定したgetBlock transient readだけを有界に再試行する契約を保持します。

| 新ファイル | SHA-256 |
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

## ソースで確認した変更

`activate_same_claim_capacity_locks_v7.py`は既存の2-child native capacity activationを変更せず、各元のcapacity clock invocationを固定wrapperで一度包みます。新しいedge intent、clockWriter、wrappedClockWriter、receiptProducerを正直に記録し、履歴検証でexact command、runtime path/SHA、parent、ordinary-empty-body authority、retry policyを照合します。wrapperもprotected inputsに加わります。

元の`preparation`、`context_owner`、`validate_plan`、`validate_restart`、`validate_fold_proof`、`verify_processes`、`paced_controller`、`transform_launch_spec`の関数ASTは不変です。descriptor、実際の選択状態、元のnative期限、採用のfirst-fold proofが引き続き必要です。新しいcalendar/policyやGen5 signed contractの変更を認めるものではありません。実際のeligibleなfuture successorに対する採用時点は、元のnative reviewの条件で決まります。

`restart_same_claim_gc2_v2.py`は、retained `capacityHelper`が正確な旧v6または新v7である場合だけdispatchします。現在のreaderがv2であってもcapacityの永続化されたexecution `contextOwner`は元のv6です。前GC2v1の実際の履歴parserを保持し、predecessor recursionを新しい有界readerへ接続します。現在のreceiptを旧producer名で作成しません。native GC2 installationの決定関数は維持されています。

残り14ファイルは明示したowner/base/scope/controller参照の置換を逆変換すると元のbytesに戻ります。GC2 scopeだけは追加で、現在のreaderが履歴を認証した後のexact GC2v1 installation producerを認めます。prepared stageだけをinstallationとして扱うことは認めません。future TB1 scopeに新しいGC2 packet authorityは加わりません。

## 検証の範囲

実際の新旧`current_context`、`ordinary_current_context`、previous-GC2 delegation、後続reopen、wrapper `controller()`、`validate_retry_edge()`を実行しました。native stack/capacity proof validatorは明示したsynthetic transport境界です。元のnative proofや採用を実際に成功させたという主張には使いません。source/predecessor SHA、既存のstate/protected-input比較、unknown producer/changed identity/clock-write/capacity-owner等の拒否境界を確認しています。

Gen5 v9の「事前に認証したpoolから実際のnative bodyを検証する」proposal policyはfuture/GC2へ移植していません。これらは従来のproposal agreement guardを保持し、合わなければHOLDします。その将来の実行可能性はこのtyped-lineage承認から導きません。

## 最終化と利用条件

表の正確なbytesを新しいE pathsへ配置し、転送後にSHAを照合できます。既存v6/v1と先行失敗記録は保持してください。実際のROOT操作は元のreview、shared locks、現在の四台状態、native deadline、finite intentの条件をすべて満たす必要があります。
