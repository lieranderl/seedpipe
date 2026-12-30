package io.seedpipe.tv;

import java.util.Comparator;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Episodes among a torrent's files: "S01E03" (and, for order, "1x03") numbering and natural order
 * ("E2" before "E10", "Season 2/" after "Season 1/"). Plain Java, so the JVM tests cover it.
 */
final class Episodes {
    /** "S01E03", also "S01.E03" and "S01 E03": season and episode as written. */
    private static final Pattern SXE = Pattern.compile("(?i)S(\\d{1,2})[ ._-]?E(\\d{1,3})");
    /** "1x03", not part of a longer number (so "1920x1080" is no episode). */
    private static final Pattern NXN = Pattern.compile("(?i)(?<![0-9])(\\d{1,2})x(\\d{2,3})(?![0-9])");

    /**
     * Episode order of paths ("Season 1/Show.S01E02.mkv"): files numbered in their name by season
     * and episode first, then the others; ties and the others in natural order of the whole path.
     */
    static final Comparator<String> ORDER = Episodes::compare;

    private Episodes() {}

    /** Which file of a pack: "S01 E03" when its name says, else the name without its extension; null for a single-file torrent. */
    static String which(String fileName, int torrentFiles) {
        if (torrentFiles <= 1) return null;
        Matcher match = SXE.matcher(fileName);
        if (match.find()) return "S" + match.group(1) + " E" + match.group(2);
        int dot = fileName.lastIndexOf('.');
        return dot > 0 ? fileName.substring(0, dot) : fileName;
    }

    /** A short name for a button: "E02" when the name numbers it, else "file N" by its {@code position} (from 1). */
    static String shortLabel(String fileName, int position) {
        Matcher match = SXE.matcher(fileName);
        return match.find() ? "E" + match.group(2) : I18n.f("file %d", position);
    }

    /** Whether a file of a torrent of {@code torrentFiles} is an episode: by its name, or by the torrent's {@code category}. */
    static boolean ofSeries(String fileName, int torrentFiles, boolean category) {
        return torrentFiles > 1 && (category || seasonEpisode(fileName) != null);
    }

    /** {@code title} for one file in a player: with "E02" when the file's name numbers it and the title does not. */
    static String titled(String title, String fileName) {
        if (title == null || seasonEpisode(title) != null) return title;
        Matcher match = SXE.matcher(fileName);
        if (!match.find()) {
            match = NXN.matcher(fileName);
            if (!match.find()) return title;
        }
        return title + " · E" + match.group(2);
    }

    /** {season, episode} from the file name part of {@code path}, or null when it has none. */
    static int[] seasonEpisode(String path) {
        String name = path.substring(path.lastIndexOf('/') + 1);
        Matcher match = SXE.matcher(name);
        if (!match.find()) {
            match = NXN.matcher(name);
            if (!match.find()) return null;
        }
        return new int[]{Integer.parseInt(match.group(1)), Integer.parseInt(match.group(2))};
    }

    /** {@link #ORDER}. */
    static int compare(String a, String b) {
        int[] x = seasonEpisode(a);
        int[] y = seasonEpisode(b);
        if ((x == null) != (y == null)) return x != null ? -1 : 1;
        if (x != null) {
            int order = Integer.compare(x[0], y[0]);
            if (order == 0) order = Integer.compare(x[1], y[1]);
            if (order != 0) return order;
        }
        return natural(a, b);
    }

    /**
     * Natural order: runs of digits compare by value ("2" before "10", "007" as "7"), other
     * characters without case; equal texts fall back to the plain order, so it is total.
     */
    static int natural(String a, String b) {
        int i = 0;
        int j = 0;
        while (i < a.length() && j < b.length()) {
            char ca = a.charAt(i);
            char cb = b.charAt(j);
            if (digit(ca) && digit(cb)) {
                int startA = i;
                int startB = j;
                while (i < a.length() && digit(a.charAt(i))) i++;
                while (j < b.length() && digit(b.charAt(j))) j++;
                // Leading zeros skipped (one digit kept), the longer run is the larger number.
                while (startA < i - 1 && a.charAt(startA) == '0') startA++;
                while (startB < j - 1 && b.charAt(startB) == '0') startB++;
                int order = Integer.compare(i - startA, j - startB);
                if (order == 0) order = a.substring(startA, i).compareTo(b.substring(startB, j));
                if (order != 0) return order;
            } else {
                int order = Character.compare(Character.toLowerCase(ca), Character.toLowerCase(cb));
                if (order != 0) return order;
                i++;
                j++;
            }
        }
        int order = Integer.compare(a.length() - i, b.length() - j);
        return order != 0 ? order : a.compareTo(b);
    }

    private static boolean digit(char c) {
        return c >= '0' && c <= '9';
    }
}
