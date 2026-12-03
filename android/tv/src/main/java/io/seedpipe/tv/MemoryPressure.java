package io.seedpipe.tv;

/**
 * How much of the engine's cache to give back under memory pressure. Plain Java (the levels are
 * ComponentCallbacks2's values, copied), so the JVM tests cover it.
 *
 * <p>Two signals: {@link #trimPercent} for {@code onTrimMemory}, which works up to Android 13
 * (API 33); and {@link #lowMemoryPercent} for the system's own numbers, which the service reads
 * itself with each status poll ({@link StreamWatch}), streaming or not. From Android 14 (API 34)
 * the platform no longer sends RUNNING_MODERATE, RUNNING_LOW, RUNNING_CRITICAL, MODERATE or
 * COMPLETE, nor calls {@code onLowMemory}; and a process holding a foreground service is never
 * cached, so it does not get BACKGROUND either. Without the second signal the cache would never
 * shrink there.
 */
final class MemoryPressure {
    static final int RUNNING_MODERATE = 5;
    static final int RUNNING_LOW = 10;
    static final int RUNNING_CRITICAL = 15;
    static final int UI_HIDDEN = 20;
    static final int BACKGROUND = 40;
    static final int MODERATE = 60;
    static final int COMPLETE = 80;
    /** The least time between two trims {@link #lowMemoryPercent} asks for: each evicts again. */
    static final long SELF_TRIM_INTERVAL_MS = 30_000;

    private MemoryPressure() {}

    /**
     * The percent of the cache to evict at {@code level}: none when the app's screen merely hid
     * (the player usually just opened, and needs the cache most) or under mild pressure; half when
     * memory runs low or the process waits in the background; all of it (every piece no stream
     * protects) when the system is about to kill processes.
     */
    static int trimPercent(int level) {
        if (level >= COMPLETE || level == RUNNING_CRITICAL) return 100;
        if (level >= BACKGROUND || level == RUNNING_LOW) return 50;
        return 0;
    }

    /**
     * The percent to evict for ActivityManager.MemoryInfo's {@code availMem} and {@code threshold}
     * (the level at which the system starts killing background processes): all of it at or below
     * the threshold, half within half the threshold above it, else none; none when either is
     * unknown (zero or less).
     */
    static int lowMemoryPercent(long available, long threshold) {
        if (available <= 0 || threshold <= 0) return 0;
        if (available <= threshold) return 100;
        if (available <= threshold + threshold / 2) return 50;
        return 0;
    }

    /**
     * Whether a trim {@link #lowMemoryPercent} asks for may run at {@code nowMs} after the last one
     * at {@code lastMs} (negative: none yet), so pressure that lasts does not evict every poll.
     */
    static boolean selfTrimDue(long nowMs, long lastMs) {
        return lastMs < 0 || nowMs - lastMs >= SELF_TRIM_INTERVAL_MS;
    }
}
