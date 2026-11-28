#!/usr/bin/env bash
# Package the hub firmware for updates over Wi-Fi: signed manifest + image, ready to upload.
# Same format as the ShotStopper's (AcaiaArduinoBLE FORK.md, "Updates over Wi-Fi").
#
#   tools/ota-release.sh image [dev]    # 1. in pull-dev: release build + app image
#   tools/ota-release.sh sign [key.pem] # 2. where the private key is (default below)
#   tools/ota-release.sh upload [channel] [server]  # 3. to pull-web (stores it; serves it
#                                       #    from /hub/ or /hub/<channel>/, e.g. dev)
#   tools/ota-release.sh serve <channel|main> <build> [server]  # serve an uploaded build
#
# upload/serve use a pull-web firmware upload key (Settings, Firmware, Upload keys):
# $PULL_FIRMWARE_KEY, else ~/.config/pull-ota/pull-web-<host>-<port>.key (never in the repo).
# Server default: production, http://192.168.100.11:8091 (main channel only: the kitchen hub).
# The dev board is on staging's dev channel: upload dev http://192.168.100.11:8092.
#
# Raise `build` under [package.metadata.ota] in firmware/Cargo.toml (and `version`) first.
# Versions are x.y.z (Cargo.toml). `image dev` makes a test build for hub/dev, version
# x.y.z-dev (file hub-x.y.z-dev.bin): built with the
# memory checks of firmware/sdkconfig.debug, its ELF kept in backup/elf/ (to decode
# crash dumps). Builds and versions count on in one sequence for both folders.
# Output: firmware/target/ota/hub/{manifest.json, hub-<version>.bin}
# Upload both into /hub/dev/ (test board) or /hub/ on the update host: the .bin first, the manifest last, so a hub
# never sees a manifest whose image is not there yet. Serve them with a Content-Length
# (plain static files do).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="$ROOT/firmware"
STAGE="$FW/target/ota/stage"
OUT="$FW/target/ota/hub"
PRODUCT=hub

version() { sed -n 's/^version = "\(.*\)"$/\1/p' "$FW/Cargo.toml" | head -1; }
build() { sed -n '/^\[package\.metadata\.ota\]/,/^\[/s/^build = \([0-9]\+\)$/\1/p' "$FW/Cargo.toml"; }

case "${1:-}" in
image)
  VERSION="$(version)"; BUILD="$(build)"
  [ -n "$VERSION" ] && [ -n "$BUILD" ] || { echo "cannot read version / build from firmware/Cargo.toml" >&2; exit 1; }
  cd "$FW"
  . ~/.cargo/export-esp.sh
  # Published images must not carry secrets.rs (Wi-Fi, hub token): build with
  # the empty defaults. This rebuilds the firmware crate; the next plain build
  # (for a cable flash) puts the secrets back.
  CHANNEL="${2:-}"
  [ -z "$CHANNEL" ] || [ "$CHANNEL" = dev ] || { echo "image [dev]" >&2; exit 1; }
  if [ "$CHANNEL" = dev ]; then
    VERSION="$VERSION-dev"
    export PULL_VERSION="$VERSION"   # what the firmware shows (src/ota.rs)
    # Diagnostic build; esp-idf-sys rebuilds ESP-IDF when this changes, both ways.
    export ESP_IDF_SDKCONFIG_DEFAULTS="$FW/sdkconfig.defaults;$FW/sdkconfig.debug"
    export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
  fi
  [ "$CHANNEL" = dev ] || unset PULL_VERSION
  PULL_NO_SECRETS=1 cargo build --release
  # No function may move the stack pointer without MOVSP (the start-up crash).
  "$ROOT/tools/check-realign.sh" target/xtensa-esp32s3-espidf/release/pull-firmware
  mkdir -p "$STAGE"
  if [ "$CHANNEL" = dev ]; then
    mkdir -p "$ROOT/backup/elf"
    cp target/xtensa-esp32s3-espidf/release/pull-firmware "$ROOT/backup/elf/hub-$VERSION.elf"
  fi
  # The app image only (no bootloader or partition table): that is what esp_ota writes.
  espflash save-image --chip esp32s3 target/xtensa-esp32s3-espidf/release/pull-firmware "$STAGE/hub.bin"
  printf '%s %s %s\n' "$BUILD" "$VERSION" "$CHANNEL" > "$STAGE/hub.release"
  echo "image for build $BUILD ($VERSION): $STAGE/hub.bin; now: tools/ota-release.sh sign"
  ;;
sign)
  KEY="${2:-$HOME/.config/pull-ota/hub-ota.key.pem}"
  PUB="$ROOT/keys/hub-ota.pub.pem"
  BIN="$STAGE/hub.bin"
  [ -r "$KEY" ] || { echo "no private key at $KEY" >&2; exit 1; }
  [ -r "$BIN" ] && [ -r "$STAGE/hub.release" ] || { echo "no image, run tools/ota-release.sh image in pull-dev first" >&2; exit 1; }
  read -r BUILD VERSION CHANNEL < "$STAGE/hub.release"
  # The output mirrors the update host: target/ota/hub/ and target/ota/hub/dev/.
  OUT="$OUT${CHANNEL:+/$CHANNEL}"
  [ "$BUILD" = "$(build)" ] && [ "${VERSION%-dev}" = "$(version)" ] \
    || { echo "the image is build $BUILD ($VERSION), Cargo.toml says $(build) ($(version)): rebuild" >&2; exit 1; }
  # No credentials in a published image: every non-empty value in secrets.rs
  # (Wi-Fi, server, token) must be absent from it.
  SECRETS="$FW/src/secrets.rs"
  if [ -r "$SECRETS" ]; then
    while IFS= read -r v; do
      [ -n "$v" ] || continue
      if grep -qaF -- "$v" "$BIN"; then
        echo "the image contains a value from secrets.rs: rebuild with tools/ota-release.sh image" >&2; exit 1
      fi
    done < <(sed -n 's/^pub const [A-Z_]*: &str = "\(.*\)";$/\1/p' "$SECRETS" | sed 's/\\\(.\)/\1/g')
  fi
  # The key must be the one the firmware trusts.
  cmp -s <(openssl ec -in "$KEY" -pubout 2>/dev/null) "$PUB" \
    || { echo "$KEY does not match keys/hub-ota.pub.pem" >&2; exit 1; }

  FILE="$PRODUCT-$VERSION.bin"
  SIZE="$(stat -c %s "$BIN")"
  SHA="$(sha256sum "$BIN" | cut -d' ' -f1)"
  # Exactly what the firmware verifies: product|build|version|file|size|sha256
  SIGNED="$PRODUCT|$BUILD|$VERSION|$FILE|$SIZE|$SHA"
  SIG="$(printf '%s' "$SIGNED" | openssl dgst -sha256 -sign "$KEY" | od -An -v -tx1 | tr -d ' \n')"
  # Check it with the public key in the repo, as the hub will
  printf '%s' "$SIGNED" | openssl dgst -sha256 -verify "$PUB" -signature <(printf '%s' "$SIG" | xxd -r -p) >/dev/null

  rm -f "$OUT"/*.bin "$OUT"/manifest.json   # files only: hub/dev lives inside hub/
  mkdir -p "$OUT"
  cp "$BIN" "$OUT/$FILE"
  cat > "$OUT/manifest.json" <<EOF
{
  "product": "$PRODUCT",
  "version": "$VERSION",
  "build": $BUILD,
  "file": "$FILE",
  "size": $SIZE,
  "sha256": "$SHA",
  "sig": "$SIG"
}
EOF
  echo "build $BUILD ($VERSION), $SIZE bytes, signature verified"
  DEST="root@web.lan:/opt/service-deployment/pull-updates/$PRODUCT"
  DEST="$DEST${CHANNEL:+/$CHANNEL}"
  cat <<EOF

Upload (.bin first, the manifest last via /tmp):
  cd $OUT
  scp $FILE ${DEST}/
  scp manifest.json ${DEST%%:*}:/tmp/manifest.json
  ssh ${DEST%%:*} 'mv /tmp/manifest.json ${DEST#*:}/manifest.json'
EOF
  ;;
upload|serve)
  if [ "$1" = upload ]; then CH="${2:-}"; SERVER="${3:-http://192.168.100.11:8091}"; else CH="${2:?channel (main or dev)}"; B="${3:?build}"; SERVER="${4:-http://192.168.100.11:8091}"; fi
  HOST="${SERVER#*://}"; HOST="${HOST%%/*}"
  KEYFILE="$HOME/.config/pull-ota/pull-web-${HOST/:/-}.key"
  KEY="${PULL_FIRMWARE_KEY:-$( [ -r "$KEYFILE" ] && tr -d '\r\n' < "$KEYFILE" || true )}"
  [ -n "$KEY" ] || { echo "no firmware upload key: set PULL_FIRMWARE_KEY or put it in $KEYFILE" >&2; exit 1; }
  # The key goes through a header file, not the command line (ps would show it).
  HDR="$(mktemp)"; trap 'rm -f "$HDR"' EXIT; chmod 600 "$HDR"
  printf 'Authorization: Bearer %s\n' "$KEY" > "$HDR"
  if [ "$1" = upload ]; then
    [ -r "$OUT/manifest.json" ] || { echo "nothing signed in $OUT: run sign first" >&2; exit 1; }
    FILE="$(sed -n 's/.*"file": "\(.*\)".*/\1/p' "$OUT/manifest.json")"
    Q=""; [ "$CH" = main ] && CH=""
    [ -n "$CH" ] && Q="?channel=$PRODUCT/$CH"
    [ -z "$CH" ] && [ -n "${2:-}" ] && Q="?channel=$PRODUCT"
    curl -sS -H @"$HDR" -F manifest=@"$OUT/manifest.json" -F image=@"$OUT/$FILE" "$SERVER/api/v1/firmware$Q" -w '\nHTTP %{http_code}\n'
  else
    C="$PRODUCT"; [ "$CH" != main ] && C="$PRODUCT/$CH"
    curl -sS -H @"$HDR" -H 'Content-Type: application/json' -d "{\"channel\": \"$C\", \"build\": $B}" "$SERVER/api/v1/firmware/serve" -w '\nHTTP %{http_code}\n'
  fi
  ;;
*)
  sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
  exit 1
  ;;
esac
