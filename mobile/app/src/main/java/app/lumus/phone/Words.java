package app.lumus.phone;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Cuts a description into the numbers that the text half of a Stable Diffusion model reads (CLIP). */
final class Words {
    static final int LENGTH = 77, START = 49406, END = 49407;
    private static final Pattern PIECE = Pattern.compile("'s|'t|'re|'ve|'m|'ll|'d|\\p{L}+|\\p{N}|[^\\s\\p{L}\\p{N}]+");
    private final Map<String, Integer> rank = new HashMap<>(), id = new HashMap<>();
    private final String[] bytes = new String[256];

    /** The list of merges is all there is to know: the numbers follow from its order. */
    Words(InputStream merges) throws IOException {
        List<Integer> plain = new ArrayList<>();
        for (int b = '!'; b <= '~'; b++) plain.add(b);
        for (int b = 0xA1; b <= 0xAC; b++) plain.add(b);
        for (int b = 0xAE; b <= 0xFF; b++) plain.add(b);
        List<Integer> order = new ArrayList<>(plain);
        for (int b : plain) bytes[b] = String.valueOf((char) b);
        for (int b = 0, n = 0; b < 256; b++) {
            if (bytes[b] != null) continue;
            bytes[b] = String.valueOf((char) (256 + n++));
            order.add(b);
        }
        for (int b : order) id.put(bytes[b], id.size());
        for (int b : order) id.put(bytes[b] + "</w>", id.size());
        try (BufferedReader r = new BufferedReader(new InputStreamReader(merges, StandardCharsets.UTF_8))) {
            for (String l; (l = r.readLine()) != null && id.size() < START; ) {
                if (l.startsWith("#version") || l.isEmpty()) continue;
                rank.put(l, rank.size());
                id.put(l.replace(" ", ""), id.size());
            }
        }
    }

    /** Always 77 numbers: a start, the words, an end, and filling. */
    int[] read(String text, int filling) {
        int[] out = new int[LENGTH];
        Arrays.fill(out, filling);
        out[0] = START;
        int n = 1;
        Matcher m = PIECE.matcher(text.toLowerCase(Locale.ROOT).trim());
        while (m.find()) {
            for (String p : merge(m.group())) {
                if (n == LENGTH - 1) break;
                out[n++] = id.getOrDefault(p, END);
            }
        }
        out[n] = END;
        return out;
    }

    private List<String> merge(String word) {
        List<String> p = new ArrayList<>();
        for (byte b : word.getBytes(StandardCharsets.UTF_8)) p.add(bytes[b & 255]);
        p.set(p.size() - 1, p.get(p.size() - 1) + "</w>");
        while (p.size() > 1) {
            int best = Integer.MAX_VALUE, at = -1;
            for (int i = 0; i + 1 < p.size(); i++) {
                int r = rank.getOrDefault(p.get(i) + " " + p.get(i + 1), Integer.MAX_VALUE);
                if (r < best) {
                    best = r;
                    at = i;
                }
            }
            if (at < 0) break;
            p.set(at, p.get(at) + p.remove(at + 1));
        }
        return p;
    }
}
