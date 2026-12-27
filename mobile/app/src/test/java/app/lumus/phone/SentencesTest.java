package app.lumus.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import java.util.ArrayList;
import java.util.List;
import org.junit.Test;

public class SentencesTest {
    @Test
    public void sentencesComeOnceAndWhole() {
        String all = "It is **3.5** km. \"Really?\" Yes!\nGo there";
        Sentences s = new Sentences();
        List<String> out = new ArrayList<>();
        for (int i = 1; i <= all.length(); i++) out.addAll(s.take(all.substring(0, i), false));
        assertEquals(List.of("It is 3.5 km.", "\"Really?\"", "Yes!"), out);
        out.addAll(s.take(all, true));
        assertEquals("Go there", out.get(3));
        assertTrue(s.take(all, true).isEmpty());
    }

    @Test
    public void signsAreNotRead() {
        assertEquals(List.of("Title", "One and link"), Sentences.pieces("# Title\n- One and [link](https://example.com)\n```js\nx()\n```\n***"));
    }

    @Test
    public void piecesStartShortAndStayWhole() {
        String t = "First. " + "This is a sentence of some length. ".repeat(40);
        List<String> p = Sentences.pieces(t);
        assertEquals("First.", p.get(0));
        assertTrue(p.stream().allMatch(x -> x.length() <= 300));
        assertEquals(t.strip(), String.join(" ", p));
        assertTrue(Sentences.pieces("a ".repeat(3000)).stream().allMatch(x -> x.length() <= 1000));
        assertTrue(Sentences.pieces(" \n ").isEmpty());
    }
}
