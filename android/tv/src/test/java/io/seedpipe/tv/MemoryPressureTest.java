package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

final class MemoryPressureTest {
    private MemoryPressureTest() {}

    /** The player opening hides the app: the cache it streams from must stay. */
    static void testHidingTheScreenKeepsTheCache() {
        eq(0, MemoryPressure.trimPercent(MemoryPressure.UI_HIDDEN));
        eq(0, MemoryPressure.trimPercent(MemoryPressure.RUNNING_MODERATE));
    }

    static void testLowMemoryTrimsHalf() {
        eq(50, MemoryPressure.trimPercent(MemoryPressure.RUNNING_LOW));
        eq(50, MemoryPressure.trimPercent(MemoryPressure.BACKGROUND));
        eq(50, MemoryPressure.trimPercent(MemoryPressure.MODERATE));
    }

    static void testCriticalPressureTrimsEverythingUnprotected() {
        eq(100, MemoryPressure.trimPercent(MemoryPressure.RUNNING_CRITICAL));
        eq(100, MemoryPressure.trimPercent(MemoryPressure.COMPLETE));
    }

    /**
     * Android 14+ sends none of the levels above: the service's own reading of the system's
     * memory must ask for a trim near the low-memory threshold, and nothing with room to spare.
     */
    static void testLowAvailableMemoryTrimsWithoutTrimLevels() {
        long threshold = 200L << 20;
        eq(0, MemoryPressure.lowMemoryPercent(1L << 30, threshold));
        eq(0, MemoryPressure.lowMemoryPercent(threshold * 2, threshold));
        eq(50, MemoryPressure.lowMemoryPercent(threshold + threshold / 2, threshold));
        eq(50, MemoryPressure.lowMemoryPercent(threshold + 1, threshold));
        eq(100, MemoryPressure.lowMemoryPercent(threshold, threshold));
        eq(100, MemoryPressure.lowMemoryPercent(threshold / 4, threshold));
    }

    static void testUnknownMemoryTrimsNothing() {
        eq(0, MemoryPressure.lowMemoryPercent(0, 200L << 20));
        eq(0, MemoryPressure.lowMemoryPercent(100L << 20, 0));
    }

    /** Lasting pressure trims at most once per interval, and the first time at once (even at boot). */
    static void testSelfTrimIsSpacedOut() {
        check(MemoryPressure.selfTrimDue(5_000, -1), "first trim right after boot");
        check(!MemoryPressure.selfTrimDue(10_000, 5_000), "a trim 5 s after the last");
        check(MemoryPressure.selfTrimDue(5_000 + MemoryPressure.SELF_TRIM_INTERVAL_MS, 5_000), "a trim one interval later");
    }
}
