package io.seedpipe.tv;

/**
 * How often the service asks the engine for its status. Plain Java, so the JVM tests cover it.
 *
 * <p>The service polls for as long as it runs, so it notices streams whoever starts them (the TV
 * library, Lampa, the phone console or another device on the network): every
 * {@link #IDLE_POLL_MS} while nothing streams, and every {@link #STREAM_POLL_MS} while something
 * does and for the {@link #IDLE_POLLS} polls after, since a player takes a few seconds to open
 * its stream. Each poll also checks the system's memory ({@link MemoryPressure}).
 */
final class StreamWatch {
    /** How often the status is polled while something streams. */
    static final long STREAM_POLL_MS = 5000;
    /** How often the status is polled while nothing streams: one small loopback request. */
    static final long IDLE_POLL_MS = 30_000;
    /** Polls in a row that find nothing streaming before polling slows to {@link #IDLE_POLL_MS}. */
    static final int IDLE_POLLS = 3;

    private StreamWatch() {}

    /**
     * The polls in a row that found nothing streaming, after one that found {@code active}
     * streams (-1: the poll failed, which counts as idle so a stopped engine is polled slowly);
     * it stops counting at {@link #IDLE_POLLS}.
     */
    static int idlePolls(int idlePolls, int active) {
        return active > 0 ? 0 : Math.min(idlePolls + 1, IDLE_POLLS);
    }

    /** Whether streams are being watched closely: something streams or did a moment ago. */
    static boolean watching(int idlePolls) {
        return idlePolls < IDLE_POLLS;
    }

    /** The delay before the next poll. */
    static long delayMs(int idlePolls) {
        return watching(idlePolls) ? STREAM_POLL_MS : IDLE_POLL_MS;
    }
}
