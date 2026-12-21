#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/misaka-local-webui-common.sh"
misaka_webui_init "${1:-}" "fresh start"

echo "== prepare VPS source and toolchain =="
ssh root@"$VPS_IP" "MISAKA_REPO_URL='$REPO_URL' MISAKA_REPO_DIR='$REMOTE_REPO' bash -s" <<'REMOTE'
set -eu

export DEBIAN_FRONTEND=noninteractive

apt update
apt -y install \
  curl git ca-certificates \
  build-essential pkg-config libssl-dev \
  protobuf-compiler clang lld tmux ufw rsync

if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
fi

if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

cargo --version
rustc --version

rm -rf "$MISAKA_REPO_DIR"
git clone "$MISAKA_REPO_URL" "$MISAKA_REPO_DIR"
REMOTE

misaka_webui_sync

echo
echo "== build misaka CLI and start remote Web UI =="
ssh root@"$VPS_IP" "MISAKA_PUBLIC_IP='$VPS_IP' MISAKA_NETWORK='$NETWORK' MISAKA_SETUP_PORT='$WEB_PORT' MISAKA_SETUP_TOKEN='$TOKEN' MISAKA_REPO_URL='$REPO_URL' MISAKA_REPO_DIR='$REMOTE_REPO' bash -s" <<'REMOTE'
set -eu

. "$HOME/.cargo/env"

cd "$MISAKA_REPO_DIR"

cargo build --release -p misaka-cli
install -o root -g root -m 0755 target/release/misaka /usr/local/bin/misaka

/usr/local/bin/misaka setup --help >/dev/null

cat >/tmp/misaka-setup-web.sh <<'EOS'
#!/usr/bin/env sh
set -eu
exec /usr/local/bin/misaka \
  --network "$MISAKA_NETWORK" \
  setup web \
  --public \
  --restrict-to-ssh-client \
  --public-ip "$MISAKA_PUBLIC_IP" \
  --port "$MISAKA_SETUP_PORT" \
  --token "$MISAKA_SETUP_TOKEN" \
  --repo-dir "$MISAKA_REPO_DIR" \
  --repo-url "$MISAKA_REPO_URL"
EOS
chmod 0700 /tmp/misaka-setup-web.sh

tmux kill-session -t misaka-setup-web 2>/dev/null || true
tmux new-session -d -s misaka-setup-web \
  "env SSH_CLIENT='${SSH_CLIENT:-}' SSH_CONNECTION='${SSH_CONNECTION:-}' MISAKA_PUBLIC_IP='$MISAKA_PUBLIC_IP' MISAKA_NETWORK='$MISAKA_NETWORK' MISAKA_SETUP_PORT='$MISAKA_SETUP_PORT' MISAKA_SETUP_TOKEN='$MISAKA_SETUP_TOKEN' MISAKA_REPO_DIR='$MISAKA_REPO_DIR' MISAKA_REPO_URL='$MISAKA_REPO_URL' /tmp/misaka-setup-web.sh"

sleep 2
tmux has-session -t misaka-setup-web
REMOTE

misaka_webui_open
