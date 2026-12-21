# Shared by the local fresh-start and redeploy entry points.
misaka_webui_init() {
  VPS_IP="${1:-${VPS_IP:-}}"
  NETWORK="${MISAKA_NETWORK:-testnet-10}"
  WEB_PORT="${MISAKA_SETUP_PORT:-8787}"
  REMOTE_REPO="${MISAKA_REPO_DIR:-/opt/misakas}"
  REPO_URL="${MISAKA_REPO_URL:-https://github.com/MISAKA-BTC/misakas.git}"

  if [ -z "$VPS_IP" ]; then
    echo "Usage: $0 <VPS_PUBLIC_IP>"
    echo
    echo "Example:"
    echo "  $0 203.0.113.10"
    exit 2
  fi

  LOCAL_REPO=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)

  # Never derive an authentication token from wall-clock time.
  TOKEN="${MISAKA_SETUP_TOKEN:-}"
  if [ -z "$TOKEN" ]; then
    TOKEN=$(openssl rand -hex 24) || {
      echo "OpenSSL failed to generate a setup token." >&2
      exit 1
    }
    [ "${#TOKEN}" -eq 48 ] || exit 1
  fi
  URL="http://${VPS_IP}:${WEB_PORT}/setup?token=${TOKEN}"

  echo "== MISAKA local Web UI $2 =="
  echo "VPS:      ${VPS_IP}"
  echo "Network:  ${NETWORK}"
  echo "Port:     ${WEB_PORT}"
  echo "Local:    ${LOCAL_REPO}"
  echo "Remote:   ${REMOTE_REPO}"
  echo
}

misaka_webui_sync() {
  echo
  echo "== sync local working tree to VPS =="
  rsync -av --delete \
    --exclude '.git' \
    --exclude 'target' \
    --exclude '.DS_Store' \
    "$LOCAL_REPO"/ \
    root@"$VPS_IP":"$REMOTE_REPO"/
}

misaka_webui_open() {
  echo
  echo "MISAKA Setup Web UI:"
  echo "  ${URL}"
  echo

  if command -v open >/dev/null 2>&1; then
    open "$URL"
  elif command -v xdg-open >/dev/null 2>&1; then
    xdg-open "$URL" >/dev/null 2>&1 || true
  else
    echo "Open the URL above in your browser."
  fi

  echo "Remote Web UI is running in tmux session: misaka-setup-web"
  echo "To reopen or show the URL again:"
  echo "  ssh root@${VPS_IP} 'misaka --network ${NETWORK} setup web-resume'"
  echo "To stop it:"
  echo "  ssh root@${VPS_IP} 'misaka --network ${NETWORK} setup web-stop'"
}
