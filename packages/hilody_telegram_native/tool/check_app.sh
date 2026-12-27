#!/usr/bin/env bash
# usage: check_app.sh <linux|android> <dir>: makes the smallest app that takes
# this package in <dir>, builds it and checks what it bundles. For CI.
set -euo pipefail
platform=$1
package=$(cd "$(dirname "$0")/.." && pwd)
flutter create --no-pub --empty --platforms="$platform" --project-name check_app "$2"
cd "$2"
cp "$package/tool/check_app.dart" lib/main.dart
flutter pub add "hilody_telegram_native:{path: $package}"
ours=libhilody_telegram_bridge.so

case $platform in
  linux)
    flutter build linux --release
    bundle=build/linux/x64/release/bundle
    test -f "$bundle/lib/$ours"
    # Bundled only: a linked one would clash with the app's own bridge.
    if readelf -d "$bundle/check_app" | grep -F "$ours"; then
      echo "::error::$ours is linked into the binary" >&2
      exit 1
    fi
    LIBGL_ALWAYS_SOFTWARE=1 timeout 60 xvfb-run -a "$bundle/check_app"
    ;;
  android)
    flutter build apk --release --target-platform android-arm,android-arm64
    apk=build/app/outputs/flutter-apk/app-release.apk
    for abi in arm64-v8a armeabi-v7a; do
      found=$(unzip -Z1 "$apk" | grep "^lib/$abi/.*hilody.*\.so$" || true)
      if [ "$found" != "lib/$abi/$ours" ]; then
        echo "::error::$abi holds '$found', not just $ours" >&2
        exit 1
      fi
      unzip -p "$apk" "$found" > "$abi.so"
      # Every loaded segment on a 16 KB page, which only 64-bit devices have.
      align=$(readelf -lW "$abi.so" | awk '$1 == "LOAD" { print $NF }' | sort -u)
      size=$(stat -c %s "$abi.so")
      echo "$abi: $size bytes, LOAD alignment $align"
      [ "$abi" != arm64-v8a ] || test "$align" = 0x4000
      test "$size" -le $((4 * 1024 * 1024))
    done
    ;;
  *)
    echo "usage: check_app.sh <linux|android> <dir>" >&2
    exit 2
    ;;
esac
