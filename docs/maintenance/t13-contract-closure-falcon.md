# RFC-0001/10.5.1/初回Falconの適用表　④から②・①へ

統合 `5332e14bb7` に従う。根拠は [RFC-0001 §§10.1〜10.6・11](../rfc/0001-principles-and-governance.md)、[RFC-0020 §12](../rfc/0020-devnet-release-and-migration.md)、[ADR索引](../adr/README.md)。対象は通常Account・EVM。native、高保護、役務、既存の未決権利を同時に切り替えない。T13にT12の移行権・DB・receiptを持ち込まない。

| 受付時の網・原本 | 起動・再起動の設定検査 | fresh_falcon_profile と再生 | 拒否・再開 |
|---|---|---|---|
| 有償Devnet | private設定の元manifestと同じ新規Genesis、日程と回復席、固有pin | is_paid_devnet() かつ有効なFalcon日程でSome | 別Genesis、T12権限、欠落した有効な登録を拒否。元profileで再読 |
| T13 | t13::NETWORK・独立Genesisと配布承認、初回カードT13、先行と後続の両ID | uses_genesis_contract() が真で承認済みlaunchならSome | 未承認Genesisやカード外の設定は起動拒否。ローカルで承認を補わない |
| Mainnet | Mainnet初回カードAPPROVEDを同じ方法で検査 | 同じ公開条件でSome | 未承認の注入、別の開始点、役務・Courtの先行世代不一致は拒否 |
| 契約上Falconなし | 旧V1または未設定の許容される元契約だけ | None。新規登録・支出を付与しない | 元の設定で該当行が残る、または配布契約が要求するlaunchが欠ける場合は拒否 |
| 同一網で発効をまたぐ場合 | 選択親と原日程の登録開始・支出開始を別に照合 | 同じSomeの中で各cut未満は旧条件、等号から該当操作を切替 | 旧債務は原本で完了。撤回は親へ戻し選択した別枝のjournalだけ再適用 |
| T12元契約 | checked_t12_fenceで網・Genesis・規則と元承認を照合 | 常にfreshはNone、旧専用reader | 片側だけ欠落、Genesisの付替え、他網にT12規則があれば拒否 |
| その他のTestnet、非有償Devnet、Simnet | 汎用テスト設定に初回権限なし | None | 日程だけコピーした構成は拒否 |

④の入口は `config/params/pq_fence/mainnet.rs::checked`。起動の `validated_runtime_params` とライブラリ直呼び、復元の `check_restored_state`、Walletの `reader_launch` で承認を確認する。復元は選択block・DAA・network domainと元の登録を照合し、有効化済みのregistry欠落で停止する。直前までの保存済み位置を確かめ、後続の最初の未適用取引から再開する。未承認実値は設定しない。

②の `pq_accounts/history.rs::fresh_falcon_profile(&Params) -> Option<LaunchRules>` は検査済みParamsから履歴検査対象を選択する。必要条件は `(params.is_paid_devnet() || params.uses_genesis_contract()) && !params.is_palw_testnet12_genesis() && params.t12_pq_rules.is_none()` と元日程の存在・Genesis一致。T12のGenesisを網だけ付け替えた入力は④の検査で排除する。②の `4b31ddd968` では `wallet::reader_launch` を使用し、一般Testnetへの日程の注入を拒否。④は2箇所の先行変更を外し、②の同じ関数が `with_fresh_falcon` の引数と `falcon_history_profile_v1` の両方へ入ることを仮マージ `2dbc7dbd1105cbfb5cc176464deae4aa649d1a6a` で照合した。単独の④を出荷せず必ず②と統合する。②の対応回帰は `first_launch_restore_follows_installed_rules_and_preserves_t12_boundary`。

④の回帰は `fresh_launch_rejects_a_relabelled_genesis_even_if_the_schedule_matches`、`first_launch_binds_boundaries_and_forbids_migration`、`no_runtime_injection_or_conversion_from_v1`、`later_descriptors_must_keep_the_same_falcon_predecessor`、`independent_header_excludes_every_shipped_predecessor`。②側で同じ原本から通常起動と履歴再生の結果、親の差替え、中断・再適用、カーネル行の有無を比較する。実行は別担当。
