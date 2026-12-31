package io.seedpipe.tv;

/**
 * Settings > Library > Links from other apps: what happens with a torrent another app opens here.
 * Plain Java, so the JVM tests cover it.
 */
enum LinkMode {
    /** Ask about every one. The default, since any app can send one. */
    ASK("Ask first", LinkAction.ADD),
    /** Play it without keeping it. */
    PLAY("Play at once", LinkAction.PLAY),
    /** Keep it and play it, if it came with all that its card in the library shows; else ask. */
    SAVE("Save and play", LinkAction.ADD_AND_PLAY);

    /** What the setting calls it, in English. */
    final String label;
    /** What to do without the question, when the app that sent the link asks for nothing itself. */
    final LinkAction action;

    LinkMode(String label, LinkAction action) {
        this.label = label;
        this.action = action;
    }

    /** Whether a torrent needs no question; {@code described} is {@link LinkDetails#complete}. */
    boolean skipsQuestion(boolean described) {
        return this == PLAY || this == SAVE && described;
    }
}
