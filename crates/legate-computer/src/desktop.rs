//! The person's own Windows desktop.
//!
//! [`DesktopScreen`] captures the primary monitor and drives it with `SendInput`.
//! Coordinates from the agent are pixels of the picture [`crate::Screen::screenshot`] returns.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use async_trait::async_trait;
use legate_core::{ScreenKind, ScreenMode};
use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FW_NORMAL, FillRect, GetDC,
    GetStockObject, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, NULL_PEN, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, ReleaseDC, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, LASTINPUTINFO, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CURSOR_SHOWING, CURSORINFO, CreateWindowExW, DI_NORMAL, DefWindowProcW,
    DestroyWindow, DispatchMessageW, DrawIconEx, GetClientRect, GetCursorInfo, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, HICON, IsWindow,
    LWA_COLORKEY, MA_NOACTIVATE, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW, PostQuitMessage,
    PostThreadMessageW, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE,
    SetLayeredWindowAttributes, SetWindowDisplayAffinity, ShowWindow, TranslateMessage,
    WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT,
    WM_QUIT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::error::{ScreenError, ScreenResult};
use crate::keys::{self, Combo, Mods};
use crate::picture::{self, Raw, Scale};
use crate::screen::{Action, Button, PageInfo, Screen, Shot};

const PERSON_GRACE_MS: u32 = 250;
const CLICK_GAP: Duration = Duration::from_millis(40);
const DRAG_STEPS: u32 = 12;
const DRAG_GAP: Duration = Duration::from_millis(10);
const TYPE_CHUNK: usize = 64;
const TYPE_GAP: Duration = Duration::from_millis(5);
const HOLD_LIMIT_MS: u64 = 10_000;
const FRAME: i32 = 5;

/// Orange-red `#E5482D` as a `COLORREF` (`0x00BBGGRR`).
const ORANGE: COLORREF = COLORREF(0x002D_48E5);
/// Colour key. Pixels of this colour are transparent.
const MAGENTA: COLORREF = COLORREF(0x00FF_00FF);
const WHITE: COLORREF = COLORREF(0x00FF_FFFF);

const LABEL: &str = "Legate's agent is using your computer \u{00b7} move the mouse to pause";

const CLASS_NAME: [u16; 20] = wide(b"LegateDesktopBorder\0");
const FONT_NAME: [u16; 9] = wide(b"Segoe UI\0");

const fn wide<const N: usize>(bytes: &[u8; N]) -> [u16; N] {
    let mut out = [0u16; N];
    let mut index = 0;
    while index < N {
        out[index] = bytes[index] as u16;
        index += 1;
    }
    out
}

/// How the desktop screen behaves while an agent is driving it.
#[derive(Debug, Clone, Copy)]
pub struct DesktopOptions {
    /// Stop reporting the agent as alone when the person moves the mouse or types.
    pub pause_on_input: bool,
    /// Draw a frame around the screen while the agent is using it.
    pub show_border: bool,
}

/// The person's desktop as a screen.
pub struct DesktopScreen {
    state: Arc<State>,
}

struct State {
    pause_on_input: bool,
    real_w: AtomicU32,
    real_h: AtomicU32,
    picture_w: AtomicU32,
    picture_h: AtomicU32,
    /// `GetTickCount` just after the last `SendInput`, or at [`DesktopScreen::open`] before that.
    last_injected: AtomicU32,
    closed: AtomicBool,
    page: Mutex<PageInfo>,
    border_hwnd: AtomicUsize,
    border_thread_id: AtomicU32,
    /// Set when the border thread should leave its message loop.
    border_stop: AtomicBool,
    border_join: Mutex<Option<JoinHandle<()>>>,
}

impl DesktopScreen {
    /// Open the primary monitor as a screen.
    ///
    /// A border that cannot be created is logged and the screen still opens.
    pub async fn open(options: DesktopOptions) -> ScreenResult<Arc<DesktopScreen>> {
        let (width, height, tick, title) = block(|| {
            per_monitor_dpi();
            let (width, height) = primary_size()?;
            let tick = unsafe { GetTickCount() };
            Ok((width, height, tick, foreground_title()))
        })
        .await?;
        let (picture_w, picture_h) = picture::fit(width, height, picture::AGENT_LONG_SIDE);
        let state = Arc::new(State {
            pause_on_input: options.pause_on_input,
            real_w: AtomicU32::new(width),
            real_h: AtomicU32::new(height),
            picture_w: AtomicU32::new(picture_w),
            picture_h: AtomicU32::new(picture_h),
            last_injected: AtomicU32::new(tick),
            closed: AtomicBool::new(false),
            page: Mutex::new(PageInfo { url: None, title }),
            border_hwnd: AtomicUsize::new(0),
            border_thread_id: AtomicU32::new(0),
            border_stop: AtomicBool::new(false),
            border_join: Mutex::new(None),
        });
        let screen = Arc::new(DesktopScreen {
            state: Arc::clone(&state),
        });
        if options.show_border {
            let border = Arc::clone(&state);
            if let Err(err) = block(move || {
                start_border(border);
                Ok(())
            })
            .await
            {
                tracing::warn!("desktop border was not created: {err}");
            }
        }
        Ok(screen)
    }
}

#[async_trait]
impl Screen for DesktopScreen {
    fn kind(&self) -> ScreenKind {
        ScreenKind::Desktop
    }

    fn mode(&self) -> ScreenMode {
        ScreenMode::Visible
    }

    fn size(&self) -> (u32, u32) {
        self.state.picture_size()
    }

    async fn screenshot(&self) -> ScreenResult<Shot> {
        self.ensure_open()?;
        let state = Arc::clone(&self.state);
        block(move || screenshot_work(&state)).await
    }

    async fn zoom(&self, region: [f64; 4], long_side: u32) -> ScreenResult<Shot> {
        self.ensure_open()?;
        let picture = self.state.picture_size();
        picture::check_point(region[0], region[1], picture)?;
        picture::check_point(region[2], region[3], picture)?;
        if region[2] <= region[0] || region[3] <= region[1] {
            return Err(ScreenError::Invalid("the region is empty".to_string()));
        }
        let real_region = region_to_real(self.state.scale(), region);
        let width = real_region[2].saturating_sub(real_region[0]);
        let height = real_region[3].saturating_sub(real_region[1]);
        if width == 0 || height == 0 {
            return Err(ScreenError::Invalid("the region is empty".to_string()));
        }
        let out = scaled_to_long_side(width, height, long_side);
        let state = Arc::clone(&self.state);
        block(move || zoom_work(&state, real_region, out)).await
    }

    async fn act(&self, action: &Action) -> ScreenResult<()> {
        self.ensure_open()?;
        let picture = self.state.picture_size();
        let real = self.state.real_size();
        validate(action, picture)?;
        let action = action.clone();
        let state = Arc::clone(&self.state);
        block(move || act_work(&state, &action, real, picture)).await
    }

    fn page(&self) -> PageInfo {
        lock(&self.state.page).clone()
    }

    fn person_active(&self) -> bool {
        if !self.state.pause_on_input || self.state.is_closed() {
            return false;
        }
        let injected = self.state.last_injected.load(Ordering::Acquire);
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let ok = unsafe { GetLastInputInfo(&mut info) };
        ok.as_bool() && person_input_since(info.dwTime, injected)
    }

    fn person_input_age(&self) -> Option<std::time::Duration> {
        if !self.person_active() {
            return None;
        }
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
            return None;
        }
        let now = unsafe { GetTickCount() };
        Some(std::time::Duration::from_millis(u64::from(
            now.wrapping_sub(info.dwTime),
        )))
    }

    async fn close(&self) {
        self.state.closed.store(true, Ordering::Release);
        let state = Arc::clone(&self.state);
        let _ = block(move || {
            close_border(&state);
            Ok(())
        })
        .await;
    }
}

impl DesktopScreen {
    fn ensure_open(&self) -> ScreenResult<()> {
        if self.state.is_closed() {
            Err(ScreenError::Closed)
        } else {
            Ok(())
        }
    }
}

impl State {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn picture_size(&self) -> (u32, u32) {
        (
            self.picture_w.load(Ordering::Acquire).max(1),
            self.picture_h.load(Ordering::Acquire).max(1),
        )
    }

    fn real_size(&self) -> (u32, u32) {
        (
            self.real_w.load(Ordering::Acquire).max(1),
            self.real_h.load(Ordering::Acquire).max(1),
        )
    }

    fn scale(&self) -> Scale {
        Scale::new(self.real_size(), self.picture_size())
    }

    fn note_size(&self, width: u32, height: u32) {
        let (picture_w, picture_h) = picture::fit(width, height, picture::AGENT_LONG_SIDE);
        self.real_w.store(width.max(1), Ordering::Release);
        self.real_h.store(height.max(1), Ordering::Release);
        self.picture_w.store(picture_w, Ordering::Release);
        self.picture_h.store(picture_h, Ordering::Release);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

async fn block<T: Send + 'static>(
    work: impl FnOnce() -> ScreenResult<T> + Send + 'static,
) -> ScreenResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(_) => Err(ScreenError::Failed("desktop work stopped".to_string())),
    }
}

fn screenshot_work(state: &State) -> ScreenResult<Shot> {
    per_monitor_dpi();
    if state.is_closed() {
        return Err(ScreenError::Closed);
    }
    let captured = capture_primary()?;
    let out = picture::fit(captured.width, captured.height, picture::AGENT_LONG_SIDE);
    let shot = picture::encode(&captured.raw(), None, out, picture::AGENT_QUALITY)?;
    state.note_size(captured.width, captured.height);
    note_foreground(state);
    Ok(shot)
}

fn zoom_work(state: &State, region: [u32; 4], out: (u32, u32)) -> ScreenResult<Shot> {
    per_monitor_dpi();
    if state.is_closed() {
        return Err(ScreenError::Closed);
    }
    let captured = capture_primary()?;
    let shot = picture::encode(&captured.raw(), Some(region), out, picture::AGENT_QUALITY)?;
    note_foreground(state);
    Ok(shot)
}

fn act_work(
    state: &State,
    action: &Action,
    real: (u32, u32),
    picture: (u32, u32),
) -> ScreenResult<()> {
    per_monitor_dpi();
    let result = if state.is_closed() {
        Err(ScreenError::Closed)
    } else {
        perform(state, action, real, picture)
    };
    note_foreground(state);
    result
}

fn validate(action: &Action, picture: (u32, u32)) -> ScreenResult<()> {
    match action {
        Action::Click {
            x, y, modifiers, ..
        } => {
            picture::check_point(*x, *y, picture)?;
            Mods::parse_list(modifiers)?;
        }
        Action::Move { x, y } | Action::MouseDown { x, y, .. } | Action::MouseUp { x, y, .. } => {
            picture::check_point(*x, *y, picture)?;
        }
        Action::Drag { from, to } => {
            picture::check_point(from.0, from.1, picture)?;
            picture::check_point(to.0, to.1, picture)?;
        }
        Action::Scroll { x, y, dx, dy } => {
            picture::check_point(*x, *y, picture)?;
            if !dx.is_finite() || !dy.is_finite() {
                return Err(ScreenError::Invalid(
                    "scroll amounts must be numbers".to_string(),
                ));
            }
        }
        Action::Type { .. } => {}
        Action::Key { combo } | Action::HoldKey { combo, .. } => {
            keys::parse_combo(combo)?;
        }
    }
    Ok(())
}

fn perform(
    state: &State,
    action: &Action,
    real: (u32, u32),
    picture: (u32, u32),
) -> ScreenResult<()> {
    let scale = Scale::new(real, picture);
    match action {
        Action::Move { x, y } => {
            let (rx, ry) = scale.to_real(*x, *y);
            let (ax, ay) = absolute(rx, ry, real.0, real.1);
            send_inputs(state, &[mouse_move(ax, ay)])
        }
        Action::Click {
            x,
            y,
            button,
            count,
            modifiers,
        } => {
            let (rx, ry) = scale.to_real(*x, *y);
            let mods = Mods::parse_list(modifiers)?;
            send_click(state, rx, ry, *button, *count, mods, real)
        }
        Action::Drag { from, to } => {
            let from = scale.to_real(from.0, from.1);
            let to = scale.to_real(to.0, to.1);
            send_drag(state, from, to, real)
        }
        Action::MouseDown { x, y, button } => {
            send_button(state, scale, real, *x, *y, *button, true)
        }
        Action::MouseUp { x, y, button } => send_button(state, scale, real, *x, *y, *button, false),
        Action::Scroll { x, y, dx, dy } => {
            let (rx, ry) = scale.to_real(*x, *y);
            send_inputs(state, &scroll_inputs(rx, ry, *dx, *dy, real.0, real.1))
        }
        Action::Type { text } => send_typed(state, text),
        Action::Key { combo } => {
            let combo = keys::parse_combo(combo)?;
            send_inputs(state, &key_inputs(&combo))
        }
        Action::HoldKey { combo, millis } => {
            let combo = keys::parse_combo(combo)?;
            send_hold(state, &combo, *millis)
        }
    }
}

fn send_button(
    state: &State,
    scale: Scale,
    real: (u32, u32),
    x: f64,
    y: f64,
    button: Button,
    down: bool,
) -> ScreenResult<()> {
    let (rx, ry) = scale.to_real(x, y);
    let (ax, ay) = absolute(rx, ry, real.0, real.1);
    send_inputs(state, &[mouse_button_at(button, down, ax, ay)])
}

fn note_foreground(state: &State) {
    let mut page = lock(&state.page);
    page.url = None;
    page.title = foreground_title();
}

/// Physical pixels of the primary monitor. Caller has set per-monitor DPI awareness.
fn primary_size() -> ScreenResult<(u32, u32)> {
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if width <= 0 || height <= 0 {
        return Err(ScreenError::Unavailable(
            "no primary monitor to capture".to_string(),
        ));
    }
    Ok((
        u32::try_from(width).unwrap_or(0),
        u32::try_from(height).unwrap_or(0),
    ))
}

fn per_monitor_dpi() {
    unsafe {
        let _previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

struct Captured {
    width: u32,
    height: u32,
    stride: usize,
    pixels: Vec<u8>,
}

impl Captured {
    fn raw(&self) -> Raw<'_> {
        Raw {
            width: self.width,
            height: self.height,
            stride: self.stride,
            pixels: &self.pixels,
            bgra: true,
        }
    }
}

struct Gdi {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() && !self.memory.is_invalid() {
                SelectObject(self.memory, self.previous);
                self.previous = HGDIOBJ::default();
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(self.bitmap));
                self.bitmap = HBITMAP::default();
            }
            if !self.memory.is_invalid() {
                let _ = DeleteDC(self.memory);
                self.memory = HDC::default();
            }
            if !self.screen.is_invalid() {
                ReleaseDC(None, self.screen);
                self.screen = HDC::default();
            }
        }
    }
}

fn capture_primary() -> ScreenResult<Captured> {
    per_monitor_dpi();
    let (width, height) = primary_size()?;
    let stride = dib_stride(width);
    let len = stride
        .checked_mul(height as usize)
        .ok_or_else(|| ScreenError::Failed("the screen is too large to capture".to_string()))?;
    if len == 0 {
        return Err(ScreenError::Failed("the screen is empty".to_string()));
    }
    let mut gdi = Gdi {
        screen: HDC::default(),
        memory: HDC::default(),
        bitmap: HBITMAP::default(),
        previous: HGDIOBJ::default(),
    };
    let pixels = unsafe {
        gdi.screen = GetDC(None);
        if gdi.screen.is_invalid() {
            return Err(ScreenError::Failed("could not read the screen".to_string()));
        }
        gdi.memory = CreateCompatibleDC(Some(gdi.screen));
        if gdi.memory.is_invalid() {
            return Err(ScreenError::Failed(
                "could not create a memory device context".to_string(),
            ));
        }
        let info = dib_info(width, height);
        let mut bits: *mut c_void = std::ptr::null_mut();
        gdi.bitmap = CreateDIBSection(Some(gdi.memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|err| ScreenError::failed(format!("CreateDIBSection: {err}")))?;
        gdi.previous = SelectObject(gdi.memory, HGDIOBJ::from(gdi.bitmap));
        if gdi.previous.is_invalid() {
            return Err(ScreenError::Failed(
                "could not select the screen bitmap".to_string(),
            ));
        }
        BitBlt(
            gdi.memory,
            0,
            0,
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
            Some(gdi.screen),
            0,
            0,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|err| ScreenError::failed(format!("BitBlt: {err}")))?;
        draw_cursor(gdi.memory);
        if bits.is_null() {
            return Err(ScreenError::Failed(
                "the screen bitmap has no pixels".to_string(),
            ));
        }
        std::slice::from_raw_parts(bits.cast::<u8>().cast_const(), len).to_vec()
    };
    Ok(Captured {
        width,
        height,
        stride,
        pixels,
    })
}

fn dib_stride(width: u32) -> usize {
    (width as usize).saturating_mul(4)
}

fn dib_info(width: u32, height: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: i32::try_from(width).unwrap_or(i32::MAX),
            biHeight: -i32::try_from(height).unwrap_or(i32::MAX),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    }
}

fn draw_cursor(hdc: HDC) {
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..CURSORINFO::default()
        };
        if GetCursorInfo(&mut cursor).is_err() {
            return;
        }
        if cursor.flags.0 & CURSOR_SHOWING.0 == 0 || cursor.hCursor.is_invalid() {
            return;
        }
        let _ = DrawIconEx(
            hdc,
            cursor.ptScreenPos.x,
            cursor.ptScreenPos.y,
            HICON::from(cursor.hCursor),
            0,
            0,
            0,
            None,
            DI_NORMAL,
        );
    }
}

fn foreground_title() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return None;
        }
        let length = usize::try_from(length).unwrap_or(0).min(1024);
        let mut buffer = vec![0u16; length + 1];
        let written = GetWindowTextW(hwnd, &mut buffer);
        if written <= 0 {
            return None;
        }
        let end = usize::try_from(written).unwrap_or(0).min(buffer.len());
        let title = String::from_utf16_lossy(&buffer[..end]);
        if title.is_empty() { None } else { Some(title) }
    }
}

/// A primary-monitor pixel, as the `0..=65535` absolute mouse coordinate.
fn absolute(x: f64, y: f64, width: u32, height: u32) -> (i32, i32) {
    (normalise(x, width), normalise(y, height))
}

fn normalise(value: f64, span: u32) -> i32 {
    let denom = span.saturating_sub(1).max(1);
    let scaled = value * 65535.0 / f64::from(denom);
    round_i32(scaled).clamp(0, 65535)
}

fn round_i32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    let rounded = value.round();
    if rounded >= f64::from(i32::MAX) {
        i32::MAX
    } else if rounded <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        rounded as i32
    }
}

/// Wheel delta for `amount` clicks.
///
/// Vertical wheel is negative when `amount` is positive, because a positive `dy` scrolls down.
/// Horizontal wheel keeps the sign, so positive is to the right.
fn wheel_data(amount: f64, horizontal: bool) -> i32 {
    let ticks = round_i32(amount * 120.0);
    if horizontal {
        ticks
    } else {
        ticks.saturating_neg()
    }
}

fn click_inputs(
    x: f64,
    y: f64,
    button: Button,
    count: u8,
    mods: Mods,
    width: u32,
    height: u32,
) -> Vec<INPUT> {
    let (ax, ay) = absolute(x, y, width, height);
    let vks = mods.vks();
    let mut inputs = Vec::new();
    for vk in &vks {
        inputs.push(key_event(*vk, false));
    }
    for _ in 0..count {
        inputs.push(mouse_button_at(button, true, ax, ay));
        inputs.push(mouse_button_at(button, false, ax, ay));
    }
    for vk in vks.iter().rev() {
        inputs.push(key_event(*vk, true));
    }
    inputs
}

fn drag_inputs(from: (f64, f64), to: (f64, f64), width: u32, height: u32) -> Vec<INPUT> {
    let (start_x, start_y) = absolute(from.0, from.1, width, height);
    let mut inputs = vec![mouse_button_at(Button::Left, true, start_x, start_y)];
    for (x, y) in drag_points(from, to, DRAG_STEPS) {
        let (px, py) = absolute(x, y, width, height);
        inputs.push(mouse_move(px, py));
    }
    let (end_x, end_y) = absolute(to.0, to.1, width, height);
    inputs.push(mouse_button_at(Button::Left, false, end_x, end_y));
    inputs
}

fn drag_points(from: (f64, f64), to: (f64, f64), steps: u32) -> Vec<(f64, f64)> {
    let steps = steps.max(1);
    (1..=steps)
        .map(|step| {
            let t = f64::from(step) / f64::from(steps);
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
        })
        .collect()
}

fn scroll_inputs(x: f64, y: f64, dx: f64, dy: f64, width: u32, height: u32) -> Vec<INPUT> {
    let (ax, ay) = absolute(x, y, width, height);
    let mut inputs = vec![mouse_move(ax, ay)];
    if dy != 0.0 {
        inputs.push(wheel_event(wheel_data(dy, false), false));
    }
    if dx != 0.0 {
        inputs.push(wheel_event(wheel_data(dx, true), true));
    }
    inputs
}

/// One `KEYEVENTF_UNICODE` down/up per UTF-16 code unit.
///
/// `\n` presses Enter, `\t` presses Tab, and `\r` is skipped.
fn type_inputs(text: &str) -> Vec<INPUT> {
    let mut inputs = Vec::new();
    for ch in text.chars() {
        match ch {
            '\n' => {
                inputs.push(key_event(VK_RETURN.0, false));
                inputs.push(key_event(VK_RETURN.0, true));
            }
            '\t' => {
                inputs.push(key_event(VK_TAB.0, false));
                inputs.push(key_event(VK_TAB.0, true));
            }
            '\r' => {}
            _ => {
                let mut units = [0u16; 2];
                for unit in ch.encode_utf16(&mut units) {
                    inputs.push(unicode_event(*unit, false));
                    inputs.push(unicode_event(*unit, true));
                }
            }
        }
    }
    inputs
}

/// Modifiers down, then the key, then the same keys released in reverse.
fn key_inputs(combo: &Combo) -> Vec<INPUT> {
    let mut inputs = key_downs(combo);
    inputs.extend(key_ups(combo));
    inputs
}

fn key_downs(combo: &Combo) -> Vec<INPUT> {
    pressed_vks(combo)
        .into_iter()
        .map(|vk| key_event(vk, false))
        .collect()
}

fn key_ups(combo: &Combo) -> Vec<INPUT> {
    pressed_vks(combo)
        .into_iter()
        .rev()
        .map(|vk| key_event(vk, true))
        .collect()
}

fn pressed_vks(combo: &Combo) -> Vec<u16> {
    let mut vks = combo.mods.vks();
    vks.push(combo.key.vk);
    vks
}

/// Arrows, Home, End, Insert, Delete, Page Up, Page Down, the Windows key and the Menu key.
fn is_extended_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x21 | 0x22 | 0x23 | 0x24 | 0x25 | 0x26 | 0x27 | 0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D
    )
}

fn key_event(vk: u16, up: bool) -> INPUT {
    let mut flags = if up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS::default()
    };
    if is_extended_vk(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    keyboard_input(VIRTUAL_KEY(vk), 0, flags)
}

fn unicode_event(unit: u16, up: bool) -> INPUT {
    let flags = if up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    keyboard_input(VIRTUAL_KEY(0), unit, flags)
}

fn keyboard_input(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_move(x: i32, y: i32) -> INPUT {
    mouse_input(x, y, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE)
}

fn mouse_button_at(button: Button, down: bool, x: i32, y: i32) -> INPUT {
    mouse_input(
        x,
        y,
        0,
        button_flag(button, down) | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
    )
}

fn wheel_event(data: i32, horizontal: bool) -> INPUT {
    let flags = if horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    mouse_input(0, 0, data, flags)
}

fn mouse_input(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn button_flag(button: Button, down: bool) -> MOUSE_EVENT_FLAGS {
    match (button, down) {
        (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (Button::Left, false) => MOUSEEVENTF_LEFTUP,
        (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    }
}

/// True when `last_input` is more than 250 ms after `last_injected`.
///
/// Tick counts wrap every 49.7 days. A `wrapping_sub` near `u32::MAX` means `last_input` is
/// actually earlier, which happens when the injection is stamped just after `SendInput`.
fn person_input_since(last_input: u32, last_injected: u32) -> bool {
    let elapsed = last_input.wrapping_sub(last_injected);
    elapsed > PERSON_GRACE_MS && elapsed < u32::MAX / 2
}

/// Map a picture-pixel region onto real pixels. The end is exclusive.
fn region_to_real(scale: Scale, region: [f64; 4]) -> [u32; 4] {
    let mut mapped = [
        map_axis(scale.real.0, scale.picture.0, region[0], false),
        map_axis(scale.real.1, scale.picture.1, region[1], false),
        map_axis(scale.real.0, scale.picture.0, region[2], true),
        map_axis(scale.real.1, scale.picture.1, region[3], true),
    ];
    if mapped[2] <= mapped[0] {
        mapped[2] = mapped[0].saturating_add(1);
    }
    if mapped[3] <= mapped[1] {
        mapped[3] = mapped[1].saturating_add(1);
    }
    mapped
}

fn map_axis(real: u32, picture: u32, value: f64, end: bool) -> u32 {
    if real == 0 {
        return 0;
    }
    if end && picture > 0 && value >= f64::from(picture) {
        return real;
    }
    let mapped = Scale::new((real, 1), (picture.max(1), 1))
        .to_real(value, 0.0)
        .0;
    if !mapped.is_finite() {
        return if end { real } else { 0 };
    }
    if end {
        let ceil = mapped.ceil();
        let as_u = if ceil <= 0.0 { 1 } else { ceil as u32 };
        as_u.clamp(1, real)
    } else {
        let floor = mapped.floor();
        if floor <= 0.0 {
            0
        } else {
            (floor as u32).min(real - 1)
        }
    }
}

/// Scale `width` and `height` so the longer side is `long_side`. The picture may grow.
fn scaled_to_long_side(width: u32, height: u32, long_side: u32) -> (u32, u32) {
    let width = width.max(1);
    let height = height.max(1);
    let long_side = long_side.max(1).min(u32::from(u16::MAX));
    let ratio = f64::from(long_side) / f64::from(width.max(height));
    let scale = |side: u32| {
        let sized = (f64::from(side) * ratio).round();
        if sized <= 1.0 {
            1
        } else {
            (sized as u32).min(u32::from(u16::MAX))
        }
    };
    (scale(width), scale(height))
}

fn send_inputs(state: &State, inputs: &[INPUT]) -> ScreenResult<()> {
    if state.is_closed() {
        return Err(ScreenError::Closed);
    }
    send_inputs_raw(state, inputs)
}

fn send_inputs_raw(state: &State, inputs: &[INPUT]) -> ScreenResult<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    state
        .last_injected
        .store(unsafe { GetTickCount() }, Ordering::Release);
    if sent as usize != inputs.len() {
        return Err(ScreenError::Failed(format!(
            "SendInput delivered {sent} of {} events",
            inputs.len()
        )));
    }
    Ok(())
}

fn send_click(
    state: &State,
    x: f64,
    y: f64,
    button: Button,
    count: u8,
    mods: Mods,
    screen: (u32, u32),
) -> ScreenResult<()> {
    let inputs = click_inputs(x, y, button, count, mods, screen.0, screen.1);
    let modifiers = mods.vks().len();
    if inputs.len() < modifiers.saturating_mul(2) {
        return send_inputs(state, &inputs);
    }
    let (downs, rest) = inputs.split_at(modifiers);
    let (body, ups) = rest.split_at(rest.len() - modifiers);
    if !downs.is_empty() {
        send_inputs(state, downs)?;
    }
    let mut result = Ok(());
    for (index, pair) in body.chunks(2).enumerate() {
        if index > 0 {
            if state.is_closed() {
                result = Err(ScreenError::Closed);
                break;
            }
            thread::sleep(CLICK_GAP);
        }
        if let Err(err) = send_inputs(state, pair) {
            result = Err(err);
            break;
        }
    }
    if !ups.is_empty() {
        let released = send_inputs_raw(state, ups);
        if result.is_ok() {
            result = released;
        }
    }
    result
}

fn send_drag(
    state: &State,
    from: (f64, f64),
    to: (f64, f64),
    screen: (u32, u32),
) -> ScreenResult<()> {
    let inputs = drag_inputs(from, to, screen.0, screen.1);
    if inputs.len() < 2 {
        return send_inputs(state, &inputs);
    }
    let (press, rest) = inputs.split_at(1);
    let (moves, release) = rest.split_at(rest.len() - 1);
    send_inputs(state, press)?;
    let mut result = Ok(());
    for (index, step) in moves.iter().enumerate() {
        if index > 0 {
            if state.is_closed() {
                result = Err(ScreenError::Closed);
                break;
            }
            thread::sleep(DRAG_GAP);
        }
        if let Err(err) = send_inputs(state, std::slice::from_ref(step)) {
            result = Err(err);
            break;
        }
    }
    let released = send_inputs_raw(state, release);
    if result.is_ok() { released } else { result }
}

fn send_typed(state: &State, text: &str) -> ScreenResult<()> {
    let inputs = type_inputs(text);
    for (index, chunk) in inputs.chunks(TYPE_CHUNK).enumerate() {
        if index > 0 {
            if state.is_closed() {
                return Err(ScreenError::Closed);
            }
            thread::sleep(TYPE_GAP);
        }
        send_inputs(state, chunk)?;
    }
    Ok(())
}

fn send_hold(state: &State, combo: &Combo, millis: u64) -> ScreenResult<()> {
    send_inputs(state, &key_downs(combo))?;
    let wait = millis.min(HOLD_LIMIT_MS);
    if wait > 0 && !state.is_closed() {
        thread::sleep(Duration::from_millis(wait));
    }
    send_inputs_raw(state, &key_ups(combo))?;
    if state.is_closed() {
        return Err(ScreenError::Closed);
    }
    Ok(())
}

fn start_border(state: Arc<State>) {
    let (tx, rx) = mpsc::sync_channel(1);
    let for_thread = Arc::clone(&state);
    let handle = match thread::Builder::new()
        .name("legate-desktop-border".into())
        .spawn(move || {
            border_thread(for_thread, tx);
        }) {
        Ok(handle) => handle,
        Err(err) => {
            tracing::warn!("could not start the desktop border: {err}");
            return;
        }
    };
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(bits)) => {
            state.border_hwnd.store(bits, Ordering::Release);
            *lock(&state.border_join) = Some(handle);
        }
        Ok(Err(err)) => {
            tracing::warn!("desktop border was not created: {err}");
            stop_border_thread(&state, handle);
        }
        Err(err) => {
            tracing::warn!("desktop border did not appear: {err}");
            stop_border_thread(&state, handle);
        }
    }
}

fn border_thread(state: Arc<State>, tx: mpsc::SyncSender<Result<usize, String>>) {
    per_monitor_dpi();
    if state.border_stop.load(Ordering::Acquire) {
        let _ = tx.send(Err("desktop border was cancelled".to_string()));
        return;
    }
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        state
            .border_thread_id
            .store(GetCurrentThreadId(), Ordering::Release);
    }
    if state.border_stop.load(Ordering::Acquire) {
        let _ = tx.send(Err("desktop border was cancelled".to_string()));
        return;
    }
    match create_border_window() {
        Ok(hwnd) => {
            if state.border_stop.load(Ordering::Acquire) {
                destroy_window(hwnd);
                let _ = tx.send(Err("desktop border was cancelled".to_string()));
                return;
            }
            let _ = tx.send(Ok(hwnd_bits(hwnd)));
            message_loop();
            destroy_window(hwnd);
        }
        Err(err) => {
            let _ = tx.send(Err(err));
        }
    }
}

fn stop_border_thread(state: &State, handle: JoinHandle<()>) {
    state.border_stop.store(true, Ordering::Release);
    let thread_id = state.border_thread_id.swap(0, Ordering::AcqRel);
    if thread_id != 0 {
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    let _ = handle.join();
}

fn close_border(state: &State) {
    state.border_stop.store(true, Ordering::Release);
    let hwnd = state.border_hwnd.swap(0, Ordering::AcqRel);
    let thread_id = state.border_thread_id.swap(0, Ordering::AcqRel);
    unsafe {
        if hwnd != 0 {
            let posted = PostMessageW(Some(bits_hwnd(hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0));
            if posted.is_err() && thread_id != 0 {
                let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        } else if thread_id != 0 {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    if let Some(handle) = lock(&state.border_join).take() {
        let _ = handle.join();
    }
}

fn destroy_window(hwnd: HWND) {
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn hwnd_bits(hwnd: HWND) -> usize {
    hwnd.0 as usize
}

fn bits_hwnd(bits: usize) -> HWND {
    HWND(bits as *mut c_void)
}

fn create_border_window() -> Result<HWND, String> {
    per_monitor_dpi();
    let (width, height) = primary_size().map_err(|err| err.to_string())?;
    let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|err| err.to_string())
        .map(HINSTANCE::from)?;
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(border_proc),
        hInstance: instance,
        lpszClassName: PCWSTR::from_raw(CLASS_NAME.as_ptr()),
        ..WNDCLASSW::default()
    };
    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("could not register the border window ({})", err.0));
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR::from_raw(CLASS_NAME.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
            None,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|err| err.to_string())?;
    unsafe { SetLayeredWindowAttributes(hwnd, MAGENTA, 0, LWA_COLORKEY) }
        .map_err(|err| err.to_string())?;
    if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
        tracing::warn!("the desktop border may show up in screenshots: {err}");
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

fn message_loop() {
    unsafe {
        loop {
            let mut msg = MSG::default();
            let status = GetMessageW(&mut msg, None, 0, 0);
            if status.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn border_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    border_message(hwnd, msg, wparam, lparam)
}

fn border_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_border(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn paint_border(hwnd: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut paint);
        if hdc.is_invalid() {
            return;
        }
        draw_border(hwnd, hdc);
        let _ = EndPaint(hwnd, &paint);
    }
}

fn draw_border(hwnd: HWND, hdc: HDC) {
    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
        return;
    }
    let width = client.right;
    let height = client.bottom;
    if let Some(magenta) = Brush::new(MAGENTA) {
        unsafe {
            FillRect(hdc, &client, magenta.0);
        }
    }
    if let Some(orange) = Brush::new(ORANGE) {
        fill_frame(hdc, width, height, orange.0);
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        draw_label(hdc, width, dpi, &orange);
    }
}

fn fill_frame(hdc: HDC, width: i32, height: i32, brush: HBRUSH) {
    if width <= 0 || height <= 0 {
        return;
    }
    let rects = [
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: FRAME.min(height),
        },
        RECT {
            left: 0,
            top: (height - FRAME).max(0),
            right: width,
            bottom: height,
        },
        RECT {
            left: 0,
            top: 0,
            right: FRAME.min(width),
            bottom: height,
        },
        RECT {
            left: (width - FRAME).max(0),
            top: 0,
            right: width,
            bottom: height,
        },
    ];
    for rect in &rects {
        unsafe {
            FillRect(hdc, rect, brush);
        }
    }
}

fn draw_label(hdc: HDC, width: i32, dpi: u32, orange: &Brush) {
    let mut text: Vec<u16> = LABEL.encode_utf16().collect();
    if text.is_empty() {
        return;
    }
    let font = Font::new(dpi.max(96));
    let _font_selected = font
        .as_ref()
        .map(|font| Selected::new(hdc, HGDIOBJ::from(font.0)));
    unsafe {
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, WHITE);
    }
    let mut measure = RECT::default();
    unsafe {
        DrawTextW(
            hdc,
            &mut text,
            &mut measure,
            DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE,
        );
    }
    let text_w = measure.right - measure.left;
    let text_h = measure.bottom - measure.top;
    if text_w <= 0 || text_h <= 0 {
        return;
    }
    let dpi = dpi.max(96);
    let pad_x = i32::try_from(12 * dpi / 96).unwrap_or(12).max(8);
    let pad_y = i32::try_from(6 * dpi / 96).unwrap_or(6).max(4);
    let label_w = text_w + pad_x * 2;
    let label_h = text_h + pad_y * 2;
    let left = ((width - label_w) / 2).max(FRAME);
    let top = FRAME + i32::try_from(8 * dpi / 96).unwrap_or(8).max(6);
    let label = RECT {
        left,
        top,
        right: left + label_w,
        bottom: top + label_h,
    };
    let _brush = Selected::new(hdc, HGDIOBJ::from(orange.0));
    let null_pen = unsafe { GetStockObject(NULL_PEN) };
    let _pen = if null_pen.is_invalid() {
        None
    } else {
        Some(Selected::new(hdc, null_pen))
    };
    unsafe {
        let _ = RoundRect(
            hdc,
            label.left,
            label.top,
            label.right,
            label.bottom,
            label_h,
            label_h,
        );
        DrawTextW(
            hdc,
            &mut text,
            &mut RECT {
                left: label.left + pad_x,
                top: label.top,
                right: label.right - pad_x,
                bottom: label.bottom,
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

struct Brush(HBRUSH);

impl Brush {
    fn new(color: COLORREF) -> Option<Self> {
        let brush = unsafe { CreateSolidBrush(color) };
        if brush.is_invalid() {
            None
        } else {
            Some(Self(brush))
        }
    }
}

impl Drop for Brush {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ::from(self.0));
            }
            self.0 = HBRUSH::default();
        }
    }
}

struct Font(HFONT);

impl Font {
    fn new(dpi: u32) -> Option<Self> {
        let px = (15 * dpi / 96).clamp(12, 48);
        let font = unsafe {
            CreateFontW(
                -(px as i32),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                PCWSTR::from_raw(FONT_NAME.as_ptr()),
            )
        };
        if font.is_invalid() {
            None
        } else {
            Some(Self(font))
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ::from(self.0));
            }
            self.0 = HFONT::default();
        }
    }
}

/// Puts the previous object back so a created brush or font can be deleted.
struct Selected {
    hdc: HDC,
    previous: HGDIOBJ,
}

impl Selected {
    fn new(hdc: HDC, object: HGDIOBJ) -> Self {
        let previous = unsafe { SelectObject(hdc, object) };
        Self { hdc, previous }
    }
}

impl Drop for Selected {
    fn drop(&mut self) {
        if !self.previous.is_invalid() && !self.hdc.is_invalid() {
            unsafe {
                SelectObject(self.hdc, self.previous);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse_of(input: &INPUT) -> Option<MOUSEINPUT> {
        if input.r#type != INPUT_MOUSE {
            return None;
        }
        Some(unsafe { input.Anonymous.mi })
    }

    fn key_of(input: &INPUT) -> Option<KEYBDINPUT> {
        if input.r#type != INPUT_KEYBOARD {
            return None;
        }
        Some(unsafe { input.Anonymous.ki })
    }

    fn count_flag(inputs: &[INPUT], flag: MOUSE_EVENT_FLAGS) -> usize {
        inputs
            .iter()
            .filter_map(mouse_of)
            .filter(|mouse| mouse.dwFlags.contains(flag))
            .count()
    }

    #[test]
    fn absolute_normalises_zero_middle_and_edge() {
        // denom is width - 1, so 100 on a 101-wide screen is the far edge.
        assert_eq!(absolute(0.0, 0.0, 101, 101), (0, 0));
        assert_eq!(absolute(50.0, 50.0, 101, 101), (32768, 32768));
        assert_eq!(absolute(100.0, 100.0, 101, 101), (65535, 65535));
    }

    #[test]
    fn wheel_signs() {
        assert_eq!(wheel_data(1.0, false), -120);
        assert_eq!(wheel_data(-3.0, false), 360);
        assert_eq!(wheel_data(2.0, true), 240);
        assert_eq!(wheel_data(-1.0, true), -120);

        let inputs = scroll_inputs(0.0, 0.0, 1.0, 2.0, 101, 101);
        let vertical = mouse_of(&inputs[1]).unwrap();
        let horizontal = mouse_of(&inputs[2]).unwrap();
        assert!(vertical.dwFlags.contains(MOUSEEVENTF_WHEEL));
        assert_eq!(vertical.mouseData, (-240i32) as u32);
        assert!(horizontal.dwFlags.contains(MOUSEEVENTF_HWHEEL));
        assert_eq!(horizontal.mouseData, 120);
    }

    #[test]
    fn extended_keys_are_marked() {
        for name in [
            "Left", "Up", "Right", "Down", "Home", "End", "Insert", "Delete", "PageUp", "PageDown",
            "win", "menu",
        ] {
            let inputs = key_inputs(&keys::parse_combo(name).unwrap());
            assert!(!inputs.is_empty(), "{name}");
            for input in &inputs {
                let key = key_of(input).unwrap();
                assert!(key.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), "{name}");
            }
        }
        for name in ["a", "Return", "Tab", "ctrl+shift+t"] {
            let inputs = key_inputs(&keys::parse_combo(name).unwrap());
            for input in &inputs {
                let key = key_of(input).unwrap();
                assert!(!key.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), "{name}");
            }
        }
    }

    #[test]
    fn type_inputs_for_newline_and_a_surrogate_pair() {
        let inputs = type_inputs("a\nb");
        assert_eq!(inputs.len(), 6);
        let a_down = key_of(&inputs[0]).unwrap();
        let a_up = key_of(&inputs[1]).unwrap();
        let enter = key_of(&inputs[2]).unwrap();
        let enter_up = key_of(&inputs[3]).unwrap();
        let b_down = key_of(&inputs[4]).unwrap();
        assert_eq!(a_down.wScan, u16::from(b'a'));
        assert!(a_down.dwFlags.contains(KEYEVENTF_UNICODE));
        assert!(!a_down.dwFlags.contains(KEYEVENTF_KEYUP));
        assert!(a_up.dwFlags.contains(KEYEVENTF_KEYUP));
        assert_eq!(enter.wVk, VK_RETURN);
        assert!(!enter.dwFlags.contains(KEYEVENTF_UNICODE));
        assert!(enter_up.dwFlags.contains(KEYEVENTF_KEYUP));
        assert_eq!(b_down.wScan, u16::from(b'b'));

        assert!(type_inputs("\r").is_empty());
        let tab = type_inputs("\t");
        assert_eq!(key_of(&tab[0]).unwrap().wVk, VK_TAB);

        let emoji = type_inputs("\u{1F600}");
        assert_eq!(emoji.len(), 4);
        assert_eq!(key_of(&emoji[0]).unwrap().wScan, 0xD83D);
        assert_eq!(key_of(&emoji[2]).unwrap().wScan, 0xDE00);
        assert!(
            key_of(&emoji[0])
                .unwrap()
                .dwFlags
                .contains(KEYEVENTF_UNICODE)
        );
        assert!(key_of(&emoji[1]).unwrap().dwFlags.contains(KEYEVENTF_KEYUP));
        assert!(key_of(&emoji[3]).unwrap().dwFlags.contains(KEYEVENTF_KEYUP));
        assert_eq!(key_of(&emoji[0]).unwrap().wVk.0, 0);
    }

    #[test]
    fn key_inputs_order_for_ctrl_shift_t() {
        let inputs = key_inputs(&keys::parse_combo("ctrl+shift+t").unwrap());
        let vks: Vec<u16> = inputs
            .iter()
            .map(|input| key_of(input).unwrap().wVk.0)
            .collect();
        assert_eq!(
            vks,
            vec![0x11, 0x10, u16::from(b'T'), u16::from(b'T'), 0x10, 0x11]
        );
        assert!(
            !key_of(&inputs[0])
                .unwrap()
                .dwFlags
                .contains(KEYEVENTF_KEYUP)
        );
        assert!(
            !key_of(&inputs[2])
                .unwrap()
                .dwFlags
                .contains(KEYEVENTF_KEYUP)
        );
        assert!(
            key_of(&inputs[3])
                .unwrap()
                .dwFlags
                .contains(KEYEVENTF_KEYUP)
        );
        assert!(
            key_of(&inputs[5])
                .unwrap()
                .dwFlags
                .contains(KEYEVENTF_KEYUP)
        );
    }

    #[test]
    fn click_inputs_repeat_for_the_count() {
        let cases = [
            (Button::Left, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            (Button::Right, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            (Button::Middle, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        ];
        for (button, down, up) in cases {
            let inputs = click_inputs(0.0, 0.0, button, 3, Mods::default(), 101, 101);
            assert_eq!(count_flag(&inputs, down), 3, "{button:?}");
            assert_eq!(count_flag(&inputs, up), 3, "{button:?}");
        }

        let mods = Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        };
        let inputs = click_inputs(0.0, 0.0, Button::Left, 2, mods, 101, 101);
        let vks: Vec<_> = inputs
            .iter()
            .filter_map(key_of)
            .map(|key| (key.wVk.0, key.dwFlags.contains(KEYEVENTF_KEYUP)))
            .collect();
        assert_eq!(
            vks,
            vec![(0x11, false), (0x10, false), (0x10, true), (0x11, true)]
        );
        assert_eq!(count_flag(&inputs, MOUSEEVENTF_LEFTDOWN), 2);
        assert_eq!(count_flag(&inputs, MOUSEEVENTF_LEFTUP), 2);
    }

    #[test]
    fn a_drag_presses_moves_in_twelve_steps_and_releases() {
        let inputs = drag_inputs((0.0, 0.0), (100.0, 0.0), 101, 101);
        assert!(
            mouse_of(&inputs[0])
                .unwrap()
                .dwFlags
                .contains(MOUSEEVENTF_LEFTDOWN)
        );
        assert!(
            mouse_of(inputs.last().unwrap())
                .unwrap()
                .dwFlags
                .contains(MOUSEEVENTF_LEFTUP)
        );
        let moves = inputs[1..inputs.len() - 1]
            .iter()
            .filter_map(mouse_of)
            .filter(|mouse| {
                mouse.dwFlags.contains(MOUSEEVENTF_MOVE)
                    && !mouse.dwFlags.contains(MOUSEEVENTF_LEFTDOWN)
            })
            .count();
        assert_eq!(moves, 12);
        let end = mouse_of(&inputs[inputs.len() - 2]).unwrap();
        assert_eq!((end.dx, end.dy), absolute(100.0, 0.0, 101, 101));
    }

    #[test]
    fn person_input_after_the_injection_counts() {
        assert!(!person_input_since(1_000, 1_000));
        assert!(!person_input_since(1_250, 1_000));
        assert!(person_input_since(1_251, 1_000));
        // The injection is stamped just after SendInput, so its tick is earlier.
        assert!(!person_input_since(1_000, 1_016));
        // The counter wrapped; this input is 301 ms later.
        assert!(person_input_since(200, u32::MAX - 100));
        assert!(!person_input_since(u32::MAX - 50, 10));
    }

    #[test]
    fn a_picture_region_maps_onto_real_pixels() {
        let scale = Scale::new((200, 100), (100, 50));
        assert_eq!(
            region_to_real(scale, [0.0, 0.0, 100.0, 50.0]),
            [0, 0, 200, 100]
        );
        assert_eq!(
            region_to_real(scale, [0.0, 0.0, 50.0, 25.0]),
            [0, 0, 100, 50]
        );
    }

    #[test]
    fn zoom_output_uses_the_long_side_and_may_grow() {
        assert_eq!(scaled_to_long_side(200, 100, 50), (50, 25));
        assert_eq!(scaled_to_long_side(20, 10, 100), (100, 50));
    }

    #[test]
    fn the_border_label_tells_the_person_how_to_pause() {
        assert_eq!(
            LABEL,
            "Legate's agent is using your computer \u{00b7} move the mouse to pause"
        );
    }

    #[tokio::test]
    #[ignore = "captures the real desktop"]
    async fn capture_returns_a_jpeg_of_the_primary_monitor() {
        let screen = DesktopScreen::open(DesktopOptions {
            pause_on_input: false,
            show_border: false,
        })
        .await
        .unwrap();
        let shot = screen.screenshot().await.unwrap();
        assert_eq!((shot.width, shot.height), screen.size());
        assert_eq!(picture::jpeg_size(&shot.jpeg), Some(screen.size()));
        assert!(shot.jpeg.len() > 4);
        screen.close().await;
    }
}
