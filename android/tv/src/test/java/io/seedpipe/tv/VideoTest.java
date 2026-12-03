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

    static void testWithoutAnOffsetTheTimeIsScaled() {
        eq(500_000_000, video(500_000, false, 1_000_000, -1, false, true, false).resumeBytes());
        eq(0, video(500_000, false, -1, -1, false, true, false).resumeBytes());
    }

    /** Detail's Play next: the file after the last one watched to the end, in episode order. */
    static void testNextUpFollowsTheLastWatched() {
        Video watched = video(-1, false, -1, -1, false, false, true);
        Video finished = video(990_000, false, 1_000_000, -1, true, false, false);
        Video fresh = video(-1, false, -1, -1, false, true, false);
        eq(2, Video.nextUp(java.util.List.of(watched, finished, fresh, fresh)));
        eq(2, Video.nextUp(java.util.List.of(fresh, watched, fresh)));
        eq(-1, Video.nextUp(java.util.List.of(fresh, fresh)));
        eq(-1, Video.nextUp(java.util.List.of(fresh, watched)));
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
