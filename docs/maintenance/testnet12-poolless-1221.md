# Testnet12で自前ノードや旧採掘プールを使わずに有償Claimを確認する

調査対象は `b50c55f117` の通常T12・Unix版CLI。**利用者は自分の端末で `kaspad` を起動せず、外部ノードのBorsh wRPCから個別の有償登録とOriginal提出を行える。** 旧採掘プールへの参加や、通常Attempt用の `palw-remote-miner`、Free Prompt経由の投入は不要。利用者側にモデル実行環境、ローカル署名権限、担保・手数料入力、署名原本を保持する専用outboxが必要。公開網での完走は未確認。

## 接続と受付の条件

- [wallet::connect](../../misaka/apps/cli/src/wallet.rs) は明示した `--rpc` を優先する。外部には認証したWSS接続先等を指定する。省略時は設定・端末の登録先を参照し、最終既定値はloopback。同期・UTXO index・network・genesis・合意ID・日程を照合し、稼働版が使う合意上書き設定も一致させる。外部ノードで選択ヘッダ、[親状態の全ページ](../../misaka/palw/sdk/src/state_carriage_rpc.rs)、必要な過去の本文、UTXO・mempool、ブロックテンプレート、受理履歴、取引提出を利用できること。単一の応答だけで選択枝の正しさを独立確認したとは扱わない。
- [mine-paid-series](../../misaka/apps/cli/src/paid_submission/miner_series.rs) の通常経路は `shared_exec=false`、`producer_rpc` と `follow_on` を省略。各Jobに確定したassignmentまたは先代権限に基づく後継指定を用いる。報酬のあるPANELには[独立候補への署名済み支払指図](../../misaka/apps/cli/src/paid_submission/panel_directions.rs)を揃える。`successor-of-job` は `follow_on` を要し、[その受付](../../misaka/apps/cli/src/paid_submission/follow_on.rs)はGC2/P2の開示とPLAN6を要求する。通常T12の連続運転に流用しない。
- 共有EXECを選ぶ場合だけ `shared_exec=true` とし、[登録案](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)を `producer_rpc`（省略時は接続中のノード）へ送る。[submitPaidExecDraft](../../rpc/service/src/service.rs) には受信ノード側の絶対パス `MISAKA_PAID_EXEC_DRAFT_INBOX` が必要。同じ親の2件以上を、専用手数料とPANEL指図を持つ[assemble-paid-exec](../../misaka/apps/cli/src/paid_submission/producer_exec_watch.rs) が集約する。受領応答は登録成立を示さない。`getPalwProducerFacts` は状態照会用。ClaimとFinalには各workerの `--rpc` を使う。

## 公開確認手順

1. 異なる4 peerの同期、合意設定と選択枝を照合し、信頼できる選択ブロックを `DAA:hash` で固定する。MAD2採択・採掘認可、TB1共同ReadyとPREPAREDを照合し、[通常登録](../../misaka/apps/cli/src/paid_registration.rs)に `owner_verification_key` を指定する。次の未署名検査では実際のEXEC締切候補で `native-unsigned-admission-quote` が返った場合に限り原資・手数料・Court容量の見積もりが成立する。提案準備額や未発効の初回枠は使用不可。

   ```sh
   misaka --network testnet-12 --rpc "$RPC" mining mine-paid-series \
     --manifest "$MANIFEST" --outbox "$OUTBOX" --checkpoint "$CHECKPOINT" --quote
   ```

2. 公開署名・送信の承認後に限り同じ設定で `--quote` を外して通常運転する。署名前にworkerが最新のUTXOとmempool競合を再確認する。登録の選択、EXEC証明書、唯一Ticketの自然当選とOriginal受理を追う。選出された独立G14席の完全再実行・承認とFinal提出には、各担当の [follow-paid-claim](../../misaka/apps/cli/src/paid_submission/selected_replay.rs) を同じ `--assignment` とslot、役務別の `--request`、`--output-packet`、`--watch-until-daa` で稼働させる。資料提供、公開反証、Courtと元契約の原期限を維持する。再起動時は保存した同一原本を照合する。
3. Finalを反映した親を持つ共通の選択子を固定し、4接続先のpeer ID・合意設定・選択枝を再確認してから[同じClaimを個別に読む](../../misaka/apps/cli/src/paid_submission.rs)。`stateParent`、状態root、Original、選出席・承認ブロック、Court結果、同一Claimの `publicFinalReceipt`（marker、Final DAA、担当者、minerBond、支払先）を照合する。先端の本文や送信成功だけでは合格にしない。

   ```sh
   misaka --network testnet-12 --rpc "$RPC" mining review-g14-claim \
     --pinned-block "$CHILD" --claim "$CLAIM" --require-original --final-marker "$MARKER"
   ```

[review-continuous-awards](../../misaka/apps/cli/src/paid_submission/continuous_awards.rs) は隔離Devnetのloopback専用。公開の外部RPCでの全機能・原期限内の応答、無人再開、4台Finalは実証待ち。Final後に原資が不足し、認可済みの[受賞原資要求](../../misaka/apps/cli/src/paid_submission/selected_award.rs)を使う場合は別途producerとの要求ディレクトリ連携が必要。受賞・成熟・決済は個別に確認する。
