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
ledger=/run/misaka-palw/host-ledger-v1
ledger_helper="$root/copy_host_ledger.py"
ledger_check() {
    # Only the relay was observed without this host ledger. A new ledger on
    # that unit is also part of the backup if present.
    if [[ "$unit" == kaspad-t12.service && ! -e "$ledger" && ! -L "$ledger" ]]; then
        echo absent
        return
    fi
    [[ -f "$ledger" && ! -L "$ledger" && -f "$ledger.lock" && ! -L "$ledger.lock" ]] || return 1
    [[ -f "$ledger_helper" && ! -L "$ledger_helper" &&
       $(sha256sum "$ledger_helper" | cut -d' ' -f1) == a06ff785065856f9096594dc5683b0293b53991a30150d051a279a5bbdf1c942 ]] || return 1
    echo present
}
stopped() {
    [[ $(systemctl show "$unit" -p LoadState --value) == loaded &&
       $(systemctl show "$unit" -p ActiveState --value) == inactive &&
       $(systemctl show "$unit" -p MainPID --value) == 0 &&
       $(systemctl show "$unit" -p Result --value) == success &&
       $(systemctl show "$unit" -p ExecMainStatus --value) == 0 ]]
}
stopped || { echo "Seat must already be stopped" >&2; exit 1; }
boot=$(sha256sum /proc/sys/kernel/random/boot_id | cut -d' ' -f1)
epoch=$(systemctl show "$unit" -p InactiveEnterTimestampMonotonic --value)
[[ "$epoch" =~ ^[1-9][0-9]*$ ]] || exit 1
ledger_state=$(ledger_check) || exit 1
[[ -f "$network/datadir/meta/CURRENT" ]] || exit 1
locks=()
while IFS= read -r -d '' lock; do locks+=("$lock"); done < <(find "$network/datadir" -type f -name LOCK -print0)
(( ${#locks[@]} )) || exit 1
command -v fuser >/dev/null
if fuser -s "${locks[@]}"; then echo 'Database is open' >&2; exit 1; else [[ $? == 1 ]] || exit 1; fi
case "${2:-2b67d21d6}" in
    2b67d21d6) base=/root/palw-update-2b67d21d6.prep ;;
    7ad4e4638) base=/root/palw-update-7ad4e4638.prep ;;
    *) exit 64 ;;
esac
[[ ! -L "$base" ]] || exit 1
install -d -m700 "$base"
dest=$(mktemp -d "$base/stopped-seat.XXXXXXXX")
printf '%s\n' "$dest"
systemctl cat "$unit" > "$dest/unit.conf"
launcher=$(systemctl show "$unit" -p ExecStart --value | sed -n 's/^.*path=\([^ ;]*\).*/\1/p')
[[ -f "$launcher" && -x "$launcher" && ! -L "$launcher" ]] || exit 1
if [[ ${2:-} == 7ad4e4638 ]]; then
    [[ "$launcher" == /root/palw-node-candidate-7ad4e4638/start-candidate ]] || exit 1
fi
printf '%s\n' "$launcher" > "$dest/launcher.path"
install -m700 "$launcher" "$dest/launcher"
cmp "$launcher" "$dest/launcher"
mkdir -m700 "$dest/network"
opts=(-aHAX --numeric-ids --exclude=/datadir --exclude='/datadir.*' --exclude=/logs)
rsync "${opts[@]}" "$network/" "$dest/network/"
rsync "${opts[@]}" -nci --delete "$network/" "$dest/network/" > "$dest/seat-differences"
[[ ! -s "$dest/seat-differences" ]] || exit 1
[[ $(ledger_check) == "$ledger_state" ]] || exit 1
if [[ "$ledger_state" == present ]]; then
    python3 -IB "$ledger_helper" /run/misaka-palw "$dest/host-ledger"
    cmp "$ledger" "$dest/host-ledger/host-ledger-v1"
    cmp "$ledger.lock" "$dest/host-ledger/host-ledger-v1.lock"
fi
stopped || exit 1
[[ $(systemctl show "$unit" -p InactiveEnterTimestampMonotonic --value) == "$epoch" ]] || exit 1
[[ $(ledger_check) == "$ledger_state" ]] || exit 1
[[ $(sha256sum /proc/sys/kernel/random/boot_id | cut -d' ' -f1) == "$boot" ]] || exit 1
printf '%s\n' "$boot" > "$dest/boot-sha256"
printf '%s\n' "$epoch" > "$dest/stopped-since"
printf '%s\n' "$ledger_state" > "$dest/ledger-state"
printf '%s\n' "$unit" > "$dest/seat-overlay-verified"
