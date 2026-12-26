//! A Linux desktop on a virtual display (Xvfb), native on Linux and in WSL on Windows.
//!
//! Nothing is shown on the person's screen. Legate takes screenshots and streams them to its own panel.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use legate_core::{ScreenKind, ScreenMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;
use tokio::time::timeout;

use crate::error::{ScreenError, ScreenResult};
use crate::keys::{self, Mods};
use crate::picture;
use crate::screen::{Action, Button, PageInfo, Screen, Shot};

const DISPLAY_MIN: u32 = 90;
const DISPLAY_MAX: u32 = 140;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INSTALL: &str = "sudo apt-get install -y xvfb xdotool imagemagick openbox xterm";
const MISS_XVFB: &str = "Xvfb";
const MISS_XDOTOOL: &str = "xdotool";
const MISS_SHOT: &str = "a screenshot tool (import, or xwd and convert, or ffmpeg)";

/// Where the virtual desktop runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// This machine. It needs to be Linux.
    Native,
    /// A WSL distro. `None` uses the default distro.
    Wsl { distro: Option<String> },
}

impl Host {
    /// WSL on Windows, this machine on any other system.
    pub fn default_for_platform(distro: Option<String>) -> Self {
        if cfg!(windows) {
            Self::Wsl { distro }
        } else {
            Self::Native
        }
    }
}

/// How to open a virtual desktop. The default size is 1280x800.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualOptions {
    pub host: Host,
    pub width: u32,
    pub height: u32,
    /// A shell command started once the display is up, for example
    /// `firefox https://example.com`. `None` starts the first installed browser, or xterm.
    pub start: Option<String>,
}

impl Default for VirtualOptions {
    fn default() -> Self {
        Self {
            host: Host::default_for_platform(None),
            width: 1280,
            height: 800,
            start: None,
        }
    }
}

/// Whether a host can run a virtual desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Readiness {
    pub ready: bool,
    /// Tools that are not installed.
    pub missing: Vec<String>,
    /// The command the person runs to install what is needed.
    pub install: String,
    /// Set when `wsl.exe` is missing or the distro does not exist.
    pub note: Option<String>,
}

/// Look for Xvfb, xdotool, and a screenshot tool. This never installs anything.
pub async fn check(host: &Host) -> Readiness {
    let install = install_line(host);
    if matches!(host, Host::Native) && cfg!(windows) {
        return Readiness {
            ready: false,
            missing: all_missing(),
            install,
            note: Some("A virtual desktop needs Linux. On Windows it runs inside WSL.".to_string()),
        };
    }
    match run_once(host, &probe_script(), probe_timeout(host)).await {
        Ok(output) if output.status.success() => {
            let missing = missing_from_probe(&decode_output(&output.stdout));
            Readiness {
                ready: missing.is_empty(),
                missing,
                install,
                note: None,
            }
        }
        Ok(output) => {
            let stderr = decode_output(&output.stderr);
            let note = match host {
                Host::Wsl { distro } => wsl_failure_note(distro.as_deref(), &stderr),
                Host::Native => native_failure_note(&stderr),
            };
            Readiness {
                ready: false,
                missing: all_missing(),
                install,
                note: Some(note),
            }
        }
        Err(ProbeError::NotFound) => {
            let note = match host {
                Host::Wsl { .. } => "wsl.exe is not installed.",
                Host::Native => "bash is not installed.",
            };
            Readiness {
                ready: false,
                missing: all_missing(),
                install,
                note: Some(note.to_string()),
            }
        }
        Err(ProbeError::TimedOut) => {
            let note = match host {
                Host::Wsl { .. } => "WSL did not respond.",
                Host::Native => "the desktop check timed out.",
            };
            Readiness {
                ready: false,
                missing: all_missing(),
                install,
                note: Some(note.to_string()),
            }
        }
        Err(ProbeError::Io(message)) => Readiness {
            ready: false,
            missing: all_missing(),
            install,
            note: Some(message),
        },
    }
}

/// A Linux desktop on a virtual display.
pub struct VirtualScreen {
    host: Host,
    width: u32,
    height: u32,
    display: AtomicU32,
    capture: StdMutex<CaptureTool>,
    shell: Mutex<Option<Shell>>,
    closed: AtomicBool,
    title: StdMutex<Option<String>>,
    pids: StdMutex<Vec<u32>>,
}

struct Shell {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    /// Bash's own messages (a syntax error ends the shell). Command stderr goes to a file.
    notes: Arc<StdMutex<Vec<u8>>>,
}

struct ShellOutput {
    status: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureTool {
    Import,
    Xwd,
    Ffmpeg,
}

enum ProbeError {
    NotFound,
    TimedOut,
    Io(String),
}

impl VirtualScreen {
    /// Start Xvfb, a window manager, and `options.start` on a free display.
    pub async fn open(options: VirtualOptions) -> ScreenResult<Arc<Self>> {
        if options.width == 0 || options.height == 0 {
            return Err(ScreenError::Invalid(
                "the desktop size must be at least 1x1".to_string(),
            ));
        }
        let readiness = check(&options.host).await;
        if !readiness.ready {
            return Err(unavailable(&readiness));
        }
        let shell = spawn_shell(&options.host).await?;
        let screen = Arc::new(Self {
            host: options.host,
            width: options.width,
            height: options.height,
            display: AtomicU32::new(0),
            capture: StdMutex::new(CaptureTool::Import),
            shell: Mutex::new(Some(shell)),
            closed: AtomicBool::new(false),
            title: StdMutex::new(None),
            pids: StdMutex::new(Vec::new()),
        });
        if let Err(err) = screen.bring_up(options.start.as_deref()).await {
            screen.close().await;
            return Err(err);
        }
        Ok(screen)
    }

    async fn bring_up(&self, start: Option<&str>) -> ScreenResult<()> {
        self.run_ok("printf ready", COMMAND_TIMEOUT).await?;
        let listing = self
            .run_ok("ls -1 /tmp/.X*-lock 2>/dev/null || true", COMMAND_TIMEOUT)
            .await?;
        let listing = String::from_utf8_lossy(&listing);
        let display = choose_display(&listing).ok_or_else(|| {
            ScreenError::Failed(format!(
                "no free X display between {DISPLAY_MIN} and {DISPLAY_MAX}"
            ))
        })?;
        self.display.store(display, Ordering::SeqCst);

        let started = self
            .run_ok(
                &xvfb_script(display, self.width, self.height),
                COMMAND_TIMEOUT,
            )
            .await?;
        let Some(pid) = first_pid(&started) else {
            return Err(ScreenError::Failed(format!(
                "Xvfb did not report a process id for display :{display}"
            )));
        };
        self.remember_pid(pid);

        if let Err(err) = self
            .run_ok(&wait_socket_script(display), COMMAND_TIMEOUT)
            .await
        {
            return Err(ScreenError::Failed(format!(
                "Xvfb did not open display :{display}: {err}"
            )));
        }
        self.run_ok(&format!("export DISPLAY=:{display}"), COMMAND_TIMEOUT)
            .await?;

        let wm = self.run_ok(&wm_script(display), COMMAND_TIMEOUT).await?;
        if let Some(pid) = first_pid(&wm) {
            self.remember_pid(pid);
        }
        self.run_ok(&xsetroot_script(display), COMMAND_TIMEOUT)
            .await?;

        let launched = self
            .run_ok(&startup_script(display, start), COMMAND_TIMEOUT)
            .await?;
        if let Some(pid) = first_pid(&launched) {
            self.remember_pid(pid);
        }

        let found = self.run_ok(&capture_probe(), COMMAND_TIMEOUT).await?;
        let name = String::from_utf8_lossy(&found);
        let Some(tool) = parse_capture(name.trim()) else {
            let readiness = check(&self.host).await;
            return Err(unavailable(&readiness));
        };
        self.set_capture(tool);
        Ok(())
    }

    async fn run(&self, script: &str) -> ScreenResult<ShellOutput> {
        self.run_for(script, COMMAND_TIMEOUT).await
    }

    async fn run_for(&self, script: &str, limit: Duration) -> ScreenResult<ShellOutput> {
        self.ensure_open()?;
        self.run_inner(script, limit, true).await
    }

    async fn run_ok(&self, script: &str, limit: Duration) -> ScreenResult<Vec<u8>> {
        let output = self.run_for(script, limit).await?;
        if output.status != 0 {
            return Err(command_failed(&output));
        }
        Ok(output.stdout)
    }

    /// Run one command. `honor_closed` is false only for the final cleanup.
    async fn run_inner(
        &self,
        script: &str,
        limit: Duration,
        honor_closed: bool,
    ) -> ScreenResult<ShellOutput> {
        let mut guard = self.shell.lock().await;
        if honor_closed && self.closed.load(Ordering::SeqCst) {
            return Err(ScreenError::Closed);
        }
        if guard.is_none() {
            return Err(ScreenError::Closed);
        }
        let nonce = nonce();
        let framed = frame_command(script, &nonce);
        let result = {
            let shell = guard.as_mut().ok_or(ScreenError::Closed)?;
            timeout(limit, drive(shell, &framed, &nonce)).await
        };
        match result {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(err)) => {
                stop_shell(&mut guard).await;
                drop(guard);
                self.closed.store(true, Ordering::SeqCst);
                self.detach_cleanup();
                Err(err)
            }
            Err(_elapsed) => {
                stop_shell(&mut guard).await;
                drop(guard);
                self.closed.store(true, Ordering::SeqCst);
                self.detach_cleanup();
                Err(ScreenError::Failed(
                    "a desktop command timed out, so the virtual desktop was closed".to_string(),
                ))
            }
        }
    }

    async fn refresh_title(&self) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(output) = self
            .run("xdotool getactivewindow getwindowname 2>/dev/null || true")
            .await
        else {
            return;
        };
        let title = if output.status == 0 {
            let text = String::from_utf8_lossy(&output.stdout);
            let text = text.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        } else {
            None
        };
        with_lock(&self.title, |slot| *slot = title);
    }

    async fn capture_shot(&self, script: &str) -> ScreenResult<Shot> {
        let stdout = self.run_ok(script, COMMAND_TIMEOUT).await?;
        shot_from_stdout(&stdout)
    }

    fn ensure_open(&self) -> ScreenResult<()> {
        if self.closed.load(Ordering::SeqCst) {
            Err(ScreenError::Closed)
        } else {
            Ok(())
        }
    }

    fn display_number(&self) -> ScreenResult<u32> {
        let display = self.display.load(Ordering::SeqCst);
        if display == 0 {
            Err(ScreenError::Failed(
                "the virtual desktop has no display".to_string(),
            ))
        } else {
            Ok(display)
        }
    }

    fn remember_pid(&self, pid: u32) {
        if pid == 0 {
            return;
        }
        with_lock(&self.pids, |pids| pids.push(pid));
    }

    fn copy_pids(&self) -> Vec<u32> {
        with_lock(&self.pids, |pids| pids.clone())
    }

    fn take_pids(&self) -> Vec<u32> {
        with_lock(&self.pids, std::mem::take)
    }

    fn set_capture(&self, tool: CaptureTool) {
        with_lock(&self.capture, |slot| *slot = tool);
    }

    fn capture_tool(&self) -> CaptureTool {
        with_lock(&self.capture, |slot| *slot)
    }

    fn detach_cleanup(&self) {
        let display = self.display.load(Ordering::SeqCst);
        if display == 0 {
            return;
        }
        let script = cleanup_script(display, &self.copy_pids());
        if let Err(err) = spawn_detached(&self.host, &script) {
            tracing::debug!("virtual desktop cleanup did not start: {err}");
        }
    }

    async fn kill_shell(&self) {
        let mut guard = self.shell.lock().await;
        stop_shell(&mut guard).await;
    }
}

#[async_trait]
impl Screen for VirtualScreen {
    fn kind(&self) -> ScreenKind {
        ScreenKind::Virtual
    }

    fn mode(&self) -> ScreenMode {
        ScreenMode::Background
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    async fn screenshot(&self) -> ScreenResult<Shot> {
        self.ensure_open()?;
        let display = self.display_number()?;
        let script = screenshot_script(self.capture_tool(), display, self.width, self.height);
        let shot = self.capture_shot(&script).await?;
        if shot.width != self.width || shot.height != self.height {
            return Err(ScreenError::Failed(format!(
                "the screenshot is {}x{}, not {}x{}",
                shot.width, shot.height, self.width, self.height
            )));
        }
        self.refresh_title().await;
        Ok(shot)
    }

    async fn zoom(&self, region: [f64; 4], long_side: u32) -> ScreenResult<Shot> {
        self.ensure_open()?;
        let display = self.display_number()?;
        let script = zoom_script(self.capture_tool(), display, self.size(), region, long_side)?;
        self.capture_shot(&script).await
    }

    async fn act(&self, action: &Action) -> ScreenResult<()> {
        self.ensure_open()?;
        let script = xdotool_script(action, self.size())?;
        let output = self.run_for(&script, action_timeout(action)).await?;
        if output.status != 0 {
            return Err(command_failed(&output));
        }
        self.refresh_title().await;
        Ok(())
    }

    fn page(&self) -> PageInfo {
        PageInfo {
            url: None,
            title: with_lock(&self.title, |title| title.clone()),
        }
    }

    async fn launch(&self, command: &str) -> ScreenResult<String> {
        self.ensure_open()?;
        let command = command.trim();
        if command.is_empty() {
            return Err(ScreenError::Invalid("launch needs a command".to_string()));
        }
        let display = self.display_number()?;
        let stdout = self
            .run_ok(&launch_command(display, command), COMMAND_TIMEOUT)
            .await?;
        if let Some(pid) = first_pid(&stdout) {
            self.remember_pid(pid);
        }
        Ok(format!("Started {command}"))
    }

    async fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let display = self.display.load(Ordering::SeqCst);
        if display != 0 {
            let pids = self.take_pids();
            if self
                .run_inner(
                    &cleanup_script(display, &pids),
                    Duration::from_secs(8),
                    false,
                )
                .await
                .is_err()
            {
                return;
            }
        }
        self.kill_shell().await;
    }
}

impl Drop for VirtualScreen {
    fn drop(&mut self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.detach_cleanup();
        if let Ok(mut guard) = self.shell.try_lock()
            && let Some(mut shell) = guard.take()
        {
            let _ = shell.child.start_kill();
        }
    }
}

fn with_lock<T, R>(mutex: &StdMutex<T>, f: impl FnOnce(&mut T) -> R) -> R {
    match mutex.lock() {
        Ok(mut guard) => f(&mut guard),
        Err(poisoned) => f(&mut poisoned.into_inner()),
    }
}

async fn stop_shell(slot: &mut Option<Shell>) {
    if let Some(mut shell) = slot.take() {
        let _ = shell.child.start_kill();
        let _ = timeout(Duration::from_secs(2), shell.child.wait()).await;
    }
}

async fn drive(shell: &mut Shell, framed: &str, nonce: &str) -> ScreenResult<ShellOutput> {
    shell
        .stdin
        .write_all(framed.as_bytes())
        .await
        .map_err(ScreenError::failed)?;
    shell.stdin.flush().await.map_err(ScreenError::failed)?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let n = shell
            .stdout
            .read(&mut chunk)
            .await
            .map_err(ScreenError::failed)?;
        if n == 0 {
            return Err(shell_ended(&shell.notes));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(output) = parse_sentinel(&buf, nonce) {
            return Ok(output);
        }
        if buf.len() > 32 * 1024 * 1024 {
            return Err(ScreenError::Failed(
                "a desktop command returned too much".to_string(),
            ));
        }
    }
}

/// Wrap `script` so the shell prints a sentinel line with the exit status.
///
/// The group's stdin is `/dev/null`, so a program cannot read the next command. Stderr is kept
/// aside and, when the command fails, copied in front of the sentinel. A newline already ends a
/// command, so the closing `;` stays on the last line. A blank line before it is a syntax error,
/// and a syntax error makes non-interactive bash exit.
fn frame_command(script: &str, nonce: &str) -> String {
    let body = command_body(script);
    let mut framed = String::new();
    framed.push_str("{ ");
    framed.push_str(&body);
    framed.push_str("; } </dev/null 2>/tmp/legate-err-");
    framed.push_str(nonce);
    framed.push_str("; code=$?; if [ \"$code\" -ne 0 ]; then printf '\\n__LEGATE_ERR_%s__\\n' ");
    framed.push_str(nonce);
    framed.push_str("; cat /tmp/legate-err-");
    framed.push_str(nonce);
    framed.push_str("; fi; printf '\\n__LEGATE_END_%s_%d__\\n' ");
    framed.push_str(nonce);
    framed.push_str(" \"$code\"; rm -f /tmp/legate-err-");
    framed.push_str(nonce);
    framed.push('\n');
    framed
}

/// The commands inside `{ ...; }`, without a trailing newline or semicolon.
fn command_body(script: &str) -> String {
    let mut body = script.trim_end_matches(['\r', '\n', ' ', '\t']).to_string();
    while body.ends_with(';') {
        body.pop();
        let end = body.trim_end_matches([' ', '\t']).len();
        body.truncate(end);
    }
    if body.is_empty() {
        ":".to_string()
    } else {
        body
    }
}

fn shell_ended(notes: &StdMutex<Vec<u8>>) -> ScreenError {
    let text = with_lock(notes, |buf| String::from_utf8_lossy(buf).trim().to_string());
    if text.is_empty() {
        ScreenError::Failed("the desktop shell ended".to_string())
    } else {
        ScreenError::Failed(format!("the desktop shell ended: {}", shorten(&text, 400)))
    }
}

fn parse_sentinel(buf: &[u8], nonce: &str) -> Option<ShellOutput> {
    let end_marker = format!("__LEGATE_END_{nonce}_");
    let idx = rfind_bytes(buf, end_marker.as_bytes())?;
    if idx > 0 && buf[idx - 1] != b'\n' {
        return None;
    }
    let after = &buf[idx + end_marker.len()..];
    let close = find_bytes(after, b"__")?;
    let status_txt = std::str::from_utf8(&after[..close]).ok()?;
    if status_txt.is_empty() || !status_txt.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let tail = &after[close + 2..];
    if !tail.starts_with(b"\n") {
        return None;
    }
    let status = status_txt.parse().ok()?;
    let mut body = buf[..idx].to_vec();
    if body.last() == Some(&b'\n') {
        body.pop();
    }
    let err_marker = format!("\n__LEGATE_ERR_{nonce}__\n");
    let (stdout, stderr) = if let Some(at) = rfind_bytes(&body, err_marker.as_bytes()) {
        let stderr = body[at + err_marker.len()..].to_vec();
        body.truncate(at);
        (body, stderr)
    } else {
        (body, Vec::new())
    };
    Some(ShellOutput {
        status,
        stdout,
        stderr,
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn rfind_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

fn nonce() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::getrandom(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        bytes = u64::try_from(nanos).unwrap_or(u64::MAX).to_le_bytes();
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{:016x}{n:x}", u64::from_le_bytes(bytes))
}

/// Quote `text` for a POSIX shell: single quotes, with `'` written as `'\''`.
fn shell_quote(text: &str) -> String {
    let mut quoted = String::from("'");
    for ch in text.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Pick the first free display in 90..=140. `listing` is `ls` output of `/tmp/.X*-lock`.
fn choose_display(listing: &str) -> Option<u32> {
    let taken: HashSet<u32> = listing.lines().filter_map(parse_lock_line).collect();
    (DISPLAY_MIN..=DISPLAY_MAX).find(|number| !taken.contains(number))
}

fn parse_lock_line(line: &str) -> Option<u32> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let name = line.rsplit(['/', '\\']).next().unwrap_or(line);
    let number = name.strip_prefix(".X")?.strip_suffix("-lock")?;
    let number = number.parse().ok()?;
    (DISPLAY_MIN..=DISPLAY_MAX)
        .contains(&number)
        .then_some(number)
}

fn xvfb_script(display: u32, width: u32, height: u32) -> String {
    format!(
        "Xvfb :{display} -screen 0 {width}x{height}x24 -nolisten tcp -ac >/dev/null 2>&1 & echo $!"
    )
}

fn wait_socket_script(display: u32) -> String {
    // WSL mounts /tmp/.X11-unix read-only, so Xvfb there only has the abstract socket.
    // `exit` would end the persistent shell. The last `[` is the status instead.
    format!(
        "found=1; i=0; while [ \"$i\" -lt 50 ]; do \
         if [ -S /tmp/.X11-unix/X{display} ] || \
         grep -qs '@/tmp/.X11-unix/X{display}$' /proc/net/unix; then found=0; break; fi; \
         i=$((i + 1)); sleep 0.2; done; [ \"$found\" -eq 0 ]"
    )
}

fn wm_script(display: u32) -> String {
    format!(
        "if command -v openbox >/dev/null 2>&1; then\n\
           DISPLAY=:{display} openbox >/dev/null 2>&1 & echo $!\n\
         elif command -v fluxbox >/dev/null 2>&1; then\n\
           DISPLAY=:{display} fluxbox >/dev/null 2>&1 & echo $!\n\
         elif command -v xfwm4 >/dev/null 2>&1; then\n\
           DISPLAY=:{display} xfwm4 >/dev/null 2>&1 & echo $!\n\
         elif command -v matchbox-window-manager >/dev/null 2>&1; then\n\
           DISPLAY=:{display} matchbox-window-manager >/dev/null 2>&1 & echo $!\n\
         else\n\
           echo none\n\
         fi"
    )
}

fn xsetroot_script(display: u32) -> String {
    format!(
        "if command -v xsetroot >/dev/null 2>&1; then \
         DISPLAY=:{display} xsetroot -solid '#3a3f4b' || true; fi"
    )
}

fn startup_script(display: u32, start: Option<&str>) -> String {
    match start.map(str::trim).filter(|command| !command.is_empty()) {
        Some(command) => launch_command(display, command),
        None => default_start_script(display),
    }
}

/// First Linux browser or xterm on `PATH`. Skips `/mnt`, so a Windows browser is not started.
fn default_start_script(display: u32) -> String {
    r#"cmd=""
saved=$IFS
for name in chromium chromium-browser google-chrome firefox xterm; do
  IFS=:
  for dir in $PATH; do
    IFS=$saved
    case "$dir" in
      /mnt/*|"") continue ;;
    esac
    if [ -f "$dir/$name" ] && [ -x "$dir/$name" ]; then
      cmd="$dir/$name"
      break
    fi
  done
  if [ -n "$cmd" ]; then
    break
  fi
done
IFS=$saved
unset saved
if [ -n "$cmd" ]; then
  DISPLAY=:{display} setsid "$cmd" >/dev/null 2>&1 & echo $!
else
  echo none
fi
"#
    .replace("{display}", &display.to_string())
}

fn launch_command(display: u32, command: &str) -> String {
    format!(
        "DISPLAY=:{display} setsid sh -c {} >/dev/null 2>&1 & echo $!",
        shell_quote(command)
    )
}

/// True when `name` is an executable on `PATH` outside `/mnt` (not a Windows program).
const LINUX_HAVE: &str = r#"have() {
  local saved=$IFS
  local dir
  IFS=:
  for dir in $PATH; do
    IFS=$saved
    case "$dir" in
      /mnt/*|"") continue ;;
    esac
    if [ -f "$dir/$1" ] && [ -x "$dir/$1" ]; then
      return 0
    fi
  done
  IFS=$saved
  return 1
}
"#;

fn capture_probe() -> String {
    format!(
        "{LINUX_HAVE}\
         if have import; then echo import\n\
         elif have xwd && have convert; then echo xwd\n\
         elif have ffmpeg; then echo ffmpeg\n\
         else echo none\n\
         fi\n\
         unset -f have\n"
    )
}

fn screenshot_script(tool: CaptureTool, display: u32, width: u32, height: u32) -> String {
    let quality = picture::AGENT_QUALITY;
    match tool {
        CaptureTool::Import => format!(
            "import -display :{display} -window root -quality {quality} jpeg:- | base64 -w0"
        ),
        CaptureTool::Xwd => format!(
            "xwd -display :{display} -root -silent | convert xwd:- -quality {quality} jpeg:- | base64 -w0"
        ),
        CaptureTool::Ffmpeg => format!(
            "ffmpeg -nostdin -loglevel error -f x11grab -video_size {width}x{height} \
             -i :{display}.0 -frames:v 1 -f mjpeg pipe:1 | base64 -w0"
        ),
    }
}

fn zoom_script(
    tool: CaptureTool,
    display: u32,
    screen: (u32, u32),
    region: [f64; 4],
    long_side: u32,
) -> ScreenResult<String> {
    if long_side == 0 {
        return Err(ScreenError::Invalid("zoom needs a size".to_string()));
    }
    let (width, height, x, y) = region_box(region, screen)?;
    let quality = picture::AGENT_QUALITY;
    let script = match tool {
        CaptureTool::Import => format!(
            "import -display :{display} -window root -crop {width}x{height}+{x}+{y} +repage \
             -resize {long_side}x{long_side} -quality {quality} jpeg:- | base64 -w0"
        ),
        CaptureTool::Xwd => format!(
            "xwd -display :{display} -root -silent | convert xwd:- -crop {width}x{height}+{x}+{y} \
             +repage -resize {long_side}x{long_side} -quality {quality} jpeg:- | base64 -w0"
        ),
        CaptureTool::Ffmpeg => {
            let (out_w, out_h) = fit_up(width, height, long_side);
            format!(
                "ffmpeg -nostdin -loglevel error -f x11grab -video_size {}x{} -i :{display}.0 \
                 -vf crop={width}:{height}:{x}:{y},scale={out_w}:{out_h} -frames:v 1 -f mjpeg \
                 pipe:1 | base64 -w0",
                screen.0, screen.1
            )
        }
    };
    Ok(script)
}

/// `region` is `x0, y0, x1, y1`. The result is `width, height, x, y`.
fn region_box(region: [f64; 4], size: (u32, u32)) -> ScreenResult<(u32, u32, u32, u32)> {
    let [x0, y0, x1, y1] = region;
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return Err(ScreenError::Invalid(
            "the region needs four numbers".to_string(),
        ));
    }
    if x0 < 0.0
        || y0 < 0.0
        || x1 > f64::from(size.0)
        || y1 > f64::from(size.1)
        || x1 <= x0
        || y1 <= y0
    {
        return Err(ScreenError::Invalid(format!(
            "the region is outside the {}x{} screenshot or empty",
            size.0, size.1
        )));
    }
    let x = round_u32(x0).min(size.0.saturating_sub(1));
    let y = round_u32(y0).min(size.1.saturating_sub(1));
    let right = round_u32(x1).clamp(x.saturating_add(1), size.0.max(1));
    let bottom = round_u32(y1).clamp(y.saturating_add(1), size.1.max(1));
    Ok((right - x, bottom - y, x, y))
}

fn fit_up(width: u32, height: u32, long_side: u32) -> (u32, u32) {
    let longer = width.max(height).max(1);
    let scaled_w = scale_side(width, longer, long_side);
    let scaled_h = scale_side(height, longer, long_side);
    if width >= height {
        (long_side.max(1), scaled_h)
    } else {
        (scaled_w, long_side.max(1))
    }
}

fn scale_side(side: u32, longer: u32, long_side: u32) -> u32 {
    let value = u64::from(side) * u64::from(long_side) / u64::from(longer.max(1));
    u32::try_from(value).unwrap_or(u32::MAX).max(1)
}

fn round_u32(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let rounded = value.round();
    if rounded >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        // `rounded` is a non-negative whole number below `u32::MAX`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            rounded as u32
        }
    }
}

fn shot_from_stdout(bytes: &[u8]) -> ScreenResult<Shot> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ScreenError::Failed("the screenshot was not text".to_string()))?;
    let cleaned: String = text
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Err(ScreenError::Failed("the screenshot was empty".to_string()));
    }
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .map_err(|_| ScreenError::Failed("the screenshot was not valid base64".to_string()))?;
    let (width, height) = picture::jpeg_size(&jpeg)
        .ok_or_else(|| ScreenError::Failed("the screenshot was not a JPEG".to_string()))?;
    if width == 0 || height == 0 {
        return Err(ScreenError::Failed("the screenshot was empty".to_string()));
    }
    Ok(Shot {
        jpeg,
        width,
        height,
    })
}

fn parse_capture(name: &str) -> Option<CaptureTool> {
    match name {
        "import" => Some(CaptureTool::Import),
        "xwd" => Some(CaptureTool::Xwd),
        "ffmpeg" => Some(CaptureTool::Ffmpeg),
        _ => None,
    }
}

/// The xdotool commands for one action. `display` is the picture size in pixels.
fn xdotool_script(action: &Action, display: (u32, u32)) -> ScreenResult<String> {
    match action {
        Action::Click {
            x,
            y,
            button,
            count,
            modifiers,
        } => click_script(*x, *y, *button, *count, modifiers, display),
        Action::Move { x, y } => {
            let (x, y) = pixel(*x, *y, display)?;
            Ok(format!("xdotool mousemove --sync {x} {y}"))
        }
        Action::Drag { from, to } => drag_script(*from, *to, display),
        Action::MouseDown { x, y, button } => mouse_button_script(*x, *y, *button, true, display),
        Action::MouseUp { x, y, button } => mouse_button_script(*x, *y, *button, false, display),
        Action::Type { text } => Ok(type_script(text)),
        Action::Key { combo } => Ok(format!("xdotool key --clearmodifiers {}", key_spec(combo)?)),
        Action::HoldKey { combo, millis } => {
            let spec = key_spec(combo)?;
            Ok(format!(
                "xdotool keydown {spec}\nsleep {}\nxdotool keyup {spec}",
                sleep_arg(*millis)
            ))
        }
        Action::Scroll { x, y, dx, dy } => scroll_script(*x, *y, *dx, *dy, display),
    }
}

fn click_script(
    x: f64,
    y: f64,
    button: Button,
    count: u8,
    modifiers: &[String],
    display: (u32, u32),
) -> ScreenResult<String> {
    let (x, y) = pixel(x, y, display)?;
    if !(1..=3).contains(&count) {
        return Err(ScreenError::Invalid(
            "a click repeats 1, 2 or 3 times".to_string(),
        ));
    }
    let mods = Mods::parse_list(modifiers)?;
    let names = mods.xdotool();
    let mut lines = vec![format!("xdotool mousemove --sync {x} {y}")];
    for name in &names {
        lines.push(format!("xdotool keydown {name}"));
    }
    lines.push(format!(
        "xdotool click --repeat {count} --delay 80 {}",
        button_number(button)
    ));
    for name in names.iter().rev() {
        lines.push(format!("xdotool keyup {name}"));
    }
    Ok(lines.join("\n"))
}

fn drag_script(from: (f64, f64), to: (f64, f64), display: (u32, u32)) -> ScreenResult<String> {
    let (x0, y0) = pixel(from.0, from.1, display)?;
    let (x1, y1) = pixel(to.0, to.1, display)?;
    let mut lines = vec![
        format!("xdotool mousemove --sync {x0} {y0}"),
        "xdotool mousedown 1".to_string(),
    ];
    for step in 1..=10 {
        let x = x0 + (x1 - x0) * i64::from(step) / 10;
        let y = y0 + (y1 - y0) * i64::from(step) / 10;
        lines.push(format!("xdotool mousemove --sync {x} {y}"));
    }
    lines.push("xdotool mouseup 1".to_string());
    Ok(lines.join("\n"))
}

fn mouse_button_script(
    x: f64,
    y: f64,
    button: Button,
    down: bool,
    display: (u32, u32),
) -> ScreenResult<String> {
    let (x, y) = pixel(x, y, display)?;
    let verb = if down { "mousedown" } else { "mouseup" };
    Ok(format!(
        "xdotool mousemove --sync {x} {y}\nxdotool {verb} {}",
        button_number(button)
    ))
}

fn type_script(text: &str) -> String {
    if text.is_empty() {
        return "true".to_string();
    }
    let mut lines = Vec::new();
    for (index, part) in text.split('\n').enumerate() {
        if index > 0 {
            lines.push("xdotool key Return".to_string());
        }
        if !part.is_empty() {
            lines.push(format!("xdotool type --delay 12 -- {}", shell_quote(part)));
        }
    }
    if lines.is_empty() {
        "true".to_string()
    } else {
        lines.join("\n")
    }
}

fn scroll_script(x: f64, y: f64, dx: f64, dy: f64, display: (u32, u32)) -> ScreenResult<String> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err(ScreenError::Invalid(
            "scroll amounts must be numbers".to_string(),
        ));
    }
    let (x, y) = pixel(x, y, display)?;
    let mut lines = vec![format!("xdotool mousemove --sync {x} {y}")];
    // Positive dy goes down (button 5). Positive dx goes right (button 7).
    push_wheel(&mut lines, dy, 5, 4);
    push_wheel(&mut lines, dx, 7, 6);
    Ok(lines.join("\n"))
}

fn push_wheel(lines: &mut Vec<String>, amount: f64, positive: u8, negative: u8) {
    let clicks = amount.round();
    if clicks == 0.0 {
        return;
    }
    let (button, repeat) = if clicks > 0.0 {
        (positive, clicks)
    } else {
        (negative, -clicks)
    };
    let repeat = if repeat >= 1_000_000.0 {
        1_000_000
    } else {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            repeat as u32
        }
    };
    if repeat == 0 {
        return;
    }
    lines.push(format!("xdotool click --repeat {repeat} {button}"));
}

fn key_spec(combo: &str) -> ScreenResult<String> {
    let combo = keys::parse_combo(combo)?;
    let mut parts: Vec<&str> = combo.mods.xdotool();
    let key = combo.key.xdotool;
    parts.push(&key);
    Ok(parts.join("+"))
}

fn button_number(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

fn pixel(x: f64, y: f64, display: (u32, u32)) -> ScreenResult<(i64, i64)> {
    picture::check_point(x, y, display)?;
    Ok((round_coord(x), round_coord(y)))
}

fn round_coord(value: f64) -> i64 {
    let rounded = value.round();
    if rounded >= 9_007_199_254_740_992.0 {
        i64::MAX
    } else if rounded <= -9_007_199_254_740_992.0 {
        i64::MIN
    } else {
        #[allow(clippy::cast_possible_truncation)]
        {
            rounded as i64
        }
    }
}

fn sleep_arg(millis: u64) -> String {
    format!("{}.{:03}", millis / 1000, millis % 1000)
}

fn action_timeout(action: &Action) -> Duration {
    let extra = match action {
        Action::HoldKey { millis, .. } => Duration::from_millis(*millis),
        Action::Type { text } => Duration::from_millis(
            u64::try_from(text.chars().count())
                .unwrap_or(u64::MAX)
                .saturating_mul(12),
        ),
        Action::Scroll { dx, dy, .. } => {
            Duration::from_millis(extra_millis(dx.abs()) + extra_millis(dy.abs()))
        }
        _ => Duration::ZERO,
    };
    COMMAND_TIMEOUT.saturating_add(extra)
}

fn extra_millis(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let rounded = value.round();
    if rounded >= 60_000.0 {
        60_000
    } else {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            rounded as u64
        }
    }
}

fn first_pid(stdout: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(stdout).ok()?;
    let line = text.lines().find_map(|line| {
        let line = line.trim();
        if line.is_empty() { None } else { Some(line) }
    })?;
    line.parse().ok()
}

fn command_failed(output: &ShellOutput) -> ScreenError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    if detail.is_empty() {
        ScreenError::Failed(format!("a desktop command failed ({})", output.status))
    } else {
        ScreenError::Failed(format!(
            "a desktop command failed ({}): {}",
            output.status,
            shorten(detail, 400)
        ))
    }
}

fn shorten(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= max {
            out.push_str("...");
            break;
        }
        if ch == '\n' || ch == '\r' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn cleanup_script(display: u32, pids: &[u32]) -> String {
    let mut script = format!("n={display}\n");
    if !pids.is_empty() {
        let list = pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        script.push_str(&format!("kill {list} >/dev/null 2>&1 || true\n"));
    }
    // The display number lives in `$n`. `pkill -f` then cannot match this script's own
    // command line, which contains the text "Xvfb :" only next to `${n}`.
    script.push_str(
        r#"pkill -f "Xvfb :${n} " >/dev/null 2>&1 || true
self=$$
targets=""
for envfile in /proc/[0-9]*/environ; do
  pid=${envfile#/proc/}
  pid=${pid%/environ}
  case "$pid" in
    "$self"|"$PPID"|*[!0-9]*) continue ;;
  esac
  if tr '\000' '\n' < "$envfile" 2>/dev/null | grep -qx "DISPLAY=:${n}"; then
    targets="$targets $pid"
  fi
done
if [ -n "$targets" ]; then
  kill $targets >/dev/null 2>&1 || true
fi
sleep 0.2
lock="/tmp/.X${n}-lock"
if [ -f "$lock" ]; then
  pid=$(tr -cd '0-9' < "$lock" || true)
  if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
    rm -f "$lock" "/tmp/.X11-unix/X${n}"
  fi
fi
"#,
    );
    script
}

fn unavailable(readiness: &Readiness) -> ScreenError {
    let missing = if readiness.missing.is_empty() {
        "the virtual desktop cannot start".to_string()
    } else {
        format!("missing {}", readiness.missing.join(", "))
    };
    let mut message = format!("{missing}. Install with: {}", readiness.install);
    if let Some(note) = &readiness.note {
        message.push(' ');
        message.push_str(note);
    }
    ScreenError::Unavailable(message)
}

fn install_line(host: &Host) -> String {
    match host {
        Host::Wsl { distro } => match distro
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            Some(distro) => format!("wsl -d {} -- {INSTALL}", format_distro(distro)),
            None => format!("wsl -- {INSTALL}"),
        },
        Host::Native => INSTALL.to_string(),
    }
}

fn format_distro(distro: &str) -> String {
    if distro
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        distro.to_string()
    } else {
        shell_quote(distro)
    }
}

fn all_missing() -> Vec<String> {
    vec![
        MISS_XVFB.to_string(),
        MISS_XDOTOOL.to_string(),
        MISS_SHOT.to_string(),
    ]
}

fn probe_script() -> String {
    format!(
        "{LINUX_HAVE}\
         missing=\"\"\n\
         have Xvfb || missing=\"${{missing}}{MISS_XVFB}\"$'\\n'\n\
         have xdotool || missing=\"${{missing}}{MISS_XDOTOOL}\"$'\\n'\n\
         if ! have import && ! {{ have xwd && have convert; }} && ! have ffmpeg; then\n\
           missing=\"${{missing}}{MISS_SHOT}\"$'\\n'\n\
         fi\n\
         printf '%s' \"$missing\"\n"
    )
}

fn missing_from_probe(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn probe_timeout(host: &Host) -> Duration {
    match host {
        Host::Wsl { .. } => Duration::from_secs(90),
        Host::Native => COMMAND_TIMEOUT,
    }
}

fn wsl_failure_note(distro: Option<&str>, stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    // Docker Desktop's own distro, often the default, is a bare system without bash.
    if lower.contains("bash: not found") {
        return "This WSL distro has no bash (Docker Desktop's own distro is like that). \
                Install Ubuntu with: wsl --install Ubuntu. Then make it the default with: \
                wsl --set-default Ubuntu"
            .to_string();
    }
    let missing = lower.contains("no distribution")
        || lower.contains("was not found")
        || lower.contains("no installed distributions")
        || lower.contains("is not installed");
    if missing {
        if let Some(distro) = distro.map(str::trim).filter(|name| !name.is_empty()) {
            format!("The WSL distro '{distro}' does not exist.")
        } else {
            "WSL has no installed distro.".to_string()
        }
    } else {
        let stderr = one_line(stderr);
        if stderr.is_empty() {
            "WSL could not run the desktop check.".to_string()
        } else {
            format!("WSL could not run the desktop check: {stderr}")
        }
    }
}

fn native_failure_note(stderr: &str) -> String {
    let stderr = one_line(stderr);
    if stderr.is_empty() {
        "the desktop tools could not be checked".to_string()
    } else {
        format!("the desktop tools could not be checked: {stderr}")
    }
}

fn one_line(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.len() + word.len() + 1 > 300 {
            out.push_str("...");
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn decode_output(bytes: &[u8]) -> String {
    let text = if bytes.contains(&0) {
        let (pairs, _) = bytes.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.trim_start_matches('\u{feff}').to_string()
}

fn shell_launch(host: &Host, script: Option<&str>) -> (String, Vec<String>) {
    match host {
        Host::Native => {
            let mut args = vec!["--noprofile".to_string(), "--norc".to_string()];
            if let Some(script) = script {
                args.push("-c".to_string());
                args.push(script.to_string());
            }
            ("bash".to_string(), args)
        }
        Host::Wsl { distro } => {
            let mut args = Vec::new();
            if let Some(distro) = distro
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                args.push("-d".to_string());
                args.push(distro.to_string());
            }
            args.push("--".to_string());
            args.push("bash".to_string());
            args.push("--noprofile".to_string());
            args.push("--norc".to_string());
            if let Some(script) = script {
                args.push("-c".to_string());
                args.push(script.to_string());
            }
            ("wsl.exe".to_string(), args)
        }
    }
}

async fn spawn_shell(host: &Host) -> ScreenResult<Shell> {
    let (program, args) = shell_launch(host, None);
    let mut command = tokio::process::Command::new(program);
    command.args(args);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide_tokio(&mut command);
    let mut child = command
        .spawn()
        .map_err(|err| shell_spawn_error(host, &err))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| ScreenError::Failed("the desktop shell has no stdin".to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ScreenError::Failed("the desktop shell has no stdout".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ScreenError::Failed("the desktop shell has no stderr".to_string()))?;
    let notes = Arc::new(StdMutex::new(Vec::new()));
    keep_shell_notes(stderr, Arc::clone(&notes));
    Ok(Shell {
        child,
        stdin,
        stdout,
        notes,
    })
}

fn keep_shell_notes(mut stderr: tokio::process::ChildStderr, notes: Arc<StdMutex<Vec<u8>>>) {
    tokio::spawn(async move {
        let mut chunk = [0u8; 1024];
        loop {
            let n = match stderr.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            with_lock(&notes, |buf| {
                let room = 8192usize.saturating_sub(buf.len());
                if room > 0 {
                    buf.extend_from_slice(&chunk[..n.min(room)]);
                }
            });
        }
    });
}

fn shell_spawn_error(host: &Host, err: &std::io::Error) -> ScreenError {
    let what = match host {
        Host::Wsl { .. } => "WSL",
        Host::Native => "bash",
    };
    if err.kind() == ErrorKind::NotFound {
        ScreenError::Unavailable(format!("{what} is not installed"))
    } else {
        ScreenError::Unavailable(format!("could not start the desktop shell: {err}"))
    }
}

async fn run_once(
    host: &Host,
    script: &str,
    limit: Duration,
) -> Result<std::process::Output, ProbeError> {
    // The script goes through stdin. `wsl.exe` re-parses arguments and would break the quotes.
    let (program, args) = shell_launch(host, None);
    let mut command = tokio::process::Command::new(program);
    command.args(args);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide_tokio(&mut command);
    let mut child = command.spawn().map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            ProbeError::NotFound
        } else {
            ProbeError::Io(err.to_string())
        }
    })?;
    let outcome = timeout(limit, async {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(script.as_bytes()).await?;
            if !script.ends_with('\n') {
                stdin.write_all(b"\n").await?;
            }
            stdin.flush().await?;
        }
        child.wait_with_output().await
    })
    .await;
    match outcome {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(err)) => Err(ProbeError::Io(err.to_string())),
        Err(_elapsed) => Err(ProbeError::TimedOut),
    }
}

fn spawn_detached(host: &Host, script: &str) -> std::io::Result<()> {
    let (program, args) = shell_launch(host, None);
    let mut command = std::process::Command::new(program);
    command.args(args);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_std(&mut command);
    let mut child = command.spawn()?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(std::io::Error::other("the cleanup shell has no stdin"));
    };
    let mut payload = script.to_string();
    if !payload.ends_with('\n') {
        payload.push('\n');
    }
    std::io::Write::write_all(&mut stdin, payload.as_bytes())?;
    drop(stdin);
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn hide_tokio(command: &mut tokio::process::Command) {
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = command;
}

fn hide_std(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureTool, Host, VirtualOptions, VirtualScreen, check, choose_display, frame_command,
        install_line, parse_sentinel, shell_quote, xdotool_script, zoom_script,
    };
    use crate::error::ScreenError;
    use crate::picture;
    use crate::screen::{Action, Button, Screen};
    use legate_core::{ScreenKind, ScreenMode};

    #[test]
    fn shell_quote_uses_single_quotes() {
        assert_eq!(shell_quote("hello"), "'hello'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("a'b'c"), "'a'\\''b'\\''c'");
        assert_eq!(shell_quote("a$b`c"), "'a$b`c'");
    }

    #[test]
    fn sentinel_splits_output_status_and_errors() {
        let nonce = "abc";
        let ok = parse_sentinel(b"hello\n__LEGATE_END_abc_0__\n", nonce).unwrap();
        assert_eq!(ok.status, 0);
        assert_eq!(ok.stdout, b"hello");
        assert!(ok.stderr.is_empty());

        let kept = parse_sentinel(b"hello\n\n__LEGATE_END_abc_0__\n", nonce).unwrap();
        assert_eq!(kept.stdout, b"hello\n");

        let failed = parse_sentinel(
            b"\n__LEGATE_ERR_abc__\nboom\n\n__LEGATE_END_abc_7__\n",
            nonce,
        )
        .unwrap();
        assert_eq!(failed.status, 7);
        assert!(failed.stdout.is_empty());
        assert_eq!(failed.stderr, b"boom\n");

        assert!(parse_sentinel(b"hello\n__LEGATE_END_abc_0__", nonce).is_none());
        assert!(parse_sentinel(b"hello\n__LEGATE_END_abc_1", nonce).is_none());
        assert!(parse_sentinel(b"hello\n__LEGATE_END_other_0__\n", nonce).is_none());
    }

    #[test]
    fn frame_command_marks_the_end() {
        let framed = frame_command("echo hello", "abc");
        assert!(framed.starts_with("{ echo hello; } </dev/null 2>/tmp/legate-err-abc;"));
        assert!(framed.contains("printf '\\n__LEGATE_END_%s_%d__\\n' abc"));
        assert!(framed.contains("/tmp/legate-err-abc"));
        assert!(framed.ends_with('\n'));
        let multiline = frame_command("echo one\necho two\n", "abc");
        assert!(multiline.contains("echo one\necho two; }"));
        assert!(!multiline.contains("\n; }"));
        let wait = super::wait_socket_script(90);
        assert!(wait.contains("/tmp/.X11-unix/X90"));
        assert!(!wait.contains("exit"));
    }

    #[test]
    fn display_choice_skips_lock_files() {
        let listing = "/tmp/.X90-lock\n/tmp/.X91-lock\n/tmp/.X140-lock\nnotes.txt\n.X11-lock\n";
        assert_eq!(choose_display(listing), Some(92));
        assert_eq!(choose_display(""), Some(90));
        assert_eq!(choose_display(".X91-lock\n"), Some(90));

        let mut full = String::new();
        for number in 90..=140 {
            full.push_str(&format!("/tmp/.X{number}-lock\n"));
        }
        assert_eq!(choose_display(&full), None);

        let mut except_last = String::new();
        for number in 90..140 {
            except_last.push_str(&format!(".X{number}-lock\n"));
        }
        assert_eq!(choose_display(&except_last), Some(140));
    }

    #[test]
    fn xdotool_script_covers_every_action() {
        let size = (1280, 800);

        let click = xdotool_script(
            &Action::Click {
                x: 10.0,
                y: 20.0,
                button: Button::Left,
                count: 2,
                modifiers: vec!["shift".to_string(), "ctrl".to_string()],
            },
            size,
        )
        .unwrap();
        assert_eq!(
            click,
            "xdotool mousemove --sync 10 20\n\
             xdotool keydown ctrl\n\
             xdotool keydown shift\n\
             xdotool click --repeat 2 --delay 80 1\n\
             xdotool keyup shift\n\
             xdotool keyup ctrl"
        );

        let right = xdotool_script(
            &Action::Click {
                x: 1.0,
                y: 1.0,
                button: Button::Right,
                count: 1,
                modifiers: Vec::new(),
            },
            size,
        )
        .unwrap();
        assert!(right.contains("click --repeat 1 --delay 80 3"));

        let middle = xdotool_script(
            &Action::Click {
                x: 1.0,
                y: 1.0,
                button: Button::Middle,
                count: 3,
                modifiers: Vec::new(),
            },
            size,
        )
        .unwrap();
        assert!(middle.contains("click --repeat 3 --delay 80 2"));

        assert_eq!(
            xdotool_script(&Action::Move { x: 3.0, y: 4.0 }, size).unwrap(),
            "xdotool mousemove --sync 3 4"
        );

        let drag = xdotool_script(
            &Action::Drag {
                from: (0.0, 0.0),
                to: (10.0, 20.0),
            },
            size,
        )
        .unwrap();
        assert_eq!(
            drag,
            "xdotool mousemove --sync 0 0\n\
             xdotool mousedown 1\n\
             xdotool mousemove --sync 1 2\n\
             xdotool mousemove --sync 2 4\n\
             xdotool mousemove --sync 3 6\n\
             xdotool mousemove --sync 4 8\n\
             xdotool mousemove --sync 5 10\n\
             xdotool mousemove --sync 6 12\n\
             xdotool mousemove --sync 7 14\n\
             xdotool mousemove --sync 8 16\n\
             xdotool mousemove --sync 9 18\n\
             xdotool mousemove --sync 10 20\n\
             xdotool mouseup 1"
        );

        assert_eq!(
            xdotool_script(
                &Action::MouseDown {
                    x: 8.0,
                    y: 9.0,
                    button: Button::Middle,
                },
                size,
            )
            .unwrap(),
            "xdotool mousemove --sync 8 9\nxdotool mousedown 2"
        );
        assert_eq!(
            xdotool_script(
                &Action::MouseUp {
                    x: 8.0,
                    y: 9.0,
                    button: Button::Right,
                },
                size,
            )
            .unwrap(),
            "xdotool mousemove --sync 8 9\nxdotool mouseup 3"
        );

        let typed = xdotool_script(
            &Action::Type {
                text: "it's\nok".to_string(),
            },
            size,
        )
        .unwrap();
        assert_eq!(
            typed,
            "xdotool type --delay 12 -- 'it'\\''s'\n\
             xdotool key Return\n\
             xdotool type --delay 12 -- 'ok'"
        );
        assert_eq!(
            xdotool_script(
                &Action::Type {
                    text: String::new(),
                },
                size,
            )
            .unwrap(),
            "true"
        );
        assert_eq!(
            xdotool_script(
                &Action::Type {
                    text: "\n".to_string(),
                },
                size,
            )
            .unwrap(),
            "xdotool key Return"
        );

        assert_eq!(
            xdotool_script(
                &Action::Key {
                    combo: "ctrl+a".to_string(),
                },
                size,
            )
            .unwrap(),
            "xdotool key --clearmodifiers ctrl+a"
        );
        assert_eq!(
            xdotool_script(
                &Action::Key {
                    combo: "Return".to_string(),
                },
                size,
            )
            .unwrap(),
            "xdotool key --clearmodifiers Return"
        );
        assert_eq!(
            xdotool_script(
                &Action::Key {
                    combo: "shift+Tab".to_string(),
                },
                size,
            )
            .unwrap(),
            "xdotool key --clearmodifiers shift+Tab"
        );

        assert_eq!(
            xdotool_script(
                &Action::HoldKey {
                    combo: "ctrl+a".to_string(),
                    millis: 1500,
                },
                size,
            )
            .unwrap(),
            "xdotool keydown ctrl+a\nsleep 1.500\nxdotool keyup ctrl+a"
        );

        assert_eq!(
            xdotool_script(
                &Action::Scroll {
                    x: 5.0,
                    y: 6.0,
                    dx: -2.0,
                    dy: 3.0,
                },
                size,
            )
            .unwrap(),
            "xdotool mousemove --sync 5 6\n\
             xdotool click --repeat 3 5\n\
             xdotool click --repeat 2 6"
        );
        assert_eq!(
            xdotool_script(
                &Action::Scroll {
                    x: 1.0,
                    y: 2.0,
                    dx: 4.0,
                    dy: -1.0,
                },
                size,
            )
            .unwrap(),
            "xdotool mousemove --sync 1 2\n\
             xdotool click --repeat 1 4\n\
             xdotool click --repeat 4 7"
        );

        assert!(matches!(
            xdotool_script(
                &Action::Click {
                    x: -1.0,
                    y: 1.0,
                    button: Button::Left,
                    count: 1,
                    modifiers: Vec::new(),
                },
                size,
            ),
            Err(ScreenError::Invalid(_))
        ));
        assert!(matches!(
            xdotool_script(&Action::Move { x: 1281.0, y: 1.0 }, size),
            Err(ScreenError::Invalid(_))
        ));
        assert!(matches!(
            xdotool_script(
                &Action::Key {
                    combo: "nope".to_string(),
                },
                size,
            ),
            Err(ScreenError::Invalid(_))
        ));
        assert!(matches!(
            xdotool_script(
                &Action::Click {
                    x: 1.0,
                    y: 1.0,
                    button: Button::Left,
                    count: 0,
                    modifiers: Vec::new(),
                },
                size,
            ),
            Err(ScreenError::Invalid(_))
        ));
    }

    #[test]
    fn zoom_crop_uses_the_region() {
        let script = zoom_script(
            CaptureTool::Import,
            90,
            (1280, 800),
            [10.0, 20.0, 110.0, 220.0],
            400,
        )
        .unwrap();
        assert!(script.contains("-crop 100x200+10+20"));
        assert!(script.contains("-resize 400x400"));
        assert!(
            zoom_script(
                CaptureTool::Import,
                90,
                (100, 100),
                [0.0, 0.0, 0.0, 10.0],
                50,
            )
            .is_err()
        );
        assert!(
            zoom_script(
                CaptureTool::Import,
                90,
                (100, 100),
                [0.0, 0.0, 10.0, 10.0],
                0,
            )
            .is_err()
        );
    }

    #[test]
    fn install_line_names_a_wsl_distro() {
        assert_eq!(
            install_line(&Host::Wsl {
                distro: Some("Ubuntu".to_string()),
            }),
            "wsl -d Ubuntu -- sudo apt-get install -y xvfb xdotool imagemagick openbox xterm"
        );
        assert_eq!(
            install_line(&Host::Wsl {
                distro: Some("My Distro".to_string()),
            }),
            "wsl -d 'My Distro' -- sudo apt-get install -y xvfb xdotool imagemagick openbox xterm"
        );
        assert_eq!(install_line(&Host::Native), INSTALL_TEXT);
        assert_eq!(
            install_line(&Host::Wsl { distro: None }),
            format!("wsl -- {INSTALL_TEXT}")
        );
    }

    const INSTALL_TEXT: &str = "sudo apt-get install -y xvfb xdotool imagemagick openbox xterm";

    #[test]
    fn options_default_to_1280x800() {
        let options = VirtualOptions::default();
        assert_eq!((options.width, options.height), (1280, 800));
        assert!(options.start.is_none());
    }

    #[test]
    fn host_follows_the_platform() {
        let host = Host::default_for_platform(Some("Ubuntu".to_string()));
        if cfg!(windows) {
            assert_eq!(
                host,
                Host::Wsl {
                    distro: Some("Ubuntu".to_string()),
                }
            );
        } else {
            assert_eq!(host, Host::Native);
        }
    }

    #[test]
    fn wsl_text_decodes_utf16_and_utf8() {
        assert_eq!(super::decode_output(b"Xvfb\n"), "Xvfb\n");
        let mut wide = Vec::new();
        for unit in "hi".encode_utf16() {
            wide.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(super::decode_output(&wide), "hi");
        assert_eq!(
            super::wsl_failure_note(
                Some("Ubuntu"),
                "There is no distribution with the supplied name."
            ),
            "The WSL distro 'Ubuntu' does not exist."
        );
        assert!(
            super::wsl_failure_note(None, "/bin/sh: bash: not found")
                .contains("wsl --set-default Ubuntu")
        );
        assert_eq!(
            super::missing_from_probe("Xvfb\n\nxdotool\n"),
            vec!["Xvfb".to_string(), "xdotool".to_string()]
        );
        let probe = super::probe_script();
        assert!(probe.contains("have Xvfb"));
        assert!(probe.contains("have xdotool"));
        assert!(probe.contains(super::MISS_SHOT));
        assert!(probe.contains("/mnt/*"));
        assert!(!probe.contains("{MISS_"));
    }

    /// Opens a real virtual desktop. Skips when Xvfb, xdotool, or a screenshot tool is missing.
    #[tokio::test]
    #[ignore]
    async fn virtual_desktop_round_trip() {
        let host = Host::default_for_platform(None);
        let readiness = check(&host).await;
        if !readiness.ready {
            eprintln!(
                "skipping virtual desktop round trip: missing {}",
                readiness.missing.join(", ")
            );
            if let Some(note) = &readiness.note {
                eprintln!("{note}");
            }
            eprintln!("install: {}", readiness.install);
            return;
        }

        let screen = VirtualScreen::open(VirtualOptions {
            host,
            width: 1280,
            height: 800,
            start: None,
        })
        .await
        .expect("open the virtual desktop");
        assert_eq!(screen.kind(), ScreenKind::Virtual);
        assert_eq!(screen.mode(), ScreenMode::Background);
        assert_eq!(screen.size(), (1280, 800));

        let shot = screen.screenshot().await.expect("screenshot");
        assert_eq!((shot.width, shot.height), (1280, 800));
        assert_eq!(picture::jpeg_size(&shot.jpeg), Some((1280, 800)));
        assert!(shot.jpeg.len() > 100);

        screen
            .act(&Action::Click {
                x: 200.0,
                y: 200.0,
                button: Button::Left,
                count: 1,
                modifiers: Vec::new(),
            })
            .await
            .expect("click");
        screen
            .act(&Action::Type {
                text: "hello".to_string(),
            })
            .await
            .expect("type");
        screen
            .act(&Action::Key {
                combo: "ctrl+a".to_string(),
            })
            .await
            .expect("ctrl+a");

        let zoomed = screen
            .zoom([100.0, 100.0, 400.0, 300.0], 500)
            .await
            .expect("zoom");
        assert!(zoomed.width > 0 && zoomed.height > 0);
        assert_eq!(
            picture::jpeg_size(&zoomed.jpeg),
            Some((zoomed.width, zoomed.height))
        );

        let started = screen.launch("xterm").await.expect("launch");
        assert!(started.contains("xterm"), "{started}");
        let page = screen.page();
        assert!(page.url.is_none());

        screen.close().await;
        screen.close().await;
        assert!(matches!(
            screen.screenshot().await,
            Err(ScreenError::Closed)
        ));
    }
}
