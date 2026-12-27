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
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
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
    private static final long IDLE = 10 * 60_000, PAUSE = 60;

    /**
     * The model outlives this service, so the assistant does not load it anew each time it opens. Nothing
     * else keeps the process then, and Android ends it first when it needs the memory.
     */
    private static Handler work;
    private final Handler main = new Handler(Looper.getMainLooper(), this::take);
    private final Messenger door = new Messenger(main);
    private Messenger app;

    private static volatile Talker talker;
    private static String loaded = "";
    private static Talker.Chip chip = Talker.Chip.PROCESSOR;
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
        if (work == null) {
            HandlerThread thread = new HandlerThread("models");
            thread.start();
            work = new Handler(thread.getLooper());
        }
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
                case "say", "draw", "tune" -> begin(q, from);
                case "warm" -> warm(q);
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
                case "free" -> work.post(ModelService::free);
                case "graphics" -> {
                    File[] marks = getFilesDir().listFiles((d, n) -> n.startsWith("graphics-") || n.startsWith("try-") || n.startsWith("fine-") || n.startsWith("best-"));
                    if (marks != null) for (File f : marks) if (!f.delete()) Log.w(TAG, "stays: " + f);
                    work.post(ModelService::free);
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
    private void warm(JSONObject q) {
        if (!job.isEmpty()) return;
        work.removeCallbacksAndMessages(null);
        work.post(() -> {
            try {
                open(q.getJSONObject("model"));
                if (q.has("system")) talker.ready(q.getString("system"), turns(q), q.optBoolean("think"));
            } catch (Exception | LinkageError | OutOfMemoryError e) {
                Log.w(TAG, "not warm", e);
                free();
            }
        });
        work.postDelayed(ModelService::free, IDLE);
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
                switch (q.getString("do")) {
                    case "say" -> say(q, end);
                    case "tune" -> tune(q, end);
                    default -> draw(q, end);
                }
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
            work.postDelayed(ModelService::free, IDLE);
        });
    }

    private static void free() {
        if (talker != null) talker.close();
        talker = null;
        loaded = "";
    }

    static int threads() {
        // The slow cores hold the fast ones up.
        return Math.max(2, Math.min(4, Runtime.getRuntime().availableProcessors() - 2));
    }

    /** A way to run a model. The threads only matter on the processor. */
    private record Way(Talker.Chip chip, boolean guess, int threads) {
        String name() {
            return chip.name().toLowerCase(Locale.ROOT) + (guess ? "-guess" : "");
        }

        @Override
        public String toString() {
            return name() + " " + threads;
        }
    }

    /** All ways that a model may run here, the one that is usually best first. */
    private static List<Way> ways(JSONObject m, Talker.Facts facts) {
        List<Way> ways = new ArrayList<>();
        // Such a file has nothing in it for the other chips.
        if (m.optBoolean("ai")) return List.of(new Way(Talker.Chip.AI, false, threads()));
        if (m.optBoolean("graphics")) {
            if (facts.guesses()) ways.add(new Way(Talker.Chip.GRAPHICS, true, threads()));
            ways.add(new Way(Talker.Chip.GRAPHICS, false, threads()));
        }
        ways.add(new Way(Talker.Chip.PROCESSOR, false, threads()));
        return ways;
    }

    private void open(JSONObject m) throws Exception {
        String file = m.getString("file");
        if (talker != null && loaded.equals(file)) return;
        free();
        Talker.Facts facts = Talker.Facts.of(file);
        List<Way> ways = new ArrayList<>(ways(m, facts));
        String best = content(best(file));
        // What was measured to be the quickest here goes first. The others are still there if it fails.
        for (Way w : timed(m, facts)) {
            if (!best.equals(build() + w)) continue;
            ways.remove(w);
            ways.add(0, w);
        }
        for (Way w : ways) if (start(m, w, facts)) return;
        throw new Exception("CHIP");
    }

    private File best(String file) {
        return new File(getFilesDir(), "best-" + new File(file).getName());
    }

    /** Loads a model in one way. False when that does not work on this phone. */
    private boolean start(JSONObject m, Way w, Talker.Facts facts) throws Exception {
        String file = m.getString("file");
        free();
        File cache = new File(getCacheDir(), "engine");
        cache.mkdirs();
        boolean safe = w.chip == Talker.Chip.PROCESSOR;
        String name = w.name() + "-" + new File(file).getName();
        // Some drivers crash instead of failing. The mark is still there afterwards.
        File mark = new File(getFilesDir(), "try-" + name), fine = new File(getFilesDir(), "fine-" + name);
        boolean proven = !safe && content(fine).equals(build());
        int tried = content(mark).startsWith(build()) ? content(mark).length() - build().length() : 0;
        // Android may also have ended this process for its memory, which says little about a way that has worked.
        if (!safe && tried >= (proven ? 3 : 1)) return false;
        try {
            if (!safe) Files.write(mark.toPath(), (build() + "xxx".substring(0, tried + 1)).getBytes(StandardCharsets.UTF_8));
            talker = new Talker(file, w.chip, w.guess, m.optBoolean("sees") && facts.sees(), facts.context(), cache.getPath(), w.threads, getApplicationInfo().nativeLibraryDir);
            if (!safe && !proven) {
                // Some only fail when the first word is made.
                talker.say("", List.of(new Talker.Turn(true, "Hi", null)), false, (t, h) -> talker.stop = true);
                Files.write(fine.toPath(), build().getBytes(StandardCharsets.UTF_8));
            }
            if (!safe && !mark.delete()) Log.w(TAG, "mark stays");
            chip = w.chip;
            loaded = file;
            Log.i(TAG, "ready: " + w);
            return true;
        } catch (Exception e) {
            free();
            if (safe) throw e;
            Log.w(TAG, "not this way: " + w, e);
            return false;
        }
    }

    /** The ways worth timing: also with fewer and more cores than usual. */
    private static List<Way> timed(JSONObject m, Talker.Facts facts) {
        List<Way> ways = new ArrayList<>(ways(m, facts));
        if (m.optBoolean("ai")) return ways;
        int cores = Runtime.getRuntime().availableProcessors();
        for (int n : new int[] {2, 3, 6}) if (n < cores && n != threads()) ways.add(new Way(Talker.Chip.PROCESSOR, false, n));
        return ways;
    }

    private static final int ENOUGH = 300;

    /** Has the model answer the same question in every way it can run, and keeps the quickest. */
    private void tune(JSONObject q, JSONObject end) throws Exception {
        String id = q.getString("job"), file = q.getJSONObject("model").getString("file");
        JSONObject m = q.getJSONObject("model");
        Talker.Facts facts = Talker.Facts.of(file);
        List<Way> ways = timed(m, facts);
        Way best = null;
        double least = Double.MAX_VALUE;
        for (int i = 0; i < ways.size() && !stop; i++) {
            Way w = ways.get(i);
            tell(new JSONObject().put("type", "step").put("job", id).put("part", "tune").put("step", i + 1).put("of", ways.size()));
            if (!start(m, w, facts)) continue;
            Talker.Answer r = talker.say("You are a helpful assistant. Answer in plain words.", List.of(new Talker.Turn(true, "Tell me about the sea in about a hundred words.", null)), false, (text, thinking) -> {
                if (stop || text.length() + thinking.length() >= ENOUGH) talker.stop = true;
            });
            int length = r.text().length() + r.thinking().length();
            // Too little to go by.
            if (stop || length < 40) continue;
            // The time until this much of an answer is there.
            double time = r.first() + (double) r.millis() * ENOUGH / length;
            Log.i(TAG, "timed " + w + ": " + Math.round(time) + " ms, first word after " + r.first());
            if (time >= least) continue;
            least = time;
            best = w;
            end.put("chip", w.chip.name().toLowerCase(Locale.ROOT)).put("cores", w.threads).put("speed", speed(r)).put("wait", r.first());
        }
        free();
        if (stop) return;
        if (best == null) throw new Exception("TUNE");
        Files.write(best(file).toPath(), (build() + best).getBytes(StandardCharsets.UTF_8));
    }

    /** Words a second. One piece is about three quarters of a word, but several may come at once. */
    private static double speed(Talker.Answer r) {
        double words = Math.max(r.pieces() * 0.75, (r.text() + " " + r.thinking()).strip().split("\\s+").length);
        return r.millis() > 500 ? words * 1000 / r.millis() : 0;
    }

    /** What a way was tried with. It is tried again after an update of Lumus or Android. */
    private static String build() {
        return BuildConfig.VERSION_CODE + " " + Build.FINGERPRINT + " ";
    }

    private static String content(File f) throws IOException {
        return f.exists() ? new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8) : "";
    }

    private static List<Talker.Turn> turns(JSONObject q) throws JSONException {
        List<Talker.Turn> turns = new ArrayList<>();
        JSONArray a = q.optJSONArray("turns");
        for (int i = 0; a != null && i < a.length(); i++) {
            JSONObject t = a.getJSONObject(i);
            turns.add(new Talker.Turn(t.getBoolean("user"), t.getString("text"), t.isNull("image") ? null : t.getString("image")));
        }
        return turns;
    }

    private void say(JSONObject q, JSONObject end) throws Exception {
        String id = q.getString("job");
        JSONObject m = q.getJSONObject("model");
        if (!loaded.equals(m.getString("file"))) tell(new JSONObject().put("type", "step").put("job", id).put("part", "wake"));
        open(m);
        if (stop) return;
        List<Talker.Turn> turns = turns(q);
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
        end.put("text", r.text()).put("thinking", r.thinking()).put("cut", r.cut()).put("chip", chip.name().toLowerCase(Locale.ROOT)).put("wait", r.first())
                .put("speed", speed(r));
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
        super.onDestroy();
    }
}
