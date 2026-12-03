package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

final class StreamWatchTest {
    private StreamWatchTest() {}

    /**
     * A fresh service watches nothing closely but still polls, slowly: a stream that Lampa or the
     * phone console starts is noticed within one idle poll.
     */
    static void testIdleServiceStillPollsSlowly() {
        int idle = StreamWatch.IDLE_POLLS;
        check(!StreamWatch.watching(idle), "idle at start");
        eq(StreamWatch.IDLE_POLL_MS, StreamWatch.delayMs(idle));
        eq(idle, StreamWatch.idlePolls(idle, 0));
        eq(idle, StreamWatch.idlePolls(idle, -1));
    }

    /** A stream however started switches to the close cadence at the next poll. */
    static void testActiveStreamIsPolledClosely() {
        int polls = StreamWatch.idlePolls(StreamWatch.IDLE_POLLS, 1);
        eq(0, polls);
        check(StreamWatch.watching(polls), "watching a stream");
        eq(StreamWatch.STREAM_POLL_MS, StreamWatch.delayMs(polls));
    }

    /** A player opening (or a stream that ended) gets a few close polls before the slow cadence. */
    static void testCloseWatchEndsAfterIdlePolls() {
        int polls = 0;
        for (int i = 1; i < StreamWatch.IDLE_POLLS; i++) {
            polls = StreamWatch.idlePolls(polls, 0);
            eq(StreamWatch.STREAM_POLL_MS, StreamWatch.delayMs(polls));
        }
        polls = StreamWatch.idlePolls(polls, 0);
        check(!StreamWatch.watching(polls), "idle after the last close poll");
        eq(StreamWatch.IDLE_POLL_MS, StreamWatch.delayMs(polls));
    }

    /** A failed poll (engine stopped or busy) counts as idle, so it never keeps the close cadence. */
    static void testFailedPollsCountAsIdle() {
        int polls = 0;
        for (int i = 0; i < StreamWatch.IDLE_POLLS; i++) polls = StreamWatch.idlePolls(polls, -1);
        eq(StreamWatch.IDLE_POLL_MS, StreamWatch.delayMs(polls));
    }

    /** The idle cadence is slow enough for a TV left on for days, and closer while streaming. */
    static void testCadences() {
        check(StreamWatch.IDLE_POLL_MS >= 30_000, "idle poll at most twice a minute");
        check(StreamWatch.STREAM_POLL_MS < StreamWatch.IDLE_POLL_MS, "closer while streaming");
    }
}
