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
                case "then" -> {
                    List<Video> list = StartFile.list(files, start);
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

    private static Video file(int index, String path, long megabytes) {
        String type = MediaTypes.byExtension(MediaTypes.extension(path), true);
        return new Video(index, path.substring(path.lastIndexOf('/') + 1), path, type, megabytes * 1_000_000,
                -1, false, -1, -1, 0, false, false, false, null);
    }
}
