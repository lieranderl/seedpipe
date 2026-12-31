package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class LinkActionTest {
    private LinkActionTest() {}

    static void testWhatAnAppAsksFor() {
        eq(LinkAction.ADD_AND_RETURN, LinkAction.sent("add", LinkAction.PLAY));
        eq(LinkAction.ADD_AND_PLAY, LinkAction.sent(" Add_Play\n", LinkAction.PLAY));
        eq(LinkAction.PLAY, LinkAction.sent("play", LinkAction.ADD_AND_PLAY));
        // OpenActivity passes the word on, and the library reads it again.
        for (LinkAction action : new LinkAction[] {LinkAction.PLAY, LinkAction.ADD_AND_PLAY, LinkAction.ADD_AND_RETURN}) {
            eq(action, LinkAction.sent(action.word, LinkAction.ADD));
        }
    }

    static void testAnythingElseAsksForNothing() {
        for (String text : new String[] {null, "", "save", "add play", "android.intent.action.VIEW"}) {
            eq(LinkAction.PLAY, LinkAction.sent(text, LinkAction.PLAY));
            eq(LinkAction.ADD_AND_PLAY, LinkAction.sent(text, LinkAction.ADD_AND_PLAY));
            // What OpenActivity passes on then: no word.
            eq(null, LinkAction.sent(text, LinkAction.ADD).word);
        }
    }
}
