package app.lumus.phone;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.Test;

public class FlowTest {
    @Test(timeout = 10000)
    public void everythingComesOutWhileItArrives() throws Exception {
        AtomicInteger begins = new AtomicInteger();
        Flow f = new Flow(begins::incrementAndGet);
        byte[] all = new byte[400_001];
        for (int i = 0; i < all.length; i++) all[i] = (byte) (i * 31);
        Thread t = new Thread(() -> {
            try {
                for (int i = 0; i < all.length; i += 777) f.write(all, i, Math.min(777, all.length - i));
            } catch (IOException e) {
                throw new IllegalStateException(e);
            }
            f.end();
        });
        t.start();
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] some = new byte[4096];
        for (int n; (n = f.read(out.size(), some)) > 0; ) {
            assertEquals(0, n % 2);
            out.write(some, 0, n);
        }
        // Half a sample at the end is left out.
        assertArrayEquals(java.util.Arrays.copyOf(all, 400_000), out.toByteArray());
        assertEquals(1, begins.get());
    }

    @Test(timeout = 10000)
    public void aShortSoundCanBePlayedOnceItIsWhole() throws Exception {
        Flow f = new Flow(() -> { });
        f.write(new byte[100], 0, 100);
        assertTrue(f.begun());
        assertFalse(f.playable());
        f.end();
        assertTrue(f.playable());
        f.close();
        assertEquals(-1, f.read(0, new byte[10]));
        assertThrows(IOException.class, () -> f.write(1));
    }

    @Test
    public void onlyRawSoundIsPlayedRaw() {
        assertTrue(Fish.raw("audio/pcm"));
        assertTrue(Fish.raw("audio/pcm; rate=44100"));
        assertFalse(Fish.raw("audio/mpeg"));
        assertFalse(Fish.raw("text/html; charset=utf-8"));
    }
}
