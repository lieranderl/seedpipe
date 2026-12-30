package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

final class StartFileTest {
    private StartFileTest() {}

    /** Where a torrent starts: the cases the server's rule passes too (crates/httpd/src/start_file.rs). */
    static void testStartFileCasesSharedWithTheServer() throws IOException {
        int cases = 0;
        int lists = 0;
        String name = "";
        Video start = null;
        List<Video> files = new ArrayList<>();
        for (String line : Files.readAllLines(Path.of(System.getProperty("start_file_cases")))) {
            if (line.isEmpty() || line.startsWith("#")) continue;
            int space = line.indexOf(' ');
            String word = line.substring(0, space);
            String rest = line.substring(space + 1);
            switch (word) {
                case "case" -> {
                    name = rest;
                    files.clear();
                }
                case "next", "first" -> {
                    files.sort((a, b) -> Episodes.compare(a.path, b.path));
                    int next = StartFile.nextUp(files);
                    int at = next >= 0 ? next : StartFile.first(files);
                    start = files.get(at);
                    eq(name + ": " + line, name + ": " + (next >= 0 ? "next " : "first ") + start.path);
                    cases++;
                }
                case "from" -> {
                    files.sort((a, b) -> Episodes.compare(a.path, b.path));
                    for (Video video : files) if (video.path.equals(rest)) start = video;
                    eq(name + ": " + rest, name + ": " + start.path);
                }
                case "then" -> {
                    List<Video> list = StartFile.queue(files, start);
                    var after = new ArrayList<String>();
                    for (Video video : list.subList(list.indexOf(start) + 1, list.size())) after.add(video.path);
                    eq(name + ": " + rest, name + ": " + String.join(" | ", after));
                    lists++;
                }
                default -> {
                    boolean watched = rest.startsWith("*");
                    String path = watched ? rest.substring(1) : rest;
                    String type = path.endsWith(".dts") ? "audio/vnd.dts"
                            : MediaTypes.byExtension(MediaTypes.extension(path), true);
                    files.add(new Video(files.size(), path, path, type != null ? type : "video/mp4",
                            Long.parseLong(word) * 1_000_000, -1, false, -1, -1, 0, false, false, watched, null));
                }
            }
        }
        check(cases > 20, cases + " cases read");
        check(lists > 10, lists + " lists read");
        eq(-1, StartFile.nextUp(List.of()));
        eq(-1, StartFile.first(List.of()));
    }

    /** A mark at the end counts as watched, like the watched flag. */
    static void testAFinishedMarkCountsAsWatched() {
        Video finished = new Video(0, "E01.mkv", "E01.mkv", "video/x-matroska", 1_000, 990_000, false, 1_000_000, -1, 10,
                true, false, false, null);
        Video fresh = new Video(1, "E02.mkv", "E02.mkv", "video/x-matroska", 1_000, -1, false, -1, -1, 0, false, true,
                false, null);
        eq(1, StartFile.nextUp(List.of(finished, fresh)));
        eq(-1, StartFile.nextUp(List.of(fresh, finished)));
    }

    /** A link's list: every episode, not the sample or the sound track; none for a film alone. */
    static void testAListLeavesOutSamplesAndTracks() {
        Video one = file(0, "Show/Show.S01E01.mkv", 900);
        Video two = file(1, "Show/Show.S01E02.mkv", 900);
        Video sample = file(2, "Show/Sample/sample.mkv", 20);
        Video track = file(3, "Show/Sound/Show.S01E01.mka", 90);
        eq(List.of(one, two), StartFile.list(List.of(one, two, sample, track), one));
        eq(List.of(one, two), StartFile.list(List.of(one, two, sample, track), two));
        eq(null, StartFile.list(List.of(one, two, sample), sample));
        eq(null, StartFile.list(List.of(one, sample), one));
        eq(null, StartFile.list(List.of(one), one));
    }

    /** The main button and Continue watching bring the others only for an episode of a series. */
    static void testAnEpisodeBringsItsSeries() {
        Video one = file(0, "Show/Show.S01E01.mkv", 900);
        Video two = file(1, "Show/Show.S02E01.mkv", 900);
        Video sample = file(2, "Show/Sample/sample.mkv", 20);
        check(StartFile.series(List.of(one, two, sample), two, false), "numbered episodes");
        check(!StartFile.series(List.of(one, two, sample), sample, true), "the sample of a series");
        check(!StartFile.series(List.of(one, sample), one, true), "one episode and its sample");
        Video plain = file(3, "Show - 01.mkv", 900);
        Video next = file(4, "Show - 02.mkv", 900);
        check(StartFile.series(List.of(plain, next), plain, true), "without a season, in the category Series");
        check(!StartFile.series(List.of(plain, next), plain, false), "without a season or the category");
        check(!StartFile.series(List.of(one, next), one, false), "one numbered episode beside another file");
        check(!StartFile.series(List.of(file(5, "Film.mkv", 9000), file(6, "Film 2.mkv", 8000)),
                file(5, "Film.mkv", 9000), false), "two films");
    }

    /** Play on a link asks which file only where there is a choice: not for a film and its extras. */
    static void testAChoiceNeedsSeveralFilesToPlay() {
        Video one = file(0, "Show/Show.S01E01.mkv", 900);
        Video two = file(1, "Show/Show.S01E02.mkv", 900);
        Video sample = file(2, "Show/Sample/sample.mkv", 20);
        Video track = file(3, "Show/Sound/Show.S01E01.mka", 90);
        check(StartFile.several(List.of(one, two)), "two episodes");
        check(StartFile.several(List.of(one, two, sample, track)), "two episodes, a sample and a sound track");
        check(!StartFile.several(List.of(one)), "one episode");
        check(!StartFile.several(List.of(one, sample, track)), "one episode, its sample and sound track");
        check(!StartFile.several(List.of()), "nothing to play");
        // Two films in one torrent, though Play alone would take the larger.
        Video film = file(4, "Film.mkv", 9000);
        Video other = file(5, "Another film.mkv", 2000);
        check(StartFile.several(List.of(film, other)), "two films");
        check(!StartFile.several(List.of(film, file(6, "Extras/Interview.mkv", 200))), "a film and an extra");
    }

    /** The film of a disc is one choice, however many files it has; its episodes are several. */
    static void testADiscWithOneFilmIsNoChoice() {
        Video menu = file(0, "Film/VIDEO_TS/VIDEO_TS.VOB", 1);
        Video part = file(1, "Film/VIDEO_TS/VTS_01_1.VOB", 1024);
        Video rest = file(2, "Film/VIDEO_TS/VTS_01_2.VOB", 700);
        check(!StartFile.several(List.of(menu, part, rest)), "the parts of a DVD's film");
        check(StartFile.several(List.of(menu, part, rest, file(3, "Film/VIDEO_TS/VTS_02_1.VOB", 900))), "two titles");
        Video film = file(4, "Film/BDMV/STREAM/00001.m2ts", 25_000);
        Video clip = file(5, "Film/BDMV/STREAM/00002.m2ts", 30);
        check(!StartFile.several(List.of(film, clip)), "a Blu-ray's film and a clip");
        check(StartFile.several(List.of(film, clip, file(6, "Film/BDMV/STREAM/00003.m2ts", 24_000))), "two episodes");
        check(StartFile.several(List.of(file(7, "Film CD1.avi", 700), file(8, "Film CD2.avi", 700))), "two CDs");
    }

    /** The list to choose from leaves out separate sound tracks, but keeps what playback would start with. */
    static void testAChoiceLeavesOutSoundTracks() {
        Video sample = file(0, "Show/Sample/sample.mkv", 20);
        Video one = file(1, "Show/Show.S01E01.mkv", 900);
        Video dub = file(2, "Show/Dub/Show.S01E01.mka", 90);
        Video two = file(3, "Show/Show.S01E02.mkv", 900);
        List<Video> all = List.of(sample, one, dub, two);
        eq(List.of(sample, one, two), StartFile.choices(all, one));
        eq(all, StartFile.choices(all, dub));
        eq(List.of(dub), StartFile.choices(List.of(dub), dub));
    }

    /** Play all's list keeps the episodes before the one that starts, for the player's own Back. */
    static void testAQueueHoldsTheEpisodesAroundTheStart() {
        Video interview = file(0, "Extras/Interview.mkv", 50);
        Video outtakes = file(1, "Extras/Outtakes.mkv", 50);
        Video one = file(2, "Show - 01.mkv", 900);
        Video two = file(3, "Show - 02.mkv", 900);
        Video trailer = file(4, "Trailer.mkv", 20);
        List<Video> all = List.of(interview, outtakes, one, two, trailer);
        eq(List.of(one, two), StartFile.queue(all, one));
        eq(List.of(one, two), StartFile.queue(all, two));
        eq(List.of(interview, outtakes, one, two), StartFile.queue(all, interview));
        eq(List.of(outtakes, one, two), StartFile.queue(all, outtakes));
        eq(List.of(one, two, trailer), StartFile.queue(all, trailer));
        // A film: with its extras, as nothing else would follow it.
        eq(List.of(interview, one, trailer), StartFile.queue(List.of(interview, one, trailer), one));
        // The next one, for Up next and players that take one file.
        eq(two, StartFile.next(all, one));
        eq(null, StartFile.next(all, two));
        eq(outtakes, StartFile.next(all, interview));
        eq(one, StartFile.next(all, outtakes));
        eq(null, StartFile.next(all, trailer));
        eq(null, StartFile.next(List.of(one), one));
    }

    /** After an episode, Up next never offers a sample or an extra, also when no other episode is left. */
    static void testUpNextIsAnEpisode() {
        Video interview = file(0, "Extras/Interview.mkv", 50);
        Video outtakes = file(1, "Extras/Outtakes.mkv", 50);
        Video one = file(2, "Show.S01E01.mkv", 900);
        Video sample = file(3, "Show.S01E01-sample.mkv", 20);
        Video two = file(4, "Show.S01E02.mkv", 900);
        List<Video> all = List.of(interview, outtakes, one, sample, two);
        eq(two, StartFile.upNext(all, one));
        eq(null, StartFile.upNext(all, two));
        // From an extra or a special it goes on as Play all does.
        eq(outtakes, StartFile.upNext(all, interview));
        eq(one, StartFile.upNext(all, outtakes));
        eq(null, StartFile.upNext(List.of(one, sample), one));
        eq(sample, StartFile.next(List.of(one, sample), one));
        Video special = file(5, "Season 0/Show.S00E01.mkv", 900);
        Video last = file(6, "Season 0/Show.S00E02.mkv", 900);
        eq(last, StartFile.upNext(List.of(special, last, one, two), special));
        eq(one, StartFile.upNext(List.of(special, last, one, two), last));
    }

    /** Play goes on with the file stopped part-way last, also when no time is known for it. */
    static void testTheFileStoppedLast() {
        Video timed = stopped(0, 300_000, 100, true);
        Video untimed = stopped(1, -1, 200, true);
        Video peeked = stopped(2, -1, 300, false);
        Video unplayed = file(3, "E3.mkv", 900);
        eq(1, StartFile.stopped(List.of(timed, untimed, peeked, unplayed)));
        eq(0, StartFile.stopped(List.of(timed, peeked, unplayed)));
        eq(-1, StartFile.stopped(List.of(peeked, unplayed)));
        eq(-1, StartFile.stopped(List.of()));
        // Marks moved together from another release have one time: the later episode.
        Video tie = stopped(4, 300_000, 200, true);
        eq(1, StartFile.stopped(List.of(untimed, tie)));
        eq(1, StartFile.stopped(List.of(tie, untimed)));
    }

    private static Video stopped(int index, long resumeMs, long at, boolean inProgress) {
        String name = "E" + index + ".mkv";
        return new Video(index, name, name, "video/x-matroska", 1_000_000_000L, resumeMs, false, -1, 400_000_000, at, false,
                inProgress, false, null);
    }

    private static Video file(int index, String path, long megabytes) {
        String type = MediaTypes.byExtension(MediaTypes.extension(path), true);
        return new Video(index, path.substring(path.lastIndexOf('/') + 1), path, type, megabytes * 1_000_000,
                -1, false, -1, -1, 0, false, false, false, null);
    }
}
