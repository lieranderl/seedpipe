package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class LinkModeTest {
    private LinkModeTest() {}

    static void testOnlySaveNeedsTheDetails() {
        eq(false, LinkMode.ASK.skipsQuestion(false));
        eq(false, LinkMode.ASK.skipsQuestion(true));
        eq(true, LinkMode.PLAY.skipsQuestion(false));
        eq(true, LinkMode.PLAY.skipsQuestion(true));
        eq(false, LinkMode.SAVE.skipsQuestion(false));
        eq(true, LinkMode.SAVE.skipsQuestion(true));
    }

    /** NUM sends no action, so the setting decides; an app that sends one gets what it asks for. */
    static void testTheAppsActionBeatsTheSetting() {
        eq(LinkAction.PLAY, LinkAction.sent(null, LinkMode.PLAY.action));
        eq(LinkAction.ADD_AND_PLAY, LinkAction.sent(null, LinkMode.SAVE.action));
        for (LinkMode mode : new LinkMode[] {LinkMode.PLAY, LinkMode.SAVE}) {
            eq(LinkAction.PLAY, LinkAction.sent("play", mode.action));
            eq(LinkAction.ADD_AND_PLAY, LinkAction.sent("add_play", mode.action));
            eq(LinkAction.ADD_AND_RETURN, LinkAction.sent("add", mode.action));
        }
    }
}
