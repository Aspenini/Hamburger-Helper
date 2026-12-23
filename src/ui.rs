//! Everything you see.

use rune::color::hex;
use rune::{Color, Cursor, Cx, El, Icon, ScrollSpec, TextEdit, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Callout, Collapsible, ControlSize, Dialog, Field, IconButton, IconButtonVariant, Kit, PaletteFocus, PaletteSeed,
    Progress, Spinner, Switch, TextInput, Toast, ToastRegion,
};

use crate::app::{App, BuildForm, Job, time_ago};
use crate::model::Game;
use crate::upload::{Step, StepState};

static PLUS: Icon = Icon { name: "hh-plus", view: 16.0, body: r#"<path d="M8 3v10M3 8h10" stroke-linecap="round" stroke-width="1.5" stroke="currentColor"/>"# };
static CROSS: Icon = Icon { name: "hh-cross", view: 16.0, body: r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke-linecap="round" stroke-width="1.5" stroke="currentColor"/>"# };
static CHECK: Icon = Icon { name: "hh-check", view: 16.0, body: r#"<path d="M3.5 8.5l3 3 6-7" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.75" stroke="currentColor"/>"# };
static TRASH: Icon = Icon {
    name: "hh-trash",
    view: 16.0,
    body: r#"<path d="M2.5 4.5h11M6 4.5v-2h4v2M4 4.5l.6 9h6.8l.6-9M6.7 7v4M9.3 7v4" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.25" stroke="currentColor"/>"#,
};
static FOLDER: Icon = Icon {
    name: "hh-folder",
    view: 16.0,
    body: r#"<path d="M2 12.5v-9h4.2l1.5 2H14v7H2Z" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.25" stroke="currentColor"/>"#,
};

/// The light and dark themes, built once.
pub struct Look {
    light: Kit,
    dark: Kit,
}

impl Look {
    pub fn new() -> Look {
        let color = |s: &str| hex(s).unwrap_or(Color::BLACK);
        let kit = |bg, fg, accent| {
            let mut kit = Kit::from_palette_focus(PaletteSeed { bg: color(bg), fg: color(fg), accent: color(accent) }, PaletteFocus::Accent);
            // The stock neutral button nearly disappears on our panels.
            kit.c.bg_button_neutral = kit.c.layer_04;
            (kit.c.knob, kit.c.knob_on) = (Color::WHITE, Color::WHITE);
            (kit.c.depth_top, kit.c.depth_bottom) = (Color::TRANSPARENT, Color::TRANSPARENT);
            kit
        };
        Look { light: kit("#fffaf3", "#2c1c12", "#c2410c"), dark: kit("#1c1511", "#f7ece0", "#fb923c") }
    }
}

/// A little burger, `w` points wide.
fn burger(w: f32) -> El {
    let u = w / 24.0;
    let layer = |width: f32, height: f32, radius: f32, color: &str| {
        el().size(width * u, height * u).radius(radius * u).fill(hex(color).unwrap_or(Color::BLACK))
    };
    col()
        .items_center()
        .gap(1.0 * u)
        .child(layer(21.0, 7.5, 3.7, "#e8a04c"))
        .child(layer(24.0, 2.5, 1.2, "#6fae45"))
        .child(layer(22.0, 4.0, 1.8, "#7a3f22"))
        .child(layer(21.0, 4.0, 1.8, "#e8a04c"))
}

fn small(k: &Kit, s: impl Into<String>) -> El {
    text(s.into()).font(k.ty.text_xsmall).color(k.c.text_muted)
}

fn big(k: &Kit, size: f32) -> TextStyle {
    TextStyle { size, line_height: size * 1.35, ..k.ty.body_medium }
}

fn heading(k: &Kit, s: &str) -> El {
    text(s.to_owned()).font(k.ty.body_medium).color(k.c.text_base)
}

fn panel(k: &Kit) -> El {
    col().padding(16.0).gap(12.0).radius(12.0).fill(k.c.layer_01).border(1.0, k.c.border_muted)
}

fn dot(color: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(color)
}

/// A labelled text field that saves as you type.
fn field(k: &Kit, key: &str, label: &str, hint: &str, edit: &TextEdit, lens: impl for<'a> Fn(&'a mut App) -> Option<&'a mut TextEdit> + 'static) -> El {
    let input = TextInput::new(edit)
        .label(label)
        .placeholder(hint)
        .width(None)
        .spellcheck(false)
        .on_edit_opt(lens)
        .on_change(|s: &mut App, _| s.commit())
        .build(k)
        .key(key.to_owned());
    Field::new().label(label).control(input).build(k).w_full()
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = if cx.system_dark() { &s.look.dark } else { &s.look.light };
    let mut layer = Vec::new();

    let main = match s.game() {
        Some(game) => game_page(s, game, k),
        None => welcome(k),
    };
    accounts(s, k, &mut layer);
    if let Some(job) = &s.job {
        upload_dialog(s, job, k, &mut layer);
    }
    if let Some(game) = s.game() {
        delete_dialog(s, game, k, &mut layer);
    }
    if let Some(notice) = &s.notice {
        let toast = Toast::new("notice", notice.clone()).wrap_title(true).on_close(|s: &mut App| s.notice = None).build(k);
        layer.push(ToastRegion::new().toast(toast).build(k));
    }

    let mut root = row()
        .key("root")
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .on_drop_files(|s: &mut App, files, _| s.add_folders(files))
        .child(sidebar(s, k))
        .child(main);
    for e in layer {
        root = root.child(e);
    }
    root
}

fn sidebar(s: &App, k: &Kit) -> El {
    let mut games = col().key("games").w_full().gap(2.0).grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    for (i, game) in s.config.games.iter().enumerate() {
        let on = i == s.config.selected;
        let name = if game.name.is_empty() { "Untitled game" } else { &game.name };
        games = games.child(
            row()
                .key(format!("game-{i}"))
                .role("button")
                .label(name.to_owned())
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .h(34.0)
                .px(10.0)
                .radius(8.0)
                .items_center()
                .fill(if on { k.c.pressed } else { Color::TRANSPARENT })
                .hover_fill(if on { k.c.pressed } else { k.c.hover })
                .on_press(move |s: &mut App| s.select(i))
                .child(text(name.to_owned()).font(if on { k.ty.body_medium } else { k.ty.body }).color(k.c.text_base).truncate()),
        );
    }
    let account = |name: &str, on: bool| {
        row()
            .items_center()
            .gap(8.0)
            .child(dot(if on { k.c.success.icon } else { k.c.text_faint }))
            .child(small(k, name))
            .child(spacer())
            .child(small(k, if on { "Signed in" } else { "Signed out" }))
    };
    col()
        .key("sidebar")
        .w(220.0)
        .h_full()
        .padding(12.0)
        .gap(12.0)
        .fill(k.c.layer_01)
        .child(row().items_center().gap(10.0).px(6.0).py(6.0).child(burger(24.0)).child(heading(k, "Hamburger Helper")))
        .child(games)
        .child(
            Button::new("Add a game")
                .leading_with(|c| icon(&PLUS, 14.0).color(c))
                .control_size(ControlSize::Large)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    s.add_game("");
                    tx.focus("name", true);
                })
                .build(k)
                .key("add-game")
                .w_full(),
        )
        .child(
            col()
                .key("accounts")
                .role("button")
                .label("Accounts")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(8.0)
                .hover_fill(k.c.hover)
                .on_press(|s: &mut App| s.accounts_open = true)
                .child(text("Accounts").font(k.ty.text_small_medium).color(k.c.text_base))
                .child(account("Steam", s.config.steam_signed_in))
                .child(account("itch.io", s.itch_ok)),
        )
}

fn welcome(k: &Kit) -> El {
    col()
        .grow(1.0)
        .h_full()
        .center()
        .gap(14.0)
        .child(burger(84.0))
        .child(text("Let's get your game out there").font(big(k, 22.0)).color(k.c.text_base))
        .child(text("Drop your exported game folder here, or add a game to start.").font(k.ty.body).color(k.c.text_muted))
        .child(
            Button::new("Add a game")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::ExtraLarge)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    s.add_game("");
                    tx.focus("name", true);
                })
                .build(k)
                .key("welcome-add"),
        )
}

fn game_page(s: &App, game: &Game, k: &Kit) -> El {
    let last = game.last.as_ref().map(|l| {
        let version = if l.version.is_empty() { String::new() } else { format!("{} ", l.version) };
        small(k, format!("Last upload: {version}to {}, {}", l.stores.join(" and "), time_ago(l.unix)))
    });
    let name = TextInput::new(&s.form.name)
        .label("Game name")
        .placeholder("Name your game")
        .plain()
        .width(None)
        .height(36.0)
        .text_style(big(k, 24.0))
        .spellcheck(false)
        .on_edit(|s: &mut App| &mut s.form.name)
        .on_change(|s: &mut App, _| s.commit())
        .build(k)
        .key("name")
        .w_full();
    let header = row()
        .w_full()
        .items_center()
        .gap(12.0)
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(name).children(last))
        .child(
            IconButton::from_el_with(|c| icon(&TRASH, 16.0).color(c))
                .label("Remove this game")
                .help("Remove this game")
                .variant(IconButtonVariant::Ghost)
                .on_press(|s: &mut App| s.confirm_delete = true)
                .build(k)
                .key("delete-game"),
        );

    let body = col()
        .key(format!("page-{}", s.config.selected))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(28.0)
        .pt(24.0)
        .pb(24.0)
        .gap(20.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(header)
        .child(row().w_full().gap(16.0).child(steam_card(s, game, k)).child(itch_card(s, game, k)))
        .child(builds_card(s, game, k));

    col().key("main").grow(1.0).min_w(0.0).h_full().child(body).child(upload_bar(s, game, k))
}

fn store_card(k: &Kit, name: &'static str, on: bool, toggle: fn(&mut App), fields: Vec<El>) -> El {
    let head = row()
        .w_full()
        .items_center()
        .child(heading(k, name))
        .child(spacer())
        .child(Switch::new(on).label(format!("Upload to {name}")).hide_label().on_toggle(toggle).build(k).key(format!("toggle-{name}")));
    let card = panel(k).grow(1.0).min_w(0.0).child(head);
    if on { card.children(fields) } else { card.child(small(k, format!("Not uploading to {name}."))) }
}

fn steam_card(s: &App, game: &Game, k: &Kit) -> El {
    store_card(
        k,
        "Steam",
        game.steam,
        App::toggle_steam,
        vec![
            field(k, "app-id", "App ID", "480, or paste your store link", &s.form.app_id, |s| Some(&mut s.form.app_id)),
            field(k, "branch", "Set live on beta branch (optional)", "Leave empty to just upload", &s.form.branch, |s| Some(&mut s.form.branch)),
        ],
    )
}

fn itch_card(s: &App, game: &Game, k: &Kit) -> El {
    store_card(
        k,
        "itch.io",
        game.itch,
        App::toggle_itch,
        vec![
            field(k, "itch-page", "Game page", "yourname/yourgame, or paste the link", &s.form.itch_page, |s| Some(&mut s.form.itch_page)),
            small(k, "Uploads go live as soon as itch.io finishes processing them.").wrap().w_full(),
        ],
    )
}

fn builds_card(s: &App, game: &Game, k: &Kit) -> El {
    let mut card = panel(k).w_full().child(
        row()
            .w_full()
            .items_center()
            .child(heading(k, "Game folders"))
            .child(spacer())
            .child(small(k, "One for each platform. You can drop them anywhere in this window.")),
    );
    for b in &s.form.builds {
        card = card.child(build_row(b, game, k));
    }
    card = card.child(
        Button::new(if s.form.builds.is_empty() { "Choose your exported game folder" } else { "Add another folder" })
            .leading_with(|c| icon(&PLUS, 14.0).color(c))
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App, tx: &mut Tx| s.pick_folder(None, tx))
            .build(k)
            .key("add-folder")
            .self_start(),
    );
    if !s.form.builds.is_empty() {
        card = card.child(field(k, "skip", "Files to skip", "*.pdb, *.log", &s.form.skip, |s| Some(&mut s.form.skip)));
    }
    card
}

fn build_row(b: &BuildForm, game: &Game, k: &Kit) -> El {
    let id = b.id;
    let missing = !b.folder.is_dir();
    let name = b.folder.file_name().unwrap_or(b.folder.as_os_str()).to_string_lossy().into_owned();
    let place = if missing { "This folder is missing. Click to find it.".to_owned() } else { b.folder.to_string_lossy().into_owned() };
    let folder = row()
        .key(format!("folder-{id}"))
        .role("button")
        .label(format!("Change folder {name}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .padding(8.0)
        .radius(8.0)
        .hover_fill(k.c.hover)
        .on_press(move |s: &mut App, tx: &mut Tx| s.pick_folder(Some(id), tx))
        .child(icon(&FOLDER, 18.0).color(if missing { k.c.danger.icon } else { k.c.icon_accent }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(k.ty.body_medium).color(k.c.text_base).truncate())
                .child(small(k, place).color(if missing { k.c.danger.fg } else { k.c.text_muted }).truncate_middle()),
        );
    let mut line = row().key(format!("build-{id}")).w_full().items_end().gap(10.0).child(folder);
    if game.steam {
        line = line.child(el().w(110.0).child(field(k, &format!("depot-{id}"), "Steam depot", "481", &b.depot, move |s| {
            s.build_form(id).map(|b| &mut b.depot)
        })));
    }
    if game.itch {
        line = line.child(el().w(130.0).child(field(k, &format!("channel-{id}"), "itch.io channel", "windows", &b.channel, move |s| {
            s.build_form(id).map(|b| &mut b.channel)
        })));
    }
    line.child(
        IconButton::from_el_with(|c| icon(&CROSS, 14.0).color(c))
            .label("Remove folder")
            .help("Remove from this list. Your files stay put.")
            .variant(IconButtonVariant::Ghost)
            .on_press(move |s: &mut App| s.remove_build(id))
            .build(k)
            .key(format!("remove-{id}")),
    )
}

fn upload_bar(s: &App, game: &Game, k: &Kit) -> El {
    let version = TextInput::new(&s.form.version)
        .label("Version")
        .placeholder("Version, like 1.0.2")
        .width(Some(200.0))
        .height(36.0)
        .spellcheck(false)
        .on_edit(|s: &mut App| &mut s.form.version)
        .on_change(|s: &mut App, _| s.commit())
        .on_submit(|s: &mut App, _| s.upload())
        .build(k)
        .key("version");
    let stores = game.stores();
    let label = match (s.test_run, stores.is_empty()) {
        (_, true) => "Upload".to_owned(),
        (true, _) => format!("Test {}", stores.join(" + ")),
        (false, _) => format!("Upload to {}", stores.join(" + ")),
    };
    let bar = row()
        .w_full()
        .items_center()
        .gap(16.0)
        .child(version)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .help("Checks everything without uploading")
                .child(Switch::new(s.test_run).label("Test run").hide_label().on_toggle(|s: &mut App| s.test_run = !s.test_run).build(k).key("test-run"))
                .child(text("Test run").font(k.ty.text_small).color(k.c.text_base)),
        )
        .child(spacer())
        .child(
            Button::new(label)
                .variant(ButtonVariant::Submit)
                .skin_with({
                    let (fill, ink) = (k.c.bg_accent, k.c.bg_base);
                    move |skin| skin.fill(fill).ink(ink)
                })
                .control_size(ControlSize::ExtraLarge)
                .on_press(|s: &mut App| s.upload())
                .build(k)
                .key("upload"),
        );
    let mut wrap = col().key("bar").w_full().px(28.0).py(16.0).gap(12.0).fill(k.c.layer_01).border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted);
    let problems = if s.show_problems { s.problems() } else { Vec::new() };
    if !problems.is_empty() {
        let mut list = col().w_full().gap(4.0);
        for p in problems {
            list = list.child(text(p).font(k.ty.text_small).color(k.c.text_base).wrap().w_full());
        }
        wrap = wrap.child(Callout::warning().title("Almost ready").child(list).build(k).key("problems").w_full());
    }
    wrap.child(bar)
}

fn accounts(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let error = |e: &Option<String>| e.as_ref().map(|e| text(e.clone()).font(k.ty.text_small).color(k.c.danger.fg).wrap().w_full());
    let status = |on: bool| row().items_center().gap(6.0).child(dot(if on { k.c.success.icon } else { k.c.text_faint })).child(small(k, if on { "Signed in" } else { "Signed out" }));
    let busy = |label: &str| row().items_center().gap(8.0).child(Spinner::new().size(14.0).build(k)).child(small(k, label));

    let user = TextInput::new(&s.steam_user)
        .label("Steam account name")
        .placeholder("Steam account name")
        .width(None)
        .spellcheck(false)
        .on_edit(|s: &mut App| &mut s.steam_user)
        .on_submit(|s: &mut App, _| s.steam_sign_in())
        .build(k)
        .key("steam-user");
    let steam_on = s.config.steam_signed_in && s.steam_user.text.trim() == s.config.steam_user;
    let steam = panel(k)
        .w_full()
        .child(row().w_full().items_center().child(heading(k, "Steam")).child(spacer()).child(status(s.config.steam_signed_in)))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(el().grow(1.0).min_w(0.0).child(user.w_full()))
                .child(
                    Button::new(if steam_on { "Check again" } else { "Sign in" })
                        .variant(if steam_on { ButtonVariant::Neutral } else { ButtonVariant::Contrast })
                        .disabled(s.steam_busy)
                        .on_press(|s: &mut App| s.steam_sign_in())
                        .build(k)
                        .key("steam-sign-in"),
                ),
        )
        .child(if s.steam_busy {
            busy("When the Steam window opens, type your password there.")
        } else {
            small(k, "Steam opens its own window for your password, so this app never sees it. If you use Steam Guard, approve the sign-in on your phone.").wrap().w_full()
        })
        .children(error(&s.steam_error));

    let waiting = s.itch_busy.is_some();
    let itch_button = if s.itch_ok {
        Button::new("Switch account").on_press(|s: &mut App| s.itch_switch())
    } else {
        Button::new("Sign in").variant(ButtonVariant::Contrast).on_press(|s: &mut App| s.itch_sign_in())
    };
    let itch = panel(k)
        .w_full()
        .child(row().w_full().items_center().child(heading(k, "itch.io")).child(spacer()).child(status(s.itch_ok)))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(el().grow(1.0).min_w(0.0).child(if waiting {
                    busy("Finish signing in in your browser.")
                } else {
                    small(k, "Opens itch.io in your browser.")
                }))
                .child(itch_button.disabled(waiting).build(k).key("itch-sign-in")),
        )
        .children(error(&s.itch_error));

    Dialog::new("accounts-dialog", "Accounts")
        .width(460.0)
        .fit()
        .open(s.accounts_open)
        .on_close(App::close_accounts)
        .child(col().w_full().px(16.0).pb(16.0).gap(12.0).child(steam).child(itch))
        .build(k, layer);
}

fn delete_dialog(s: &App, game: &Game, k: &Kit, layer: &mut Vec<El>) {
    let name = if game.name.is_empty() { "this game" } else { &game.name };
    let actions = row()
        .w_full()
        .padding(16.0)
        .gap(8.0)
        .justify_end()
        .child(Button::new("Keep it").on_press(|s: &mut App| s.confirm_delete = false).build(k).key("keep"))
        .child(Button::new("Remove").variant(ButtonVariant::Danger).on_press(|s: &mut App| s.delete_game()).build(k).key("confirm-delete"));
    Dialog::alert("delete-dialog", format!("Remove {name}?"))
        .description("This only removes it from Hamburger Helper. Your files and store pages aren't touched.")
        .width(420.0)
        .fit()
        .open(s.confirm_delete)
        .on_close(|s: &mut App| s.confirm_delete = false)
        .child(actions)
        .build(k, layer);
}

fn step_row(i: usize, step: &Step, k: &Kit) -> El {
    let badge = |i: &'static Icon, c: Color| el().size(20.0, 20.0).center().child(icon(i, 16.0).color(c));
    let (lead, detail, color) = match &step.state {
        StepState::Waiting => (badge_dot(k), "Waiting".to_owned(), k.c.text_muted),
        StepState::Running(_) => (el().size(20.0, 20.0).center().child(Spinner::new().size(16.0).build(k)), step.detail.clone(), k.c.text_muted),
        StepState::Done => (badge(&CHECK, k.c.success.icon), step.detail.clone(), k.c.text_muted),
        StepState::Failed(e) => (badge(&CROSS, k.c.danger.icon), e.clone(), k.c.danger.fg),
        StepState::Cancelled => (badge(&CROSS, k.c.text_faint), "Cancelled".to_owned(), k.c.text_muted),
    };
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(heading(k, &step.title))
        .child(text(detail).font(k.ty.text_small).color(color).wrap().w_full());
    if let StepState::Running(progress) = step.state {
        info = info.child(Progress::new(progress).height(6.0).color(k.c.bg_accent).build(k).w_full());
    }
    row().key(format!("step-{i}")).w_full().gap(12.0).child(lead).child(info)
}

fn badge_dot(k: &Kit) -> El {
    el().size(20.0, 20.0).center().child(dot(k.c.text_faint))
}

fn upload_dialog(s: &App, job: &Job, k: &Kit, layer: &mut Vec<El>) {
    let game = &job.plan.game;
    let name = if game.name.is_empty() { "your game" } else { &game.name };
    let title = match (job.finished, job.all_done(), job.plan.test_run) {
        (false, _, true) => format!("Testing {name}"),
        (false, _, false) => format!("Uploading {name}"),
        (true, true, true) => "Test passed".into(),
        (true, true, false) => "Order up!".into(),
        (true, false, _) if job.cancel.load(std::sync::atomic::Ordering::Relaxed) => "Cancelled".into(),
        (true, false, _) => "That didn't all work".into(),
    };
    let mut body = col().w_full().px(16.0).pb(16.0).gap(16.0);
    for (i, step) in job.steps.iter().enumerate() {
        body = body.child(step_row(i, step, k));
    }
    let log = col()
        .key("log")
        .w_full()
        .h(180.0)
        .padding(10.0)
        .radius(8.0)
        .fill(k.c.bg_deep)
        .scroll(ScrollSpec { stick_bottom: true })
        .child(text(job.log.join("\n")).font(k.ty.mono).color(k.c.text_muted).wrap().w_full().selectable(true));
    body = body.child(Collapsible::new("Log", s.show_log).key("log-toggle").arrow_always().on_toggle(|s: &mut App| s.show_log = !s.show_log).child(log).build(k).w_full());

    let mut actions = row().w_full().gap(8.0).justify_end();
    if job.finished {
        let done = |prefix: &str| job.steps.iter().any(|s| s.title.starts_with(prefix) && s.state == StepState::Done);
        if !job.plan.test_run && done("Steam") {
            let url = format!("https://partner.steamgames.com/apps/builds/{}", game.app_id);
            actions = actions.child(link("Open Steam builds", "open-steam", url, k));
        }
        if !job.plan.test_run
            && done("itch.io")
            && let Some((user, page)) = game.itch_page.split_once('/')
        {
            actions = actions.child(link("Open itch.io page", "open-itch", format!("https://{user}.itch.io/{page}"), k));
        }
        actions = actions.child(Button::new("Done").variant(ButtonVariant::Contrast).on_press(App::close_job).build(k).key("job-close"));
    } else {
        let label = if job.cancelling() { "Cancelling" } else { "Cancel" };
        actions = actions.child(Button::new(label).disabled(job.cancelling()).on_press(App::cancel_upload).build(k).key("job-cancel"));
    }
    Dialog::new("upload-dialog", title)
        .width(520.0)
        .fit()
        .click_outside(false)
        .close_button(job.finished)
        .close_disabled(!job.finished)
        .open(true)
        .on_close(App::close_job)
        .child(body.child(actions))
        .build(k, layer);
}

fn link(label: &str, key: &str, url: String, k: &Kit) -> El {
    Button::new(label)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Err(e) = tx.open_url(&url) {
                s.notice = Some(format!("Couldn't open your browser: {e}"));
            }
        })
        .build(k)
        .key(key.to_owned())
}
