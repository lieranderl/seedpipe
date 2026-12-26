package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class RestartedTest {
    private RestartedTest() {}

    static void testTheOldEngineStillAnswering() {
        eq(false, Restarted.is(3_000, 250, 3_250));
        eq(false, Restarted.is(3_000, 250, 3_900));
        // The other device's clock runs slightly slower.
        eq(false, Restarted.is(86_400_000, 60_000, 86_459_990));
    }

    static void testANewEngine() {
        eq(true, Restarted.is(86_400_000, 2_000, 300));
        eq(true, Restarted.is(3_000, 2_000, 300));
    }

    /** The first answer came late, when the new engine was up for longer than the old one had been. */
    static void testANewEngineUpForLongerThanTheOldOneWas() {
        eq(true, Restarted.is(3_000, 6_000, 4_000));
    }
}
