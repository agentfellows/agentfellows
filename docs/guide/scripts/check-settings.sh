#!/bin/sh
# Fails when a program reads a FELLA_ variable that the Configuration page
# (docs/guide/src/settings.md) does not list. Every variable is read by
# its literal name, so a search of the Rust sources finds them all; tests
# are left out, since they set names of their own.
set -eu
cd "$(dirname "$0")/../../.."
page=docs/guide/src/settings.md
read_names=$(grep -rhoE '"FELLA_[A-Z0-9_]+"' --include='*.rs' \
    --exclude-dir=tests --exclude-dir=target --exclude-dir=vendor . \
  | sed 's/"//g' | sort -u)
missing=0
for name in $read_names; do
  if ! grep -q "\`$name\`" "$page"; then
    echo "$page does not list $name"
    missing=1
  fi
done
[ "$missing" -eq 0 ] && echo "every FELLA_ variable the programs read is on $page"
exit "$missing"
