//! The one way the command line writes sizes and rates: decimal units (KB, MB,
//! GB) for files, traffic and disk space, as the web console and the TV app
//! use, and binary ones ([`memory`]) for the cache, as the `--cache` option
//! takes it. One decimal above plain bytes.

/// `999 B`, `1.5 MB`, `2.3 GB`.
pub(crate) fn size(bytes: u64) -> String {
    scaled(bytes, 1000.0, ["B", "KB", "MB", "GB", "TB"])
}

/// A rate in bytes per second, as `1.2 MB/s`.
pub(crate) fn rate(bytes_per_sec: u64) -> String {
    format!("{}/s", size(bytes_per_sec))
}

/// Memory and piece sizes, which come in powers of two: `64.0 MiB`.
pub(crate) fn memory(bytes: u64) -> String {
    scaled(bytes, 1024.0, ["B", "KiB", "MiB", "GiB", "TiB"])
}

fn scaled(bytes: u64, step: f64, units: [&str; 5]) -> String {
    let mut v = bytes as f64;
    let mut u = 0;
    // What would round to a whole step is one of the next unit: 1.0 GB, not
    // 1000.0 MB.
    while v >= step - 0.05 && u + 1 < units.len() {
        v /= step;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", units[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_rates() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1000), "1.0 KB");
        assert_eq!(size(1_500_000), "1.5 MB");
        assert_eq!(size(999_949_999), "999.9 MB");
        assert_eq!(size(999_950_000), "1.0 GB");
        assert_eq!(size(6_120_328_397), "6.1 GB");
        assert_eq!(size(u64::MAX), "18446744.1 TB");
        assert_eq!(rate(2_500_000), "2.5 MB/s");
        assert_eq!(rate(0), "0 B/s");
    }

    #[test]
    fn memory_is_binary() {
        assert_eq!(memory(1023), "1023 B");
        assert_eq!(memory(1024), "1.0 KiB");
        assert_eq!(memory(64 << 20), "64.0 MiB");
        assert_eq!(memory((1 << 30) - 1), "1.0 GiB");
        assert_eq!(memory(5 << 30), "5.0 GiB");
    }
}
