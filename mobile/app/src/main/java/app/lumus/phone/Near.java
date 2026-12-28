package app.lumus.phone;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLContext;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

/**
 * Talks to Lumus on a PC in the same network. No authority vouches for a PC at home, so the phone
 * knows it by the fingerprint of its certificate, which was in the code that was scanned.
 */
final class Near {
    static final class Answer {
        final int status;
        final String text;

        Answer(int status, String text) {
            this.status = status;
            this.text = text;
        }
    }

    private static final int MOST = 32 << 20;
    private static final Pattern PLACE = Pattern.compile("(?:(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})|[a-z0-9-]{1,63}\\.local):(\\d{2,5})");

    private Near() {}

    /** Only places at home, so a link can never send the phone somewhere else this way. */
    static boolean home(String place) {
        Matcher m = PLACE.matcher(place);
        if (!m.matches() || Integer.parseInt(m.group(5)) > 65535) return false;
        if (m.group(1) == null) return true;
        int a = Integer.parseInt(m.group(1)), b = Integer.parseInt(m.group(2));
        if (a > 255 || b > 255 || Integer.parseInt(m.group(3)) > 255 || Integer.parseInt(m.group(4)) > 255) return false;
        // The last one is what Tailscale and some providers give out.
        return a == 10 || (a == 172 && b >= 16 && b < 32) || (a == 192 && b == 168) || (a == 169 && b == 254) || (a == 100 && b >= 64 && b < 128);
    }

    static String print(byte[] certificate) throws GeneralSecurityException {
        StringBuilder s = new StringBuilder();
        for (byte b : MessageDigest.getInstance("SHA-256").digest(certificate)) s.append(String.format("%02x", b));
        return s.toString();
    }

    private static final class Known implements X509TrustManager {
        private final String pin;

        Known(String pin) {
            this.pin = pin;
        }

        @Override
        public void checkClientTrusted(X509Certificate[] c, String type) throws CertificateException {
            throw new CertificateException("not a server");
        }

        @Override
        public void checkServerTrusted(X509Certificate[] c, String type) throws CertificateException {
            try {
                if (c.length > 0 && MessageDigest.isEqual(pin.getBytes(StandardCharsets.US_ASCII), print(c[0].getEncoded()).getBytes(StandardCharsets.US_ASCII))) return;
            } catch (GeneralSecurityException e) {
                throw new CertificateException(e);
            }
            throw new CertificateException("another computer answers at this address");
        }

        @Override
        public X509Certificate[] getAcceptedIssuers() {
            return new X509Certificate[0];
        }
    }

    static Answer ask(String place, String pin, String key, String name, String method, String path, String body, int millis) throws IOException, GeneralSecurityException {
        if (!home(place) || !pin.matches("[0-9a-f]{64}") || !path.startsWith("/lumus/") || !method.matches("GET|POST|DELETE")) throw new IOException("not allowed");
        SSLContext tls = SSLContext.getInstance("TLS");
        tls.init(null, new TrustManager[] {new Known(pin)}, new SecureRandom());
        HttpsURLConnection c = (HttpsURLConnection) new URL("https://" + place + path).openConnection();
        try {
            c.setSSLSocketFactory(tls.getSocketFactory());
            // The fingerprint above already says who it is. The name in the certificate says nothing more.
            c.setHostnameVerifier((host, session) -> home(place));
            c.setInstanceFollowRedirects(false);
            c.setUseCaches(false);
            c.setConnectTimeout(Math.min(millis, 4000));
            c.setReadTimeout(millis);
            c.setRequestMethod(method);
            c.setRequestProperty("authorization", "Bearer " + key);
            c.setRequestProperty("x-lumus-phone", name.replaceAll("[^\\x20-\\x7e]", ""));
            if (!body.isEmpty()) {
                byte[] b = body.getBytes(StandardCharsets.UTF_8);
                c.setDoOutput(true);
                c.setRequestProperty("content-type", "application/json");
                c.setFixedLengthStreamingMode(b.length);
                c.getOutputStream().write(b);
            }
            int status = c.getResponseCode();
            try (InputStream in = status < 400 ? c.getInputStream() : c.getErrorStream()) {
                return new Answer(status, in == null ? "" : read(in));
            }
        } finally {
            c.disconnect();
        }
    }

    private static String read(InputStream in) throws IOException {
        ByteArrayOutputStream all = new ByteArrayOutputStream();
        byte[] b = new byte[16384];
        for (int n; (n = in.read(b)) > 0; ) {
            all.write(b, 0, n);
            if (all.size() > MOST) throw new IOException("too long");
        }
        return new String(all.toByteArray(), StandardCharsets.UTF_8);
    }
}
