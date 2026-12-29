//! `seedpipe service`: run `serve` in the background under the platform's
//! service manager, a systemd user unit on Linux or a launchd agent on macOS.
//! Windows has no built-in support; docs/guide.md gives NSSM steps instead.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

use clap::{Args, Parser, Subcommand};

use crate::daemon::Failure;

/// The systemd unit name, also used for the launchd label's last part.
const UNIT: &str = "seedpipe.service";
/// The launchd job label.
const LABEL: &str = "io.seedpipe.serve";

#[derive(Subcommand)]
pub(crate) enum ServiceAction {
    /// Install the service for this user, enable it at login and start it.
    ///
    /// Options after -- go to serve. Installing again replaces the unit and
    /// restarts the service. Keep the token out of the command line: use
    /// SEEDPIPE_TOKEN in the unit's environment file (systemd) or "token" in a
    /// --config file.
    #[command(after_long_help = "Examples
  seedpipe service install
  seedpipe service install -- --web-ui --listen 0.0.0.0:7373 --lan-control --config ~/.config/seedpipe/serve.json
  seedpipe service install --print --system -- --web-ui > seedpipe.service")]
    Install(InstallOptions),
    /// Stop the service and remove it.
    Uninstall,
    /// Show where the service is installed and whether it runs.
    Status,
}

#[derive(Args)]
pub(crate) struct InstallOptions {
    /// Print the systemd unit or launchd property list instead of installing it.
    #[arg(long)]
    print: bool,
    /// With --print: a systemd system unit for /etc/systemd/system, running
    /// under its own dynamic user with its state in /var/lib/seedpipe.
    #[arg(long, requires = "print")]
    system: bool,
    /// Options for serve, after --.
    #[arg(last = true, value_name = "SERVE_OPTIONS")]
    serve: Vec<String>,
}

/// Parses `serve` options exactly as `seedpipe serve` does, to check them at
/// install time instead of in a service log at the next login.
#[derive(Parser)]
#[command(name = "seedpipe serve", no_binary_name = true)]
struct ServeCheck {
    #[command(flatten)]
    _logs: crate::logs::LogArgs,
    #[command(flatten)]
    _options: crate::daemon::ServeOptions,
}

/// The service managers seedpipe can write for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Manager {
    /// A systemd unit: per user, or (printed only) for the whole system.
    Systemd {
        system: bool,
    },
    Launchd,
}

impl Manager {
    /// This platform's manager.
    fn native() -> Result<Self, Failure> {
        if cfg!(target_os = "macos") {
            Ok(Self::Launchd)
        } else if cfg!(target_os = "linux") {
            Ok(Self::Systemd { system: false })
        } else if cfg!(windows) {
            Err("seedpipe has no built-in Windows service; run it with NSSM as docs/guide.md (\"Run as a service\") shows".into())
        } else {
            Err("seedpipe service supports systemd (Linux) and launchd (macOS); start seedpipe serve with your init system".into())
        }
    }

    /// Where the unit or property list goes for this user.
    fn path(self, var: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, Failure> {
        let home = || {
            var("HOME")
                .map(PathBuf::from)
                .ok_or_else(|| Failure::from("HOME is not set"))
        };
        Ok(match self {
            Self::Launchd => home()?.join(format!("Library/LaunchAgents/{LABEL}.plist")),
            Self::Systemd { system: true } => PathBuf::from("/etc/systemd/system").join(UNIT),
            Self::Systemd { system: false } => var("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map_or_else(|| home().map(|h| h.join(".config")), Ok)?
                .join("systemd/user")
                .join(UNIT),
        })
    }

    /// The unit or property list that runs `exe serve args`. `logs` is the
    /// launchd log file (systemd logs to the journal).
    fn render(self, exe: &Path, args: &[String], logs: &Path) -> Result<String, Failure> {
        let exe = exe
            .to_str()
            .ok_or_else(|| Failure::from("the seedpipe path is not valid UTF-8"))?;
        let mut argv = vec![exe, "serve"];
        argv.extend(args.iter().map(String::as_str));
        if let Some(arg) = argv.iter().find(|arg| arg.chars().any(char::is_control)) {
            return Err(format!("a service argument holds a control character: {arg:?}").into());
        }
        Ok(match self {
            Self::Systemd { system } => systemd_unit(&argv, system),
            Self::Launchd => {
                let logs = logs
                    .to_str()
                    .ok_or_else(|| Failure::from("the log path is not valid UTF-8"))?;
                launchd_plist(&argv, logs)
            }
        })
    }
}

/// A systemd unit running `argv`. `serve` stops cleanly on SIGTERM within
/// about 5 s, and `seedpipe stop` exits 0, which `Restart=on-failure` leaves
/// stopped. The optional environment file can hold `SEEDPIPE_TOKEN=…`.
fn systemd_unit(argv: &[&str], system: bool) -> String {
    let exec: Vec<String> = argv.iter().map(|arg| systemd_quote(arg)).collect();
    let mut unit = String::from(
        "# Written by `seedpipe service install`.\n[Unit]\nDescription=seedpipe torrent streaming daemon\n",
    );
    if system {
        unit.push_str("Wants=network-online.target\nAfter=network-online.target\n");
    }
    unit.push_str("\n[Service]\nType=exec\n");
    if system {
        unit.push_str(
            "DynamicUser=yes\nStateDirectory=seedpipe\nEnvironment=SEEDPIPE_STATE_DIR=%S/seedpipe\n\
             # SEEDPIPE_TOKEN=... and other SEEDPIPE_* settings; keep the file mode 0600.\n\
             EnvironmentFile=-/etc/seedpipe/seedpipe.env\n",
        );
    } else {
        unit.push_str(
            "# SEEDPIPE_TOKEN=... and other SEEDPIPE_* settings; keep the file mode 0600.\n\
             EnvironmentFile=-%h/.config/seedpipe/seedpipe.env\n",
        );
    }
    unit.push_str(&format!(
        "ExecStart={}\nRestart=on-failure\nRestartSec=5\nTimeoutStopSec=20\n",
        exec.join(" ")
    ));
    if system {
        unit.push_str(
            "NoNewPrivileges=yes\nProtectSystem=strict\nProtectHome=yes\nPrivateTmp=yes\n\
             PrivateDevices=yes\nRestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n",
        );
    }
    unit.push_str(&format!(
        "\n[Install]\nWantedBy={}\n",
        if system {
            "multi-user.target"
        } else {
            "default.target"
        }
    ));
    unit
}

/// One `ExecStart` word: double-quoted, with systemd's `%` specifiers and `$`
/// variable expansion escaped so the argument reaches `serve` unchanged.
fn systemd_quote(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for c in arg.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '%' => quoted.push_str("%%"),
            '$' => quoted.push_str("$$"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// A launchd agent running `argv` at login. `KeepAlive` restarts it after a
/// crash but not after a clean exit, so `seedpipe stop` keeps it stopped.
fn launchd_plist(argv: &[&str], logs: &str) -> String {
    let mut plist = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<!-- Written by `seedpipe service install`. -->\n",
        "<plist version=\"1.0\">\n<dict>\n",
    ));
    plist.push_str(&format!(
        "\t<key>Label</key>\n\t<string>{LABEL}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n"
    ));
    for arg in argv {
        plist.push_str(&format!("\t\t<string>{}</string>\n", xml_escape(arg)));
    }
    let logs = xml_escape(logs);
    plist.push_str(&format!(
        "\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\t<key>StandardOutPath</key>\n\t<string>{logs}</string>\n\t<key>StandardErrorPath</key>\n\t<string>{logs}</string>\n</dict>\n</plist>\n"
    ));
    plist
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Refuse options that do not parse as `serve` options, and a token on the
/// command line, which would sit in the unit file and the process list.
fn check_serve_args(args: &[String]) -> Result<(), Failure> {
    if args
        .iter()
        .any(|arg| arg == "--token" || arg.starts_with("--token="))
    {
        return Err("keep the token out of the service's command line (anyone can read the process list): set SEEDPIPE_TOKEN in the unit's environment file, or \"token\" in a --config file".into());
    }
    ServeCheck::try_parse_from(args)
        .map(|_| ())
        .map_err(|error| {
            let error = error.to_string();
            let error = error.trim_start_matches("error: ").trim_end();
            Failure::from(format!("invalid serve options: {error}"))
        })
}

/// The `serve` options that take a file or directory.
const PATH_OPTIONS: [&str; 6] = [
    "--log-file",
    "--config",
    "--state-dir",
    "--events-dir",
    "--tls-cert",
    "--tls-key",
];

/// `args` with the values of [`PATH_OPTIONS`] made absolute against `cwd`:
/// the service runs in another directory (`/` under launchd, the home
/// directory under systemd).
fn absolute_paths(args: &[String], cwd: &Path) -> Vec<String> {
    let absolute = |value: &str| {
        // --log-file's "-" is stderr.
        if value != "-" && Path::new(value).is_relative() {
            cwd.join(value).to_string_lossy().into_owned()
        } else {
            value.to_owned()
        }
    };
    let mut out = Vec::with_capacity(args.len());
    let mut value_next = false;
    for arg in args {
        if value_next {
            out.push(absolute(arg));
            value_next = false;
        } else if PATH_OPTIONS.contains(&arg.as_str()) {
            out.push(arg.clone());
            value_next = true;
        } else if let Some((option, value)) = arg.split_once('=')
            && PATH_OPTIONS.contains(&option)
        {
            out.push(format!("{option}={}", absolute(value)));
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// A path the system unit's `ProtectHome=yes` hides from the service: the
/// executable, or a file or directory given to `serve`.
fn hidden_by_protect_home<'a>(exe: &'a str, args: &'a [String]) -> Option<&'a str> {
    let in_home = |path: &str| {
        ["/home/", "/root/", "/run/user/"]
            .iter()
            .any(|home| path.starts_with(home))
    };
    let mut values = args.iter().enumerate().filter_map(|(i, arg)| {
        if i > 0 && PATH_OPTIONS.contains(&args[i - 1].as_str()) {
            return Some(arg.as_str());
        }
        arg.split_once('=')
            .filter(|(option, _)| PATH_OPTIONS.contains(option))
            .map(|(_, value)| value)
    });
    std::iter::once(exe)
        .chain(&mut values)
        .find(|path| in_home(path))
}

/// The Homebrew `opt` link for an executable inside a seedpipe keg:
/// `<prefix>/Cellar/seedpipe/<version>/bin/seedpipe` becomes
/// `<prefix>/opt/seedpipe/bin/seedpipe`, and likewise for the `seedpipe-hls`
/// formula, whose daemon is `bin/seedpipe-hls`. `brew upgrade` repoints that link at
/// the new keg, and `brew cleanup` deletes the old one. `None` for any other
/// path.
fn homebrew_opt(exe: &Path) -> Option<PathBuf> {
    let named = |path: &Path, name: &str| path.file_name() == Some(name.as_ref());
    let bin = exe.parent()?;
    let keg = bin.parent()?;
    let formula = keg.parent()?;
    let cellar = formula.parent()?;
    let prefix = cellar.parent()?;
    let name = ["seedpipe", "seedpipe-hls"]
        .into_iter()
        .find(|name| named(exe, name) && named(formula, name))?;
    (named(bin, "bin") && keg.file_name().is_some() && named(cellar, "Cellar"))
        .then(|| prefix.join(format!("opt/{name}/bin/{name}")))
}

/// The path the service should run: `exe` (canonical), or its Homebrew `opt`
/// link when that resolves to a seedpipe keg of the same prefix, so the
/// service keeps working, on the new version, after `brew upgrade`.
fn stable_exe(exe: PathBuf) -> PathBuf {
    homebrew_opt(&exe)
        .filter(|opt| {
            opt.canonicalize()
                .is_ok_and(|target| target.is_file() && homebrew_opt(&target).as_ref() == Some(opt))
        })
        .unwrap_or(exe)
}

/// The unit or property list for `manager`, and the launchd log file (only
/// launchd needs `HOME` for it).
fn render_install(
    manager: Manager,
    exe: &Path,
    args: &[String],
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Result<(String, PathBuf), Failure> {
    let logs = match manager {
        Manager::Launchd => launchd_logs(var)?,
        Manager::Systemd { .. } => PathBuf::new(),
    };
    let unit = manager.render(exe, args, &logs)?;
    Ok((unit, logs))
}

pub(crate) fn run(action: ServiceAction) -> Result<(), Failure> {
    let var = |key: &str| std::env::var_os(key).filter(|value| !value.is_empty());
    match action {
        ServiceAction::Install(options) => {
            check_serve_args(&options.serve)?;
            let manager = if options.system {
                Manager::Systemd { system: true }
            } else {
                Manager::native()?
            };
            let exe = std::env::current_exe()
                .and_then(|exe| exe.canonicalize())
                .map(stable_exe)
                .map_err(|e| format!("cannot find the seedpipe executable: {e}"))?;
            let cwd = std::env::current_dir()
                .map_err(|e| format!("cannot read the current directory: {e}"))?;
            let serve = absolute_paths(&options.serve, &cwd);
            if options.system
                && let Some(path) = hidden_by_protect_home(&exe.to_string_lossy(), &serve)
            {
                eprintln!(
                    "seedpipe: warning: the system unit's ProtectHome=yes hides {path} from the service; install seedpipe and its files outside /home and /root (e.g. /usr/local/bin, /etc/seedpipe)"
                );
            }
            let (unit, logs) = render_install(manager, &exe, &serve, &var)?;
            if options.print {
                print!("{unit}");
                return Ok(());
            }
            let path = manager.path(&var)?;
            install(manager, &path, &unit, &logs)
        }
        ServiceAction::Uninstall => {
            let manager = Manager::native()?;
            uninstall(manager, &manager.path(&var)?)
        }
        ServiceAction::Status => {
            let manager = Manager::native()?;
            status(manager, &manager.path(&var)?);
            Ok(())
        }
    }
}

/// The launchd agent's log file, beside the `stream` log in ~/Library/Logs.
fn launchd_logs(var: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, Failure> {
    var("HOME")
        .map(|home| PathBuf::from(home).join("Library/Logs/seedpipe/serve.log"))
        .ok_or_else(|| "HOME is not set".into())
}

fn install(manager: Manager, path: &Path, unit: &str, logs: &Path) -> Result<(), Failure> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, unit).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    eprintln!("seedpipe: wrote {}", path.display());
    match manager {
        Manager::Systemd { .. } => {
            manage("systemctl", &["--user", "daemon-reload"])?;
            manage("systemctl", &["--user", "enable", UNIT])?;
            // Restart, not start: a running service picks up a changed unit.
            manage("systemctl", &["--user", "restart", UNIT])?;
            eprintln!(
                "seedpipe: started; it starts at login. Logs: journalctl --user -u seedpipe. To run it without a login session: loginctl enable-linger"
            );
        }
        Manager::Launchd => {
            if let Some(dir) = logs.parent() {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            }
            let domain = launchd_domain();
            // A loaded job keeps its old definition until it is booted out.
            let _ = manage("launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
            let plist = path.to_string_lossy();
            manage("launchctl", &["bootstrap", &domain, &plist])?;
            eprintln!(
                "seedpipe: started; it starts at login. Logs: {}",
                logs.display()
            );
        }
    }
    Ok(())
}

fn uninstall(manager: Manager, path: &Path) -> Result<(), Failure> {
    if !path.exists() {
        eprintln!("seedpipe: no service installed at {}", path.display());
        return Ok(());
    }
    // Stopping fails harmlessly when the service is not loaded.
    match manager {
        Manager::Systemd { .. } => {
            let _ = manage("systemctl", &["--user", "disable", "--now", UNIT]);
        }
        Manager::Launchd => {
            let _ = manage(
                "launchctl",
                &["bootout", &format!("{}/{LABEL}", launchd_domain())],
            );
        }
    }
    std::fs::remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
    if let Manager::Systemd { .. } = manager {
        let _ = manage("systemctl", &["--user", "daemon-reload"]);
    }
    eprintln!("seedpipe: stopped and removed {}", path.display());
    Ok(())
}

fn status(manager: Manager, path: &Path) {
    if !path.exists() {
        println!("not installed ({} is absent)", path.display());
        return;
    }
    println!("installed: {}", path.display());
    let state = match manager {
        Manager::Systemd { .. } => {
            // is-active prints the state and exits non-zero unless active.
            output("systemctl", &["--user", "is-active", UNIT]).map(|out| out.trim().to_owned())
        }
        Manager::Launchd => output(
            "launchctl",
            &["print", &format!("{}/{LABEL}", launchd_domain())],
        )
        .map(|out| {
            out.lines()
                .find_map(|line| line.trim().strip_prefix("state = "))
                .unwrap_or("loaded")
                .to_owned()
        }),
    };
    println!(
        "state: {}",
        state.unwrap_or_else(|| "not loaded".to_owned())
    );
}

/// The launchd domain of this user's GUI session.
fn launchd_domain() -> String {
    #[cfg(unix)]
    let uid = rustix::process::getuid().as_raw();
    #[cfg(not(unix))]
    let uid = 0;
    format!("gui/{uid}")
}

/// Run a service-manager command; its stderr becomes the error.
fn manage(program: &str, args: &[&str]) -> Result<(), Failure> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )
        .into())
    }
}

/// A command's stdout, whatever its exit status; `None` when it printed nothing
/// or could not run.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    // Unix paths: service install is systemd and launchd only (Windows uses NSSM).
    #[cfg(unix)]
    #[test]
    fn units_go_to_the_user_service_directories() {
        let home = env(&[("HOME", "/home/u")]);
        let user = Manager::Systemd { system: false };
        assert_eq!(
            user.path(&home).ok(),
            Some(PathBuf::from(
                "/home/u/.config/systemd/user/seedpipe.service"
            ))
        );
        let xdg = env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/cfg")]);
        assert_eq!(
            user.path(&xdg).ok(),
            Some(PathBuf::from("/cfg/systemd/user/seedpipe.service"))
        );
        // The XDG spec has relative paths ignored.
        let relative = env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "cfg")]);
        assert_eq!(
            user.path(&relative).ok(),
            Some(PathBuf::from(
                "/home/u/.config/systemd/user/seedpipe.service"
            ))
        );
        assert_eq!(
            Manager::Launchd.path(&home).ok(),
            Some(PathBuf::from(
                "/home/u/Library/LaunchAgents/io.seedpipe.serve.plist"
            ))
        );
        assert!(user.path(&env(&[])).is_err());
    }

    #[test]
    fn systemd_unit_quotes_every_argument() {
        let unit = Manager::Systemd { system: false }
            .render(
                Path::new("/opt/my apps/seedpipe"),
                &args(&["--allow-host", "a\"b\\c", "--config", "/x/100%$HOME.json"]),
                Path::new("/unused"),
            )
            .unwrap_or_default();
        assert!(unit.contains(
            r#"ExecStart="/opt/my apps/seedpipe" "serve" "--allow-host" "a\"b\\c" "--config" "/x/100%%$$HOME.json""#
        ));
        assert!(unit.contains("Restart=on-failure\n"));
        assert!(unit.contains("WantedBy=default.target\n"));
        assert!(unit.contains("EnvironmentFile=-%h/.config/seedpipe/seedpipe.env\n"));
        assert!(!unit.contains("DynamicUser"));
    }

    #[test]
    fn system_unit_runs_hardened_with_its_own_state() {
        let unit = Manager::Systemd { system: true }
            .render(
                Path::new("/usr/local/bin/seedpipe"),
                &[],
                Path::new("/unused"),
            )
            .unwrap_or_default();
        for line in [
            "ExecStart=\"/usr/local/bin/seedpipe\" \"serve\"\n",
            "DynamicUser=yes\n",
            "StateDirectory=seedpipe\n",
            "Environment=SEEDPIPE_STATE_DIR=%S/seedpipe\n",
            "EnvironmentFile=-/etc/seedpipe/seedpipe.env\n",
            "After=network-online.target\n",
            "ProtectSystem=strict\n",
            "WantedBy=multi-user.target\n",
        ] {
            assert!(unit.contains(line), "{line:?} missing from\n{unit}");
        }
    }

    #[test]
    fn launchd_agent_restarts_only_after_a_failure() {
        let plist = Manager::Launchd
            .render(
                Path::new("/Users/u/bin/seedpipe"),
                &args(&["--allow-host", "a&b<c>"]),
                Path::new("/Users/u/Library/Logs/seedpipe/serve.log"),
            )
            .unwrap_or_default();
        assert!(plist.contains(
            "\t\t<string>/Users/u/bin/seedpipe</string>\n\t\t<string>serve</string>\n\t\t<string>--allow-host</string>\n\t\t<string>a&amp;b&lt;c&gt;</string>\n"
        ));
        assert!(plist.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(plist.contains("<string>/Users/u/Library/Logs/seedpipe/serve.log</string>"));
        assert!(plist.contains("<string>io.seedpipe.serve</string>"));
    }

    #[test]
    fn control_characters_are_refused() {
        assert!(
            Manager::Launchd
                .render(
                    Path::new("/s"),
                    &args(&["--allow-host", "a\nb"]),
                    Path::new("/l")
                )
                .is_err()
        );
    }

    // Unix paths: service install is systemd and launchd only (Windows uses NSSM).
    #[cfg(unix)]
    #[test]
    fn relative_paths_are_made_absolute_for_the_service() {
        let given = args(&[
            "--config",
            "serve.json",
            "--state-dir=state",
            "--events-dir",
            "logs",
            "--tls-cert",
            "/etc/cert.pem",
            "--allow-host",
            "nas",
            "--tls-key=../key.pem",
            "--log-file=serve.log",
            "--log-file",
            "-",
        ]);
        assert_eq!(
            absolute_paths(&given, Path::new("/home/u/sp")),
            args(&[
                "--config",
                "/home/u/sp/serve.json",
                "--state-dir=/home/u/sp/state",
                "--events-dir",
                "/home/u/sp/logs",
                "--tls-cert",
                "/etc/cert.pem",
                "--allow-host",
                "nas",
                "--tls-key=/home/u/sp/../key.pem",
                "--log-file=/home/u/sp/serve.log",
                "--log-file",
                "-",
            ])
        );
    }

    #[test]
    fn the_system_unit_warns_of_paths_protect_home_hides() {
        let none: [String; 0] = [];
        assert_eq!(
            hidden_by_protect_home("/home/u/.cargo/bin/seedpipe", &none),
            Some("/home/u/.cargo/bin/seedpipe")
        );
        let given = args(&["--allow-host", "/home/x", "--config=/root/serve.json"]);
        assert_eq!(
            hidden_by_protect_home("/usr/local/bin/seedpipe", &given),
            Some("/root/serve.json")
        );
        let given = args(&["--state-dir", "/home/u/state"]);
        assert_eq!(
            hidden_by_protect_home("/usr/local/bin/seedpipe", &given),
            Some("/home/u/state")
        );
        assert_eq!(
            hidden_by_protect_home(
                "/usr/local/bin/seedpipe",
                &args(&["--allow-host", "/home/x"])
            ),
            None
        );
    }

    #[test]
    fn a_systemd_unit_needs_no_home() {
        let exe = Path::new("/usr/local/bin/seedpipe");
        let system = render_install(Manager::Systemd { system: true }, exe, &[], &env(&[]));
        assert!(system.is_ok_and(|(unit, _)| unit.contains("DynamicUser=yes")));
        assert!(render_install(Manager::Launchd, exe, &[], &env(&[])).is_err());
    }

    #[test]
    fn homebrew_kegs_map_to_the_opt_link() {
        let opt = |path: &str| homebrew_opt(Path::new(path));
        for (exe, link) in [
            (
                "/opt/homebrew/Cellar/seedpipe/0.4.0/bin/seedpipe",
                "/opt/homebrew/opt/seedpipe/bin/seedpipe",
            ),
            (
                "/usr/local/Cellar/seedpipe/0.4.0_1/bin/seedpipe",
                "/usr/local/opt/seedpipe/bin/seedpipe",
            ),
            (
                "/home/linuxbrew/.linuxbrew/Cellar/seedpipe/HEAD-1a2b3c4/bin/seedpipe",
                "/home/linuxbrew/.linuxbrew/opt/seedpipe/bin/seedpipe",
            ),
            (
                "/srv/brew/Cellar/seedpipe/1.0 rc.2+build/bin/seedpipe",
                "/srv/brew/opt/seedpipe/bin/seedpipe",
            ),
            (
                "/opt/homebrew/Cellar/seedpipe-hls/0.6.1/bin/seedpipe-hls",
                "/opt/homebrew/opt/seedpipe-hls/bin/seedpipe-hls",
            ),
        ] {
            assert_eq!(opt(exe), Some(PathBuf::from(link)), "{exe}");
        }
        for exe in [
            "/usr/local/bin/seedpipe",
            "/home/u/.cargo/bin/seedpipe",
            "/opt/homebrew/opt/seedpipe/bin/seedpipe",
            "/opt/homebrew/Cellar/seedpipe-tools/0.4.0/bin/seedpipe",
            "/opt/homebrew/Cellar/other/0.4.0/bin/seedpipe",
            "/opt/homebrew/Cellar/seedpipe/0.4.0/bin/other",
            "/opt/homebrew/Cellar/seedpipe-hls/0.6.1/bin/seedpipe",
            "/opt/homebrew/Cellar/seedpipe/0.6.1/bin/seedpipe-hls",
            "/opt/homebrew/Cellar/seedpipe-hls/0.6.1/bin/seedpipe-hls-worker",
            "/opt/homebrew/Cellar/seedpipe/0.4.0/libexec/seedpipe",
            "/opt/homebrew/Cellar/seedpipe/bin/seedpipe",
            "Cellar/seedpipe/bin/seedpipe",
        ] {
            assert_eq!(opt(exe), None, "{exe}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_service_runs_the_opt_link_only_when_it_leads_to_a_keg() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // Canonical, as the executable path is (macOS links /var to /private/var).
        let prefix = dir.path().canonicalize().unwrap_or_else(|e| panic!("{e}"));
        let keg = |version: &str| {
            let bin = prefix.join("Cellar/seedpipe").join(version).join("bin");
            std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(bin.join("seedpipe"), "").unwrap_or_else(|e| panic!("{e}"));
            bin.join("seedpipe")
        };
        let old = keg("0.4.0");
        let link = prefix.join("opt/seedpipe/bin/seedpipe");
        // No opt link: the keg path stays.
        assert_eq!(stable_exe(old.clone()), old);

        std::fs::create_dir_all(prefix.join("opt")).unwrap_or_else(|e| panic!("{e}"));
        let opt = prefix.join("opt/seedpipe");
        std::os::unix::fs::symlink("../Cellar/seedpipe/0.4.0", &opt)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(stable_exe(old.clone()), link);
        // After an upgrade the link leads to the new keg, still a seedpipe one.
        let new = keg("0.5.0");
        std::fs::remove_file(&opt).unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink("../Cellar/seedpipe/0.5.0", &opt)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(stable_exe(old.clone()), link);
        assert_eq!(stable_exe(new), link);
        // A link elsewhere is not trusted.
        let elsewhere = prefix.join("elsewhere/bin");
        std::fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(elsewhere.join("seedpipe"), "").unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(&opt).unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink("../elsewhere", &opt).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(stable_exe(old.clone()), old);
        // Other paths are left alone.
        let plain = prefix.join("elsewhere/bin/seedpipe");
        assert_eq!(stable_exe(plain.clone()), plain);
    }

    #[test]
    fn serve_options_are_checked_and_tokens_kept_out() {
        assert!(check_serve_args(&args(&["--no-dht", "--listen", "0.0.0.0:7373"])).is_ok());
        assert!(check_serve_args(&[]).is_ok());
        assert!(check_serve_args(&args(&["-v", "--log-max", "1MiB"])).is_ok());
        assert!(check_serve_args(&args(&["--log-level", "error"])).is_ok());
        assert!(check_serve_args(&args(&["--log-level", "loud"])).is_err());
        assert!(check_serve_args(&args(&["--listen", "nowhere"])).is_err());
        assert!(check_serve_args(&args(&["--bogus"])).is_err());
        for token in [&["--token", "secret"][..], &["--token=secret"]] {
            let error = check_serve_args(&args(token)).err().map(|f| f.message);
            assert!(error.is_some_and(|m| m.contains("SEEDPIPE_TOKEN")));
        }
    }
}
