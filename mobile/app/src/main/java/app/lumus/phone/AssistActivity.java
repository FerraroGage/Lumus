package app.lumus.phone;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Insets;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.content.res.ColorStateList;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.RemoteException;
import android.provider.AlarmClock;
import android.provider.Settings;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.text.format.DateFormat;
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.File;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Calendar;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.UUID;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The sheet Android opens for the assistant: it listens, asks the chat model on this phone and answers aloud. */
public class AssistActivity extends Activity implements Voice.Ear {
    private static final String SYSTEM = "the voice assistant on a phone. Your answers are read aloud, so use one to three short sentences in plain words, without lists, Markdown, code or emoji. "
            + "Answer in the language of the user. You have no internet and cannot see the screen. You cannot send messages, make calls or change anything on the phone, so never say that you did. "
            + "Say so when you do not know something.";
    /** What was said here, for the app to go on with. Only this process can fill it. */
    static String handed, with;

    private enum State { QUIET, LISTENING, THINKING, SPEAKING }

    private final Handler main = new Handler(Looper.getMainLooper());
    private TextView status, you, answer;
    private ImageButton button, more;
    private State state = State.QUIET;
    private Voice voice;
    private Shelf shelf;
    private String now = "", as = "";
    private final JSONArray turns = new JSONArray();
    private SpeechRecognizer recognizer;
    /** Goes up with every new question, so that late news about older ones is ignored. */
    private int round;
    private boolean online, away;

    private Messenger models;
    private JSONObject waiting, asked;
    private String job = "", said = "";
    private Sentences sentences;
    private int tries;
    private final Messenger ear = new Messenger(new Handler(Looper.getMainLooper(), m -> {
        try {
            hear(new JSONObject(m.getData().getString(ModelService.DATA, "{}")));
        } catch (JSONException e) {
            Log.e("Lumus", "unreadable", e);
        }
        return true;
    }));
    private final ServiceConnection line = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName n, IBinder b) {
            models = new Messenger(b);
            JSONObject q = waiting;
            waiting = null;
            if (q != null) pass(q);
        }

        @Override
        public void onServiceDisconnected(ComponentName n) {
            models = null;
            if (!job.isEmpty()) failed("MEMORY");
        }
    };

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        shelf = new Shelf(this);
        as = config().optString("voice");
        voice = new Voice(this, this);
        // Stays the same while the sheet is open: a new one would make the model read everything again.
        now = new SimpleDateFormat("EEEE, d MMMM yyyy, HH:mm", Locale.ENGLISH).format(new Date());
        build();
        bindService(new Intent(this, ModelService.class), line, Context.BIND_AUTO_CREATE);
        if (allowed()) listen();
        else requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, 1);
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        if (state != State.LISTENING) listen();
    }

    @Override
    protected void onStart() {
        super.onStart();
        Update.shown();
    }

    @Override
    protected void onResume() {
        super.onResume();
        away = false;
    }

    @Override
    protected void onStop() {
        super.onStop();
        Update.hidden();
        // The clock may cover the sheet for a moment while it sets a timer.
        if (!away) finish();
    }

    @Override
    protected void onDestroy() {
        halt();
        main.removeCallbacksAndMessages(null);
        voice.close();
        if (recognizer != null) recognizer.destroy();
        unbindService(line);
        super.onDestroy();
    }

    private boolean allowed() {
        return checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    public void onRequestPermissionsResult(int what, String[] names, int[] results) {
        if (allowed()) listen();
        else show(State.QUIET, R.string.assist_no_mic);
    }

    private void show(State s, int text) {
        show(s, getString(text));
    }

    private void show(State s, String text) {
        state = s;
        status.setText(text);
        boolean stop = s == State.THINKING || s == State.SPEAKING;
        button.setImageResource(stop ? R.drawable.ic_stop : R.drawable.ic_mic);
        button.setContentDescription(getString(stop ? R.string.assist_stop : R.string.assist_speak));
    }

    private void press() {
        if (state == State.QUIET) {
            if (!allowed()) {
                if (shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, 1);
                else startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", getPackageName(), null)));
                return;
            }
            listen();
        } else if (state == State.LISTENING && recognizer != null) {
            recognizer.stopListening();
        } else {
            halt();
            show(State.QUIET, R.string.assist_tap);
        }
    }

    /** Ends the listening, the answer and the reading. */
    private void halt() {
        round++;
        if (recognizer != null) recognizer.cancel();
        if (!job.isEmpty() && models != null) {
            try {
                send(new JSONObject().put("do", "stop").put("job", job));
            } catch (JSONException | RemoteException e) {
                Log.w("Lumus", "stop", e);
            }
        }
        // A half answer is still part of the talk, or the model would see two questions in a row.
        if (!job.isEmpty()) turn(false, said.isEmpty() ? "(Stopped.)" : said);
        job = "";
        waiting = null;
        voice.silence();
    }

    // Listening

    private void listen() {
        halt();
        int mine = round;
        warm();
        if (recognizer != null) recognizer.destroy();
        boolean here = !online && Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(this);
        if (here) recognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(this);
        else if (SpeechRecognizer.isRecognitionAvailable(this)) recognizer = SpeechRecognizer.createSpeechRecognizer(this);
        else {
            recognizer = null;
            show(State.QUIET, R.string.assist_no_dictation);
            return;
        }
        recognizer.setRecognitionListener(new RecognitionListener() {
            @Override
            public void onReadyForSpeech(Bundle b) {}

            @Override
            public void onBeginningOfSpeech() {}

            @Override
            public void onRmsChanged(float db) {
                if (mine != round || state != State.LISTENING) return;
                float k = 1 + Math.max(0, Math.min(db, 10)) / 50;
                button.setScaleX(k);
                button.setScaleY(k);
            }

            @Override
            public void onBufferReceived(byte[] b) {}

            @Override
            public void onEndOfSpeech() {}

            @Override
            public void onPartialResults(Bundle b) {
                String t = first(b);
                if (mine == round && !t.isEmpty()) you.setText(t);
            }

            @Override
            public void onEvent(int type, Bundle b) {}

            @Override
            public void onResults(Bundle b) {
                if (mine != round || state != State.LISTENING) return;
                String t = first(b);
                if (t.isEmpty()) show(State.QUIET, R.string.assist_nothing);
                else heard(t);
            }

            @Override
            public void onError(int code) {
                // Some services report an error after the result, which must not end the answer.
                if (mine != round || state != State.LISTENING) return;
                Log.w("Lumus", "listening " + code);
                if (code == SpeechRecognizer.ERROR_NO_MATCH || code == SpeechRecognizer.ERROR_SPEECH_TIMEOUT) {
                    show(State.QUIET, R.string.assist_nothing);
                } else if (here) {
                    // The language may not be on the phone yet. The usual dictation may go online for it.
                    online = true;
                    listen();
                } else {
                    show(State.QUIET, code == SpeechRecognizer.ERROR_NETWORK || code == SpeechRecognizer.ERROR_NETWORK_TIMEOUT ? R.string.assist_offline : R.string.assist_no_dictation);
                }
            }
        });
        you.setText("");
        answer.setText("");
        show(State.LISTENING, R.string.assist_listening);
        recognizer.startListening(new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true));
    }

    private static String first(Bundle b) {
        List<String> all = b == null ? null : b.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
        return all == null || all.isEmpty() || all.get(0) == null ? "" : all.get(0).strip();
    }

    private void heard(String text) {
        button.setScaleX(1);
        button.setScaleY(1);
        you.setText(text);
        turn(true, text);
        Calendar c = Calendar.getInstance();
        Deed d = Deed.parse(text, c.get(Calendar.HOUR_OF_DAY), c.get(Calendar.MINUTE));
        String done = d == null ? null : perform(d);
        if (isFinishing()) return;
        if (done == null) {
            ask();
            return;
        }
        turn(false, done);
        speak(done);
    }

    private void turn(boolean user, String text) {
        try {
            turns.put(new JSONObject().put("user", user).put("text", text));
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
        more.setVisibility(View.VISIBLE);
    }

    private void speak(String text) {
        answer.setText(text);
        show(State.SPEAKING, R.string.assist_speaking);
        voice.say(text, as);
    }

    // What the phone does itself

    /** What to say about it, or null when the model should answer after all. */
    private String perform(Deed d) {
        switch (d.kind()) {
            case TIMER -> {
                boolean ok = clock(new Intent(AlarmClock.ACTION_SET_TIMER).putExtra(AlarmClock.EXTRA_LENGTH, d.seconds()));
                return ok ? "I asked the clock for a timer of " + length(d.seconds()) + "." : "This phone has no clock app that takes timers.";
            }
            case ALARM -> {
                boolean ok = clock(new Intent(AlarmClock.ACTION_SET_ALARM).putExtra(AlarmClock.EXTRA_HOUR, d.hour()).putExtra(AlarmClock.EXTRA_MINUTES, d.minute()));
                Calendar c = Calendar.getInstance();
                c.set(Calendar.HOUR_OF_DAY, d.hour());
                c.set(Calendar.MINUTE, d.minute());
                return ok ? "I asked the clock for an alarm at " + DateFormat.getTimeFormat(this).format(c.getTime()) + "." : "This phone has no clock app that takes alarms.";
            }
            case LIGHT_ON, LIGHT_OFF -> {
                boolean on = d.kind() == Deed.Kind.LIGHT_ON;
                return light(on) ? (on ? "The flashlight is on." : "The flashlight is off.") : "The flashlight does not work right now.";
            }
            default -> {
                Intent i = app(d.name());
                if (i == null) return null;
                startActivity(i);
                finish();
                return "";
            }
        }
    }

    private boolean clock(Intent i) {
        try {
            away = true;
            startActivity(i.putExtra(AlarmClock.EXTRA_SKIP_UI, true));
            return true;
        } catch (ActivityNotFoundException | SecurityException e) {
            Log.w("Lumus", "clock", e);
            away = false;
            return false;
        }
    }

    private static String length(int s) {
        List<String> all = new ArrayList<>();
        int[] n = {s / 3600, s / 60 % 60, s % 60};
        String[] unit = {"hour", "minute", "second"};
        for (int i = 0; i < 3; i++) if (n[i] > 0) all.add(n[i] + " " + unit[i] + (n[i] == 1 ? "" : "s"));
        return String.join(" and ", all);
    }

    private boolean light(boolean on) {
        CameraManager m = getSystemService(CameraManager.class);
        try {
            for (String id : m.getCameraIdList()) {
                CameraCharacteristics c = m.getCameraCharacteristics(id);
                if (!Boolean.TRUE.equals(c.get(CameraCharacteristics.FLASH_INFO_AVAILABLE))) continue;
                m.setTorchMode(id, on);
                return true;
            }
        } catch (CameraAccessException | IllegalArgumentException e) {
            Log.w("Lumus", "flashlight", e);
        }
        return false;
    }

    private Intent app(String name) {
        PackageManager p = getPackageManager();
        String want = name.replaceAll("[^\\p{L}\\p{N}]", "");
        ResolveInfo close = null;
        for (ResolveInfo r : p.queryIntentActivities(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)) {
            String label = String.valueOf(r.loadLabel(p)).toLowerCase(Locale.ROOT).replaceAll("[^\\p{L}\\p{N}]", "");
            if (label.equals(want)) return launch(r);
            if (close == null && want.length() > 3 && label.startsWith(want)) close = r;
        }
        return close == null ? null : launch(close);
    }

    private static Intent launch(ResolveInfo r) {
        return new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                .setComponent(new ComponentName(r.activityInfo.packageName, r.activityInfo.name))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
    }

    // The model

    /** What the page has passed on: the chosen chat model and the person's own instructions. */
    private JSONObject config() {
        try {
            return new JSONObject(getSharedPreferences("assistant", MODE_PRIVATE).getString("config", "{}"));
        } catch (JSONException e) {
            return new JSONObject();
        }
    }

    /** The model with its place on the phone, or null when there is none. */
    private JSONObject model(JSONObject config) throws JSONException {
        JSONObject m = config.optJSONObject("model");
        if (m == null) return null;
        File f = shelf.file(m.getString("file"));
        return f.exists() ? m.put("file", f.getPath()) : null;
    }

    /** Gets the model into memory while the person is still speaking. */
    private void warm() {
        try {
            JSONObject config = config(), m = model(config);
            if (m == null) return;
            JSONObject q = new JSONObject().put("do", "warm").put("model", m);
            // Later on, the model has the talk so far in its head already.
            if (turns.length() == 0) q.put("system", system(config));
            pass(q);
        } catch (JSONException e) {
            Log.w("Lumus", "warm", e);
        }
    }

    private String system(JSONObject config) {
        String rules = config.optString("rules"), persona = config.optString("persona");
        return "You are " + config.optString("name", "Lumus") + ", " + SYSTEM + " It is " + now + "." + (persona.isEmpty() ? "" : "\n\n" + persona) + (rules.isEmpty() ? "" : "\n\n" + rules);
    }

    private void ask() {
        try {
            JSONObject config = config(), m = model(config);
            if (m == null) {
                String none = getString(R.string.assist_no_model);
                turn(false, none);
                speak(none);
                return;
            }
            asked = new JSONObject().put("do", "say").put("model", m).put("think", false)
                    .put("system", system(config)).put("turns", latest(m.optInt("room", Talker.CONTEXT)));
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
        tries = 0;
        show(State.THINKING, R.string.assist_thinking);
        begin();
    }

    /** The newest turns, which have to fit in what the model can read. */
    private JSONArray latest(int context) throws JSONException {
        int room = context * 3 / 2, from = turns.length();
        while (from > 0 && (room -= turns.getJSONObject(from - 1).getString("text").length()) > 0) from--;
        if (from == turns.length()) from--;
        while (from < turns.length() - 1 && !turns.getJSONObject(from).getBoolean("user")) from++;
        JSONArray a = new JSONArray();
        for (int i = from; i < turns.length(); i++) a.put(turns.get(i));
        return a;
    }

    private void begin() {
        job = UUID.randomUUID().toString();
        said = "";
        sentences = new Sentences();
        voice.begin(as);
        try {
            pass(new JSONObject(asked.toString()).put("job", job));
        } catch (JSONException e) {
            throw new IllegalStateException(e);
        }
    }

    private void pass(JSONObject q) {
        if (models == null) {
            waiting = q;
            return;
        }
        if (q.optString("do").equals("say")) startForegroundService(new Intent(this, ModelService.class));
        try {
            send(q);
        } catch (RemoteException e) {
            models = null;
            if (!job.isEmpty()) failed("MEMORY");
        }
    }

    private void send(JSONObject q) throws RemoteException {
        Message m = Message.obtain();
        Bundle b = new Bundle();
        b.putString(ModelService.DATA, q.toString());
        m.setData(b);
        m.replyTo = ear;
        models.send(m);
    }

    private void hear(JSONObject e) {
        if (job.isEmpty() || !job.equals(e.optString("job"))) return;
        switch (e.optString("type")) {
            case "step" -> {
                if (e.optString("part").equals("wake")) show(State.THINKING, R.string.assist_waking);
                else show(State.THINKING, R.string.assist_thinking);
            }
            case "text" -> words(e.optString("text"), false);
            case "end" -> {
                String error = e.optString("error"), text = e.optString("text");
                if (error.equals("BUSY") && tries++ < 12) {
                    // The question before this one may still be coming to its end.
                    int mine = round;
                    job = "";
                    main.postDelayed(() -> { if (mine == round) begin(); }, 400);
                    return;
                }
                if (!error.isEmpty() || text.isBlank()) {
                    failed(error);
                    return;
                }
                words(text, true);
                job = "";
                turn(false, said);
                voice.finish();
            }
            default -> { }
        }
    }

    private void words(String text, boolean ended) {
        if (text.isEmpty()) return;
        said = Sentences.plain(text).strip();
        answer.setText(said);
        if (state != State.SPEAKING) show(State.SPEAKING, R.string.assist_answering);
        for (String s : sentences.take(text, ended)) voice.add(s);
    }

    private void failed(String error) {
        Log.w("Lumus", "no answer: " + error);
        job = "";
        String t = getString(switch (error) {
            case "MEMORY" -> R.string.assist_memory;
            case "BUSY" -> R.string.assist_busy;
            case "FULL" -> R.string.assist_full;
            default -> R.string.assist_failed;
        });
        turn(false, t);
        speak(t);
    }

    // Reading aloud

    @Override
    public void quiet(boolean ok) {
        if (state != State.SPEAKING || !job.isEmpty()) return;
        show(State.QUIET, R.string.assist_tap);
        // A question back deserves an open ear.
        if (ok && said.endsWith("?") && answer.getText().toString().equals(said)) listen();
    }

    @Override
    public void trouble(String why) {
        status.setText(why);
    }

    // The sheet

    private int dp(float n) {
        return Math.round(n * getResources().getDisplayMetrics().density);
    }

    private TextView line(int size, int color) {
        TextView t = new TextView(this);
        t.setTextSize(size);
        t.setTextColor(getColor(color));
        return t;
    }

    private ImageButton round(int icon, int text, int side, int back, int front, View.OnClickListener on) {
        ImageButton b = new ImageButton(this);
        GradientDrawable g = new GradientDrawable();
        g.setShape(GradientDrawable.OVAL);
        g.setColor(getColor(back));
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33888888), g, null));
        b.setImageResource(icon);
        b.setImageTintList(ColorStateList.valueOf(getColor(front)));
        b.setContentDescription(getString(text));
        b.setOnClickListener(on);
        b.setLayoutParams(new LinearLayout.LayoutParams(dp(side), dp(side)));
        return b;
    }

    private void build() {
        LinearLayout sheet = new LinearLayout(this);
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setPadding(dp(24), dp(20), dp(24), dp(16));
        sheet.setClickable(true);
        GradientDrawable back = new GradientDrawable();
        back.setColor(getColor(R.color.card));
        back.setCornerRadii(new float[] {dp(24), dp(24), dp(24), dp(24), 0, 0, 0, 0});
        sheet.setBackground(back);

        status = line(14, R.color.muted);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        sheet.addView(status);
        you = line(20, R.color.text);
        you.setPadding(0, dp(10), 0, 0);
        sheet.addView(you);
        answer = line(18, R.color.text);
        answer.setLineSpacing(0, 1.25f);
        answer.setTextIsSelectable(true);
        ScrollView scroll = new ScrollView(this) {
            @Override
            protected void onMeasure(int w, int h) {
                super.onMeasure(w, MeasureSpec.makeMeasureSpec(getResources().getDisplayMetrics().heightPixels * 2 / 5, MeasureSpec.AT_MOST));
            }
        };
        scroll.setPadding(0, dp(12), 0, dp(12));
        scroll.addView(answer);
        sheet.addView(scroll);

        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        more = round(R.drawable.ic_chat, R.string.assist_more, 48, R.color.card, R.color.muted, v -> {
            halt();
            handed = turns.toString();
            with = config().optString("as");
            startActivity(new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            finish();
        });
        more.setVisibility(View.INVISIBLE);
        button = round(R.drawable.ic_mic, R.string.assist_speak, 64, R.color.clay, R.color.on_clay, v -> press());
        ImageButton close = round(R.drawable.ic_close, R.string.assist_close, 48, R.color.card, R.color.muted, v -> finish());
        row.addView(more);
        row.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1));
        row.addView(button);
        row.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1));
        row.addView(close);
        sheet.addView(row);

        FrameLayout root = new FrameLayout(this);
        // The free space above closes the sheet. The close button does the same for screen readers.
        root.setOnClickListener(v -> finish());
        root.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        root.addView(sheet, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));
        root.setOnApplyWindowInsetsListener((v, in) -> {
            int left, right, bottom;
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                left = i.left;
                right = i.right;
                bottom = i.bottom;
            } else {
                left = in.getSystemWindowInsetLeft();
                right = in.getSystemWindowInsetRight();
                bottom = in.getSystemWindowInsetBottom();
            }
            sheet.setPadding(dp(24) + left, dp(20), dp(24) + right, dp(16) + bottom);
            return in;
        });
        setContentView(root);
        show(State.QUIET, R.string.assist_tap);
    }
}
