package app.lumus.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;

import org.junit.Test;

public class DeedTest {
    private static Deed at(String said, int hour) {
        return Deed.parse(said, hour, 0);
    }

    private static void timer(int seconds, String said) {
        Deed d = at(said, 12);
        assertNotNull(said, d);
        assertEquals(said, Deed.Kind.TIMER, d.kind());
        assertEquals(said, seconds, d.seconds());
    }

    private static void alarm(int hour, int minute, String said, int now) {
        Deed d = at(said, now);
        assertNotNull(said, d);
        assertEquals(said, Deed.Kind.ALARM, d.kind());
        assertEquals(said, hour * 60 + minute, d.hour() * 60 + d.minute());
    }

    @Test
    public void timers() {
        timer(600, "Set a timer for 10 minutes");
        timer(600, "set a 10-minute timer");
        timer(600, "Set a ten minute timer.");
        timer(300, "Hey Lumus, set timer for five minutes please");
        timer(5400, "set a timer for an hour and a half");
        timer(5400, "timer for 1 hour and 30 minutes");
        timer(1800, "start a timer for half an hour");
        timer(90, "Set a timer for 1 minute 30 seconds");
        timer(60, "set a timer for a minute");
        timer(2700, "set a forty five minute timer");
        timer(1500, "Set a timer for twenty-five minutes");
        timer(1200, "set a timer for twenty minutes");
        timer(60, "set a minute timer");
        timer(1230, "set a timer for twenty minutes and thirty seconds");
    }

    @Test
    public void alarms() {
        alarm(7, 0, "Set an alarm for 7", 22);
        alarm(19, 0, "Set an alarm for 7", 12);
        alarm(7, 0, "Set an alarm for 7", 5);
        alarm(6, 30, "Wake me up at 6:30 a.m.", 12);
        alarm(18, 30, "set an alarm for 6:30 PM", 12);
        alarm(0, 0, "set an alarm for 12 am", 12);
        alarm(12, 0, "set an alarm for 12 p.m.", 14);
        alarm(8, 0, "wake me up at 8 in the morning", 1);
        alarm(20, 0, "set an alarm for 8 tonight", 1);
        alarm(17, 45, "set an alarm for 17:45", 12);
    }

    @Test
    public void lightsAndApps() {
        assertEquals(Deed.Kind.LIGHT_ON, at("Turn on the flashlight", 12).kind());
        assertEquals(Deed.Kind.LIGHT_OFF, at("turn the flashlight off", 12).kind());
        assertEquals("spotify", at("Open Spotify", 12).name());
        assertEquals("camera", at("Can you open the camera app?", 12).name());
    }

    @Test
    public void everythingElseIsForTheModel() {
        for (String s : new String[] {"What is a timer?", "How do I set an alarm on a Pixel", "set a timer", "set a timer for ten bananas", "set an alarm for 99",
                "set a timer for 40 hours", "Is the flashlight on in the picture", "tell me a story", "wake me up at 7 on Friday"}) assertNull(s, at(s, 12));
    }
}
