package app.lumus.phone;

import android.app.DownloadManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.net.Uri;
import android.util.Log;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The files of the models. Android's own download service fetches them, also while the app is closed. */
final class Shelf {
    private static final String FROM = "https://huggingface.co/";
    private final Context context;
    private final DownloadManager service;
    /** File name to "download number|size|checksum". */
    private final SharedPreferences open;
    private final File dir;
    private final ExecutorService checker = Executors.newSingleThreadExecutor();
    private final Set<String> checking = ConcurrentHashMap.newKeySet();
    private final Map<String, String> bad = new ConcurrentHashMap<>();

    Shelf(Context c) {
        context = c;
        service = c.getSystemService(DownloadManager.class);
        open = c.getSharedPreferences("downloads", Context.MODE_PRIVATE);
        File d = c.getExternalFilesDir("models");
        dir = d != null ? d : new File(c.getFilesDir(), "models");
        dir.mkdirs();
    }

    File file(String name) {
        if (!name.matches("[A-Za-z0-9][A-Za-z0-9._-]*") || name.endsWith(".part")) throw new IllegalArgumentException(name);
        return new File(dir, name);
    }

    File dir() {
        return dir;
    }

    void get(String name, String url, long size, String sha, String title, boolean anyNetwork) {
        File f = file(name);
        if (f.exists() || open.contains(name)) return;
        if (!url.startsWith(FROM)) throw new IllegalArgumentException(url);
        bad.remove(name);
        File part = new File(dir, name + ".part");
        if (part.exists() && !part.delete()) Log.w("Lumus", "old part stays");
        DownloadManager.Request r = new DownloadManager.Request(Uri.parse(url))
                .setTitle(title)
                .setDestinationInExternalFilesDir(context, "models", name + ".part")
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE)
                .setAllowedOverMetered(anyNetwork)
                .setAllowedOverRoaming(false);
        open.edit().putString(name, service.enqueue(r) + "|" + size + "|" + sha).apply();
    }

    void drop(String name) {
        String o = open.getString(name, null);
        if (o != null) service.remove(Long.parseLong(o.split("\\|")[0]));
        open.edit().remove(name).apply();
        bad.remove(name);
        for (File f : new File[] {file(name), new File(dir, name + ".part")}) if (f.exists() && !f.delete()) Log.w("Lumus", "stays: " + f);
        File[] marks = context.getFilesDir().listFiles((d, n) -> (n.startsWith("try-") || n.startsWith("fine-") || n.startsWith("best-")) && n.endsWith("-" + name));
        if (marks != null) for (File f : marks) if (!f.delete()) Log.w("Lumus", "stays: " + f);
        // The engine keeps a prepared copy of a model, which is about half as big again.
        File[] ready = new File(context.getCacheDir(), "engine").listFiles((d, n) -> n.startsWith(name));
        if (ready != null) for (File f : ready) if (!f.delete()) Log.w("Lumus", "stays: " + f);
    }

    /** What is here and what is on its way. */
    JSONObject state() throws JSONException {
        JSONObject files = new JSONObject();
        File[] all = dir.listFiles();
        if (all != null) for (File f : all) if (!f.getName().endsWith(".part")) files.put(f.getName(), f.length());
        JSONArray coming = new JSONArray();
        for (Map.Entry<String, ?> e : open.getAll().entrySet()) {
            String[] v = String.valueOf(e.getValue()).split("\\|");
            coming.put(look(e.getKey(), Long.parseLong(v[0]), Long.parseLong(v[1]), v[2]));
        }
        for (Map.Entry<String, String> e : bad.entrySet()) coming.put(new JSONObject().put("name", e.getKey()).put("state", "failed").put("why", e.getValue()));
        return new JSONObject().put("files", files).put("coming", coming).put("free", dir.getUsableSpace());
    }

    private JSONObject look(String name, long number, long size, String sha) throws JSONException {
        JSONObject o = new JSONObject().put("name", name).put("total", size).put("done", 0);
        if (checking.contains(name)) return o.put("state", "checking").put("done", size);
        try (Cursor c = service.query(new DownloadManager.Query().setFilterById(number))) {
            if (c == null || !c.moveToFirst()) {
                // Taken away in the notification or by Android.
                open.edit().remove(name).apply();
                return o.put("state", "failed").put("why", "stopped");
            }
            int state = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS));
            int why = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_REASON));
            o.put("done", Math.max(0, c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR))));
            switch (state) {
                case DownloadManager.STATUS_SUCCESSFUL -> {
                    check(name, number, size, sha);
                    return o.put("state", "checking").put("done", size);
                }
                case DownloadManager.STATUS_FAILED -> {
                    fail(name, number, why == DownloadManager.ERROR_INSUFFICIENT_SPACE ? "space" : "network");
                    return o.put("state", "failed").put("why", bad.get(name));
                }
                case DownloadManager.STATUS_PAUSED -> {
                    return o.put("state", why == DownloadManager.PAUSED_QUEUED_FOR_WIFI ? "wifi" : "waiting");
                }
                case DownloadManager.STATUS_PENDING -> {
                    return o.put("state", "waiting");
                }
                default -> {
                    return o.put("state", "loading");
                }
            }
        }
    }

    private void fail(String name, long number, String why) {
        bad.put(name, why);
        open.edit().remove(name).apply();
        service.remove(number);
    }

    private void check(String name, long number, long size, String sha) {
        if (!checking.add(name)) return;
        checker.execute(() -> {
            File part = new File(dir, name + ".part");
            boolean good = false;
            try {
                good = part.length() == size && sum(part).equals(sha) && part.renameTo(file(name));
            } catch (IOException | NoSuchAlgorithmException e) {
                Log.e("Lumus", "check failed", e);
            }
            if (good) open.edit().remove(name).apply();
            else fail(name, number, "damaged");
            checking.remove(name);
        });
    }

    static String sum(File f) throws IOException, NoSuchAlgorithmException {
        MessageDigest d = MessageDigest.getInstance("SHA-256");
        try (InputStream in = new FileInputStream(f)) {
            byte[] b = new byte[1 << 20];
            for (int n; (n = in.read(b)) > 0; ) d.update(b, 0, n);
        }
        return hex(d.digest());
    }

    static String hex(byte[] all) {
        StringBuilder s = new StringBuilder();
        for (byte b : all) s.append(String.format("%02x", b));
        return s.toString();
    }
}
