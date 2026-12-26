package io.seedpipe.tv;

/** Whether an engine that answers is a new one, by its uptime. */
final class Restarted {
    /** Slack for the two devices' clocks running at slightly different speeds. */
    private static final long SLACK_MS = 50;

    private Restarted() {}

    /**
     * {@code before} is the old engine's uptime and {@code elapsed} the time from that answer until
     * the request that {@code uptime} answers, all in milliseconds. The old engine would be up for at
     * least their sum by now. Comparing with {@code before} alone would miss a restart of an engine
     * that had just started, once the new one has been up for longer than that.
     */
    static boolean is(long before, long elapsed, long uptime) {
        return uptime + SLACK_MS < before + elapsed;
    }
}
