package io.seedpipe.tv;

import java.util.Locale;

/** What to do with a torrent being added. Plain Java, so the JVM tests cover it. */
enum LinkAction {
    /** Keep it in the library and show it there. */
    ADD(null, true, false),
    /** Play it without keeping it. */
    PLAY("play", false, true),
    /** Keep it and play it: when Links from other apps says so, or the app that sent the link. */
    ADD_AND_PLAY("add_play", true, true),
    /** Keep it and go back to the app that sent the link, which asked for that. */
    ADD_AND_RETURN("add", true, false);

    /** What the extra calls it; null when it can't ask for it. */
    final String word;
    final boolean keeps, plays;

    LinkAction(String word, boolean keeps, boolean plays) {
        this.word = word;
        this.keeps = keeps;
        this.plays = plays;
    }

    /**
     * What the extra {@code action} beside a link asks for: {@code add}, {@code add_play} or
     * {@code play}, in any case; {@code otherwise} for anything else, or null. It never replaces
     * the question: it counts only where a link may play without one ({@link LinkMode}).
     */
    static LinkAction sent(String text, LinkAction otherwise) {
        String word = text == null ? "" : text.trim().toLowerCase(Locale.ROOT);
        for (LinkAction action : values()) if (word.equals(action.word)) return action;
        return otherwise;
    }
}
