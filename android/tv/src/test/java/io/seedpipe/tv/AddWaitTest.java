package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class AddWaitTest {
    private AddWaitTest() {}

    static void testWaitsWhileTheServerSearches() {
        AddWait wait = new AddWait(1_000);
        for (int step = 1; step <= 12; step++) eq(true, wait.goesOn(503, true, 1_000 + step * 5_000));
        eq(60, wait.seconds(61_400));
        // Nobody sent the metadata: the server's own answer, which the viewer sees.
        eq(false, wait.goesOn(504, false, 61_500));
        eq(false, wait.goesOn(409, false, 61_500));
        eq(false, wait.goesOn(400, false, 61_500));
    }

    static void testAsksOnceMoreAfterTheSearchEnded() {
        AddWait wait = new AddWait(0);
        eq(true, wait.goesOn(503, true, 5_000));
        eq(true, wait.goesOn(503, false, 10_000));
        eq(false, wait.goesOn(503, false, 10_010));
        // An older server never says that it searches.
        AddWait old = new AddWait(0);
        eq(true, old.goesOn(503, false, 20_000));
        eq(false, old.goesOn(503, false, 40_000));
    }

    static void testASearchThatStartsOverEnds() {
        AddWait wait = new AddWait(0);
        eq(true, wait.goesOn(503, true, 180_000));
        eq(false, wait.goesOn(503, true, 180_001));
    }
}
