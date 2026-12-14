# Android app

The Android app is the device lab in a WebView. It exists to run the browser package, wasm and WebGPU included, on a real phone, and to report what happened. It has no native code and no network permission: the page, the package and the examples are inside the APK.

## Getting it on the phone

1. Open the Actions tab and run **Android lab APK**. A run takes a few minutes, most of it the wasm build on a cold cache.
2. Download the artifact `msx-lab-debug-apk`, a zip with one `.apk` inside, and unzip it.
3. Open the `.apk`. Android asks once to allow installs from the file manager or the browser.
4. If it says the app conflicts with an installed package, uninstall the old MSX Lab first. The debug key is cached between runs so builds install over each other, but GitHub drops a cache entry that goes unused for 7 days, and the next build then has a new key.
5. Open the app, tap **Run all tests**, then **Share report** or **Copy report**.

`web-lab.yml` publishes the same lab as a website, so the phone's own browser can run it without an install. The two answer different questions: the app shows what the Android WebView does, the site shows what Chrome or Firefox on the phone does, and the WebGPU result can differ between them.

## The app

`apps/msx-android` is one activity, a manifest and no resources. The activity makes a `WebView`, answers every request to the made-up host `appassets.msx.local` from the APK's `assets/` folder, and loads `https://appassets.msx.local/lab/index.html`. The page needs an https origin, which is a secure context, and WebGPU is only offered in one. The answers carry the right type for `.wasm` (`application/wasm`, which streaming compilation requires), `.js`, `.json`, `.msx`, `.wgsl` and the rest. A request for anything not in the assets gets a 404, and a link to another host opens in the phone's browser.

The page can call three things in the app through the `MsxAndroid` object: `info()` returns the model, Android version, ABIs and the WebView's user agent as JSON, `copy(text)` puts text on the clipboard and `share(text)` opens the share sheet. The app also turns on WebView debugging, so a connected computer can inspect the page at `chrome://inspect`, and every `console` message goes to `adb logcat -s msx`.

The WebView is the one the phone has, updated through the Play Store. Its Chrome version is in the report. The activity ignores rotation and resizing, so the page is not reloaded when the phone turns.

## The build

`scripts/android/build_apk.sh` makes the APK with the SDK tools, the way Tower of Babylon does: `scripts/lab/stage.sh` lays the lab out, `aapt` packs it with the manifest as assets, `javac` and `d8` make `classes.dex`, `zipalign` aligns and `apksigner` signs with a debug key. The version code is the run number. The settings are environment variables, listed at the top of the script. Without native code one APK runs on every ABI, so the 32 bit only Galaxy A13 is covered.

The web package has to be built first (`sh scripts/web/build.sh`), which the workflow does. A debug build of the app and the report are what to look at; there is no release signing.

## Not verified

- The workflow has not run on GitHub yet, and the APK has not been installed on a phone.
- Whether the Android WebView offers WebGPU on the target phone. The report says: the `webgpu` line of the device block and the WebGPU test show it.

## Fixes and Problems

- None recorded yet.
