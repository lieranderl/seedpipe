package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.util.List;

final class PlayerListsTest {
    private PlayerListsTest() {}

    /** A long list is cut to what a launch can carry, always around the file that starts. */
    static void testALongListKeepsTheFileThatStarts() {
        eq(0, PlayerLists.from(10, 9));
        eq(0, PlayerLists.from(PlayerLists.MAX, PlayerLists.MAX - 1));
        eq(0, PlayerLists.from(1000, 20));
        for (int start = 0; start < 1000; start++) {
            int from = PlayerLists.from(1000, start);
            check(from >= 0 && from <= start && start < from + PlayerLists.MAX, "file " + start + " from " + from);
            check(from + PlayerLists.MAX <= 1000, "a full list from " + from);
        }
    }

    static void testEachPlayersWordForTheEnd() {
        check(PlayerLists.toEnd("playback_completion"), "MX Player, Just Player");
        check(PlayerLists.toEnd("completion"), "DDD, Just+");
        for (String other : new String[]{null, "", "user", "cancelled", "error", "interval"}) {
            check(!PlayerLists.toEnd(other), "not the end: " + other);
        }
    }

    /** After a list in VLC: the file its marks say played last, not the one it started with. */
    static void testTheFilePlayedLast() {
        Video before = played(0, 90);
        Video first = played(1, 100);
        Video second = played(2, 160);
        Video unplayed = played(3, 0);
        int[] all = {0, 1, 2, 3, 4};
        eq(second, PlayerLists.lastPlayed(List.of(before, first, second, unplayed), all, 95));
        eq(second, PlayerLists.lastPlayed(List.of(second, first, before), all, 95));
        eq(null, PlayerLists.lastPlayed(List.of(before, unplayed), all, 95));
        eq(null, PlayerLists.lastPlayed(List.of(unplayed), all, 0));
        Video tie = played(4, 160);
        eq(tie, PlayerLists.lastPlayed(List.of(first, second, tie), all, 95));
        // Only a file VLC was given: another viewer may play the others meanwhile.
        eq(first, PlayerLists.lastPlayed(List.of(before, first, second, tie), new int[]{1, 3}, 95));
        eq(null, PlayerLists.lastPlayed(List.of(first, second), new int[]{}, 95));
    }

    /** The start of the next episode, loaded near the end of this one, is not a place to resume at. */
    static void testTheFileLoadedAhead() {
        Video first = played(1, 100);
        Video loaded = ahead(33_000, true, 60, 100);
        eq(loaded, PlayerLists.loadedAhead(List.of(first, loaded), 1, 95));
        eq(null, PlayerLists.loadedAhead(List.of(first, loaded), 2, 95));
        eq(null, PlayerLists.loadedAhead(List.of(first, played(3, 0), loaded), 1, 95));
        // A mark from before this launch, a time the player told, or too far in: watched.
        eq(null, PlayerLists.loadedAhead(List.of(first, loaded), 1, 101));
        eq(null, PlayerLists.loadedAhead(List.of(first, ahead(33_000, false, 60, 100)), 1, 95));
        eq(null, PlayerLists.loadedAhead(List.of(first, ahead(600_000, true, 60, 100)), 1, 95));
        // Without a duration there is only the offset.
        Video start = ahead(-1, false, 40, 100);
        eq(start, PlayerLists.loadedAhead(List.of(first, start), 1, 95));
        eq(null, PlayerLists.loadedAhead(List.of(first, ahead(-1, false, 60, 100)), 1, 95));
    }

    private static Video ahead(long resumeMs, boolean estimated, long offset, long at) {
        return new Video(2, "E02.mkv", "E02.mkv", "video/x-matroska", 1_000, resumeMs, estimated, -1, offset, at, false, true, false, null);
    }

    private static Video played(int index, long at) {
        String name = "E0" + index + ".mkv";
        return new Video(index, name, name, "video/x-matroska", 1_000, 1, false, 1_000, -1, at, false, true, false, null);
    }
}
