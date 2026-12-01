//! Screens: every screen an agent works on, live. Take one over, hand it back, bring a
//! background browser to the front, or close it.

use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use legate_core::{PersonInput, ScreenDriver, ScreenInfo, ScreenKind, ScreenMode, ScreenState};
use wasm_bindgen::JsCast;

use crate::api;
use crate::logic::screens::{KeyPress, key_press, kind_label, picture_point, status_line};
use crate::state::use_store;

#[component]
pub fn ScreensPanel(on_show_job: Callback<String>) -> Element {
    let mut store = use_store();
    let screens = store.screens.read().clone();
    let focus = store.focus_screen.read().clone();
    let mut error = use_signal(|| None::<String>);
    let mut opening = use_signal(|| false);
    let allow_desktop = store.prefs.read().computer.allow_desktop;
    let enabled = store.prefs.read().computer.enabled;
    let focused = focus
        .as_deref()
        .and_then(|id| screens.iter().find(|screen| screen.id == id))
        .cloned();
    let (open, closed): (Vec<ScreenInfo>, Vec<ScreenInfo>) = screens
        .into_iter()
        .partition(|screen| screen.state != ScreenState::Closed);
    let waiting = open
        .iter()
        .filter(|screen| screen.needs_person.is_some())
        .count();

    let mut open_one = move |kind: ScreenKind, mode: Option<ScreenMode>| {
        if opening() {
            return;
        }
        opening.set(true);
        error.set(None);
        spawn(async move {
            match api::open_screen(kind, mode, None).await {
                Ok(info) => store.focus_screen.set(Some(info.id)),
                Err(text) => error.set(Some(text)),
            }
            opening.set(false);
        });
    };

    rsx! {
        div { class: "screens",
            div { class: "panel-head",
                div { class: "panel-title",
                    crate::components::star::Star { size: 12.0 }
                    h2 { id: "screens-heading", "Screens" }
                    if !open.is_empty() {
                        span { class: "screens-count", "{open.len()} open" }
                    }
                }
                div { class: "screens-head-actions",
                    button {
                        class: "btn btn-quiet btn-compact",
                        r#type: "button",
                        disabled: opening() || !enabled,
                        title: "Opens Legate's browser in a window. Sign in to sites here once, and later jobs find them signed in.",
                        onclick: move |_| open_one(ScreenKind::Browser, Some(ScreenMode::Visible)),
                        if opening() { "Opening…" } else { "Sign in to sites" }
                    }
                    if allow_desktop {
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            disabled: opening() || !enabled,
                            onclick: move |_| open_one(ScreenKind::Virtual, None),
                            "Virtual desktop"
                        }
                    }
                }
            }
            if let Some(text) = error() {
                p { class: "error-text", role: "alert", "{text}" }
            }
            if !enabled {
                p { class: "hint", "Computer use is off. Settings, Computer use turns it on." }
            }
            if waiting > 0 && focused.is_none() {
                p { class: "screens-waiting", role: "status",
                    if waiting == 1 { "An agent is waiting for you." } else { "{waiting} agents are waiting for you." }
                }
            }
            if let Some(screen) = focused {
                div { class: "screens-focus",
                    button {
                        class: "btn btn-quiet btn-compact screens-back",
                        r#type: "button",
                        onclick: move |_| store.focus_screen.set(None),
                        "← All screens"
                    }
                    ScreenCard { key: "{screen.id}", screen: screen.clone(), large: true, on_show_job: on_show_job }
                }
            } else if open.is_empty() && closed.is_empty() {
                div { class: "empty-state screens-empty",
                    p { class: "empty-state-title", "No screens yet" }
                    p { class: "empty-state-guidance",
                        "When a job uses a computer, you watch it work here, live, and can take over at any time. Ask the Lead for something like \"check the sign-up form on staging works\"."
                    }
                }
            } else {
                div { class: "screens-list",
                    for screen in open {
                        ScreenCard { key: "{screen.id}", screen: screen.clone(), large: false, on_show_job: on_show_job }
                    }
                    if !closed.is_empty() {
                        h3 { class: "screens-section", "Finished" }
                        for screen in closed.into_iter().rev() {
                            ScreenCard { key: "{screen.id}", screen: screen.clone(), large: false, on_show_job: on_show_job }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ScreenCard(screen: ScreenInfo, large: bool, on_show_job: Callback<String>) -> Element {
    let mut store = use_store();
    let mut busy = use_signal(|| false);
    let mut armed = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut address = use_signal(String::new);
    let closed = screen.state == ScreenState::Closed;
    let driving = screen.driver == ScreenDriver::Person && !closed;
    let id = screen.id.clone();
    let picture = if closed {
        screen.shot_url.clone()
    } else {
        screen.live_url.clone().or_else(|| screen.shot_url.clone())
    };
    let size = (
        f64::from(screen.width.max(1)),
        f64::from(screen.height.max(1)),
    );
    let ratio = format!(
        "aspect-ratio: {} / {}",
        screen.width.max(1),
        screen.height.max(1)
    );
    let page = match (
        screen.page_title.clone().filter(|t| !t.is_empty()),
        screen.url.clone().filter(|u| !u.is_empty()),
    ) {
        (Some(title), Some(url)) => Some(format!("{title} — {url}")),
        (None, Some(url)) => Some(url),
        (Some(title), None) => Some(title),
        (None, None) => None,
    };
    let mut class = String::from("screen-card");
    if large {
        class.push_str(" is-large");
    }
    if screen.needs_person.is_some() && !closed {
        class.push_str(" is-asking");
    }
    if driving {
        class.push_str(" is-driving");
    }
    if closed {
        class.push_str(" is-closed");
    }

    let mut run =
        move |task: std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>>>>| {
            busy.set(true);
            error.set(None);
            spawn(async move {
                if let Err(text) = task.await {
                    error.set(Some(text));
                }
                busy.set(false);
            });
        };

    let send = {
        let id = id.clone();
        move |input: PersonInput| {
            let id = id.clone();
            spawn(async move {
                if let Err(text) = api::screen_input(&id, &input).await {
                    error.set(Some(text));
                }
            });
        }
    };

    rsx! {
        article { class: "{class}", aria_label: "{screen.title}",
            div { class: "screen-head",
                div { class: "screen-heading",
                    span { class: "screen-title", "{screen.title}" }
                    span { class: "screen-kind", "{kind_label(&screen)}" }
                }
                if !large && !closed {
                    button {
                        class: "btn btn-quiet btn-compact",
                        r#type: "button",
                        onclick: {
                            let id = id.clone();
                            move |_| store.focus_screen.set(Some(id.clone()))
                        },
                        "Enlarge"
                    }
                }
            }
            p { class: "screen-status", "{status_line(&screen)}" }
            if let (Some(reason), false) = (screen.needs_person.clone(), closed) {
                div { class: "screen-ask", role: "alert",
                    p { "The agent asks you: {reason}" }
                    p { class: "hint", "Do it on the screen below (click and type into it), then hand it back." }
                }
            }
            if let Some(page) = page {
                p { class: "screen-page", title: "{page}", "{page}" }
            }
            if driving && screen.kind == ScreenKind::Browser {
                form {
                    class: "screen-address",
                    onsubmit: {
                        let send = send.clone();
                        move |event: FormEvent| {
                            event.prevent_default();
                            let url = address.read().trim().to_string();
                            if !url.is_empty() {
                                send(PersonInput::Navigate { url });
                            }
                        }
                    },
                    input {
                        r#type: "text",
                        placeholder: "Go to an address",
                        aria_label: "Address",
                        value: "{address}",
                        oninput: move |event| address.set(event.value()),
                    }
                    button { class: "btn btn-quiet btn-compact", r#type: "submit", "Go" }
                }
            }
            div {
                class: if driving { "screen-view is-live-input" } else { "screen-view" },
                style: "{ratio}",
                tabindex: if driving { "0" } else { "-1" },
                title: if driving { "You're driving: clicks and keys go to the screen" } else if closed { "Where the work ended" } else { "Live" },
                onclick: {
                    let send = send.clone();
                    let id = id.clone();
                    move |event: MouseEvent| {
                        if !driving {
                            if !large && !closed {
                                store.focus_screen.set(Some(id.clone()));
                            }
                            return;
                        }
                        if let Some((x, y, count)) = point_of(&event, size) {
                            send(PersonInput::Click { x, y, button: None, count: Some(count) });
                        }
                    }
                },
                oncontextmenu: {
                    let send = send.clone();
                    move |event: MouseEvent| {
                        if !driving {
                            return;
                        }
                        event.prevent_default();
                        if let Some((x, y, _)) = point_of(&event, size) {
                            send(PersonInput::Click { x, y, button: Some("right".to_string()), count: Some(1) });
                        }
                    }
                },
                onwheel: {
                    let send = send.clone();
                    move |event: WheelEvent| {
                        if !driving {
                            return;
                        }
                        let Some(web) = event.try_as_web_event() else { return; };
                        let Some((x, y)) = element_point(web.as_ref(), web.client_x().into(), web.client_y().into(), size) else { return; };
                        let dy = wheel_clicks(web.delta_y());
                        let dx = wheel_clicks(web.delta_x());
                        if dx != 0.0 || dy != 0.0 {
                            send(PersonInput::Scroll { x, y, dx, dy });
                        }
                    }
                },
                onkeydown: {
                    let send = send.clone();
                    move |event: KeyboardEvent| {
                        if !driving {
                            return;
                        }
                        let modifiers = event.modifiers();
                        let Some(pressed) = key_press(
                            &event.key().to_string(),
                            modifiers.ctrl(),
                            modifiers.alt(),
                            modifiers.shift(),
                            modifiers.meta(),
                        ) else {
                            return;
                        };
                        event.prevent_default();
                        send(match pressed {
                            KeyPress::Text(text) => PersonInput::Text { text },
                            KeyPress::Combo(combo) => PersonInput::Key { combo },
                        });
                    }
                },
                if let Some(src) = picture {
                    img { class: "screen-picture", src: "{src}", alt: "{screen.title}", draggable: "false" }
                } else {
                    p { class: "hint screen-no-picture", "No picture yet" }
                }
                if driving {
                    span { class: "screen-driving-badge", "You're driving" }
                }
            }
            if let Some(text) = error().or(screen.error.clone().filter(|_| !closed)) {
                p { class: "error-text screen-error", "{text}" }
            }
            div { class: "screen-actions",
                if closed {
                    button {
                        class: "btn btn-quiet btn-compact",
                        r#type: "button",
                        onclick: {
                            let id = id.clone();
                            move |_| {
                                let id = id.clone();
                                run(Box::pin(async move { api::dismiss_screen(&id).await }));
                            }
                        },
                        "Dismiss"
                    }
                } else {
                    if driving {
                        button {
                            class: "btn btn-primary btn-compact",
                            r#type: "button",
                            disabled: busy(),
                            onclick: {
                                let id = id.clone();
                                move |_| {
                                    let id = id.clone();
                                    run(Box::pin(async move { api::hand_back_screen(&id).await }));
                                }
                            },
                            if screen.needs_person.is_some() { "Done, hand it back" } else { "Hand back" }
                        }
                    } else {
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            disabled: busy(),
                            title: "The agent's next action waits until you hand the screen back",
                            onclick: {
                                let id = id.clone();
                                move |_| {
                                    let id = id.clone();
                                    run(Box::pin(async move { api::take_over_screen(&id).await }));
                                }
                            },
                            "Take over"
                        }
                    }
                    if screen.kind == ScreenKind::Browser {
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            disabled: busy() || screen.state == ScreenState::Starting,
                            title: if screen.mode == ScreenMode::Background { "Restart this browser in a window you can see; its pages reopen" } else { "Restart this browser without a window; its pages reopen" },
                            onclick: {
                                let id = id.clone();
                                let next = if screen.mode == ScreenMode::Background { ScreenMode::Visible } else { ScreenMode::Background };
                                move |_| {
                                    let id = id.clone();
                                    run(Box::pin(async move { api::set_screen_mode(&id, next).await }));
                                }
                            },
                            if screen.mode == ScreenMode::Background { "Show window" } else { "Back to background" }
                        }
                    }
                    if let Some(job) = screen.job.clone() {
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            onclick: move |_| on_show_job.call(job.clone()),
                            "Job"
                        }
                    }
                    button {
                        class: if armed() { "btn btn-quiet btn-compact is-danger-label" } else { "btn btn-quiet btn-compact" },
                        r#type: "button",
                        disabled: busy(),
                        title: if screen.job.is_some() { "Close the screen; the job's agent loses it" } else { "Close the screen" },
                        onclick: {
                            let id = id.clone();
                            move |_| {
                                if !armed() {
                                    armed.set(true);
                                    return;
                                }
                                armed.set(false);
                                let id = id.clone();
                                run(Box::pin(async move { api::close_screen(&id).await }));
                            }
                        },
                        if armed() { "Close?" } else { "Close" }
                    }
                }
            }
        }
    }
}

/// Wheel clicks from a wheel event's pixels: at least one click either way.
fn wheel_clicks(delta: f64) -> f64 {
    if delta.abs() < 1.0 {
        return 0.0;
    }
    let clicks = (delta / 100.0).round().clamp(-10.0, 10.0);
    if clicks == 0.0 {
        delta.signum()
    } else {
        clicks
    }
}

/// Where a mouse event falls in the picture, and the click count.
fn point_of(event: &MouseEvent, size: (f64, f64)) -> Option<(f64, f64, u8)> {
    let web = event.try_as_web_event()?;
    let (x, y) = element_point(
        web.as_ref(),
        web.client_x().into(),
        web.client_y().into(),
        size,
    )?;
    let count = u8::try_from(web.detail().clamp(1, 3)).unwrap_or(1);
    Some((x, y, count))
}

fn element_point(event: &web_sys::Event, x: f64, y: f64, size: (f64, f64)) -> Option<(f64, f64)> {
    let target = event
        .current_target()?
        .dyn_into::<web_sys::Element>()
        .ok()?;
    let rect = target.get_bounding_client_rect();
    picture_point(
        x,
        y,
        rect.left(),
        rect.top(),
        rect.width(),
        rect.height(),
        size.0,
        size.1,
    )
}
