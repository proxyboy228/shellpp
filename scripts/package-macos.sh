#!/usr/bin/env bash
# Apple Silicon preview for manual testing. No Developer ID or notarization.
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    echo "package-macos requires an Apple Silicon Mac" >&2
    exit 1
fi

# An ad-hoc signature must not enable storage of the device key in Keychain.
unset SHELLPP_MACOS_SIGNED
cargo build --locked --release -p shellpp-desktop --bin shellpp
target="${CARGO_TARGET_DIR:-target}"
version="$(cargo pkgid --locked -p shellpp-desktop)"
version="${version##*@}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]]
numeric="${version%%-*}"
archive="shellpp-${version}-macos-arm64.zip"
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
app="$staging/Shell++.app"
contents="$app/Contents"
resources="$contents/Resources"
exe="$contents/MacOS/shellpp"
mkdir -p "$resources" "$contents/MacOS" "$target/package"
install -m 0755 "$target/release/shellpp" "$exe"
install -m 0644 apps/desktop/assets/icons/icon.icns LICENSE THIRD_PARTY_NOTICES.md "$resources/"
cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Shell++</string>
    <key>CFBundleIdentifier</key><string>io.github.proxyboy228.shellpp</string>
    <key>CFBundleExecutable</key><string>shellpp</string>
    <key>CFBundleIconFile</key><string>icon.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$numeric</string>
    <key>CFBundleVersion</key><string>$numeric</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"
file "$exe"
lipo "$exe" -verify_arch arm64
otool -L "$exe"
codesign --force --sign - --timestamp=none "$app"
ditto -c -k --keepParent "$app" "$target/package/$archive"

# Check the actual download, including the executable bit and the sealed resources.
ditto -x -k "$target/package/$archive" "$staging/check"
unpacked="$staging/check/Shell++.app"
codesign --verify --strict --verbose=2 "$unpacked"
export SHELLPP_TEST=1 SHELLPP_DATA_DIR="$staging/profile"
[[ "$("$unpacked/Contents/MacOS/shellpp" --print-data-dir)" == "$SHELLPP_DATA_DIR" ]]
if [[ "${1:-}" == --smoke ]]; then
    "$unpacked/Contents/MacOS/shellpp" &
    pid=$!
    sleep 10
    kill -0 "$pid"
    kill "$pid"
    wait "$pid" || true
    test -s "$SHELLPP_DATA_DIR/shellpp.db"
    test -d "$SHELLPP_DATA_DIR/logs"
fi
(
    cd "$target/package"
    shasum -a 256 "$archive" | tee "$archive.sha256"
)
