package app.lumus.phone;

import android.app.job.JobParameters;
import android.app.job.JobService;
import android.util.Log;
import java.io.File;

/** Downloads a new version now and then, and installs it when Android allows that without a question. */
public class UpdateJob extends JobService {
    @Override
    public boolean onStartJob(JobParameters p) {
        new Thread(() -> {
            try {
                Update.Found v = Update.find(this);
                if (v != null) {
                    File apk = Update.fetch(this, v, x -> {});
                    if (Update.auto(this) && Update.silent(this) && Update.resting(this)) Update.install(this, apk, false);
                }
            } catch (Exception e) {
                Log.w("Lumus", "update", e);
            }
            jobFinished(p, false);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters p) {
        return false;
    }
}
