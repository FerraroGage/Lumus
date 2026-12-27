package app.lumus.phone;

import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Cuts an answer into sentences while it is still being written, so reading aloud can start early. */
final class Sentences {
    private static final Pattern END = Pattern.compile("[.!?\u2026]+[\"')\\]\u201d\u2019]*\\s+|[\u3002\uff01\uff1f]|\\n+");
    private static final Pattern PAUSE = Pattern.compile("[,;:\u2013\u2014]\\s+|[\u3001\uff0c]");
    /** The first piece may end at a pause after this many letters. */
    private static final int SHORT = 40;
    private static final int LONG = 300;
    private int at;
    private boolean begun;

    /** The sentences that are finished since the last time, or everything left when the answer has ended. */
    List<String> take(String soFar, boolean ended) {
        String t = plain(soFar);
        List<String> out = new ArrayList<>();
        if (at > t.length()) at = t.length();
        Matcher m = END.matcher(t);
        if (!begun) {
            // Whoever waits for the first word should not have to wait for a whole long sentence.
            int end = m.find(at) ? m.end() : t.length();
            Matcher p = PAUSE.matcher(t);
            if (p.find(Math.min(at + SHORT, end)) && p.end() < end) {
                add(out, t.substring(at, p.end()));
                at = p.end();
            }
        }
        while (m.find(at)) {
            add(out, t.substring(at, m.end()));
            at = m.end();
        }
        if (ended) {
            add(out, t.substring(at));
            at = t.length();
        }
        begun |= !out.isEmpty();
        return out;
    }

    /** A whole text in pieces: a short one first, so it starts soon, then longer ones that sound better. */
    static List<String> pieces(String text) {
        List<String> out = new ArrayList<>();
        StringBuilder now = new StringBuilder();
        for (String s : new Sentences().take(text, true)) {
            if (now.length() > 0 && (out.isEmpty() || now.length() + s.length() > LONG)) {
                out.add(now.toString());
                now.setLength(0);
            }
            if (now.length() > 0) now.append(' ');
            now.append(s);
        }
        if (now.length() > 0) out.add(now.toString());
        return out;
    }

    private static void add(List<String> out, String s) {
        s = s.strip();
        // No voice reads thousands of letters in one go.
        while (s.length() > 1000) {
            int cut = Math.max(s.lastIndexOf(' ', 1000), 0);
            if (cut == 0) cut = 1000;
            out.add(s.substring(0, cut));
            s = s.substring(cut).strip();
        }
        if (s.codePoints().anyMatch(Character::isLetterOrDigit)) out.add(s);
    }

    /** Without the signs that make no sense out loud. */
    static String plain(String t) {
        return t.replaceAll("(?s)```.*?(```|$)", " ").replaceAll("\\[([^\\]]*)\\]\\([^)]*\\)", "$1").replaceAll("(?m)^[#>\\-* \\t]+", "").replaceAll("[*_`]", "");
    }
}
