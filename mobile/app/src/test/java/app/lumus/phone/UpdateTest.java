package app.lumus.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class UpdateTest {
    @Test
    public void tagsBecomeVersionCodes() {
        assertEquals(10601, Update.code("v1.6.1"));
        assertEquals(20000, Update.code("v2.0.0"));
        assertTrue(Update.code("v1.10.0") > Update.code("v1.9.9"));
        for (String s : new String[] {"", "1.6.1", "v1.6", "v1.6.1-beta", "v1.6.1.2", "v1.6.100"}) assertEquals(s, 0, Update.code(s));
    }
}
