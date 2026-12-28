package app.lumus.phone;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.role.RoleManager;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.RemoteException;
import android.provider.MediaStore;
import android.provider.Settings;
import android.speech.RecognizerIntent;
import android.util.Base64;
import android.util.Log;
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
import com.google.mlkit.vision.barcode.common.Barcode;
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions;
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.net.SocketTimeoutException;
import java.security.GeneralSecurityException;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayDeque;
import java.util.Deque;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Shows the page from ui/src/mobile and gives it what only the phone can do. */
public class MainActivity extends Activity {
    /** Reserved by Google for pages that come out of an app, so it never leads to the internet. */
    private static final String HOST = "appassets.androidplatform.net";
    private static final int PICK = 1, HEAR = 2;
    private static final Map<String, String> TYPES = Map.of(
            "html", "text/html", "js", "text/javascript", "css", "text/css",
            "woff2", "font/woff2", "woff", "font/woff", "svg", "image/svg+xml");

    private WebView web;
    private boolean ready;
    private String link;
    private ValueCallback<Uri[]> picking;
    private Shelf shelf;
    private Voice voice;
    private Eleven eleven;
    private Fish fish;
    private final ExecutorService net = Executors.newSingleThreadExecutor(), updates = Executors.newSingleThreadExecutor(), near = Executors.newCachedThreadPool();

    /** The process with the models. It may end at any time. */
    private Messenger models;
    private String running = "";
    private final Deque<JSONObject> waiting = new ArrayDeque<>();
    private final Messenger ear = new Messenger(new Handler(Looper.getMainLooper(), m -> {
        String t = m.getData().getString(ModelService.DATA, "{}");
        try {
            JSONObject e = new JSONObject(t);
            if (!e.optString("type").matches("step|text") && running.equals(e.optString("job"))) running = "";
        } catch (JSONException e) {
            Log.e("Lumus", "unreadable", e);
        }
        tell(t);
        return true;
    }));
    private final ServiceConnection line = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName n, IBinder b) {
            models = new Messenger(b);
            while (!waiting.isEmpty()) pass(waiting.poll());
        }

        @Override
        public void onServiceDisconnected(ComponentName n) {
            models = null;
            lost();
        }
    };

    @Override
    @SuppressLint("SetJavaScriptEnabled")
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        shelf = new Shelf(this);
        eleven = new Eleven(this);
        fish = new Fish(this);
        Update.plan(this);
        Update.ear = why -> updating("failed", why, 0);
        voice = new Voice(this, new Voice.Ear() {
            @Override
            public void quiet(boolean ok) {
                tell("quiet", "ok", ok);
            }

            @Override
            public void trouble(String why) {
                tell("trouble", "text", why);
            }
        });
        bindService(new Intent(this, ModelService.class), line, Context.BIND_AUTO_CREATE);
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
        if (Intent.ACTION_VIEW.equals(i.getAction()) && i.getData() != null) link = i.getData().toString();
        hand();
    }

    private void hand() {
        if (!ready) return;
        if (AssistActivity.handed != null) {
            web.evaluateJavascript("lumusTalk(" + AssistActivity.handed + "," + JSONObject.quote(AssistActivity.with) + ")", null);
            AssistActivity.handed = null;
        }
        if (link == null) return;
        web.evaluateJavascript("lumusLink(" + JSONObject.quote(link) + ")", null);
        link = null;
    }

    private void tell(String json) {
        if (ready) web.evaluateJavascript("lumusEvent(" + json + ")", null);
    }

    private void tell(String type, String key, Object value) {
        try {
            tell(new JSONObject().put("type", type).put(key, value).toString());
        } catch (JSONException e) {
            Log.e("Lumus", type, e);
        }
    }

    private void updating(String state, String text, int percent) {
        try {
            String e = new JSONObject().put("type", "update").put("state", state).put("text", text).put("percent", percent).toString();
            runOnUiThread(() -> tell(e));
        } catch (JSONException e) {
            Log.e("Lumus", "update", e);
        }
    }

    private void pass(JSONObject q) {
        String kind = q.optString("do");
        if (models == null) {
            waiting.add(q);
            return;
        }
        if (kind.matches("say|draw|tune|look") && running.isEmpty()) running = q.optString("job");
        if (kind.matches("say|draw|tune")) {
            startForegroundService(new Intent(this, ModelService.class));
        }
        Message m = Message.obtain();
        Bundle b = new Bundle();
        b.putString(ModelService.DATA, q.toString());
        m.setData(b);
        m.replyTo = ear;
        try {
            models.send(m);
        } catch (RemoteException e) {
            models = null;
            lost();
        }
    }

    /** Android ended the process, nearly always because the memory ran out. It starts again by itself. */
    private void lost() {
        String job = running;
        running = "";
        if (!job.isEmpty()) {
            try {
                tell(new JSONObject().put("type", "end").put("job", job).put("error", "MEMORY").toString());
            } catch (JSONException e) {
                Log.e("Lumus", "lost", e);
            }
        }
    }

    @Override
    protected void onActivityResult(int what, int result, Intent data) {
        if (what == HEAR) {
            List<String> t = result == RESULT_OK && data != null ? data.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS) : null;
            if (t != null && !t.isEmpty()) tell("heard", "text", t.get(0));
            return;
        }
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
    protected void onStart() {
        super.onStart();
        Update.shown();
    }

    @Override
    protected void onStop() {
        Update.hidden();
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        voice.close();
        net.shutdownNow();
        near.shutdownNow();
        updates.shutdownNow();
        Update.ear = null;
        unbindService(line);
        web.destroy();
        super.onDestroy();
    }

    private File made() {
        File d = new File(getFilesDir(), "pictures");
        d.mkdirs();
        return d;
    }

    private File picture(String name) {
        if (!name.matches("[0-9]+-[0-9]+\\.png")) throw new IllegalArgumentException(name);
        return new File(made(), name);
    }

    /** Keeps an attached photo as a file. The same photo gets the same name, so a model reads it only once. */
    private String seen(String data) throws IOException {
        byte[] b = Base64.decode(data.substring(data.indexOf(',') + 1), Base64.DEFAULT);
        File d = new File(getCacheDir(), "seen");
        d.mkdirs();
        File f = new File(d, UUID.nameUUIDFromBytes(b) + ".jpg");
        if (f.length() != b.length) Files.write(f.toPath(), b);
        return f.getPath();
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

        /** Asks Lumus on a PC in the same network. The answer comes as an event with the same number. */
        @JavascriptInterface
        public void near(String ask, String place, String pin, String key, String method, String path, String body, int millis) {
            near.execute(() -> {
                JSONObject e = new JSONObject();
                try {
                    e.put("type", "near").put("ask", ask);
                    try {
                        Near.Answer a = Near.ask(place, pin, key, Build.MODEL, method, path, body, millis);
                        e.put("status", a.status).put("text", a.text);
                    } catch (IOException | GeneralSecurityException x) {
                        e.put("error", String.valueOf(x.getMessage()));
                    }
                } catch (JSONException x) {
                    Log.e("Lumus", "near", x);
                    return;
                }
                runOnUiThread(() -> tell(e.toString()));
            });
        }

        /** Opens the scanner of Google Play services. It needs no camera permission, and only the text comes back. */
        @JavascriptInterface
        public void scan() {
            runOnUiThread(() -> GmsBarcodeScanning.getClient(MainActivity.this, new GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).enableAutoZoom().build())
                    .startScan()
                    .addOnSuccessListener(b -> tell("scanned", "text", String.valueOf(b.getRawValue())))
                    .addOnFailureListener(x -> {
                        Log.w("Lumus", "scan", x);
                        tell("scanned", "error", "The scanner did not open. Point the camera app of your phone at the code instead.");
                    }));
        }

        @JavascriptInterface
        public void copy(String text) {
            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Lumus", text));
        }

        @JavascriptInterface
        public String specs() throws JSONException {
            return Specs.read(MainActivity.this).toString();
        }

        @JavascriptInterface
        public String shelf() throws JSONException {
            return shelf.state().toString();
        }

        @JavascriptInterface
        public void get(String name, String url, double size, String sha, String title, boolean anyNetwork) {
            shelf.get(name, url, (long) size, sha, title, anyNetwork);
        }

        @JavascriptInterface
        public void drop(String name) {
            shelf.drop(name);
        }

        /** Hands work to the models. File names become places here, so the page never names one. */
        @JavascriptInterface
        public void run(String json) throws JSONException, IOException {
            JSONObject q = new JSONObject(json);
            switch (q.getString("do")) {
                case "say", "warm", "tune" -> {
                    JSONObject m = q.getJSONObject("model");
                    m.put("file", shelf.file(m.getString("file")).getPath());
                    JSONArray turns = q.getJSONArray("turns");
                    for (int i = 0; i < turns.length(); i++) {
                        JSONObject t = turns.getJSONObject(i);
                        if (!t.isNull("image")) t.put("image", seen(t.getString("image")));
                    }
                }
                case "draw" -> {
                    JSONObject k = q.getJSONObject("kind");
                    for (String part : new String[] {"text", "picture", "pixels"}) k.put(part, shelf.file(k.getString(part)).getPath());
                    q.put("out", new File(made(), System.currentTimeMillis() + "-" + q.getLong("seed") + ".png").getPath());
                }
                default -> { }
            }
            runOnUiThread(() -> pass(q));
        }

        @JavascriptInterface
        public void forget(String name) {
            File f = picture(name);
            if (f.exists() && !f.delete()) Log.w("Lumus", "stays: " + f);
        }

        /** Puts a picture into the gallery and, when asked to, offers it to other apps. */
        @JavascriptInterface
        public boolean keep(String name, boolean share) {
            if (Build.VERSION.SDK_INT < 29) return false;
            ContentValues v = new ContentValues();
            v.put(MediaStore.Images.Media.DISPLAY_NAME, "lumus-" + name);
            v.put(MediaStore.Images.Media.MIME_TYPE, "image/png");
            v.put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/Lumus");
            Uri u = getContentResolver().insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, v);
            if (u == null) return false;
            try (OutputStream o = getContentResolver().openOutputStream(u)) {
                Files.copy(picture(name).toPath(), o);
            } catch (IOException e) {
                getContentResolver().delete(u, null, null);
                return false;
            }
            if (share) {
                Intent i = new Intent(Intent.ACTION_SEND).setType("image/png").putExtra(Intent.EXTRA_STREAM, u).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                runOnUiThread(() -> startActivity(Intent.createChooser(i, null)));
            }
            return true;
        }

        @JavascriptInterface
        public void speak(String text, String as) {
            runOnUiThread(() -> voice.say(text, as));
        }

        @JavascriptInterface
        public void hush() {
            runOnUiThread(() -> voice.stop());
        }

        /** Whether ElevenLabs and Fish Audio are set up and which voice reads. Never the key itself. */
        @JavascriptInterface
        public String voice() throws JSONException {
            return new JSONObject().put("key", eleven.hasKey()).put("fish", fish.hasKey()).put("id", eleven.voice() == null ? "" : eleven.voice()).put("name", eleven.name()).toString();
        }

        @JavascriptInterface
        public void voiceUse(String id, String name) {
            eleven.use(id, name);
        }

        @JavascriptInterface
        public void voiceForget() {
            eleven.forget();
        }

        /** Stores a new key, unless it is empty, and answers with the voices it opens. */
        @JavascriptInterface
        public void voices(String key) {
            net.execute(() -> {
                JSONObject e = new JSONObject();
                try {
                    e.put("type", "voices");
                    try {
                        if (!key.isBlank()) eleven.setKey(key.strip());
                        e.put("list", eleven.voices());
                    } catch (Eleven.Refused x) {
                        if (!key.isBlank()) eleven.forget();
                        e.put("error", x.getMessage());
                    } catch (IOException x) {
                        if (!key.isBlank()) eleven.forget();
                        e.put("error", "ElevenLabs cannot be reached. Check the connection and try again.");
                    } catch (GeneralSecurityException x) {
                        Log.e("Lumus", "key", x);
                        e.put("error", "This phone could not store the key safely.");
                    }
                } catch (JSONException x) {
                    Log.e("Lumus", "voices", x);
                    return;
                }
                runOnUiThread(() -> tell(e.toString()));
            });
        }

        /** Checks and stores a key for Fish Audio. */
        @JavascriptInterface
        public void fishKey(String key) {
            fishing("fish", "", () -> {
                fish.setKey(key.strip(), new File(getCacheDir(), "trial.mp3"));
                return new JSONObject();
            });
        }

        @JavascriptInterface
        public void fishForget() {
            fish.forget();
            if (Fish.is(eleven.voice())) eleven.use("", "");
        }

        /** Searches voices, or looks up a single one when the words hold a link. */
        @JavascriptInterface
        public void fishFind(String ask, String words, String language, int page, boolean own) {
            String id = Fish.id(words);
            fishing("found", ask, () -> id == null ? fish.find(words, language, page, own) : new JSONObject().put("list", new JSONArray().put(fish.look(id))));
        }

        @JavascriptInterface
        public void sample(String url) {
            runOnUiThread(() -> voice.sample(url));
        }

        private void fishing(String type, String ask, Callable<JSONObject> work) {
            net.execute(() -> {
                JSONObject e = new JSONObject();
                String error = null;
                try {
                    e = work.call();
                } catch (Eleven.Refused x) {
                    error = x.getMessage();
                } catch (SocketTimeoutException x) {
                    error = "Fish Audio took too long to answer. Try again in a moment.";
                } catch (IOException x) {
                    Log.w("Lumus", "fish", x);
                    error = "Fish Audio cannot be reached (" + x.getClass().getSimpleName() + ": " + x.getMessage() + ").";
                } catch (Exception x) {
                    Log.e("Lumus", "fish", x);
                    error = "That did not work. Please try again.";
                }
                try {
                    String out = e.put("type", type).put("ask", ask).put("error", error).toString();
                    runOnUiThread(() -> tell(out));
                } catch (JSONException x) {
                    Log.e("Lumus", "fish", x);
                }
            });
        }

        /** Which version this is, whether it updates by itself, and whether Android lets it. */
        @JavascriptInterface
        public String update() throws JSONException {
            return new JSONObject().put("version", Update.me(MainActivity.this).versionName).put("auto", Update.auto(MainActivity.this))
                    .put("allowed", getPackageManager().canRequestPackageInstalls()).toString();
        }

        @JavascriptInterface
        public void updateAuto(boolean on) {
            Update.auto(MainActivity.this, on);
        }

        /** Looks for a new version, and with now also gets and installs it. */
        @JavascriptInterface
        public void updateLook(boolean now) {
            if (now && !getPackageManager().canRequestPackageInstalls()) {
                updating("allow", "", 0);
                runOnUiThread(() -> startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName()))));
                return;
            }
            updates.execute(() -> {
                try {
                    Update.Found v = Update.find(MainActivity.this);
                    if (v == null || !now) {
                        updating(v == null ? "none" : "found", v == null ? "" : v.version(), 0);
                        return;
                    }
                    updating("loading", v.version(), 0);
                    File apk = Update.fetch(MainActivity.this, v, n -> updating("loading", v.version(), n));
                    updating("installing", v.version(), 100);
                    Update.install(MainActivity.this, apk, true);
                } catch (IOException | JSONException | NoSuchAlgorithmException | RuntimeException e) {
                    Log.w("Lumus", "update", e);
                    updating("failed", "The update could not be " + (now ? "loaded" : "looked for") + ". Check the connection and try again.", 0);
                }
            });
        }

        /** Passes on which model and instructions the assistant should use. */
        @JavascriptInterface
        public void assist(String json) throws JSONException {
            getSharedPreferences("assistant", MODE_PRIVATE).edit().putString("config", new JSONObject(json).toString()).apply();
        }

        /** Whether Android opens Lumus as its assistant. Older versions do not say. */
        @JavascriptInterface
        public boolean assistant() {
            if (Build.VERSION.SDK_INT < 29) return false;
            RoleManager r = getSystemService(RoleManager.class);
            return r != null && r.isRoleHeld(RoleManager.ROLE_ASSISTANT);
        }

        @JavascriptInterface
        public void assistantSettings() {
            runOnUiThread(() -> {
                for (String a : new String[] {Settings.ACTION_VOICE_INPUT_SETTINGS, Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS, Settings.ACTION_SETTINGS}) {
                    try {
                        startActivity(new Intent(a));
                        return;
                    } catch (ActivityNotFoundException e) {
                        Log.w("Lumus", a);
                    }
                }
            });
        }

        @JavascriptInterface
        public void assistantTry() {
            runOnUiThread(() -> startActivity(new Intent(MainActivity.this, AssistActivity.class)));
        }

        /** The phone's own dictation. It asks for the microphone itself. */
        @JavascriptInterface
        public void listen() {
            runOnUiThread(() -> {
                Intent i = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
                try {
                    startActivityForResult(i, HEAR);
                } catch (ActivityNotFoundException e) {
                    tell("trouble", "text", "This phone has no dictation. The microphone key of your keyboard may work.");
                }
            });
        }

        @JavascriptInterface
        public void preview(String html) {
            runOnUiThread(() -> {
                PreviewActivity.page = html;
                startActivity(new Intent(MainActivity.this, PreviewActivity.class));
            });
        }
    }

    private class Pages extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            Uri u = r.getUrl();
            if (!HOST.equals(u.getHost())) return null;
            String path = String.valueOf(u.getPath());
            if (path.startsWith("/made/")) {
                try {
                    return new WebResourceResponse("image/png", null, new FileInputStream(picture(path.substring(6))));
                } catch (IOException | IllegalArgumentException e) {
                    return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found", Map.of(), null);
                }
            }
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
