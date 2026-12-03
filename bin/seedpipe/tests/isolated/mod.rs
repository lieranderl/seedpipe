//! Keeps the binary under test away from the developer's own config file,
//! which serve and every client command read from the per-user config
//! directory when it exists.

/// A home directory with no config file, under the target directory.
const NO_HOME: &str = concat!(env!("CARGO_TARGET_TMPDIR"), "/no-home");

/// The variables the per-user config file is found by, all pointed at
/// [`NO_HOME`]. A test with a home of its own sets them again after these.
pub fn env() -> [(&'static str, &'static str); 3] {
    [
        ("HOME", NO_HOME),
        ("XDG_CONFIG_HOME", NO_HOME),
        ("APPDATA", NO_HOME),
    ]
}
