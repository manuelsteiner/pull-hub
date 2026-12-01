#!/usr/bin/env bash
# Ask a hub for its log through pull-web's API and save it when it arrives.
#
#   tools/hub-logs.sh [hub name] [out dir]     defaults: kitchen, backup/logs
#
# The key (scopes hubs:read logs:read logs:request) is read from
# ~/.config/pull-ota/pull-web-<host>-<port>-logs.key or PULL_LOGS_KEY, and goes to curl on stdin,
# never on a command line or into a file. An awake hub answers within seconds (SSE); an asleep
# one at its next wake, so this waits up to WAIT_S (default 120) and then leaves the request open.
set -euo pipefail

SERVER="${PULL_SERVER:-http://192.168.100.11:8091}"
HP="${SERVER#http://}"
KEY="${PULL_LOGS_KEY:-$HOME/.config/pull-ota/pull-web-${HP%%:*}-${HP##*:}-logs.key}"
NAME="${1:-kitchen}"
OUT="${2:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/backup/logs}"
WAIT_S="${WAIT_S:-120}"
[ -r "$KEY" ] || { echo "no key at $KEY" >&2; exit 1; }

api() { # method path
  printf 'Authorization: Bearer %s\n' "$(tr -d '\r\n' < "$KEY")" \
    | curl -sS --fail-with-body -H @- -X "$1" "$SERVER/api/v1$2"
}

HUB="$(api GET /hubs | python3 -c 'import json,sys
n=sys.argv[1]
print(next((h["id"] for h in json.load(sys.stdin)["hubs"] if h["name"]==n), ""))' "$NAME")"
[ -n "$HUB" ] || { echo "no hub named $NAME" >&2; exit 1; }

latest() { api GET "/hubs/$HUB/logs" | python3 -c 'import json,sys
d=json.load(sys.stdin); l=d.get("logs", d) if isinstance(d, dict) else d
print(l[0]["id"] if l else "")'; }

before="$(latest)"
api POST "/hubs/$HUB/logs-request" >/dev/null
echo "asked $NAME ($HUB) for its log, waiting up to $WAIT_S s"
for _ in $(seq 1 $((WAIT_S / 3))); do
  sleep 3
  now="$(latest)"
  if [ -n "$now" ] && [ "$now" != "$before" ]; then
    mkdir -p "$OUT"
    f="$OUT/$NAME-$(date +%Y%m%d-%H%M%S).txt"
    api GET "/hubs/$HUB/logs/$now" | python3 -c 'import json,sys
d=json.load(sys.stdin); sys.stdout.write(d.get("text", "") if isinstance(d, dict) else str(d))' > "$f"
    echo "$f"
    exit 0
  fi
done
echo "no log yet: the request stays open, the hub sends it at its next wake" >&2
exit 2
