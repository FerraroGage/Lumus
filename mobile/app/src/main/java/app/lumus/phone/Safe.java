package app.lumus.phone;

import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Stores a key encrypted, with a lock that never leaves the Android Keystore. */
final class Safe {
    private Safe() {}

    static void put(SharedPreferences prefs, String alias, String key) throws GeneralSecurityException, IOException {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, lock(alias));
        byte[] iv = c.getIV(), shut = c.doFinal(key.getBytes(StandardCharsets.UTF_8));
        byte[] all = Arrays.copyOf(iv, iv.length + shut.length);
        System.arraycopy(shut, 0, all, iv.length, shut.length);
        prefs.edit().putString("key", Base64.encodeToString(all, Base64.NO_WRAP)).apply();
    }

    static String get(SharedPreferences prefs, String alias) throws GeneralSecurityException, IOException {
        byte[] all = Base64.decode(prefs.getString("key", ""), Base64.NO_WRAP);
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.DECRYPT_MODE, lock(alias), new GCMParameterSpec(128, all, 0, 12));
        return new String(c.doFinal(all, 12, all.length - 12), StandardCharsets.UTF_8);
    }

    private static SecretKey lock(String alias) throws GeneralSecurityException, IOException {
        KeyStore s = KeyStore.getInstance("AndroidKeyStore");
        s.load(null);
        if (s.getKey(alias, null) instanceof SecretKey k) return k;
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return g.generateKey();
    }
}
