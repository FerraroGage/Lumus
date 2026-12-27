package app.lumus.phone;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.util.Log;
import java.util.function.Consumer;

/** Hears from Android how the installation of an update goes. */
public class UpdateReceiver extends BroadcastReceiver {
    @Override
    @SuppressWarnings("deprecation")
    public void onReceive(Context c, Intent i) {
        int status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_SUCCESS) return;
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirm = i.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirm != null && i.getBooleanExtra("ask", false)) {
                c.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                return;
            }
            // Nobody is there to answer. The app offers the update when it is opened.
            try {
                c.getPackageManager().getPackageInstaller().abandonSession(i.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1));
            } catch (RuntimeException e) {
                Log.w("Lumus", "session is gone", e);
            }
            return;
        }
        Log.w("Lumus", "update " + status + " " + i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        Consumer<String> ear = Update.ear;
        if (ear != null) ear.accept(status == PackageInstaller.STATUS_FAILURE_ABORTED ? "The update was not installed."
                : status == PackageInstaller.STATUS_FAILURE_STORAGE ? "There is not enough free space for the update."
                : status == PackageInstaller.STATUS_FAILURE_CONFLICT || status == PackageInstaller.STATUS_FAILURE_INCOMPATIBLE ? "Android refused the update, as it does not fit the Lumus on this phone."
                : "Android did not install the update.");
    }
}
