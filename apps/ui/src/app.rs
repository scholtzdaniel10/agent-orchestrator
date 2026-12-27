//! Top-level layout. The element tree matches `App.tsx` so `main.css` applies.

use dioxus::prelude::dioxus_elements::InteractionLocation;
use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use legate_core::{
    JobRecord, JobStatus, LeadStatus, PlanProblem, ProjectInfo, ProviderId, TerminalInfo,
    TerminalProvider, TerminalStatus, UsageShows, plan_of,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::spawn_local;

use crate::api;
use crate::components::SearchDialog;
use crate::components::wreath::Wreath;
use crate::components::{
    ChangesTab, CrabdForehead, CrabdLegs, CrabdShape, ErrorBoundary, FilesPanel, FlowView,
    GoalsPanel, HistoryPanel, JobsPanel, LeadChat, MenuEntry, NewTaskDialog, PlaceSwitch,
    ProjectBar, ProofsPanel, Routines, ScreensPanel, SettingsPage, SetupScreen, SidebarMenu,
    SourceControlPanel, Star, TabIcon, TerminalWindow, UsageMeter, WindowBar, WindowControls,
    Workers, drag_window,
};
use crate::logic::agent_deck;
use crate::logic::flow_events::FlowEvent;
use crate::logic::inbox::{self, Target};
use crate::logic::layout::{
    self, DockId, DrawerTab, LayoutFlags, LayoutShortcut, LayoutState, PaneLayoutId, PaneSizes,
    SizeKey, Viewport,
};
use crate::logic::layout_presets::{self, LayoutPreset};
use crate::logic::lead_pick::LeadPick;
use crate::logic::setup_seen::{self, SeenStorage};
use crate::logic::theme::{self, ThemeId, ThemeRoot, ThemeStorage, ThemeTarget, WindowSpacing};
use crate::logic::update_check;
use crate::logic::usage_format::{has_usage_reading, usage_figure};
use crate::state::{self, Store};
use crate::xterm;

const MAIN_CSS: manganis::Asset = manganis::asset!("/assets/main.css");
const XTERM_CSS: manganis::Asset = manganis::asset!("/assets/vendor/xterm.css");
const XTERM_JS: manganis::Asset = manganis::asset!("/assets/vendor/legate-xterm.js");
const FIELD_JS: manganis::Asset = manganis::asset!("/assets/field.js");

#[component]
pub fn App() -> Element {
    let mut store = state::provide_store();
    let layout = use_signal(|| layout::load_layout(&WebStore));
    let mut theme = use_signal(|| theme::load_theme(&WebStore));
    let mut windows = use_signal(|| theme::load_window_spacing(&WebStore));
    let mut started = use_signal(|| false);
    let mut applied = use_signal(|| false);
    let mut settings_open = use_signal(|| false);
    let mut task_open = use_signal(|| false);
    let mut search_open = use_signal(|| false);
    // A rail icon being dragged to a dock, and whether the click that ends a drag is swallowed.
    let mut rail_drag = use_signal(|| None::<RailDrag>);
    let mut rail_dragged = use_signal(|| false);
    let mut rail_more = use_signal(|| {
        layout::LayoutStore::get_item(&WebStore, RAIL_MORE_KEY)
            .ok()
            .flatten()
            .as_deref()
            == Some("1")
    });
    // Setup starts with the introduction on a first run and when opened from Settings.
    let mut setup_intro = use_signal(|| !setup_seen::setup_seen(Some(&WebStore)));
    // A panel's Move menu: which panel, and where to draw the menu.
    let mut move_menu = use_signal(|| None::<(DrawerTab, f64, f64)>);
    // CLI updates the last check found, for the badge on Settings.
    let updates_newer = use_signal(|| saved_update_check().newer);
    let mut initial_ids = use_signal(|| None::<Vec<String>>);
    // Worked out once per change, and equal results redraw nothing: agents print all the time.
    let deck = use_memo(move || {
        let chat: Vec<String> = store
            .messages
            .read()
            .iter()
            .map(|message| message.id.clone())
            .collect();
        agent_deck::deck(&store.jobs.read(), &chat, &store.deck_memory.read())
    });
    if !applied() {
        applied.set(true);
        let saved = layout.read().clone();
        store.sidebar_width.set(saved.sizes.sidebar);
        store.drawer_width.set(saved.sizes.drawer);
        store.sidebar_shown.set(saved.sidebar_shown);
        store.drawer_open.set(saved.drawer_open);
        store.drawer_tab.set(saved.drawer_tab.as_str().to_string());
        store
            .pane_layout
            .set(saved.pane_layout.as_str().to_string());
        let id = theme();
        theme::apply_theme(id, &mut WebStore, &mut WebRoot, &mut WebTarget);
        theme::apply_window_spacing(windows(), &mut WebStore, &mut WebRoot);
        store
            .setup_open
            .set(!setup_seen::setup_seen(Some(&WebStore)));
    }
    use_effect(move || {
        if started() {
            return;
        }
        started.set(true);
        mount_assets();
        xterm::install_assets();
        state::boot(store);
        install_keys(store, layout, settings_open, task_open, search_open);
        if query("terminal").is_none() && query("panel").is_none() {
            start_update_check(updates_newer);
        }
    });

    let owns_workspace = query("terminal").is_none() && query("panel").is_none();
    use_effect(move || {
        if *store.project_switching.read() {
            search_open.set(false);
        }
    });
    use_effect(move || {
        if !owns_workspace || !*store.booted.read() || *store.project_switching.read() {
            return;
        }
        let project = store.project.read().clone();
        if let Some(project) = project {
            let saved = crate::logic::project_workspace::ProjectWorkspace {
                layout: layout.read().clone(),
                selected: store.selected.read().clone(),
                primary: store.primary.read().clone(),
                terminal: store.active_terminal.read().clone(),
            };
            crate::logic::project_workspace::write(&project.path, "workspace", &saved);
        }
    });

    let terminal = query("terminal");
    let panel = query("panel").filter(|value| layout::is_drawer_tab(value));
    if *store.booted.read() && initial_ids.read().is_none() {
        let ids = store
            .terminals
            .read()
            .iter()
            .map(|item| item.id.clone())
            .collect();
        initial_ids.set(Some(ids));
        let project = store.project.read().clone();
        if let Some(project) = project.filter(|_| owns_workspace)
            && let Some(saved) = crate::logic::project_workspace::read::<
                crate::logic::project_workspace::ProjectWorkspace,
            >(&project.path, "workspace")
        {
            write_layout(layout, store, saved.layout);
            store.selected.set(saved.selected);
            store.primary.set(saved.primary);
            store.active_terminal.set(saved.terminal);
        }
    }
    prune_selection(store);

    let projects = store.projects.read().clone();
    let project = store.project.read().clone();
    let terminals = store.terminals.read().clone();
    let changes = store.changes.read().clone();
    let jobs = store.jobs.read().clone();
    let plans = store.plans.read().clone();
    let chats = store.chats.read().clone();
    let messages = store.messages.read().clone();
    let deck = deck();
    let visible_terminals: Vec<TerminalInfo> = terminals
        .iter()
        .filter(|info| !(info.provider == TerminalProvider::Shell && info.change.is_none()))
        .cloned()
        .collect();
    let stage_empty = visible_terminals.is_empty() && deck.panes.is_empty();
    let mut frame = layout.read().clone();
    let docks = docks_of(&frame);
    let inspector_tab = active_in(&frame, &docks, DockId::Right).unwrap_or(frame.drawer_tab);
    let pick = *store.lead_pick.read();
    let first_ask = pick.asks(stage_empty);
    let asking = first_ask || (*store.lead_repick.read() && stage_empty);
    // Until a Lead is picked the window is the projects and the map, unless the person opens
    // the panel themselves.
    if owns_workspace
        && inspector_tab == DrawerTab::Lead
        && (first_ask || pick == LeadPick::Loading)
        && !*store.lead_opened.read()
    {
        frame.drawer_open = false;
    } else if *store.booted.read()
        && frame.drawer_open
        && inspector_tab == DrawerTab::Lead
        && !*store.lead_opened.peek()
    {
        // It has been on screen, so closing the last terminal must not take the chat away.
        store.lead_opened.set(true);
    }
    let flags = LayoutFlags {
        sidebar_shown: frame.sidebar_shown,
        drawer_open: frame.drawer_open,
    };
    let view = viewport();
    let mut displayed = layout::clamp_sizes(frame.sizes, view, flags);
    let overlay = layout::drawer_overlays(displayed, view, flags);
    let lead_side = flags.drawer_open && inspector_tab == DrawerTab::Lead && !overlay;
    if lead_side {
        let split = !stage_empty || store.open_file.read().is_some();
        displayed.drawer = layout::lead_width(frame.lead_width, split, displayed, view, flags);
    }
    let folder = project
        .as_ref()
        .map(|item| folder_name(&item.path))
        .unwrap_or_default();
    let branch = project.as_ref().and_then(|item| item.branch.clone());
    let claude = plan_ready(&plans, ProviderId::Claude);
    let cursor = plan_ready(&plans, ProviderId::Cursor);
    let codex = plan_ready(&plans, ProviderId::Codex);
    let running = jobs
        .iter()
        .filter(|job| job.status == JobStatus::Running)
        .count();
    let queued = jobs
        .iter()
        .filter(|job| job.status == JobStatus::Queued)
        .count();
    let lead_busy = messages
        .iter()
        .any(|message| message.status == LeadStatus::Streaming);
    let shows = store.prefs.read().usage_shows;
    let now = *store.now.read();
    let inbox = inbox_items(store);
    let inbox_keys: Vec<String> = inbox.iter().map(|item| item.key.clone()).collect();
    use_effect(use_reactive((&inbox_keys,), move |(keys,)| {
        let mut since = store.inbox_since;
        let next = inbox::stamp(&since.peek(), &keys, js_sys::Date::now() as i64);
        if *since.peek() != next {
            since.set(next);
        }
    }));
    let inbox_title =
        std::iter::once("Ctrl+Shift+Space goes to the one waiting longest".to_string())
            .chain(inbox.iter().map(|item| format!("\u{2022} {}", item.label)))
            .collect::<Vec<_>>()
            .join("\n");
    let inbox_word = if inbox.len() == 1 {
        "needs you"
    } else {
        "need you"
    };
    let setup_open = *store.setup_open.read();
    let current_preset = layout_presets::preset_of(&layout.read());
    let drop_over = rail_drag().filter(|drag| drag.moved).map(|drag| drag.over);
    let switching_project = *store.project_switching.read();
    let pane = PaneLayoutId::parse(&store.pane_layout.read()).unwrap_or(frame.pane_layout);
    let app_class = app_class(flags, overlay && flags.drawer_open);
    let crab = theme() == ThemeId::Crabd && crate::api::in_desktop();
    // The crab blinks while anything works: a job, the lead, or an agent in a terminal.
    let agents_working = terminals.iter().any(|info| {
        info.provider != TerminalProvider::Shell && info.status == TerminalStatus::Running
    });
    let app_style = format!(
        "--layout-sidebar: {}px; --layout-drawer: {}px;",
        if flags.sidebar_shown {
            displayed.sidebar
        } else {
            0
        },
        if flags.drawer_open {
            displayed.drawer
        } else {
            0
        }
    );

    if let Some(id) = terminal {
        return rsx! { TerminalWindow { id: id } };
    }
    if let Some(tab) = panel.clone() {
        let state = frame.clone();
        return rsx! {
            div { class: "app is-solo", style: "{app_style}",
                WindowBar { title: format!("{} · Legate", DrawerTab::parse(&tab).map(|item| item.label()).unwrap_or("Panel")) }
                section { class: "solo-panel", aria_label: "{DrawerTab::parse(&tab).map(|item| item.label()).unwrap_or(\"Panel\")}",
                    div { class: "drawer-page",
                        ErrorBoundary { class_name: None,
                            TabBody { tab: tab.clone(), frame: state, solo: true }
                        }
                    }
                }
            }
        };
    }

    let sidebar_max = layout::max_size(SizeKey::Sidebar, displayed, view, flags);
    let drawer_max = if lead_side {
        layout::max_lead_width(displayed, view, flags)
    } else {
        layout::max_size(SizeKey::Drawer, displayed, view, flags)
    };

    let screens_waiting = crate::logic::screens::waiting_for_person(&store.screens.read());
    let screens_open = crate::logic::screens::open_count(&store.screens.read());
    let goals_waiting = store.goals_waiting.read().len();
    let on_show = |tab: DrawerTab| {
        let dock = layout::dock_of(&docks, tab);
        let visible = match dock {
            DockId::Right => frame.drawer_open,
            DockId::Left => frame.sidebar_shown,
            DockId::Top | DockId::Bottom => true,
        };
        visible && active_in(&frame, &docks, dock) == Some(tab)
    };
    // A panel under More still shows while it is open or has something for you.
    let extra_tabs: Vec<DrawerTab> = DrawerTab::ALL
        .into_iter()
        .filter(|tab| !tab.is_main())
        .filter(|tab| {
            rail_more()
                || on_show(*tab)
                || (*tab == DrawerTab::Screens && screens_open > 0)
                || (*tab == DrawerTab::Goals && goals_waiting > 0)
        })
        .collect();
    let rail_item = |tab: DrawerTab| {
        let selected = on_show(tab);
        rsx! {
            button {
                    key: "{tab.as_str()}",
                class: if selected { "command-destination is-active" } else { "command-destination" },
                r#type: "button",
                aria_pressed: "{selected}",
                title: "{tab.label()}",
                onclick: move |_| {
                    // A drag to a dock ends in a click on the icon; it is not an "open".
                    if *rail_dragged.peek() {
                        rail_dragged.set(false);
                        return;
                    }
                    open_tab(layout, store, tab);
                },
                onpointerdown: move |event| {
                    let Some(pointer) = event.try_as_web_event() else { return; };
                    // Crabd's panels are its arms: they stay where they are.
                    if crab || !pointer.is_primary() || pointer.button() != 0 {
                        return;
                    }
                    let Some(target) = pointer.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok()) else { return; };
                    let id = pointer.pointer_id();
                    if target.set_pointer_capture(id).is_err() {
                        return;
                    }
                    let point = event.client_coordinates();
                    rail_drag.set(Some(RailDrag { tab, pointer: id, x: point.x, y: point.y, moved: false, over: None }));
                },
                onpointermove: move |event| {
                    let Some(mut drag) = *rail_drag.peek() else { return; };
                    if event.pointer_id() != drag.pointer {
                        return;
                    }
                    let point = event.client_coordinates();
                    if !drag.moved && (point.x - drag.x).hypot(point.y - drag.y) < RAIL_DRAG_START {
                        return;
                    }
                    drag.moved = true;
                    drag.over = drop_zone_at(point.x, point.y);
                    if *rail_drag.peek() != Some(drag) {
                        rail_drag.set(Some(drag));
                    }
                },
                onpointerup: move |event| {
                    let Some(drag) = *rail_drag.peek() else { return; };
                    if event.pointer_id() != drag.pointer {
                        return;
                    }
                    rail_drag.set(None);
                    if drag.moved {
                        rail_dragged.set(true);
                        if let Some(dock) = drag.over {
                            move_panel(layout, store, drag.tab, dock);
                        }
                    }
                },
                onpointercancel: move |_| rail_drag.set(None),
                TabIcon { tab: tab }
                span { "{tab.label()}" }
                if tab == DrawerTab::Jobs && running + queued > 0 {
                    span { class: "command-count", "{running + queued}" }
                }
                if tab == DrawerTab::Screens && screens_waiting > 0 {
                    span { class: "command-count is-asking", aria_label: "An agent is waiting for you", "!" }
                } else if tab == DrawerTab::Screens && screens_open > 0 {
                    span { class: "command-count", "{screens_open}" }
                }
                if tab == DrawerTab::Goals && goals_waiting > 0 {
                    span { class: "command-count", "{goals_waiting}" }
                }
                if tab == DrawerTab::Lead && lead_busy {
                    span { class: "command-busy", aria_label: "Lead is working" }
                }
                if tab == DrawerTab::Changes && !changes.is_empty() {
                    span { class: "command-count", "{changes.len()}" }
                }
            }
        }
    };

    rsx! {
        div { class: "{app_class} roman-workspace", style: "{app_style}",
            header { class: "app-header", onmousedown: move |event| drag_window(&event),
                div { class: "app-brand",
                    span { class: "app-mark roman-standard", aria_hidden: "true",
                        Wreath { size: 30 }
                    }
                    div { class: "app-name", "Legate" }
                    if !folder.is_empty() {
                        div { class: "app-context",
                            span { class: "app-context-project", "{folder}" }
                            if project.as_ref().is_some_and(|item| item.is_repo) {
                                PlaceSwitch {
                                    branch: branch.clone(),
                                    changes: changes.clone(),
                                    primary: store.primary.read().clone(),
                                    on_pick: Callback::new(move |id: Option<String>| select_worktree(store, id, "only")),
                                }
                            }
                        }
                    }
                }
                if !setup_open {
                    div { class: "app-header-tools",
                        if !inbox.is_empty() {
                            button {
                                class: "btn btn-quiet btn-compact command-inbox",
                                r#type: "button",
                                title: "{inbox_title}",
                                onclick: move |_| jump_inbox(layout, store),
                                span { class: "command-count is-asking", "{inbox.len()}" }
                                span { "{inbox_word}" }
                            }
                        }
                        span { class: "command-status", "{running} active" }
                        details { class: "workspace-layout-menu",
                            summary { "Layout" }
                            div { class: "workspace-layout-controls",
                                div { class: "layout-presets", role: "group", aria_label: "Layouts",
                                    for preset in LayoutPreset::ALL {
                                        {
                                            let selected = current_preset == Some(preset);
                                            rsx! {
                                                button {
                                                    key: "{preset.as_str()}",
                                                    class: if selected { "layout-preset is-selected" } else { "layout-preset" },
                                                    r#type: "button",
                                                    aria_pressed: "{selected}",
                                                    onclick: move |event| {
                                                        close_menu_of(&event);
                                                        let next = layout_presets::apply_preset(&layout.read(), preset);
                                                        write_layout(layout, store, next);
                                                    },
                                                    span { class: "layout-thumb layout-thumb-{preset.as_str()}", aria_hidden: "true",
                                                        span { class: "thumb-projects" }
                                                        span { class: "thumb-terminals" }
                                                        span { class: "thumb-panel" }
                                                    }
                                                    span { class: "layout-preset-label", "{preset.label()}" }
                                                    span { class: "layout-preset-hint", "{preset.hint()}" }
                                                }
                                            }
                                        }
                                    }
                                }
                                p { class: "hint", "To move one panel, drag its icon from the rail to an edge, or use Move in its header. This project remembers your layout." }
                            }
                        }
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            title: "New window",
                            onclick: move |_| { spawn(async move { let _ = api::new_window().await; }); },
                            "New window"
                        }
                        button {
                            class: "btn btn-primary command-new-task",
                            r#type: "button",
                            onclick: move |_| task_open.set(true),
                            "New task"
                        }
                    }
                }
                WindowControls {}
            }
            if crab {
                CrabdForehead { busy: running > 0 || lead_busy || agents_working }
            }
            div { class: "app-body",
                nav { class: "command-rail", aria_label: "Workspace tools",
                    div { class: "command-rail-scroll",
                        for tab in DrawerTab::MAIN {
                            {rail_item(tab)}
                        }
                        button {
                            class: "command-destination command-more",
                            r#type: "button",
                            aria_expanded: "{rail_more}",
                            title: if rail_more() { "Show fewer panels" } else { "Show every panel" },
                            onclick: move |_| {
                                let open = !rail_more();
                                rail_more.set(open);
                                let _ = layout::LayoutStore::set_item(&mut WebStore, RAIL_MORE_KEY, if open { "1" } else { "0" });
                            },
                            svg { class: "tab-icon", view_box: "0 0 16 16", fill: "currentColor", "aria-hidden": "true",
                                circle { cx: "3.5", cy: "8", r: "1.3" }
                                circle { cx: "8", cy: "8", r: "1.3" }
                                circle { cx: "12.5", cy: "8", r: "1.3" }
                            }
                            span { if rail_more() { "Less" } else { "More" } }
                        }
                        for tab in extra_tabs {
                            {rail_item(tab)}
                        }
                    }
                    button {
                        class: "command-destination command-settings",
                        r#type: "button",
                        title: if updates_newer() > 0 { format!("Settings (Ctrl+,): {} CLI update(s) in Updates", updates_newer()) } else { "Settings (Ctrl+,)".to_string() },
                        onclick: move |_| settings_open.set(true),
                        Star { size: 18.0 }
                        span { "Settings" }
                        if updates_newer() > 0 {
                            span { class: "command-count", aria_label: "{updates_newer()} updates", "{updates_newer()}" }
                        }
                    }
                }
                if frame.sidebar_shown {
                    div { class: "sidebar-slot",
                        ErrorBoundary { class_name: Some("sidebar-main".into()),
                            ProjectBar {
                                projects: projects.clone(),
                                chats: chats.clone(),
                                busy: running > 0 || queued > 0,
                                lead_busy: lead_busy,
                                now: now,
                                error: store.error.read().clone(),
                                github_available: *store.github_available.read(),
                                changes: changes.clone(),
                                jobs: jobs.clone(),
                                terminals: terminals.clone(),
                                selected_worktrees: store.selected.read().clone(),
                                claude_available: claude,
                                codex_available: codex,
                                cursor_available: cursor,
                                activity: store.activity.read().clone(),
                                goals_needing_you: store.goals_waiting.read().len() as i64,
                                on_add: Callback::new(move |_| choose_project(store, layout)),
                                on_github_clone: Callback::new(move |_| refresh_projects(store, layout)),
                                on_switch: Callback::new(move |(path, worktree): (String, Option<String>)| switch_project(store, layout, path, worktree)),
                                on_remove: Callback::new(move |path: String| remove_project(store, layout, path)),
                                on_open_chat: Callback::new(move |id: String| open_chat(store, layout, id, None)),
                                on_new_chat: Callback::new(move |_| reset_chat(store, layout)),
                                on_rename_chat: Callback::new(move |(id, title): (String, String)| rename_chat(id, title)),
                                on_remove_chat: Callback::new(move |id: String| remove_chat(store, id)),
                                on_open_chat_in_app: Callback::new(move |id: String| open_chat_in_app(store, id)),
                                on_open_chat_in_terminal: Callback::new(move |id: String| open_chat_in_terminal(store, id)),
                                on_select_worktree: Callback::new(move |(id, mode): (Option<String>, String)| select_worktree(store, id, &mode)),
                                on_select_all_worktrees: Callback::new(move |_| select_all(store)),
                                on_create_worktree: Callback::new(move |(name, count, start, prompt): (Option<String>, i64, Option<ProviderId>, Option<String>)| {
                                    create_worktrees(store, name, count, start, prompt);
                                }),
                                on_rename_worktree: Callback::new(move |(id, name): (String, String)| {
                                    spawn(async move { let _ = api::rename_worktree(&id, &name).await; });
                                }),
                                on_discard_worktree: Callback::new(move |id: String| {
                                    spawn(async move { let _ = api::discard_change(&id).await; });
                                }),
                                on_open_in_worktree: Callback::new(move |(provider, worktree): (ProviderId, Option<String>)| {
                                    open_terminal(store, provider.as_str().into(), worktree, None);
                                }),
                                on_reveal: Callback::new(move |worktree: Option<String>| {
                                    spawn(async move { let _ = api::reveal_folder(worktree.as_deref()).await; });
                                }),
                                on_reveal_project: Callback::new(move |path: String| {
                                    spawn(async move { let _ = api::reveal_project(&path).await; });
                                }),
                                on_new_task: Callback::new(move |_| task_open.set(true)),
                                on_open_goals: Callback::new(move |_| open_tab(layout, store, DrawerTab::Goals)),
                                on_search_history: Callback::new(move |_| search_open.set(true)),
                                on_open_automations: Callback::new(move |_| {
                                    open_tab(layout, store, DrawerTab::Goals);
                                    spawn(async move {
                                        gloo_timers::future::TimeoutFuture::new(50).await;
                                        if let Some(node) = document().and_then(|doc| doc.query_selector(".goal-triggers").ok().flatten()) {
                                            node.scroll_into_view();
                                        }
                                    });
                                }),
                                on_open_setup: Callback::new(move |_| store.setup_open.set(true)),
                            }
                        }
                        SideDock { dock: DockId::Left, on_move: Callback::new(move |at: (DrawerTab, f64, f64)| move_menu.set(Some(at))), frame: frame.clone(), docks: docks.clone(), jobs_badge: (running + queued) as i64, change_badge: changes.len() as i64, lead_busy: lead_busy, popped: store.popped_panels.read().clone(), on_open: Callback::new(move |tab: DrawerTab| open_tab(layout, store, tab)), on_resize: Callback::new(move |value: i64| resize_dock(layout, store, DockId::Left, value)), on_reset: Callback::new(move |_| reset_dock(layout, store, DockId::Left)) }
                    }
                    ResizeHandle {
                        class_name: "layout-handle layout-handle-sidebar".to_string(),
                        orientation: "vertical",
                        value: displayed.sidebar,
                        min: layout::MIN_SIDEBAR,
                        max: sidebar_max,
                        label: "Projects width".to_string(),
                        invert: false,
                        on_change: Callback::new(move |value: i64| resize_bar(layout, store, SizeKey::Sidebar, value)),
                        on_reset: Callback::new(move |_| reset_bar(layout, store, SizeKey::Sidebar)),
                    }
                }
                section { class: "workspace", aria_label: "Workspace", aria_busy: "{switching_project}",
                    if switching_project {
                        div { class: "project-transition", role: "status", "Switching project..." }
                    }
                    SideDock { dock: DockId::Top, on_move: Callback::new(move |at: (DrawerTab, f64, f64)| move_menu.set(Some(at))), frame: frame.clone(), docks: docks.clone(), jobs_badge: (running + queued) as i64, change_badge: changes.len() as i64, lead_busy: lead_busy, popped: store.popped_panels.read().clone(), on_open: Callback::new(move |tab: DrawerTab| open_tab(layout, store, tab)), on_resize: Callback::new(move |value: i64| resize_dock(layout, store, DockId::Top, value)), on_reset: Callback::new(move |_| reset_dock(layout, store, DockId::Top)) }
                    ErrorBoundary { class_name: Some("workspace-slot".into()),
                        Workers {
                            terminals: visible_terminals,
                            initial_terminal_ids: initial_ids.read().clone(),
                            changes: changes.clone(),
                            selected_worktree: store.primary.read().clone(),
                            selected_worktrees: store.selected.read().clone(),
                            place_terminal: store.place_terminal.read().clone(),
                            on_select_worktree: Callback::new(move |id: Option<String>| select_worktree(store, id, "only")),
                            project: project.as_ref().map(|item| item.path.clone()).unwrap_or_default(),
                            bus: store.bus.read().clone(),
                            pane_layout: pane,
                            layout_state: layout,
                            on_pane_sizes: Callback::new(move |(id, sizes): (PaneLayoutId, Option<PaneSizes>)| {
                                let mut layout = layout;
                                let mut next = layout.peek().clone();
                                if let Some(sizes) = sizes {
                                    next.pane_sizes.insert(id.as_str().into(), sizes);
                                } else {
                                    next.pane_sizes.remove(id.as_str());
                                }
                                layout::save_layout(&next, &mut WebStore);
                                layout.set(next);
                            }),
                            on_pane_layout: Callback::new(move |next: PaneLayoutId| {
                                let mut saved = layout.read().clone();
                                saved.pane_layout = next;
                                write_layout(layout, store, saved);
                            }),
                            on_terminal: Callback::new(move |info: TerminalInfo| remember_terminal(store, info)),
                            deck: deck.clone(),
                            asking: asking,
                            on_lead_picked: Callback::new(move |_| open_tab(layout, store, DrawerTab::Lead)),
                            inbox: inbox.len(),
                            on_inbox: Some(Callback::new(move |_| jump_inbox(layout, store))),
                        }
                    }
                    SideDock { dock: DockId::Bottom, on_move: Callback::new(move |at: (DrawerTab, f64, f64)| move_menu.set(Some(at))), frame: frame.clone(), docks: docks.clone(), jobs_badge: (running + queued) as i64, change_badge: changes.len() as i64, lead_busy: lead_busy, popped: store.popped_panels.read().clone(), on_open: Callback::new(move |tab: DrawerTab| open_tab(layout, store, tab)), on_resize: Callback::new(move |value: i64| resize_dock(layout, store, DockId::Bottom, value)), on_reset: Callback::new(move |_| reset_dock(layout, store, DockId::Bottom)) }
                }
                if frame.drawer_open {
                    ResizeHandle {
                        class_name: "layout-handle layout-handle-drawer".to_string(),
                        orientation: "vertical",
                        value: displayed.drawer,
                        min: layout::MIN_DRAWER,
                        max: drawer_max,
                        label: "Panel width".to_string(),
                        invert: true,
                        on_change: Callback::new(move |value: i64| {
                            if lead_side {
                                resize_lead(layout, store, Some(value));
                            } else {
                                resize_bar(layout, store, SizeKey::Drawer, value);
                            }
                        }),
                        on_reset: Callback::new(move |_| {
                            if lead_side {
                                resize_lead(layout, store, None);
                            } else {
                                reset_bar(layout, store, SizeKey::Drawer);
                            }
                        }),
                    }
                    aside { class: "drawer", aria_label: "Panel",
                        div { class: "inspector-heading",
                            div { class: "inspector-title",
                                TabIcon { tab: inspector_tab }
                                h2 { "{inspector_tab.label()}" }
                            }
                            div { class: "inspector-actions",
                                button {
                                    class: "btn btn-quiet btn-compact",
                                    r#type: "button",
                                    aria_label: "Move {inspector_tab.label()}",
                                    aria_haspopup: "menu",
                                    onclick: move |event| {
                                        let point = event.client_coordinates();
                                        move_menu.set(Some((inspector_tab, point.x, point.y)));
                                    },
                                    "Move"
                                }
                                button {
                                    class: "btn btn-quiet btn-compact",
                                    r#type: "button",
                                    aria_label: "Close inspector",
                                    onclick: move |_| {
                                        let mut next = layout.read().clone();
                                        next.drawer_open = false;
                                        write_layout(layout, store, next);
                                    },
                                    "Close"
                                }
                            }
                        }
                        Pages { dock: DockId::Right, frame: frame.clone(), docks: docks.clone() }
                    }
                }
                if let Some(over) = drop_over {
                    div { class: "dock-zone-layer", aria_hidden: "true",
                        for dock in [DockId::Left, DockId::Right, DockId::Top, DockId::Bottom] {
                            div {
                                key: "{dock_name(dock)}",
                                class: if over == Some(dock) { "dock-zone dock-zone-{dock_name(dock)} is-over" } else { "dock-zone dock-zone-{dock_name(dock)}" },
                                "data-dock": "{dock_name(dock)}",
                                span { "{dock_label(dock)}" }
                            }
                        }
                    }
                }
            }
            if let Some((tab, x, y)) = move_menu() {
                SidebarMenu {
                    label: format!("Move {}", tab.label()),
                    at: (x, y),
                    entries: move_entries(layout, store, &docks, tab, move_menu),
                    on_close: Callback::new(move |_| move_menu.set(None)),
                }
            }
            NewTaskDialog {
                open: task_open(),
                is_repo: project.as_ref().is_some_and(|item| item.is_repo),
                claude_available: claude,
                                codex_available: codex,
                cursor_available: cursor,
                on_close: Callback::new(move |_| task_open.set(false)),
                on_start_terminal: Callback::new(move |(text, provider, count): (String, ProviderId, i64)| {
                    create_worktrees(store, None, count, Some(provider), Some(text));
                    task_open.set(false);
                }),
                on_created: Callback::new(move |kind: String| {
                    task_open.set(false);
                    open_tab(layout, store, if kind == "goal" { DrawerTab::Goals } else { DrawerTab::Jobs });
                }),
            }
            if search_open() {
                SearchDialog {
                    initial_query: store.sidebar_filter.peek().clone(),
                    on_close: Callback::new(move |_| search_open.set(false)),
                    on_open: Callback::new(move |hit: legate_core::SearchHit| {
                        search_open.set(false);
                        open_search_hit(store, layout, hit);
                    }),
                }
            }
            footer { class: "status-bar",
                for plan in meter_plans(plans.as_deref().unwrap_or(&[])) {
                    {
                        let (text, bad) = plan_bar_label(&plan, now, shows);
                        let problem = plan.problem;
                        rsx! {
                            button {
                                key: "{plan.id.as_str()}",
                                class: if bad { "status-bar-item is-bad" } else { "status-bar-item" },
                                r#type: "button",
                                onclick: move |_| {
                                    if problem.is_some() {
                                        store.setup_open.set(true);
                                    } else {
                                        open_tab(layout, store, DrawerTab::Usage);
                                    }
                                },
                                "{text}"
                            }
                        }
                    }
                }
                button {
                    class: "status-bar-item",
                    r#type: "button",
                    onclick: move |_| open_tab(layout, store, DrawerTab::Jobs),
                    "{running} running"
                }
                button {
                    class: "status-bar-item",
                    r#type: "button",
                    onclick: move |_| open_tab(layout, store, DrawerTab::Jobs),
                    "{queued} queued"
                }
                button {
                    class: "status-bar-item status-bar-activity",
                    r#type: "button",
                    onclick: move |_| open_tab(layout, store, DrawerTab::Activity),
                    "No activity yet"
                }
            }
            if crab {
                CrabdLegs { plans: plans.clone().unwrap_or_default() }
            }
            CrabdShape { active: crab, busy: running > 0 || lead_busy || agents_working }
            if settings_open() && !setup_open {
                ErrorBoundary { class_name: Some("setup-slot".into()),
                    SettingsPage {
                        plans: plans.clone().unwrap_or_default(),
                        projects: projects,
                        theme: theme(),
                        tab_order_custom: !layout::is_default_tab_order(&frame.tab_order) || !docks.top.is_empty() || !docks.bottom.is_empty() || !docks.left.is_empty(),
                        on_theme: Callback::new(move |next: ThemeId| {
                            theme.set(next);
                            theme::apply_theme(next, &mut WebStore, &mut WebRoot, &mut WebTarget);
                        }),
                        windows: windows(),
                        remembered_themes: theme::remembered_themes(&WebStore),
                        on_windows: Callback::new(move |next: WindowSpacing| {
                            windows.set(next);
                            theme::apply_window_spacing(next, &mut WebStore, &mut WebRoot);
                        }),
                        on_remove_project: Callback::new(move |path: String| remove_project(store, layout, path)),
                        on_open_setup: Callback::new(move |_| {
                            settings_open.set(false);
                            setup_intro.set(true);
                            store.setup_open.set(true);
                        }),
                        on_lead_changed: Callback::new(move |_| store.settings_nonce.with_mut(|n| *n += 1)),
                        on_reset_tabs: Callback::new(move |_| {
                            let mut next = layout.read().clone();
                            next.tab_order = DrawerTab::ALL.to_vec();
                            next.dock_tabs.top.clear();
                            next.dock_tabs.bottom.clear();
                            next.dock_tabs.left.clear();
                            write_layout(layout, store, next);
                        }),
                        on_close: Callback::new(move |_| settings_open.set(false)),
                        on_updates_checked: Callback::new(move |count: usize| record_update_check(updates_newer, count)),
                    }
                }
            }
            if setup_open {
                ErrorBoundary { class_name: Some("setup-slot".into()),
                    SetupScreen {
                        bus: store.bus.read().clone(),
                        intro: setup_intro(),
                        project: project.as_ref().map(|item| folder_name(&item.path)),
                        project_error: store.error.read().clone(),
                        on_open_project: Callback::new(move |_| choose_project(store, layout)),
                        on_close: Callback::new(move |_| {
                            if setup_intro() {
                                open_tab(layout, store, DrawerTab::Lead);
                            }
                            setup_intro.set(false);
                            finish_setup(store);
                        }),
                        on_skip: Callback::new(move |_| {
                            setup_intro.set(false);
                            finish_setup(store);
                        }),
                    }
                }
            }
        }
    }
}

#[component]
fn SideDock(
    dock: DockId,
    frame: LayoutState,
    docks: layout::Docks,
    jobs_badge: i64,
    change_badge: i64,
    lead_busy: bool,
    popped: Vec<String>,
    on_open: Callback<DrawerTab>,
    on_resize: Callback<i64>,
    on_reset: Callback,
    on_move: Callback<(DrawerTab, f64, f64)>,
) -> Element {
    let tabs = tabs_of(&docks, dock);
    let active = active_in(&frame, &docks, dock);
    if tabs.is_empty() {
        return rsx! {};
    }
    let height = match dock {
        DockId::Top => frame.dock_sizes.top,
        DockId::Bottom => frame.dock_sizes.bottom,
        DockId::Left => frame.dock_sizes.left,
        DockId::Right => 0,
    };
    let invert = dock != DockId::Top;
    let handle = rsx! {
        ResizeHandle {
            class_name: format!("layout-handle layout-handle-dock layout-handle-{}", dock_name(dock)),
            orientation: "horizontal",
            value: height,
            min: layout::MIN_DOCK,
            max: layout::MAX_DOCK,
            label: format!("{} height", dock_label(dock)),
            invert: invert,
            on_change: on_resize,
            on_reset: on_reset,
        }
    };
    let body = rsx! {
        section { class: "dock dock-{dock_name(dock)}", aria_label: "{dock_label(dock)}", style: "height: {height}px;",
            TabBar { dock: dock, frame: frame.clone(), docks: docks.clone(), jobs_badge: jobs_badge, change_badge: change_badge, lead_busy: lead_busy, popped: popped.clone(), on_open: on_open }
            if let Some(tab) = active {
                button {
                    class: "btn btn-quiet btn-compact dock-move",
                    r#type: "button",
                    aria_label: "Move {tab.label()}",
                    aria_haspopup: "menu",
                    onclick: move |event| {
                        let point = event.client_coordinates();
                        on_move.call((tab, point.x, point.y));
                    },
                    "Move"
                }
            }
            Pages { dock: dock, frame: frame, docks: docks }
        }
    };
    if dock == DockId::Top {
        rsx! { {body} {handle} }
    } else {
        rsx! { {handle} {body} }
    }
}

#[component]
fn TabBar(
    dock: DockId,
    frame: LayoutState,
    docks: layout::Docks,
    jobs_badge: i64,
    change_badge: i64,
    lead_busy: bool,
    popped: Vec<String>,
    on_open: Callback<DrawerTab>,
) -> Element {
    let tabs = tabs_of(&docks, dock);
    let active = active_in(&frame, &docks, dock);
    let order = layout::tabs_in_order(&docks);
    rsx! {
        div { class: "drawer-tabs", role: "tablist", aria_label: "{dock_label(dock)}",
            for (index, tab) in tabs.iter().copied().enumerate() {
                {
                    let key_tabs = tabs.clone();
                    let selected = active == Some(tab);
                    let place = order.iter().position(|item| *item == tab);
                    let popped_out = popped.iter().any(|item| item == tab.as_str());
                    let mut class_name = String::from("tab");
                    if selected {
                        class_name.push_str(" is-selected");
                    }
                    if popped_out {
                        class_name.push_str(" is-popped");
                    }
                    rsx! {
                        button {
                            key: "{tab.as_str()}",
                            id: "drawer-tab-{tab.as_str()}",
                            class: "{class_name}",
                            r#type: "button",
                            role: "tab",
                            aria_selected: if selected { "true" } else { "false" },
                            aria_label: "{tab.label()}",
                            aria_keyshortcuts: if place.is_some_and(|place| place < 9) { format!("Control+{}", place.unwrap_or(0) + 1) } else { String::new() },
                            title: "Right-click is not required. Click to show this tab.",
                            tabindex: if selected { "0" } else { "-1" },
                            onclick: move |_| on_open.call(tab),
                            onkeydown: move |event| on_tab_key(&event, &key_tabs, index, on_open),
                            TabIcon { tab: tab }
                            span { class: "tab-label", "{tab.label()}" }
                            if tab == DrawerTab::Jobs && jobs_badge > 0 {
                                span { class: "tab-badge", "{jobs_badge}" }
                            }
                            if tab == DrawerTab::Changes && change_badge > 0 {
                                span { class: "tab-badge", "{change_badge}" }
                            }
                            if tab == DrawerTab::Lead && lead_busy {
                                span { class: "tab-dot", aria_hidden: "true" }
                            }
                            if popped_out {
                                span { class: "tab-popped", aria_label: "in its own window", "↗" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Pages(dock: DockId, frame: LayoutState, docks: layout::Docks) -> Element {
    let tabs = tabs_of(&docks, dock);
    let active = active_in(&frame, &docks, dock);
    rsx! {
        div { class: "drawer-body",
            if tabs.is_empty() {
                p { class: "dock-empty", "Drag a tab here." }
            }
            for tab in tabs {
                {
                    let shown = active == Some(tab);
                    let name = tab.as_str().to_string();
                    rsx! {
                        div { class: if shown { "drawer-page" } else { "drawer-page is-hidden" }, key: "{tab.as_str()}",
                            ErrorBoundary { class_name: None,
                                TabBody { tab: name, frame: frame.clone(), shown: shown }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TabBody(
    tab: String,
    frame: LayoutState,
    #[props(default = true)] shown: bool,
    #[props(default)] solo: bool,
) -> Element {
    let mut store = state::use_store();
    let mut source_visit = use_signal(|| (false, 0u64));
    let jobs = store.jobs.read().clone();
    let plans = store.plans.read().clone();
    let changes = store.changes.read().clone();
    let terminals = store.terminals.read().clone();
    let messages = store.messages.read().clone();
    let project = store.project.read().clone();
    let primary = store.primary.read().clone();
    let project_path = project
        .as_ref()
        .map(|item| item.path.as_str())
        .unwrap_or_default();
    let folder = project
        .as_ref()
        .map(|item| folder_name(&item.path))
        .unwrap_or_default();
    let files_label = match &primary {
        None => folder,
        Some(id) => changes
            .iter()
            .find(|change| &change.id == id)
            .and_then(|change| change.name.clone())
            .unwrap_or_else(|| id.clone()),
    };
    let claude = plan_ready(&plans, ProviderId::Claude);
    let cursor = plan_ready(&plans, ProviderId::Cursor);
    let codex = plan_ready(&plans, ProviderId::Codex);
    let done = jobs
        .iter()
        .filter(|job| job.status == JobStatus::Done)
        .count();
    let refresh = format!("{}:{done}", changes.len());
    let _ = frame;
    match tab.as_str() {
        "files" => rsx! {
            for project_path in [project_path] {
                FilesPanel { key: "{project_path}", r#where: primary.clone(), label: files_label.clone(), inline: solo }
            }
        },
        "source" => {
            let (was_shown, mut visits) = *source_visit.peek();
            if shown != was_shown {
                visits += u64::from(shown);
                source_visit.set((shown, visits));
            }
            if visits == 0 {
                return rsx! {};
            }
            let source_key = format!("{:?}:{primary:?}", project.as_ref().map(|item| &item.path));
            rsx! { SourceControlPanel { key: "{source_key}", r#where: primary, label: files_label, refresh_key: format!("{refresh}:{visits}") } }
        }
        "lead" => rsx! { LeadChat {
            messages: messages.clone(),
            jobs: jobs,
            plans: plans,
            settings_nonce: *store.settings_nonce.read(),
            on_reset: Callback::new(move |direct: Option<ProviderId>| {
                spawn(async move {
                    let _ = api::reset_lead(direct).await;
                    if let Ok(list) = api::list_lead_messages().await {
                        store.messages.set(list);
                    }
                    if let Ok(list) = api::list_lead_chats().await {
                        store.chats.set(list);
                    }
                });
            }),
            on_open_terminal: Callback::new(move |provider: ProviderId| {
                open_terminal(store, provider.as_str().into(), store.primary.read().clone(), None);
            }),
            on_show_job: Callback::new(move |id: String| reveal_job(store, id, solo)),
            on_run_plan: Callback::new(move |(id, jobs): (String, Vec<legate_core::ProposedJob>)| {
                spawn(async move {
                    let _ = api::run_lead_proposal(&id, Some(&jobs)).await;
                });
            }),
        } },
        "jobs" => rsx! { JobsPanel {
            jobs: jobs,
            plans: plans,
            changes: changes,
            is_repo: project.as_ref().is_some_and(|item| item.is_repo),
            selected_job_id: store.selected_job.read().clone(),
            show_job: store.show_job.read().clone(),
            on_select_job: Callback::new(move |id: Option<String>| match id {
                Some(id) => reveal_job(store, id, solo),
                None => store.selected_job.set(None),
            }),
            on_job: Callback::new(|_| {}),
            on_view_change: Callback::new(move |id: String| {
                if !can_select_primary(store, Some(&id)) {
                    return;
                }
                store.selected_change.set(Some(id.clone()));
                store.primary.set(Some(id));
                store.drawer_tab.set("changes".into());
            }),
            on_goal: Callback::new(move |_| store.drawer_tab.set("goals".into())),
        } },
        "changes" => rsx! { ChangesTab {
            changes: changes,
            jobs: jobs,
            selected_id: store.selected_change.read().clone().or(primary),
            claude_available: claude,
                                codex_available: codex,
            cursor_available: cursor,
            opening: *store.opening.read(),
            on_select: Callback::new(move |id: Option<String>| store.selected_change.set(id)),
            on_open_here: Callback::new(move |(provider, id): (ProviderId, String)| {
                open_terminal(store, provider.as_str().into(), Some(id), None);
            }),
        } },
        "screens" => rsx! { ScreensPanel {
            on_show_job: Callback::new(move |id: String| reveal_job(store, id, solo)),
        } },
        "routines" => rsx! { Routines {
            project: project.map(|item| item.path).unwrap_or_default(),
            on_run: Callback::new(move |job: JobRecord| {
                store.jobs.with_mut(|list| {
                    if let Some(slot) = list.iter_mut().find(|item| item.id == job.id) {
                        *slot = job.clone();
                    } else {
                        list.push(job.clone());
                    }
                });
                store.drawer_tab.set("jobs".into());
            }),
        } },
        "proofs" => rsx! { ProofsPanel {
            project: project.map(|item| item.path).unwrap_or_default(),
        } },
        "usage" => rsx! { UsageMeter {
            plans: plans,
            now: *store.now.read(),
            shows: store.prefs.read().usage_shows,
            on_open_setup: Callback::new(move |_| store.setup_open.set(true)),
        } },
        "activity" => rsx! { FlowView {
            jobs: jobs,
            plans: plans.unwrap_or_default(),
            lead: messages,
            terminals: terminals,
            changes: changes,
            events: Vec::<FlowEvent>::new(),
            now: *store.now.read(),
            starts: std::collections::HashMap::new(),
            flashes: std::collections::HashMap::new(),
            on_show_terminal: Callback::new(move |id: String| store.active_terminal.set(id)),
        } },
        "history" => {
            rsx! { HistoryPanel { r#where: primary, label: files_label, refresh_key: refresh } }
        }
        "goals" => rsx! { GoalsPanel {
            jobs: jobs,
            on_view_change: Callback::new(move |id: String| {
                if !can_select_primary(store, Some(&id)) {
                    return;
                }
                store.selected_change.set(Some(id.clone()));
                store.primary.set(Some(id));
                store.drawer_tab.set("changes".into());
            }),
            on_show_job: Callback::new(move |id: String| reveal_job(store, id, solo)),
        } },
        _ => rsx! { p { class: "hint", "{tab}" } },
    }
}

#[component]
pub(crate) fn ResizeHandle(
    class_name: String,
    #[props(default)] style: String,
    orientation: &'static str,
    value: i64,
    min: i64,
    max: i64,
    label: String,
    invert: bool,
    on_change: Callback<i64>,
    on_reset: Callback,
) -> Element {
    let mut drag = use_signal(|| None::<(i32, f64, i64)>);
    let vertical = orientation == "vertical";
    let finish_drag = move |event: PointerEvent| {
        if drag
            .peek()
            .is_some_and(|(id, _, _)| id == event.pointer_id())
        {
            drag.set(None);
            layout::request_layout_fit();
        }
    };
    let class_name = if drag.read().is_some() {
        format!("{class_name} is-dragging")
    } else {
        class_name
    };
    rsx! {
        button {
            class: "{class_name}",
            style: "{style}",
            r#type: "button",
            role: "separator",
            aria_label: "{label}",
            aria_orientation: "{orientation}",
            aria_valuenow: "{value}",
            aria_valuemin: "{min}",
            aria_valuemax: "{max}",
            tabindex: "0",
            onpointerdown: move |event| {
                let Some(pointer) = event.try_as_web_event() else { return; };
                if !pointer.is_primary() || pointer.button() != 0 || drag.peek().is_some() {
                    return;
                }
                let Some(target) = pointer.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok()) else { return; };
                let id = pointer.pointer_id();
                if target.set_pointer_capture(id).is_err() {
                    return;
                }
                let point = event.client_coordinates();
                drag.set(Some((id, if vertical { point.x } else { point.y }, value)));
            },
            onpointermove: move |event| {
                let Some((id, origin, start)) = *drag.peek() else { return; };
                if event.pointer_id() != id {
                    return;
                }
                let point = event.client_coordinates();
                let pos = if vertical { point.x } else { point.y };
                let delta = (pos - origin) as i64;
                let next = if invert { start - delta } else { start + delta };
                on_change.call(next.clamp(min, max));
            },
            onpointerup: finish_drag,
            onpointercancel: finish_drag,
            onlostpointercapture: finish_drag,
            ondoubleclick: move |_| {
                on_reset.call(());
                layout::request_layout_fit();
            },
            onkeydown: move |event| {
                if event.key().to_string() == "Enter" {
                    event.prevent_default();
                    on_reset.call(());
                    layout::request_layout_fit();
                    return;
                }
                let step = 16;
                let delta = if vertical {
                    if event.key().to_string() == "ArrowLeft" { -step } else if event.key().to_string() == "ArrowRight" { step } else { 0 }
                } else if event.key().to_string() == "ArrowUp" {
                    -step
                } else if event.key().to_string() == "ArrowDown" {
                    step
                } else {
                    0
                };
                if delta == 0 {
                    return;
                }
                event.prevent_default();
                let next = if invert { value - delta } else { value + delta };
                on_change.call(next.clamp(min, max));
            },
        }
    }
}

fn on_tab_key(
    event: &Event<KeyboardData>,
    tabs: &[DrawerTab],
    index: usize,
    on_open: Callback<DrawerTab>,
) {
    let next = if event.key().to_string() == "ArrowRight" {
        tabs.get(index + 1).copied()
    } else if event.key().to_string() == "ArrowLeft" {
        index
            .checked_sub(1)
            .and_then(|slot| tabs.get(slot).copied())
    } else {
        None
    };
    if let Some(tab) = next {
        event.prevent_default();
        on_open.call(tab);
    }
}

fn app_class(flags: LayoutFlags, overlay: bool) -> String {
    let mut names = vec!["app".to_string()];
    if !flags.sidebar_shown {
        names.push("is-hide-sidebar".into());
    }
    if !flags.drawer_open {
        names.push("is-hide-drawer".into());
    }
    if overlay {
        names.push("is-drawer-overlay".into());
    }
    names.join(" ")
}

fn docks_of(state: &LayoutState) -> layout::Docks {
    let mut seen = Vec::new();
    let take = |list: &[DrawerTab], seen: &mut Vec<DrawerTab>| {
        let mut out = Vec::new();
        for tab in list {
            if !seen.contains(tab) {
                seen.push(*tab);
                out.push(*tab);
            }
        }
        out
    };
    let top = take(&state.dock_tabs.top, &mut seen);
    let bottom = take(&state.dock_tabs.bottom, &mut seen);
    let left = take(&state.dock_tabs.left, &mut seen);
    let mut right = Vec::new();
    for tab in &state.tab_order {
        if !seen.contains(tab) {
            seen.push(*tab);
            right.push(*tab);
        }
    }
    for tab in DrawerTab::ALL {
        if !seen.contains(&tab) {
            right.push(tab);
        }
    }
    layout::Docks {
        right,
        top,
        bottom,
        left,
    }
}

fn tabs_of(docks: &layout::Docks, dock: DockId) -> Vec<DrawerTab> {
    match dock {
        DockId::Right => docks.right.clone(),
        DockId::Top => docks.top.clone(),
        DockId::Bottom => docks.bottom.clone(),
        DockId::Left => docks.left.clone(),
    }
}

fn active_in(state: &LayoutState, docks: &layout::Docks, dock: DockId) -> Option<DrawerTab> {
    let tabs = tabs_of(docks, dock);
    let preferred = match dock {
        DockId::Right => Some(state.drawer_tab),
        DockId::Top => state.dock_active.top,
        DockId::Bottom => state.dock_active.bottom,
        DockId::Left => state.dock_active.left,
    };
    preferred
        .filter(|tab| tabs.contains(tab))
        .or_else(|| tabs.first().copied())
}

fn dock_name(dock: DockId) -> &'static str {
    match dock {
        DockId::Right => "right",
        DockId::Top => "top",
        DockId::Bottom => "bottom",
        DockId::Left => "left",
    }
}

fn dock_label(dock: DockId) -> &'static str {
    match dock {
        DockId::Right => "Right panel",
        DockId::Top => "Above the terminals",
        DockId::Bottom => "Below the terminals",
        DockId::Left => "Under the projects",
    }
}

fn write_layout(mut layout: Signal<LayoutState>, mut store: Store, mut next: LayoutState) {
    let flags = LayoutFlags {
        sidebar_shown: next.sidebar_shown,
        drawer_open: next.drawer_open,
    };
    next.sizes = layout::clamp_sizes(next.sizes, viewport(), flags);
    store.sidebar_width.set(next.sizes.sidebar);
    store.drawer_width.set(next.sizes.drawer);
    store.sidebar_shown.set(next.sidebar_shown);
    store.drawer_open.set(next.drawer_open);
    store.drawer_tab.set(next.drawer_tab.as_str().to_string());
    store.pane_layout.set(next.pane_layout.as_str().to_string());
    let mut storage = WebStore;
    layout::save_layout(&next, &mut storage);
    layout.set(next);
}

fn open_tab(layout: Signal<LayoutState>, mut store: Store, tab: DrawerTab) {
    if tab == DrawerTab::Lead {
        store.lead_opened.set(true);
    }
    let current = layout.read().clone();
    let docks = docks_of(&current);
    let mut next = current;
    match layout::dock_of(&docks, tab) {
        DockId::Right => {
            next.drawer_tab = tab;
            next.drawer_open = true;
        }
        DockId::Top => next.dock_active.top = Some(tab),
        DockId::Bottom => next.dock_active.bottom = Some(tab),
        DockId::Left => next.dock_active.left = Some(tab),
    }
    write_layout(layout, store, next);
}

fn resize_bar(layout: Signal<LayoutState>, store: Store, key: SizeKey, value: i64) {
    let mut next = layout.read().clone();
    match key {
        SizeKey::Sidebar => next.sizes.sidebar = value,
        SizeKey::Drawer => next.sizes.drawer = value,
    }
    write_layout(layout, store, next);
}

/// Keeps the Lead panel at a width the person chose; `None` hands it back to Legate.
fn resize_lead(layout: Signal<LayoutState>, store: Store, width: Option<i64>) {
    let mut next = layout.read().clone();
    next.lead_width = width;
    write_layout(layout, store, next);
}

fn reset_bar(layout: Signal<LayoutState>, store: Store, key: SizeKey) {
    resize_bar(
        layout,
        store,
        key,
        match key {
            SizeKey::Sidebar => layout::DEFAULT_SIZES.sidebar,
            SizeKey::Drawer => layout::DEFAULT_SIZES.drawer,
        },
    );
}

fn resize_dock(layout: Signal<LayoutState>, store: Store, dock: DockId, value: i64) {
    let mut next = layout.read().clone();
    let value = value.clamp(layout::MIN_DOCK, layout::MAX_DOCK);
    match dock {
        DockId::Top => next.dock_sizes.top = value,
        DockId::Bottom => next.dock_sizes.bottom = value,
        DockId::Left => next.dock_sizes.left = value,
        DockId::Right => {}
    }
    write_layout(layout, store, next);
}

fn reset_dock(layout: Signal<LayoutState>, store: Store, dock: DockId) {
    let value = match dock {
        DockId::Top => layout::DEFAULT_DOCK_SIZES.top,
        DockId::Bottom => layout::DEFAULT_DOCK_SIZES.bottom,
        DockId::Left => layout::DEFAULT_DOCK_SIZES.left,
        DockId::Right => return,
    };
    resize_dock(layout, store, dock, value);
}

fn viewport() -> Viewport {
    let Some(window) = web_sys::window() else {
        return Viewport {
            width: 1174.0,
            height: 764.0,
        };
    };
    Viewport {
        width: window
            .inner_width()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(1280.0)
            - 106.0,
        height: window
            .inner_height()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(800.0)
            - 36.0,
    }
}

fn plan_ready(plans: &Option<Vec<legate_core::PlanStatus>>, id: ProviderId) -> bool {
    plans
        .as_ref()
        .is_some_and(|list| list.iter().any(|plan| plan.id == id && plan.available))
}

fn meter_plans(plans: &[legate_core::PlanStatus]) -> Vec<legate_core::PlanStatus> {
    plans
        .iter()
        .filter(|plan| plan_of(plan.id) == plan.id)
        .cloned()
        .collect()
}

pub(crate) fn plan_bar_label(
    plan: &legate_core::PlanStatus,
    now: i64,
    shows: UsageShows,
) -> (String, bool) {
    let name = plan.id.as_str();
    if plan.problem == Some(PlanProblem::Off) {
        return (format!("{name} off"), false);
    }
    if plan.problem == Some(PlanProblem::NotInstalled) {
        // The local model is optional, so a computer without one is not a problem.
        return (
            format!("{name} not installed"),
            plan.id != legate_core::ProviderId::Local,
        );
    }
    if plan.problem == Some(PlanProblem::SignedOut) || !plan.available {
        return (format!("{name} signed out"), true);
    }
    if plan.resting_until.is_some_and(|until| until > now) {
        return (format!("{name} resting"), false);
    }
    if plan.id == legate_core::ProviderId::Local {
        return (format!("{name} ready"), false);
    }
    if !has_usage_reading(plan) {
        return (format!("{name} usage unknown"), false);
    }
    let word = match shows {
        UsageShows::Left => "left",
        UsageShows::Used => "used",
    };
    (
        format!("{name} {}% {word}", usage_figure(plan.used, shows)),
        false,
    )
}

fn prune_selection(mut store: Store) {
    let changes = store.changes.read().clone();
    let mut selected = store.selected.read().clone();
    selected
        .retain(|id| id.is_none() || changes.iter().any(|change| id.as_ref() == Some(&change.id)));
    if selected.is_empty() {
        selected.push(None);
    }
    if selected != *store.selected.read() {
        store.selected.set(selected);
    }
    let primary = store.primary.read().clone();
    if primary
        .as_ref()
        .is_some_and(|id| changes.iter().all(|change| &change.id != id))
        && store.editor_dirty.read().is_none()
    {
        store.primary.set(None);
    }
}

/// Everything waiting on the person, for the header's inbox and Orbit's black hole.
fn inbox_items(store: Store) -> Vec<inbox::Waiting> {
    let unread = crate::components::unread_worktrees(store);
    inbox::waiting(
        &store.messages.read(),
        &store.goals_waiting.read(),
        &store.screens.read(),
        &unread,
    )
}

/// Goes to what has waited longest on the person.
fn jump_inbox(layout: Signal<LayoutState>, mut store: Store) {
    let items = inbox_items(store);
    let Some(item) = inbox::oldest(&items, &store.inbox_since.peek()).cloned() else {
        return;
    };
    match item.target {
        Target::Lead => open_tab(layout, store, DrawerTab::Lead),
        Target::Goals => open_tab(layout, store, DrawerTab::Goals),
        Target::Screen(id) => {
            store.focus_screen.set(Some(id));
            open_tab(layout, store, DrawerTab::Screens);
        }
        Target::Worktree(id) => {
            select_worktree(store, id.clone(), "only");
            if *store.primary.peek() != id {
                return;
            }
            // Bring up its terminal with the newest output.
            let activity = store.activity.peek().clone();
            let terminal = store
                .terminals
                .peek()
                .iter()
                .filter(|info| info.change == id)
                .max_by_key(|info| activity.get(&info.id).copied().unwrap_or(0))
                .map(|info| info.id.clone());
            if let Some(terminal) = terminal {
                store
                    .place_terminal
                    .set(Some((terminal, js_sys::Date::now() as i64)));
            }
        }
    }
}

fn can_select_primary(store: Store, id: Option<&str>) -> bool {
    !*store.project_switching.peek()
        && (store.primary.peek().as_deref() == id || state::confirm_discard_editor(store))
}

fn select_worktree(mut store: Store, id: Option<String>, mode: &str) {
    if !can_select_primary(store, id.as_deref()) {
        return;
    }
    let changes = store.changes.read().clone();
    let mut keys = vec![None];
    keys.extend(changes.into_iter().map(|change| Some(change.id)));
    let mut selected = store.selected.read().clone();
    match mode {
        "toggle" => {
            if selected.iter().any(|item| item == &id) {
                selected.retain(|item| item != &id);
                if selected.is_empty() {
                    selected.push(None);
                }
            } else {
                selected.push(id.clone());
            }
        }
        "range" => {
            let anchor = store.primary.read().clone();
            let start = keys.iter().position(|key| key == &anchor).unwrap_or(0);
            let end = keys.iter().position(|key| key == &id).unwrap_or(start);
            let (from, to) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            selected = keys[from..=to].to_vec();
        }
        _ => selected = vec![id.clone()],
    }
    store.primary.set(id);
    store.selected.set(selected);
}

fn select_all(mut store: Store) {
    if !can_select_primary(store, None) {
        return;
    }
    let changes = store.changes.read().clone();
    let mut keys = vec![None];
    keys.extend(changes.into_iter().map(|change| Some(change.id)));
    let selected = store.selected.read().clone();
    let all = keys
        .iter()
        .all(|key| selected.iter().any(|item| item == key));
    if all {
        store.selected.set(vec![None]);
    } else {
        store.selected.set(keys);
    }
    store.primary.set(None);
}

fn create_worktrees(
    mut store: Store,
    name: Option<String>,
    count: i64,
    start: Option<ProviderId>,
    prompt: Option<String>,
) {
    let count = count.clamp(1, 6);
    spawn(async move {
        let mut made = Vec::new();
        for index in 1..=count {
            let named = match &name {
                Some(base) if count > 1 => Some(format!("{base} {index}")),
                other => other.clone(),
            };
            match api::create_worktree(named.as_deref()).await {
                Ok(change) => {
                    let id = change.id.clone();
                    store.changes.with_mut(|list| list.push(change));
                    if let Some(provider) = start {
                        let _ = open_terminal_now(
                            store,
                            provider.as_str(),
                            Some(&id),
                            prompt.as_deref(),
                        )
                        .await;
                    }
                    made.push(Some(id));
                }
                Err(text) => {
                    store.error.set(Some(text));
                    break;
                }
            }
        }
        if let Some(primary) = made.first().cloned().flatten()
            && can_select_primary(store, Some(&primary))
        {
            store.primary.set(Some(primary));
            store.selected.set(made);
        }
    });
}

async fn open_terminal_now(
    mut store: Store,
    provider: &str,
    worktree: Option<&str>,
    prompt: Option<&str>,
) -> Result<(), String> {
    match api::open_terminal(provider, 100.0, 30.0, worktree, prompt).await {
        Ok(info) => {
            remember_terminal(store, info);
            Ok(())
        }
        Err(text) => {
            store.error.set(Some(text.clone()));
            Err(text)
        }
    }
}

fn remember_terminal(mut store: Store, info: TerminalInfo) {
    let id = info.id.clone();
    store.terminals.with_mut(|list| {
        if let Some(slot) = list.iter_mut().find(|item| item.id == info.id) {
            *slot = info;
        } else {
            list.push(info);
        }
    });
    store.active_terminal.set(id);
    store.error.set(None);
}

fn begin_project_switch(mut store: Store, layout: Signal<LayoutState>) -> u64 {
    if let Some(project) = store.project.read().as_ref() {
        let saved = crate::logic::project_workspace::ProjectWorkspace {
            layout: layout.read().clone(),
            selected: store.selected.read().clone(),
            primary: store.primary.read().clone(),
            terminal: store.active_terminal.read().clone(),
        };
        crate::logic::project_workspace::write(&project.path, "workspace", &saved);
    }
    let generation = (store.project_request)().wrapping_add(1);
    store.project_request.set(generation);
    store.project_switching.set(true);
    store.lead_search_target.set(None);
    generation
}

fn choose_project(mut store: Store, layout: Signal<LayoutState>) {
    if *store.project_switching.peek() || !state::confirm_discard_editor(store) {
        return;
    }
    let generation = begin_project_switch(store, layout);
    spawn(async move {
        let result = api::choose_project().await;
        if (store.project_request)() != generation {
            return;
        }
        match result {
            Ok(Some(info)) => adopt(store, layout, info).await,
            Ok(None) => store.project_switching.set(false),
            Err(text) => {
                store.error.set(Some(text));
                store.project_switching.set(false);
            }
        }
    });
}

fn switch_project(
    mut store: Store,
    layout: Signal<LayoutState>,
    path: String,
    worktree: Option<String>,
) {
    if *store.project_switching.peek() || !state::confirm_discard_editor(store) {
        return;
    }
    let generation = begin_project_switch(store, layout);
    spawn(async move {
        if finish_switch(store, layout, generation, &path).await && worktree.is_some() {
            store.primary.set(worktree.clone());
            store.selected.set(vec![worktree]);
        }
    });
}

/// Opens `path` after `begin_project_switch`. False when it failed or a newer switch took over.
async fn finish_switch(
    mut store: Store,
    layout: Signal<LayoutState>,
    generation: u64,
    path: &str,
) -> bool {
    let result = api::switch_project(path).await;
    if (store.project_request)() != generation {
        return false;
    }
    match result {
        Ok(info) => {
            adopt(store, layout, info).await;
            (store.project_request)() == generation
        }
        Err(text) => {
            store.error.set(Some(text));
            store.project_switching.set(false);
            false
        }
    }
}

/// Takes a project off the list. The open one makes way for another project first.
fn remove_project(mut store: Store, layout: Signal<LayoutState>, path: String) {
    let next = {
        let projects = store.projects.peek();
        let open = projects.iter().any(|item| item.active && item.path == path);
        if open {
            let Some(other) = projects.iter().find(|item| item.path != path) else {
                return;
            };
            Some(other.path.clone())
        } else {
            None
        }
    };
    if next.is_some() && (*store.project_switching.peek() || !state::confirm_discard_editor(store))
    {
        return;
    }
    let next = next.map(|next| (next, begin_project_switch(store, layout)));
    spawn(async move {
        if let Some((next, generation)) = next
            && !finish_switch(store, layout, generation, &next).await
        {
            return;
        }
        if let Err(text) = api::remove_project(&path).await {
            store.error.set(Some(text));
            return;
        }
        if let Ok(list) = api::list_projects().await {
            store.projects.set(list);
        }
    });
}

async fn adopt(mut store: Store, layout: Signal<LayoutState>, info: ProjectInfo) {
    let generation = (store.project_request)();
    let projects = api::list_projects().await;
    let changes = api::list_changes().await;
    let chats = api::list_lead_chats().await;
    let jobs = api::list_jobs().await;
    let terminals = api::list_project_terminals().await;
    let messages = api::list_lead_messages().await;
    let mode = api::get_lead_mode().await;
    if (store.project_request)() != generation {
        return;
    }
    let saved = crate::logic::project_workspace::read::<
        crate::logic::project_workspace::ProjectWorkspace,
    >(&info.path, "workspace");
    state::load_lead(store, &info.path).await;
    store.project.set(Some(info));
    store.error.set(None);
    store.projects.set(projects.unwrap_or_default());
    store.changes.set(changes.unwrap_or_default());
    store.chats.set(chats.unwrap_or_default());
    store.jobs.set(jobs.unwrap_or_default());
    store.terminals.set(terminals.unwrap_or_default());
    store.messages.set(messages.unwrap_or_default());
    store.lead_mode.set(mode.unwrap_or(None));
    store.selected_job.set(None);
    store.selected_change.set(None);
    if let Some(saved) = saved {
        write_layout(layout, store, saved.layout);
        let valid = |id: &Option<String>| {
            id.as_ref()
                .is_none_or(|id| store.changes.read().iter().any(|change| &change.id == id))
        };
        let selected = saved.selected.into_iter().filter(valid).collect::<Vec<_>>();
        store.selected.set(if selected.is_empty() {
            vec![None]
        } else {
            selected
        });
        store.primary.set(
            saved
                .primary
                .filter(|id| store.changes.read().iter().any(|change| &change.id == id)),
        );
        store.active_terminal.set(saved.terminal);
    } else {
        store.primary.set(None);
        store.selected.set(vec![None]);
        store.active_terminal.set(String::new());
    }
    if !store
        .terminals
        .read()
        .iter()
        .any(|term| term.id == *store.active_terminal.read())
    {
        let first = store
            .terminals
            .read()
            .first()
            .map(|term| term.id.clone())
            .unwrap_or_default();
        store.active_terminal.set(first);
    }
    store.project_switching.set(false);
    store.settings_nonce.set((store.settings_nonce)() + 1);
    // Catch a final streaming update that arrived while the project snapshot was loading.
    if let Ok(messages) = api::list_lead_messages().await
        && (store.project_request)() == generation
    {
        store.messages.set(messages);
    }
}

fn refresh_projects(mut store: Store, layout: Signal<LayoutState>) {
    let generation = begin_project_switch(store, layout);
    spawn(async move {
        let info = api::get_project().await;
        if (store.project_request)() != generation {
            return;
        }
        match info {
            Ok(info) => adopt(store, layout, info).await,
            Err(text) => {
                store.error.set(Some(text));
                store.project_switching.set(false);
            }
        }
    });
}

fn open_terminal(
    mut store: Store,
    provider: String,
    worktree: Option<String>,
    prompt: Option<String>,
) {
    store.opening.set(true);
    spawn(async move {
        let _ = open_terminal_now(store, &provider, worktree.as_deref(), prompt.as_deref()).await;
        store.opening.set(false);
    });
}

fn open_chat(
    mut store: Store,
    layout: Signal<LayoutState>,
    id: String,
    message_id: Option<String>,
) {
    if *store.project_switching.read() {
        return;
    }
    let generation = *store.project_request.read();
    spawn(async move {
        let result = api::open_lead_chat(&id).await;
        if *store.project_request.read() != generation {
            return;
        }
        match result {
            Ok(messages) => {
                let chats = api::list_lead_chats().await;
                if *store.project_request.read() != generation {
                    return;
                }
                store.messages.set(messages);
                if let Ok(chats) = chats {
                    store.chats.set(chats);
                }
                store.lead_search_target.set(message_id);
                open_tab(layout, store, DrawerTab::Lead);
            }
            Err(error) => store.error.set(Some(error)),
        }
    });
}

fn open_search_hit(mut store: Store, layout: Signal<LayoutState>, hit: legate_core::SearchHit) {
    if *store.project_switching.peek() {
        return;
    }
    if hit.kind == legate_core::SearchKind::Chat {
        open_chat(store, layout, hit.id, hit.message_id);
        return;
    }

    let generation = *store.project_request.peek();
    spawn(async move {
        let id = hit.id;
        if !store.jobs.peek().iter().any(|job| job.id == id) {
            let job = api::get_job(&id).await;
            if *store.project_request.peek() != generation {
                return;
            }
            match job {
                Ok(Some(job)) => {
                    store.jobs.with_mut(|jobs| {
                        if !jobs.iter().any(|job| job.id == id) {
                            jobs.insert(0, job);
                        }
                    });
                }
                Ok(None) => {
                    store
                        .error
                        .set(Some("This saved job is no longer available.".into()));
                    return;
                }
                Err(error) => {
                    store.error.set(Some(error));
                    return;
                }
            }
        }
        store.selected_job.set(Some(id.clone()));
        store.show_job.set(Some((id, state::now_ms())));
        open_tab(layout, store, DrawerTab::Jobs);
    });
}

/// Shows a job's whole conversation in the middle, so the panel it was picked from stays in view.
/// A panel in its own window has no middle, and jobs sent to both plans are compared in Jobs.
fn reveal_job(mut store: Store, id: String, solo: bool) {
    let nonce = js_sys::Date::now() as i64;
    let compared = {
        let jobs = store.jobs.peek();
        jobs.iter().any(|job| job.id == id && job.group.is_some())
    };
    if !solo && !compared {
        store.show_agent.set(Some((id, nonce)));
        return;
    }
    store.selected_job.set(Some(id.clone()));
    store.show_job.set(Some((id, nonce)));
    store.drawer_tab.set("jobs".into());
    store.drawer_open.set(true);
}

fn reset_chat(mut store: Store, layout: Signal<LayoutState>) {
    if *store.project_switching.read() {
        return;
    }
    let generation = *store.project_request.read();
    spawn(async move {
        let result = api::reset_lead(None).await;
        if *store.project_request.read() != generation {
            return;
        }
        if let Err(error) = result {
            store.error.set(Some(error));
            return;
        }
        let chats = api::list_lead_chats().await;
        let messages = api::list_lead_messages().await;
        if *store.project_request.read() != generation {
            return;
        }
        if let Ok(chats) = chats {
            store.chats.set(chats);
        }
        if let Ok(messages) = messages {
            store.messages.set(messages);
        }
        open_tab(layout, store, DrawerTab::Lead);
    });
}

fn rename_chat(id: String, title: String) {
    spawn(async move {
        let _ = api::rename_lead_chat(&id, &title).await;
    });
}

fn remove_chat(mut store: Store, id: String) {
    spawn(async move {
        let _ = api::remove_lead_chat(&id).await;
        if let Ok(chats) = api::list_lead_chats().await {
            store.chats.set(chats);
        }
    });
}

fn open_chat_in_app(mut store: Store, id: String) {
    spawn(async move {
        if let Err(error) = api::open_chat_in_claude_app(&id).await {
            store.error.set(Some(error));
        }
    });
}

fn open_chat_in_terminal(mut store: Store, id: String) {
    spawn(async move {
        match api::open_chat_in_terminal(&id, 100.0, 30.0).await {
            Ok(info) => {
                let nonce = js_sys::Date::now() as i64;
                store.place_terminal.set(Some((info.id.clone(), nonce)));
                remember_terminal(store, info);
            }
            Err(error) => store.error.set(Some(error)),
        }
    });
}

fn finish_setup(mut store: Store) {
    let mut storage = WebStore;
    setup_seen::mark_setup_seen(Some(&mut storage));
    store.setup_open.set(false);
}

fn folder_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

pub(crate) fn query(name: &str) -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    for pair in search.trim_start_matches('?').split('&') {
        let (key, value) = pair.split_once('=')?;
        if key == name {
            return Some(value.to_string());
        }
    }
    None
}

fn document() -> Option<web_sys::Document> {
    web_sys::window()?.document()
}

fn in_terminal(event: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = event.target() else {
        return false;
    };
    let Ok(element) = target.dyn_into::<web_sys::Element>() else {
        return false;
    };
    element
        .closest(".terminal-host, .xterm")
        .ok()
        .flatten()
        .is_some()
}

fn install_keys(
    store: Store,
    layout: Signal<LayoutState>,
    mut settings_open: Signal<bool>,
    mut task_open: Signal<bool>,
    mut search_open: Signal<bool>,
) {
    let closure = Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| {
        if search_open() || in_terminal(&event) {
            return;
        }
        let key = event.key();
        let code = event.code();
        if event.ctrl_key() && event.shift_key() && !event.alt_key() && (key == "n" || key == "N") {
            event.prevent_default();
            spawn_local(async {
                let _ = api::new_window().await;
            });
            return;
        }
        if event.ctrl_key() && !event.shift_key() && !event.alt_key() && key == "," {
            event.prevent_default();
            let open = settings_open();
            settings_open.set(!open);
            return;
        }
        if event.ctrl_key() && !event.shift_key() && !event.alt_key() && (key == "n" || key == "N")
        {
            event.prevent_default();
            task_open.set(true);
            return;
        }
        let shortcut = layout::layout_shortcut(layout::KeyPress {
            key: &key,
            code: Some(&code),
            ctrl_key: event.ctrl_key(),
            shift_key: event.shift_key(),
            alt_key: event.alt_key(),
            meta_key: event.meta_key(),
        });
        let Some(shortcut) = shortcut else {
            return;
        };
        event.prevent_default();
        let current = layout.read().clone();
        match shortcut {
            LayoutShortcut::Drawer => {
                let mut next = current;
                next.drawer_open = !next.drawer_open;
                write_layout(layout, store, next);
            }
            LayoutShortcut::Sidebar => {
                let mut next = current;
                next.sidebar_shown = !next.sidebar_shown;
                write_layout(layout, store, next);
            }
            LayoutShortcut::Tab(tab) => {
                let order = layout::tabs_in_order(&docks_of(&current));
                let index = DrawerTab::ALL.iter().position(|item| *item == tab);
                let target = index
                    .and_then(|slot| order.get(slot).copied())
                    .unwrap_or(tab);
                open_tab(layout, store, target);
            }
        }
    }) as Box<dyn FnMut(_)>);
    if let Some(window) = web_sys::window() {
        let _ =
            window.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());

        // Capture this shortcut before an editor or terminal can consume it.
        let search_key = Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| {
            if event.ctrl_key()
                && event.shift_key()
                && !event.alt_key()
                && !event.meta_key()
                && event.code() == "Space"
                && query("terminal").is_none()
                && query("panel").is_none()
                && !search_open()
                && !settings_open()
                && !task_open()
                && !*store.setup_open.peek()
            {
                event.prevent_default();
                event.stop_propagation();
                jump_inbox(layout, store);
                return;
            }
            if event.ctrl_key()
                && event.shift_key()
                && !event.alt_key()
                && !event.meta_key()
                && event.key().eq_ignore_ascii_case("f")
                && query("terminal").is_none()
                && query("panel").is_none()
                && !settings_open()
                && !task_open()
                && !*store.setup_open.peek()
                && !*store.project_switching.peek()
                && store.project.peek().is_some()
            {
                event.prevent_default();
                event.stop_propagation();
                search_open.set(true);
            }
        }) as Box<dyn FnMut(_)>);
        let target = window.add_event_listener_with_callback_and_bool(
            "keydown",
            search_key.as_ref().unchecked_ref(),
            true,
        );
        if target.is_ok() {
            search_key.forget();
        }
    }
    closure.forget();
}

fn mount_assets() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    // React mounts on `#root`, which `main.css` sizes to the window. Dioxus
    // mounts on `#main`, so the grid's `height: 100%` otherwise collapses.
    if let Some(mount) = document
        .get_element_by_id("main")
        .or_else(|| document.get_element_by_id("root"))
    {
        let _ = mount.set_attribute("id", "root");
    }
    if document.get_element_by_id("legate-mount-fill").is_none()
        && let Ok(style) = document.create_element("style")
    {
        let _ = style.set_attribute("id", "legate-mount-fill");
        style.set_text_content(Some(
            "#main,#root{height:100%;min-height:0;overflow:hidden}#main>*,#root>*{height:100%;min-height:0}",
        ));
        if let Some(head) = document.head() {
            let _ = head.append_child(&style);
        }
    }
    add_style(&document, "legate-main-css", &MAIN_CSS.to_string());
    add_style(&document, "legate-xterm-css", &XTERM_CSS.to_string());
    if document.get_element_by_id("legate-xterm-script").is_none()
        && let Ok(script) = document.create_element("script")
    {
        let _ = script.set_attribute("id", "legate-xterm-script");
        let _ = script.set_attribute("type", "module");
        let _ = script.set_attribute("src", &XTERM_JS.to_string());
        if let Some(root) = document.document_element() {
            let _ = root.append_child(&script);
        }
    }
    if document.get_element_by_id("legate-field-script").is_none()
        && let Ok(script) = document.create_element("script")
    {
        let _ = script.set_attribute("id", "legate-field-script");
        let _ = script.set_attribute("src", &FIELD_JS.to_string());
        if let Some(root) = document.document_element() {
            let _ = root.append_child(&script);
        }
    }
}

fn add_style(document: &web_sys::Document, id: &str, href: &str) {
    if document.get_element_by_id(id).is_some() {
        return;
    }
    let Ok(link) = document.create_element("link") else {
        return;
    };
    let _ = link.set_attribute("id", id);
    let _ = link.set_attribute("rel", "stylesheet");
    let _ = link.set_attribute("href", href);
    if let Some(root) = document.document_element() {
        let _ = root.append_child(&link);
    }
}

struct WebStore;

fn browser_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

impl SeenStorage for WebStore {
    fn get_item(&self, key: &str) -> Result<Option<String>, ()> {
        browser_storage().ok_or(())?.get_item(key).map_err(|_| ())
    }
    fn set_item(&mut self, key: &str, value: &str) -> Result<(), ()> {
        browser_storage()
            .ok_or(())?
            .set_item(key, value)
            .map_err(|_| ())
    }
}

impl ThemeStorage for WebStore {
    fn get_item(&self, key: &str) -> Result<Option<String>, ()> {
        browser_storage().ok_or(())?.get_item(key).map_err(|_| ())
    }
    fn set_item(&mut self, key: &str, value: &str) -> Result<(), ()> {
        browser_storage()
            .ok_or(())?
            .set_item(key, value)
            .map_err(|_| ())
    }
}

impl layout::LayoutStore for WebStore {
    fn get_item(&self, key: &str) -> Result<Option<String>, ()> {
        browser_storage().ok_or(())?.get_item(key).map_err(|_| ())
    }
    fn set_item(&mut self, key: &str, value: &str) -> Result<(), ()> {
        browser_storage()
            .ok_or(())?
            .set_item(key, value)
            .map_err(|_| ())
    }
}

struct WebRoot;

impl ThemeRoot for WebRoot {
    fn set_attribute(&mut self, name: &str, value: &str) {
        if let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        {
            let _ = root.set_attribute(name, value);
        }
    }
    fn remove_attribute(&mut self, name: &str) {
        if let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        {
            let _ = root.remove_attribute(name);
        }
    }
}

struct WebTarget;

impl ThemeTarget for WebTarget {
    fn dispatch(&mut self, name: &str) {
        let Some(window) = web_sys::window() else {
            return;
        };
        if let Ok(event) = web_sys::Event::new(name) {
            let _ = window.dispatch_event(&event);
        }
    }
}

fn move_panel(layout: Signal<LayoutState>, store: Store, tab: DrawerTab, dock: DockId) {
    let mut next = layout.read().clone();
    let moved = layout::move_tab_to(&docks_of(&next), tab, dock, f64::MAX);
    next.tab_order = moved.right;
    next.dock_tabs = layout::SideDocks {
        top: moved.top,
        bottom: moved.bottom,
        left: moved.left,
    };
    match dock {
        DockId::Right => {
            next.drawer_tab = tab;
            next.drawer_open = true;
        }
        DockId::Left => {
            next.dock_active.left = Some(tab);
            next.sidebar_shown = true;
        }
        DockId::Top => next.dock_active.top = Some(tab),
        DockId::Bottom => next.dock_active.bottom = Some(tab),
    }
    if next.tab_order.is_empty() {
        next.drawer_open = false;
    }
    write_layout(layout, store, next);
}

/// A rail icon pressed and possibly being dragged to a dock.
#[derive(Clone, Copy, PartialEq)]
struct RailDrag {
    tab: DrawerTab,
    pointer: i32,
    x: f64,
    y: f64,
    /// Past `RAIL_DRAG_START`: a drag, not a click.
    moved: bool,
    over: Option<DockId>,
}

const RAIL_MORE_KEY: &str = "orch.railMore";

/// How far the pointer moves before a press on a rail icon becomes a drag.
const RAIL_DRAG_START: f64 = 6.0;

/// The dock whose drop zone is under the point, from the zones drawn during a drag.
fn drop_zone_at(x: f64, y: f64) -> Option<DockId> {
    let document = web_sys::window()?.document()?;
    let zones = document.query_selector_all(".dock-zone").ok()?;
    (0..zones.length())
        .filter_map(|index| zones.item(index)?.dyn_into::<web_sys::Element>().ok())
        .find(|zone| {
            let rect = zone.get_bounding_client_rect();
            x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
        })
        .and_then(|zone| match zone.get_attribute("data-dock")?.as_str() {
            "left" => Some(DockId::Left),
            "top" => Some(DockId::Top),
            "bottom" => Some(DockId::Bottom),
            "right" => Some(DockId::Right),
            _ => None,
        })
}

/// Closes the `<details>` menu the clicked element sits in.
fn close_menu_of(event: &Event<MouseData>) {
    let Some(element) = event
        .try_as_web_event()
        .and_then(|web| web.target())
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    if let Ok(Some(menu)) = element.closest("details") {
        let _ = menu.remove_attribute("open");
    }
}

/// A panel's Move menu: the four docks (the current one ticked) and its own window.
fn move_entries(
    layout: Signal<LayoutState>,
    store: Store,
    docks: &layout::Docks,
    tab: DrawerTab,
    mut menu: Signal<Option<(DrawerTab, f64, f64)>>,
) -> Vec<MenuEntry> {
    let here = layout::dock_of(docks, tab);
    let mut entries = vec![MenuEntry::heading(format!("Move {} to", tab.label()))];
    for dock in [DockId::Right, DockId::Left, DockId::Top, DockId::Bottom] {
        entries.push(MenuEntry::check(
            dock_label(dock),
            dock == here,
            Callback::new(move |_| {
                menu.set(None);
                move_panel(layout, store, tab, dock);
            }),
        ));
    }
    entries.push(MenuEntry::item(
        "Its own window",
        Callback::new(move |_| {
            menu.set(None);
            spawn(async move {
                let _ = api::pop_out_panel(tab.as_str()).await;
            });
        }),
    ));
    entries
}

/// The last CLI update check, from local storage.
fn saved_update_check() -> update_check::SavedCheck {
    let raw = browser_storage()
        .and_then(|storage| storage.get_item(update_check::UPDATES_KEY).ok().flatten());
    update_check::parse_saved(raw.as_deref())
}

/// Shows `count` on the Settings badge and remembers when it was checked.
fn record_update_check(mut newer: Signal<usize>, count: usize) {
    newer.set(count);
    if let Some(storage) = browser_storage() {
        let _ = storage.set_item(
            update_check::UPDATES_KEY,
            &update_check::saved_text(state::now_ms(), count),
        );
    }
}

/// Looks for CLI updates when Legate starts, at most once a day.
fn start_update_check(newer: Signal<usize>) {
    if !update_check::is_due(saved_update_check(), state::now_ms()) {
        return;
    }
    spawn(async move {
        if let Ok(list) = api::cli_updates().await {
            let count = list
                .iter()
                .filter(|row| row.newer && row.can_update)
                .count();
            record_update_check(newer, count);
        }
    });
}
