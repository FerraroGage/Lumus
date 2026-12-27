package app.lumus.phone;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import ai.onnxruntime.OrtSession.SessionOptions;
import java.io.File;
import java.nio.FloatBuffer;
import java.nio.IntBuffer;
import java.nio.LongBuffer;
import java.util.HashMap;
import java.util.Map;
import java.util.Random;

/**
 * Draws with a Stable Diffusion model that needs only a few steps. The three parts are read, used
 * and dropped one after another, because a phone cannot hold all of them.
 */
final class Painter {
    interface Steps {
        void at(String part, int step, int of);
    }

    /** What differs between the models. */
    static final class Kind {
        File text, picture, pixels;
        /** Number that fills up a short description. */
        int filling;
        float scale;
        int steps;
    }

    private static final int SIDE = 64, CHANNELS = 4;
    private final OrtEnvironment env = OrtEnvironment.getEnvironment();
    private final int threads;
    volatile boolean stop;

    Painter(int threads) {
        this.threads = threads;
    }

    /** Noise level at each of the thousand steps the model was taught with. */
    static double[] levels() {
        double[] s = new double[1000];
        double a = 1, from = Math.sqrt(0.00085), to = Math.sqrt(0.012);
        for (int i = 0; i < 1000; i++) {
            double b = from + (to - from) * i / 999;
            a *= 1 - b * b;
            s[i] = Math.sqrt((1 - a) / a);
        }
        return s;
    }

    /** Returns 512 by 512 colours, or null when it was stopped. */
    int[] draw(Kind k, int[] words, long seed, Steps on) throws OrtException {
        on.at("read", 0, k.steps);
        float[][][] meaning;
        try (OrtSession s = open(k.text)) {
            String in = s.getInputNames().iterator().next();
            try (OnnxTensor t = numbers(s, in, words); OrtSession.Result r = s.run(Map.of(in, t))) {
                meaning = (float[][][]) r.get(0).getValue();
            }
        }
        if (stop) return null;

        double[] level = levels();
        Random random = new Random(seed);
        float[] x = new float[CHANNELS * SIDE * SIDE];
        double sigma = level[999];
        for (int i = 0; i < x.length; i++) x[i] = (float) (random.nextGaussian() * sigma);
        on.at("load", 0, k.steps);
        try (OrtSession s = open(k.picture); OnnxTensor said = OnnxTensor.createTensor(env, meaning)) {
            for (int n = 0; n < k.steps; n++) {
                if (stop) return null;
                on.at("draw", n + 1, k.steps);
                int t = 1000 - 1000 * n / k.steps - 1;
                double now = level[t], next = n + 1 < k.steps ? level[1000 - 1000 * (n + 1) / k.steps - 1] : 0;
                float[] in = new float[x.length];
                double size = Math.sqrt(now * now + 1);
                for (int i = 0; i < x.length; i++) in[i] = (float) (x[i] / size);
                float[] noise = step(s, in, t, said);
                // An ancestral step: go to the clean picture, then put back the noise of the next level.
                for (int i = 0; i < x.length; i++) {
                    double clean = x[i] - now * noise[i];
                    x[i] = (float) (clean + (next > 0 ? next * random.nextGaussian() : 0));
                }
            }
        }
        if (stop) return null;

        on.at("finish", k.steps, k.steps);
        for (int i = 0; i < x.length; i++) x[i] /= k.scale;
        try (OrtSession s = open(k.pixels);
                OnnxTensor t = OnnxTensor.createTensor(env, FloatBuffer.wrap(x), new long[] {1, CHANNELS, SIDE, SIDE});
                OrtSession.Result r = s.run(Map.of(s.getInputNames().iterator().next(), t))) {
            FloatBuffer f = ((OnnxTensor) r.get(0)).getFloatBuffer();
            int n = f.remaining() / 3;
            int[] out = new int[n];
            for (int i = 0; i < n; i++) out[i] = 0xFF000000 | colour(f.get(i)) << 16 | colour(f.get(n + i)) << 8 | colour(f.get(2 * n + i));
            return out;
        }
    }

    private static int colour(float v) {
        return Math.max(0, Math.min(255, Math.round((v / 2 + 0.5f) * 255)));
    }

    private float[] step(OrtSession s, float[] x, int t, OnnxTensor said) throws OrtException {
        Map<String, OnnxTensor> in = new HashMap<>();
        try {
            for (String name : s.getInputNames()) {
                if (name.contains("hidden")) in.put(name, said);
                else if (name.contains("time")) in.put(name, time(s, name, t));
                else in.put(name, OnnxTensor.createTensor(env, FloatBuffer.wrap(x), new long[] {1, CHANNELS, SIDE, SIDE}));
            }
            try (OrtSession.Result r = s.run(in)) {
                FloatBuffer f = ((OnnxTensor) r.get(0)).getFloatBuffer();
                float[] out = new float[f.remaining()];
                f.get(out);
                return out;
            }
        } finally {
            for (OnnxTensor o : in.values()) if (o != said) o.close();
        }
    }

    private static ai.onnxruntime.TensorInfo about(OrtSession s, String name) throws OrtException {
        return (ai.onnxruntime.TensorInfo) s.getInputInfo().get(name).getInfo();
    }

    private OnnxTensor time(OrtSession s, String name, int t) throws OrtException {
        var i = about(s, name);
        long[] shape = i.getShape().length == 0 ? new long[0] : new long[] {1};
        return i.type == ai.onnxruntime.OnnxJavaType.INT64
                ? OnnxTensor.createTensor(env, LongBuffer.wrap(new long[] {t}), shape)
                : OnnxTensor.createTensor(env, FloatBuffer.wrap(new float[] {t}), shape);
    }

    private OnnxTensor numbers(OrtSession s, String name, int[] v) throws OrtException {
        long[] shape = {1, v.length};
        if (about(s, name).type == ai.onnxruntime.OnnxJavaType.INT32) return OnnxTensor.createTensor(env, IntBuffer.wrap(v), shape);
        long[] l = new long[v.length];
        for (int i = 0; i < v.length; i++) l[i] = v[i];
        return OnnxTensor.createTensor(env, LongBuffer.wrap(l), shape);
    }

    private OrtSession open(File f) throws OrtException {
        try (SessionOptions o = new SessionOptions()) {
            o.setSessionLogLevel(ai.onnxruntime.OrtLoggingLevel.ORT_LOGGING_LEVEL_ERROR);
            o.setIntraOpNumThreads(threads);
            // Hands memory back after each part instead of keeping it for the next run.
            o.setCPUArenaAllocator(false);
            o.setMemoryPatternOptimization(false);
            o.addConfigEntry("session.use_mmap", "1");
            return env.createSession(f.getPath(), o);
        }
    }
}
