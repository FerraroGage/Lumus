package app.lumus.phone;

import com.google.ai.edge.litertlm.Backend;
import com.google.ai.edge.litertlm.Content;
import com.google.ai.edge.litertlm.Contents;
import com.google.ai.edge.litertlm.Conversation;
import com.google.ai.edge.litertlm.ConversationConfig;
import com.google.ai.edge.litertlm.Engine;
import com.google.ai.edge.litertlm.EngineConfig;
import com.google.ai.edge.litertlm.Message;
import com.google.ai.edge.litertlm.MessageCallback;
import com.google.ai.edge.litertlm.ThinkingConfig;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** A chat model on this phone, run by LiteRT-LM. One at a time, and only from one thread. */
final class Talker implements AutoCloseable {
    record Turn(boolean user, String text, String image) {}

    record Answer(String text, String thinking, boolean cut, int pieces, long millis) {}

    interface Hears {
        void now(String text, String thinking);
    }

    static final int CONTEXT = 4096;
    /** How a model marks its thinking when the engine leaves it in the answer. */
    private static final Pattern THOUGHT = Pattern.compile("^\\s*<think>(.*?)(?:</think>|$)", Pattern.DOTALL);

    private final Engine engine;
    private Conversation talk;
    /** What the open conversation has read so far, to go on from there instead of reading it all again. */
    private List<Turn> read = List.of();
    private String rules = "";
    private boolean thinks;
    volatile boolean stop;

    Talker(String model, boolean graphics, boolean sees, String cache, int threads) {
        Backend cpu = new Backend.CPU(threads, null), fast = graphics ? new Backend.GPU() : cpu;
        engine = new Engine(new EngineConfig(model, fast, sees ? fast : null, null, CONTEXT, sees ? 1 : null, cache));
        engine.initialize();
    }

    Answer say(String system, List<Turn> turns, boolean think, Hears on) throws Exception {
        stop = false;
        List<Turn> before = turns.subList(0, turns.size() - 1);
        Turn last = turns.get(turns.size() - 1);
        if (talk == null || !talk.isAlive() || !rules.equals(system) || thinks != think || !read.equals(before)) {
            forget();
            List<Message> old = new ArrayList<>();
            for (Turn t : before) old.add(t.user ? Message.Companion.user(contents(t)) : Message.Companion.model(t.text));
            talk = engine.createConversation(new ConversationConfig(Contents.Companion.of(system), old, List.of(), null, false, null, Map.of("enable_thinking", think)));
            rules = system;
            thinks = think;
        }
        read = List.of();

        StringBuilder raw = new StringBuilder(), thought = new StringBuilder();
        Throwable[] wrong = new Throwable[1];
        String[] end = new String[1];
        int[] pieces = new int[1];
        long[] first = new long[1];
        CountDownLatch done = new CountDownLatch(1);
        Conversation mine = talk;
        talk.sendMessageStream(contents(last), new MessageCallback() {
            @Override
            public void onMessage(Message m) {
                if (m.getFinishReason() != null) end[0] = m.getFinishReason();
                for (Content c : m.getContents().getContents()) if (c instanceof Content.Text t) raw.append(t.getText());
                for (String t : m.getChannels().values()) thought.append(t);
                if (first[0] == 0) first[0] = System.nanoTime();
                pieces[0]++;
                String[] now = split(raw.toString(), thought.toString());
                on.now(now[0], now[1]);
                if (stop) mine.cancelProcess();
            }

            @Override
            public void onDone() {
                done.countDown();
            }

            @Override
            public void onError(Throwable t) {
                wrong[0] = t;
                done.countDown();
            }
        }, Map.of("enable_thinking", think), null, null, null, null, new ThinkingConfig(think, think ? 1024 : 0));
        done.await();
        String[] now = split(raw.toString(), thought.toString());
        if (wrong[0] != null && !stop) {
            forget();
            String why = String.valueOf(wrong[0].getMessage());
            boolean full = why.toLowerCase(Locale.ROOT).contains("kv cache") || why.contains("too long");
            if (!full || now[0].isEmpty()) throw new Exception(full ? "FULL" : why, wrong[0]);
            end[0] = "max_tokens";
        } else if (stop) {
            forget();
        } else {
            read = new ArrayList<>(turns);
            read.add(new Turn(false, now[0], null));
        }
        return new Answer(now[0], now[1], "max_tokens".equals(end[0]), pieces[0], first[0] == 0 ? 0 : (System.nanoTime() - first[0]) / 1_000_000);
    }

    private static Contents contents(Turn t) {
        if (t.image == null) return Contents.Companion.of(t.text);
        return Contents.Companion.of(new Content.ImageFile(t.image), new Content.Text(t.text.isEmpty() ? "What is in this picture?" : t.text));
    }

    private static String[] split(String raw, String thought) {
        Matcher m = THOUGHT.matcher(raw);
        if (!m.find()) return new String[] {raw.stripLeading(), thought.strip()};
        return new String[] {raw.substring(m.end()).stripLeading(), (thought + m.group(1)).strip()};
    }

    private void forget() {
        if (talk != null) talk.close();
        talk = null;
        read = List.of();
    }

    @Override
    public void close() {
        forget();
        engine.close();
    }
}
