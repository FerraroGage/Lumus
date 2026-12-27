package app.lumus.phone;

import android.app.ActivityManager;
import android.content.Context;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES20;
import android.os.Build;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.JSONException;
import org.json.JSONObject;

/** What this phone is made of. Nothing of it leaves the phone. */
final class Specs {
    private Specs() {}

    static JSONObject read(Context c) throws JSONException {
        ActivityManager.MemoryInfo m = new ActivityManager.MemoryInfo();
        c.getSystemService(ActivityManager.class).getMemoryInfo(m);
        String chip = Build.VERSION.SDK_INT >= 31 ? (Build.SOC_MANUFACTURER + " " + Build.SOC_MODEL).trim() : Build.HARDWARE;
        String cpu = text("/proc/cpuinfo");
        long fastest = 0;
        for (int i = 0; i < Runtime.getRuntime().availableProcessors(); i++) {
            try {
                fastest = Math.max(fastest, Long.parseLong(text("/sys/devices/system/cpu/cpu" + i + "/cpufreq/cpuinfo_max_freq").trim()));
            } catch (NumberFormatException e) {
                // Not every phone tells.
            }
        }
        return new JSONObject()
                .put("name", Build.MODEL.regionMatches(true, 0, Build.MANUFACTURER, 0, Build.MANUFACTURER.length()) ? Build.MODEL : Build.MANUFACTURER + " " + Build.MODEL)
                .put("android", Build.VERSION.RELEASE)
                .put("chip", chip)
                .put("graphics", graphics())
                .put("cores", Runtime.getRuntime().availableProcessors())
                .put("mhz", fastest / 1000)
                .put("ram", Build.VERSION.SDK_INT >= 34 ? m.advertisedMem : m.totalMem)
                .put("ramFree", m.availMem)
                .put("bits64", Build.SUPPORTED_64_BIT_ABIS.length > 0)
                // Newer cores multiply small numbers many at a time, which is what models do all day.
                .put("quick", cpu.contains("asimddp") || cpu.contains("avx2"));
    }

    private static String text(String path) {
        try {
            return new String(Files.readAllBytes(new File(path).toPath()), StandardCharsets.UTF_8);
        } catch (IOException | SecurityException e) {
            return "";
        }
    }

    /** The name of the graphics chip is only known to a drawing surface, so this makes a tiny one. */
    private static String graphics() {
        EGLDisplay d = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] v = new int[2];
        if (!EGL14.eglInitialize(d, v, 0, v, 1)) return "";
        EGLConfig[] k = new EGLConfig[1];
        int[] want = {EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT, EGL14.EGL_NONE};
        if (!EGL14.eglChooseConfig(d, want, 0, k, 0, 1, v, 0) || k[0] == null) return "";
        EGLContext x = EGL14.eglCreateContext(d, k[0], EGL14.EGL_NO_CONTEXT, new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        EGLSurface s = EGL14.eglCreatePbufferSurface(d, k[0], new int[] {EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE}, 0);
        String name = EGL14.eglMakeCurrent(d, s, s, x) ? GLES20.glGetString(GLES20.GL_RENDERER) : "";
        EGL14.eglMakeCurrent(d, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        EGL14.eglDestroySurface(d, s);
        EGL14.eglDestroyContext(d, x);
        return name == null ? "" : name;
    }
}
