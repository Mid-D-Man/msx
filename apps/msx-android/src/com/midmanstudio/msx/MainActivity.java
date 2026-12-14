// apps/msx-android/src/com/midmanstudio/msx/MainActivity.java
// ============================================================================
// NOTICE: Full documentation for this file lives in docs/guide/android.md,
// section "The app"
// ============================================================================
package com.midmanstudio.msx;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.webkit.ConsoleMessage;
import android.webkit.JavascriptInterface;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.HashMap;
import java.util.Map;

/** A WebView that shows the device lab from the APK's assets. */
public class MainActivity extends Activity {
    private static final String TAG = "msx";
    // Not a real server: every request to this host is answered from assets/.
    // An https origin is a secure context, which WebGPU needs.
    private static final String HOST = "appassets.msx.local";

    private WebView web;
    private String userAgent = "";

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        WebView.setWebContentsDebuggingEnabled(true);
        web = new WebView(this);
        setContentView(web);

        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMediaPlaybackRequiresUserGesture(false);
        userAgent = settings.getUserAgentString();

        web.addJavascriptInterface(new Bridge(), "MsxAndroid");
        web.setWebViewClient(new AssetClient());
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onConsoleMessage(ConsoleMessage message) {
                Log.d(TAG, message.message() + " (" + message.sourceId() + ":" + message.lineNumber() + ")");
                return true;
            }
        });
        web.loadUrl("https://" + HOST + "/lab/index.html");
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) {
            web.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            web.destroy();
            web = null;
        }
        super.onDestroy();
    }

    private static String mime(String name) {
        String lower = name.toLowerCase();
        if (lower.endsWith(".html")) return "text/html";
        if (lower.endsWith(".js") || lower.endsWith(".mjs")) return "text/javascript";
        if (lower.endsWith(".css")) return "text/css";
        if (lower.endsWith(".json")) return "application/json";
        if (lower.endsWith(".wasm")) return "application/wasm";
        if (lower.endsWith(".png")) return "image/png";
        if (lower.endsWith(".svg")) return "image/svg+xml";
        if (lower.endsWith(".msxb")) return "application/octet-stream";
        if (lower.endsWith(".msx") || lower.endsWith(".wgsl") || lower.endsWith(".txt") || lower.endsWith(".md")) return "text/plain";
        return "application/octet-stream";
    }

    private static boolean isText(String type) {
        return type.startsWith("text/") || type.equals("application/json") || type.equals("image/svg+xml");
    }

    private WebResourceResponse notFound() {
        Map<String, String> headers = new HashMap<String, String>();
        headers.put("Access-Control-Allow-Origin", "*");
        return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found", headers, new ByteArrayInputStream(new byte[0]));
    }

    private WebResourceResponse serve(Uri uri) {
        String path = uri.getPath();
        if (path == null || path.length() == 0 || path.equals("/")) path = "/lab/index.html";
        if (path.endsWith("/")) path = path + "index.html";
        String name = path.substring(1);
        if (name.contains("..")) return notFound();
        try {
            InputStream data = getAssets().open(name);
            String type = mime(name);
            Map<String, String> headers = new HashMap<String, String>();
            headers.put("Access-Control-Allow-Origin", "*");
            headers.put("Cache-Control", "no-cache");
            return new WebResourceResponse(type, isText(type) ? "utf-8" : null, 200, "OK", headers, data);
        } catch (IOException e) {
            Log.w(TAG, "no asset " + name);
            return notFound();
        }
    }

    private class AssetClient extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri uri = request.getUrl();
            if (HOST.equals(uri.getHost())) return serve(uri);
            return null;
        }

        @Override
        @SuppressWarnings("deprecation")
        public boolean shouldOverrideUrlLoading(WebView view, String url) {
            Uri uri = Uri.parse(url);
            if (HOST.equals(uri.getHost())) return false;
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, uri));
            } catch (RuntimeException e) {
                Log.w(TAG, "cannot open " + url);
            }
            return true;
        }
    }

    private static String quote(String s) {
        StringBuilder out = new StringBuilder("\"");
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < 0x20) out.append(' ');
            else out.append(c);
        }
        return out.append('"').toString();
    }

    /** What the page may ask of the app. Only the device lab is ever loaded. */
    private class Bridge {
        @JavascriptInterface
        public String info() {
            StringBuilder abis = new StringBuilder();
            for (String abi : Build.SUPPORTED_ABIS) {
                if (abis.length() > 0) abis.append(' ');
                abis.append(abi);
            }
            return "{\"manufacturer\":" + quote(Build.MANUFACTURER)
                + ",\"model\":" + quote(Build.MODEL)
                + ",\"android\":" + quote(Build.VERSION.RELEASE)
                + ",\"sdk\":" + Build.VERSION.SDK_INT
                + ",\"abis\":" + quote(abis.toString())
                + ",\"webView\":" + quote(userAgent) + "}";
        }

        @JavascriptInterface
        public void copy(final String text) {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                    clipboard.setPrimaryClip(ClipData.newPlainText("MSX device lab report", text));
                    Toast.makeText(MainActivity.this, "Report copied", Toast.LENGTH_SHORT).show();
                }
            });
        }

        @JavascriptInterface
        public void share(final String text) {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    Intent send = new Intent(Intent.ACTION_SEND);
                    send.setType("text/plain");
                    send.putExtra(Intent.EXTRA_TEXT, text);
                    startActivity(Intent.createChooser(send, "Share the report"));
                }
            });
        }
    }
}
