# Devnet・Testnet・Mainnetの実装と検証範囲

[原則](../PRINCIPLES.md)、[EXECの時計](../rfc/0014-exec-schedule-and-capacity.md)、[移行条件](../rfc/0020-devnet-release-and-migration.md)に従う。[46項目](verification-46.md)は各会期で独立して判定する。

## 同じ設定条件で同じ判定を得る

通常のノード、worker、テンプレート作成、署名直前の再検査、選択履歴、会計、保存復元を共有する。ネットワーク固有のgenesis、アドレス、署名ドメイン、発効点、受付時契約は保つ。各試験の計画と結果には実際に使った起動引数、features、ソース差分、実行物SHA256、ネットワーク、発効済み規則、時計、観測点を対応付ける。同じOS・ABI・featuresなら同じ実行物を使う。隔離用実行物と通常版の違いを記録する。

|対象|共通部分|照合する境界|
|---|---|---|
|Heartbeat・TB1|[テンプレートの検査](../../kaspad/src/palw_heartbeat_miner/ordinary.rs)と署名済み送金を維持した再選択|通常V2で仮想親集合、先端、DAA、取込世代、合意インスタンスを再照合。GC2では固有の台帳先端検査を維持|
|EXEC|[割当の発効判定](../../consensus/core/src/config/params.rs)と[生成器](../../kaspad/src/palw_round_producer.rs)|通常の署名アンカーは選択先端の親。GC2 annexではSecurityParent。テンプレート適用前に先端、適用後に署名アンカーを照合|
|MOE3|[要求の読取](../../kaspad/src/palw_producer/source_request.rs)と[通常の生成器](../../kaspad/src/palw_producer.rs)|有効な発行見積と元Claimを照合。旧隔離用の例外、手動投入、当選固定は通常の受賞に含めない|
|再編・初期同期|通常のブロック作成、伝播、受理、初期同期|短枝の実体を全台で読めること。隔離時計、分断、親を制限する許可、手動再送の有無を別記|

### EXEC

通常引数 `--palw-exec-realtime` は既定で無効。担当鍵・bond、稼働可能なレーン、検証済みSCHEDULE、EXEC v2の発効を要する。合意側の割当読取と同じ `palw_active_exec_schedule_at` を使う。TX profileとGC2 annexを使う構成では、それぞれの発効条件も必要。従来の隔離引数 `--paid-exec-realtime` は従来の前提を検査して共通引数に変換する。発効前の旧契約の処理を維持する。

1秒round内で空テンプレート後に取引が入れば再照会する。未使用の担当枠、実際の需要、供給量、認証済み時計、保護slotを検査する。署名済みroundの再利用は禁止。送信成功後の注文の重複抑制は同じ選択先端に限り、先端変更時に解く。毎秒の起床、署名、送信、他ノードの受理、板と残高の確定を区別する。現行の64枠マスクでは全64枠をEXECに使えない。連続1ブロック毎秒の保証はない。

### MOE3

`--palw-produce --palw-moe3-source-only` と `MISAKA_MOE3_SOURCE_REQUEST` を指定する。要求は親ごとの `<parent>.json` または単一ファイルで、親と契約に対応する `parent`、`extraData` を入れる。BASE、発効済みFastFinal600と共通受付、元の発行見積、通常の認可・債務・容量・周期の全条件を要する。要求なし、親変更、ゼロ発行、見積なしでは発行用送信をしない。旧版の隔離専用原資、原資ブロックの成立、自然受賞、拘束、成熟、UTXO決済、再投資、次Jobはそれぞれ別に判定する。

[CLIの原資要求](../../misaka/apps/cli/src/paid_submission/selected_award.rs)は、指定した生成ノードが発効待ち、保管停止、保管先利用不能、BASEの周期待ちを報告した場合、会期枠・原資枠の消費を保留する。原資要求自体を待っている場合は処理を進める。未発行で生成ノードを指定している場合は、同じ親でも5秒後に[選択状態を再確認](../../misaka/apps/cli/src/paid_submission/selected_replay.rs)できる。既発行、使用中、上限到達の場合は再要求しない。署名済みの再送は別の条件に従う。生成側の未発効と、実際の抽選後の落選を記録で区別する。

## 実測の比較

- 同じ版で発効直前、発効点、発効後、再編での境界の逆行、再起動、空DBからの同期を測る。各網で正規に作った取引を使い、採否・拒否理由、投入と受理の差、注文残量、手数料、UTXO増減、再実行時の二重払い防止を比較する。異なるgenesisのハッシュ一致を要求しない。
- 隔離時計・短窓・専用許可・DB複製などの利用箇所を記録する。通常時計で未測定の速度、未発効の機能、異なる旧契約、公開網での再現には結果を移さない。公開設定の変更や送信は元の承認条件に従う。
- [実施手順](palw-autonomous-four.md)の合流試験では、親制限は既存テンプレートの選別だけに使う。試験側がブロックを組み立てたり、初期同期に短枝を手動投入したりした結果を無人成功に含めない。

<a id="testnet121"></a>
## Testnet12.1の前段で行うD11の再照合

[開発目標](../../GOALS.md)の順に、同じ固定ソースから三つの設定を用意する。Testnet・Mainnetの設定も隔離して扱い、公開先に接続しない。各設定で有効な契約を確認し、同じ意味の入力を各網のGenesis、署名対象、鍵、nonceで別々に用意する。異なる契約の結果を同一視しない。対応する有効化済み規則がない場合は対象と不足条件を残す。

1. [全46行](verification-46.md)の会期と候補の40桁のcommitを固定する。通常時計、実際の入口、実行物、受理原本、拒否理由、状態差分、再起動・再編・IBD後の照合結果を保存する。
2. [比較処理](../../scripts/drills/devnet_network_parity.py)の入力は、D11の証跡にSHA256を記載した索引、三つの独立したJSONと[後継認証の障害記録](../maintenance/t13-tb1-precertificate.md)。索引は `kind=networkParityV1`、`session`、`commit`、`traces`、`handover` を持つ。tracesは devnet、testnet、mainnet をキーとし、値を結果台帳からの相対パスとする。生の観測原本と正規化の対応表もD11に残す。
3. 各記録は `kind=isolatedReplayV1`、`session`、`commit`、`network`、`genesis`、`params`、`schedule`、OS・CPU・ABIを含む `platform`、`features`、`binarySha256`、`ordinary`、`accelerated`、`manualOverride`、`events` を持つ。例外経路、時計倍率や手動介入のある測定は別記録にする。
4. eventsは受理順に0から連番の `ordinal`、網固有の値だけを対応付けた履歴と入力のSHA256 `history` と `input`、`accepted`、`reason`（採択時null、拒否時に原理由）、整数の項目別 `reservations`、`deadlines` と符号付きの `assetDelta`。原因、発効境界、期限、残債や資産差を正規化で消さない。生成元の異なる額や期限を足し合わせない。両方の採否と実際に予約・期限・資産が変わる例を含める。

```sh
python3 -B scripts/drills/devnet_verification.py check "$RUN/result.json" --complete
python3 -B scripts/drills/devnet_network_parity.py "$RUN/result.json" --index D11/index.json --commit "$PIN"
```

比較処理は申告済みの全件合格、版、記録の整合性を検査する。入力と実測原本の対応、正規化、通常経路の利用、適用する全要件は別途確認する。実行例は[合成回帰](../../scripts/drills/tests/test_devnet_network_parity.py)にある。比較だけで試験合格や公開権限を付与しない。

### 通常実行物の事前照合

`kaspad --check-release` は通常の設定ファイル、CLI、発効履歴、起動時の契約検査を使う。DB選択・GC2原本監査・鍵登録・ノード起動の前に終了する。既定はMainnet。Devnetには `--devnet`、既存のTestnetには `--testnet --netsuffix=番号` を明示する。公開予定名から番号を補わない。設定解決自体の拒否は標準エラーと非ゼロ終了、契約の不足はJSONの `checks` と非ゼロ終了で確認する。未発効、選択待ち、担当・支出権限は運転時に再検査する。

[実行物の回帰](../../scripts/drills/check_node_release.py)には通常ノードのパス、固定済みの `--commit`、ビルド記録の `--sha256` と `--build ordinary` を渡す。OSの通信制限下でDevnet、旧testnet-10、Mainnetの設定と原資・鍵を渡さない有償要求を照合する。旧網はパーサーの比較用。開発系列testnet-13の未承認時の拒否を別に検査する。独立Genesisを正式に承認した時点でこの拒否の期待値を改訂する。Testnet12.1への置換や承認は行わない。

`--build core-clock` は依存先だけの試験時計、`--build private-clock` は隔離設定と試験時計を含む実行物の拒否を期待する。これらの負例が正しく拒否されても通常版の合格には含めない。設定の事前照合だけでは全46行の実測、D11の網間再生、実DB監査、署名や公開の承認を満たさない。
