package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.util.Arrays;

final class PosterCacheTest {
    private PosterCacheTest() {}

    private static File folder() throws IOException {
        File dir = Files.createTempDirectory("posters").toFile();
        dir.deleteOnExit();
        return new File(dir, "posters");
    }

    private static byte[] bytes(int length, int fill) {
        byte[] data = new byte[length];
        Arrays.fill(data, (byte) fill);
        return data;
    }

    /** Sets when {@code key}'s file was last used, so the test decides the LRU order. */
    private static void usedAt(File dir, long millis) {
        File[] files = dir.listFiles();
        check(files != null, "listed");
        for (File file : files) {
            if (file.lastModified() > 10_000_000L) check(file.setLastModified(millis), "mtime set");
        }
    }

    static void testStoresAndReadsBack() throws IOException {
        File dir = folder();
        PosterCache cache = new PosterCache(dir, 1000);
        eq(null, cache.get("https://example.com/a.jpg@224x336"));
        check(!dir.exists(), "lazy: nothing on disk before the first poster");
        cache.put("https://example.com/a.jpg@224x336", bytes(10, 7));
        check(Arrays.equals(bytes(10, 7), cache.get("https://example.com/a.jpg@224x336")), "read back");
        eq(null, cache.get("https://example.com/a.jpg@400x600"));
        cache.put("https://example.com/a.jpg@224x336", bytes(20, 8));
        eq(20, cache.size());
        cache.clear();
        eq(0, cache.size());
        eq(null, cache.get("https://example.com/a.jpg@224x336"));
    }

    /** Past the bound the least recently used posters go; a hit counts as a use. */
    static void testDropsTheLeastRecentlyUsed() throws IOException {
        File dir = folder();
        PosterCache cache = new PosterCache(dir, 100);
        cache.put("a", bytes(40, 1));
        usedAt(dir, 1_000_000L);
        cache.put("b", bytes(40, 2));
        usedAt(dir, 2_000_000L);
        check(cache.get("a") != null, "a is used again, so now newer than b");
        cache.put("c", bytes(40, 3));
        eq(null, cache.get("b"));
        check(cache.get("a") != null && cache.get("c") != null, "a and c stay");
        eq(80, cache.size());
        cache.put("too large", bytes(101, 4));
        eq(null, cache.get("too large"));
    }

    /** A new cache (the app restarted) measures what is already on disk. */
    static void testMeasuresWhatAnEarlierRunStored() throws IOException {
        File dir = folder();
        PosterCache first = new PosterCache(dir, 100);
        first.put("a", bytes(40, 1));
        first.put("b", bytes(40, 2));
        PosterCache again = new PosterCache(dir, 100);
        eq(80, again.size());
        check(again.get("a") != null, "kept across runs");
    }
}
