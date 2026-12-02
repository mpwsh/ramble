#!/bin/bash
# Builds Ramble.app from release binaries, and what is published from it:
#
#   OUT_DIR/Ramble.app                     the app
#   OUT_DIR/ramble-v<version>-macos.dmg    the download: the app and an
#                                          Applications shortcut
#   OUT_DIR/ramble-v<version>-macos.zip    the app alone, for the updater
#                                          (an app can't install a dmg)
#
# Usage: packaging/macos/package.sh VERSION BINARY [BINARY2] OUT_DIR
#
# One binary (yours from `cargo build --release`) makes an app for that
# Mac; two (arm64 and x86_64) are joined into one universal app. Releases
# pass one, the Apple silicon build: there is no Intel build (see
# release.yml). Locally, to get something you can double-click:
#
#   cargo build --release
#   NO_DMG=1 packaging/macos/package.sh dev target/release/ramble target/mac
#   open target/mac/Ramble.app        # or drag it into Applications
#
# Signing, from the environment:
#   SIGN_IDENTITY  a "Developer ID Application" identity (SHA-1 or name):
#                  signed with the hardened runtime. Empty: signed ad hoc,
#                  which macOS opens after the user allows it once.
#   KEYCHAIN       the keychain holding it (optional).
#   NOTARIZE=1     also notarize the app and the disk image and staple the
#                  tickets; needs SIGN_IDENTITY and an App Store Connect
#                  API key: ASC_KEY_PATH (the .p8), ASC_KEY_ID, ASC_ISSUER_ID.
#   NO_DMG=1       skip the disk image (local builds).
set -euo pipefail

fail() {
  echo "error: $*" >&2
  exit 1
}

case "$#" in
  3) VERSION="$1"; BINS=("$2"); OUT_DIR="$3" ;;
  4) VERSION="$1"; BINS=("$2" "$3"); OUT_DIR="$4" ;;
  *) fail "usage: $0 VERSION BINARY [BINARY2] OUT_DIR" ;;
esac
SIGN_IDENTITY="${SIGN_IDENTITY:-}"
NOTARIZE="${NOTARIZE:-}"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [ "$NOTARIZE" = 1 ]; then
  [ -n "$SIGN_IDENTITY" ] || fail "notarizing needs a Developer ID identity (SIGN_IDENTITY)"
  for NAME in ASC_KEY_PATH ASC_KEY_ID ASC_ISSUER_ID; do
    [ -n "${!NAME:-}" ] || fail "notarizing needs $NAME (the App Store Connect API key)"
  done
fi

APP="$WORK/Ramble.app"
CONTENTS="$APP/Contents"
mkdir -p "$CONTENTS/MacOS" "$CONTENTS/Resources" "$OUT_DIR"

# ── The bundle ────────────────────────────────────────────────────────
if [ "${#BINS[@]}" -eq 2 ]; then
  lipo -create -output "$CONTENTS/MacOS/ramble" "${BINS[0]}" "${BINS[1]}"
else
  cp "${BINS[0]}" "$CONTENTS/MacOS/ramble"
fi
chmod 755 "$CONTENTS/MacOS/ramble"
ARCHS="$(lipo -archs "$CONTENTS/MacOS/ramble")"
if [ "${#BINS[@]}" -eq 2 ]; then
  case " $ARCHS " in *" arm64 "*) ;; *) fail "no arm64 slice ($ARCHS)" ;; esac
  case " $ARCHS " in *" x86_64 "*) ;; *) fail "no x86_64 slice ($ARCHS)" ;; esac
fi
echo "ramble: $ARCHS"

sed "s/__VERSION__/$VERSION/g" "$HERE/Info.plist" > "$CONTENTS/Info.plist"
plutil -lint "$CONTENTS/Info.plist" >/dev/null
printf 'APPL????' > "$CONTENTS/PkgInfo"
cp "$HERE/Ramble.icns" "$CONTENTS/Resources/Ramble.icns"

# ── Signing ───────────────────────────────────────────────────────────
KEYCHAIN_ARGS=()
if [ -n "${KEYCHAIN:-}" ]; then
  KEYCHAIN_ARGS=(--keychain "$KEYCHAIN")
fi
if [ -n "$SIGN_IDENTITY" ]; then
  codesign --force --timestamp --options runtime \
    --entitlements "$HERE/ramble.entitlements" \
    --sign "$SIGN_IDENTITY" ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} "$APP"
else
  echo "note: no Developer ID, so Ramble.app is signed ad hoc; a downloaded copy opens after Privacy & Security → Open Anyway"
  codesign --force --sign - "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"

zip_app() {
  ditto -c -k --norsrc --noextattr --noqtn --noacl --keepParent "$APP" "$1"
}

notarize() {
  local file="$1" result="$WORK/notary.json" status id
  xcrun notarytool submit "$file" \
    --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" \
    --wait --timeout 30m --output-format json > "$result" || true
  status="$(plutil -extract status raw -o - "$result" 2>/dev/null || echo unknown)"
  id="$(plutil -extract id raw -o - "$result" 2>/dev/null || echo unknown)"
  echo "notarization of $(basename "$file"): $status ($id)"
  if [ "$status" != "Accepted" ]; then
    cat "$result" >&2 || true
    if [ "$id" != unknown ]; then
      xcrun notarytool log "$id" \
        --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" >&2 || true
    fi
    fail "Apple did not notarize $(basename "$file") ($status)"
  fi
}

if [ "$NOTARIZE" = 1 ]; then
  zip_app "$WORK/notarize.zip"
  notarize "$WORK/notarize.zip"
  xcrun stapler staple "$APP"
fi

rm -rf "$OUT_DIR/Ramble.app"
ditto "$APP" "$OUT_DIR/Ramble.app"

# ── The updater's zip ─────────────────────────────────────────────────
# The app as signed (and stapled): the updater swaps it in whole.
if [ "${NO_DMG:-}" != 1 ]; then
  zip_app "$OUT_DIR/ramble-v$VERSION-macos.zip"
fi

# ── The disk image ────────────────────────────────────────────────────
if [ "${NO_DMG:-}" != 1 ]; then
  DMG="$OUT_DIR/ramble-v$VERSION-macos.dmg"
  STAGE="$WORK/dmg"
  mkdir -p "$STAGE"
  ditto "$APP" "$STAGE/Ramble.app"
  ln -s /Applications "$STAGE/Applications"
  rm -f "$DMG"
  # hdiutil now and then fails on a busy runner ("Resource busy"): retry.
  for ATTEMPT in 1 2 3; do
    if hdiutil create -volname "Ramble" -srcfolder "$STAGE" -fs HFS+ \
         -format UDZO -imagekey zlib-level=9 -ov "$DMG"; then
      break
    fi
    [ "$ATTEMPT" -lt 3 ] || fail "hdiutil could not create the disk image"
    sleep 5
  done
  if [ -n "$SIGN_IDENTITY" ]; then
    codesign --force --timestamp --sign "$SIGN_IDENTITY" ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} "$DMG"
  fi
  if [ "$NOTARIZE" = 1 ]; then
    notarize "$DMG"
    xcrun stapler staple "$DMG"
  fi
fi

ls -la "$OUT_DIR"
