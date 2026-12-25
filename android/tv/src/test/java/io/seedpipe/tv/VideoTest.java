package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

final class VideoTest {
    private VideoTest() {}

    /** A 1 GB, 1000 s file that stopped as described. */
    private static Video video(long resumeMs, boolean estimated, long durationMs, long resumeOffset, boolean finished,
            boolean inProgress, boolean watched) {
        return new Video(2, "Show.S01E03.mkv", "Show/Show.S01E03.mkv", "video/x-matroska", 1_000_000_000L,
                resumeMs, estimated, durationMs, resumeOffset, 0, finished, inProgress, watched, null);
    }

    static void testAReportedTimeResumesThere() {
        Video video = video(300_000, false, 1_000_000, 250_000_000, false, true, false);
        check(video.resumable(), "resumable");
        eq(300_000, video.startMs());
        eq("5:00", video.resumeClock());
        eq(250_000_000, video.resumeBytes());
        eq("Stopped at 5:00 of 16:40", video.progress());
    }

    /** VLC reports no time: the estimate starts 10 s early, and buffers from there. */
    static void testAnEstimateStartsEarlier() {
        Video video = video(300_000, true, 1_000_000, 300_000_000, false, true, false);
        eq(290_000, video.startMs());
        eq("~5:00", video.resumeClock());
        eq(290_000_000, video.resumeBytes());
        eq(0, video(5_000, true, 1_000_000, 5_000_000, false, true, false).startMs());
    }

    /** A temporary torrent's stop is judged here, by the server's rule. */
    static void testAStopNearTheEndCountsAsTheEnd() {
        check(Video.nearEnd(950_000, 1_000_000), "95%");
        check(!Video.nearEnd(900_000, 1_000_000), "part-way");
        check(Video.nearEnd(541_000, 600_000), "the last minute");
        check(!Video.nearEnd(0, 1_000_000) && !Video.nearEnd(500, 0), "nothing reported");
    }

    /**
     * As the server buffers (Resume::byte_at): an offset not worth resuming by itself, a peek at
     * the start or a look at the index, is not where the reported time is.
     */
    static void testAnOffsetFromElsewhereIsNotTheTime() {
        eq(500_000_000, video(500_000, false, 1_000_000, 9_999_999, false, true, false).resumeBytes());
        eq(10_000_000, video(500_000, false, 1_000_000, 10_000_000, false, true, false).resumeBytes());
        eq(969_999_999, video(500_000, false, 1_000_000, 969_999_999, false, true, false).resumeBytes());
        eq(500_000_000, video(500_000, false, 1_000_000, 970_000_000, false, true, false).resumeBytes());
        // It is all there is without a duration, but never past the last byte.
        eq(5_000_000, video(500_000, false, -1, 5_000_000, false, true, false).resumeBytes());
        eq(999_999_999, video(500_000, false, -1, 1_000_000_000, false, true, false).resumeBytes());
        // From the start: nothing to skip to.
        eq(0, video(5_000, true, 1_000_000, 5_000_000, false, true, false).resumeBytes());
    }

    /** Forget and Mark as unwatched differ only for a file that stopped part-way. */
    static void testStoppedPartWay() {
        check(at(100, false, false).stopped() && at(100, false, true).stopped(), "part-way, and in a rewatch");
        check(!at(100, true, true).stopped(), "at the end");
        check(!at(0, false, true).stopped(), "watched, no mark");
    }

    static void testWithoutAnOffsetTheTimeIsScaled() {
        eq(500_000_000, video(500_000, false, 1_000_000, -1, false, true, false).resumeBytes());
        eq(0, video(500_000, false, -1, -1, false, true, false).resumeBytes());
    }

    /** What the listing says after a player reported where it stopped. */
    static void testEndedAfterAReportedStop() {
        // In the last 2% or minute: watched, and the server cleared the mark (no resume_at).
        check(at(0, false, true).ended(), "watched, no mark");
        // A little earlier the mark stays, as finished.
        check(at(100, true, true).ended(), "finished mark");
        // Stopped part-way, the first time and in a rewatch.
        check(!at(100, false, false).ended(), "part-way");
        check(!at(100, false, true).ended(), "part-way in a rewatch");
    }

    private static Video at(long resumeAt, boolean finished, boolean watched) {
        return new Video(0, "Film.mkv", "Film.mkv", "video/x-matroska", 1_000_000_000L, resumeAt > 0 ? 300_000 : -1,
                false, 1_000_000, -1, resumeAt, finished, !finished, watched, null);
    }

    static void testWatchedAndPartlyWatched() {
        Video finished = video(990_000, false, 1_000_000, 990_000_000, true, false, true);
        check(!finished.resumable(), "finished is not resumable");
        eq("Watched", finished.progress());
        eq("Stopped at 5:00 of 16:40  ·  Watched", video(300_000, false, 1_000_000, 1, false, true, true).progress());
        eq("Watched to about 40%", video(-1, false, -1, 400_000_000, false, true, false).progress());
        eq(null, video(-1, false, -1, 5_000_000, false, true, false).progress());
        eq(null, video(-1, false, -1, 400_000_000, false, false, false).progress());
    }
}
