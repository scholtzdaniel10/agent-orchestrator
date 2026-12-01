//! The hub: every open screen, who drives it, its MCP server, and its live view.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use legate_bridge::{Bridge, BridgeInfo, start_bridge};
use legate_core::{
    ComputerPrefs, ComputerUse, JobAccess, PersonInput, ScreenDriver, ScreenInfo, ScreenKind,
    ScreenMode, ScreenState,
};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::browser::{BrowserOptions, BrowserScreen, find_browser};
use crate::error::{ScreenError, ScreenResult};
use crate::live::LiveServer;
use crate::screen::{Action, Button, Screen, Shot};

/// How long an agent waits for the person to hand a screen back before its call returns.
const PERSON_WAIT: Duration = Duration::from_secs(10 * 60);
/// On the person's desktop, the agent goes on once they have left the mouse and keyboard
/// alone this long.
const QUIET_BEFORE_RESUMING: Duration = Duration::from_secs(3);
/// Pictures a second for screens that cannot push their own (desktop, virtual).
const POLL_EVERY: Duration = Duration::from_millis(400);
/// Closed screens the panel keeps, with their last picture.
const KEEP_CLOSED: usize = 8;

/// What to open.
#[derive(Debug, Clone)]
pub struct OpenRequest {
    pub kind: ScreenKind,
    /// `None` uses Settings' default.
    pub mode: Option<ScreenMode>,
    pub url: Option<String>,
    pub title: String,
    pub job: Option<String>,
    /// The job's access; starting programs on a virtual desktop needs `full`.
    pub access: JobAccess,
}

impl OpenRequest {
    pub fn for_job(job: &str, title: &str, computer: &ComputerUse, access: JobAccess) -> Self {
        Self {
            kind: computer.kind,
            mode: Some(computer.mode),
            url: computer.url.clone(),
            title: title.to_string(),
            job: Some(job.to_string()),
            access,
        }
    }
}

pub(crate) struct Entry {
    pub(crate) id: String,
    pub(crate) screen: Arc<dyn Screen>,
    pub(crate) info: Mutex<ScreenInfo>,
    driver: watch::Sender<ScreenDriver>,
    bridge: Mutex<Option<Bridge>>,
    viewers: AtomicUsize,
    pub(crate) frames: watch::Sender<Option<Arc<Shot>>>,
    feeder: Mutex<Option<JoinHandle<()>>>,
    shared_profile: bool,
    /// Where the agent's mouse is, in picture pixels.
    pub(crate) mouse: Mutex<(f64, f64)>,
}

impl Entry {
    pub(crate) fn info(&self) -> ScreenInfo {
        lock(&self.info).clone()
    }
}

/// Every open screen.
pub struct Hub {
    me: Weak<Hub>,
    data_dir: PathBuf,
    prefs: Mutex<ComputerPrefs>,
    screens: Mutex<BTreeMap<String, Arc<Entry>>>,
    list: watch::Sender<Vec<ScreenInfo>>,
    live: Mutex<Option<LiveServer>>,
    shared_profile_in_use: Mutex<bool>,
    next: AtomicU64,
    /// Screens that closed, newest last, with their last picture.
    closed: Mutex<std::collections::VecDeque<(ScreenInfo, Option<Arc<Shot>>)>>,
}

impl Hub {
    /// `data_dir` is Legate's data folder; screens keep their profiles and downloads under
    /// `computer/` in it.
    pub fn new(data_dir: PathBuf, prefs: ComputerPrefs) -> Arc<Self> {
        let (list, _) = watch::channel(Vec::new());
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            data_dir,
            prefs: Mutex::new(prefs),
            screens: Mutex::new(BTreeMap::new()),
            list,
            live: Mutex::new(None),
            shared_profile_in_use: Mutex::new(false),
            next: AtomicU64::new(1),
            closed: Mutex::new(std::collections::VecDeque::new()),
        })
    }

    pub fn set_prefs(&self, prefs: ComputerPrefs) {
        *lock(&self.prefs) = prefs;
    }

    pub fn prefs(&self) -> ComputerPrefs {
        lock(&self.prefs).clone()
    }

    /// Every open screen, oldest first, then the ones that closed lately.
    pub fn list(&self) -> Vec<ScreenInfo> {
        let mut list: Vec<ScreenInfo> = lock(&self.screens)
            .values()
            .map(|entry| entry.info())
            .collect();
        list.extend(lock(&self.closed).iter().map(|(info, _)| info.clone()));
        list
    }

    /// Forget a closed screen.
    pub fn dismiss(&self, id: &str) {
        let before = lock(&self.closed).len();
        lock(&self.closed).retain(|(info, _)| info.id != id);
        if lock(&self.closed).len() != before {
            self.publish();
        }
    }

    /// The list as it changes.
    pub fn watch(&self) -> watch::Receiver<Vec<ScreenInfo>> {
        self.list.subscribe()
    }

    fn publish(&self) {
        self.list.send_replace(self.list());
    }

    pub(crate) fn entry(&self, id: &str) -> ScreenResult<Arc<Entry>> {
        lock(&self.screens)
            .get(id)
            .cloned()
            .ok_or(ScreenError::Closed)
    }

    /// Open a screen and its MCP server. Returns the screen and how a run reaches its tools.
    pub async fn open(&self, request: OpenRequest) -> ScreenResult<(ScreenInfo, BridgeInfo)> {
        let prefs = self.prefs();
        if !prefs.enabled {
            return Err(ScreenError::Unavailable(
                "computer use is off in Settings".to_string(),
            ));
        }
        let open = lock(&self.screens).len();
        if open >= prefs.max_screens as usize {
            return Err(ScreenError::Unavailable(format!(
                "{open} screens are already open, the most Settings allows; close one first"
            )));
        }
        if request.kind == ScreenKind::Desktop && !prefs.allow_desktop {
            return Err(ScreenError::Unavailable(
                "jobs may not use your own desktop; Settings, Computer use can allow it"
                    .to_string(),
            ));
        }
        let number = self.next.fetch_add(1, Ordering::SeqCst);
        let id = format!("s{number}-{}", short_token()?);
        let mode = if request.kind.can_run_in_background() {
            request.mode.unwrap_or(prefs.default_mode)
        } else {
            ScreenMode::Visible
        };
        let (screen, shared_profile) = self.start_screen(&id, &request, mode, &prefs).await?;
        let (width, height) = screen.size();
        let (frames, _) = watch::channel(None);
        let (driver, _) = watch::channel(ScreenDriver::Agent);
        let live = self.live_urls(&id).await;
        let page = screen.page();
        let info = ScreenInfo {
            id: id.clone(),
            title: request.title.clone(),
            kind: request.kind,
            mode,
            state: ScreenState::Ready,
            driver: ScreenDriver::Agent,
            job: request.job.clone(),
            url: page.url,
            page_title: page.title,
            width,
            height,
            live_url: live.as_ref().map(|(live, _)| live.clone()),
            shot_url: live.map(|(_, shot)| shot),
            needs_person: None,
            last_action: None,
            error: None,
            opened_at: now_millis(),
            actions: 0,
        };
        let entry = Arc::new(Entry {
            id: id.clone(),
            screen: Arc::clone(&screen),
            info: Mutex::new(info.clone()),
            driver,
            bridge: Mutex::new(None),
            viewers: AtomicUsize::new(0),
            frames,
            feeder: Mutex::new(None),
            shared_profile,
            mouse: Mutex::new((f64::from(width) / 2.0, f64::from(height) / 2.0)),
        });
        let tools = crate::tools::screen_tools(self.me.clone(), &id, request.kind, request.access);
        let bridge = match start_bridge(tools).await {
            Ok(bridge) => bridge,
            Err(err) => {
                screen.close().await;
                self.release_profile(shared_profile);
                return Err(ScreenError::failed(err));
            }
        };
        let bridge_info = bridge.info().clone();
        *lock(&entry.bridge) = Some(bridge);
        lock(&self.screens).insert(id, entry);
        self.publish();
        Ok((info, bridge_info))
    }

    async fn start_screen(
        &self,
        id: &str,
        request: &OpenRequest,
        mode: ScreenMode,
        prefs: &ComputerPrefs,
    ) -> ScreenResult<(Arc<dyn Screen>, bool)> {
        let root = self.data_dir.join("computer");
        match request.kind {
            ScreenKind::Browser => {
                let exe = find_browser(&prefs.browser).ok_or_else(|| {
                    ScreenError::Unavailable(if prefs.browser == "auto" {
                        "a browser screen needs Chrome or Edge, and neither is installed"
                            .to_string()
                    } else {
                        format!("the browser in Settings ({}) is not there", prefs.browser)
                    })
                })?;
                let shared = prefs.keep_sign_ins && self.claim_profile();
                let (profile, temporary) = if shared {
                    (root.join("browser-profile"), false)
                } else {
                    (root.join("screens").join(id).join("profile"), true)
                };
                let options = BrowserOptions {
                    exe,
                    profile,
                    temporary_profile: temporary,
                    mode,
                    url: request.url.clone(),
                    downloads: root.join("downloads").join(id),
                };
                match BrowserScreen::open(options.clone()).await {
                    Ok(screen) => Ok((screen as Arc<dyn Screen>, shared)),
                    // The kept profile is busy (another browser has it open): use a fresh one.
                    Err(ScreenError::Unavailable(_)) if shared => {
                        self.release_profile(true);
                        let fresh = BrowserOptions {
                            profile: root.join("screens").join(id).join("profile"),
                            temporary_profile: true,
                            ..options
                        };
                        let screen = BrowserScreen::open(fresh).await?;
                        Ok((screen as Arc<dyn Screen>, false))
                    }
                    Err(err) => {
                        self.release_profile(shared);
                        Err(err)
                    }
                }
            }
            ScreenKind::Virtual => {
                use crate::virtual_display::{Host, VirtualOptions, VirtualScreen};
                let distro = Some(prefs.wsl_distro.clone()).filter(|distro| !distro.is_empty());
                let start = request.url.as_deref().map(browser_command);
                let screen = VirtualScreen::open(VirtualOptions {
                    host: Host::default_for_platform(distro),
                    width: crate::browser::BACKGROUND_SIZE.0,
                    height: crate::browser::BACKGROUND_SIZE.1,
                    start,
                })
                .await?;
                Ok((screen as Arc<dyn Screen>, false))
            }
            ScreenKind::Desktop => {
                #[cfg(windows)]
                {
                    use crate::desktop::{DesktopOptions, DesktopScreen};
                    let screen = DesktopScreen::open(DesktopOptions {
                        pause_on_input: prefs.pause_on_input,
                        show_border: true,
                    })
                    .await?;
                    Ok((screen as Arc<dyn Screen>, false))
                }
                #[cfg(not(windows))]
                {
                    Err(ScreenError::Unavailable(
                        "driving your own desktop works on Windows only for now".to_string(),
                    ))
                }
            }
        }
    }

    fn claim_profile(&self) -> bool {
        let mut busy = lock(&self.shared_profile_in_use);
        if *busy {
            return false;
        }
        *busy = true;
        true
    }

    fn release_profile(&self, shared: bool) {
        if shared {
            *lock(&self.shared_profile_in_use) = false;
        }
    }

    /// Close a screen, its MCP server and its live view.
    pub async fn close(&self, id: &str) {
        let entry = lock(&self.screens).get(id).cloned();
        let Some(entry) = entry else {
            return;
        };
        // Keep the last picture, so the panel can show where the work ended.
        let current = entry.frames.borrow().clone();
        let last = match current {
            Some(frame) => Some(frame),
            None => tokio::time::timeout(Duration::from_secs(3), entry.screen.screenshot())
                .await
                .ok()
                .and_then(Result::ok)
                .map(Arc::new),
        };
        lock(&self.screens).remove(id);
        if let Some(feeder) = lock(&entry.feeder).take() {
            feeder.abort();
        }
        let bridge = lock(&entry.bridge).take();
        if let Some(bridge) = bridge {
            let _ = bridge.close().await;
        }
        entry.screen.close().await;
        // Anyone waiting on the person gets an answer.
        entry.driver.send_replace(ScreenDriver::Agent);
        self.release_profile(entry.shared_profile);
        let mut info = entry.info();
        info.state = ScreenState::Closed;
        info.driver = ScreenDriver::Agent;
        info.needs_person = None;
        info.live_url = None;
        if last.is_none() {
            info.shot_url = None;
        }
        {
            let mut closed = lock(&self.closed);
            closed.push_back((info, last));
            while closed.len() > KEEP_CLOSED {
                closed.pop_front();
            }
        }
        self.publish();
    }

    /// Close every screen a job opened.
    pub async fn close_for_job(&self, job: &str) {
        let ids: Vec<String> = lock(&self.screens)
            .values()
            .filter(|entry| lock(&entry.info).job.as_deref() == Some(job))
            .map(|entry| entry.id.clone())
            .collect();
        for id in ids {
            self.close(&id).await;
        }
    }

    pub async fn close_all(&self) {
        let ids: Vec<String> = lock(&self.screens).keys().cloned().collect();
        for id in ids {
            self.close(&id).await;
        }
        if let Some(live) = lock(&self.live).take() {
            live.stop();
        }
    }

    /// The person takes the screen: the agent's next action waits until they hand it back.
    pub fn take_over(&self, id: &str) -> ScreenResult<()> {
        let entry = self.entry(id)?;
        entry.driver.send_replace(ScreenDriver::Person);
        self.update(&entry, |info| info.driver = ScreenDriver::Person);
        Ok(())
    }

    /// The person gives the screen back to the agent.
    pub fn hand_back(&self, id: &str) -> ScreenResult<()> {
        let entry = self.entry(id)?;
        entry.driver.send_replace(ScreenDriver::Agent);
        self.update(&entry, |info| {
            info.driver = ScreenDriver::Agent;
            info.needs_person = None;
        });
        Ok(())
    }

    /// Switch a screen between background and visible.
    pub async fn set_mode(&self, id: &str, mode: ScreenMode) -> ScreenResult<()> {
        let entry = self.entry(id)?;
        self.update(&entry, |info| info.state = ScreenState::Starting);
        let outcome = entry.screen.set_mode(mode).await;
        let (width, height) = entry.screen.size();
        self.update(&entry, |info| {
            info.state = ScreenState::Ready;
            if outcome.is_ok() {
                info.mode = mode;
                info.width = width;
                info.height = height;
            }
        });
        // The browser restarted: live pictures come from the new one.
        if entry.viewers.load(Ordering::SeqCst) > 0 {
            entry.screen.set_live(true).await;
            self.restart_feeder(&entry);
        }
        outcome
    }

    /// Input the person sends from the live view. Only while they have the screen.
    pub async fn person_input(&self, id: &str, input: PersonInput) -> ScreenResult<()> {
        let entry = self.entry(id)?;
        if *entry.driver.borrow() != ScreenDriver::Person {
            return Err(ScreenError::Invalid(
                "take over the screen before using it".to_string(),
            ));
        }
        let action = match input {
            PersonInput::Click {
                x,
                y,
                button,
                count,
            } => Action::Click {
                x,
                y,
                button: button
                    .as_deref()
                    .and_then(Button::parse)
                    .unwrap_or(Button::Left),
                count: count.unwrap_or(1).clamp(1, 3),
                modifiers: Vec::new(),
            },
            PersonInput::Move { x, y } => Action::Move { x, y },
            PersonInput::Scroll { x, y, dx, dy } => Action::Scroll { x, y, dx, dy },
            PersonInput::Text { text } => Action::Type { text },
            PersonInput::Key { combo } => Action::Key { combo },
            PersonInput::Navigate { url } => {
                let browser = entry.screen.browser().ok_or_else(|| {
                    ScreenError::Unsupported("only a browser has an address bar".to_string())
                })?;
                browser.navigate(&url).await?;
                self.note_page(&entry);
                return Ok(());
            }
        };
        // The person's input lands where they see it: make sure the scale is current.
        if entry.screen.kind() == ScreenKind::Browser
            && matches!(
                action,
                Action::Click { .. } | Action::Move { .. } | Action::Scroll { .. }
            )
        {
            let _ = entry.screen.screenshot().await;
        }
        entry.screen.act(&action).await?;
        self.note_page(&entry);
        Ok(())
    }

    /// One JPEG of the screen now (for a thumbnail).
    pub async fn shot(&self, id: &str) -> ScreenResult<Arc<Shot>> {
        if let Some(last) = lock(&self.closed)
            .iter()
            .find(|(info, _)| info.id == id)
            .and_then(|(_, last)| last.clone())
        {
            return Ok(last);
        }
        let entry = self.entry(id)?;
        let current = entry.frames.borrow().clone();
        if let Some(frame) = current {
            return Ok(frame);
        }
        let shot = Arc::new(entry.screen.screenshot().await?);
        Ok(shot)
    }

    // ---- For the tools ------------------------------------------------------------------

    /// Wait until the agent may act: the person does not have the screen, and on their own
    /// desktop they have left the mouse and keyboard alone for a moment.
    pub(crate) async fn agent_turn(&self, entry: &Arc<Entry>) -> ScreenResult<()> {
        let mut driver = entry.driver.subscribe();
        if *driver.borrow() == ScreenDriver::Person {
            let waited = tokio::time::timeout(PERSON_WAIT, async {
                while *driver.borrow_and_update() == ScreenDriver::Person {
                    if driver.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
            if waited.is_err() {
                return Err(ScreenError::Person(
                    "the person still has the screen; try again later".to_string(),
                ));
            }
            if !lock(&self.screens).contains_key(&entry.id) {
                return Err(ScreenError::Closed);
            }
        }
        if let Some(age) = entry.screen.person_input_age()
            && age < QUIET_BEFORE_RESUMING
        {
            self.update(entry, |info| info.state = ScreenState::Paused);
            let deadline = Instant::now() + PERSON_WAIT;
            loop {
                match entry.screen.person_input_age() {
                    Some(age) if age < QUIET_BEFORE_RESUMING => {}
                    _ => break,
                }
                if Instant::now() >= deadline {
                    return Err(ScreenError::Person(
                        "the person is still using the computer; try again later".to_string(),
                    ));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            self.update(entry, |info| info.state = ScreenState::Ready);
            return Err(ScreenError::Person(
                "the person used the mouse or keyboard, so you waited until they stopped; the screen may have changed: take a new screenshot before acting".to_string(),
            ));
        }
        Ok(())
    }

    /// The agent asks the person to do something on the screen (sign in, solve a check), and
    /// waits until they hand it back.
    pub(crate) async fn ask_person(&self, entry: &Arc<Entry>, reason: &str) -> ScreenResult<bool> {
        let mut driver = entry.driver.subscribe();
        entry.driver.send_replace(ScreenDriver::Person);
        driver.borrow_and_update();
        self.update(entry, |info| {
            info.driver = ScreenDriver::Person;
            info.needs_person = Some(reason.to_string());
        });
        let handed_back = tokio::time::timeout(PERSON_WAIT, async {
            loop {
                if driver.changed().await.is_err() {
                    return;
                }
                if *driver.borrow_and_update() == ScreenDriver::Agent {
                    return;
                }
            }
        })
        .await
        .is_ok();
        if !lock(&self.screens).contains_key(&entry.id) {
            return Err(ScreenError::Closed);
        }
        Ok(handed_back)
    }

    pub(crate) fn note_action(&self, entry: &Arc<Entry>, what: String) {
        let page = entry.screen.page();
        let (width, height) = entry.screen.size();
        self.update(entry, |info| {
            info.actions += 1;
            info.last_action = Some(what);
            info.url = page.url;
            info.page_title = page.title;
            info.width = width;
            info.height = height;
            info.error = None;
        });
    }

    pub(crate) fn note_page(&self, entry: &Arc<Entry>) {
        let page = entry.screen.page();
        self.update(entry, |info| {
            info.url = page.url;
            info.page_title = page.title;
        });
    }

    pub(crate) fn note_error(&self, entry: &Arc<Entry>, error: &str) {
        self.update(entry, |info| info.error = Some(error.to_string()));
    }

    fn update(&self, entry: &Arc<Entry>, change: impl FnOnce(&mut ScreenInfo)) {
        {
            let mut info = lock(&entry.info);
            let before = info.clone();
            change(&mut info);
            if *info == before {
                return;
            }
        }
        self.publish();
    }

    // ---- Live view -----------------------------------------------------------------------

    async fn live_urls(&self, id: &str) -> Option<(String, String)> {
        let base = {
            let live = lock(&self.live);
            live.as_ref().map(LiveServer::base)
        };
        let base = match base {
            Some(base) => base,
            None => {
                let server = LiveServer::start(self.me.clone()).await.ok()?;
                let base = server.base();
                let mut live = lock(&self.live);
                match live.as_ref() {
                    // Another screen started one at the same time: use it.
                    Some(existing) => existing.base(),
                    None => {
                        *live = Some(server);
                        base
                    }
                }
            }
        };
        Some((format!("{base}/{id}/live"), format!("{base}/{id}/shot")))
    }

    /// A viewer started watching: start pictures flowing.
    pub(crate) async fn viewer_joined(&self, entry: &Arc<Entry>) {
        if entry.viewers.fetch_add(1, Ordering::SeqCst) == 0 {
            entry.screen.set_live(true).await;
            self.restart_feeder(entry);
        }
    }

    /// A viewer left: stop when nobody is watching.
    pub(crate) fn viewer_left(&self, entry: &Arc<Entry>) {
        if entry.viewers.fetch_sub(1, Ordering::SeqCst) == 1 {
            if let Some(feeder) = lock(&entry.feeder).take() {
                feeder.abort();
            }
            let screen = Arc::clone(&entry.screen);
            tokio::spawn(async move { screen.set_live(false).await });
        }
    }

    fn restart_feeder(&self, entry: &Arc<Entry>) {
        if let Some(old) = lock(&entry.feeder).take() {
            old.abort();
        }
        let screen = Arc::clone(&entry.screen);
        let frames = entry.frames.clone();
        let feeder = match screen.frames() {
            // The screen pushes pictures (a browser's screencast): pass them on.
            Some(mut pushed) => tokio::spawn(async move {
                if let Some(frame) = pushed.borrow_and_update().clone() {
                    frames.send_replace(Some(frame));
                }
                while pushed.changed().await.is_ok() {
                    let frame = pushed.borrow_and_update().clone();
                    if frame.is_some() {
                        frames.send_replace(frame);
                    }
                }
            }),
            // Otherwise take pictures while someone watches.
            None => tokio::spawn(async move {
                loop {
                    if let Ok(shot) = screen.screenshot().await {
                        frames.send_replace(Some(Arc::new(shot)));
                    }
                    tokio::time::sleep(POLL_EVERY).await;
                }
            }),
        };
        *lock(&entry.feeder) = Some(feeder);
    }
}

/// A shell command that opens `url` in the first browser a virtual desktop has.
fn browser_command(url: &str) -> String {
    let quoted = format!("'{}'", url.replace('\'', r"'\''"));
    format!(
        "for b in chromium chromium-browser google-chrome firefox; do command -v $b >/dev/null 2>&1 && exec $b {quoted}; done; exec xterm"
    )
}

pub(crate) fn short_token() -> ScreenResult<String> {
    let mut bytes = [0u8; 6];
    getrandom::getrandom(&mut bytes).map_err(ScreenError::failed)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) fn now_millis() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp_nanos() as i64 / 1_000_000
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_virtual_desktop_opens_its_browser_on_the_url() {
        let command = browser_command("https://example.com/?q=it's");
        assert!(command.contains(r"'https://example.com/?q=it'\''s'"));
        assert!(command.ends_with("exec xterm"));
    }

    #[tokio::test]
    async fn my_desktop_needs_permission_and_the_limit_holds() {
        let dir = std::env::temp_dir().join(format!("legate-hub-test-{}", std::process::id()));
        let hub = Hub::new(dir, ComputerPrefs::default());
        let request = OpenRequest {
            kind: ScreenKind::Desktop,
            mode: None,
            url: None,
            title: "t".to_string(),
            job: None,
            access: JobAccess::Read,
        };
        let err = hub.open(request.clone()).await.unwrap_err();
        assert!(
            err.to_string().contains("may not use your own desktop"),
            "{err}"
        );
        hub.set_prefs(ComputerPrefs {
            enabled: false,
            ..ComputerPrefs::default()
        });
        let err = hub.open(request).await.unwrap_err();
        assert!(err.to_string().contains("off in Settings"), "{err}");
        assert!(hub.list().is_empty());
    }
}
