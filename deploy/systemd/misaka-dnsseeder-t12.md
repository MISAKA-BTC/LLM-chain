# Testnet-12 DNSシードの起動前確認

このサービス定義は未配備。公開設定の変更は運営者の承認後に行う。テンプレートの識別子は配布版 2b67d21d6 の公開プロファイルに対応する。新しい発効条件を使う場合は、公開ノードと同じ承認済みの設定ファイル、genesis、params、identity、scheduleを照合する。照合に失敗した場合に実行ファイルの出力で期待値を上書きしない。

1. 現在のunit、drop-in、環境ファイル、実行ファイルとハッシュ、DNS委任、P2P受信条件を保全する。既存の環境変数や起動引数が混ざらないよう、適用予定のunit全体を確認する。
2. 管理者が所有しサービスから変更できない場所に、検証済みLinuxバイナリ、公開用プロファイル、起動用Pythonを置く。動的ユーザーから読み出せる専用配置を使う。unitの既定は /usr/local/libexec/misaka-dnsseeder-t12.py と /etc/misaka/dnsseeder-t12.json。秘密鍵や署名設定は不要。
3. JSON例の sourceCommit に検証済みソースの40桁のコミットID、binarySha256 に検証済み配布物のSHA-256、listenIPv4 に当該ホストのDNS待受IP、localBorshPort にローカルのBorsh RPC待受ポートを設定する。anchors は別ホストの公開IPv4と整数ポートの組の配列で、各要素のキーは ipv4 と port。外部到達性を確認した26311番だけを登録する。DNSのAレコードにポートは含まれない。26341番だけで待ち受けるノードは配布対象から外す。RPCはローカルに保つ。
4. 下記の検査はDNSを起動しない。最初のコマンドは指定されたバイナリを実行するため、信頼できる配布元の確認を先に済ませる。

```sh
python3 -IB /usr/local/libexec/misaka-dnsseeder-t12.py --check /etc/misaka/dnsseeder-t12.json
systemd-analyze verify /etc/systemd/system/misaka-dnsseeder-t12.service
```

5. 隔離ネットワークで、正しいP2P識別子でのA応答、異なる設定の拒否、停止時の取り下げ、空DBの通常ノードからDNSだけを使った接続を確認する。起動前検査では到達性を判定できない。
6. 公開変更の承認後、1台ずつ適用する。委任された権威DNSにUDP・TCPで照会し、外部の再帰リゾルバーと照合する。運営ネットワーク外の通常クライアントでDNS取得、接続、同期を別々に記録する。応答が空、識別子不一致、既存ノードへの影響があれば展開を中止し、当該ホストの変更を保全した旧版に戻す。公開ノードのDB削除や合意パラメーターの変更は行わない。
