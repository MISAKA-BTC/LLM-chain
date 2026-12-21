#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$SCRIPT_DIR/misaka-local-webui-common.sh"
misaka_webui_init "${1:-}" "redeploy"
RUN_TESTS="${MISAKA_RUN_TESTS:-0}"

echo "== check remote repo and cargo =="
ssh root@"$VPS_IP" "MISAKA_REPO_DIR='$REMOTE_REPO' bash -s" <<'REMOTE'
set -eu

if [ ! -d "$MISAKA_REPO_DIR" ] || [ ! -f "$MISAKA_REPO_DIR/Cargo.toml" ]; then
  echo "Remote repo is missing: $MISAKA_REPO_DIR"
  echo "Run scripts/ops/misaka-local-webui-fresh-start.sh first, or clone misakas to /opt/misakas."
  exit 2
fi

if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo is missing. Run scripts/ops/misaka-local-webui-fresh-start.sh first."
  exit 2
fi

cargo --version
REMOTE

misaka_webui_sync

echo
echo "== build/install misaka CLI and restart Web UI =="
ssh root@"$VPS_IP" "MISAKA_PUBLIC_IP='$VPS_IP' MISAKA_NETWORK='$NETWORK' MISAKA_SETUP_PORT='$WEB_PORT' MISAKA_SETUP_TOKEN='$TOKEN' MISAKA_REPO_URL='$REPO_URL' MISAKA_REPO_DIR='$REMOTE_REPO' MISAKA_RUN_TESTS='$RUN_TESTS' bash -s" <<'REMOTE'
set -eu

. "$HOME/.cargo/env"
cd "$MISAKA_REPO_DIR"

cargo fmt -p misaka-cli --check
if [ "$MISAKA_RUN_TESTS" = "1" ]; then
  cargo test -p misaka-cli
fi
cargo build --release -p misaka-cli
install -o root -g root -m 0755 target/release/misaka /usr/local/bin/misaka

/usr/local/bin/misaka --network "$MISAKA_NETWORK" setup --help >/dev/null

/usr/local/bin/misaka --network "$MISAKA_NETWORK" setup web-stop 2>/dev/null || true
tmux kill-session -t misaka-setup-web 2>/dev/null || true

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

tmux new-session -d -s misaka-setup-web \
  "env SSH_CLIENT='${SSH_CLIENT:-}' SSH_CONNECTION='${SSH_CONNECTION:-}' MISAKA_PUBLIC_IP='$MISAKA_PUBLIC_IP' MISAKA_NETWORK='$MISAKA_NETWORK' MISAKA_SETUP_PORT='$MISAKA_SETUP_PORT' MISAKA_SETUP_TOKEN='$MISAKA_SETUP_TOKEN' MISAKA_REPO_DIR='$MISAKA_REPO_DIR' MISAKA_REPO_URL='$MISAKA_REPO_URL' /tmp/misaka-setup-web.sh"

sleep 2
tmux has-session -t misaka-setup-web
REMOTE

misaka_webui_open
