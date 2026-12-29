package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class LinkActionTest {
    private LinkActionTest() {}

    static void testWhatAnAppAsksFor() {
        eq(LinkAction.ADD_AND_RETURN, LinkAction.sent("add"));
        eq(LinkAction.ADD_AND_PLAY, LinkAction.sent(" Add_Play\n"));
        eq(LinkAction.PLAY, LinkAction.sent("play"));
        // OpenActivity passes the word on, and the library reads it again.
        for (LinkAction action : new LinkAction[] {LinkAction.PLAY, LinkAction.ADD_AND_PLAY, LinkAction.ADD_AND_RETURN}) {
            eq(action, LinkAction.sent(action.word));
        }
    }

    /** NUM sends no action: its links play without being kept. */
    static void testAnythingElsePlaysAsBefore() {
        for (String text : new String[] {null, "", "save", "add play", "android.intent.action.VIEW"}) {
            eq(LinkAction.PLAY, LinkAction.sent(text));
        }
    }
}
