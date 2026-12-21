# Testnet12 初回復旧とG1後継の未署名審査

[RFC-0006](../rfc/0006-tb1-randomness-and-release.md) §9.2 と [316 DAA の検算](tb1-clock-limits.md) に対応するローカル審査。候補の値、発効、公開初回復旧は未採択のままである。配布設定の作成、署名原本の出力、公開通信、鍵の利用は行わない。

## 入力と照合

```sh
python3 -B scripts/drills/tb1_common_recovery_request.py --unsigned-g1 \
  --original "$original" --profile "$profile" --release "$release" --trial "$trial"
```

- `--unsigned-g1` は先頭に置く。旧日程を扱うコマンドの署名・原本出力・RPCオプションを受け付けない。原版・RC3 profile・releaseは従来の `rc.pins` の固定SHA256と前任識別子を検査する。
- `trial` は `activation anchor blue daa initial successor windows` に `service successor_windows` を対で追加したJSON。探索結果の `candidate` がこの形式。両方省略した旧入力だけは368 DAAと同一窓を維持する。前任Fenceより後に発効し、初回受付開始がその発効以後であることを検査する。
- `initialScheduleId` は初回の絶対日程と4席のplanから再計算し、復旧receipt内の値と照合する。`ruleId` は前任params・schedule、genesis、発効、相対窓、最大シフトを拘束する後継規則ID。後継ROLE termsと初回ROLEのfreeze policyを照合する。4鍵拘束前後のassignment IDも分けて出力する。
- 後継の候補原本を比較する場合は `--opening FILE --role-result-blue N --shift S` をすべて指定する。各BlueはROLE結果に相対値とSを加え、各DAAは後継役務開始に相対値を加える。前任EXEC・PANELのpolicy、ゼロのROLE欄、Blue stride 0、DAA stride は後継役務期間として400 B全体を照合する。実際のROLE結果、予約競合を通過した最初のシフト、受理は証明しない。旧rollingの正のstrideと旧hash検査は維持する。
- Holder v3は同じ入力で後継termsを再構成し、保存されたSHA256と照合する。初回受付開始をD、後継期間をLとすると、第7世代の役務終了はD＋7L、証拠期限はD＋7L＋144。316案はD＋2212、D＋2356。権限の期限は自動延長しない。

## 手数料と確認範囲

既存の1入力・1釣銭の見積はcompute mass当たり10 sompi、25%の切捨て加算、最低250,000 sompi。初回3署名554,025、KEY02各652,062の4件、計3,162,273 sompiを保存済み5件の各上限に照合する。4署名611,875は初回上限を超える。後継は支払権限と手数料設定の小さい方を上限として報告し、実見積は未確認とする。

ローカル回帰は交互増分2位相と6世代64通り、ID分離、窓・stride・shiftの不一致、料率と上限、第7世代の期限、旧rolling、出力とRPCの拒否を確認する。CLIの成功系は固定値検査の戻りを模擬し、異なるprofileは実検査で拒否する。実4席の委任、選択親・予約・資金、再起動・再編・IBD、公開運転の合格判定は残る。
