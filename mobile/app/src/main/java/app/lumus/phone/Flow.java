package app.lumus.phone;

import java.io.IOException;
import java.io.OutputStream;
import java.util.Arrays;

/** Sound that is played while the rest of it still arrives: 16 bits, one channel. */
final class Flow extends OutputStream {
    static final int RATE = 44100;
    /** Enough for a start, so that it does not stumble right away. */
    private static final int START = RATE * 2 / 5;

    private final Runnable begins;
    private byte[] all = new byte[RATE * 4];
    private int size;
    private boolean told, ended, closed;

    /** The runnable is called once, when there is enough to begin with. */
    Flow(Runnable begins) {
        this.begins = begins;
    }

    @Override
    public void write(int b) throws IOException {
        write(new byte[] {(byte) b}, 0, 1);
    }

    @Override
    public void write(byte[] from, int at, int count) throws IOException {
        boolean tell;
        synchronized (this) {
            if (closed) throw new IOException("not needed any more");
            if (size + count > all.length) all = Arrays.copyOf(all, Math.max(all.length * 2, size + count));
            System.arraycopy(from, at, all, size, count);
            size += count;
            tell = !told && size >= START;
            told |= tell;
            notifyAll();
        }
        if (tell) begins.run();
    }

    /** Whether some of it has arrived. */
    synchronized boolean begun() {
        return size > 0;
    }

    /** Whether it can be played now. */
    synchronized boolean playable() {
        return size >= START || ended && size > 1;
    }

    /** Nothing more arrives. */
    synchronized void end() {
        ended = true;
        notifyAll();
    }

    /** Nobody listens any more. */
    @Override
    public synchronized void close() {
        closed = ended = true;
        notifyAll();
    }

    /** Waits for the next whole samples after a place. Gives how many bytes there are, or -1 at the end. */
    synchronized int read(int at, byte[] into) throws InterruptedException {
        while (!closed && !ended && size - at < 2) wait();
        int n = Math.min(size - at, into.length) & ~1;
        if (closed || n <= 0) return -1;
        System.arraycopy(all, at, into, 0, n);
        return n;
    }
}
