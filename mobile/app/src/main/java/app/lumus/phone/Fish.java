package app.lumus.phone;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.Log;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.security.GeneralSecurityException;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Voices from Fish Audio, with the person's own key and only ever the free model. */
final class Fish {
    /** Fish Audio takes a misspelled model for the paid one, so this has to be exact. */
    static final String MODEL = "s3-pro-free";
    /** Voices from here are written as fish: and their id. */
    static final String MARK = "fish:";
    private static final String HOST = "https://api.fish.audio", ALIAS = "fishaudio", OFFICIAL = "d8b0991f96b44e489422ca2ddf0bd31d", SARAH = "933563129e564b19a115bedd57b7406a";
    private final SharedPreferences prefs;

    Fish(Context c) {
        prefs = c.getSharedPreferences("fish", Context.MODE_PRIVATE);
    }

    static boolean is(String voice) {
        return voice != null && voice.matches("fish:[0-9a-f]{32}");
    }

    /** The id in a link or a shared text, or null when there is none. */
    static String id(String words) {
        Matcher m = Pattern.compile("(?<![0-9A-Za-z])[0-9a-f]{32}(?![0-9A-Za-z])").matcher(words);
        return m.find() ? m.group() : null;
    }

    /** Whether a sound may be fetched from this address. */
    static boolean trusted(String url) {
        return url.matches("https://([a-z0-9-]+\\.)*fish\\.audio/[^\\s]*");
    }

    boolean hasKey() {
        return prefs.contains("key");
    }

    void forget() {
        prefs.edit().clear().apply();
    }

    /** Stores the key once Fish Audio has accepted it, and has a word spoken to see whether that works. */
    void setKey(String key, File trial) throws IOException, GeneralSecurityException, JSONException {
        HttpURLConnection c = open("/model?self=true&page_size=1", key);
        try {
            // A key without the right to list voices can still be allowed to speak.
            if (c.getResponseCode() != 403) check(c);
        } finally {
            c.disconnect();
        }
        Safe.put(prefs, ALIAS, key);
        try {
            speak(MARK + SARAH, "Hello.", trial);
        } finally {
            if (trial.exists() && !trial.delete()) Log.w("Lumus", "trial stays");
        }
    }

    private String key() throws IOException {
        try {
            return Safe.get(prefs, ALIAS);
        } catch (GeneralSecurityException | RuntimeException e) {
            Log.w("Lumus", "key unreadable", e);
            throw new Eleven.Refused("The Fish Audio key could not be read. Enter it again under Settings.");
        }
    }

    /** Searches the voices of the person's own account, or those that Fish Audio made itself. The latter need no key. */
    JSONObject find(String words, String language, int page, boolean own) throws IOException, JSONException {
        String q = "/model?" + (own ? "self=true&sort_by=created_at" : "author_id=" + OFFICIAL + "&sort_by=task_count") + "&page_size=20&page_number=" + page
                + (own || language.isEmpty() ? "" : "&language=" + URLEncoder.encode(language, "UTF-8"))
                + (words.isBlank() ? "" : "&title=" + URLEncoder.encode(words.strip(), "UTF-8"));
        JSONObject r = ask(q);
        JSONArray items = r.getJSONArray("items"), list = new JSONArray();
        for (int i = 0; i < items.length(); i++) list.put(tidy(items.getJSONObject(i)));
        return new JSONObject().put("list", list).put("more", r.optBoolean("has_more"));
    }

    /** One voice by its id, also one that somebody shared. */
    JSONObject look(String id) throws IOException, JSONException {
        if (!is(MARK + id)) throw new Eleven.Refused("That is not a link to a Fish Audio voice.");
        JSONObject v = ask("/model/" + id);
        if (v.optBoolean("dmca_taken_down")) throw new Eleven.Refused("This voice was taken down.");
        return tidy(v);
    }

    private JSONObject ask(String path) throws IOException, JSONException {
        HttpURLConnection c = open(path, hasKey() ? key() : null);
        try {
            if (c.getResponseCode() == 404) throw new Eleven.Refused("Fish Audio does not have this voice, or it is private.");
            check(c);
            return new JSONObject(Eleven.text(c.getInputStream()));
        } finally {
            c.disconnect();
        }
    }

    private static JSONObject tidy(JSONObject v) throws JSONException {
        JSONArray samples = v.optJSONArray("samples"), tags = v.optJSONArray("tags"), some = new JSONArray();
        String sample = samples == null || samples.length() == 0 ? "" : samples.getJSONObject(0).optString("audio");
        for (int i = 0; tags != null && i < Math.min(tags.length(), 5); i++) some.put(tags.get(i));
        return new JSONObject().put("id", MARK + v.getString("_id")).put("name", v.optString("title", "Voice")).put("tags", some).put("sample", trusted(sample) ? sample : "");
    }

    /** Has a text spoken into a file, with a second try when the connection breaks off. */
    void speak(String voice, String text, File out) throws IOException, JSONException {
        try {
            once(voice, text, out);
        } catch (Eleven.Refused | SocketTimeoutException e) {
            throw e;
        } catch (IOException e) {
            Log.w("Lumus", "Fish Audio broke off, trying again", e);
            once(voice, text, out);
        }
    }

    /** Has a text spoken into a sound that can be played while it still arrives. */
    void stream(String voice, String text, Flow out) throws IOException, JSONException {
        try {
            once(voice, text, "pcm", out);
        } catch (Eleven.Refused | SocketTimeoutException e) {
            throw e;
        } catch (IOException e) {
            // What was heard already must not come twice.
            if (out.begun()) throw e;
            Log.w("Lumus", "Fish Audio broke off, trying again", e);
            once(voice, text, "pcm", out);
        }
    }

    private void once(String voice, String text, File out) throws IOException, JSONException {
        try (OutputStream o = Files.newOutputStream(out.toPath())) {
            once(voice, text, "mp3", o);
        }
    }

    private void once(String voice, String text, String format, OutputStream out) throws IOException, JSONException {
        for (int again = 0; ; again++) {
            HttpURLConnection c = open("/v1/tts", key());
            try {
                c.setRequestMethod("POST");
                c.setDoOutput(true);
                // The free model can take long before the first sound comes.
                c.setReadTimeout(60000);
                // A connection left over from before may be dead already.
                c.setRequestProperty("Connection", "close");
                c.setRequestProperty("Content-Type", "application/json");
                c.setRequestProperty("model", MODEL);
                try (OutputStream o = c.getOutputStream()) {
                    o.write(new JSONObject().put("text", text).put("reference_id", voice.substring(MARK.length())).put("format", format).put("sample_rate", Flow.RATE).put("latency", "balanced")
                            .toString().getBytes(StandardCharsets.UTF_8));
                }
                // The sentence before may still count as running for a moment.
                if (c.getResponseCode() == 429 && again < 2) {
                    Thread.sleep(1000L << again);
                    continue;
                }
                check(c);
                // Anything else would be played as noise.
                if (format.equals("pcm") && !raw(c.getContentType())) throw new Eleven.Refused("Fish Audio sent something that cannot be played (" + c.getContentType() + ").");
                try (InputStream in = c.getInputStream()) {
                    byte[] some = new byte[8192];
                    for (int n; (n = in.read(some)) > 0; ) out.write(some, 0, n);
                }
                return;
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException(e);
            } finally {
                c.disconnect();
            }
        }
    }

    static boolean raw(String type) {
        return type == null || type.matches("(?i)(audio/(x-)?(pcm|l16|raw)|application/octet-stream)\\b.*");
    }

    /** Fetches the sample of a voice. The key is not sent along. */
    static void sample(String url, File out) throws IOException {
        if (!trusted(url)) throw new IOException("not from Fish Audio");
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(6000);
        c.setReadTimeout(15000);
        c.setInstanceFollowRedirects(false);
        try {
            if (c.getResponseCode() != 200) throw new IOException("sample " + c.getResponseCode());
            try (InputStream in = c.getInputStream()) {
                Files.copy(in, out.toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {
            c.disconnect();
        }
    }

    private static HttpURLConnection open(String path, String key) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(HOST + path).openConnection();
        c.setConnectTimeout(15000);
        c.setReadTimeout(30000);
        c.setInstanceFollowRedirects(false);
        if (key != null) c.setRequestProperty("Authorization", "Bearer " + key);
        return c;
    }

    private static void check(HttpURLConnection c) throws IOException {
        int code = c.getResponseCode();
        if (code == 200) return;
        String said = "";
        InputStream in = c.getErrorStream();
        if (in != null) {
            try {
                said = new JSONObject(Eleven.text(in)).optString("message");
            } catch (JSONException e) {
                // Not in the usual form.
            }
        }
        Log.w("Lumus", "Fish Audio answered " + code + " " + said);
        throw new Eleven.Refused(switch (code) {
            case 401 -> "Fish Audio does not accept this key.";
            case 402 -> "Fish Audio does not offer its free model to this account right now." + quoted(said);
            case 403 -> "This Fish Audio key may not do that. Give it access to text to speech." + quoted(said);
            case 429 -> "The free limit of Fish Audio is reached for now.";
            default -> code == 400 && said.contains("Reference") ? "Fish Audio does not have this voice any more." : "Fish Audio answered with error " + code + "." + quoted(said);
        });
    }

    private static String quoted(String said) {
        return said.isBlank() ? "" : " It says: " + (said.length() > 200 ? said.substring(0, 200) : said);
    }
}
