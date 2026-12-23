//! SteamCMD and butler: finding them, downloading them, signing in, and running them.

use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use crate::model::{home_dir, valid_steam_user};

pub type Cancel = Arc<AtomicBool>;

pub const CANCELLED: &str = "Cancelled";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    SteamCmd,
    Butler,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::SteamCmd => "SteamCMD",
            Tool::Butler => "butler",
        }
    }

    fn exe(self) -> &'static str {
        match self {
            Tool::SteamCmd if cfg!(windows) => "steamcmd.exe",
            Tool::SteamCmd => "steamcmd.sh",
            Tool::Butler if cfg!(windows) => "butler.exe",
            Tool::Butler => "butler",
        }
    }

    fn url(self) -> &'static str {
        match self {
            Tool::SteamCmd if cfg!(windows) => "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip",
            Tool::SteamCmd if cfg!(target_os = "macos") => "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_osx.tar.gz",
            Tool::SteamCmd => "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz",
            Tool::Butler if cfg!(windows) => "https://broth.itch.zone/butler/windows-amd64/LATEST/archive/default",
            Tool::Butler if cfg!(target_os = "macos") => "https://broth.itch.zone/butler/darwin-amd64/LATEST/archive/default",
            Tool::Butler => "https://broth.itch.zone/butler/linux-amd64/LATEST/archive/default",
        }
    }

    fn dir(self, data: &Path) -> PathBuf {
        data.join("tools").join(self.name().to_lowercase())
    }

    /// Our own copy first, then one already on PATH.
    pub fn find(self, data: &Path) -> Option<PathBuf> {
        let ours = self.dir(data).join(self.exe());
        if ours.is_file() {
            return Some(ours);
        }
        env::split_paths(&env::var_os("PATH")?).map(|p| p.join(self.exe())).find(|p| p.is_file())
    }

    pub fn find_or_install(self, data: &Path, cancel: &Cancel, log: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
        if let Some(path) = self.find(data) {
            return Ok(path);
        }
        log(&format!("Downloading {} from {}", self.name(), self.url()));
        let dir = self.dir(data);
        let fresh = dir.with_extension("new");
        let oops = |e: std::io::Error| format!("Couldn't set up {}: {e}", self.name());
        if fresh.exists() {
            fs::remove_dir_all(&fresh).map_err(oops)?;
        }
        fs::create_dir_all(&fresh).map_err(oops)?;

        let archive = fresh.join("download");
        let mut curl = Command::new(system_tool("curl"));
        curl.args(["-fSL", "--no-progress-meter", "--connect-timeout", "20", "--retry", "2", "-o"]).arg(&archive).arg(self.url());
        if run(curl, cancel, None, log)? != 0 {
            return Err(format!("Couldn't download {}. Check your internet connection.", self.name()));
        }
        // Butler's Linux archive is a zip, which GNU tar can't open.
        let mut unpack = if self == Tool::Butler && cfg!(target_os = "linux") {
            let mut c = Command::new("unzip");
            c.arg("-q").arg(&archive).arg("-d").arg(&fresh);
            c
        } else {
            let mut c = Command::new(system_tool("tar"));
            c.arg("-xf").arg(&archive).arg("-C").arg(&fresh);
            c
        };
        unpack.current_dir(&fresh);
        if run(unpack, cancel, None, log)? != 0 || !fresh.join(self.exe()).is_file() {
            return Err(format!("Couldn't unpack {}.", self.name()));
        }
        fs::remove_file(&archive).map_err(oops)?;
        fs::rename(&fresh, &dir).map_err(oops)?;
        let exe = dir.join(self.exe());

        if self == Tool::SteamCmd {
            // The first run only updates itself and exits with an odd code, so get that over with.
            log("Letting SteamCMD update itself");
            let mut first = Command::new(&exe);
            first.arg("+quit");
            run(first, cancel, None, log)?;
        }
        Ok(exe)
    }
}

/// Windows ships curl and a zip-capable tar; name them fully so Git's tar isn't picked up instead.
fn system_tool(name: &str) -> PathBuf {
    match env::var_os("SystemRoot") {
        Some(root) if cfg!(windows) => PathBuf::from(root).join("System32").join(format!("{name}.exe")),
        _ => name.into(),
    }
}

fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn kill(child: &mut Child) {
    if cfg!(windows) {
        let mut tree = Command::new(system_tool("taskkill"));
        tree.args(["/T", "/F", "/PID", &child.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
        hide_console(&mut tree);
        let _ = tree.status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn read_lines(mut from: impl Read + Send + 'static, to: mpsc::Sender<String>) {
    thread::spawn(move || {
        let (mut buf, mut line) = ([0u8; 4096], Vec::new());
        while let Ok(n @ 1..) = from.read(&mut buf) {
            for &b in &buf[..n] {
                if b != b'\n' && b != b'\r' {
                    line.push(b);
                } else if !line.is_empty() {
                    let _ = to.send(String::from_utf8_lossy(&line).into_owned());
                    line.clear();
                }
            }
        }
        if !line.is_empty() {
            let _ = to.send(String::from_utf8_lossy(&line).into_owned());
        }
    });
}

/// Runs a command without a window, passing each output line along. Returns its exit code.
pub fn run(mut cmd: Command, cancel: &Cancel, limit: Option<Duration>, on_line: &mut dyn FnMut(&str)) -> Result<i32, String> {
    hide_console(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let name = Path::new(cmd.get_program()).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start {name}: {e}"))?;
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        read_lines(out, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        read_lines(err, tx);
    }
    let started = Instant::now();
    let mut exited: Option<(i32, Instant)> = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            kill(&mut child);
            return Err(CANCELLED.into());
        }
        if limit.is_some_and(|l| started.elapsed() > l) {
            kill(&mut child);
            return Err(format!("{name} took too long to answer."));
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => on_line(line.trim_end()),
            Err(RecvTimeoutError::Disconnected) => {
                // Output is closed. Keep checking for cancel while waiting for the exit itself.
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    return Ok(status.code().unwrap_or(-1));
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(RecvTimeoutError::Timeout) => {
                if exited.is_none() {
                    exited = child.try_wait().map_err(|e| e.to_string())?.map(|s| (s.code().unwrap_or(-1), Instant::now()));
                }
                // A leftover helper process can hold the output open after the tool itself is done.
                if let Some((code, at)) = exited
                    && at.elapsed() > Duration::from_secs(2)
                {
                    return Ok(code);
                }
            }
        }
    }
}

/// Flags that make SteamCMD fail instead of waiting forever for typed input.
pub fn steam_command(exe: &Path, user: &str) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(["+@ShutdownOnFailedCommand", "1", "+@NoPromptForPassword", "1", "+login", user]);
    cmd
}

/// Matches how SteamCMD words a refused login. It checks how the line starts, because build output
/// can mention any file name, `login_failed.png` included.
pub fn steam_login_failed(line: &str) -> bool {
    let line = line.trim_start().to_lowercase();
    let starts = ["cached credentials not found", "failed login", "login failure", "failed (", "error (", "not logged on"];
    starts.iter().any(|s| line.starts_with(s)) || line.starts_with("logging in") && (line.contains("failed") || line.contains("error"))
}

fn steam_login_works(exe: &Path, user: &str) -> Result<bool, String> {
    let mut cmd = steam_command(exe, user);
    cmd.arg("+quit");
    let mut failed = false;
    let code = run(cmd, &Cancel::default(), Some(Duration::from_secs(120)), &mut |l| failed |= steam_login_failed(l))?;
    Ok(code == 0 && !failed)
}

/// Signs in to Steam. The password is only ever typed into SteamCMD's own window.
pub fn steam_sign_in(data: &Path, user: &str) -> Result<(), String> {
    if !valid_steam_user(user) {
        return Err("Enter your Steam account name (the one you log in with, not your display name).".into());
    }
    let exe = Tool::SteamCmd.find_or_install(data, &Cancel::default(), &mut |_| {})?;
    if steam_login_works(&exe, user)? {
        return Ok(());
    }
    // SteamCMD's window closes as soon as it's done, so its log is the only place the reason survives.
    let log = exe.with_file_name("logs").join("console_log.txt");
    let before = fs::read(&log).map_or(0, |b| b.len());
    open_login_window(&exe, user)?;
    let after = fs::read(&log).unwrap_or_default();
    let session = String::from_utf8_lossy(after.get(before..).unwrap_or(&after)).into_owned();
    if let Some(why) = login_problem(&session) {
        return Err(why);
    }
    if steam_login_works(&exe, user)? { Ok(()) } else { Err("Steam didn't accept that sign-in. Try again.".into()) }
}

/// Why a sign-in window didn't work, from what SteamCMD logged while it was open.
fn login_problem(session: &str) -> Option<String> {
    let low = session.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let known = if has(&["(invalid password", "code invalid password"]) {
        "Steam says the account name or password is wrong. Use the name you log in to Steam with, not your profile name. The password stays invisible while you type it."
    } else if has(&["rate limit", "too many"]) {
        "Steam is blocking sign-ins for now after too many tries. Wait a while, then try again."
    } else if has(&["two-factor", "steam guard code", "invalid login auth code"]) && has(&["error (", "failed"]) {
        "Your password worked, but the Steam Guard step didn't. Try again and approve it in the Steam app on your phone."
    } else if has(&["timed out", "(timeout"]) {
        "Steam stopped waiting. Try again, and approve the sign-in in the Steam app on your phone when it asks."
    } else if has(&["password:"]) && !has(&["proceeding with login"]) {
        "The Steam window closed before you entered a password."
    } else {
        // Anything else: pass on Steam's own words. Having no saved login is why the window opened, not a failure.
        let mut lines = session.lines().map(|l| l.split_once("] ").map_or(l, |(_, text)| text));
        let line = lines.find(|l| steam_login_failed(l) && !l.to_lowercase().starts_with("cached credentials"))?;
        return Some(format!("Steam said: {}", line.trim()));
    };
    Some(known.into())
}

#[cfg(windows)]
fn open_login_window(exe: &Path, user: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // `start` gives SteamCMD a real console to type in, whatever launched us.
    // `user` was checked by `valid_steam_user`, so it can't add to this command line.
    let mut cmd = Command::new(system_tool("cmd"));
    cmd.raw_arg(format!("/d /c start \"Sign in to Steam\" /wait \"{}\" +login {user} +quit", exe.display()));
    hide_console(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.status().map(drop).map_err(|e| format!("Couldn't open the Steam sign-in window: {e}"))
}

#[cfg(not(windows))]
fn open_login_window(exe: &Path, user: &str) -> Result<(), String> {
    Err(format!("Run this once in a terminal, then press Sign in again:\n\"{}\" +login {user} +quit", exe.display()))
}

fn itch_key_file() -> PathBuf {
    let home = home_dir();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/itch/butler_creds")
    } else {
        home.join(".config/itch/butler_creds")
    }
}

pub fn itch_signed_in() -> bool {
    env::var_os("BUTLER_API_KEY").is_some() || itch_key_file().is_file()
}

/// Opens itch.io in the browser and waits for the user to approve.
pub fn itch_sign_in(data: &Path, cancel: &Cancel) -> Result<(), String> {
    let exe = Tool::Butler.find_or_install(data, cancel, &mut |_| {})?;
    let mut cmd = Command::new(exe);
    cmd.arg("login");
    let mut last = String::new();
    let code = run(cmd, cancel, Some(Duration::from_secs(300)), &mut |l| last = l.to_owned())?;
    if code == 0 { Ok(()) } else { Err(format!("itch.io sign-in didn't finish. {last}")) }
}

pub fn itch_sign_out(data: &Path) -> Result<(), String> {
    let exe = Tool::Butler.find_or_install(data, &Cancel::default(), &mut |_| {})?;
    let mut cmd = Command::new(exe);
    cmd.args(["logout", "--assume-yes"]);
    let mut last = String::new();
    let code = run(cmd, &Cancel::default(), Some(Duration::from_secs(30)), &mut |l| last = l.to_owned())?;
    if code == 0 && !itch_key_file().is_file() { Ok(()) } else { Err(format!("Couldn't sign out of itch.io. {last}")) }
}

/// Writes a file, creating its folder.
pub fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::File::create(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut c = if cfg!(windows) { Command::new(system_tool("cmd")) } else { Command::new("sh") };
        c.arg(if cfg!(windows) { "/c" } else { "-c" }).arg(script);
        c
    }

    #[test]
    fn run_reports_lines_and_exit_code() {
        let mut lines = Vec::new();
        let code = run(shell("echo one&& echo two&& exit 3"), &Cancel::default(), None, &mut |l| lines.push(l.trim().to_owned()));
        assert_eq!((code, lines), (Ok(3), vec!["one".to_owned(), "two".to_owned()]));
    }

    #[test]
    fn cancel_and_time_limit_stop_a_hung_tool() {
        let hang = || shell(if cfg!(windows) { "ping -n 30 127.0.0.1" } else { "sleep 30" });
        let started = Instant::now();
        let cancel = Cancel::default();
        let flag = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
        });
        assert_eq!(run(hang(), &cancel, None, &mut |_| {}), Err(CANCELLED.into()));
        assert!(run(hang(), &Cancel::default(), Some(Duration::from_millis(300)), &mut |_| {}).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn sign_in_failures_say_why() {
        let start = "[2026-12-23 03:17:50] Cached credentials not found.\n[2026-12-23 03:17:50] \npassword: \n";
        let sent = format!("{start}Proceeding with login using username/password.\n[2026-12-23 03:17:50] Logging in user 'me' [U:1:0] to Steam Public...\n");
        let why = |end: &str| login_problem(&format!("{sent}[2026-12-23 03:17:59] {end}\n")).unwrap();
        assert!(why("ERROR (Invalid Password)").contains("password is wrong"));
        assert!(why("ERROR (Rate Limit Exceeded)").contains("too many tries"));
        assert!(why("ERROR (Timeout)").contains("on your phone"));
        assert!(login_problem(start).unwrap().contains("closed before"));
        assert_eq!(why("ERROR (Service Unavailable)"), "Steam said: ERROR (Service Unavailable)");
        let worked = "[2026-12-23 03:18:09] OK\n[2026-12-23 03:18:09] Waiting for client config...OK\n[2026-12-23 03:18:10] Waiting for user info...OK\n";
        assert_eq!(login_problem(&format!("{sent}{worked}")), None);
    }

    #[test]
    fn login_failures_are_recognised() {
        assert!(steam_login_failed("Cached credentials not found."));
        assert!(steam_login_failed("FAILED login with result code Invalid Password"));
        assert!(steam_login_failed("Logging in user 'x' to Steam Public...FAILED (Rate Limit Exceeded)"));
        assert!(steam_login_failed("ERROR (Invalid Password)"));
        assert!(!steam_login_failed("steamcmd +@ShutdownOnFailedCommand 1 +login me"));
        assert!(!steam_login_failed("Uploading ui/login_failed.png"));
        assert!(!steam_login_failed("Logging in using cached credentials."));
        assert!(!steam_login_failed("Waiting for user info...OK"));
    }
}
