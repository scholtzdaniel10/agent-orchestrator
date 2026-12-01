//! Legate's own Chromium-based browser (Chrome or Edge), driven over the Chrome DevTools
//! Protocol.
//!
//! The browser always runs with a profile of Legate's own, never the person's, so an agent
//! sees only the sites someone signed in to inside Legate's screens. In the background it
//! runs headless: no window, no focus taken. Visible, it is an ordinary window the person can
//! watch. Switching between the two restarts the browser on the same profile and reopens its
//! pages (signed-in sites stay signed in; a page's unsaved state does not survive).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine;
use legate_core::{ScreenKind, ScreenMode};
use serde_json::{Value, json};
use tokio::process::Child;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::browser_js as js;
use crate::cdp::{Cdp, CdpEvent};
use crate::error::{ScreenError, ScreenResult};
use crate::keys::{Combo, Mods, parse_combo};
use crate::picture::{self, AGENT_LONG_SIDE, AGENT_QUALITY, LIVE_QUALITY, Scale};
use crate::screen::{Action, Button, Frames, PageInfo, Screen, Shot};

/// The page area of a background browser, in CSS pixels.
pub const BACKGROUND_SIZE: (u32, u32) = (1280, 800);
/// The window size of a visible browser.
const VISIBLE_WINDOW: (u32, u32) = (1300, 920);
/// How long the browser has to start.
const START_TIMEOUT: Duration = Duration::from_secs(25);

/// How to start a browser screen.
#[derive(Debug, Clone)]
pub struct BrowserOptions {
    /// The browser program.
    pub exe: PathBuf,
    /// Its profile folder.
    pub profile: PathBuf,
    /// Delete the profile when the screen closes.
    pub temporary_profile: bool,
    pub mode: ScreenMode,
    /// The first page.
    pub url: Option<String>,
    /// Where downloads go.
    pub downloads: PathBuf,
}

/// Find a Chromium-based browser. `setting` is `auto`, `chrome`, `edge`, or a path.
pub fn find_browser(setting: &str) -> Option<PathBuf> {
    let setting = setting.trim();
    let wanted = setting.to_ascii_lowercase();
    if !matches!(wanted.as_str(), "" | "auto" | "chrome" | "edge") {
        let path = PathBuf::from(setting);
        return path.is_file().then_some(path);
    }
    let chrome = chrome_paths();
    let edge = edge_paths();
    let order: Vec<PathBuf> = match wanted.as_str() {
        "chrome" => chrome,
        "edge" => edge,
        _ => chrome.into_iter().chain(edge).collect(),
    };
    order.into_iter().find(|path| path.is_file())
}

fn env_path(var: &str, rest: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(|base| PathBuf::from(base).join(rest))
}

fn on_path(names: &[&str]) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in std::env::split_paths(&path) {
        for name in names {
            found.push(dir.join(name));
        }
    }
    found
}

fn chrome_paths() -> Vec<PathBuf> {
    if cfg!(windows) {
        let rest = r"Google\Chrome\Application\chrome.exe";
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(|var| env_path(var, rest))
            .collect()
    } else if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
            PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"),
        ]
    } else {
        on_path(&[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ])
    }
}

fn edge_paths() -> Vec<PathBuf> {
    if cfg!(windows) {
        let rest = r"Microsoft\Edge\Application\msedge.exe";
        ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(|var| env_path(var, rest))
            .collect()
    } else if cfg!(target_os = "macos") {
        vec![PathBuf::from(
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        )]
    } else {
        on_path(&["microsoft-edge", "microsoft-edge-stable"])
    }
}

/// The command line a browser screen starts with.
pub fn launch_args(options: &BrowserOptions, urls: &[String]) -> Vec<String> {
    let mut args = vec![
        "--remote-debugging-port=0".to_string(),
        format!("--user-data-dir={}", options.profile.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-sync".to_string(),
        "--hide-crash-restore-bubble".to_string(),
        "--disable-features=Translate,OptimizationHints,MediaRouter,DialMediaRouteProvider,msEdgeSidebarV2,msUndersideButton,msHubApps".to_string(),
        "--disable-search-engine-choice-screen".to_string(),
    ];
    if !cfg!(windows) && !cfg!(target_os = "macos") {
        args.push("--password-store=basic".to_string());
    }
    match options.mode {
        ScreenMode::Background => {
            args.push("--headless=new".to_string());
            args.push("--mute-audio".to_string());
            args.push(format!(
                "--window-size={},{}",
                BACKGROUND_SIZE.0, BACKGROUND_SIZE.1
            ));
        }
        ScreenMode::Visible => {
            args.push(format!(
                "--window-size={},{}",
                VISIBLE_WINDOW.0, VISIBLE_WINDOW.1
            ));
        }
    }
    if urls.is_empty() {
        args.push("about:blank".to_string());
    } else {
        args.extend(urls.iter().cloned());
    }
    args
}

/// Whether an agent may open `url`. Browser internals and `javascript:` are off limits.
pub fn check_url(url: &str) -> ScreenResult<String> {
    let url = url.trim();
    if url.is_empty() {
        return Err(ScreenError::Invalid("url is empty".to_string()));
    }
    let lower = url.to_ascii_lowercase();
    let scheme = lower.split_once(':').map(|(scheme, _)| scheme);
    match scheme {
        Some("http" | "https" | "file" | "about" | "data") => Ok(url.to_string()),
        Some(
            "javascript" | "chrome" | "edge" | "devtools" | "chrome-extension" | "view-source"
            | "chrome-untrusted",
        ) => Err(ScreenError::Invalid(format!(
            "{url} is not a page an agent may open"
        ))),
        // "localhost:3000" or "example.com/path": a web address without its scheme.
        _ if !lower.contains("://") => {
            let local = lower.starts_with("localhost")
                || lower.starts_with("127.")
                || lower.starts_with("[::1]");
            Ok(format!("{}://{url}", if local { "http" } else { "https" }))
        }
        _ => Err(ScreenError::Invalid(format!("{url} is not a web address"))),
    }
}

/// One tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

/// The running browser.
struct Run {
    child: Child,
    cdp: Arc<Cdp>,
    pump: JoinHandle<()>,
}

/// The page the agent works on.
#[derive(Debug, Clone, Default)]
struct Active {
    target: String,
    session: String,
}

#[derive(Debug, Default)]
struct State {
    active: Option<Active>,
    info: PageInfo,
    /// CSS viewport size and the agent picture's size, from the newest screenshot.
    scale: Option<Scale>,
    mouse: (f64, f64),
    /// A JavaScript dialog (confirm, prompt) waiting for an answer.
    dialog: Option<String>,
}

/// A browser screen.
pub struct BrowserScreen {
    options: Mutex<BrowserOptions>,
    run: tokio::sync::Mutex<Option<Run>>,
    state: Arc<Mutex<State>>,
    frames: watch::Sender<Option<Arc<Shot>>>,
    live: AtomicBool,
    closed: AtomicBool,
}

impl BrowserScreen {
    /// Start the browser and open the first page.
    pub async fn open(options: BrowserOptions) -> ScreenResult<Arc<Self>> {
        let (frames, _) = watch::channel(None);
        let screen = Arc::new(Self {
            options: Mutex::new(options.clone()),
            run: tokio::sync::Mutex::new(None),
            state: Arc::new(Mutex::new(State::default())),
            frames,
            live: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        });
        let urls = match &options.url {
            Some(url) => vec![check_url(url)?],
            None => Vec::new(),
        };
        screen.start(&options, &urls).await?;
        Ok(screen)
    }

    async fn start(&self, options: &BrowserOptions, urls: &[String]) -> ScreenResult<()> {
        std::fs::create_dir_all(&options.profile).map_err(ScreenError::failed)?;
        std::fs::create_dir_all(&options.downloads).map_err(ScreenError::failed)?;
        let port_file = options.profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);
        let mut command = tokio::process::Command::new(&options.exe);
        command
            .args(launch_args(options, urls))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|err| {
            ScreenError::Unavailable(format!("could not start {}: {err}", options.exe.display()))
        })?;
        let ws = match wait_for_port(&port_file, &mut child).await {
            Ok(ws) => ws,
            Err(err) => {
                let _ = child.kill().await;
                return Err(err);
            }
        };
        let cdp = Cdp::connect(&ws).await?;
        let pump = tokio::spawn(pump(
            Arc::clone(&cdp),
            Arc::clone(&self.state),
            self.frames.clone(),
        ));
        *self.run.lock().await = Some(Run {
            child,
            cdp: Arc::clone(&cdp),
            pump,
        });

        cdp.call(
            "Target.setDiscoverTargets",
            json!({ "discover": true }),
            None,
        )
        .await?;
        let downloads = options.downloads.display().to_string();
        let _ = cdp
            .call(
                "Browser.setDownloadBehavior",
                json!({ "behavior": "allow", "downloadPath": downloads, "eventsEnabled": false }),
                None,
            )
            .await;
        let first = match page_targets(&cdp).await?.into_iter().next() {
            Some(tab) => tab.id,
            None => new_target(&cdp, "about:blank").await?,
        };
        self.attach(&cdp, &first).await?;
        Ok(())
    }

    /// Make `target` the page the agent works on.
    async fn attach(&self, cdp: &Arc<Cdp>, target: &str) -> ScreenResult<()> {
        let previous = lock(&self.state).active.clone();
        let reply = cdp
            .call(
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
                None,
            )
            .await?;
        let session = reply["sessionId"]
            .as_str()
            .ok_or_else(|| ScreenError::Failed("the browser gave no page session".to_string()))?
            .to_string();
        let page = Some(session.as_str());
        cdp.call("Page.enable", json!({}), page).await?;
        let mode = lock(&self.options).mode;
        let metrics = match mode {
            ScreenMode::Background => json!({
                "width": BACKGROUND_SIZE.0, "height": BACKGROUND_SIZE.1,
                "deviceScaleFactor": 1, "mobile": false
            }),
            // Keep the window's own size, at one device pixel per CSS pixel, so pictures stay
            // small and coordinates simple.
            ScreenMode::Visible => json!({
                "width": 0, "height": 0, "deviceScaleFactor": 1, "mobile": false
            }),
        };
        let _ = cdp
            .call("Emulation.setDeviceMetricsOverride", metrics, page)
            .await;
        // A background tab still gets focus and blink events, so typing works everywhere.
        let _ = cdp
            .call(
                "Emulation.setFocusEmulationEnabled",
                json!({ "enabled": true }),
                page,
            )
            .await;
        let _ = cdp
            .call("Target.activateTarget", json!({ "targetId": target }), None)
            .await;
        if let Some(previous) = &previous
            && self.live.load(Ordering::SeqCst)
        {
            let _ = cdp
                .call("Page.stopScreencast", json!({}), Some(&previous.session))
                .await;
        }
        {
            let mut state = lock(&self.state);
            state.active = Some(Active {
                target: target.to_string(),
                session: session.clone(),
            });
            state.scale = None;
        }
        if self.live.load(Ordering::SeqCst) {
            start_screencast(cdp, &session).await;
        }
        if let Ok(info) = cdp
            .call("Target.getTargetInfo", json!({ "targetId": target }), None)
            .await
        {
            let mut state = lock(&self.state);
            state.info = PageInfo {
                url: info["targetInfo"]["url"].as_str().map(str::to_string),
                title: info["targetInfo"]["title"].as_str().map(str::to_string),
            };
        }
        Ok(())
    }

    async fn conn(&self) -> ScreenResult<(Arc<Cdp>, Active)> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(ScreenError::Closed);
        }
        let cdp = {
            let run = self.run.lock().await;
            match run.as_ref() {
                Some(run) if !run.cdp.is_closed() => Arc::clone(&run.cdp),
                _ => {
                    return Err(ScreenError::Failed(
                        "the browser is not running (it may have been closed)".to_string(),
                    ));
                }
            }
        };
        // The page the agent worked on went away (a tab closed): move to another.
        let active = lock(&self.state).active.clone();
        let active = match active {
            Some(active) => active,
            None => {
                let target = match page_targets(&cdp).await?.into_iter().next() {
                    Some(tab) => tab.id,
                    None => new_target(&cdp, "about:blank").await?,
                };
                self.attach(&cdp, &target).await?;
                lock(&self.state)
                    .active
                    .clone()
                    .ok_or(ScreenError::Closed)?
            }
        };
        Ok((cdp, active))
    }

    async fn eval(&self, expression: &str) -> ScreenResult<Value> {
        let (cdp, active) = self.conn().await?;
        eval_in(&cdp, &active.session, expression).await
    }

    /// Wait for the page to settle after an action: a short pause, then until it has loaded.
    pub async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            match self.eval(js::READY).await {
                Ok(Value::String(state)) if state == "complete" => return,
                Ok(_) => tokio::time::sleep(Duration::from_millis(150)).await,
                Err(_) => return,
            }
        }
    }

    // ---- Page tools --------------------------------------------------------------------

    /// Open `url` in the current tab and wait for it to load.
    pub async fn navigate(&self, url: &str) -> ScreenResult<PageInfo> {
        let url = check_url(url)?;
        let (cdp, active) = self.conn().await?;
        let reply = cdp
            .call(
                "Page.navigate",
                json!({ "url": url }),
                Some(&active.session),
            )
            .await?;
        if let Some(error) = reply["errorText"].as_str().filter(|text| !text.is_empty()) {
            return Err(ScreenError::Failed(format!(
                "could not open {url}: {error}"
            )));
        }
        self.settle().await;
        self.refresh_info().await;
        Ok(self.page())
    }

    /// Go back (`-1`) or forward (`1`) in the tab's history.
    pub async fn history(&self, step: i64) -> ScreenResult<PageInfo> {
        let (cdp, active) = self.conn().await?;
        let page = Some(active.session.as_str());
        let history = cdp
            .call("Page.getNavigationHistory", json!({}), page)
            .await?;
        let current = history["currentIndex"].as_i64().unwrap_or(0);
        let entries = history["entries"].as_array().cloned().unwrap_or_default();
        let index = current + step;
        let Some(entry) = usize::try_from(index)
            .ok()
            .and_then(|index| entries.get(index))
        else {
            return Err(ScreenError::Invalid(if step < 0 {
                "there is no page to go back to".to_string()
            } else {
                "there is no page to go forward to".to_string()
            }));
        };
        cdp.call(
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry["id"] }),
            page,
        )
        .await?;
        self.settle().await;
        self.refresh_info().await;
        Ok(self.page())
    }

    pub async fn reload(&self) -> ScreenResult<PageInfo> {
        let (cdp, active) = self.conn().await?;
        cdp.call("Page.reload", json!({}), Some(&active.session))
            .await?;
        self.settle().await;
        self.refresh_info().await;
        Ok(self.page())
    }

    /// The page as an outline with refs for every control.
    pub async fn snapshot(&self) -> ScreenResult<String> {
        let value = self.eval(js::SNAPSHOT).await?;
        let mut out = format!(
            "Page: {}\nURL: {}\nScrolled: {}\n",
            value["title"].as_str().unwrap_or(""),
            value["url"].as_str().unwrap_or(""),
            value["scroll"].as_str().unwrap_or("")
        );
        if let Some(dialog) = lock(&self.state).dialog.clone() {
            out.push_str(&format!(
                "A dialog is open and waits for an answer: {dialog}\n"
            ));
        }
        out.push('\n');
        out.push_str(value["snapshot"].as_str().unwrap_or(""));
        Ok(out)
    }

    /// Click the element behind `reference` the way a person would (a real mouse click at its
    /// centre), or directly when something covers it.
    pub async fn click_ref(
        &self,
        reference: &str,
        count: u8,
        button: Button,
    ) -> ScreenResult<String> {
        let place = self.locate(reference).await?;
        if place.hit {
            self.mouse_click_css(place.x, place.y, button, count.max(1), Mods::default())
                .await?;
            Ok(format!("Clicked {reference}."))
        } else {
            let reply = self
                .eval(&format!("{}({})", js::CLICK, json!(reference)))
                .await?;
            check_js(&reply)?;
            Ok(format!(
                "Something covers {reference}, so it was clicked directly."
            ))
        }
    }

    pub async fn hover_ref(&self, reference: &str) -> ScreenResult<String> {
        let place = self.locate(reference).await?;
        self.mouse_move_css(place.x, place.y).await?;
        Ok(format!("The mouse is over {reference}."))
    }

    /// Type into the element behind `reference`. `clear` replaces what is in it; `submit`
    /// presses Enter afterwards.
    pub async fn type_ref(
        &self,
        reference: &str,
        text: &str,
        clear: bool,
        submit: bool,
    ) -> ScreenResult<String> {
        let reply = self
            .eval(&format!(
                "{}({}, {})",
                js::FOCUS,
                json!(reference),
                json!(clear)
            ))
            .await?;
        check_js(&reply)?;
        if reply["typable"] == Value::Bool(false) {
            return Err(ScreenError::Invalid(format!(
                "{reference} does not take text; click it instead"
            )));
        }
        if clear && text.is_empty() {
            self.press(&parse_combo("Delete")?).await?;
        } else {
            self.type_text(text).await?;
        }
        if submit {
            self.press(&parse_combo("Return")?).await?;
            self.settle().await;
        }
        Ok(if submit {
            format!("Typed into {reference} and pressed Enter.")
        } else {
            format!("Typed into {reference}.")
        })
    }

    pub async fn select_ref(&self, reference: &str, values: &[String]) -> ScreenResult<String> {
        let reply = self
            .eval(&format!(
                "{}({}, {})",
                js::SELECT,
                json!(reference),
                json!(values)
            ))
            .await?;
        check_js(&reply)?;
        let chosen: Vec<String> = reply["chosen"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        Ok(format!("Chose {} in {reference}.", chosen.join(", ")))
    }

    /// The page's visible text.
    pub async fn text(&self, limit: usize) -> ScreenResult<String> {
        let value = self.eval(&format!("{}({limit})", js::TEXT)).await?;
        Ok(format!(
            "Page: {}\nURL: {}\n\n{}",
            value["title"].as_str().unwrap_or(""),
            value["url"].as_str().unwrap_or(""),
            value["text"].as_str().unwrap_or("")
        ))
    }

    /// Lines of the page's text that contain `query`.
    pub async fn find(&self, query: &str) -> ScreenResult<String> {
        let value = self
            .eval(&format!("{}({})", js::FIND, json!(query)))
            .await?;
        let hits: Vec<&str> = value["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if hits.is_empty() {
            return Ok(format!("\"{query}\" is not on the page."));
        }
        let total = value["total"].as_u64().unwrap_or(hits.len() as u64);
        Ok(format!(
            "{total} line{} with \"{query}\":\n{}",
            if total == 1 { "" } else { "s" },
            hits.join("\n")
        ))
    }

    /// Wait until `text` shows (or, with `gone`, until it disappears), up to `seconds`.
    pub async fn wait_for(&self, text: &str, gone: bool, seconds: f64) -> ScreenResult<String> {
        let deadline = Instant::now() + Duration::from_secs_f64(seconds.clamp(0.5, 60.0));
        loop {
            let found = self
                .eval(&format!("{}({})", js::HAS_TEXT, json!(text)))
                .await?
                == Value::Bool(true);
            if found != gone {
                return Ok(if gone {
                    format!("\"{text}\" is gone.")
                } else {
                    format!("\"{text}\" is on the page.")
                });
            }
            if Instant::now() >= deadline {
                return Err(ScreenError::Failed(if gone {
                    format!("\"{text}\" is still on the page after {seconds:.0} s")
                } else {
                    format!("\"{text}\" did not show within {seconds:.0} s")
                }));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Answer a JavaScript dialog (confirm, prompt, alert).
    pub async fn dialog(&self, accept: bool, text: Option<&str>) -> ScreenResult<String> {
        if lock(&self.state).dialog.is_none() {
            return Err(ScreenError::Invalid("no dialog is open".to_string()));
        }
        let (cdp, active) = self.conn().await?;
        let mut params = json!({ "accept": accept });
        if let Some(text) = text {
            params["promptText"] = Value::String(text.to_string());
        }
        cdp.call("Page.handleJavaScriptDialog", params, Some(&active.session))
            .await?;
        lock(&self.state).dialog = None;
        self.settle().await;
        Ok(if accept {
            "Accepted the dialog.".to_string()
        } else {
            "Dismissed the dialog.".to_string()
        })
    }

    pub async fn tabs(&self) -> ScreenResult<Vec<Tab>> {
        let (cdp, active) = self.conn().await?;
        let mut tabs = page_targets(&cdp).await?;
        for tab in &mut tabs {
            tab.active = tab.id == active.target;
        }
        Ok(tabs)
    }

    pub async fn new_tab(&self, url: Option<&str>) -> ScreenResult<PageInfo> {
        let url = match url {
            Some(url) => check_url(url)?,
            None => "about:blank".to_string(),
        };
        let (cdp, _) = self.conn().await?;
        let target = new_target(&cdp, &url).await?;
        self.attach(&cdp, &target).await?;
        self.settle().await;
        self.refresh_info().await;
        Ok(self.page())
    }

    pub async fn select_tab(&self, index: usize) -> ScreenResult<PageInfo> {
        let (cdp, _) = self.conn().await?;
        let tabs = page_targets(&cdp).await?;
        let tab = tabs
            .get(index)
            .ok_or_else(|| ScreenError::Invalid(format!("there is no tab {index}")))?;
        self.attach(&cdp, &tab.id.clone()).await?;
        self.refresh_info().await;
        Ok(self.page())
    }

    pub async fn close_tab(&self, index: usize) -> ScreenResult<String> {
        let (cdp, active) = self.conn().await?;
        let tabs = page_targets(&cdp).await?;
        if tabs.len() <= 1 {
            return Err(ScreenError::Invalid(
                "this is the last tab; open another one first".to_string(),
            ));
        }
        let tab = tabs
            .get(index)
            .ok_or_else(|| ScreenError::Invalid(format!("there is no tab {index}")))?
            .clone();
        cdp.call("Target.closeTarget", json!({ "targetId": tab.id }), None)
            .await?;
        if tab.id == active.target {
            let next = tabs
                .iter()
                .find(|other| other.id != tab.id)
                .map(|other| other.id.clone())
                .ok_or(ScreenError::Closed)?;
            self.attach(&cdp, &next).await?;
        }
        Ok(format!("Closed tab {index} ({}).", tab.title))
    }

    async fn locate(&self, reference: &str) -> ScreenResult<Place> {
        let reply = self
            .eval(&format!("{}({})", js::LOCATE, json!(reference)))
            .await?;
        check_js(&reply)?;
        Ok(Place {
            x: reply["x"].as_f64().unwrap_or(0.0),
            y: reply["y"].as_f64().unwrap_or(0.0),
            hit: reply["hit"] == Value::Bool(true),
        })
    }

    async fn refresh_info(&self) {
        let Ok((cdp, active)) = self.conn().await else {
            return;
        };
        if let Ok(info) = cdp
            .call(
                "Target.getTargetInfo",
                json!({ "targetId": active.target }),
                None,
            )
            .await
        {
            lock(&self.state).info = PageInfo {
                url: info["targetInfo"]["url"].as_str().map(str::to_string),
                title: info["targetInfo"]["title"].as_str().map(str::to_string),
            };
        }
    }

    // ---- Input -------------------------------------------------------------------------

    fn to_css(&self, x: f64, y: f64) -> (f64, f64) {
        match lock(&self.state).scale {
            Some(scale) => scale.to_real(x, y),
            None => (x, y),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn mouse(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        button: Option<Button>,
        count: u8,
        mods: Mods,
        buttons: u8,
    ) -> ScreenResult<()> {
        let (cdp, active) = self.conn().await?;
        let mut params = json!({
            "type": kind, "x": x, "y": y, "modifiers": mods.cdp(),
            "clickCount": count, "buttons": buttons,
        });
        params["button"] = Value::String(
            match button {
                Some(Button::Left) => "left",
                Some(Button::Right) => "right",
                Some(Button::Middle) => "middle",
                None => "none",
            }
            .to_string(),
        );
        cdp.call("Input.dispatchMouseEvent", params, Some(&active.session))
            .await?;
        lock(&self.state).mouse = (x, y);
        Ok(())
    }

    async fn mouse_move_css(&self, x: f64, y: f64) -> ScreenResult<()> {
        self.mouse("mouseMoved", x, y, None, 0, Mods::default(), 0)
            .await
    }

    async fn mouse_click_css(
        &self,
        x: f64,
        y: f64,
        button: Button,
        count: u8,
        mods: Mods,
    ) -> ScreenResult<()> {
        self.mouse_move_css(x, y).await?;
        let mask = button_mask(button);
        for click in 1..=count.clamp(1, 3) {
            self.mouse("mousePressed", x, y, Some(button), click, mods, mask)
                .await?;
            self.mouse("mouseReleased", x, y, Some(button), click, mods, 0)
                .await?;
        }
        Ok(())
    }

    async fn key_event(&self, kind: &str, combo: &Combo, with_text: bool) -> ScreenResult<()> {
        let (cdp, active) = self.conn().await?;
        let mut params = json!({
            "type": kind,
            "key": combo.key.key,
            "code": combo.key.code,
            "windowsVirtualKeyCode": combo.key.vk,
            "nativeVirtualKeyCode": combo.key.vk,
            "modifiers": combo.mods.cdp(),
        });
        if with_text && let Some(text) = &combo.key.text {
            params["text"] = Value::String(text.clone());
            params["unmodifiedText"] = Value::String(text.clone());
        }
        cdp.call("Input.dispatchKeyEvent", params, Some(&active.session))
            .await?;
        Ok(())
    }

    async fn modifier_keys(&self, mods: Mods, down: bool) -> ScreenResult<()> {
        let mut names = mods.xdotool();
        if !down {
            names.reverse();
        }
        for name in names {
            let combo = parse_combo(name)?;
            let kind = if down { "rawKeyDown" } else { "keyUp" };
            self.key_event(
                kind,
                &Combo {
                    mods,
                    key: combo.key,
                },
                false,
            )
            .await?;
        }
        Ok(())
    }

    async fn press(&self, combo: &Combo) -> ScreenResult<()> {
        self.modifier_keys(combo.mods, true).await?;
        let typing = combo.key.text.is_some() && !combo.mods.any_command();
        self.key_event(if typing { "keyDown" } else { "rawKeyDown" }, combo, typing)
            .await?;
        self.key_event("keyUp", combo, false).await?;
        self.modifier_keys(combo.mods, false).await
    }

    async fn type_text(&self, text: &str) -> ScreenResult<()> {
        let (cdp, active) = self.conn().await?;
        let mut first = true;
        for line in text.split('\n') {
            if !first {
                self.press(&parse_combo("Return")?).await?;
            }
            first = false;
            let mut parts = line.split('\t').peekable();
            while let Some(part) = parts.next() {
                let part = part.trim_end_matches('\r');
                if !part.is_empty() {
                    cdp.call(
                        "Input.insertText",
                        json!({ "text": part }),
                        Some(&active.session),
                    )
                    .await?;
                }
                if parts.peek().is_some() {
                    self.press(&parse_combo("Tab")?).await?;
                }
            }
        }
        Ok(())
    }

    async fn capture(
        &self,
        region: Option<[f64; 4]>,
        long_side: u32,
        quality: u8,
    ) -> ScreenResult<(Shot, Scale)> {
        let (cdp, active) = self.conn().await?;
        let page = Some(active.session.as_str());
        let metrics = cdp.call("Page.getLayoutMetrics", json!({}), page).await?;
        let viewport = &metrics["cssVisualViewport"];
        let css_w = viewport["clientWidth"]
            .as_f64()
            .unwrap_or(f64::from(BACKGROUND_SIZE.0))
            .max(1.0);
        let css_h = viewport["clientHeight"]
            .as_f64()
            .unwrap_or(f64::from(BACKGROUND_SIZE.1))
            .max(1.0);
        let page_x = viewport["pageX"].as_f64().unwrap_or(0.0);
        let page_y = viewport["pageY"].as_f64().unwrap_or(0.0);
        let (x, y, w, h) = match region {
            Some([x0, y0, x1, y1]) => (x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)),
            None => (0.0, 0.0, css_w, css_h),
        };
        let scale = f64::from(long_side) / w.max(h);
        let scale = if region.is_some() {
            scale
        } else {
            scale.min(1.0)
        };
        let reply = cdp
            .call(
                "Page.captureScreenshot",
                json!({
                    "format": "jpeg",
                    "quality": quality,
                    "clip": { "x": page_x + x, "y": page_y + y, "width": w, "height": h, "scale": scale },
                    "fromSurface": true,
                    "captureBeyondViewport": false,
                }),
                page,
            )
            .await?;
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(reply["data"].as_str().unwrap_or(""))
            .map_err(ScreenError::failed)?;
        let (width, height) = picture::jpeg_size(&jpeg)
            .ok_or_else(|| ScreenError::Failed("the browser sent a broken picture".to_string()))?;
        let shot = Shot {
            jpeg,
            width,
            height,
        };
        Ok((
            shot,
            Scale::new(
                (css_w.round() as u32, css_h.round() as u32),
                (width, height),
            ),
        ))
    }

    /// The open tabs' addresses, for a restart.
    async fn open_urls(&self) -> Vec<String> {
        let Ok(tabs) = self.tabs().await else {
            return Vec::new();
        };
        let mut urls: Vec<(bool, String)> = tabs
            .into_iter()
            .filter(|tab| {
                !tab.url.is_empty()
                    && !tab.url.starts_with("chrome")
                    && !tab.url.starts_with("edge")
            })
            .map(|tab| (tab.active, tab.url))
            .collect();
        // The active tab first, so it is the one the agent lands on.
        urls.sort_by_key(|(active, _)| !*active);
        urls.into_iter().map(|(_, url)| url).collect()
    }

    async fn stop(&self) {
        let run = self.run.lock().await.take();
        if let Some(mut run) = run {
            let _ = run
                .cdp
                .call_with("Browser.close", json!({}), None, Duration::from_secs(3))
                .await;
            run.cdp.close();
            if tokio::time::timeout(Duration::from_secs(5), run.child.wait())
                .await
                .is_err()
            {
                let _ = run.child.kill().await;
            }
            run.pump.abort();
        }
        let mut state = lock(&self.state);
        state.active = None;
        state.scale = None;
        state.dialog = None;
    }
}

struct Place {
    x: f64,
    y: f64,
    hit: bool,
}

fn button_mask(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Right => 2,
        Button::Middle => 4,
    }
}

fn check_js(reply: &Value) -> ScreenResult<()> {
    match reply["error"].as_str() {
        Some(error) => Err(ScreenError::Invalid(error.to_string())),
        None => Ok(()),
    }
}

async fn eval_in(cdp: &Cdp, session: &str, expression: &str) -> ScreenResult<Value> {
    let reply = cdp
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true }),
            Some(session),
        )
        .await?;
    if let Some(details) = reply.get("exceptionDetails") {
        let text = details["exception"]["description"]
            .as_str()
            .or_else(|| details["text"].as_str())
            .unwrap_or("the page script failed");
        return Err(ScreenError::Failed(
            text.lines().next().unwrap_or(text).to_string(),
        ));
    }
    Ok(reply["result"]["value"].clone())
}

async fn page_targets(cdp: &Cdp) -> ScreenResult<Vec<Tab>> {
    let reply = cdp.call("Target.getTargets", json!({}), None).await?;
    Ok(reply["targetInfos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|info| info["type"] == "page")
        .filter(|info| {
            let url = info["url"].as_str().unwrap_or("");
            !url.starts_with("devtools://") && !url.starts_with("chrome-extension://")
        })
        .map(|info| Tab {
            id: info["targetId"].as_str().unwrap_or("").to_string(),
            url: info["url"].as_str().unwrap_or("").to_string(),
            title: info["title"].as_str().unwrap_or("").to_string(),
            active: false,
        })
        .collect())
}

async fn new_target(cdp: &Cdp, url: &str) -> ScreenResult<String> {
    let reply = cdp
        .call("Target.createTarget", json!({ "url": url }), None)
        .await?;
    reply["targetId"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| ScreenError::Failed("the browser did not open a tab".to_string()))
}

async fn start_screencast(cdp: &Cdp, session: &str) {
    let _ = cdp
        .call(
            "Page.startScreencast",
            json!({
                "format": "jpeg", "quality": LIVE_QUALITY,
                "maxWidth": AGENT_LONG_SIDE, "maxHeight": AGENT_LONG_SIDE, "everyNthFrame": 1
            }),
            Some(session),
        )
        .await;
}

/// Read `DevToolsActivePort` once the browser writes it.
async fn wait_for_port(file: &Path, child: &mut Child) -> ScreenResult<String> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if let Ok(text) = std::fs::read_to_string(file) {
            let mut lines = text.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next())
                && let Ok(port) = port.trim().parse::<u16>()
            {
                return Ok(format!("ws://127.0.0.1:{port}{}", path.trim()));
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(ScreenError::Unavailable(format!(
                "the browser quit as it started ({status}); its profile may be open in another browser window"
            )));
        }
        if Instant::now() >= deadline {
            return Err(ScreenError::Unavailable(
                "the browser did not start in time".to_string(),
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Follow the browser: page titles and addresses, new tabs, dialogs, and live pictures.
async fn pump(cdp: Arc<Cdp>, state: Arc<Mutex<State>>, frames: watch::Sender<Option<Arc<Shot>>>) {
    let mut events = cdp.events();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        };
        handle_event(&cdp, &state, &frames, &event);
    }
}

fn handle_event(
    cdp: &Cdp,
    state: &Mutex<State>,
    frames: &watch::Sender<Option<Arc<Shot>>>,
    event: &CdpEvent,
) {
    let active = lock(state).active.clone();
    match event.method.as_str() {
        "Page.screencastFrame" => {
            if let Some(session) = &event.session {
                cdp.notify(
                    "Page.screencastFrameAck",
                    json!({ "sessionId": event.params["sessionId"] }),
                    Some(session),
                );
            }
            let on_active = active
                .as_ref()
                .is_some_and(|active| event.session.as_deref() == Some(active.session.as_str()));
            if !on_active {
                return;
            }
            let Some(data) = event.params["data"].as_str() else {
                return;
            };
            if let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(data)
                && let Some((width, height)) = picture::jpeg_size(&jpeg)
            {
                frames.send_replace(Some(Arc::new(Shot {
                    jpeg,
                    width,
                    height,
                })));
            }
        }
        "Target.targetInfoChanged" => {
            let info = &event.params["targetInfo"];
            if active
                .as_ref()
                .is_some_and(|active| info["targetId"].as_str() == Some(active.target.as_str()))
            {
                lock(state).info = PageInfo {
                    url: info["url"].as_str().map(str::to_string),
                    title: info["title"].as_str().map(str::to_string),
                };
            }
        }
        "Target.targetDestroyed" | "Target.detachedFromTarget" => {
            let gone = event.params["targetId"]
                .as_str()
                .map(str::to_string)
                .or_else(|| event.params["sessionId"].as_str().map(str::to_string));
            if let (Some(gone), Some(active)) = (gone, active)
                && (gone == active.target || gone == active.session)
            {
                // The next action attaches to another tab.
                lock(state).active = None;
            }
        }
        "Page.javascriptDialogOpening" => {
            let kind = event.params["type"].as_str().unwrap_or("alert");
            let message = event.params["message"].as_str().unwrap_or("").to_string();
            if matches!(kind, "alert" | "beforeunload") {
                // Nothing to decide: let the page go on.
                if let Some(session) = &event.session {
                    cdp.notify(
                        "Page.handleJavaScriptDialog",
                        json!({ "accept": true }),
                        Some(session),
                    );
                }
            } else {
                lock(state).dialog = Some(format!("{kind}: {message}"));
            }
        }
        "Page.javascriptDialogClosed" => {
            lock(state).dialog = None;
        }
        _ => {}
    }
}

#[async_trait]
impl Screen for BrowserScreen {
    fn kind(&self) -> ScreenKind {
        ScreenKind::Browser
    }

    fn mode(&self) -> ScreenMode {
        lock(&self.options).mode
    }

    fn size(&self) -> (u32, u32) {
        match lock(&self.state).scale {
            Some(scale) => scale.picture,
            None => picture::fit(BACKGROUND_SIZE.0, BACKGROUND_SIZE.1, AGENT_LONG_SIDE),
        }
    }

    async fn screenshot(&self) -> ScreenResult<Shot> {
        let (shot, scale) = self.capture(None, AGENT_LONG_SIDE, AGENT_QUALITY).await?;
        lock(&self.state).scale = Some(scale);
        Ok(shot)
    }

    async fn zoom(&self, region: [f64; 4], long_side: u32) -> ScreenResult<Shot> {
        let size = self.size();
        picture::check_point(region[0], region[1], size)?;
        picture::check_point(region[2], region[3], size)?;
        if region[2] <= region[0] || region[3] <= region[1] {
            return Err(ScreenError::Invalid(
                "region must be x0, y0, x1, y1 with x1 > x0 and y1 > y0".to_string(),
            ));
        }
        let (x0, y0) = self.to_css(region[0], region[1]);
        let (x1, y1) = self.to_css(region[2], region[3]);
        let (shot, _) = self
            .capture(Some([x0, y0, x1, y1]), long_side, AGENT_QUALITY)
            .await?;
        Ok(shot)
    }

    async fn act(&self, action: &Action) -> ScreenResult<()> {
        let size = self.size();
        match action {
            Action::Click {
                x,
                y,
                button,
                count,
                modifiers,
            } => {
                picture::check_point(*x, *y, size)?;
                let mods = Mods::parse_list(modifiers)?;
                let (x, y) = self.to_css(*x, *y);
                self.mouse_click_css(x, y, *button, *count, mods).await
            }
            Action::Move { x, y } => {
                picture::check_point(*x, *y, size)?;
                let (x, y) = self.to_css(*x, *y);
                self.mouse_move_css(x, y).await
            }
            Action::Drag { from, to } => {
                picture::check_point(from.0, from.1, size)?;
                picture::check_point(to.0, to.1, size)?;
                let (fx, fy) = self.to_css(from.0, from.1);
                let (tx, ty) = self.to_css(to.0, to.1);
                self.mouse_move_css(fx, fy).await?;
                self.mouse(
                    "mousePressed",
                    fx,
                    fy,
                    Some(Button::Left),
                    1,
                    Mods::default(),
                    1,
                )
                .await?;
                for step in 1..=10 {
                    let t = f64::from(step) / 10.0;
                    self.mouse(
                        "mouseMoved",
                        fx + (tx - fx) * t,
                        fy + (ty - fy) * t,
                        Some(Button::Left),
                        0,
                        Mods::default(),
                        1,
                    )
                    .await?;
                    tokio::time::sleep(Duration::from_millis(16)).await;
                }
                self.mouse(
                    "mouseReleased",
                    tx,
                    ty,
                    Some(Button::Left),
                    1,
                    Mods::default(),
                    0,
                )
                .await
            }
            Action::MouseDown { x, y, button } => {
                picture::check_point(*x, *y, size)?;
                let (x, y) = self.to_css(*x, *y);
                self.mouse(
                    "mousePressed",
                    x,
                    y,
                    Some(*button),
                    1,
                    Mods::default(),
                    button_mask(*button),
                )
                .await
            }
            Action::MouseUp { x, y, button } => {
                picture::check_point(*x, *y, size)?;
                let (x, y) = self.to_css(*x, *y);
                self.mouse("mouseReleased", x, y, Some(*button), 1, Mods::default(), 0)
                    .await
            }
            Action::Type { text } => self.type_text(text).await,
            Action::Key { combo } => self.press(&parse_combo(combo)?).await,
            Action::HoldKey { combo, millis } => {
                let combo = parse_combo(combo)?;
                self.modifier_keys(combo.mods, true).await?;
                self.key_event("rawKeyDown", &combo, false).await?;
                tokio::time::sleep(Duration::from_millis((*millis).min(10_000))).await;
                self.key_event("keyUp", &combo, false).await?;
                self.modifier_keys(combo.mods, false).await
            }
            Action::Scroll { x, y, dx, dy } => {
                picture::check_point(*x, *y, size)?;
                let (x, y) = self.to_css(*x, *y);
                let (cdp, active) = self.conn().await?;
                cdp.call(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx * 100.0, "deltaY": dy * 100.0 }),
                    Some(&active.session),
                )
                .await?;
                Ok(())
            }
        }
    }

    fn frames(&self) -> Option<Frames> {
        Some(self.frames.subscribe())
    }

    async fn set_live(&self, on: bool) {
        if self.live.swap(on, Ordering::SeqCst) == on {
            return;
        }
        let Ok((cdp, active)) = self.conn().await else {
            return;
        };
        if on {
            start_screencast(&cdp, &active.session).await;
            // A background page only sends a frame when something changes; start with one.
            if let Ok((shot, _)) = self.capture(None, AGENT_LONG_SIDE, LIVE_QUALITY).await {
                self.frames.send_replace(Some(Arc::new(shot)));
            }
        } else {
            let _ = cdp
                .call("Page.stopScreencast", json!({}), Some(&active.session))
                .await;
        }
    }

    fn page(&self) -> PageInfo {
        lock(&self.state).info.clone()
    }

    async fn set_mode(&self, mode: ScreenMode) -> ScreenResult<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(ScreenError::Closed);
        }
        let options = {
            let mut options = lock(&self.options);
            if options.mode == mode {
                return Ok(());
            }
            options.mode = mode;
            options.clone()
        };
        let urls = self.open_urls().await;
        self.stop().await;
        self.start(&options, &urls).await
    }

    fn browser(&self) -> Option<&BrowserScreen> {
        Some(self)
    }

    async fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop().await;
        let options = lock(&self.options).clone();
        if options.temporary_profile {
            // Windows keeps the files locked for a moment after the browser exits.
            tokio::spawn(async move {
                for _ in 0..20 {
                    if std::fs::remove_dir_all(&options.profile).is_ok()
                        || !options.profile.exists()
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            });
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(mode: ScreenMode) -> BrowserOptions {
        BrowserOptions {
            exe: PathBuf::from("chrome"),
            profile: PathBuf::from("profile"),
            temporary_profile: true,
            mode,
            url: None,
            downloads: PathBuf::from("downloads"),
        }
    }

    #[test]
    fn background_runs_headless_and_visible_does_not() {
        let background = launch_args(&options(ScreenMode::Background), &[]);
        assert!(background.contains(&"--headless=new".to_string()));
        assert!(background.contains(&"--remote-debugging-port=0".to_string()));
        assert!(
            background
                .iter()
                .any(|arg| arg.starts_with("--user-data-dir="))
        );
        assert_eq!(background.last().map(String::as_str), Some("about:blank"));
        let visible = launch_args(
            &options(ScreenMode::Visible),
            &["https://example.com".to_string()],
        );
        assert!(!visible.iter().any(|arg| arg.starts_with("--headless")));
        assert_eq!(
            visible.last().map(String::as_str),
            Some("https://example.com")
        );
    }

    #[test]
    fn agents_open_web_pages_only() {
        assert_eq!(
            check_url("https://example.com").unwrap(),
            "https://example.com"
        );
        assert_eq!(check_url("example.com/a").unwrap(), "https://example.com/a");
        assert_eq!(
            check_url("localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        assert!(check_url("javascript:alert(1)").is_err());
        assert!(check_url("chrome://settings").is_err());
        assert!(check_url("edge://settings/passwords").is_err());
        assert!(check_url("  ").is_err());
        assert!(check_url("file:///C:/site/index.html").is_ok());
    }

    #[test]
    fn a_dialog_waits_and_an_alert_does_not() {
        let state = Mutex::new(State {
            active: Some(Active {
                target: "T".to_string(),
                session: "S".to_string(),
            }),
            ..State::default()
        });
        let (frames, _) = watch::channel(None);
        // No browser behind it: handle_event only needs to notify, which a closed channel ignores.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                if let Ok((socket, _)) = listener.accept().await {
                    let _ = tokio_tungstenite::accept_async(socket).await;
                }
            });
            let cdp = Cdp::connect(&format!("ws://127.0.0.1:{port}")).await.unwrap();
            handle_event(
                &cdp,
                &state,
                &frames,
                &CdpEvent {
                    method: "Page.javascriptDialogOpening".to_string(),
                    params: json!({ "type": "confirm", "message": "Delete it?" }),
                    session: Some("S".to_string()),
                },
            );
            assert_eq!(lock(&state).dialog.as_deref(), Some("confirm: Delete it?"));
            handle_event(
                &cdp,
                &state,
                &frames,
                &CdpEvent {
                    method: "Target.targetInfoChanged".to_string(),
                    params: json!({ "targetInfo": { "targetId": "T", "url": "https://a.test/", "title": "A" } }),
                    session: None,
                },
            );
            assert_eq!(lock(&state).info.title.as_deref(), Some("A"));
            handle_event(
                &cdp,
                &state,
                &frames,
                &CdpEvent {
                    method: "Target.targetDestroyed".to_string(),
                    params: json!({ "targetId": "T" }),
                    session: None,
                },
            );
            assert!(lock(&state).active.is_none());
        });
    }

    /// Drives a real browser in the background. Run with `cargo test -p legate-computer -- --ignored`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts a real browser"]
    async fn a_background_browser_round_trip() {
        let Some(exe) = find_browser("auto") else {
            eprintln!("no Chrome or Edge here");
            return;
        };
        let root = std::env::temp_dir().join(format!("legate-browser-test-{}", std::process::id()));
        let screen = BrowserScreen::open(BrowserOptions {
            exe,
            profile: root.join("profile"),
            temporary_profile: true,
            mode: ScreenMode::Background,
            url: Some("data:text/html,<title>T</title><h1>Hello</h1><input placeholder=Name><button onclick=\"document.title='clicked '+document.querySelector('input').value\">Go</button>".to_string()),
            downloads: root.join("downloads"),
        })
        .await
        .unwrap();
        eprintln!("opened");
        screen.settle().await;
        eprintln!("settled");
        let shot = screen.screenshot().await.unwrap();
        assert_eq!((shot.width, shot.height), BACKGROUND_SIZE);
        eprintln!("shot {}x{}", shot.width, shot.height);
        let snapshot = screen.snapshot().await.unwrap();
        eprintln!("{snapshot}");
        assert!(snapshot.contains("heading 1 \"Hello\""), "{snapshot}");
        let input = snapshot
            .lines()
            .find(|line| line.contains("textbox"))
            .unwrap();
        let input_ref = input
            .split("[ref=")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_string();
        let button = snapshot
            .lines()
            .find(|line| line.contains("button \"Go\""))
            .unwrap();
        let button_ref = button
            .split("[ref=")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_string();
        screen
            .type_ref(&input_ref, "Ada", true, false)
            .await
            .unwrap();
        screen
            .click_ref(&button_ref, 1, Button::Left)
            .await
            .unwrap();
        screen.settle().await;
        let text = screen.eval("document.title").await.unwrap();
        assert_eq!(text, Value::String("clicked Ada".to_string()));
        let mut frames = screen.frames().unwrap();
        screen.set_live(true).await;
        eprintln!("live");
        tokio::time::timeout(Duration::from_secs(10), frames.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(frames.borrow().is_some());
        screen.close().await;
        assert!(matches!(
            screen.screenshot().await,
            Err(ScreenError::Closed)
        ));
    }
}
