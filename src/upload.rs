//! Runs one upload on a background thread and reports back through a channel.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

use crate::model::Game;
use crate::tools::{self, CANCELLED, Cancel, Tool};

#[derive(Clone, Debug, PartialEq)]
pub enum StepState {
    Waiting,
    /// Progress from 0 to 1, when the tool reports it.
    Running(Option<f32>),
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub title: String,
    pub detail: String,
    pub state: StepState,
}

#[derive(Debug)]
pub enum Event {
    Step(usize, StepState),
    Detail(usize, String),
    Log(String),
    Finished,
}

/// What to upload, copied out of the UI so later edits can't change a running upload.
#[derive(Clone)]
pub struct Plan {
    pub data: PathBuf,
    pub game: Game,
    pub steam_user: String,
    pub test_run: bool,
}

impl Plan {
    /// One step for Steam (it takes every depot at once), then one per itch.io channel.
    pub fn steps(&self) -> Vec<Step> {
        let step = |title: String| Step { title, detail: String::new(), state: StepState::Waiting };
        let mut steps = Vec::new();
        if self.game.steam {
            steps.push(step("Steam".into()));
        }
        if self.game.itch {
            steps.extend(self.game.builds.iter().map(|b| step(format!("itch.io · {}", b.channel))));
        }
        steps
    }

    /// Does the work. One store failing doesn't stop the other.
    pub fn run(&self, cancel: &Cancel, send: &dyn Fn(Event)) {
        let mut at = 0;
        let mut attempt = |work: &dyn Fn(usize) -> Result<String, String>| {
            let i = at;
            at += 1;
            if cancel.load(Ordering::Relaxed) {
                return send(Event::Step(i, StepState::Cancelled));
            }
            send(Event::Step(i, StepState::Running(None)));
            match work(i) {
                Ok(detail) => {
                    send(Event::Detail(i, detail));
                    send(Event::Step(i, StepState::Done));
                }
                Err(e) if e == CANCELLED => send(Event::Step(i, StepState::Cancelled)),
                Err(e) => {
                    send(Event::Log(e.clone()));
                    send(Event::Step(i, StepState::Failed(e)));
                }
            }
        };
        if self.game.steam {
            attempt(&|i| self.steam(i, cancel, send));
        }
        if self.game.itch {
            for build in 0..self.game.builds.len() {
                attempt(&|i| self.itch(i, build, cancel, send));
            }
        }
        send(Event::Finished);
    }

    fn tool(&self, tool: Tool, step: usize, cancel: &Cancel, send: &dyn Fn(Event)) -> Result<PathBuf, String> {
        if tool.find(&self.data).is_none() {
            send(Event::Detail(step, format!("Downloading {}. This only happens once.", tool.name())));
        }
        tool.find_or_install(&self.data, cancel, &mut |l| send(Event::Log(l.to_owned())))
    }

    fn steam(&self, step: usize, cancel: &Cancel, send: &dyn Fn(Event)) -> Result<String, String> {
        let exe = self.tool(Tool::SteamCmd, step, cancel, send)?;
        send(Event::Detail(step, "Signing in".into()));
        // SteamCMD keeps upload chunks here, which makes the next upload of the same game faster.
        let output = self.data.join("steam-output").join(&self.game.app_id);
        fs::create_dir_all(&output).map_err(|e| format!("Couldn't create {}: {e}", output.display()))?;
        let script = output.join("hamburger_helper.vdf");
        tools::write_file(&script, &steam_script(&self.game, &output, self.test_run)).map_err(|e| format!("Couldn't write the Steam build script: {e}"))?;

        let mut cmd = tools::steam_command(&exe, &self.steam_user);
        cmd.arg("+run_app_build").arg(&script).arg("+quit");
        let (mut build_id, mut finished, mut error, mut login) = (None, false, None, false);
        let code = tools::run(cmd, cancel, None, &mut |line| {
            send(Event::Log(line.to_owned()));
            if let Some(text) = steam_stage(line) {
                send(Event::Detail(step, text));
            }
            login |= tools::steam_login_failed(line);
            if line.to_lowercase().contains("successfully finished app") {
                finished = true;
                build_id = steam_build_id(line);
            }
            if error.is_none()
                && let Some((_, why)) = line.split_once("ERROR! ")
            {
                error = Some(why.trim().to_owned());
            }
        })?;
        if login {
            return Err("Steam needs you to sign in again. Open Accounts to do that.".into());
        }
        if let Some(why) = error {
            return Err(why);
        }
        if code != 0 {
            return Err(format!("SteamCMD stopped with code {code}. The log has the details."));
        }
        if self.test_run {
            return Ok("Looks good. Nothing was uploaded.".into());
        }
        if !finished {
            return Err("SteamCMD ended without confirming the build. Check the log and your builds page.".into());
        }
        let build = build_id.map_or("Build".into(), |id| format!("Build {id}"));
        Ok(match self.game.branch.as_str() {
            "" => format!("{build} uploaded. Set it live on Steamworks when you're ready."),
            branch => format!("{build} is live on {branch}."),
        })
    }

    fn itch(&self, step: usize, build: usize, cancel: &Cancel, send: &dyn Fn(Event)) -> Result<String, String> {
        let exe = self.tool(Tool::Butler, step, cancel, send)?;
        send(Event::Detail(step, "Checking files".into()));
        let mut error = None;
        let code = tools::run(butler_push(&exe, &self.game, build, self.test_run), cancel, None, &mut |line| match butler_line(line) {
            ButlerLine::Progress(p) => {
                send(Event::Step(step, StepState::Running(Some(p))));
                send(Event::Detail(step, format!("Uploading, {:.0}%", p * 100.0)));
            }
            ButlerLine::Error(e) => {
                send(Event::Log(e.clone()));
                error = Some(e);
            }
            ButlerLine::Log(l) => send(Event::Log(l)),
            ButlerLine::Other => {}
        })?;
        if code != 0 {
            return Err(error.unwrap_or_else(|| format!("butler stopped with code {code}. The log has the details.")));
        }
        Ok(if self.test_run { "Looks good. Nothing was uploaded.".into() } else { "Uploaded. It goes live once itch.io finishes processing.".into() })
    }
}

/// SteamPipe's app build script. It has no escape character, so quotes are dropped from values.
pub fn steam_script(game: &Game, output: &Path, test_run: bool) -> String {
    let clean = |s: &str| s.replace(['"', '\r', '\n'], " ").trim().trim_end_matches('\\').to_owned();
    let path = |p: &Path| clean(&p.to_string_lossy());
    let desc = if game.version.is_empty() { "Uploaded with Hamburger Helper" } else { &game.version };
    let mut s = format!("\"AppBuild\"\n{{\n\t\"AppID\" \"{}\"\n\t\"Desc\" \"{}\"\n", game.app_id, clean(desc));
    if test_run {
        s += "\t\"Preview\" \"1\"\n";
    } else if !game.branch.is_empty() {
        s += &format!("\t\"SetLive\" \"{}\"\n", clean(&game.branch));
    }
    s += &format!("\t\"BuildOutput\" \"{}\"\n\t\"Depots\"\n\t{{\n", path(output));
    for b in &game.builds {
        s += &format!("\t\t\"{}\"\n\t\t{{\n\t\t\t\"ContentRoot\" \"{}\"\n", b.depot, path(&b.folder));
        s += "\t\t\t\"FileMapping\"\n\t\t\t{\n\t\t\t\t\"LocalPath\" \"*\"\n\t\t\t\t\"DepotPath\" \".\"\n\t\t\t\t\"Recursive\" \"1\"\n\t\t\t}\n";
        for p in game.skip_patterns() {
            s += &format!("\t\t\t\"FileExclusion\" \"{}\"\n", clean(p));
        }
        s += "\t\t}\n";
    }
    s + "\t}\n}\n"
}

fn steam_stage(line: &str) -> Option<String> {
    let low = line.to_lowercase();
    let stages = [
        ("scanning content", "Checking files"),
        ("building depot", "Preparing files"),
        ("building file mapping", "Preparing files"),
        ("uploading", "Uploading"),
        ("committing", "Finishing up"),
        ("logging in", "Signing in"),
        ("steam guard mobile", "Approve the sign-in in your Steam mobile app"),
        ("confirm the login", "Approve the sign-in in your Steam mobile app"),
    ];
    stages.iter().find(|(key, _)| low.contains(key)).map(|(_, text)| (*text).to_owned())
}

fn steam_build_id(line: &str) -> Option<String> {
    let low = line.to_lowercase();
    let rest = &low[low.find("buildid")? + "buildid".len()..];
    let id: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    (!id.is_empty()).then_some(id)
}

pub fn butler_push(exe: &Path, game: &Game, build: usize, test_run: bool) -> Command {
    let b = &game.builds[build];
    let mut cmd = Command::new(exe);
    cmd.args(["push", "--json", "--assume-yes"]);
    if test_run {
        cmd.arg("--dry-run");
    }
    // `--flag=value` so a value starting with a dash can't be read as another flag.
    if !game.version.is_empty() {
        cmd.arg(format!("--userversion={}", game.version));
    }
    cmd.args(game.skip_patterns().map(|p| format!("--ignore={p}")));
    cmd.arg(&b.folder).arg(format!("{}:{}", game.itch_page, b.channel));
    cmd
}

#[derive(Debug, PartialEq)]
enum ButlerLine {
    Progress(f32),
    Log(String),
    Error(String),
    Other,
}

fn butler_line(line: &str) -> ButlerLine {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return ButlerLine::Log(line.to_owned());
    };
    let message = || v["message"].as_str().unwrap_or_default().trim().to_owned();
    match v["type"].as_str() {
        Some("progress") => v["progress"].as_f64().map_or(ButlerLine::Other, |p| ButlerLine::Progress(p.clamp(0.0, 1.0) as f32)),
        Some("error") => ButlerLine::Error(message()),
        Some("log") if !message().is_empty() => ButlerLine::Log(message()),
        _ => ButlerLine::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Build;
    use std::cell::RefCell;

    fn game() -> Game {
        Game {
            app_id: "480".into(),
            itch_page: "me/game".into(),
            version: "1.2 \"beta\"".into(),
            branch: "beta".into(),
            skip: "*.pdb, *.log".into(),
            builds: vec![
                Build { folder: r"C:\out\win\".into(), depot: "481".into(), channel: "windows".into() },
                Build { folder: r"C:\out\linux".into(), depot: "482".into(), channel: "linux".into() },
            ],
            ..Game::default()
        }
    }

    #[test]
    fn steam_script_has_every_depot_and_balanced_quotes() {
        let s = steam_script(&game(), Path::new(r"C:\tmp\"), false);
        for want in [r#""AppID" "480""#, r#""Desc" "1.2  beta""#, r#""SetLive" "beta""#, "\"481\"", "\"482\"", r#""ContentRoot" "C:\out\win""#, r#""FileExclusion" "*.log""#] {
            assert!(s.contains(want), "missing {want} in\n{s}");
        }
        assert!(s.lines().all(|l| l.matches('"').count() % 2 == 0));
        assert_eq!(s.matches('{').count(), s.matches('}').count());
        assert!(!s.contains("Preview"));
    }

    #[test]
    fn a_test_run_never_sets_a_branch_live() {
        let s = steam_script(&game(), Path::new("out"), true);
        assert!(s.contains(r#""Preview" "1""#) && !s.contains("SetLive"));
        let args: Vec<_> = butler_push(Path::new("butler"), &game(), 1, true).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            ["push", "--json", "--assume-yes", "--dry-run", "--userversion=1.2 \"beta\"", "--ignore=*.pdb", "--ignore=*.log", r"C:\out\linux", "me/game:linux"]
        );
    }

    #[test]
    fn tool_output_is_understood() {
        assert_eq!(steam_build_id("Successfully finished AppID 480 build (BuildID 9912)."), Some("9912".into()));
        assert_eq!(butler_line(r#"{"type":"progress","progress":0.5,"eta":3,"bps":9}"#), ButlerLine::Progress(0.5));
        assert_eq!(butler_line(r#"{"type":"error","message":"nope"}"#), ButlerLine::Error("nope".into()));
        assert_eq!(butler_line("plain"), ButlerLine::Log("plain".into()));
    }

    /// Stands in for both tools with small scripts, so the whole flow runs without any store.
    #[cfg(windows)]
    fn run_with_fakes(name: &str, steam: &str, butler: &str, test_run: bool) -> (Vec<Step>, Vec<String>) {
        let data = std::env::temp_dir().join(format!("hh-{name}-{}", std::process::id()));
        let source = data.join("fake.rs");
        for (dir, exe, body) in [("steamcmd", "steamcmd.exe", steam), ("butler", "butler.exe", butler)] {
            tools::write_file(&source, &format!("fn main() {{ {body} }}")).unwrap();
            let out = data.join("tools").join(dir);
            fs::create_dir_all(&out).unwrap();
            assert!(Command::new("rustc").arg(&source).arg("-o").arg(out.join(exe)).status().unwrap().success());
        }
        let plan = Plan { data: data.clone(), game: game(), steam_user: "me".into(), test_run };
        let (steps, log) = (RefCell::new(plan.steps()), RefCell::new(Vec::new()));
        plan.run(&Cancel::default(), &|e| match e {
            Event::Step(i, s) => steps.borrow_mut()[i].state = s,
            Event::Detail(i, d) => steps.borrow_mut()[i].detail = d,
            Event::Log(l) => log.borrow_mut().push(l),
            Event::Finished => log.borrow_mut().push("finished".into()),
        });
        fs::remove_dir_all(data).unwrap();
        (steps.into_inner(), log.into_inner())
    }

    #[cfg(windows)]
    #[test]
    fn a_whole_upload_runs_start_to_finish() {
        let (steps, log) = run_with_fakes(
            "ok",
            r#"println!("{}", std::env::args().collect::<Vec<_>>().join(" ")); println!("Successfully finished AppID 480 build (BuildID 77).");"#,
            r#"println!("{{\"type\":\"progress\",\"progress\":0.25}}");"#,
            false,
        );
        assert!(steps.iter().all(|s| s.state == StepState::Done), "{steps:?}");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].detail, "Build 77 is live on beta.");
        assert!(log[0].contains("+login me +run_app_build"), "{log:?}");
        assert_eq!(log.last().unwrap(), "finished");
    }

    #[cfg(windows)]
    #[test]
    fn a_steam_failure_is_reported_and_itch_still_runs() {
        let (steps, _) = run_with_fakes("bad", r#"println!("ERROR! Failed to commit build."); std::process::exit(6);"#, "", false);
        assert_eq!(steps[0].state, StepState::Failed("Failed to commit build.".into()));
        assert_eq!(steps[1].state, StepState::Done);
        // Exit code 0 without Steam's confirmation is not a success.
        let (steps, _) = run_with_fakes("quiet", "", r#"println!("{{\"type\":\"error\",\"message\":\"invalid game\"}}"); std::process::exit(1);"#, false);
        assert!(matches!(&steps[0].state, StepState::Failed(e) if e.contains("without confirming")));
        assert_eq!(steps[1].state, StepState::Failed("invalid game".into()));
    }
}
