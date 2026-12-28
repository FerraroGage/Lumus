package app.lumus.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class NearTest {
    @Test
    public void onlyPlacesAtHome() {
        for (String p : new String[] {"192.168.1.20:4519", "10.0.0.2:4520", "172.16.4.1:4519", "100.101.2.3:4519", "gage-pc.local:4519"}) assertTrue(p, Near.home(p));
        for (String p : new String[] {"8.8.8.8:4519", "172.32.0.1:4519", "192.168.1.999:4519", "192.168.1.20", "evil.com:443", "evil.com/.local:44", "a.local:99999", "127.0.0.1:80", "x@y.local:4519"}) assertFalse(p, Near.home(p));
    }

    @Test
    public void printsLikeThePc() throws Exception {
        assertEquals("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", Near.print("abc".getBytes("US-ASCII")));
    }
}
