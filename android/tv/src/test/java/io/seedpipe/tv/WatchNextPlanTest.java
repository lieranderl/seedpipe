package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.util.ArrayList;
import java.util.List;

final class WatchNextPlanTest {
    private WatchNextPlanTest() {}

    private static WatchNextPlan.Row row(long id, String key, boolean browsable) {
        return new WatchNextPlan.Row(id, key, browsable);
    }

    static void testNewEntriesAreInsertedAndKnownOnesUpdated() {
        WatchNextPlan plan = WatchNextPlan.of(List.of("a:1", "b:0"), List.of(row(7, "b:0", true)));
        eq(List.of("a:1"), plan.inserts);
        eq(Long.valueOf(7), plan.updates.get("b:0"));
        check(plan.deletes.isEmpty(), "nothing to delete");
    }

    static void testFinishedFilesAndDuplicatesAreDeleted() {
        WatchNextPlan plan = WatchNextPlan.of(List.of("a:1"),
                List.of(row(1, "gone:0", true), row(2, "a:1", true), row(3, "a:1", true), row(4, null, true)));
        eq(List.of(1L, 3L, 4L), plan.deletes);
        eq(Long.valueOf(2), plan.updates.get("a:1"));
        check(plan.inserts.isEmpty(), "nothing to insert");
    }

    /** The viewer removed the card from the launcher: it must not come back while the file is there. */
    static void testARowTheViewerRemovedStaysRemoved() {
        WatchNextPlan plan = WatchNextPlan.of(List.of("a:1"), List.of(row(5, "a:1", false)));
        check(plan.inserts.isEmpty() && plan.updates.isEmpty() && plan.deletes.isEmpty(), "left alone");
        plan = WatchNextPlan.of(List.of(), List.of(row(5, "a:1", false)));
        eq(List.of(5L), plan.deletes);
    }

    static void testAtMostMaxRows() {
        List<String> keys = new ArrayList<>();
        for (int i = 0; i < WatchNextPlan.MAX + 5; i++) keys.add("h:" + i);
        WatchNextPlan plan = WatchNextPlan.of(keys, List.of(row(9, "h:" + (WatchNextPlan.MAX + 1), true)));
        eq(WatchNextPlan.MAX, plan.inserts.size());
        eq("h:0", plan.inserts.get(0));
        eq(List.of(9L), plan.deletes);
    }

    static void testSignatureChangesWithWhatTheRowShows() {
        WatchNextPlan.Entry first = new WatchNextPlan.Entry("ab", 2, "Show", "S01 E03", null, true, false, 1000, 60000, 5);
        WatchNextPlan.Entry moved = new WatchNextPlan.Entry("ab", 2, "Show", "S01 E03", null, true, false, 2000, 60000, 5);
        eq("ab:2", first.key);
        eq(WatchNextPlan.signature(List.of(first)), WatchNextPlan.signature(List.of(first)));
        check(!WatchNextPlan.signature(List.of(first)).equals(WatchNextPlan.signature(List.of(moved))), "position moved");
    }
}
