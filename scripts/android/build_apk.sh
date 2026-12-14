#!/usr/bin/env bash
# scripts/android/build_apk.sh
# Packages the device lab into a debug-signed APK with the Android SDK tools
# (aapt, javac, d8, zipalign, apksigner), the way Tower of Babylon does it.
# The app has no native code, so one APK runs on every ABI, 32 bit ARM included.
#
# Needs web/msx-web/pkg (scripts/web/build.sh) and an Android SDK with build
# tools and a platform. Settings by environment:
#   ANDROID_HOME          the SDK (the runner image and setup-android set it)
#   MSX_BUILD_TOOLS       build-tools version (34.0.0)
#   MSX_PLATFORM          platform (android-34)
#   MSX_MIN_SDK           26
#   MSX_TARGET_SDK        34
#   MSX_VERSION_CODE      1
#   MSX_VERSION_NAME      0.1.0
#   ANDROID_JAR, BUILD_TOOLS_DIR   override the two paths above directly
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

work=$root/build/android
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
build_tools=${MSX_BUILD_TOOLS:-34.0.0}
platform=${MSX_PLATFORM:-android-34}
min_sdk=${MSX_MIN_SDK:-26}
target_sdk=${MSX_TARGET_SDK:-34}
version_code=${MSX_VERSION_CODE:-1}
version_name=${MSX_VERSION_NAME:-0.1.0}
android_jar=${ANDROID_JAR:-$sdk/platforms/$platform/android.jar}
tools=${BUILD_TOOLS_DIR:-$sdk/build-tools/$build_tools}

tool() {
    if [ -x "$tools/$1" ]; then echo "$tools/$1"; elif command -v "$1" > /dev/null 2>&1; then command -v "$1"; else echo ""; fi
}

[ -f "$android_jar" ] || { echo "error: android.jar not found at $android_jar (set ANDROID_HOME)" >&2; exit 1; }
aapt=$(tool aapt); zipalign=$(tool zipalign); apksigner=$(tool apksigner); d8=$(tool d8); dx=$(tool dx)
for t in aapt zipalign apksigner; do
    [ -n "${!t}" ] || { echo "error: $t not found in $tools or on the PATH" >&2; exit 1; }
done
[ -n "$d8$dx" ] || { echo "error: neither d8 nor dx found" >&2; exit 1; }

rm -rf "$work/classes" "$work/dex" "$work/app.unaligned.apk" "$work/app.aligned.apk"
mkdir -p "$work/classes" "$work/dex"

echo "== stage the lab"
sh scripts/lab/stage.sh "$work/assets"

echo "== manifest"
sed -e "s/@VERSION_CODE@/$version_code/" -e "s/@VERSION_NAME@/$version_name/" \
    -e "s/@MIN_SDK@/$min_sdk/" -e "s/@TARGET_SDK@/$target_sdk/" \
    apps/msx-android/AndroidManifest.xml > "$work/AndroidManifest.xml"

echo "== compile"
javac -source 8 -target 8 -Xlint:-options -bootclasspath "$android_jar" -d "$work/classes" \
    $(find apps/msx-android/src -name '*.java')

echo "== dex"
if [ -n "$d8" ]; then
    "$d8" --lib "$android_jar" --min-api "$min_sdk" --output "$work/dex" $(find "$work/classes" -name '*.class')
else
    "$dx" --dex --output="$work/dex/classes.dex" "$work/classes"
fi
[ -f "$work/dex/classes.dex" ] || { echo "error: no classes.dex was made" >&2; exit 1; }

echo "== package"
"$aapt" package -f -M "$work/AndroidManifest.xml" -I "$android_jar" -A "$work/assets" \
    --min-sdk-version "$min_sdk" --target-sdk-version "$target_sdk" \
    --version-code "$version_code" --version-name "$version_name" \
    -F "$work/app.unaligned.apk"
(cd "$work/dex" && "$aapt" add -f "$work/app.unaligned.apk" classes.dex > /dev/null)

echo "== align and sign"
"$zipalign" -f -p 4 "$work/app.unaligned.apk" "$work/app.aligned.apk"
# The key is kept between runs (the workflow caches it) so a new build installs
# over the old one. It is a throwaway with a public password.
if [ ! -f "$work/debug.keystore" ]; then
    keytool -genkeypair -keystore "$work/debug.keystore" -alias msxdebug -storepass android -keypass android \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=MSX Debug, O=MidManStudio" > /dev/null 2>&1
fi
out=$work/msx-lab-debug.apk
rm -f "$out"
"$apksigner" sign --ks "$work/debug.keystore" --ks-pass pass:android --key-pass pass:android --out "$out" "$work/app.aligned.apk"
"$apksigner" verify "$out"

echo "== result"
"$aapt" dump badging "$out" | grep -E "^(package|sdkVersion|targetSdkVersion|launchable-activity)" || true
ls -l "$out"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    {
        echo "### MSX lab APK"
        echo "- version $version_name (code $version_code), min SDK $min_sdk, target SDK $target_sdk"
        echo "- $(du -k "$out" | cut -f1) KB, no native code (runs on every ABI)"
    } >> "$GITHUB_STEP_SUMMARY"
fi
