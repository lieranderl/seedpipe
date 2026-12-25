package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class FormatTest {
    private FormatTest() {}

    static void testClockShowsHoursOnlyWhenThereAreSome() {
        eq("0:00", Format.clock(0));
        eq("0:59", Format.clock(59_999));
        eq("12:34", Format.clock((12 * 60 + 34) * 1000L));
        eq("1:02:03", Format.clock((3600 + 2 * 60 + 3) * 1000L));
        eq("0:00", Format.clock(-5000));
    }

    static void testChunksSplitLongTextAfterNewlines() {
        eq(java.util.Collections.emptyList(), Format.chunks("", 3));
        eq(java.util.Arrays.asList("a\nb\n", "c"), Format.chunks("a\nb\nc", 2));
        eq(java.util.Arrays.asList("a\nb\n", "c\n"), Format.chunks("a\nb\nc\n", 2));
        eq(java.util.Arrays.asList("a\n", "b"), Format.chunks("a\nb", 0));
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < 1000; i++) text.append("line ").append(i).append('\n');
        java.util.List<String> pieces = Format.chunks(text.toString(), 120);
        eq(9, pieces.size());
        eq(text.toString(), String.join("", pieces));
    }

    static void testSubtitleForTheDeviceLanguage() {
        java.util.List<String> langs = java.util.Arrays.asList("en", null, "he", "id");
        eq(0, Subtitle.preferred(langs, "en"));
        eq(2, Subtitle.preferred(langs, "iw"));
        eq(3, Subtitle.preferred(langs, "in"));
        eq(0, Subtitle.preferred(langs, "fr"));
    }

    static void testMediaTypesByExtension() {
        eq("mkv", MediaTypes.extension("Film.2020.MKV"));
        eq(null, MediaTypes.extension("README"));
        eq("video/x-matroska", MediaTypes.byExtension("mkv", false));
        for (String recorded : new String[]{"m2ts", "tp", "trp"}) eq("video/*", MediaTypes.byExtension(recorded, false));
        eq(null, MediaTypes.byExtension("flac", false));
        eq("audio/*", MediaTypes.byExtension("flac", true));
        eq(null, MediaTypes.byExtension("nfo", true));
    }
}
