package app.lumus.phone;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.RemoteException;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Runs the models in a process of its own. When one needs more memory than the phone has, Android
 * ends this process and not the app, which can then say what happened.
 */
public class ModelService extends Service {
    static final String DATA = "json";
    private static final String TAG = "LumusModels", CHANNEL = "work";
    private static final long IDLE = 5 * 60_000, PAUSE = 60;

    private final HandlerThread thread = new HandlerThread("models");
    private Handler work;
    private final Handler main = new Handler(Looper.getMainLooper(), this::take);
    private final Messenger door = new Messenger(main);
    private Messenger app;

    private volatile Talker talker;
    private String loaded = "";
    private boolean graphics;
    private volatile Painter painter;
    private volatile String job = "";
    private volatile boolean stop;
    /** Sent again to a page that was opened anew. */
    private JSONObject last;
    private long told;
    private int started;

    @Override
    public void onCreate() {
        super.onCreate();
        thread.start();
        work = new Handler(thread.getLooper());
        getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, getString(R.string.working), NotificationManager.IMPORTANCE_LOW));
    }

    @Override
    public IBinder onBind(Intent i) {
        return door.getBinder();
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        started = id;
        // Keeps Android from pausing the work when the screen goes off.
        Notification n = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.icon_front)
                .setContentTitle(getString(R.string.working))
                .setOngoing(true)
                .setContentIntent(PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE))
                .build();
        if (Build.VERSION.SDK_INT >= 29) startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        else startForeground(1, n);
        // The request itself comes another way and may still be on its way.
        main.postDelayed(() -> { if (job.isEmpty()) rest(); }, 5000);
        return START_NOT_STICKY;
    }

    @Override
    public void onTimeout(int id, int type) {
        rest();
    }

    private void rest() {
        stopForeground(STOP_FOREGROUND_REMOVE);
        // Not when a newer start is on its way: Android ends an app that breaks such a promise.
        stopSelfResult(started);
    }

    private boolean take(Message m) {
        // The app and the assistant both ask. Whoever began the work hears about it.
        Messenger from = m.replyTo;
        try {
            JSONObject q = new JSONObject(m.getData().getString(DATA, "{}"));
            switch (q.getString("do")) {
                case "say", "draw" -> begin(q, from);
                case "warm" -> warm(q.getJSONObject("model"));
                case "stop" -> {
                    // Only the work that was meant: it may have ended by itself in the meantime.
                    if (q.optString("job").equals(job)) halt();
                }
                case "look" -> {
                    if (last != null && last.optString("job").equals(q.optString("job"))) {
                        app = from;
                        send(last);
                    } else {
                        reply(from, new JSONObject().put("type", "gone").put("job", q.optString("job")));
                    }
                }
                case "free" -> work.post(this::free);
                case "graphics" -> {
                    File[] marks = getFilesDir().listFiles((d, n) -> n.startsWith("graphics-"));
                    if (marks != null) for (File f : marks) if (!f.delete()) Log.w(TAG, "stays: " + f);
                    work.post(this::free);
                }
                default -> Log.w(TAG, "unknown: " + q);
            }
        } catch (JSONException e) {
            Log.e(TAG, "unreadable request", e);
        }
        return true;
    }

    private void halt() {
        stop = true;
        Talker t = talker;
        if (t != null) t.stop = true;
        Painter p = painter;
        if (p != null) p.stop = true;
    }

    /** Loads a model that is about to be needed. When that fails, the question itself says why. */
    private void warm(JSONObject m) {
        if (!job.isEmpty()) return;
        work.removeCallbacksAndMessages(null);
        work.post(() -> {
            try {
                open(m);
            } catch (Exception | LinkageError | OutOfMemoryError e) {
                Log.w(TAG, "not warm", e);
                free();
            }
        });
        work.postDelayed(this::free, IDLE);
    }

    private void begin(JSONObject q, Messenger from) throws JSONException {
        String id = q.getString("job");
        if (!job.isEmpty()) {
            reply(from, new JSONObject().put("type", "end").put("job", id).put("error", "BUSY"));
            return;
        }
        app = from;
        job = id;
        stop = false;
        last = null;
        work.removeCallbacksAndMessages(null);
        work.post(() -> {
            JSONObject end = new JSONObject();
            try {
                if (q.getString("do").equals("say")) say(q, end);
                else draw(q, end);
            } catch (OutOfMemoryError e) {
                free();
                put(end, "error", "MEMORY");
            } catch (Exception | LinkageError e) {
                Log.e(TAG, "work failed", e);
                put(end, "error", String.valueOf(e.getMessage()));
            }
            put(end, "type", "end");
            put(end, "job", id);
            main.post(() -> {
                job = "";
                send(end);
                rest();
            });
            work.postDelayed(this::free, IDLE);
        });
    }

    private void free() {
        if (talker != null) talker.close();
        talker = null;
        loaded = "";
    }

    static int threads() {
        // The slow cores hold the fast ones up.
        return Math.max(2, Math.min(4, Runtime.getRuntime().availableProcessors() - 2));
    }

    private void open(JSONObject m) throws Exception {
        String file = m.getString("file");
        boolean sees = m.optBoolean("sees");
        if (talker != null && loaded.equals(file)) return;
        free();
        File cache = new File(getCacheDir(), "engine");
        cache.mkdirs();
        // Some graphics drivers crash instead of failing. The mark is still there afterwards.
        File mark = new File(getFilesDir(), "graphics-" + new File(file).getName());
        graphics = m.optBoolean("graphics") && !mark.exists();
        if (graphics) {
            try {
                if (!mark.createNewFile()) Log.w(TAG, "mark was there");
                talker = new Talker(file, true, sees, cache.getPath(), threads());
                // Some only fail when the first word is made.
                talker.say("", List.of(new Talker.Turn(true, "Hi", null)), false, (t, h) -> talker.stop = true);
                if (!mark.delete()) Log.w(TAG, "mark stays");
                loaded = file;
                return;
            } catch (Exception e) {
                Log.w(TAG, "not on the graphics chip", e);
                if (talker != null) talker.close();
                talker = null;
                graphics = false;
            }
        }
        talker = new Talker(file, false, sees, cache.getPath(), threads());
        loaded = file;
    }

    private void say(JSONObject q, JSONObject end) throws Exception {
        String id = q.getString("job");
        JSONObject m = q.getJSONObject("model");
        if (!loaded.equals(m.getString("file"))) tell(new JSONObject().put("type", "step").put("job", id).put("part", "wake"));
        open(m);
        if (stop) return;
        List<Talker.Turn> turns = new ArrayList<>();
        JSONArray a = q.getJSONArray("turns");
        for (int i = 0; i < a.length(); i++) {
            JSONObject t = a.getJSONObject(i);
            turns.add(new Talker.Turn(t.getBoolean("user"), t.getString("text"), t.isNull("image") ? null : t.getString("image")));
        }
        tell(new JSONObject().put("type", "step").put("job", id).put("part", "read"));
        told = 0;
        Talker.Answer r = talker.say(q.getString("system"), turns, q.optBoolean("think"), (text, thinking) -> {
            if (stop) talker.stop = true;
            long now = System.currentTimeMillis();
            if (now - told < PAUSE) return;
            told = now;
            JSONObject e = new JSONObject();
            put(e, "type", "text");
            put(e, "job", id);
            put(e, "text", text);
            put(e, "thinking", thinking);
            tell(e);
        });
        end.put("text", r.text()).put("thinking", r.thinking()).put("cut", r.cut()).put("graphics", graphics)
                .put("speed", r.millis() > 500 ? r.pieces() * 1000.0 / r.millis() : 0);
    }

    private void draw(JSONObject q, JSONObject end) throws Exception {
        String id = q.getString("job");
        // Both do not fit in the memory of a phone.
        free();
        JSONObject k = q.getJSONObject("kind");
        Painter.Kind kind = new Painter.Kind();
        kind.text = new File(k.getString("text"));
        kind.picture = new File(k.getString("picture"));
        kind.pixels = new File(k.getString("pixels"));
        kind.filling = k.getInt("filling");
        kind.steps = k.getInt("steps");
        kind.scale = 1;
        Words words;
        try (InputStream in = getAssets().open("merges.txt")) {
            words = new Words(in);
        }
        long began = System.currentTimeMillis();
        Painter p = painter = new Painter(threads());
        p.stop = stop;
        try {
            int[] px = p.draw(kind, words.read(q.getString("prompt"), kind.filling), q.getLong("seed"), (part, step, of) -> {
                JSONObject e = new JSONObject();
                put(e, "type", "step");
                put(e, "job", id);
                put(e, "part", part);
                put(e, "step", step);
                put(e, "of", of);
                tell(e);
            });
            if (px == null) return;
            int side = (int) Math.sqrt(px.length);
            File out = new File(q.getString("out"));
            File part = new File(out.getPath() + ".part");
            try (OutputStream o = new FileOutputStream(part)) {
                Bitmap.createBitmap(px, side, side, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, o);
            }
            if (!part.renameTo(out)) throw new IOException("could not save");
            end.put("made", out.getName()).put("millis", System.currentTimeMillis() - began);
        } finally {
            painter = null;
        }
    }

    private void tell(JSONObject e) {
        main.post(() -> send(e));
    }

    private void send(JSONObject e) {
        last = e;
        if (app != null && !reply(app, e)) app = null;
    }

    private static boolean reply(Messenger to, JSONObject e) {
        Message m = Message.obtain();
        Bundle b = new Bundle();
        b.putString(DATA, e.toString());
        m.setData(b);
        try {
            to.send(m);
            return true;
        } catch (RemoteException x) {
            return false;
        }
    }

    private static void put(JSONObject o, String k, Object v) {
        try {
            o.put(k, v);
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    @Override
    public void onDestroy() {
        halt();
        work.post(this::free);
        thread.quitSafely();
        super.onDestroy();
    }
}
