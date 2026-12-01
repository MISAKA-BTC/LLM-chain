# testnet-12 の同期・再起動・reorg・IBD

## 共通の観測点

主担当が各ノードの JSON wRPC にローカル転送を用意する。順序は IBM node0（26314）、Seat 5（26344）、Seat 7（26354）、Host 95（35354）。既存の転送を使える。転送先は各ホストの loopback。管理対象 4 PID の /proc/<pid>/exe の SHA256 と systemctl のサービス名・起動時刻を記録する。

同じ selected branch 上で安定した最近の実ブロックを一つ選ぶ。getPalwStateCarriage は先端から 4,000 DAA を越える古い点や pruning 済み状態を提供できない場合がある。次を変更前と候補の確認時に実行する。

```sh
python3 scripts/drills/palw_fleet_pin.py --block "$BLOCK" --ports 26314 26344 26354 35354
```

結果には 4 種類の peer ID、それぞれの import epoch、genesis・params・schedule、選択親・PALW commitment・UTXO commitment が入る。getPalwStateCarriage はそのノードで選択親の状態を復元し、子ヘッダー commitment と一致することを確認してから stateRoot を返す。ヘッダーの PALW commitment と内部 stateRoot は表現が異なる場合があるので別々に比較する。全ノードからの読取り後、pin の選択状態と import 世代を再確認する。これは指定点の一致を測る。実支払の内訳、資産総量、現在の先端同士の差、過去のブロック全体の再検証には各々別の証跡が必要。

## 配備・restart

1. 最終候補の commit・embedded commit・digest、4台の現行サービス、appdir、DBと設定、署名journal、モデルartifact、空き容量を記録する。旧バックアップのmanifestと整合点も確認する。テスト用コピーと DB を共有する稼働プロセスを作らない。
2. 実ロールアウトは前段の回帰・隔離再生を通した同一バイナリを使う。各サービスの実パスと appdir を確認し、正常停止した定点コピーまたは一貫したsnapshotを取る。署名者を二重に起動しない。保存済みexposure・vote journalを同じ席のまま開く。監視プロセスとリレーの役割を保つ。
3. 新PID・digest・P2Pの実ピアと同期を確認する。前後で同一の pin を上記スクリプトで比較し、既受理 claim の元期限・未決義務・責任lot、未消費/消費済みTicket、報酬UTXO・POSITION balancesを別途照合する。新しい実受賞があれば、その効果を含む選択子でも記録する。

## 隔離 reorg と IBD

- 同じ候補を使い、停止整合コピーを別 appdir、別P2P/RPC、公開ピアから隔離したネットワークで起動する。隔離では席・TB1・BFT署名鍵と本番journalを起動対象から外す。検証元は保存済みの実分岐ブロックと対応する共通祖先・採択済み新枝を持つアーカイブ。現行ネットに枝を送出しない。
- 舊枝を持つノードが新枝を選択する前後で getVirtualChainFromBlock の removedChainBlockHashes、addedChainBlockHashes、acceptedTransactionIds、共通祖先、両先端を保存する。removed が空なら reorg は未実証。両枝の対象claim・債務・旧期限、取り消された支払い、再適用されたTicket・市場残高を、その枝を直接リプレイした参照ノードと照合する。
- 空の**隔離appdir**を使う Pruned と Archival がアーカイブから同期し、元データと同じ pin のヘッダー・復元内部root・UTXOを返すことを確認する。受理・削除済取引、Pruned import epoch、pruning point、未決 Original の資料要求への有効な応答を保存する。新規作成したデータベースの場所と同期経路も記録する。古い Hotfix の IBD 証跡は比較対象として扱う。
- 保持期限内の実 Original を持つ Pruned コピーを通常停止後に再開し、既に sink が一致する Archival peer から cache refill を完了できるか確認する。資料の body hash、claim の対応、再取得後の正規応答が必要。対象となる Original が 0 件なら、同期・restart 合格と、この資料経路の未確認を別に記録する。
- 4 ノード比較ツールは四つの独立した RPC 入口を必要とする。隔離環境の二台比較では、同じノードを重複指定せず、各プロセスの getBlock と getPalwStateCarriage から同じ値を直接照合する。元の DB や既存の署名履歴に巻き戻した古いコピーを上書きしない。

公開候補の全4台配備、候補での再起動・実 reorg・Pruned IBD、新しい実支払いは、主担当が各実行log・ID・照合結果を記録した時点で完了する。
