package app.lumus.phone;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Voices from ElevenLabs, with the person's own key. The key is stored encrypted and never given to the page. */
final class Eleven {
    /** A no from ElevenLabs that trying again does not change. */
    static final class Refused extends IOException {
        Refused(String why) {
            super(why);
        }
    }

    private static final String HOST = "https://api.elevenlabs.io", ALIAS = "elevenlabs";
    private final SharedPreferences prefs;

    Eleven(Context c) {
        prefs = c.getSharedPreferences("voice", Context.MODE_PRIVATE);
    }

    boolean hasKey() {
        return prefs.contains("key");
    }

    /** The chosen voice, or null for the phone's own. */
    String voice() {
        return hasKey() ? prefs.getString("id", null) : null;
    }

    String name() {
        return prefs.getString("name", "");
    }

    void use(String id, String name) {
        if (id.isEmpty()) prefs.edit().remove("id").remove("name").apply();
        else if (id.matches("[A-Za-z0-9]{8,64}")) prefs.edit().putString("id", id).putString("name", name).apply();
        else throw new IllegalArgumentException(id);
    }

    void forget() {
        prefs.edit().clear().apply();
    }

    void setKey(String key) throws GeneralSecurityException, IOException {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, lock());
        byte[] iv = c.getIV(), shut = c.doFinal(key.getBytes(StandardCharsets.UTF_8));
        byte[] all = Arrays.copyOf(iv, iv.length + shut.length);
        System.arraycopy(shut, 0, all, iv.length, shut.length);
        prefs.edit().putString("key", Base64.encodeToString(all, Base64.NO_WRAP)).apply();
    }

    private String key() throws IOException {
        try {
            byte[] all = Base64.decode(prefs.getString("key", ""), Base64.NO_WRAP);
            Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
            c.init(Cipher.DECRYPT_MODE, lock(), new GCMParameterSpec(128, all, 0, 12));
            return new String(c.doFinal(all, 12, all.length - 12), StandardCharsets.UTF_8);
        } catch (GeneralSecurityException | RuntimeException e) {
            Log.w("Lumus", "key unreadable", e);
            throw new Refused("The ElevenLabs key could not be read. Enter it again under Settings.");
        }
    }

    private static SecretKey lock() throws GeneralSecurityException, IOException {
        KeyStore s = KeyStore.getInstance("AndroidKeyStore");
        s.load(null);
        if (s.getKey(ALIAS, null) instanceof SecretKey k) return k;
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return g.generateKey();
    }

    /** All voices of the account, the person's own first. */
    JSONArray voices() throws IOException, JSONException {
        JSONArray mine = new JSONArray(), rest = new JSONArray();
        String next = "";
        for (int page = 0; page < 5; page++) {
            HttpURLConnection c = open("/v2/voices?page_size=100&include_total_count=false" + (next.isEmpty() ? "" : "&next_page_token=" + URLEncoder.encode(next, "UTF-8")));
            JSONObject r;
            try {
                check(c);
                r = new JSONObject(text(c.getInputStream()));
            } finally {
                c.disconnect();
            }
            JSONArray a = r.getJSONArray("voices");
            for (int i = 0; i < a.length(); i++) {
                JSONObject v = a.getJSONObject(i);
                String kind = v.optString("category");
                JSONObject o = new JSONObject().put("id", v.getString("voice_id")).put("name", v.optString("name", "Voice")).put("own", !kind.equals("premade"));
                (kind.equals("premade") ? rest : mine).put(o);
            }
            next = r.isNull("next_page_token") ? "" : r.optString("next_page_token");
            if (!r.optBoolean("has_more") || next.isEmpty()) break;
        }
        for (int i = 0; i < rest.length(); i++) mine.put(rest.get(i));
        return mine;
    }

    /** Has a text spoken into a file. */
    void speak(String voice, String text, String before, File out) throws IOException, JSONException {
        HttpURLConnection c = open("/v1/text-to-speech/" + voice + "/stream?output_format=mp3_44100_128");
        try {
            JSONObject q = new JSONObject().put("text", text).put("model_id", "eleven_flash_v2_5");
            if (!before.isEmpty()) q.put("previous_text", before);
            c.setRequestMethod("POST");
            c.setDoOutput(true);
            c.setRequestProperty("Content-Type", "application/json");
            try (OutputStream o = c.getOutputStream()) {
                o.write(q.toString().getBytes(StandardCharsets.UTF_8));
            }
            check(c);
            try (InputStream in = c.getInputStream()) {
                Files.copy(in, out.toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {
            c.disconnect();
        }
    }

    private HttpURLConnection open(String path) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(HOST + path).openConnection();
        c.setConnectTimeout(6000);
        c.setReadTimeout(15000);
        // The key goes to this host and nowhere else.
        c.setInstanceFollowRedirects(false);
        c.setRequestProperty("xi-api-key", key());
        return c;
    }

    private static void check(HttpURLConnection c) throws IOException {
        int code = c.getResponseCode();
        if (code == 200) return;
        String status = "", said = "";
        InputStream in = c.getErrorStream();
        if (in != null) {
            try {
                JSONObject d = new JSONObject(text(in)).optJSONObject("detail");
                if (d != null) {
                    status = d.optString("status") + " " + d.optString("code");
                    said = d.optString("message");
                }
            } catch (JSONException e) {
                // Not in the usual form.
            }
        }
        Log.w("Lumus", "ElevenLabs answered " + code + " " + status);
        if (status.contains("quota")) throw new Refused("Your ElevenLabs credits are used up.");
        if (status.contains("permission")) throw new Refused("This ElevenLabs key may not do that. Give it access to Text to Speech and to reading Voices.");
        if (code == 401) throw new Refused("ElevenLabs does not accept this key.");
        if (code == 429) throw new Refused("ElevenLabs is busy or gets too many requests.");
        throw new Refused(said.isEmpty() ? "ElevenLabs answered with error " + code + "." : "ElevenLabs: " + said);
    }

    private static String text(InputStream in) throws IOException {
        try (in) {
            ByteArrayOutputStream o = new ByteArrayOutputStream();
            byte[] b = new byte[16384];
            for (int n; (n = in.read(b)) > 0; ) o.write(b, 0, n);
            return o.toString("UTF-8");
        }
    }
}
