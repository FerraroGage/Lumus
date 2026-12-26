package app.lumus.phone;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.IOException;
import java.util.Map;
import org.json.JSONObject;

/** Shows the page from ui/src/mobile, which does all the work. */
public class MainActivity extends Activity {
    /** Reserved by Google for pages that come out of an app, so it never leads to the internet. */
    private static final String HOST = "appassets.androidplatform.net";
    private static final int PICK = 1;
    private static final Map<String, String> TYPES = Map.of(
            "html", "text/html", "js", "text/javascript", "css", "text/css",
            "woff2", "font/woff2", "woff", "font/woff", "svg", "image/svg+xml");

    private WebView web;
    private boolean ready;
    private String link;
    private ValueCallback<Uri[]> picking;

    @Override
    @SuppressLint("SetJavaScriptEnabled")
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        web = new WebView(this);
        web.setBackgroundColor(Color.TRANSPARENT);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        web.addJavascriptInterface(new Phone(), "LumusPhone");
        web.setWebViewClient(new Pages());
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> done, FileChooserParams p) {
                if (picking != null) picking.onReceiveValue(null);
                picking = done;
                Intent i = new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("image/*");
                try {
                    startActivityForResult(i, PICK);
                } catch (ActivityNotFoundException e) {
                    picking = null;
                    return false;
                }
                return true;
            }
        });

        FrameLayout root = new FrameLayout(this);
        root.addView(web);
        root.setOnApplyWindowInsetsListener((v, in) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            }
            v.setPadding(in.getSystemWindowInsetLeft(), in.getSystemWindowInsetTop(), in.getSystemWindowInsetRight(), in.getSystemWindowInsetBottom());
            return in.consumeSystemWindowInsets();
        });
        setContentView(root);
        if (saved == null) take(getIntent());
        web.loadUrl("https://" + HOST + "/mobile.html");
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        take(i);
    }

    /** A link only fills in the form. The person decides whether to connect. */
    private void take(Intent i) {
        if (!Intent.ACTION_VIEW.equals(i.getAction()) || i.getData() == null) return;
        link = i.getData().toString();
        hand();
    }

    private void hand() {
        if (!ready || link == null) return;
        web.evaluateJavascript("lumusLink(" + JSONObject.quote(link) + ")", null);
        link = null;
    }

    @Override
    protected void onActivityResult(int what, int result, Intent data) {
        if (what != PICK || picking == null) return;
        Uri u = result == RESULT_OK && data != null ? data.getData() : null;
        picking.onReceiveValue(u == null ? null : new Uri[] {u});
        picking = null;
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (!ready) {
            moveTaskToBack(true);
            return;
        }
        web.evaluateJavascript("lumusBack()", r -> {
            if (!"true".equals(r)) moveTaskToBack(true);
        });
    }

    @Override
    protected void onDestroy() {
        web.destroy();
        super.onDestroy();
    }

    private class Phone {
        /** Hands over a Lumus link and nothing else that may be on the clipboard. */
        @JavascriptInterface
        public String paste() {
            ClipData c = getSystemService(ClipboardManager.class).getPrimaryClip();
            if (c == null || c.getItemCount() == 0) return "";
            String t = String.valueOf(c.getItemAt(0).coerceToText(MainActivity.this));
            return t.contains("lumus://connect") ? t : "";
        }

        @JavascriptInterface
        public void copy(String text) {
            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Lumus", text));
        }
    }

    private class Pages extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            Uri u = r.getUrl();
            if (!HOST.equals(u.getHost())) return null;
            String path = String.valueOf(u.getPath());
            String type = TYPES.get(path.substring(path.lastIndexOf('.') + 1));
            try {
                if (type == null) throw new IOException(path);
                return new WebResourceResponse(type, "utf-8", getAssets().open("www" + path));
            } catch (IOException e) {
                return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found", Map.of(), null);
            }
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
            Uri u = r.getUrl();
            if (HOST.equals(u.getHost())) return false;
            if ("https".equals(u.getScheme()) || "http".equals(u.getScheme())) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (ActivityNotFoundException e) {
                    // No browser on this phone.
                }
            }
            return true;
        }

        @Override
        public void onPageFinished(WebView v, String url) {
            ready = true;
            hand();
        }

        @Override
        public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) {
            // Android took the memory of the page. Answers are picked up again after a fresh start.
            ready = false;
            recreate();
            return true;
        }
    }
}
