package io.seedpipe.tv;

import java.util.Locale;

/** The types the TV asks players to open files as, by extension. Plain Java. */
final class MediaTypes {
    private MediaTypes() {}

    /** The extension of {@code filename} in lower case, or null without one. */
    static String extension(String filename) {
        int dot = filename.lastIndexOf('.');
        return dot < 0 ? null : filename.substring(dot + 1).toLowerCase(Locale.ROOT);
    }

    /**
     * The type for an {@code extension} Android's MimeTypeMap does not map to video or audio, or
     * null for a file the TV does not offer to play; audio only when {@code audioPlayable} (an
     * installed app plays audio streams).
     */
    static String byExtension(String extension, boolean audioPlayable) {
        return switch (extension) {
            case "mkv", "mk3d" -> "video/x-matroska";
            case "avi", "m2ts", "mts", "m2t", "ts", "tp", "trp", "wmv", "asf", "flv", "mpg", "mpeg", "m2v", "vob", "divx", "ogv", "rm", "rmvb" -> "video/*";
            case "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff", "wma", "mka", "ape", "wv" ->
                    audioPlayable ? "audio/*" : null;
            default -> null;
        };
    }
}
