#!/usr/bin/env bash
# Run as an unprivileged user in the Arch build container. All machine changes are fixtures.
set -euo pipefail
[[ -e /.dockerenv && $EUID != 0 ]] || exit 2
manager=$(realpath "${1:?path to speshell-system}")
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export HOME="$home" XDG_CONFIG_HOME="$home/config" XDG_DATA_HOME="$home/data"
export PATH="$HOME/bin:$PATH"
mkdir "$HOME/bin"
cd "$HOME"
# Refuse any real system action. Simulate failure of a replacement transaction.
cat > bin/paru <<'STUB'
#!/bin/sh
echo "$*" >> "$HOME/transactions"
exit 1
STUB
chmod +x bin/paru
ln -s paru bin/sudo
ln -s paru bin/systemctl

"$manager" init
config="$XDG_CONFIG_HOME/speshell/system"
data="$XDG_DATA_HOME/speshell/system"
machine=$(echo "$config"/*.conf)
cd "$config"
mkdir -p files/base
echo first > files/base/example
cat >base.conf <<'MODULE'
file ~/.example
on ~/.example: echo hook >> ~/events
run echo once >> ~/events
MODULE
"$manager" enable base
"$manager" apply --yes
[[ $(readlink "$HOME/.example") == "$config/files/base/example" ]]
"$manager" apply --yes
[[ $(cat "$HOME/events") == $'hook\nonce' ]]
rm "$HOME/.example"
echo mine > "$HOME/.example"
"$manager" adopt ~/.example
grep -qx mine files/base/example
"$manager" disable base
"$manager" apply --yes
[[ ! -L $HOME/.example ]]
# Persist the first file if a subsequent file could not be placed.
echo 'file ~/blocked/child example' >> base.conf
mkdir -m 555 "$HOME/blocked"
"$manager" enable base
if "$manager" apply --yes; then exit 1; fi
grep -Fq "$HOME/.example" "$data/state.json"
chmod 755 "$HOME/blocked"
"$manager" apply --yes
[[ -L $HOME/blocked/child ]]
[[ ! -f $HOME/transactions ]]

# Failure of a replacement must precede any removal or change to the journal.
old=$(tail -1 "$machine")
"$manager" remove "$old"
"$manager" add base missing-replacement
cp "$data/state.json" "$HOME/before"
if "$manager" apply --yes; then exit 1; fi
[[ $(cat "$HOME/transactions") == '-S --needed -- missing-replacement' ]]
cmp "$data/state.json" "$HOME/before"
echo 'Manager integration passed'
