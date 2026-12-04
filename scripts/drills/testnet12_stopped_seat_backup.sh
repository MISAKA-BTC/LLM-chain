#!/bin/bash
# Runs on the seat itself. The database is backed up and verified separately.
set -euo pipefail
umask 077
unit=${1:?expected seat unit}
case "$unit" in
    misaka-t12-node0.service|misaka-t12-seat5.service|misaka-t12-seat7.service|kaspad-t12.service) ;;
    *) exit 64 ;;
esac
root=/root/bmr1-rollout-e4da2f2-20261202
network="$root/active/misaka-testnet-12"
stopped() {
    [[ $(systemctl show "$unit" -p LoadState --value) == loaded &&
       $(systemctl show "$unit" -p ActiveState --value) == inactive &&
       $(systemctl show "$unit" -p MainPID --value) == 0 ]]
}
stopped || { echo "Seat must already be stopped" >&2; exit 1; }
[[ -f "$network/datadir/meta/CURRENT" ]]
locks=()
while IFS= read -r -d '' lock; do locks+=("$lock"); done < <(find "$network/datadir" -type f -name LOCK -print0)
(( ${#locks[@]} ))
command -v fuser >/dev/null
if fuser -s "${locks[@]}"; then echo 'Database is open' >&2; exit 1; else [[ $? == 1 ]]; fi
base=/root/palw-update-2b67d21d6.prep
install -d -m700 "$base"
dest=$(mktemp -d "$base/stopped-seat.XXXXXXXX")
printf '%s\n' "$dest"
systemctl cat "$unit" > "$dest/unit.conf"
launcher=$(systemctl show "$unit" -p ExecStart --value | sed -n 's/^.*path=\([^ ;]*\).*/\1/p')
[[ -f "$launcher" && -x "$launcher" ]]
printf '%s\n' "$launcher" > "$dest/launcher.path"
install -m700 "$launcher" "$dest/launcher"
cmp "$launcher" "$dest/launcher"
mkdir -m700 "$dest/network"
opts=(-aHAX --numeric-ids --exclude=/datadir --exclude='/datadir.*' --exclude=/logs)
rsync "${opts[@]}" "$network/" "$dest/network/"
rsync "${opts[@]}" -nci --delete "$network/" "$dest/network/" > "$dest/seat-differences"
[[ ! -s "$dest/seat-differences" ]]
if [[ -f /run/misaka-palw/host-ledger-v1 ]]; then
    python3 "$root/copy_host_ledger.py" /run/misaka-palw "$dest/host-ledger"
fi
stopped
printf '%s\n' "$unit" > "$dest/seat-overlay-verified"
