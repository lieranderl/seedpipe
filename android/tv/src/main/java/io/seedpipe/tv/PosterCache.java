package io.seedpipe.tv;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.Comparator;

/**
 * Poster thumbnails on disk, already scaled for their tiles, so posters show without the network
 * after the app restarts. Bounded: past {@code maxBytes} the least recently used files go (by
 * modification time, which a hit refreshes) until the total is 7/8 of the bound. Lazy: nothing
 * touches the disk before the first poster, and the directory is measured once. Thread-safe (the
 * poster threads share it). Plain Java, so the JVM tests cover it.
 */
final class PosterCache {
    private final File dir;
    private final long maxBytes;
    /** Bytes in {@link #dir}, or -1 until the first write measures it. */
    private long total = -1;

    PosterCache(File dir, long maxBytes) {
        this.dir = dir;
        this.maxBytes = maxBytes;
    }

    /** The bytes stored for {@code key}, or null. A hit counts as a use. */
    synchronized byte[] get(String key) {
        File file = file(key);
        if (!file.isFile()) return null;
        try {
            byte[] data = Files.readAllBytes(file.toPath());
            file.setLastModified(System.currentTimeMillis());
            return data;
        } catch (IOException error) {
            return null;
        }
    }

    /** Stores {@code data} for {@code key} (replacing it), then trims past the bound. Best effort. */
    synchronized void put(String key, byte[] data) {
        if (data.length > maxBytes || (!dir.isDirectory() && !dir.mkdirs())) return;
        measure();
        File file = file(key);
        long replaced = file.isFile() ? file.length() : 0;
        File partial = new File(dir, file.getName() + ".part");
        try (FileOutputStream out = new FileOutputStream(partial)) {
            out.write(data);
        } catch (IOException error) {
            partial.delete();
            return;
        }
        if (!partial.renameTo(file)) {
            partial.delete();
            return;
        }
        total += data.length - replaced;
        if (total > maxBytes) trim();
    }

    /** Deletes every stored poster. */
    synchronized void clear() {
        File[] files = dir.listFiles();
        if (files != null) for (File file : files) file.delete();
        total = 0;
    }

    /** Bytes stored now (measuring the directory if no write has yet). */
    synchronized long size() {
        measure();
        return total;
    }

    private void measure() {
        if (total >= 0) return;
        total = 0;
        File[] files = dir.listFiles();
        if (files != null) for (File file : files) total += file.length();
    }

    /** Deletes the least recently used files until the total is within 7/8 of the bound. */
    private void trim() {
        File[] files = dir.listFiles();
        if (files == null) return;
        long[] used = new long[files.length];
        Integer[] order = new Integer[files.length];
        for (int i = 0; i < files.length; i++) {
            used[i] = files[i].lastModified();
            order[i] = i;
        }
        Arrays.sort(order, Comparator.comparingLong(i -> used[i]));
        long target = maxBytes - maxBytes / 8;
        for (int i : order) {
            if (total <= target) break;
            long length = files[i].length();
            if (files[i].delete()) total -= length;
        }
    }

    /** The file for {@code key}: its SHA-256 in hex, a safe name of fixed length for any URL. */
    private File file(String key) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(key.getBytes(StandardCharsets.UTF_8));
            StringBuilder name = new StringBuilder(64);
            for (byte b : digest) name.append(Character.forDigit((b >> 4) & 15, 16)).append(Character.forDigit(b & 15, 16));
            return new File(dir, name.toString());
        } catch (NoSuchAlgorithmException impossible) {
            throw new IllegalStateException(impossible);
        }
    }
}
