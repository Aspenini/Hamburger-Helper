#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod model;
mod tools;
mod ui;
mod upload;

use app::App;
use rune::AppSpec;

fn spec() -> AppSpec<App> {
    AppSpec {
        min_size: Some((860.0, 560.0)),
        setup: Some(App::setup),
        poll: Some(App::poll),
        #[cfg(debug_assertions)]
        scenes: scenes::ALL,
        ..AppSpec::new("Hamburger Helper", (1000.0, 720.0), App::start, ui::view)
    }
}

fn main() {
    // The number `build.rs` embeds the icon under.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    rune::App::new(spec()).app_id("hamburger-helper").on_close_request(App::on_close).run();
}

/// Made-up states for `--snap out.png --scene name`, to check the look without a real upload.
#[cfg(debug_assertions)]
mod scenes {
    use super::App;
    use crate::app::Job;
    use crate::model::{Build, Game};
    use crate::upload::{Plan, StepState};

    pub const ALL: &[(&str, fn(&mut App))] = &[
        ("empty", |s| fake(s, false)),
        ("game", |s| fake(s, true)),
        ("problems", |s| {
            fake(s, true);
            s.config.games[0].app_id.clear();
            s.show_problems = true;
        }),
        ("accounts", |s| {
            fake(s, true);
            s.accounts_open = true;
        }),
        ("delete", |s| {
            fake(s, true);
            s.confirm_delete = true;
        }),
        ("uploading", |s| {
            fake(s, true);
            job(s, &[StepState::Done, StepState::Running(Some(0.62)), StepState::Waiting], false);
        }),
        ("failed", |s| {
            fake(s, true);
            job(s, &[StepState::Failed("Failed to commit build. Is depot 481 part of app 480?".into()), StepState::Done, StepState::Done], true);
            s.show_log = true;
        }),
        ("done", |s| {
            fake(s, true);
            job(s, &[StepState::Done, StepState::Done, StepState::Done], true);
        }),
    ];

    fn fake(s: &mut App, games: bool) {
        // A folder of its own, so scenes never touch real settings.
        *s = App::open(std::env::temp_dir().join(format!("hamburger-scenes-{}", std::process::id())), true);
        if !games {
            return;
        }
        let folder = std::env::current_dir().unwrap_or_default();
        let build = |sub: &str, depot: &str, channel: &str| Build { folder: folder.join(sub), depot: depot.into(), channel: channel.into() };
        s.config.steam_signed_in = true;
        s.config.steam_user = "burger_builds".into();
        s.steam_user = rune::TextEdit::new("burger_builds");
        s.config.games = vec![
            Game {
                name: "Patty Quest".into(),
                app_id: "480".into(),
                branch: "beta".into(),
                itch_page: "burgerdev/patty-quest".into(),
                version: "1.0.2".into(),
                builds: vec![build("src", "481", "windows"), build("gone", "482", "linux")],
                ..Game::default()
            },
            Game { name: "Bun Runner".into(), ..Game::default() },
        ];
        s.select(0);
    }

    fn job(s: &mut App, states: &[StepState], finished: bool) {
        let plan = Plan { data: s.dir.clone(), game: s.config.games[0].clone(), steam_user: String::new(), test_run: false };
        let mut steps = plan.steps();
        for (step, state) in steps.iter_mut().zip(states) {
            step.state = state.clone();
            step.detail = match state {
                StepState::Done if step.title == "Steam" => "Build 9912 is live on beta.".into(),
                StepState::Done => "Uploaded. It goes live once itch.io finishes processing.".into(),
                _ => "Uploading, 62%".into(),
            };
        }
        let log = (1..30).map(|i| format!("[12:00:{i:02}] Building depot 481, chunk {i}")).collect();
        s.job = Some(Job { game: 0, plan, steps, log, cancel: Default::default(), finished });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{CloseResponse, Env, Runtime};
    use std::path::PathBuf;

    struct Ui {
        rt: Runtime<App>,
        dir: PathBuf,
        clock: f64,
    }

    impl Ui {
        fn new(name: &str) -> Ui {
            let dir = std::env::temp_dir().join(format!("hh-ui-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("export")).unwrap();
            std::fs::write(dir.join("export/game.x86_64"), "x").unwrap();
            let mut rt = Runtime::new(App::open(dir.clone(), false), ui::view, (1000.0, 720.0), Env { system_dark: true, scale: 1.0 });
            rt.frame(0.0);
            Ui { rt, dir, clock: 0.0 }
        }

        fn settle(&mut self) {
            for _ in 0..40 {
                self.clock += 1.0 / 60.0;
                self.rt.frame(self.clock);
            }
        }

        fn click(&mut self, key: &str) {
            let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("no {key} on screen"));
            self.rt.pointer_down(x, y);
            self.rt.pointer_up(x, y);
            self.settle();
        }
    }

    impl Drop for Ui {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn from_nothing_to_ready_to_upload() {
        let mut ui = Ui::new("flow");
        ui.click("welcome-add");
        ui.click("upload");
        assert!(ui.rt.state.show_problems && ui.rt.state.job.is_none());
        assert!(ui.rt.find("problems").is_some());

        ui.rt.update(|s, _| {
            s.form.name.replace_text("Patty Quest");
            s.form.app_id.replace_text("https://store.steampowered.com/app/480/");
            s.form.itch_page.replace_text("https://me.itch.io/patty");
            s.commit();
        });
        ui.settle();
        ui.click("add-folder");
        let folder = ui.dir.join("export");
        ui.rt.resolve_file_dialog(Some(folder.clone())).unwrap();
        ui.settle();
        let game = ui.rt.state.game().unwrap().clone();
        assert_eq!((game.app_id.as_str(), game.itch_page.as_str()), ("480", "me/patty"));
        assert_eq!((game.builds[0].depot.as_str(), game.builds[0].channel.as_str()), ("481", "linux"));
        assert!(game.problems().is_empty(), "{:?}", game.problems());

        // Only the sign-ins are missing now, so Upload leads straight to them.
        ui.click("upload");
        assert!(ui.rt.state.accounts_open && ui.rt.state.job.is_none());

        let saved = App::open(ui.dir.clone(), false);
        assert_eq!(saved.game(), Some(&game));
        assert_eq!(saved.form.builds[0].folder, folder);
    }

    #[test]
    fn games_stay_separate_and_removal_asks_first() {
        let mut ui = Ui::new("games");
        for name in ["One", "Two"] {
            ui.click("add-game");
            ui.rt.update(|s, _| {
                s.form.name.replace_text(name);
                s.commit();
            });
            ui.settle();
        }
        ui.click("game-0");
        assert_eq!(ui.rt.state.form.name.text, "One");
        ui.click("delete-game");
        assert_eq!(ui.rt.state.config.games.len(), 2);
        ui.click("confirm-delete");
        let names: Vec<_> = ui.rt.state.config.games.iter().map(|g| g.name.as_str()).collect();
        assert_eq!((names, ui.rt.state.form.name.text.as_str()), (vec!["Two"], "Two"));
    }

    #[test]
    fn the_window_stays_open_while_uploading() {
        let mut ui = Ui::new("close");
        ui.rt.update(|s, _| (scenes::ALL.iter().find(|(n, _)| *n == "uploading").unwrap().1)(s));
        ui.rt.update(|s, tx| assert!(matches!(s.on_close(tx), CloseResponse::Defer)));
        ui.settle();
        ui.click("job-cancel");
        assert!(ui.rt.state.job.as_ref().unwrap().cancelling());
        let _ = std::fs::remove_dir_all(&ui.rt.state.dir);
    }
}
