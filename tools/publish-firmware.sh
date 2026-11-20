#!/usr/bin/env bash
# Build the firmware and publish it as an OTA release in PocketBase.
#   PB_URL=http://<pull-pb IP>:8090 PB_EMAIL=you@example.com PB_PASSWORD=... tools/publish-firmware.sh [notes]
# Run inside pull-dev. The version is firmware/Cargo.toml's `version`; bump it first.
set -euo pipefail
: "${PB_URL:?PB_URL}" "${PB_EMAIL:?PB_EMAIL}" "${PB_PASSWORD:?PB_PASSWORD}"
cd "$(dirname "$0")/../firmware"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
. ~/.cargo/export-esp.sh
cargo build --release
out=$(mktemp -d); trap 'rm -rf "$out"' EXIT
# The app image only (no bootloader/partition table): that is what esp_ota writes.
espflash save-image --chip esp32s3 target/xtensa-esp32s3-espidf/release/pull-firmware "$out/pull-$version.bin"
sha=$(sha256sum "$out/pull-$version.bin" | cut -d' ' -f1)
token=$(curl -sf -X POST "$PB_URL/api/collections/_superusers/auth-with-password" \
  -H 'Content-Type: application/json' \
  --data "$(python3 -c 'import json,os; print(json.dumps({"identity": os.environ["PB_EMAIL"], "password": os.environ["PB_PASSWORD"]}))')" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
curl -sf -X POST "$PB_URL/api/collections/firmware/records" -H "Authorization: $token" \
  --form-string "version=$version" --form-string "sha256=$sha" --form-string "notes=${1:-}" \
  -F "file=@$out/pull-$version.bin" >/dev/null
echo "published $version ($sha)"
