# actual local packet pathの投影条件

canonical-setup / resident のcontrollerInputs.localPacketPaths=[Q]は、実際にlocal heartbeat readerを起動する唯一producerの入力pathを表す。全4ノードの環境から他pathを無根拠に消したものとしては扱わない。

installation readerはactual launch / process argv / 公開envから以下を認証する。

1. 単一の --palw-produce と、単一の --palw-heartbeat-miner-address が、別々のサービス設定としてnode 1へ結び付く。
2. node 1の実MISAKA_HEARTBEAT_MAD2_PACKETがQであり、現在のnative packet / publication configurationの実pathと一致する。
3. 他3ノードはheartbeat minerを起動していない。followersに旧packet envが残る場合、その全pathをretainedPublicPacketPathsとactual conflict reviewへ保持する。現在要履行の旧義務を捨てたことにはしない。
4. readerが認証するactual setupRuntime / workerRuntime receiptへ、全pathの保持、sole heartbeat producerの根拠、公開conflict reviewを結ぶ。

この条件が揃えば、pacerのactive localPacketPathsは[Q]に投影できる。pacer自体もtopologyの唯一heartbeat addressがseat 1であることを要求する。unknown extra active publisherや第2のheartbeat minerは許可しない。

source根拠: /Users/wata/Downloads/palw-testnet-work/rdc-wip-c462-merge/kaspad/src/daemon.rs。SHA256=f89755439e79676329462f187571e840706c6f8b002e7ff3019aeaaf5a472a1a。1548のpalw_produce分岐と1838のpalw_heartbeat_miner_address / heartbeat_fence分岐は別である。sole palw-produceだけでは、他ノードのlocal heartbeat読み取りが無効である証明にならない。

初期activationの全path preflightは既存の別契約を維持する。この追補を理由にそのreview対象を自動で削らない。時計・permit・source・ノード操作はこの追補作成時にも0。
