package io.seedpipe.tv;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Where playback of a torrent starts when no file is named, and what follows it: the file stopped
 * part-way last, else the one after the last file watched, else the first episode or the film. The
 * server's Rust has the same rule for the CLI and the web console
 * (crates/httpd/src/start_file.rs); crates/httpd/testdata/start_file.txt holds the cases both must
 * pass. Plain Java, so the JVM tests cover it.
 */
final class StartFile {
    /** Words that name a sample or an extra, as whole words of a name in lower case. */
    private static final Pattern EXTRA = Pattern.compile(" (samples?|trailers?|teasers?|extras?|bonus|featurettes?"
            + "|special features|behind the scenes|making of|deleted scenes|ncop|nced|трейлеры?|сэмпл|семпл|бонусы?"
            + "|доп материалы|дополнительные материалы|вырезанные сцены) ");
    private static final Pattern NOT_LETTERS = Pattern.compile("[^\\p{L}]+");
    private static final Pattern NUMBER = Pattern.compile("[0-9]+");
    /** The parts of one title of a DVD: VTS_01_1.VOB, VTS_01_2.VOB. */
    private static final Pattern DVD_PART = Pattern.compile("(vts_[0-9]+)_[1-9]\\.vob$");

    private final List<Video> files;
    /** Each path in lower case. */
    private final String[] paths;
    /** {season, episode} of each file, or null. */
    private final int[][] episodes;
    /** Where the number of a file of a series starts in its path, or -1 ({@link #findSeries}). */
    private final int[] series;
    /** Whether the folder of each file is numbered the same way among the folders beside it. */
    private final boolean[] folders;
    /** The positions of the files the torrent is about ({@link #findMain}). */
    private final List<Integer> main;

    private StartFile(List<Video> ordered) {
        files = ordered;
        paths = new String[ordered.size()];
        episodes = new int[ordered.size()][];
        for (int i = 0; i < paths.length; i++) {
            paths[i] = ordered.get(i).path.toLowerCase(Locale.ROOT);
            episodes[i] = Episodes.seasonEpisode(ordered.get(i).path);
        }
        series = new int[paths.length];
        folders = new boolean[paths.length];
        findSeries();
        main = findMain();
    }

    /** The position in {@code ordered} of the file stopped part-way last, the later one of a tie; or -1. */
    static int stopped(List<Video> ordered) {
        int last = -1;
        for (int i = 0; i < ordered.size(); i++) {
            Video file = ordered.get(i);
            if (file.stopped() && (last < 0 || file.resumeAt >= ordered.get(last).resumeAt)) last = i;
        }
        return last;
    }

    /**
     * In {@code ordered} (episode order), the position of the file after the last one watched to
     * the end, or -1 when none is watched or the last one is. Samples and extras neither count nor
     * come next.
     */
    static int nextUp(List<Video> ordered) {
        int next = -1;
        boolean after = false;
        for (int i : new StartFile(ordered).main) {
            if (after) next = i;
            after = ordered.get(i).watched || ordered.get(i).finished;
            if (after) next = -1;
        }
        return next;
    }

    /**
     * What Play all plays, {@code start} among it: the files of {@code ordered} without samples,
     * extras and separate sound tracks, or all of them when that leaves fewer than two (a film with
     * extras). From an extra on, also the extras up to the next episode.
     */
    static List<Video> queue(List<Video> ordered, Video start) {
        List<Integer> main = new StartFile(ordered).main;
        var queue = new ArrayList<Video>();
        int next = 0;
        boolean extras = main.size() < 2;
        for (int i = 0; i < ordered.size(); i++) {
            boolean in = next < main.size() && main.get(next) == i;
            if (in) next++;
            if (main.size() > 1) extras = !in && (extras || ordered.get(i) == start);
            if (in || extras) queue.add(ordered.get(i));
        }
        return queue;
    }

    /** The file Play all goes on to after {@code current}, or null after the last. */
    static Video next(List<Video> ordered, Video current) {
        List<Video> queue = queue(ordered, current);
        int next = queue.indexOf(current) + 1;
        return next > 0 && next < queue.size() ? queue.get(next) : null;
    }

    /** The file to offer after {@code current}: as {@link #next}, but after an episode only an episode. */
    static Video upNext(List<Video> ordered, Video current) {
        Video next = next(ordered, current);
        List<Integer> main = new StartFile(ordered).main;
        return next == null || main.contains(ordered.indexOf(next)) || !main.contains(ordered.indexOf(current)) ? next : null;
    }

    /**
     * What a player gets as a list when a link plays {@code start}: the files of {@code ordered}
     * without samples, extras and separate sound tracks. Null when that is no list, or
     * {@code start} is not in it.
     */
    static List<Video> list(List<Video> ordered, Video start) {
        var list = new ArrayList<Video>();
        for (int i : new StartFile(ordered).main) list.add(ordered.get(i));
        return list.size() > 1 && list.contains(start) ? list : null;
    }

    /**
     * Whether {@code video} is an episode with others to go on to, so that playing it brings them
     * all: the torrent's category says series ({@code category}), or its name and another file's
     * number an episode. Not several films, an album, or a sample or extra of a series.
     */
    static boolean series(List<Video> ordered, Video video, boolean category) {
        List<Video> list = list(ordered, video);
        return list != null && (category || (Episodes.seasonEpisode(video.path) != null
                && list.stream().filter(file -> Episodes.seasonEpisode(file.path) != null).count() > 1));
    }

    /**
     * Whether there is a choice of what to play: more than one file besides samples, extras and
     * separate sound tracks. The film of a disc is one, though a DVD splits it into parts and a
     * Blu-ray keeps menus and short clips beside it (here, files under half the largest).
     */
    static boolean several(List<Video> ordered) {
        StartFile all = new StartFile(ordered);
        long largest = 0;
        for (int i : all.main) largest = Math.max(largest, ordered.get(i).bytes);
        var titles = new HashSet<String>();
        for (int i : all.main) {
            boolean clip = all.paths[i].contains("bdmv/stream/") && ordered.get(i).bytes < largest / 2;
            if (!clip) titles.add(DVD_PART.matcher(all.paths[i]).replaceFirst("$1"));
        }
        return titles.size() > 1;
    }

    /**
     * The files of {@code ordered} to choose from: without the separate sound tracks, which would
     * stand between the episodes, unless playback would start with one ({@code start}) or there is
     * no video.
     */
    static List<Video> choices(List<Video> ordered, Video start) {
        StartFile all = new StartFile(ordered);
        var choices = new ArrayList<Video>();
        for (int i = 0; i < ordered.size(); i++) {
            if (!all.isTrack(i) || ordered.get(i) == start) choices.add(ordered.get(i));
        }
        return ordered.stream().anyMatch(Video::isVideo) ? choices : ordered;
    }

    /**
     * In {@code ordered}, the position of the file to start with: the first numbered episode
     * (S01E01); else the film, a video over twice the size of every other, unless it is one of a
     * series or beside one; else the first file. Samples and extras are passed over. -1 only
     * without files.
     */
    static int first(List<Video> ordered) {
        return new StartFile(ordered).first();
    }

    private int first() {
        if (main.isEmpty()) return -1;
        int largest = main.get(0);
        for (int i : main) {
            if (episodes[i] != null) return i;
            if (files.get(i).bytes >= files.get(largest).bytes) largest = i;
        }
        String home = folder(files.get(largest).path);
        for (int i : main) {
            // Extras lie deeper than the film, so a series there says nothing, unless its folders
            // count up too ("Season 1", "Season 2").
            String own = folder(files.get(i).path);
            boolean extras = own.length() > home.length() && own.startsWith(home) && !folders[i];
            boolean beside = series[i] >= 0 && !extras;
            boolean small = i == largest || files.get(i).bytes < files.get(largest).bytes / 2;
            if (!files.get(i).isVideo() || beside || !small) return main.get(0);
        }
        return largest;
    }

    /**
     * The positions of the files a torrent is about, in order. Beside videos, these are not:
     * separate sound tracks (.mka, .ac3, .dts); other audio, when the videos are over four times
     * its size (a film's soundtrack), unless some of it was played to the end and no video was (an
     * album with a DVD); the menus of a DVD; season 0 beside other seasons; and videos named as a
     * sample or an extra. By name and not by size: a lecture, or a season in lower quality, can be
     * a fraction of another file. All files when none is left.
     */
    private List<Integer> findMain() {
        long audio = 0;
        long video = 0;
        boolean videos = false;
        boolean seasons = false;
        boolean watched = false;
        boolean listened = false;
        var all = new ArrayList<Integer>();
        for (Video file : files) {
            int i = all.size();
            all.add(i);
            boolean seen = file.watched || file.finished;
            if (file.isVideo()) {
                videos = true;
                video += file.bytes;
                watched |= seen;
                seasons |= episodes[i] != null && episodes[i][0] > 0;
            } else if (!isTrack(i)) {
                audio += file.bytes;
                listened |= seen;
            }
        }
        if (!videos) return all;
        boolean album = audio > video / 4 || (listened && !watched);
        var kept = new ArrayList<Integer>();
        for (int i : all) {
            if (files.get(i).isVideo() ? !isExtra(i, seasons) : album && !isTrack(i)) kept.add(i);
        }
        return kept.isEmpty() ? all : kept;
    }

    private boolean isExtra(int i, boolean seasons) {
        if (isMenu(i) || (seasons && episodes[i] != null && episodes[i][0] == 0)) return true;
        if (!namedExtra(i)) return false;
        if (episodes[i] == null) return true;
        // A show's own name may have such a word ("Trailer Park Boys"): a numbered episode is a
        // sample only beside the larger real one.
        for (int j = 0; j < paths.length; j++) {
            if (files.get(j).bytes > files.get(i).bytes && Arrays.equals(episodes[j], episodes[i])) return true;
        }
        return false;
    }

    /**
     * Whether a folder or file {@code i} is named as a sample or an extra. Words after a number that
     * tells it from its neighbours are a title: "07 - Bonus exercises" and "Lecture 2 - Sample
     * Spaces" are part of a course. The whole name of an episode counts ("S01E01-Sample"):
     * {@link #isExtra} drops it only beside the larger real one.
     */
    private boolean namedExtra(int i) {
        String path = paths[i];
        int name = folder(path).length();
        if (named(path.substring(name, series[i] >= 0 && episodes[i] == null ? series[i] : path.length()))) return true;
        for (String part : path.substring(0, name).split("/")) {
            // "Section 2 Bonus", but not "The Film 1999 Extras".
            int end = part.length();
            Matcher number = NUMBER.matcher(part);
            while (end == part.length() && number.find()) if (number.end() - number.start() <= 3) end = number.start();
            if (named(part.substring(0, end))) return true;
        }
        return false;
    }

    private static boolean named(String text) {
        return EXTRA.matcher((" " + NOT_LETTERS.matcher(text).replaceAll(" ") + " ").replace("  ", " ")).find();
    }

    /**
     * For each file that is one of a series, as lectures, parts and episodes without a season are,
     * where its number starts in its path: another file in its folder has the same text before a
     * different number. Or the start of its name, for the only file of a numbered folder, when its
     * name starts with a number. Else -1.
     */
    private void findSeries() {
        Map<String, Integer> names = new HashMap<>();
        Map<String, Integer> parents = new HashMap<>();
        for (String path : paths) {
            note(names, path);
            note(parents, parent(path));
        }
        for (int i = 0; i < paths.length; i++) {
            series[i] = number(names, paths[i]);
            folders[i] = number(parents, parent(paths[i])) >= 0;
            int name = folder(paths[i]).length();
            Matcher first = NUMBER.matcher(paths[i]).region(name, paths[i].length());
            if (series[i] < 0 && folders[i] && first.lookingAt() && first.end() - name <= 3) series[i] = name;
        }
    }

    /** Keeps, by the text before each number, the first number seen there, or -1 once another one was. */
    private static void note(Map<String, Integer> seen, String path) {
        for (int[] run : runs(path)) {
            seen.merge(path.substring(0, run[0]), run[1], (first, other) -> first.equals(other) ? first : -1);
        }
    }

    private static int number(Map<String, Integer> seen, String path) {
        for (int[] run : runs(path)) if (seen.get(path.substring(0, run[0])) == -1) return run[0];
        return -1;
    }

    /** The folder of a path, without its last '/'; empty at the top. */
    private static String parent(String path) {
        return path.substring(0, Math.max(0, path.lastIndexOf('/')));
    }

    /** A menu of a DVD, beside its film: VIDEO_TS.VOB, VTS_01_0.VOB. */
    private boolean isMenu(int i) {
        String name = paths[i].substring(folder(paths[i]).length());
        return name.equals("video_ts.vob") || (name.startsWith("vts_") && name.endsWith("_0.vob"));
    }

    /**
     * {start, value} of the numbers in the last part of {@code path} that may number it: up to four
     * digits, no resolution ("1080p"), among the first four (hashes and codecs at the end say nothing).
     */
    private static List<int[]> runs(String path) {
        var out = new ArrayList<int[]>();
        Matcher number = NUMBER.matcher(path);
        int from = folder(path).length();
        for (int n = 0; n < 4 && number.find(from); n++) {
            from = number.end();
            if (from - number.start() <= 4 && !path.startsWith("p", from)) {
                out.add(new int[]{number.start(), Integer.parseInt(number.group())});
            }
        }
        return out;
    }

    /** The folder part of a path, with its last '/'; empty at the top. */
    private static String folder(String path) {
        return path.substring(0, path.lastIndexOf('/') + 1);
    }

    /** A separate sound track of a video beside it, as dubs come. */
    private boolean isTrack(int i) {
        return paths[i].endsWith(".mka") || paths[i].endsWith(".ac3") || paths[i].endsWith(".dts");
    }
}
