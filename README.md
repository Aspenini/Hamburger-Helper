# Hamburger Helper

Upload your game to Steam and itch.io from one window. Built in Rust with [Rune](https://github.com/anomalyco/rune).

## Run it

```
cargo run --release
```

The finished app is `target/release/hamburger-helper.exe`. It's a single file you can put anywhere.

## Package it for Windows

```
just build
```

This puts a portable zip and an installer in `target/dist`. It needs [just](https://just.systems) and [Inno Setup](https://jrsoftware.org/isinfo.php) 6 or 7. The version number comes from `Cargo.toml`.

The installer needs no admin rights. It installs to `%LOCALAPPDATA%\Programs\Hamburger Helper` and adds a Start menu shortcut. Uninstalling leaves your settings alone.

## Use it

1. Drop your exported game folder on the window, or press **Add a game**.
2. Fill in the Steam app ID and itch.io page. Pasting the links works.
3. Sign in under **Accounts**. You only do this once.
4. Press **Upload**. Turn on **Test run** first to check everything without uploading.

Add one folder for each platform. Each goes to its own Steam depot and itch.io channel.

## Good to know

- Uploads are done by Valve's SteamCMD and itch.io's butler. They're downloaded the first time they're needed, unless they're already on your PATH.
- Steam passwords are typed into SteamCMD's own window. The app never sees or stores them.
- Steam's default branch can only be set live on the Steamworks site. The app links you there after an upload.
- Settings are in `%APPDATA%\Hamburger Helper`. Set `HAMBURGER_HOME` to use another folder.
- On Mac and Linux, the first Steam sign-in has to be done in a terminal. The app shows the command. Neither has been tested yet.

## Working on it

```
cargo test
cargo run -- --snap out.png --scene uploading --settle
```

The second command draws a made-up state to an image. The scenes are listed in `src/main.rs`.

## License

[MIT](LICENSE.txt). The open source software inside the app is listed in [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). After changing dependencies, update that file with `python scripts/notices.py`.
