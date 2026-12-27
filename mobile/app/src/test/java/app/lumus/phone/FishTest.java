package app.lumus.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class FishTest {
    @Test
    public void onlyTheFreeModel() {
        // Any other word here costs the person money.
        assertEquals("s3-pro-free", Fish.MODEL);
    }

    @Test
    public void voicesAreToldApart() {
        String id = "933563129e564b19a115bedd57b7406a";
        assertTrue(Fish.is("fish:" + id));
        assertFalse(Fish.is(id));
        assertFalse(Fish.is(null));
        assertFalse(Fish.is("fish:" + id + "/../x"));
        assertFalse(Eleven.is("fish:" + id));
        assertFalse(Eleven.is(null));
        assertTrue(Eleven.is("21m00Tcm4TlvDq8ikWAM"));
    }

    @Test
    public void soundsComeFromFishAudioOnly() {
        assertTrue(Fish.trusted("https://platform.r2.fish.audio/task/4e204945670c460c86fdab57512cb308.mp3"));
        assertFalse(Fish.trusted("http://platform.r2.fish.audio/a.mp3"));
        assertFalse(Fish.trusted("https://fish.audio.example.com/a.mp3"));
        assertFalse(Fish.trusted("https://example.com/https://fish.audio/a.mp3"));
        assertFalse(Fish.trusted("https://evilfish.audio/a.mp3"));
    }

    @Test
    public void linksAreFoundInWhatIsPasted() {
        String id = "933563129e564b19a115bedd57b7406a";
        for (String s : new String[] {id, "https://fish.audio/m/" + id + "/", "https://fish.audio/app/text-to-speech/?modelId=" + id, "Listen to Sarah https://fish.audio/m/" + id + " on Fish Audio", " fish:" + id + "\n"})
            assertEquals(s, id, Fish.id(s));
        assertEquals(null, Fish.id("warm british"));
        assertEquals(null, Fish.id(id + "0"));
    }
}
