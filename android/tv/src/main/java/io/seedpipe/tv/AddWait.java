package io.seedpipe.tv;

/**
 * Waiting for the metadata of a magnet link just added: the link names the torrent, and what is in
 * it comes from its peers. The server answers 503 while it looks, and an add of the same link
 * joins that search. Plain Java, so the JVM tests cover it.
 */
final class AddWait {
    /** How long the server may keep one add waiting ({@code wait_seconds}) before the app shows how long it has been. */
    static final int STEP_SECONDS = 5;
    /** The server ends its own search, after a minute unless set otherwise. This ends one that starts over and over. */
    private static final long MAX_MS = 180_000;

    private final long started;
    private boolean ended;

    /** {@code now}: any clock's milliseconds, the same one later. */
    AddWait(long now) {
        started = now;
    }

    /**
     * Whether to add the link again after the server refused with {@code status}; {@code searching}:
     * it said that its search goes on. A search over just then has added the torrent, or says why
     * not when asked once more.
     */
    boolean goesOn(int status, boolean searching, long now) {
        if (status != 503 || now - started > MAX_MS || !searching && ended) return false;
        ended = !searching;
        return true;
    }

    int seconds(long now) {
        return (int) ((now - started) / 1000);
    }
}
