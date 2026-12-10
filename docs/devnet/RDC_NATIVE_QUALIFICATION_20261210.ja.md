# RDC 統合候補の native 検証結果 — 2026-12-10 JST

対象はローカル統合ブランチ `codex/rdc-resident-setup-integration` の固定ソース `a243b386b100a4d3d029e5e0b0182f351bcaacff`。候補の型検査、9対象のテスト生成、回帰、Mac Node/CLIビルド、実CLIの所有者拒否12ケースが完了した。回帰には公開設定に関する5失敗を残しており、公開候補の合格や同一Claimの実決済を意味しない。

## 1. ソースと回帰

| 項目 | 実結果 |
| --- | --- |
| ソース固定 | clean `a243b386b100a4d3d029e5e0b0182f351bcaacff`、11,798 inputs |
| source digest | `3734209a7ba3c887e80431b19ad1ca2ab769c8d31c9b4152a88c91487460abd2` |
| 9対象 test compilation | no-run02 exit 0 |
| 統合型検査 | check11 exit 0 |
| 実回帰 | 一意1,571件：1,557 passed / 5 failed / 9 ignored |
| 前候補との差 | 5b1a53df4の14失敗を修正。新規失敗なし。既知公開5失敗は通常実行に保持 |
| 回帰中の固定条件 | source、pinned files、試験バイナリ不変 |
| Node/CLI | 同じ固定ソース、既存toolchain/cache/flagsでビルド、exit 0 |

fixture修正は6ファイルに限定した。正規primitive IDとTIR形式、通常UTXOのstorage mass、複数inputの実entry、V2予算期間、元割当epochとモデル昇格、covered-material行、seed後のcensus、未採択fast workerの通常open条件を現行のnative入口に合わせた。合意・経済・署名・期限・安全assertの変更はない。

- `consensus/core/src/palw_canonical_ccu_v1/tests.rs`
- `consensus/core/src/palw_minimal_review_v1/fees.rs`
- `consensus/core/src/palw_state_v2/fast_jobs/funding.rs`
- `consensus/core/src/palw_state_v2/qf1_terminal_court/expiry_tests.rs`
- `consensus/core/src/palw_state_v2/qf1_terminal_court/minimal_expiry/tests.rs`
- `kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs`

集約した511原本のSHA-256は全件一致。Rust候補39件は、20件が現ソースへ吸収済み、19件が後続の統合実装・強化された修正で置き換わっている。原本を保持し、未吸収の必須Rust差分はこの照合では見つからなかった。

## 2. 残る公開設定の5失敗

いずれも `public GC2 profile differs from the prospective configuration: Limits`。公開設定の180幅と隔離共有calendarの10幅が一致せず、各テストの後続assertへ到達していない。公開値や期待値の変更、skip、xfail化はしていない。

1. `config::params::public_gc2_config_tests::installed_public_activation_is_atomic_and_cannot_be_replaced_or_silently_cleared`
2. `config::params::public_gc2_config_tests::public_activation_keeps_predecessor_identity_and_fires_at_its_named_fence`
3. `config::params::public_gc2_config_tests::public_fence_visitor_reports_staged_coordinates_without_mutating_the_capability`
4. `config::params::public_gc2_config_tests::public_override_roundtrip_preserves_exact_predecessor_and_simultaneous_i17`
5. `palw_gc2::public_activation::tests::public_transition_rejects_changes_to_native_and_prior_common_rules`

元runnerの `namesAndCountsValid=false` と全体 `ok=false` も保存した。このフラグは名前・件数だけでなく失敗ゼロを要求するためである。独立読取では当該groupの228件＝223 passed＋5 failed、exit101、重複・不足・余計な試験なしを確認した。全件成功に読み替えていない。

## 3. 固定バイナリと実CLI

固定成果物は本書末尾のevidence rootにある `fixed-a243b386b100-integrated-01/` に保持する。元targetの成果物から同じAPFS volume内の独立inodeへcloneし、SHA-256と0555を検査した。

| 成果物・証跡 | SHA-256 |
| --- | --- |
| misaka-rfc12-private-node | `d149f44137d8092aa5bca05a377b6617183c5fe7e0e40c8bd83c32f54a332a74` |
| misaka | `accb5a0b52c38921685967c9da66359cfe897ab57fc1591393c714a1e2c89e60` |
| candidate.json | `1a8381e01d3024276825f116818e8f47dde4c79f594ec9e2748ba43c33314cbe` |
| cli-owner-negative/result.json | `792f54a7f3bb828fc09567f8f9aaf04add558ea1a3f7b31bc92c98b234474ef5` |

実CLI versionは `misaka 1.1.0 a243b386b100a4d3d029e5e0b0182f351bcaacff`。実Node metadataと旧P2のgenesis・params・scheduleの適合を照合した。3件の所有者不一致担保について、inspect、owner署名、worker署名、fundingの各入口、計12ケースが期待したnative拒否に到達した。秘密入力0、資金input指定0、submit flagなし、署名成果物0、4台の公開状態不変。これは拒否経路の実証であり、正常な新規登録の成功証跡ではない。

CLI検査programは原本と同じSHA-256 `d6df4a70196f596262d0d72dedeafea93512061ac40a6a6641183152e1f54ab1` を使用した。現在の選択点から未署名specのpinnedBlockだけを更新し、元の署名済み契約と保護された資料を保存した。4台の実RPCはselected header DAA2783とvirtual DAA2784を別々に照合している。

最終候補の判定は `FIXED_PRIVATE_CANDIDATE_OWNER_GATES_VERIFIED`。`allSelectedNativeTestsPassed=false`、`publicReleaseQualified=false`、`runtimeActivationValidated=false`、`sameFourAutonomousProof=NOT_PERFORMED`を保持する。以後のPython/文書のcommitをこのバイナリの埋め込みcommitとして扱わない。

## 4. 既存P2と実管理関係

同一Claim決済に用いる既存4台は、固定a614候補を継続している。Node SHA-256は `5df2f8e012e8401b336879d4a65959882f67703f5dbff5c5f8296e6cf58afe3e`、CLIは `64d6d56e14370f1282df55476cd9910379bd2e2d9d51a1a570de43ff357ec75b`。このa243候補資格確定に伴うfleet切替は行っていない。

元のowner recoveryは3 children生成後に観測が一時失敗した。元failureとintentを保持し、3 childrenを再実行せずに同じ選択点の4台観測を完了した。新しいread-only completion `continuation-owner-recovery-completion-01/operation.json` のSHA-256は `93a742b1f005a812400bb8fd3dde26815bd492823e550cc7fedff35807568985`。元3件のordinary carrier、元手数料1,529,661 sompi、P2行0・新規P2責任lot0、元担保/source/liability不変を確認し、通常runtime readerもPASSした。

利用者は「4ノード・Miner・Panelの鍵はすべて自分一人が管理している」と明示した。`USER_CONFIRMED_CONTROL_RELATIONSHIP_20261210.json` SHA-256 `9323e6c22ffd352be29d46523c8b1e4bfb7087561ee3b1cf6eb877e9c6122155` に、管理者1人・同一支配として保存した。既存P2の機能・会計試験を進める。別管理者による独立4者の実証とは扱わず、新Minimalの元独立性条件を維持する。この事実記録自体はnative adoptionや署名authorityではない。

## 5. 証跡の所在

evidence root:
`/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210`

P2運転root:
`/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`

| root以下の証跡 | SHA-256 |
| --- | --- |
| continuation-regression-20261210/regression/summary.json | `46207796c960e7425487618d8ed422d15fa2c9b2727f4c8e13ebbd86470c2668` |
| continuation-regression-20261210/fixture-regression-comparison.json | `11bf81467cacf96528f24354a68550f106ddadd757ac1625390f46a815d64ebd` |
| continuation-regression-20261210/independent-regression-readback-01.json | `bde24ce2d8889aa930adad68d6d5f80e2800b2590974795dd194089b1b367f7f` |
| continuation-regression-20261210/read-only-build-input-compatibility-01.json | `d2f24bbdf9d26460b3d7c7ce1ec5b8a5efa68c761260ed73d51084998992c7ec` |
| continuation-fixed-candidate-prepare-03/root-execution-01.jsonl | `bf2183d0b42c2427070fc29f870caab1284f1df329c3e4951ad6deee71f26f68` |

失敗したCLI入力準備v1/v2、元の部分出力、成功したv3のsource review、全ビルドログ、回帰ログ、実CLIの12件ログ、factory各段階のintent/review/resultを保持する。公開配備・pre pushは行っていない。通常lease/setup、後続Work、同一ClaimのMOE3・POSITIONの完了は、それぞれ後続の実受理証跡で判断する。
