package app.lumus.phone;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.media.MediaPlayer;
import android.os.Handler;
import android.os.Looper;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.util.Log;
import java.io.EOFException;
import java.io.File;
import java.io.IOException;
import java.net.SocketTimeoutException;
import java.util.ArrayDeque;
import java.util.Deque;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;

/**
 * Reads aloud, piece after piece, with a voice from ElevenLabs or the phone's own. When ElevenLabs
 * does not work, the phone's voice goes on from there. Only for the main thread.
 */
final class Voice {
    interface Ear {
        /** Everything is said, or it was stopped or impossible. */
        void quiet(boolean ok);

        void trouble(String why);
    }

    private static final class Piece {
        String text;
        File sound;
        /** Used in place of the file when the sound is played while it arrives. */
        Flow flow;
        volatile boolean byPhone;
    }

    private final Context context;
    private final Ear ear;
    private interface Maker {
        void into(File f) throws IOException, JSONException;
    }

    private static final String INSTEAD = " The phone's own voice reads instead.";
    private final Eleven eleven;
    private final Fish fish;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService net = Executors.newSingleThreadExecutor();
    /** Two at a time, so the next sentence is there when this one ends. Free accounts may have five. */
    private final ExecutorService ahead = Executors.newFixedThreadPool(2);
    private final ExecutorService out = Executors.newCachedThreadPool();
    private final AudioManager audio;
    private final AudioAttributes speech = new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build();
    private final AudioFocusRequest focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK).setAudioAttributes(speech).build();

    private final Deque<Piece> queue = new ArrayDeque<>();
    /** Goes up with every stop, so that late news about older work is ignored. */
    private volatile int run;
    private boolean speaking, all, open;
    private String voice, before = "";
    private MediaPlayer player;
    private TextToSpeech phone;
    private boolean phoneReady;

    Voice(Context c, Ear e) {
        context = c.getApplicationContext();
        ear = e;
        eleven = new Eleven(context);
        fish = new Fish(context);
        audio = context.getSystemService(AudioManager.class);
    }

    void say(String text, String as) {
        begin(as);
        for (String s : Sentences.pieces(text)) add(s);
        finish();
    }

    /** Plays the sample of a voice from Fish Audio. */
    void sample(String url) {
        silence();
        open = all = true;
        voice = null;
        audio.requestAudioFocus(focus);
        Piece p = new Piece();
        queue.add(p);
        fetch(p, f -> Fish.sample(url, f));
    }

    /** With a voice of Fish Audio or ElevenLabs, "phone" for the phone's own, or nothing for the one from the settings. */
    void begin(String as) {
        silence();
        open = true;
        all = false;
        before = "";
        String id = as.isEmpty() ? eleven.voice() : as;
        voice = Fish.is(id) && fish.hasKey() || !"phone".equals(id) && Eleven.is(id) && eleven.hasKey() ? id : null;
        audio.requestAudioFocus(focus);
        if (voice == null && (Fish.is(id) || !"phone".equals(id) && Eleven.is(id))) ear.trouble("This voice needs a " + (Fish.is(id) ? "Fish Audio" : "ElevenLabs") + " key. Add it in Lumus under Settings." + INSTEAD);
    }

    void add(String text) {
        if (!open) return;
        Piece p = new Piece();
        p.text = text;
        queue.add(p);
        if (voice == null) p.byPhone = true;
        else {
            String id = voice, earlier = before;
            if (Fish.is(id)) stream(p, id);
            else fetch(p, f -> eleven.speak(id, text, earlier, f));
        }
        before = text;
        next();
    }

    /** Nothing comes after this. */
    void finish() {
        all = true;
        next();
    }

    void stop() {
        boolean was = open;
        silence();
        if (was) ear.quiet(true);
    }

    void close() {
        silence();
        net.shutdownNow();
        ahead.shutdownNow();
        out.shutdownNow();
        if (phone != null) phone.shutdown();
        phone = null;
    }

    /** Stops at once, without telling anyone. */
    void silence() {
        run++;
        open = speaking = false;
        if (player != null) player.release();
        player = null;
        if (phone != null) phone.stop();
        for (Piece p : queue) drop(p);
        queue.clear();
        audio.abandonAudioFocusRequest(focus);
    }

    private static void drop(Piece p) {
        if (p.flow != null) p.flow.close();
        if (p.sound != null && !p.sound.delete()) Log.w("Lumus", "sound stays");
    }

    private void stream(Piece p, String id) {
        int mine = run;
        Flow f = p.flow = new Flow(() -> main.post(() -> { if (mine == run) next(); }));
        ahead.execute(() -> {
            if (mine != run || p.byPhone) return;
            String why = null;
            try {
                fish.stream(id, p.text, f);
            } catch (Eleven.Refused e) {
                why = e.getMessage();
            } catch (SocketTimeoutException e) {
                why = "Fish Audio took too long to answer.";
            } catch (EOFException e) {
                why = "Fish Audio broke off in the middle.";
            } catch (IOException | JSONException e) {
                if (mine == run) Log.w("Lumus", "voice", e);
                why = "Fish Audio cannot be reached (" + e.getClass().getSimpleName() + ": " + e.getMessage() + ").";
            }
            boolean some = f.playable();
            f.end();
            if (why == null && !f.playable()) why = "Fish Audio sent no sound.";
            String wrong = why;
            main.post(() -> {
                if (mine != run) return;
                // Too little to be worth hearing: the phone reads all of it.
                if (wrong != null && !some) p.flow = null;
                if (wrong != null) byPhone(wrong);
                next();
            });
        });
    }

    private void fetch(Piece p, Maker maker) {
        int mine = run;
        String who = p.text == null ? "Fish Audio" : "ElevenLabs";
        net.execute(() -> {
            if (mine != run || p.byPhone) return;
            File f = null;
            String why = null;
            try {
                f = File.createTempFile("say", ".mp3", context.getCacheDir());
                maker.into(f);
            } catch (Eleven.Refused e) {
                why = e.getMessage();
            } catch (SocketTimeoutException e) {
                why = who + " took too long to answer.";
            } catch (IOException | JSONException e) {
                Log.w("Lumus", "voice", e);
                why = who + " cannot be reached (" + e.getClass().getSimpleName() + ": " + e.getMessage() + ").";
            }
            File got = f;
            String wrong = why;
            main.post(() -> {
                if (wrong == null && mine == run) p.sound = got;
                else if (got != null && !got.delete()) Log.w("Lumus", "sound stays");
                if (mine != run) return;
                if (wrong != null && p.text == null) {
                    broken();
                    return;
                }
                if (wrong != null) byPhone(wrong);
                next();
            });
        });
    }

    /** A sample has no words that the phone could read instead. */
    private void broken() {
        silence();
        ear.trouble("This sample cannot be played right now.");
        ear.quiet(false);
    }

    /** The phone's voice says everything that has no sound yet. */
    private void byPhone(String why) {
        for (Piece p : queue) if (p.sound == null && (p.flow == null || !p.flow.playable())) p.byPhone = true;
        if (voice == null) return;
        voice = null;
        ear.trouble(why + INSTEAD);
    }

    private void next() {
        if (!open || speaking) return;
        Piece p = queue.peek();
        if (p == null) {
            if (all) {
                silence();
                ear.quiet(true);
            }
            return;
        }
        // Sound that arrives after the phone took over is not needed any more.
        if (p.byPhone) sayByPhone(p);
        else if (p.sound != null) play(p);
        else if (p.flow != null && p.flow.playable()) play(p.flow);
    }

    private void done(int mine) {
        if (mine != run) return;
        speaking = false;
        Piece p = queue.poll();
        if (p != null) drop(p);
        next();
    }

    /** Plays what has arrived and goes on as more comes. */
    private void play(Flow f) {
        int mine = run;
        speaking = true;
        out.execute(() -> {
            AudioTrack t = null;
            try {
                AudioFormat kind = new AudioFormat.Builder().setSampleRate(Flow.RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build();
                int least = AudioTrack.getMinBufferSize(Flow.RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
                t = new AudioTrack.Builder().setAudioAttributes(speech).setAudioFormat(kind).setTransferMode(AudioTrack.MODE_STREAM).setBufferSizeInBytes(Math.max(least, Flow.RATE / 5 * 2)).build();
                t.play();
                byte[] some = new byte[4096];
                int at = 0;
                for (int n; mine == run && (n = f.read(at, some)) > 0; at += n) {
                    if (t.write(some, 0, n) < 0) throw new IllegalStateException("sound was not taken");
                }
                // The end is still on its way to the speaker.
                long left = (at / 2 - (t.getPlaybackHeadPosition() & 0xffffffffL)) * 1000 / Flow.RATE + 60;
                t.stop();
                for (; left > 0 && mine == run; left -= 40) Thread.sleep(Math.min(left, 40));
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            } catch (IllegalStateException | UnsupportedOperationException | IllegalArgumentException e) {
                Log.w("Lumus", "sound", e);
            } finally {
                if (t != null) t.release();
            }
            main.post(() -> done(mine));
        });
    }

    private void play(Piece p) {
        int mine = run;
        speaking = true;
        MediaPlayer m = player = new MediaPlayer();
        try {
            m.setAudioAttributes(speech);
            m.setDataSource(p.sound.getPath());
            m.setOnPreparedListener(MediaPlayer::start);
            m.setOnCompletionListener(x -> {
                x.release();
                if (player == x) player = null;
                done(mine);
            });
            m.setOnErrorListener((x, what, extra) -> {
                Log.w("Lumus", "sound " + what + " " + extra);
                x.release();
                if (player == x) player = null;
                unplayable(p, mine);
                return true;
            });
            m.prepareAsync();
        } catch (IOException | IllegalStateException e) {
            Log.w("Lumus", "sound", e);
            m.release();
            player = null;
            unplayable(p, mine);
        }
    }

    private void unplayable(Piece p, int mine) {
        if (mine != run) return;
        speaking = false;
        if (p.text == null) {
            broken();
            return;
        }
        p.byPhone = true;
        byPhone("The sound that came back could not be played.");
        next();
    }

    private void sayByPhone(Piece p) {
        if (phone == null) {
            phone = new TextToSpeech(context, ok -> main.post(() -> {
                if (phone == null) return;
                if (ok == TextToSpeech.SUCCESS) {
                    phoneReady = true;
                    phone.setAudioAttributes(speech);
                    next();
                } else {
                    phone = null;
                    if (!open) return;
                    silence();
                    ear.trouble("This phone has no voice installed. Add one in Android under Text-to-speech.");
                    ear.quiet(false);
                }
            }));
            phone.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                @Override
                public void onStart(String id) {}

                @Override
                public void onDone(String id) {
                    main.post(() -> done(Integer.parseInt(id)));
                }

                @Override
                public void onError(String id) {
                    onDone(id);
                }
            });
        }
        if (!phoneReady) return;
        speaking = true;
        int mine = run;
        if (phone.speak(p.text, TextToSpeech.QUEUE_FLUSH, null, String.valueOf(mine)) != TextToSpeech.SUCCESS) main.post(() -> done(mine));
    }
}
