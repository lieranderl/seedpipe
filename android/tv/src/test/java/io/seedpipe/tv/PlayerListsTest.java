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
        eq(second, PlayerLists.lastPlayed(List.of(before, first, second, unplayed), 95));
        eq(second, PlayerLists.lastPlayed(List.of(second, first, before), 95));
        eq(null, PlayerLists.lastPlayed(List.of(before, unplayed), 95));
        eq(null, PlayerLists.lastPlayed(List.of(unplayed), 0));
        Video tie = played(4, 160);
        eq(tie, PlayerLists.lastPlayed(List.of(first, second, tie), 95));
    }

    private static Video played(int index, long at) {
        String name = "E0" + index + ".mkv";
        return new Video(index, name, name, "video/x-matroska", 1_000, 1, false, 1_000, -1, at, false, true, false, null);
    }
}
