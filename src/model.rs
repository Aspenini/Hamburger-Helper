//! What gets saved to disk, plus the checks that run before an upload.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub steam_user: String,
    /// Whether SteamCMD had a working saved login for `steam_user` last time we checked.
    pub steam_signed_in: bool,
    pub games: Vec<Game>,
    pub selected: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    pub name: String,
    pub steam: bool,
    pub app_id: String,
    /// Beta branch to set live after uploading. Empty means "just upload it".
    pub branch: String,
    pub itch: bool,
    /// `user/game`
    pub itch_page: String,
    pub builds: Vec<Build>,
    /// Comma-separated patterns.
    pub skip: String,
    pub version: String,
    pub last: Option<LastUpload>,
}

impl Default for Game {
    fn default() -> Self {
        Self {
            name: String::new(),
            steam: true,
            app_id: String::new(),
            branch: String::new(),
            itch: true,
            itch_page: String::new(),
            builds: Vec::new(),
            skip: "*.pdb".into(),
            version: String::new(),
            last: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Build {
    pub folder: PathBuf,
    pub depot: String,
    pub channel: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastUpload {
    pub version: String,
    pub unix: u64,
    pub stores: Vec<String>,
}

pub fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(var).map(PathBuf::from).unwrap_or_default()
}

/// Where settings and downloaded tools live. `HAMBURGER_HOME` overrides it.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = env::var_os("HAMBURGER_HOME") {
        return dir.into();
    }
    if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home_dir).join("Hamburger Helper")
    } else if cfg!(target_os = "macos") {
        home_dir().join("Library/Application Support/Hamburger Helper")
    } else {
        home_dir().join(".config/hamburger-helper")
    }
}

impl Config {
    /// Loads the saved config. An unreadable file is moved aside rather than overwritten.
    pub fn load(dir: &Path) -> (Config, Option<String>) {
        let path = dir.join("config.json");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Config::default(), None),
            Err(e) => return (Config::default(), Some(format!("Couldn't read your settings: {e}"))),
        };
        match serde_json::from_str::<Config>(&text) {
            Ok(mut config) => {
                config.selected = config.selected.min(config.games.len().saturating_sub(1));
                (config, None)
            }
            Err(e) => {
                let _ = fs::rename(&path, dir.join("config.broken.json"));
                (Config::default(), Some(format!("Your settings file was damaged, so it was kept as config.broken.json ({e})")))
            }
        }
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let tmp = dir.join("config.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(tmp, dir.join("config.json"))
    }
}

/// Accepts `480` or any store/Steamworks link containing the ID.
pub fn clean_app_id(text: &str) -> String {
    let text = text.trim();
    for marker in ["/app/", "/apps/landing/", "/apps/builds/"] {
        if let Some((_, rest)) = text.split_once(marker) {
            return rest.chars().take_while(char::is_ascii_digit).collect();
        }
    }
    text.to_owned()
}

/// Accepts `user/game` or `https://user.itch.io/game`.
pub fn clean_itch_page(text: &str) -> String {
    let text = text.trim();
    let bare = text.trim_start_matches("https://").trim_start_matches("http://");
    if let Some((user, game)) = bare.split_once(".itch.io/") {
        let game = game.split(['/', '?', '#']).next().unwrap_or("");
        return format!("{user}/{game}");
    }
    text.trim_matches('/').to_owned()
}

pub fn valid_steam_user(user: &str) -> bool {
    !user.is_empty() && user.chars().all(|c| c.is_ascii_alphanumeric() || "_-.@".contains(c)) && !user.starts_with(['-', '@'])
}

fn is_id(text: &str) -> bool {
    text.parse::<u32>().is_ok_and(|n| n > 0)
}

fn is_slug(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('-') && text.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// Picks an itch channel from what's inside the folder; itch tags platforms from the channel name.
pub fn guess_channel(folder: &Path) -> &'static str {
    let names: Vec<String> = fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect())
        .unwrap_or_default();
    let has = |ends: &[&str]| names.iter().any(|n| ends.iter().any(|e| n.ends_with(e)));
    if has(&[".app"]) {
        "mac"
    } else if has(&[".exe"]) {
        "windows"
    } else if has(&[".x86_64", ".x86", ".so", ".appimage"]) {
        "linux"
    } else if names.iter().any(|n| n == "index.html") {
        "html5"
    } else {
        "windows"
    }
}

impl Game {
    pub fn skip_patterns(&self) -> impl Iterator<Item = &str> {
        self.skip.split(',').map(str::trim).filter(|p| !p.is_empty())
    }

    pub fn stores(&self) -> Vec<&'static str> {
        let mut stores = Vec::new();
        if self.steam {
            stores.push("Steam");
        }
        if self.itch {
            stores.push("itch.io");
        }
        stores
    }

    pub fn add_build(&mut self, folder: PathBuf) {
        // Steam gives a new app one depot, numbered app ID + 1, and people usually count up from there.
        let next = self
            .builds
            .iter()
            .filter_map(|b| b.depot.parse::<u32>().ok())
            .max()
            .or_else(|| self.app_id.parse().ok())
            .and_then(|n| n.checked_add(1));
        let guess = guess_channel(&folder);
        let taken = |c: &str| self.builds.iter().any(|b| b.channel == c);
        let channel = if taken(guess) {
            (2..).map(|n| format!("{guess}-{n}")).find(|c| !taken(c)).unwrap_or_default()
        } else {
            guess.to_owned()
        };
        self.builds.push(Build { folder, depot: next.map(|n| n.to_string()).unwrap_or_default(), channel });
    }

    /// Everything stopping an upload, in plain words. Empty means good to go.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.steam && !self.itch {
            out.push("Turn on Steam or itch.io.".into());
        }
        if self.steam {
            if !is_id(&self.app_id) {
                out.push("Add your Steam app ID. It's the number in your store page link.".into());
            }
            let branch = self.branch.as_str();
            if branch.eq_ignore_ascii_case("default") || branch.eq_ignore_ascii_case("public") {
                out.push("Steam only lets you set the default branch live on the Steamworks site. Leave the branch empty.".into());
            } else if branch.contains(['"', '\\', '\n']) {
                out.push("The Steam branch name has characters Steam won't accept.".into());
            }
        }
        if self.itch {
            let ok = self.itch_page.split_once('/').is_some_and(|(user, game)| is_slug(user) && is_slug(game));
            if !ok {
                out.push("Add your itch.io page, like yourname/yourgame.".into());
            }
        }
        if self.builds.is_empty() {
            out.push("Add the folder with your exported game.".into());
        }
        if self.skip.contains('"') {
            out.push("Take the quotes out of the files to skip.".into());
        }
        for (i, b) in self.builds.iter().enumerate() {
            let name = b.folder.file_name().unwrap_or(b.folder.as_os_str()).to_string_lossy();
            match fs::read_dir(&b.folder) {
                Err(_) => out.push(format!("Can't find the folder \"{name}\". Did it move?")),
                Ok(mut entries) => {
                    if entries.next().is_none() {
                        out.push(format!("The folder \"{name}\" is empty."));
                    }
                }
            }
            let earlier = &self.builds[..i];
            if self.steam {
                if !is_id(&b.depot) {
                    out.push(format!("Add a Steam depot ID for \"{name}\"."));
                } else if earlier.iter().any(|e| e.depot == b.depot) {
                    out.push(format!("Depot {} is used twice. Each folder needs its own.", b.depot));
                }
            }
            if self.itch {
                if !is_slug(&b.channel) {
                    out.push(format!("Add an itch.io channel for \"{name}\", like windows."));
                } else if earlier.iter().any(|e| e.channel == b.channel) {
                    out.push(format!("Channel \"{}\" is used twice. Each folder needs its own.", b.channel));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_turned_into_ids() {
        assert_eq!(clean_app_id(" 480 "), "480");
        assert_eq!(clean_app_id("https://store.steampowered.com/app/480/Spacewar/"), "480");
        assert_eq!(clean_app_id("https://partner.steamgames.com/apps/landing/480"), "480");
        assert_eq!(clean_itch_page("https://leafo.itch.io/x-moon?a=b"), "leafo/x-moon");
        assert_eq!(clean_itch_page("leafo/x-moon"), "leafo/x-moon");
    }

    #[test]
    fn steam_names_cannot_smuggle_commands() {
        assert!(valid_steam_user("my_build_bot"));
        for bad in ["", "a b", "a\"b", "a&calc", "a%b", "+quit", "-x", "a^b"] {
            assert!(!valid_steam_user(bad), "{bad}");
        }
    }

    #[test]
    fn new_builds_get_sensible_ids_and_unique_channels() {
        let mut g = Game { app_id: "480".into(), ..Game::default() };
        g.add_build("nowhere".into());
        g.add_build("nowhere-else".into());
        assert_eq!((g.builds[0].depot.as_str(), g.builds[0].channel.as_str()), ("481", "windows"));
        assert_eq!((g.builds[1].depot.as_str(), g.builds[1].channel.as_str()), ("482", "windows-2"));
    }

    #[test]
    fn problems_catch_what_the_stores_would_reject() {
        let empty = Game::default().problems();
        assert_eq!(empty.len(), 3, "{empty:?}");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let build = |depot: &str, channel: &str| Build { folder: src.clone(), depot: depot.into(), channel: channel.into() };
        let mut g = Game { app_id: "480".into(), itch_page: "me/game".into(), builds: vec![build("481", "windows")], ..Game::default() };
        assert!(g.problems().is_empty(), "{:?}", g.problems());
        g.builds.push(build("481", "windows"));
        assert_eq!(g.problems().len(), 2);
        g.builds.pop();
        g.branch = "default".into();
        assert_eq!(g.problems().len(), 1);
        g.branch.clear();
        g.builds[0].folder = "gone".into();
        assert_eq!(g.problems().len(), 1);
    }

    #[test]
    fn damaged_settings_are_kept() {
        let dir = env::temp_dir().join(format!("hh-config-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), "{oops").unwrap();
        let (config, warning) = Config::load(&dir);
        assert!(config.games.is_empty() && warning.is_some());
        assert_eq!(fs::read_to_string(dir.join("config.broken.json")).unwrap(), "{oops");
        let config = Config { games: vec![Game { name: "A".into(), ..Game::default() }], selected: 9, ..Config::default() };
        config.save(&dir).unwrap();
        let (back, warning) = Config::load(&dir);
        assert_eq!((back.games, back.selected, warning), (config.games, 0, None));
        fs::remove_dir_all(dir).unwrap();
    }
}
