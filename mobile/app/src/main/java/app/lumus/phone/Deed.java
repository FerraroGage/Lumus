package app.lumus.phone;

import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Something the phone does itself when asked, because a chat model cannot. English only. */
record Deed(Kind kind, int seconds, int hour, int minute, String name) {
    enum Kind { TIMER, ALARM, OPEN, LIGHT_ON, LIGHT_OFF }

    private static final Map<String, Integer> NUMBERS = Map.ofEntries(
            Map.entry("a", 1), Map.entry("an", 1), Map.entry("one", 1), Map.entry("two", 2), Map.entry("three", 3), Map.entry("four", 4),
            Map.entry("five", 5), Map.entry("six", 6), Map.entry("seven", 7), Map.entry("eight", 8), Map.entry("nine", 9), Map.entry("ten", 10),
            Map.entry("eleven", 11), Map.entry("twelve", 12), Map.entry("fifteen", 15), Map.entry("twenty", 20), Map.entry("thirty", 30),
            Map.entry("forty", 40), Map.entry("fifty", 50), Map.entry("sixty", 60), Map.entry("ninety", 90));
    private static final String AMOUNT = "(\\d{1,5}|(?:twenty|thirty|forty|fifty) [a-z]+(?=\\s)|[a-z]+(?=\\s))\\s*(hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)\\b";
    private static final Pattern PART = Pattern.compile(AMOUNT);
    private static final String TIME = "((?:" + AMOUNT + "[\\s,]*(?:and\\s+)?)+)";
    private static final Pattern
            POLITE = Pattern.compile("^(?:(?:hey|ok|okay|lumus|please|can you|could you|will you|now)[ ,]+)+"),
            TIMER = Pattern.compile("(?:(?:set|start|make)\\s+)?(?:(?:a|the|my)\\s+)?timer\\s+(?:(?:for|of)\\s+)?" + TIME),
            TIMER_LAST = Pattern.compile("(?:set|start|make)\\s+(?:(?:a|an|the|my)\\s+)?" + TIME + "\\s*timer"),
            ALARM = Pattern.compile("(?:set\\s+(?:an|the|my)\\s+alarm|wake\\s+me(?:\\s+up)?)\\s+(?:for|at)\\s+(\\d{1,2})(?:[:. ](\\d{2}))?\\s*(?:(a|p)\\.?\\s?m\\.?|o'clock)?(?:\\s+(in the morning|in the afternoon|in the evening|tonight|at night))?"),
            OPEN = Pattern.compile("(?:open|launch|start)\\s+(?:the\\s+)?(.{2,40}?)(?:\\s+app)?"),
            LIGHT = Pattern.compile("(?:(?:turn|switch)\\s+)?(?:(on|off)\\s+)?(?:(?:the|my)\\s+)?(?:flashlight|flash light|torch)(?:\\s+(on|off))?");

    /** What was asked for, or null when it is for the chat model. The hour now settles which seven o'clock comes next. */
    static Deed parse(String said, int nowHour, int nowMinute) {
        String t = said.toLowerCase(Locale.ROOT).replace('\u2019', '\'').replace('-', ' ').strip().replaceAll("[?.!]+$", "").replaceAll("[ ,]+please$", "");
        t = POLITE.matcher(t).replaceFirst("").strip();
        String time = t.replace("half an hour", "30 minutes").replace("hour and a half", "hour 30 minutes");
        Matcher m = TIMER.matcher(time);
        if (!m.matches()) m = TIMER_LAST.matcher(time);
        if (m.matches()) {
            int s = seconds(m.group(1));
            return s > 0 && s <= 86400 ? new Deed(Kind.TIMER, s, 0, 0, null) : null;
        }
        m = ALARM.matcher(t);
        if (m.matches()) return alarm(m, nowHour, nowMinute);
        m = LIGHT.matcher(t);
        if (m.matches() && (m.group(1) == null) != (m.group(2) == null)) {
            return new Deed("on".equals(m.group(1)) || "on".equals(m.group(2)) ? Kind.LIGHT_ON : Kind.LIGHT_OFF, 0, 0, 0, null);
        }
        m = OPEN.matcher(t);
        return m.matches() ? new Deed(Kind.OPEN, 0, 0, 0, m.group(1)) : null;
    }

    private static Deed alarm(Matcher m, int nowHour, int nowMinute) {
        int h = Integer.parseInt(m.group(1)), min = m.group(2) == null ? 0 : Integer.parseInt(m.group(2));
        if (h > 23 || min > 59) return null;
        String when = m.group(4) == null ? "" : m.group(4);
        boolean am = "a".equals(m.group(3)) || when.equals("in the morning");
        boolean pm = "p".equals(m.group(3)) || !am && !when.isEmpty();
        if (h >= 1 && h <= 12) {
            if (am) h %= 12;
            else if (pm) h = when.equals("at night") && h == 12 ? 0 : h % 12 + 12;
            else {
                int early = h % 12 * 60 + min, late = early + 720, now = nowHour * 60 + nowMinute;
                h = (early > now || late <= now ? early : late) / 60;
            }
        }
        return new Deed(Kind.ALARM, 0, h, min, null);
    }

    /** A number in digits or words, like 25 or twenty five. 0 when it is none. */
    private static int number(String t) {
        if (t.matches("\\d+")) return Integer.parseInt(t);
        int all = 0;
        for (String w : t.split(" ")) {
            Integer n = NUMBERS.get(w);
            if (n == null) return 0;
            all += n;
        }
        return all;
    }

    private static int seconds(String t) {
        long all = 0;
        Matcher m = PART.matcher(t);
        while (m.find()) {
            int n = number(m.group(1));
            if (n == 0) return 0;
            all += (long) n * switch (m.group(2).charAt(0)) { case 'h' -> 3600; case 'm' -> 60; default -> 1; };
        }
        return all > 86400 ? 0 : (int) all;
    }
}
