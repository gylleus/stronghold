#!/bin/sh
# Preserve pending tool input without answering or changing Claude's decision.
exec >/dev/null 2>&1
umask 077
dir=${STRONGHOLD_DATA_DIR:-${MYRSTACK_DATA_DIR:-$HOME/Library/Application Support/Stronghold}}/pending-prompts
mkdir -p "$dir" || exit 0
tmp=$(mktemp "$dir/.prompt.XXXXXX") || exit 0
trap 'rm -f "$tmp"' 0
cat >"$tmp" || exit 0
session_id=$(tr '\n\r' '  ' <"$tmp" | awk '
  match($0, /"session_id"[[:space:]]*:[[:space:]]*"[a-zA-Z0-9_-]+"/) {
    value = substr($0, RSTART, RLENGTH)
    sub(/^[^:]*:[[:space:]]*"/, "", value)
    sub(/"$/, "", value)
    print value
    exit
  }')
case "$session_id" in ''|*[!a-zA-Z0-9_-]*) exit 0 ;; esac
session_dir="$dir/$session_id"
mkdir -p "$session_dir" || exit 0
record=$(mktemp "$session_dir/.record.XXXXXX") || exit 0
mv -f "$tmp" "$record.json" || exit 0
rm -f "$record"
find "$session_dir" -type f -mtime +0 -exec rm -f {} \;
exit 0
