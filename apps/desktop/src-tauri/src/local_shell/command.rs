//! The command a local shell runs: the Flatpak, macOS login and Windows
//! default-shell rules.

use portable_pty::CommandBuilder;

use super::LocalShellParams;
use crate::flatpak;

/// `LANG` for a macOS shell when the app started without one.
const MACOS_FALLBACK_LANG: &str = "en_US.UTF-8";

/// Resolve the shell program to launch: an explicit non-empty `shell`, else the
/// OS default. On Windows, prefer PowerShell 7 (`pwsh`) then Windows PowerShell,
/// falling back to `ComSpec`/`cmd.exe`; on Unix, `$SHELL` then `/bin/sh`.
pub(super) fn resolve_program(shell: &Option<String>) -> String {
    if let Some(s) = shell {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    default_program()
}

#[cfg(windows)]
fn default_program() -> String {
    // Prefer pwsh (PowerShell 7+), then the always-present Windows PowerShell,
    // then the classic shell. `pwsh` is only used if it is actually on PATH so a
    // missing install falls through rather than failing the spawn.
    for candidate in ["pwsh.exe", "powershell.exe"] {
        if is_on_path(candidate) {
            return candidate.to_string();
        }
    }
    std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_string())
}

#[cfg(not(windows))]
fn default_program() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
}

/// Whether `program` resolves on the `PATH` (used only to decide the Windows
/// default shell). A best-effort existence check across `PATH` entries.
#[cfg(windows)]
fn is_on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// Resolve the startup directory: an explicit non-empty `cwd`, else the user's
/// home. `None` when neither is available (the child then inherits the app's
/// working directory).
fn resolve_cwd(cwd: &Option<String>) -> Option<String> {
    if let Some(c) = cwd {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    home_dir()
}

fn home_dir() -> Option<String> {
    // USERPROFILE on Windows, HOME elsewhere — no extra crate needed.
    #[cfg(windows)]
    let key = "USERPROFILE";
    #[cfg(not(windows))]
    let key = "HOME";
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

pub(super) fn build_command(params: &LocalShellParams) -> CommandBuilder {
    if flatpak::is_sandboxed() {
        return host_command(&resolve_program(&params.shell), resolve_cwd(&params.cwd));
    }
    native_command(params)
}

/// Inside the Flatpak sandbox a shell would only see the runtime, not the
/// user's system, so it runs on the host through `flatpak-spawn --host`. The
/// PTY stays ours (its fds are forwarded) and the host shell gets the host's
/// environment; only `TERM` is passed along. `--watch-bus` kills it if the app
/// goes away.
///
/// A tty can be the controlling terminal of one session only. If the sandboxed
/// `flatpak-spawn` took it, the host shell would run without one: no job
/// control and no SIGWINCH on resize. Left free, the host side claims it.
fn host_command(program: &str, cwd: Option<String>) -> CommandBuilder {
    let mut cmd = CommandBuilder::new("flatpak-spawn");
    cmd.set_controlling_tty(false);
    cmd.args(["--host", "--watch-bus", "--env=TERM=xterm-256color"]);
    if let Some(dir) = cwd {
        cmd.arg(format!("--directory={dir}"));
    }
    cmd.arg(program);
    cmd
}

/// The shell as a direct child: the resolved program, the resolved startup
/// directory (when known), `TERM=xterm-256color` so full-screen programs behave
/// (matching the SSH session's `TERM`), and the app's own environment.
fn native_command(params: &LocalShellParams) -> CommandBuilder {
    let mut cmd = CommandBuilder::new(resolve_program(&params.shell));
    if let Some(dir) = resolve_cwd(&params.cwd) {
        cmd.cwd(dir);
    }
    cmd.env("TERM", "xterm-256color");
    if cfg!(target_os = "macos") {
        apply_macos_login_env(&mut cmd, is_default_shell(&params.shell));
    }
    cmd
}

/// A macOS app launched from Finder inherits launchd's bare environment: a
/// minimal `PATH` (no Homebrew) and no `LANG` (zsh then garbles non-ASCII
/// input). Like Terminal.app, run the default shell as a login shell so
/// `/etc/zprofile` and `~/.zprofile` set `PATH`, and fall back to a UTF-8
/// locale. An explicit shell setting may be any program, so it gets no `-l`.
fn apply_macos_login_env(cmd: &mut CommandBuilder, default_shell: bool) {
    if default_shell {
        cmd.arg("-l");
    }
    if cmd.get_env("LANG").is_none_or(|lang| lang.is_empty()) {
        cmd.env("LANG", MACOS_FALLBACK_LANG);
    }
}

fn is_default_shell(shell: &Option<String>) -> bool {
    shell.as_deref().is_none_or(|s| s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_program_prefers_explicit_shell() {
        assert_eq!(
            resolve_program(&Some("/usr/bin/fish".to_string())),
            "/usr/bin/fish"
        );
        // Blank ⇒ falls back to the OS default (non-empty).
        assert!(!resolve_program(&Some("   ".to_string())).is_empty());
        assert!(!resolve_program(&None).is_empty());
    }

    #[test]
    fn macos_default_shell_is_a_login_shell_with_a_utf8_locale() {
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.env_remove("LANG");

        apply_macos_login_env(&mut cmd, true);

        assert_eq!(cmd.get_argv(), &vec!["/bin/zsh", "-l"]);
        assert_eq!(cmd.get_env("LANG"), Some("en_US.UTF-8".as_ref()));
    }

    #[test]
    fn macos_keeps_an_explicit_shell_and_the_users_locale() {
        let mut cmd = CommandBuilder::new("/usr/local/bin/fish");
        cmd.env("LANG", "fr_FR.UTF-8");

        apply_macos_login_env(&mut cmd, false);

        assert_eq!(cmd.get_argv(), &vec!["/usr/local/bin/fish"]);
        assert_eq!(cmd.get_env("LANG"), Some("fr_FR.UTF-8".as_ref()));
    }

    #[test]
    fn only_a_blank_shell_setting_means_the_default_shell() {
        assert!(is_default_shell(&None));
        assert!(is_default_shell(&Some("  ".to_string())));
        assert!(!is_default_shell(&Some("/bin/bash".to_string())));
    }

    #[test]
    fn resolve_cwd_prefers_explicit_dir() {
        assert_eq!(
            resolve_cwd(&Some("/tmp/work".to_string())),
            Some("/tmp/work".to_string())
        );
        // Blank ⇒ home or None, never the blank string.
        assert_ne!(resolve_cwd(&Some("  ".to_string())), Some("  ".to_string()));
    }

    #[test]
    fn in_a_flatpak_the_shell_runs_on_the_host_via_flatpak_spawn() {
        let cmd = host_command("/bin/bash", Some("/home/j/work".to_string()));

        assert_eq!(
            cmd.get_argv(),
            &vec![
                "flatpak-spawn",
                "--host",
                "--watch-bus",
                "--env=TERM=xterm-256color",
                "--directory=/home/j/work",
                "/bin/bash",
            ]
        );
    }

    #[test]
    fn a_host_shell_leaves_the_pty_free_to_be_its_controlling_terminal() {
        let cmd = host_command("/bin/bash", None);

        assert!(!cmd.get_controlling_tty());
    }

    #[test]
    fn a_host_shell_without_a_known_dir_starts_where_the_host_decides() {
        let cmd = host_command("/bin/zsh", None);

        assert_eq!(
            cmd.get_argv(),
            &vec![
                "flatpak-spawn",
                "--host",
                "--watch-bus",
                "--env=TERM=xterm-256color",
                "/bin/zsh",
            ]
        );
    }
}
