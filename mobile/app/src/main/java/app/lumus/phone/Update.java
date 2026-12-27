package app.lumus.phone;

import android.app.ActivityManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.function.Consumer;
import java.util.function.IntConsumer;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Gets new versions of Lumus from its releases on GitHub. Android itself refuses one with another signature. */
final class Update {
    private static final String LATEST = "https://api.github.com/repos/FerraroGage/Lumus/releases/latest", NAME = "Lumus-Android.apk";
    private static final int JOB = 7;
    private static final long REST = 10 * 60_000, MOST = 500_000_000;

    record Found(String version, int code, String url, long size, String sha) {}

    /** How many screens of Lumus are open, and when the last one was left. */
    private static int open;
    private static long left = -REST;
    /** Hears when Android did not install a version. */
    static volatile Consumer<String> ear;

    private Update() {}

    static void shown() {
        open++;
    }

    static void hidden() {
        open--;
        left = SystemClock.elapsedRealtime();
    }

    /** The version code of a tag like v1.6.1, or 0 for anything else. */
    static int code(String tag) {
        Matcher m = Pattern.compile("v(\\d{1,3})\\.(\\d{1,2})\\.(\\d{1,2})").matcher(tag);
        return m.matches() ? Integer.parseInt(m.group(1)) * 10000 + Integer.parseInt(m.group(2)) * 100 + Integer.parseInt(m.group(3)) : 0;
    }

    /** Reads what GitHub says about the latest release. Null when it is not newer or has no complete app. */
    static Found read(JSONObject release, int have) throws JSONException {
        String tag = release.optString("tag_name");
        int code = code(tag);
        if (code <= have || release.optBoolean("draft") || release.optBoolean("prerelease")) return null;
        JSONArray files = release.getJSONArray("assets");
        for (int i = 0; i < files.length(); i++) {
            JSONObject f = files.getJSONObject(i);
            String sha = f.optString("digest");
            long size = f.optLong("size");
            if (NAME.equals(f.optString("name")) && sha.matches("sha256:[0-9a-f]{64}") && size > 0 && size < MOST)
                return new Found(tag.substring(1), code, f.getString("browser_download_url"), size, sha.substring(7));
        }
        return null;
    }

    private static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences("update", Context.MODE_PRIVATE);
    }

    static boolean auto(Context c) {
        return prefs(c).getBoolean("auto", true);
    }

    static void auto(Context c, boolean on) {
        prefs(c).edit().putBoolean("auto", on).apply();
        plan(c);
    }

    static PackageInfo me(Context c) {
        try {
            return c.getPackageManager().getPackageInfo(c.getPackageName(), 0);
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Looks twice a day on Wi-Fi, also when Lumus is not opened. */
    static void plan(Context c) {
        JobScheduler s = c.getSystemService(JobScheduler.class);
        if (!auto(c)) s.cancel(JOB);
        else if (s.getPendingJob(JOB) == null)
            s.schedule(new JobInfo.Builder(JOB, new ComponentName(c, UpdateJob.class)).setPeriodic(12 * 3600_000L).setPersisted(true)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED).setRequiresBatteryNotLow(true).build());
    }

    static Found find(Context c) throws IOException, JSONException {
        HttpURLConnection h = open(LATEST);
        try {
            if (h.getResponseCode() != 200) throw new IOException("GitHub answered " + h.getResponseCode());
            return read(new JSONObject(Eleven.text(h.getInputStream())), me(c).versionCode);
        } finally {
            h.disconnect();
        }
    }

    private static HttpURLConnection open(String url) throws IOException {
        HttpURLConnection h = (HttpURLConnection) new URL(url).openConnection();
        h.setConnectTimeout(10000);
        h.setReadTimeout(30000);
        h.setRequestProperty("User-Agent", "Lumus");
        return h;
    }

    /** Downloads a version, unless it is already here, and checks it. */
    static synchronized File fetch(Context c, Found v, IntConsumer percent) throws IOException, NoSuchAlgorithmException {
        File dir = new File(c.getCacheDir(), "update"), good = new File(dir, v.code + ".apk"), part = new File(dir, "part");
        if (good.length() == v.size && Shelf.sum(good).equals(v.sha)) return good;
        dir.mkdirs();
        File[] old = dir.listFiles();
        if (old != null) for (File f : old) if (!f.delete()) Log.w("Lumus", "old update stays");
        HttpURLConnection h = open(v.url);
        try {
            if (h.getResponseCode() != 200) throw new IOException("download " + h.getResponseCode());
            MessageDigest d = MessageDigest.getInstance("SHA-256");
            long got = 0;
            int told = -1;
            try (InputStream in = h.getInputStream(); OutputStream out = new FileOutputStream(part)) {
                byte[] b = new byte[1 << 16];
                for (int n; (n = in.read(b)) > 0; ) {
                    got += n;
                    if (got > v.size) throw new IOException("too long");
                    d.update(b, 0, n);
                    out.write(b, 0, n);
                    int now = (int) (got * 100 / v.size);
                    if (now != told) percent.accept(told = now);
                }
            }
            if (got != v.size || !Shelf.hex(d.digest()).equals(v.sha) || !part.renameTo(good)) throw new IOException("damaged");
            return good;
        } finally {
            h.disconnect();
            if (part.exists() && !part.delete()) Log.w("Lumus", "part stays");
        }
    }

    /** Whether Android lets Lumus replace itself without a question. That needs the last install to come from Lumus too. */
    static boolean silent(Context c) {
        if (Build.VERSION.SDK_INT < 31 || !c.getPackageManager().canRequestPackageInstalls()) return false;
        try {
            return c.getPackageName().equals(c.getPackageManager().getInstallSourceInfo(c.getPackageName()).getInstallingPackageName());
        } catch (PackageManager.NameNotFoundException e) {
            return false;
        }
    }

    /** Whether nobody has used Lumus for a while and it is not working on anything. */
    @SuppressWarnings("deprecation")
    static boolean resting(Context c) {
        if (open > 0 || SystemClock.elapsedRealtime() - left < REST) return false;
        for (ActivityManager.RunningServiceInfo s : c.getSystemService(ActivityManager.class).getRunningServices(100)) if (s.foreground) return false;
        return true;
    }

    /** Hands a checked version to Android. The app ends when it is replaced. */
    static void install(Context c, File apk, boolean ask) throws IOException {
        PackageInstaller p = c.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams how = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        how.setAppPackageName(c.getPackageName());
        how.setSize(apk.length());
        if (Build.VERSION.SDK_INT >= 31) how.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        int id = p.createSession(how);
        try (PackageInstaller.Session s = p.openSession(id)) {
            try (InputStream in = new FileInputStream(apk); OutputStream out = s.openWrite("app", 0, apk.length())) {
                byte[] b = new byte[1 << 16];
                for (int n; (n = in.read(b)) > 0; ) out.write(b, 0, n);
                s.fsync(out);
            }
            // Android fills in the outcome, so this one has to be changeable. It can only reach the receiver of Lumus.
            Intent back = new Intent(c, UpdateReceiver.class).putExtra("ask", ask);
            s.commit(PendingIntent.getBroadcast(c, id, back, PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0)).getIntentSender());
        } catch (IOException | RuntimeException e) {
            try {
                p.abandonSession(id);
            } catch (RuntimeException x) {
                Log.w("Lumus", "session is gone", x);
            }
            throw e;
        }
    }
}
