package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

final class EpisodesTest {
    private EpisodesTest() {}

    static void testWhichNamesTheFileOfAPack() {
        eq("S01 E03", Episodes.which("Show.S01E03.1080p.mkv", 10));
        eq("S1 E3", Episodes.which("show.s1.e3.mkv", 10));
        eq("Extras", Episodes.which("Extras.mkv", 3));
        eq(null, Episodes.which("Film.S01E03.mkv", 1));
    }

    static void testShortLabel() {
        eq("E02", Episodes.shortLabel("Show.S01E02.mkv", 4));
        eq("file 4", Episodes.shortLabel("Concert.mkv", 4));
    }

    /** A player shows the title only, so one episode carries its number. */
    static void testATitleForOneFileNumbersTheEpisode() {
        eq("Show · E02", Episodes.titled("Show", "Show.S01E02.mkv"));
        eq("Show · E03", Episodes.titled("Show", "Show 1x03.avi"));
        eq("Show S01E02", Episodes.titled("Show S01E02", "Show.S01E02.mkv"));
        eq("Film (2010)", Episodes.titled("Film (2010)", "Film.2010.1920x1080.mkv"));
    }

    /** Continue watching shows one card for the episodes of a torrent, but each of its films. */
    static void testAnEpisodeIsOfASeries() {
        check(Episodes.ofSeries("Show.S01E02.mkv", 8, false), "by its number");
        check(Episodes.ofSeries("Show - 02.mkv", 8, true), "by the category");
        check(!Episodes.ofSeries("Film 2.mkv", 3, false), "one of several films");
        check(!Episodes.ofSeries("Show.S01E02.mkv", 1, true), "the only file");
    }

    static void testSeasonAndEpisode() {
        eq("[2, 10]", Arrays.toString(Episodes.seasonEpisode("Season 2/Show.S02E10.mkv")));
        eq("[1, 3]", Arrays.toString(Episodes.seasonEpisode("Show 1x03.avi")));
        eq(null, Episodes.seasonEpisode("Film.1920x1080.mkv"));
        // A folder named like an episode does not number the file in it.
        eq(null, Episodes.seasonEpisode("S01E01-E10/Extras.mkv"));
    }

    static void testNaturalOrder() {
        check(Episodes.natural("Ep 2.mkv", "Ep 10.mkv") < 0, "2 before 10");
        check(Episodes.natural("ep 02.mkv", "EP 3.mkv") < 0, "case and zeros ignored");
        check(Episodes.natural("a", "a") == 0, "equal");
        check(Episodes.natural("a1", "a01") != 0, "total: different texts never tie");
        check(Episodes.natural("Part", "Part 2") < 0, "a prefix first");
    }

    /** Detail lists a pack in episode order, not the torrent's file order. */
    static void testEpisodeOrder() {
        List<String> files = new ArrayList<>(List.of(
                "Show/Season 2/Show.S02E01.mkv",
                "Show/Season 1/Show.S01E10.mkv",
                "Show/Extras/Making of.mkv",
                "Show/Season 1/Show.S01E02.mkv",
                "Show/Season 1/Show.S01E01.mkv"));
        files.sort(Episodes.ORDER);
        eq(List.of(
                "Show/Season 1/Show.S01E01.mkv",
                "Show/Season 1/Show.S01E02.mkv",
                "Show/Season 1/Show.S01E10.mkv",
                "Show/Season 2/Show.S02E01.mkv",
                "Show/Extras/Making of.mkv"), files);
        List<String> plain = new ArrayList<>(List.of("Lecture 10.mp4", "Lecture 9.mp4", "Lecture 1.mp4"));
        plain.sort(Episodes.ORDER);
        eq(List.of("Lecture 1.mp4", "Lecture 9.mp4", "Lecture 10.mp4"), plain);
    }
}
