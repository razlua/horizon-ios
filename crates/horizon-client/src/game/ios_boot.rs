//! iOS: what runs before the game. The system ends an app that takes too long to start, and the
//! first start unpacks the resources (entry.rs) for longer than that; and with no launcher, the
//! game signs the player in itself (ios_account.rs). So the event loop starts at once with a
//! screen of its own (`horizon_client::ios_screen`), the unpacking and the sign-in run on threads
//! beside it, and the game starts inside the running loop when both are done: `run_loading`
//! hands its app over instead of opening a loop.

use super::ios_account::{self, Poll};
use super::*;
use horizon_client::ios_screen::{Action, Screen};
use std::cell::RefCell;
use std::sync::Mutex;
use winit::event::TouchPhase;

thread_local! {
    /// `Some` while the loop of `run_after` waits for the game's app, then the app itself.
    static HANDED: RefCell<Option<Option<App>>> = const { RefCell::new(None) };
}

/// The first start's unpacking: files done and in all (entry.rs), for the progress bar.
pub static UNPACKED: [std::sync::atomic::AtomicUsize; 2] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 2];

/// The signed-in session for `Options::read`, taken once.
static SESSION: Mutex<Option<String>> = Mutex::new(None);

/// The session the sign-in made, if any (`Options::read`).
pub(super) fn take_session() -> Option<String> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// `run_loading`'s app: kept for the loop that already runs (`None`), or given back to open one.
pub(super) fn hand_over(app: App) -> Option<App> {
    HANDED.with(|handed| match &mut *handed.borrow_mut() {
        Some(kept) => {
            *kept = Some(app);
            None
        }
        None => Some(app),
    })
}

/// Where the sign-in stands.
#[derive(Clone, Debug, PartialEq)]
enum Account {
    /// The saved accounts, to play as one; `removing` while the buttons remove them.
    Choose { removing: bool },
    /// Signing a saved account in again.
    Resuming(String),
    /// Asking Microsoft for a code.
    Asking,
    /// Waiting for the player at Microsoft's page.
    Code { code: String, uri: String, link: String },
    /// Signed in: the session.
    Signed { name: String, session: String },
    /// It failed; the player retries, goes back or plays offline.
    Failed(String),
    /// Choosing the offline name: the one kept, or the one being typed.
    OfflineName {
        name: String,
        editing: bool,
        problem: Option<String>,
    },
    /// Offline, by the player's choice.
    Offline,
}

/// The on-device setup of the game files (ios_setup.rs), when the app carries none.
#[derive(Clone, Debug, PartialEq)]
enum Setup {
    /// The files are there (prepared, or unpacked from the app).
    NotNeeded,
    /// Waiting for a Microsoft sign-in: the files come with an account that owns the game.
    Waiting,
    Running,
    Failed(String),
    Done,
}

/// What the threads and the screen share.
struct Shared {
    unpacking: bool,
    setup: Setup,
    account: Account,
    /// The saved accounts, the one played last first.
    accounts: Vec<ios_account::Saved>,
    /// Counts the sign-ins started: one that is no longer the latest stops and changes nothing.
    attempt: u64,
    /// Counts up at each change, for the screen to draw again.
    version: u64,
    /// A newer build that is out, from `ios_update`.
    newer: Option<super::ios_update::Newer>,
    /// The launcher's skin changer: its last upload.
    skin: Option<SkinUpload>,
}

/// Where the skin changer's upload stands: "working", "done" or "failed" (with why).
struct SkinUpload {
    status: &'static str,
    message: Option<String>,
}

type State = Arc<Mutex<Shared>>;

fn update(state: &State, f: impl FnOnce(&mut Shared)) {
    let mut shared = state.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut shared);
    shared.version += 1;
}

/// Whether sign-in `attempt` is still the one the player wants.
fn current(state: &State, attempt: u64) -> bool {
    state.lock().unwrap_or_else(|e| e.into_inner()).attempt == attempt
}

/// Sets the account state, if `attempt` is still the latest sign-in.
fn settle(state: &State, attempt: u64, account: Account) {
    update(state, |s| {
        if s.attempt == attempt {
            s.account = account;
        }
    });
}

/// A new sign-in: the ones before it stop.
fn begin_attempt(state: &State, account: Account) -> u64 {
    let mut attempt = 0;
    update(state, |s| {
        s.attempt += 1;
        attempt = s.attempt;
        s.account = account;
    });
    attempt
}

fn signed_in(state: &State, attempt: u64, signed: ios_account::Signed) {
    if !current(state, attempt) {
        return;
    }
    ios_account::save(&signed);
    log::info!("Horizon iOS: signed in as {}", signed.name);
    let session = signed.session_json();
    let accounts = ios_account::saved();
    update(state, |s| {
        if s.attempt == attempt {
            s.accounts = accounts;
            s.account = Account::Signed {
                name: signed.name,
                session,
            };
        }
    });
}

/// Signs a saved account in again, on a thread of its own.
fn resume(state: State, attempt: u64, saved: ios_account::Saved) {
    match ios_account::resume(&saved) {
        Ok(signed) => signed_in(&state, attempt, signed),
        Err(e) => {
            log::warn!("Horizon iOS: the saved sign-in of {} did not work: {e}", saved.name);
            // A refused token is gone for good; no network keeps it for the next start.
            if !e.starts_with("no connection") {
                ios_account::forget(&saved);
                let accounts = ios_account::saved();
                update(&state, |s| s.accounts = accounts);
            }
            settle(&state, attempt, Account::Failed(e));
        }
    }
}

/// Signs a new account in with a device code, on a thread of its own.
fn sign_in_new(state: State, attempt: u64) {
    let code = match ios_account::begin() {
        Ok(code) => code,
        Err(e) => {
            log::warn!("Horizon iOS: {e}");
            return settle(&state, attempt, Account::Failed(e));
        }
    };
    settle(
        &state,
        attempt,
        Account::Code {
            code: code.user_code.clone(),
            uri: code.verification_uri.clone(),
            link: code.link(),
        },
    );
    let deadline = Instant::now() + code.expires_in;
    let mut interval = code.interval;
    let outcome = loop {
        std::thread::sleep(interval);
        if !current(&state, attempt) {
            return;
        }
        if Instant::now() > deadline {
            break Err("The code expired.".to_owned());
        }
        match ios_account::poll(&code) {
            Ok(Poll::Pending) => {}
            Ok(Poll::SlowDown) => interval += Duration::from_secs(5),
            Ok(Poll::Done(access, refresh)) => break ios_account::minecraft(&access, refresh),
            // The app was in the background (Safari): the connection can drop. Look again.
            Err(e) if e.starts_with("no connection") => {}
            Err(e) => break Err(e),
        }
    };
    match outcome {
        Ok(signed) => signed_in(&state, attempt, signed),
        Err(e) => {
            log::warn!("Horizon iOS: sign-in failed: {e}");
            settle(&state, attempt, Account::Failed(e));
        }
    }
}

/// The settings the launcher's Settings tab shows, from the game's own files: `options.txt`,
/// Horizon's graphics settings beside it, and Extra Settings (`ios-settings.txt`).
fn launcher_settings() -> serde_json::Value {
    use horizon_client::ios_extras;
    // The chosen profile's settings (ios_instances.rs).
    let settings = horizon_client::settings::Settings::load(&super::ios_instances::options_path());
    let extras: Vec<_> = ios_extras::ITEMS
        .iter()
        .map(|&item| serde_json::json!({ "label": ios_extras::label(item), "help": ios_extras::help(item) }))
        .collect();
    serde_json::json!({
        "render_distance": settings.render_distance,
        "max_fps": settings.max_fps,
        "battery": settings.horizon.battery,
        "resolution_scale": settings.horizon.resolution_scale,
        "show_fps": settings.horizon.overlay != horizon_client::graphics::Overlay::Off,
        "extras": extras,
    })
}

/// The Mods tab: the native mods built into the app (`native-mods.json` in the bundle, written
/// by tools/ios/native-mods.py), the content mods in the game folder's `horizon-mods`, and the
/// resource and shader packs beside them, each with whether it is on. On and off are kept where
/// the game reads them when Play starts it: `horizon-mods.txt` in the game folder.
fn launcher_mods() -> serde_json::Value {
    use horizon_client::mod_list::{self, ModList};
    use serde_json::json;
    let game = std::env::current_dir().unwrap_or_default();
    let list = ModList::load(&game);
    let built_in: Vec<serde_json::Value> = built_in_mods()
        .into_iter()
        .map(|mut m| {
            let on = m["id"].as_str().is_some_and(|id| !list.native_off(id));
            m["on"] = json!(on);
            m
        })
        .collect();
    let content: Vec<serde_json::Value> = horizon_mods::find(&game.join(mod_list::DIR))
        .iter()
        .map(|path| {
            let file = relative(&game, path);
            match horizon_mods::Package::read(path) {
                Ok(p) => json!({
                    "id": p.manifest.id,
                    "name": p.manifest.name,
                    "version": p.manifest.version,
                    "file": file,
                    "on": list.enabled.contains(&p.manifest.id),
                }),
                Err(e) => json!({ "file": file, "name": file, "problem": e, "on": false }),
            }
        })
        .collect();
    let packs = |dir: &str| -> Vec<serde_json::Value> {
        let mut names: Vec<String> = std::fs::read_dir(game.join(dir))
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        names
            .into_iter()
            .map(|n| json!({ "name": n, "file": format!("{dir}/{n}") }))
            .collect()
    };
    json!({
        "built_in": built_in,
        "content": content,
        "resource_packs": packs("resourcepacks"),
        "shader_packs": packs("shaderpacks"),
    })
}

/// The native mods the app is built with, from the bundle's `native-mods.json` (none in a build
/// without them).
fn built_in_mods() -> Vec<serde_json::Value> {
    static MODS: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
    MODS.get_or_init(|| {
        let path = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("native-mods.json")));
        path.and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    })
    .clone()
}

/// `path` under the game folder, with `/`, for the launcher.
fn relative(game: &std::path::Path, path: &std::path::Path) -> String {
    path.strip_prefix(game)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The pairing file Refresh now uses: the first `.mobiledevicepairing` or `.plist` in the game
/// folder's `pairing` (Files > Ferrite > pairing), which is made here so the player can find it.
fn pairing_file() -> Option<std::path::PathBuf> {
    let documents = std::env::current_dir().ok()?;
    let dir = documents.join("pairing");
    let _ = std::fs::create_dir_all(&dir);
    // The pairing folder first, then its folders (a copy that brought its own), then the
    // game folder itself: the Files app renames files on the way in (".txt", "(1)", no ending),
    // so a pairing file is known by what it holds, not by its name.
    let mut places = vec![dir.clone()];
    places.extend(subfolders(&dir));
    places.push(documents);
    let found = places.iter().find_map(|place| {
        let mut files: Vec<_> = std::fs::read_dir(place)
            .ok()?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.is_file() && is_pairing_file(path))
            .collect();
        files.sort();
        files.into_iter().next()
    });
    if found.is_none() {
        static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let names: Vec<String> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect();
            log::info!("Horizon iOS: no pairing file; {} holds {names:?}", dir.display());
        }
    }
    found
}

fn subfolders(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect()
}

/// A pairing file (jitterbugpair's, iloader's): a property list under 64 KB with the iPhone's
/// pairing keys, in XML or binary.
fn is_pairing_file(path: &std::path::Path) -> bool {
    if std::fs::metadata(path).map_or(true, |m| m.len() > 64 * 1024) {
        return false;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let holds = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    (bytes.starts_with(b"bplist") || holds(b"<plist"))
        && holds(b"HostPrivateKey")
        && holds(b"DeviceCertificate")
}

/// The folder the game will take as its player folder when Play starts it: the chosen
/// profile's, else the game folder's.
fn profile_dir() -> std::path::PathBuf {
    super::ios_instances::player_dir().unwrap_or_else(horizon_client::logging::player_dir)
}

/// Starts a thread for a sign-in.
fn spawn(name: &str, job: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(job) {
        log::warn!("Horizon iOS: no {name} thread: {e}");
    }
}

struct Boot {
    state: State,
    drawn: u64,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    gui: Option<UiResources>,
    /// The pointer in physical pixels.
    pointer: (f64, f64),
    hidden: bool,
    app: Option<App>,
    failed: bool,
    /// The setup's downloads.
    progress: Arc<super::ios_setup::Progress>,
    /// The screen is kept on (while the setup downloads).
    awake: bool,
    /// The SwiftUI launcher is over this screen (`horizon_threads::ios_launcher`), which then
    /// isn't drawn.
    launcher: bool,
    /// The state version the launcher was last sent (`launcher_state`).
    sent: u64,
}

/// Opens the event loop, unpacks (`job`) or sets the game files up (`setup`) and signs in beside
/// it, and starts the game when both are done.
pub fn run_after(job: Option<Box<dyn FnOnce() + Send>>, setup: bool) -> super::Result<()> {
    let accounts = ios_account::saved();
    let first = accounts.is_empty();
    let state: State = Arc::new(Mutex::new(Shared {
        setup: if setup { Setup::Waiting } else { Setup::NotNeeded },
        unpacking: job.is_some(),
        account: Account::Choose { removing: false },
        accounts,
        attempt: 0,
        version: 1,
        newer: None,
        skin: None,
    }));
    let checking = state.clone();
    spawn("Update check", move || {
        if let Some(newer) = super::ios_update::newer() {
            log::info!("Horizon iOS: version {} is out", newer.version);
            update(&checking, |s| s.newer = Some(newer));
        }
    });
    if let Some(job) = job {
        let unpacked = state.clone();
        std::thread::Builder::new()
            .name("Unpacking resources".into())
            .spawn(move || {
                job();
                update(&unpacked, |s| s.unpacking = false);
            })?;
    }
    // No saved account: straight to the sign-in.
    if first {
        let attempt = begin_attempt(&state, Account::Asking);
        let signing = state.clone();
        spawn("Sign-in", move || sign_in_new(signing, attempt));
    }
    let mut boot = Boot {
        state,
        drawn: 0,
        window: None,
        renderer: None,
        gui: None,
        pointer: (0.0, 0.0),
        hidden: false,
        app: None,
        failed: false,
        progress: Arc::default(),
        awake: false,
        launcher: false,
        sent: 0,
    };
    EventLoop::new()?.run_app(&mut boot)?;
    Ok(())
}

impl Boot {
    fn size(&self) -> [u32; 2] {
        self.renderer
            .as_ref()
            .map_or([1280, 720], |r| [r.config.width, r.config.height])
    }

    fn screen(&self) -> Screen {
        use horizon_client::ios_screen::Look;
        let shared = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let unpacking = shared
            .unpacking
            .then(|| "Unpacking your game files. This first start takes a minute.".to_owned());
        let [done, total] = UNPACKED
            .each_ref()
            .map(|v| v.load(std::sync::atomic::Ordering::Relaxed));
        let progress = (shared.unpacking && total > 0).then(|| done as f32 / total as f32);
        let mut screen = Screen {
            title: "Ferrite".into(),
            status: unpacking.clone(),
            progress,
            ..Default::default()
        };
        let back = !shared.accounts.is_empty();
        let button = |label: &str, action, look| (label.to_owned(), action, look);
        match &shared.account {
            Account::Choose { removing } => {
                screen.title = "Choose an account".into();
                if *removing {
                    screen.lines = vec!["Tap an account to remove it from this iPhone.".into()];
                    for (i, a) in shared.accounts.iter().enumerate() {
                        screen.buttons.push((
                            format!("Remove {}", a.name),
                            Action::Remove(i),
                            Look::Danger,
                        ));
                    }
                    screen.buttons.push(button("Done", Action::RemoveMode, Look::Plain));
                } else {
                    screen.lines =
                        vec!["Play as one of your Microsoft accounts, or add another.".into()];
                    for (i, a) in shared.accounts.iter().enumerate() {
                        let look = if i == 0 { Look::Primary } else { Look::Plain };
                        screen.buttons.push((a.name.clone(), Action::Play(i), look));
                    }
                    screen.buttons.push(button("Add account", Action::AddAccount, Look::Plain));
                    screen
                        .buttons
                        .push(button("Remove an account", Action::RemoveMode, Look::Plain));
                    screen.buttons.push(button("Play offline", Action::Offline, Look::Plain));
                }
                if let Some(newer) = &shared.newer {
                    let installed = horizon_threads::ios_bundle::info("CFBundleShortVersionString")
                        .unwrap_or_else(|| "an older one".into());
                    let version = &newer.version;
                    screen.lines.push(String::new());
                    // With SideStore or AltStore, one tap installs it; else the download page.
                    let (line, label) = match super::ios_update::installer() {
                        Some(name) => (
                            format!(
                                "Update available: version {version} is out (you have \
                                 {installed}). {name} installs it over this app; your worlds \
                                 and sign-ins stay."
                            ),
                            format!("Update with {name}"),
                        ),
                        None => (
                            format!(
                                "Update available: version {version} is out (you have \
                                 {installed}). Download it and sideload it over this app; your \
                                 worlds and sign-ins stay."
                            ),
                            "Get the update".to_owned(),
                        ),
                    };
                    screen.lines.push(line);
                    screen.buttons.push((label, Action::GetUpdate, Look::Primary));
                }
            }
            Account::Resuming(name) => {
                screen.lines = vec![format!("Signing in as {name}...")];
                screen.buttons.push(button("Back", Action::Back, Look::Plain));
            }
            Account::Asking => {
                screen.lines = vec!["Connecting to Microsoft...".into()];
                if back {
                    screen.buttons.push(button("Back", Action::Back, Look::Plain));
                }
                screen.buttons.push(button("Play offline", Action::Offline, Look::Plain));
            }
            Account::Code { code, uri, .. } => {
                screen.title = "Sign in with Microsoft".into();
                screen.lines = vec![
                    "Tap Open sign-in page and sign in with the Microsoft account that owns \
                     Minecraft: Java Edition, then come back here."
                        .into(),
                    format!("Or open {uri} on any device and enter this code:"),
                ];
                screen.code = Some(code.clone());
                screen
                    .buttons
                    .push(button("Open sign-in page", Action::OpenLink, Look::Primary));
                if back {
                    screen.buttons.push(button("Back", Action::Back, Look::Plain));
                }
                screen.buttons.push(button("Play offline", Action::Offline, Look::Plain));
                screen.status = unpacking.or(Some("Waiting for you to sign in...".into()));
            }
            Account::Signed { name, .. } => {
                screen.lines = vec![format!("Signed in as {name}.")];
                screen.status = unpacking.or(Some("Starting...".into()));
            }
            Account::Failed(why) => {
                screen.title = "Sign-in did not work".into();
                screen.lines = vec![why.clone()];
                screen.buttons.push(button("Try again", Action::Retry, Look::Primary));
                if back {
                    screen.buttons.push(button("Back", Action::Back, Look::Plain));
                }
                screen.buttons.push(button("Play offline", Action::Offline, Look::Plain));
            }
            Account::OfflineName {
                name,
                editing,
                problem,
            } => {
                screen.title = "Play offline".into();
                screen.lines = vec![
                    "Your name in single player and on offline-mode (cracked) servers: 3 to 16 \
                     letters, numbers or _."
                        .into(),
                ];
                screen.code = Some(if *editing {
                    format!("{name}_")
                } else {
                    name.clone()
                });
                if *editing {
                    screen.buttons.push(button("Done", Action::ChangeName, Look::Primary));
                } else {
                    screen.buttons.push(button("Play", Action::PlayOffline, Look::Primary));
                    screen.buttons.push(button("Change name", Action::ChangeName, Look::Plain));
                    screen.buttons.push(button("Back", Action::Back, Look::Plain));
                }
                screen.status = problem.clone().or(unpacking);
            }
            Account::Offline => {
                screen.lines = vec!["Playing offline.".into()];
                screen.status = unpacking.or(Some("Starting...".into()));
            }
        }
        // The game files' setup takes the screen once it runs, or when it can't yet.
        use std::sync::atomic::Ordering::Relaxed;
        match (&shared.setup, &shared.account) {
            (Setup::Running | Setup::Waiting, Account::Signed { .. }) => {
                let (done, total) = (self.progress.done.load(Relaxed), self.progress.total.load(Relaxed));
                let stage = self.progress.stage.lock().unwrap_or_else(|e| e.into_inner()).clone();
                screen.title = "Getting the game files".into();
                screen.lines = vec![
                    "Ferrite downloads your Minecraft 26.3 from Mojang (about 520 MB) and its own \
                     tables, and sets them up. This happens once. Keep Ferrite open, on Wi-Fi."
                        .into(),
                ];
                screen.code = None;
                screen.buttons.clear();
                let mb = |bytes: u64| bytes as f64 / 1_000_000.0;
                screen.status = Some(if total > 0 {
                    format!("{stage}: {:.1} of {:.1} MB", mb(done), mb(total))
                } else if stage.is_empty() {
                    "Starting the download...".to_owned()
                } else {
                    format!("{stage}...")
                });
                screen.progress = Some(if total > 0 { done as f32 / total as f32 } else { 0.0 });
            }
            (Setup::Failed(why), _) => {
                screen.title = "The download stopped".into();
                screen.lines = vec![why.clone(), "Try again goes on where it stopped.".into()];
                screen.code = None;
                screen.buttons = vec![button("Try again", Action::RetrySetup, Look::Primary)];
                screen.status = None;
                screen.progress = None;
            }
            (Setup::Waiting, Account::Offline) => {
                screen.title = "Sign in once first".into();
                screen.lines = vec![
                    "Ferrite downloads the game files from Mojang with a Microsoft account that \
                     owns Minecraft: Java Edition. Sign in once; after that you can play offline \
                     too."
                        .into(),
                ];
                screen.buttons = vec![button("Sign in", Action::Back, Look::Primary)];
                screen.status = None;
            }
            _ => {}
        }
        screen
    }

    /// A key while the offline name is being typed: letters, digits and _ go in, Backspace
    /// takes one out, return finishes.
    fn type_name(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key, NamedKey};
        let mut finished = false;
        update(&self.state, |s| {
            let Account::OfflineName {
                name,
                editing: editing @ true,
                problem,
            } = &mut s.account
            else {
                return;
            };
            *problem = None;
            match key {
                Key::Named(NamedKey::Backspace) => {
                    name.pop();
                }
                Key::Named(NamedKey::Enter) => {
                    *editing = false;
                    finished = true;
                }
                Key::Character(text) if text == "\n" || text == "\r" => {
                    *editing = false;
                    finished = true;
                }
                Key::Character(text) => {
                    for c in text.chars() {
                        if (c.is_ascii_alphanumeric() || c == '_') && name.len() < 16 {
                            name.push(c);
                        }
                    }
                }
                _ => {}
            }
        });
        if finished && let Some(window) = &self.window {
            window.set_ime_allowed(false);
        }
        self.drawn = 0;
    }

    /// Starts the game files' setup (ios_setup.rs) on a thread of its own.
    fn start_setup(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        update(&self.state, |s| s.setup = Setup::Running);
        self.progress.done.store(0, Relaxed);
        self.progress.total.store(0, Relaxed);
        self.progress.cancel.store(false, Relaxed);
        let (state, progress) = (self.state.clone(), self.progress.clone());
        spawn("Game files", move || {
            let resources = std::env::current_dir()
                .map(|d| d.join("resources"))
                .unwrap_or_else(|_| "resources".into());
            let work = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default()
                .join("Library/Caches/horizon-setup");
            let result = super::ios_setup::run(&resources, &work, &progress);
            if let Err(e) = &result {
                log::warn!("Horizon setup: {e}");
            }
            update(&state, |s| {
                s.setup = match result {
                    Ok(()) => Setup::Done,
                    Err(e) => Setup::Failed(e),
                }
            });
        });
    }

    fn with_ui<R>(
        &self,
        batch: &mut HudBatch,
        f: impl FnOnce(&mut horizon_client::ui_theme::Ui) -> R,
    ) -> Option<R> {
        let gui = self.gui.as_ref()?;
        let cursor = (
            self.pointer.0 as f32 / batch.scale,
            self.pointer.1 as f32 / batch.scale,
        );
        let mut ui = horizon_client::ui_theme::Ui::new(&gui.atlas, batch, cursor);
        let result = f(&mut ui);
        ui.finish();
        Some(result)
    }

    fn draw(&mut self) {
        if self.hidden {
            return;
        }
        let screen = self.screen();
        let mut batch = HudBatch::new(self.size());
        if self.with_ui(&mut batch, |ui| screen.draw(ui)).is_none() {
            return;
        }
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        match renderer.render(&loading_frame(&batch)) {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => log::warn!("Horizon: frame failed: {e}"),
        }
        // Not shown: the glyphs it rasterized never reached the atlas, so draw again.
        horizon_client::ui_theme::reset_atlas();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn click(&mut self, event_loop: &ActiveEventLoop) {
        let screen = self.screen();
        let mut batch = HudBatch::new(self.size());
        let Some(Some(action)) = self.with_ui(&mut batch, |ui| screen.click(ui)) else {
            return;
        };
        let _ = event_loop;
        self.act(action);
    }

    /// What a button does: tapped on this screen, or in the SwiftUI launcher.
    fn act(&mut self, action: Action) {
        let state = self.state.clone();
        let account = |i: usize| {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .accounts
                .get(i)
                .cloned()
        };
        match action {
            Action::OpenLink => {
                let link = match &state.lock().unwrap_or_else(|e| e.into_inner()).account {
                    Account::Code { link, .. } => Some(link.clone()),
                    _ => None,
                };
                if let Some(link) = link
                    && !horizon_threads::ios_url::open_url(&link)
                {
                    log::warn!("Horizon iOS: could not open the sign-in page");
                }
            }
            Action::Retry | Action::AddAccount => {
                let attempt = begin_attempt(&state, Account::Asking);
                spawn("Sign-in", move || sign_in_new(state, attempt));
            }
            Action::Play(i) => {
                if let Some(saved) = account(i) {
                    let attempt = begin_attempt(&state, Account::Resuming(saved.name.clone()));
                    spawn("Sign-in", move || resume(state, attempt, saved));
                }
            }
            Action::RemoveMode => update(&state, |s| {
                if let Account::Choose { removing } = &mut s.account {
                    *removing = !*removing;
                }
            }),
            Action::Remove(i) => {
                if let Some(saved) = account(i) {
                    ios_account::forget(&saved);
                    let accounts = ios_account::saved();
                    let none_left = accounts.is_empty();
                    update(&state, |s| s.accounts = accounts);
                    if none_left {
                        let attempt = begin_attempt(&state, Account::Asking);
                        spawn("Sign-in", move || sign_in_new(state, attempt));
                    }
                }
            }
            Action::Back => {
                let accounts = ios_account::saved();
                if accounts.is_empty() {
                    // Nothing to go back to: a new sign-in.
                    let attempt = begin_attempt(&state, Account::Asking);
                    spawn("Sign-in", move || sign_in_new(state, attempt));
                } else {
                    begin_attempt(&state, Account::Choose { removing: false });
                    update(&state, |s| s.accounts = accounts);
                }
            }
            Action::RetrySetup => self.start_setup(),
            // The name to play offline with first (horizon-player.txt, as the game keeps it).
            Action::Offline => {
                // The chosen profile's offline name (ios_instances.rs), as the game will read it.
                let name = horizon_client::offline_name::load_or_create(&profile_dir());
                begin_attempt(
                    &state,
                    Account::OfflineName {
                        name,
                        editing: false,
                        problem: None,
                    },
                );
            }
            Action::ChangeName => {
                let mut editing_now = false;
                update(&state, |s| {
                    if let Account::OfflineName { editing, problem, .. } = &mut s.account {
                        *editing = !*editing;
                        *problem = None;
                        editing_now = *editing;
                    }
                });
                if let Some(window) = &self.window {
                    window.set_ime_allowed(editing_now);
                }
            }
            Action::GetUpdate => {
                let newer = state.lock().unwrap_or_else(|e| e.into_inner()).newer.clone();
                let link = newer.as_ref().map_or_else(
                    || super::ios_update::RELEASES.to_owned(),
                    super::ios_update::update_link,
                );
                if !horizon_threads::ios_url::open_url(&link) {
                    log::warn!("Horizon iOS: could not open {link}");
                }
            }
            Action::PlayOffline => {
                let chosen = match &state.lock().unwrap_or_else(|e| e.into_inner()).account {
                    Account::OfflineName { name, .. } => Some(name.clone()),
                    _ => None,
                };
                if let Some(name) = chosen {
                    if horizon_client::offline_name::is_chosen_valid(&name) {
                        let dir = profile_dir();
                        if let Err(e) = horizon_client::offline_name::save(&dir, &name) {
                            log::warn!("Horizon iOS: the offline name could not be kept: {e}");
                        }
                        log::info!("Horizon iOS: playing offline as {name}");
                        begin_attempt(&state, Account::Offline);
                    } else {
                        update(&state, |s| {
                            if let Account::OfflineName { problem, .. } = &mut s.account {
                                *problem = Some("Use 3 to 16 letters, numbers or _.".into());
                            }
                        });
                    }
                }
            }
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// The game can start: unpacked, and signed in or offline. Its session, if any.
    fn ready(&self) -> Option<Option<String>> {
        let shared = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if shared.unpacking || !matches!(shared.setup, Setup::NotNeeded | Setup::Done) {
            return None;
        }
        match &shared.account {
            Account::Signed { session, .. } => Some(Some(session.clone())),
            Account::Offline => Some(None),
            _ => None,
        }
    }

    /// The game's own start, with the loop already running.
    /// The SwiftUI launcher over this screen, where the build has it, with what it shows.
    fn show_launcher(&mut self) {
        use horizon_threads::ios_launcher;
        if !ios_launcher::available() || self.launcher {
            return;
        }
        // Whether the last run ended while playing: the Play tab says so.
        super::crash_watch::take_last();
        self.launcher = ios_launcher::show();
        if self.launcher {
            ios_launcher::update(&self.launcher_state());
        }
        log::info!("Horizon iOS: SwiftUI launcher shown: {}", self.launcher);
    }

    /// What the launcher shows, as JSON (packaging/ios/swift/Model.swift): the same state this
    /// screen draws. A signed-in account's session never goes in it.
    fn launcher_state(&self) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        use serde_json::json;
        let shared = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let account = match &shared.account {
            Account::Choose { removing } => json!({ "kind": "choose", "removing": removing }),
            Account::Resuming(name) => json!({ "kind": "resuming", "name": name }),
            Account::Asking => json!({ "kind": "asking" }),
            Account::Code { code, uri, link } => {
                json!({ "kind": "code", "code": code, "uri": uri, "link": link })
            }
            Account::Signed { name, .. } => json!({ "kind": "signed", "name": name }),
            Account::Failed(why) => json!({ "kind": "failed", "error": why }),
            Account::OfflineName { name, problem, .. } => {
                json!({ "kind": "offline_name", "name": name, "problem": problem })
            }
            Account::Offline => json!({ "kind": "offline" }),
        };
        let (kind, error) = match &shared.setup {
            Setup::NotNeeded => ("not_needed", None),
            Setup::Waiting => ("waiting", None),
            Setup::Running => ("running", None),
            Setup::Failed(why) => ("failed", Some(why.clone())),
            Setup::Done => ("done", None),
        };
        let stage = self.progress.stage.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let [unpacked, to_unpack] = UNPACKED.each_ref().map(|v| v.load(Relaxed));
        let update = shared.newer.as_ref().map(|newer| {
            json!({
                "version": newer.version,
                "installer": super::ios_update::installer(),
            })
        });
        json!({
            "version": horizon_threads::ios_bundle::info("CFBundleShortVersionString"),
            "account": account,
            "accounts": shared
                .accounts
                .iter()
                .map(|a| json!({ "name": a.name, "uuid": a.uuid }))
                .collect::<Vec<_>>(),
            "skin": shared
                .skin
                .as_ref()
                .map(|s| json!({ "status": s.status, "message": s.message })),
            "setup": {
                "kind": kind,
                "error": error,
                "stage": stage,
                "done": self.progress.done.load(Relaxed),
                "total": self.progress.total.load(Relaxed),
            },
            "unpacking": shared.unpacking.then(|| json!({ "done": unpacked, "total": to_unpack })),
            "update": update,
            "settings": launcher_settings(),
            "mods": launcher_mods(),
            "signer": ferrite_signer::state_json(),
            "pairing": pairing_file().is_some(),
            "last_crash": super::crash_watch::last(),
            "instances": {
                "list": super::ios_instances::list(),
                "current": super::ios_instances::chosen(),
            },
        })
        .to_string()
    }

    /// The Mods tab turned mod `id` on or off: a built-in (native) mod's line says `true` or
    /// `false`, a content mod's is there when on, as Options > Mods keeps them.
    fn launcher_mod(&mut self, id: &str, on: bool) {
        use horizon_client::mod_list::ModList;
        let game = std::env::current_dir().unwrap_or_default();
        let mut list = ModList::load(&game);
        let native = built_in_mods().iter().any(|m| m["id"] == id);
        if on {
            list.disabled.remove(id);
            list.enabled.insert(id.to_owned());
        } else {
            list.enabled.remove(id);
            if native {
                list.disabled.insert(id.to_owned());
            }
        }
        list.save(&game);
        log::info!("Horizon iOS: the launcher turned mod {id} {}", if on { "on" } else { "off" });
        update(&self.state, |_| {});
    }

    /// The Mods tab's Turn all off: every built-in mod off.
    fn launcher_mods_off(&mut self) {
        use horizon_client::mod_list::ModList;
        let game = std::env::current_dir().unwrap_or_default();
        let mut list = ModList::load(&game);
        for m in built_in_mods() {
            if let Some(id) = m["id"].as_str() {
                list.enabled.remove(id);
                list.disabled.insert(id.to_owned());
            }
        }
        list.save(&game);
        log::info!("Horizon iOS: the launcher turned every built-in mod off");
        update(&self.state, |_| {});
    }

    /// A setting the launcher's Settings tab changed, saved in the game's own files as the
    /// game's Options would. The launcher hears the new value with the next state.
    fn launcher_setting(&mut self, key: &str, value: &str) {
        let path = super::ios_instances::options_path();
        let mut settings = horizon_client::settings::Settings::load(&path);
        let number = value.parse::<i64>().ok();
        match (key, number) {
            ("render_distance", Some(n)) => settings.render_distance = n.clamp(2, 64) as i32,
            ("max_fps", Some(n)) => settings.max_fps = n.clamp(10, 260) as u32,
            ("battery", _) => settings.horizon.battery = value == "true",
            // The world drawn at this share of the screen's pixels, then scaled up: fewer pixels
            // for the GPU on a phone's dense screen.
            ("resolution_scale", Some(n)) => settings.horizon.resolution_scale = n.clamp(50, 100) as u32,
            ("show_fps", _) => {
                settings.horizon.overlay = if value == "true" {
                    horizon_client::graphics::Overlay::Fps
                } else {
                    horizon_client::graphics::Overlay::Off
                }
            }
            ("extra", Some(i)) => {
                if let Some(&item) = horizon_client::ios_extras::ITEMS.get(i as usize) {
                    horizon_client::ios_extras::cycle(item, false);
                }
                return update(&self.state, |_| {});
            }
            _ => return log::warn!("Horizon iOS: the launcher set an unknown setting {key}"),
        }
        settings.save(&path);
        log::info!("Horizon iOS: the launcher set {key} to {value}");
        update(&self.state, |_| {});
    }

    /// The skin changer's Upload: `.skin-upload.png` (written by the launcher in the game folder)
    /// as the skin of the saved account at `index`, on a thread of its own. A fresh Minecraft
    /// token comes from the account's refresh token, whose successor is kept.
    fn upload_skin(&mut self, index: usize, slim: bool) {
        let saved = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .accounts
            .get(index)
            .cloned();
        let Some(saved) = saved else {
            return log::warn!("Horizon iOS: no saved account {index} for the skin");
        };
        let path = std::env::current_dir()
            .map(|dir| dir.join(".skin-upload.png"))
            .unwrap_or_else(|_| ".skin-upload.png".into());
        update(&self.state, |s| {
            s.skin = Some(SkinUpload {
                status: "working",
                message: None,
            })
        });
        let state = self.state.clone();
        spawn("Skin", move || {
            let result = (|| -> std::result::Result<(), String> {
                let png = std::fs::read(&path).map_err(|e| format!("The skin file can't be read: {e}"))?;
                let _ = std::fs::remove_file(&path);
                if !horizon_client::ios_screen::png_size(&png)
                    .is_some_and(horizon_client::ios_screen::is_skin_size)
                {
                    return Err("A skin is a PNG of 64 x 64 pixels (or the old 64 x 32).".into());
                }
                let signed = ios_account::resume(&saved)?;
                ios_account::keep_token(&signed);
                ios_account::upload_skin(&signed.access_token, &png, slim)
            })();
            match &result {
                Ok(()) => log::info!("Horizon iOS: the skin of {} changed", saved.name),
                Err(e) => log::warn!("Horizon iOS: the skin didn't change: {e}"),
            }
            update(&state, |s| {
                s.skin = Some(match result {
                    Ok(()) => SkinUpload {
                        status: "done",
                        message: None,
                    },
                    Err(e) => SkinUpload {
                        status: "failed",
                        message: Some(e),
                    },
                })
            });
        });
    }

    /// What the player tapped in the launcher (`ios_screen::parse_launcher_action`).
    fn launcher_actions(&mut self) {
        use horizon_client::ios_screen::{LauncherAction, parse_launcher_action};
        for text in horizon_threads::ios_launcher::take_actions() {
            match parse_launcher_action(&text) {
                Some(LauncherAction::Screen(action)) => self.act(action),
                // Typed in the launcher's own text field: played with as typed on this screen.
                Some(LauncherAction::OfflineName(name)) => {
                    update(&self.state, |s| {
                        s.account = Account::OfflineName {
                            name,
                            editing: false,
                            problem: None,
                        }
                    });
                    self.act(Action::PlayOffline);
                }
                Some(LauncherAction::Setting { key, value }) => self.launcher_setting(&key, &value),
                // The Refresh tab: what a new signature for this app would be, and signing out.
                // (The Apple ID and its password go to ferrite_signer directly, never here.)
                Some(LauncherAction::SignerCheck) => {
                    match horizon_threads::ios_bundle::info("CFBundleIdentifier") {
                        Some(bundle_id) => ferrite_signer::check(&bundle_id),
                        None => log::warn!("Horizon iOS: no bundle ID to sign"),
                    }
                }
                Some(LauncherAction::SignerSignOut) => ferrite_signer::sign_out(),
                // No world is open while the launcher shows: the process ends, as the app
                // switcher would end it.
                Some(LauncherAction::Mod { id, on }) => self.launcher_mod(&id, on),
                Some(LauncherAction::ModsAllOff) => self.launcher_mods_off(),
                Some(LauncherAction::ModsRescan) => update(&self.state, |_| {}),
                Some(LauncherAction::Close) => {
                    log::info!("Horizon iOS: closed from the launcher");
                    super::crash_watch::clear();
                    log::logger().flush();
                    std::process::exit(0);
                }
                // Refresh now (crates/ferrite-signer): LocalDevVPN, the pairing file from the
                // game folder's `pairing`, and the app's own bundle, signed again over itself.
                Some(LauncherAction::SignerTest) => ferrite_signer::test_connection(pairing_file().as_deref()),
                Some(LauncherAction::SignerRefresh) => {
                    let bundle_id = horizon_threads::ios_bundle::info("CFBundleIdentifier");
                    let app = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.to_path_buf()));
                    match (bundle_id, app) {
                        (Some(bundle_id), Some(app)) => {
                            let work = std::env::temp_dir().join("ferrite-refresh");
                            ferrite_signer::refresh(&bundle_id, &app, &work, pairing_file().as_deref());
                        }
                        _ => log::warn!("Horizon iOS: Refresh now needs the bundle ID and the app's folder"),
                    }
                }
                // Update in Ferrite: the newer release's .ipa, signed and installed over this app
                // as Refresh now does it.
                Some(LauncherAction::SelfUpdate) => {
                    let ipa = self.state.lock().unwrap_or_else(|e| e.into_inner()).newer.clone().map(|n| n.ipa);
                    let bundle_id = horizon_threads::ios_bundle::info("CFBundleIdentifier");
                    match (ipa, bundle_id) {
                        (Some(ipa), Some(bundle_id)) => {
                            let work = std::env::temp_dir().join("ferrite-refresh");
                            ferrite_signer::update(&ipa, &bundle_id, &work, pairing_file().as_deref());
                        }
                        _ => log::warn!("Horizon iOS: Update in Ferrite needs a newer release and the bundle ID"),
                    }
                }
                Some(LauncherAction::SkinUpload { index, slim }) => self.upload_skin(index, slim),
                // Profiles (ios_instances.rs): the launcher hears the change with the next state.
                Some(LauncherAction::Instance(name)) => {
                    super::ios_instances::choose(Some(name.as_str()).filter(|n| !n.is_empty()));
                    update(&self.state, |_| {});
                }
                Some(LauncherAction::InstanceNew(name)) => {
                    super::ios_instances::create(&name);
                    update(&self.state, |_| {});
                }
                Some(LauncherAction::InstanceDelete(name)) => {
                    super::ios_instances::delete(&name);
                    update(&self.state, |_| {});
                }
                Some(LauncherAction::CrashDismiss) => {
                    super::crash_watch::dismiss();
                    update(&self.state, |_| {});
                }
                None => log::warn!("Horizon iOS: the launcher sent an unknown action {text:?}"),
            }
        }
    }

    fn hide_launcher(&mut self) {
        if self.launcher {
            horizon_threads::ios_launcher::hide();
            self.launcher = false;
            // This screen draws again.
            self.drawn = 0;
        }
    }

    fn start(&mut self, event_loop: &ActiveEventLoop, session: Option<String>) {
        // The launcher goes before the game starts.
        self.hide_launcher();
        // The game opens its own window: this one goes first.
        self.renderer = None;
        self.window = None;
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = session;
        // The chosen profile's own folder for its settings (ios_instances.rs); Default keeps the
        // game folder.
        if let Some(dir) = super::ios_instances::player_dir() {
            log::info!("Horizon iOS: playing with the profile in {}", dir.display());
            horizon_client::logging::set_player_dir(dir);
        }
        HANDED.with(|handed| *handed.borrow_mut() = Some(None));
        let started = super::run_with();
        self.app = HANDED.with(|handed| handed.borrow_mut().take()).flatten();
        match (&mut self.app, started) {
            (Some(app), Ok(())) => {
                event_loop.set_control_flow(ControlFlow::Poll);
                // The loop's own `resumed` came before there was an app to hear it.
                app.resumed(event_loop);
            }
            (_, started) => {
                self.app = None;
                self.failed = true;
                let why = started.err().map_or_else(
                    || "the game did not start (are its resources in place?)".to_owned(),
                    |e| e.to_string(),
                );
                log::error!("Horizon: {why}");
                horizon_client::logging::flush();
                // The game folder (the app's Documents), where the Files app shows it.
                let _ = std::fs::write("ios-start-error.txt", format!("{why}\n"));
            }
        }
    }
}

impl ApplicationHandler for Boot {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.hidden = false;
        horizon_threads::ios_keyboard::watch();
        if let Some(rate) = horizon_threads::ios_display::high_frame_rate() {
            log::info!("Horizon iOS: asked for {rate} frames per second");
        }
        if let Some(app) = &mut self.app {
            return app.resumed(event_loop);
        }
        if self.window.is_some() || self.failed {
            return;
        }
        let window = match event_loop
            .create_window(phone_window(Window::default_attributes().with_title("Ferrite")))
        {
            Ok(window) => Arc::new(window),
            // The unpacking and the sign-in go on without a screen.
            Err(e) => return log::warn!("Horizon iOS: no start screen: {e}"),
        };
        self.window = Some(window.clone());
        // The launcher first: it needs only the window.
        self.show_launcher();
        // The iOS Simulator's GPU can't run the renderer (no indirect drawing): there the
        // launcher alone shows, for the screenshots of the simulator job (ios.yml). An x86_64
        // iOS build is always a Simulator's, though its target has no "sim" abi.
        if cfg!(any(target_abi = "sim", all(target_os = "ios", target_arch = "x86_64"))) {
            return;
        }
        let made = (|| -> super::Result<_> {
            let gui = UiResources {
                atlas: HudAtlas::build(std::path::Path::new("resources"))?,
                panorama: Arc::new(horizon_client::gfx::panorama::Faces::colour([0; 4])),
            };
            let renderer = loading_renderer(
                window.clone(),
                false,
                Some(&gui.atlas),
                Some(&gui.panorama),
                None,
                horizon_client::graphics::GraphicsApi::Auto,
            )?;
            Ok((gui, renderer))
        })();
        match made {
            Ok((gui, renderer)) => {
                window.request_redraw();
                self.gui = Some(gui);
                self.renderer = Some(renderer);
            }
            Err(e) => log::warn!("Horizon iOS: no start screen: {e}"),
        }
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(app) = &mut self.app {
            app.suspended(event_loop);
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(app) = &mut self.app {
            return app.window_event(event_loop, id, event);
        }
        if self.window.as_ref().is_none_or(|w| w.id() != id) {
            return;
        }
        match event {
            WindowEvent::Occluded(hidden) => self.hidden = hidden,
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.type_name(&event.logical_key);
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                self.drawn = 0;
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x, position.y);
                self.drawn = 0;
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => self.click(event_loop),
            WindowEvent::Touch(touch) => {
                let at = match &self.window {
                    Some(window) => super::touch::touch_pixels(window, self.size(), &touch),
                    None => [touch.location.x, touch.location.y],
                };
                self.pointer = (at[0], at[1]);
                self.drawn = 0;
                if touch.phase == TouchPhase::Ended {
                    self.click(event_loop);
                }
            }
            _ => {}
        }
    }
    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if let Some(app) = &mut self.app {
            app.device_event(event_loop, id, event);
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(app) = &mut self.app {
            return app.about_to_wait(event_loop);
        }
        if self.failed {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        // Signed in with the files still to come: the setup starts.
        let (waiting, running) = {
            let shared = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (
                shared.setup == Setup::Waiting && matches!(shared.account, Account::Signed { .. }),
                shared.setup == Setup::Running,
            )
        };
        if waiting {
            self.start_setup();
        }
        if running != self.awake {
            self.awake = running;
            horizon_threads::ios_display::keep_awake(running);
        }
        self.launcher_actions();
        if let Some(session) = self.ready() {
            return self.start(event_loop, session);
        }
        // The unpacking's and the setup's progress draw again too.
        let version = self.state.lock().unwrap_or_else(|e| e.into_inner()).version
            + UNPACKED[0].load(std::sync::atomic::Ordering::Relaxed) as u64
            + self.progress.done.load(std::sync::atomic::Ordering::Relaxed) / 100_000
            + self.progress.steps.load(std::sync::atomic::Ordering::Relaxed)
            + ferrite_signer::version();
        // The launcher shows the same state: sent again when it changes.
        if self.launcher && version != self.sent {
            self.sent = version;
            horizon_threads::ios_launcher::update(&self.launcher_state());
        }
        if version != self.drawn && !self.hidden && !self.launcher {
            self.drawn = version;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(100),
        ));
    }
    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(app) = &mut self.app {
            app.exiting(event_loop);
        }
    }
}
