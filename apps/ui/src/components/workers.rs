//! Centre of the window: terminal tabs, panes, a live agent, or a review.

use dioxus::prelude::*;
use legate_core::{ChangeSet, LeadStatus, ProviderId, TerminalInfo};

use crate::api;
use crate::app::ResizeHandle;
use crate::components::agent_pane::{AgentPane, agent_avatar};
use crate::components::agent_strip::AgentStrip;
use crate::components::files_panel::FilePreview;
use crate::components::lead_start::{LeadStart, lead_name};
use crate::components::plan_review::PlanReview;
use crate::components::review_pane::ReviewPane;
use crate::components::terminal_pane::{PanePlacement, TerminalPane};
use crate::components::terminal_tabs::{AgentTab, AgentTabs, FileTab, ReviewTab, TerminalTabs};
use crate::components::wreath::Wreath;
use crate::logic::agent_deck::{AgentCard, Deck, is_live, job_in, seat_of};
use crate::logic::field_agents::field_agents;
use crate::logic::layout::{
    self, LayoutState, PaneLayoutId, PaneSizes, assign_tab_to_pane, drop_missing_terminals,
    empty_pane_for_terminal, fill_panes, pane_count, place_new_terminal, place_terminal_in_pane,
    resolved_pane_layout, seat_unplaced,
};
use crate::logic::lead_pick::LeadPick;
use crate::logic::terminal_bus::TerminalBus;
use crate::logic::worktree_label::{
    NamedChange, terminal_display_title, terminals_in_sidebar_order,
};
use crate::state::{confirm_discard_editor, fold_agent, use_store};
use crate::xterm;

const AGENTS: [ProviderId; 4] = [
    ProviderId::Claude,
    ProviderId::Codex,
    ProviderId::Cursor,
    ProviderId::Grok,
];

#[component]
pub fn Workers(
    terminals: Vec<TerminalInfo>,
    initial_terminal_ids: Option<Vec<String>>,
    changes: Vec<ChangeSet>,
    selected_worktree: Option<String>,
    selected_worktrees: Vec<Option<String>>,
    place_terminal: Option<(String, i64)>,
    on_select_worktree: Callback<Option<String>>,
    project: String,
    bus: TerminalBus,
    pane_layout: PaneLayoutId,
    layout_state: Signal<LayoutState>,
    on_pane_sizes: Callback<(PaneLayoutId, Option<PaneSizes>)>,
    on_pane_layout: Callback<PaneLayoutId>,
    on_terminal: Callback<TerminalInfo>,
    /// The Lead's agents: the ones in panes share the grid with the terminals.
    deck: Deck,
    /// Ask who leads this project instead of offering terminals.
    asking: bool,
    on_lead_picked: Callback,
    /// How many things wait on the person; Orbit's black hole shows them.
    #[props(default)]
    inbox: usize,
    #[props(default)] on_inbox: Option<Callback>,
) -> Element {
    let mut slots = use_signal(|| {
        crate::logic::project_workspace::read::<Vec<Option<String>>>(&project, "panes")
            .unwrap_or_default()
    });
    let mut focused = use_signal(|| {
        crate::logic::project_workspace::read::<i64>(&project, "focused-pane").unwrap_or(0)
    });
    let mut seats_project = use_signal(|| project.clone());
    let opening = use_signal(|| false);
    let mut open_error = use_signal(|| None::<String>);
    let mut focus_id = use_signal(|| None::<String>);
    let mut focus_tick = use_signal(|| 0i64);
    let mut seen_place = use_signal(|| None::<i64>);
    let mut reviewing = use_signal(|| None::<String>);
    let mut viewing = use_signal(|| None::<String>);
    let mut store = use_store();
    let mut file_on = use_signal(|| false);
    let mut seen_file = use_signal(|| None::<i64>);
    let mut plan_on = use_signal(|| false);
    let mut seen_plan = use_signal(|| None::<i64>);
    let mut seen_agent = use_signal(|| None::<i64>);
    let mut stage_size = use_signal(|| (0.0, 0.0));
    let current_selection_key = selected_worktrees
        .iter()
        .map(|id| id.clone().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\u{1}");
    let mut seen_selection = use_signal(|| current_selection_key.clone());
    if seats_project() != project {
        crate::logic::project_workspace::write(&seats_project(), "panes", &slots());
        crate::logic::project_workspace::write(&seats_project(), "focused-pane", &focused());
        seats_project.set(project.clone());
        slots.set(
            crate::logic::project_workspace::read::<Vec<Option<String>>>(&project, "panes")
                .unwrap_or_default(),
        );
        focused.set(
            crate::logic::project_workspace::read::<i64>(&project, "focused-pane").unwrap_or(0),
        );
        seen_selection.set(current_selection_key);
        viewing.set(None);
        reviewing.set(None);
        file_on.set(false);
        store.open_file.set(None);
        plan_on.set(false);
        store.open_plan.set(None);
    }
    let pane_project = project.clone();
    use_effect(move || {
        crate::logic::project_workspace::write(&pane_project, "panes", &slots());
        crate::logic::project_workspace::write(&pane_project, "focused-pane", &focused());
    });
    if let Some((id, nonce)) = store.show_agent.read().clone()
        && seen_agent() != Some(nonce)
    {
        seen_agent.set(Some(nonce));
        viewing.set(Some(id));
        reviewing.set(None);
        file_on.set(false);
        plan_on.set(false);
    }
    let open_file = store.open_file.read().clone();
    if let Some(file) = open_file.as_ref()
        && seen_file() != Some(file.nonce)
    {
        seen_file.set(Some(file.nonce));
        file_on.set(true);
        viewing.set(None);
        reviewing.set(None);
        plan_on.set(false);
    }
    let file_view = open_file.clone().filter(|_| file_on());
    // Unsaved edits live in the editor, so it stays in the page, hidden, while another tab shows.
    let file_kept = open_file.clone().filter(|file| {
        file_on() || store.editor_dirty.read().as_deref() == Some(file.path.as_str())
    });
    let open_plan = store.open_plan.read().clone();
    if let Some((_, nonce)) = open_plan.as_ref()
        && seen_plan() != Some(*nonce)
    {
        seen_plan.set(Some(*nonce));
        plan_on.set(true);
        file_on.set(false);
        viewing.set(None);
        reviewing.set(None);
    }
    let plan_view = open_plan.map(|(id, _)| id).filter(|_| plan_on());
    if let Some((id, nonce)) = place_terminal.clone()
        && seen_place() != Some(nonce)
    {
        seen_place.set(Some(nonce));
        // Seat it in the focused pane (or a free one) the way "+ Claude" does, unless a pane
        // already shows it, then focus it.
        if terminals.iter().any(|info| info.id == id)
            && !slots.peek().iter().flatten().any(|seated| *seated == id)
        {
            let next = place_new_terminal(&slots.peek(), focused(), &id);
            if !next.is_empty() {
                slots.set(next);
            }
        }
        viewing.set(None);
        reviewing.set(None);
        file_on.set(false);
        plan_on.set(false);
        focus_id.set(Some(id));
        focus_tick.set(focus_tick() + 1);
    }

    let named: Vec<NamedChange> = changes
        .iter()
        .map(|change| NamedChange {
            id: change.id.clone(),
            name: change.name.clone(),
        })
        .collect();
    let filtered: Vec<TerminalInfo> = terminals
        .iter()
        .filter(|info| {
            let key = info.change.clone();
            selected_worktrees.iter().any(|item| item == &key)
        })
        .cloned()
        .collect();
    let visible = terminals_in_sidebar_order(&filtered, &named, |info| info.change.as_deref());
    // Agents take panes after the terminals, so the pane buttons, dividers and tabs move both.
    let visible_ids: Vec<String> = visible
        .iter()
        .map(|info| info.id.clone())
        .chain(deck.panes.iter().map(|card| seat_of(&card.id)))
        .collect();
    let stage_empty = visible_ids.is_empty();
    let selection_key = selected_worktrees
        .iter()
        .map(|id| id.clone().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\u{1}");
    let shown = resolved_pane_layout(pane_layout, visible_ids.len());
    let fractions = layout::pane_fractions(&layout_state.read(), shown);
    let (width, height) = stage_size();
    let cols = layout::pane_track_pixels(&fractions.cols, width, layout::MIN_PANE_W);
    let rows = layout::pane_track_pixels(&fractions.rows, height, layout::MIN_PANE_H);
    let columns = pane_template(&cols);
    let row_tracks = pane_template(&rows);
    let min_width = layout::MIN_PANE_W * cols.len() as f64;
    let min_height = layout::MIN_PANE_H * rows.len() as f64;
    let selection_changed = seen_selection() != selection_key;
    if selection_changed {
        seen_selection.set(selection_key);
        focused.set(0);
    }
    let current = slots.read().clone();
    let base = if selection_changed || current.len() != pane_count(shown, visible_ids.len()) {
        fill_panes(
            pane_layout,
            &visible_ids,
            visible_ids.first().map(String::as_str),
        )
    } else {
        current
    };
    let live = seat_unplaced(&drop_missing_terminals(&base, &visible_ids), &visible_ids);
    if live != *slots.read() {
        slots.set(live.clone());
    }
    let slots_now = live;
    let agent_view = viewing.read().clone();
    let review_change = selected_worktree.as_ref().and_then(|id| {
        changes
            .iter()
            .find(|change| &change.id == id && !change.files.is_empty())
            .cloned()
    });
    let reviewing_on = agent_view.is_none()
        && review_change
            .as_ref()
            .is_some_and(|change| reviewing.read().as_ref() == Some(&change.id));
    let stage_shown = !reviewing_on
        && agent_view.is_none()
        && file_view.is_none()
        && plan_view.is_none()
        && !stage_empty;
    // Fit after the browser has applied the new terminal grid tracks.
    use_effect(use_reactive(
        (&cols, &rows, &stage_shown),
        move |(_, _, shown)| {
            if !shown {
                return;
            }
            for id in slots.peek().iter().flatten() {
                if job_in(id).is_some() {
                    continue;
                }
                if let Ok(cells) = xterm::fit(id) {
                    let id = id.clone();
                    spawn(async move {
                        let _ = api::resize_terminal(&id, cells.cols, cells.rows).await;
                    });
                }
            }
        },
    ));
    let tab_active = focus_id.read().clone().unwrap_or_else(|| {
        slots_now
            .get(focused() as usize)
            .cloned()
            .flatten()
            .unwrap_or_default()
    });
    let error = open_error.read().clone();
    let busy = opening();
    let known = initial_terminal_ids.clone();
    let took_over = Callback::new(move |(job, info): (String, TerminalInfo)| {
        fold_agent(store, job, true);
        on_select_worktree.call(info.change.clone());
        on_terminal.call(info.clone());
        viewing.set(None);
        focus_id.set(Some(info.id));
        focus_tick.set(focus_tick() + 1);
    });
    let lead_streaming = store
        .messages
        .read()
        .iter()
        .any(|message| message.status == LeadStatus::Streaming);
    let lead_now = match *store.lead_pick.read() {
        LeadPick::Picked(plan) if !lead_streaming => Some(lead_name(plan)),
        _ => None,
    };

    rsx! {
        div { class: "workers",
            TerminalTabs {
                terminals: visible.clone(),
                changes: changes.clone(),
                project: project.clone(),
                active: tab_active.clone(),
                pane_layout: pane_layout.as_str().to_string(),
                opening: busy,
                on_select: Callback::new(move |(id, source): (String, String)| {
                    viewing.set(None);
                    file_on.set(false);
                    plan_on.set(false);
                    let next = assign_tab_to_pane(&slots.read(), focused(), &id);
                    slots.set(next);
                    if source == "click" {
                        focus_id.set(Some(id));
                        focus_tick.set(focus_tick() + 1);
                    }
                }),
                on_close: Callback::new(move |id: String| {
                    let next = empty_pane_for_terminal(&slots.read(), &id);
                    slots.set(next);
                    let closing = id.clone();
                    spawn(async move {
                        if let Err(text) = api::close_terminal(&closing).await {
                            open_error.set(Some(text));
                        }
                    });
                }),
                on_open: Callback::new(move |provider: String| {
                    open_provider(
                        provider,
                        None,
                        opening,
                        open_error,
                        slots,
                        focused(),
                        on_terminal,
                        focus_id,
                        focus_tick,
                    );
                }),
                on_pane_layout: Callback::new(move |value: String| {
                    if let Some(next) = PaneLayoutId::parse(&value) {
                        on_pane_layout.call(next);
                        let count = visible_ids.len();
                        let fresh = layout::empty_slots(next, count);
                        let seated = seat_unplaced(&fresh, &visible_ids);
                        slots.set(seated);
                    }
                }),
                review: review_change.as_ref().map(|change| {
                    let review_id = change.id.clone();
                    ReviewTab {
                        label: format!("Review +{} −{}", change.insertions, change.deletions),
                        active: reviewing_on,
                        on_toggle: Callback::new(move |_| {
                            viewing.set(None);
                            file_on.set(false);
                            plan_on.set(false);
                            let current = reviewing.read().clone();
                            reviewing.set(if current.as_deref() == Some(review_id.as_str()) {
                                None
                            } else {
                                Some(review_id.clone())
                            });
                        }),
                    }
                }),
                agents: if deck.panes.is_empty() {
                    None
                } else {
                    Some(AgentTabs {
                        items: deck.panes.iter().map(|card| AgentTab {
                            id: card.id.clone(),
                            label: card.title.clone(),
                            status: card.label.to_string(),
                            provider: card.provider,
                            avatar: agent_avatar(card.status),
                        }).collect(),
                        active: agent_view.clone().or_else(|| job_in(&tab_active).map(str::to_string)),
                        on_select: Callback::new(move |id: String| {
                            reviewing.set(None);
                            file_on.set(false);
                            plan_on.set(false);
                            viewing.set(None);
                            // Seats it in the focused pane, the way a terminal's tab does.
                            let seat = seat_of(&id);
                            let next = assign_tab_to_pane(&slots.peek(), focused(), &seat);
                            slots.set(next);
                            focus_id.set(Some(seat));
                        }),
                        on_close: Callback::new(move |id: String| {
                            if viewing.read().as_deref() == Some(id.as_str()) {
                                viewing.set(None);
                            }
                            fold_agent(store, id, true);
                        }),
                    })
                },
                file: open_file.as_ref().map(|file| FileTab {
                    label: file.path.rsplit('/').next().unwrap_or(&file.path).to_string(),
                    path: file.path.clone(),
                    active: file_view.is_some(),
                    on_select: Callback::new(move |_| {
                        viewing.set(None);
                        reviewing.set(None);
                        plan_on.set(false);
                        file_on.set(!file_on());
                    }),
                    on_close: Callback::new(move |_| close_file(store, file_on)),
                }),
            }
            if let Some(text) = error {
                p { class: "error-text", role: "alert", "{text}" }
            } else if busy {
                p { class: "hint", "Opening terminal…" }
            }
            div {
                class: if reviewing_on || agent_view.is_some() || file_view.is_some() || plan_view.is_some() { "workers-stage is-hidden" } else { "workers-stage" },
                if stage_empty {
                    div { class: "workspace-empty",
                        AsciiField { backdrop: false, inbox: inbox }
                        if let Some(go) = on_inbox.filter(|_| inbox > 0) {
                            button {
                                class: "field-hit",
                                r#type: "button",
                                aria_label: "{inbox} waiting on you: go to the one waiting longest",
                                title: "{inbox} waiting on you",
                                onclick: move |_| go.call(()),
                            }
                        }
                        div { class: "campaign-seal", aria_hidden: "true", Wreath { size: 72 } }
                        if asking {
                            LeadStart { on_picked: on_lead_picked }
                        } else {
                        h2 { class: "campaign-title", "Assemble your agents." }
                        p { class: "workspace-empty-copy", "Tell the Lead what to build and its agents open here, or start one yourself." }
                        if let Some(name) = lead_now {
                            p { class: "lead-now",
                                "Lead: "
                                strong { "{name}" }
                                button {
                                    r#type: "button",
                                    class: "btn btn-quiet btn-compact",
                                    aria_label: "Change the Lead",
                                    onclick: move |_| store.lead_repick.set(true),
                                    "Change"
                                }
                            }
                        }
                        div { class: "workspace-empty-actions",
                            for id in AGENTS {
                                button {
                                    class: "btn btn-quiet tab-new",
                                    r#type: "button",
                                    aria_label: "New {worker_label(id)} terminal",
                                    disabled: busy,
                                    onclick: move |_| {
                                        open_provider(
                                            id.as_str().into(),
                                            None,
                                            opening,
                                            open_error,
                                            slots,
                                            focused(),
                                            on_terminal,
                                            focus_id,
                                            focus_tick,
                                        );
                                    },
                                    "+ {worker_label(id)}"
                                }
                            }
                        }
                        }
                    }
                } else {
                    AsciiField { backdrop: true, inbox: inbox }
                    div { class: "terminal-stage is-{shown.as_str()}",
                        style: "grid-template-columns: {columns}; grid-template-rows: {row_tracks}; min-width: {min_width}px; min-height: {min_height}px;",
                        onresize: move |event| {
                            if let Ok(size) = event.get_content_box_size()
                                && size.width > 0.0 && size.height > 0.0
                                && *stage_size.peek() != (size.width, size.height)
                            {
                                stage_size.set((size.width, size.height));
                            }
                        },
                        for (index, id) in slots_now.iter().cloned().enumerate() {
                            if id.is_none() {
                                {
                                    let slot = index as i64;
                                    rsx! {
                                        div {
                                            key: "empty-{index}",
                                            class: if focused() == slot {
                                                format!("pane-empty is-slot-{index} is-focused")
                                            } else {
                                                format!("pane-empty is-slot-{index}")
                                            },
                                            onmousedown: move |_| focused.set(slot),
                                            div { class: "pane-empty-actions",
                                                for provider in AGENTS {
                                                    button {
                                                        class: "btn btn-quiet",
                                                        r#type: "button",
                                                        disabled: busy,
                                                        onclick: move |_| {
                                                            open_provider(
                                                                provider.as_str().into(),
                                                                Some(slot),
                                                                opening,
                                                                open_error,
                                                                slots,
                                                                focused(),
                                                                on_terminal,
                                                                focus_id,
                                                                focus_tick,
                                                            );
                                                        },
                                                        "+ {worker_label(provider)}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(known) = known {
                            for info in terminals.iter().cloned() {
                                {
                                    let placement = slots_now.iter().position(|slot| slot.as_deref() == Some(info.id.as_str()));
                                    let slot = placement.map(|index| index as i64).unwrap_or(-1);
                                    let id = info.id.clone();
                                    let activate_id = id.clone();
                                    let close_id = id.clone();
                                    let heading = terminal_display_title(&info.title, info.change.as_deref(), &named);
                                    let focused_pane = placement.is_some_and(|index| index as i64 == focused());
                                    let nonce = if focus_id.read().as_deref() == Some(id.as_str()) { focus_tick() } else { 0 };
                                    let restore = known.iter().any(|item| item == &id);
                                    rsx! {
                                        TerminalPane {
                                            key: "{id}",
                                            info: info,
                                            heading: Some(heading),
                                            bus: bus.clone(),
                                            restore: restore,
                                            placement: if slot >= 0 { PanePlacement::Slot(slot) } else { PanePlacement::Hidden },
                                            focused: focused_pane,
                                            focus_nonce: nonce,
                                            own_window: false,
                                            on_activate: Callback::new(move |_| {
                                                if slot >= 0 { focused.set(slot); }
                                                focus_id.set(Some(activate_id.clone()));
                                                focus_tick.set(focus_tick() + 1);
                                            }),
                                            on_close: Callback::new(move |_| {
                                                let next = empty_pane_for_terminal(&slots.read(), &close_id);
                                                slots.set(next);
                                                let closing = close_id.clone();
                                                spawn(async move {
                                                    if let Err(text) = api::close_terminal(&closing).await {
                                                        open_error.set(Some(text));
                                                    }
                                                });
                                            }),
                                        }
                                    }
                                }
                            }
                        }
                        for card in deck.panes.clone() {
                            {
                                let seat = seat_of(&card.id);
                                let place = slots_now.iter().position(|slot| slot.as_deref() == Some(seat.as_str()));
                                rsx! {
                                    if let Some(place) = place {
                                        AgentPane {
                                            key: "{card.id}",
                                            id: card.id.clone(),
                                            seat: Some(place),
                                            focused: place as i64 == focused(),
                                            on_activate: Callback::new(move |_| {
                                                focused.set(place as i64);
                                                focus_id.set(Some(seat.clone()));
                                            }),
                                            on_expand: {
                                                let id = card.id.clone();
                                                Callback::new(move |_| viewing.set(Some(id.clone())))
                                            },
                                            on_take_over: took_over,
                                            on_close: {
                                                let id = card.id.clone();
                                                Callback::new(move |_| fold_agent(store, id.clone(), true))
                                            },
                                        }
                                    }
                                }
                            }
                        }
                        {pane_handles(shown, true, &cols, layout_state, on_pane_sizes)}
                        {pane_handles(shown, false, &rows, layout_state, on_pane_sizes)}
                    }
                }
            }
            // A list, so another job's view starts fresh.
            for id in agent_view.clone() {
                AgentPane {
                    key: "{id}",
                    id: id.clone(),
                    on_take_over: took_over,
                    on_close: Callback::new(move |_| viewing.set(None)),
                }
            }
            if let Some(file) = file_kept {
                section { class: "file-pane", aria_label: "{file.path}", hidden: !file_on(),
                    for item in [file.clone()] {
                        FilePreview {
                            key: "{item.place.clone().unwrap_or_default()}:{item.path}",
                            r#where: item.place.clone(),
                            path: item.path.clone(),
                            on_close: Some(Callback::new(move |_| close_file(store, file_on))),
                        }
                    }
                }
            }
            if let Some(plan) = plan_view.clone() {
                for item in [plan] {
                    PlanReview {
                        key: "{item}",
                        plan: item.clone(),
                        on_close: Callback::new(move |_| plan_on.set(false)),
                    }
                }
            }
            if reviewing_on {
                if let Some(change) = review_change.clone() {
                    ReviewPane {
                        change: change,
                        on_close: Callback::new(move |_| reviewing.set(None)),
                        on_done: Callback::new(move |_| reviewing.set(None)),
                    }
                }
            }
            if !deck.strips.is_empty() {
                AgentStrip {
                    cards: deck.strips.clone(),
                    active: agent_view.clone(),
                    on_open: Callback::new(move |card: AgentCard| {
                        reviewing.set(None);
                        file_on.set(false);
                        plan_on.set(false);
                        if is_live(card.status) {
                            viewing.set(None);
                            fold_agent(store, card.id, false);
                        } else if viewing.peek().as_deref() == Some(card.id.as_str()) {
                            viewing.set(None);
                        } else {
                            viewing.set(Some(card.id));
                        }
                    }),
                }
            }
        }
    }
}

/// Closes the file shown in the middle, asking first if it has unsaved edits.
fn close_file(mut store: crate::state::Store, mut file_on: Signal<bool>) {
    if confirm_discard_editor(store) {
        store.open_file.set(None);
        file_on.set(false);
    }
}

fn pane_template(tracks: &[f64]) -> String {
    tracks
        .iter()
        .map(|f| format!("minmax(0, {f}fr)"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn pane_handles(
    shown: PaneLayoutId,
    column: bool,
    tracks: &[f64],
    layout_state: Signal<LayoutState>,
    on_pane_sizes: Callback<(PaneLayoutId, Option<PaneSizes>)>,
) -> Element {
    let (orientation, axis, inset, minimum) = if column {
        ("vertical", "col", "left", layout::MIN_PANE_W)
    } else {
        ("horizontal", "row", "top", layout::MIN_PANE_H)
    };
    let total = tracks.iter().sum::<f64>();
    let handles = tracks.windows(2).enumerate().map(|(index, pair)| {
        let boundary = tracks[..=index].iter().sum::<f64>();
        let percent = 100.0 * boundary / total;
        let value = boundary.round() as i64;
        let min = (boundary - pair[0] + minimum).round() as i64;
        let max = ((boundary + pair[1] - minimum).round() as i64).max(min);
        rsx! {
            ResizeHandle {
                key: "{shown.as_str()}-{axis}-{index}",
                class_name: format!("pane-handle is-{axis}"),
                style: format!("{inset}: {percent}%;"),
                orientation: orientation,
                value: value,
                min: min,
                max: max,
                label: format!("Terminal {} {} divider", if column { "column" } else { "row" }, index + 1),
                invert: false,
                on_change: Callback::new(move |position: i64| {
                    let mut sizes = layout::pane_fractions(&layout_state.peek(), shown);
                    let fractions = if column { &mut sizes.cols } else { &mut sizes.rows };
                    let pixels = layout::pane_track_pixels(fractions, total, minimum);
                    let current = pixels[..=index].iter().sum::<f64>().round() as i64;
                    let next = layout::move_pane_split(&pixels, index, (position - current) as f64, total, minimum);
                    if next != pixels {
                        *fractions = next;
                        on_pane_sizes.call((shown, Some(sizes)));
                        layout::request_layout_fit();
                    }
                }),
                on_reset: Callback::new(move |_| on_pane_sizes.call((shown, None))),
            }
        }
    });
    rsx! { {handles} }
}

#[allow(clippy::too_many_arguments)]
fn open_provider(
    provider: String,
    pane: Option<i64>,
    mut opening: Signal<bool>,
    mut open_error: Signal<Option<String>>,
    mut slots: Signal<Vec<Option<String>>>,
    focused: i64,
    on_terminal: Callback<TerminalInfo>,
    mut focus_id: Signal<Option<String>>,
    mut focus_tick: Signal<i64>,
) {
    if opening() {
        return;
    }
    opening.set(true);
    spawn(async move {
        match api::open_terminal(&provider, 100.0, 30.0, None, None).await {
            Ok(info) => {
                let next = match pane {
                    Some(index) => place_terminal_in_pane(&slots.read(), index, &info.id),
                    None => place_new_terminal(&slots.read(), focused, &info.id),
                };
                slots.set(next);
                focus_id.set(Some(info.id.clone()));
                focus_tick.set(focus_tick() + 1);
                on_terminal.call(info);
                open_error.set(None);
            }
            Err(text) => open_error.set(Some(text)),
        }
        opening.set(false);
    });
}

fn worker_label(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Claude => "Claude",
        ProviderId::Codex => "Codex",
        ProviderId::Grok => "Grok",
        ProviderId::Cursor | ProviderId::Local => "Cursor",
    }
}

/// Contour-map background drawn by `assets/field.js`; reacts to what each agent is doing.
/// A `backdrop` sits behind the terminals, which are see-through, so it does not fade near them.
#[component]
fn AsciiField(backdrop: bool, inbox: usize) -> Element {
    let store = use_store();
    let lead_busy = store
        .messages
        .read()
        .iter()
        .any(|message| message.status == LeadStatus::Streaming);
    let agents = field_agents(&store.jobs.read(), lead_busy);
    rsx! {
        canvas {
            class: if backdrop { "ascii-field is-backdrop" } else { "ascii-field" },
            aria_hidden: "true",
            "data-agents": "{agents}",
            "data-inbox": "{inbox}",
        }
    }
}
