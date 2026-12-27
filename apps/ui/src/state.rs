//! Signals that mirror the React state in `App.tsx`.

use std::collections::HashMap;

use dioxus::prelude::*;
use legate_core::{
    ChangeSet, CursorModels, DEFAULT_LOCAL_MODEL, DEFAULT_LOCAL_NUM_CTX, DEFAULT_LOCAL_URL,
    JobRecord, LeadChat, LeadMessage, PlanStatus, Prefs, ProjectEntry, ProjectInfo, ProviderId,
    TerminalInfo, UsageShows,
};
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, LeadUpdate, TerminalData, TerminalUpdate};
use crate::logic::agent_deck::DeckMemory;
use crate::logic::lead_pick::LeadPick;
use crate::logic::project_workspace;
use crate::logic::terminal_bus::{TerminalBus, create_terminal_bus};
use crate::wire::{Goal, GoalStatus};

#[derive(Clone, Copy)]
pub struct Store {
    pub jobs: Signal<Vec<JobRecord>>,
    pub plans: Signal<Option<Vec<PlanStatus>>>,
    pub changes: Signal<Vec<ChangeSet>>,
    pub prefs: Signal<Prefs>,
    pub legit_confirmed: Signal<bool>,
    pub terminals: Signal<Vec<TerminalInfo>>,
    pub projects: Signal<Vec<ProjectEntry>>,
    pub project: Signal<Option<ProjectInfo>>,
    pub chats: Signal<Vec<LeadChat>>,
    pub github_available: Signal<bool>,
    pub popped: Signal<Vec<String>>,
    pub popped_panels: Signal<Vec<String>>,
    pub error: Signal<Option<String>>,
    pub now: Signal<i64>,
    pub setup_open: Signal<bool>,
    pub active_terminal: Signal<String>,
    /// A terminal opened outside the workspace (from a chat) to bring into view: its id and a
    /// nonce, so opening the same one twice still moves it.
    pub place_terminal: Signal<Option<(String, i64)>>,
    pub opening: Signal<bool>,
    pub activity: Signal<HashMap<String, i64>>,
    pub selected: Signal<Vec<Option<String>>>,
    pub pane_layout: Signal<String>,
    pub drawer_tab: Signal<String>,
    pub drawer_open: Signal<bool>,
    pub sidebar_shown: Signal<bool>,
    pub sidebar_width: Signal<i64>,
    pub drawer_width: Signal<i64>,
    pub bus: Signal<TerminalBus>,
    pub messages: Signal<Vec<LeadMessage>>,
    pub lead_mode: Signal<Option<ProviderId>>,
    pub goals_waiting: Signal<Vec<String>>,
    pub primary: Signal<Option<String>>,
    pub editor_dirty: Signal<Option<String>>,
    pub selected_job: Signal<Option<String>>,
    pub show_job: Signal<Option<(String, i64)>>,
    pub selected_change: Signal<Option<String>>,
    pub settings_nonce: Signal<i64>,
    /// The Lead picked for this project, if anyone has.
    pub lead_pick: Signal<LeadPick>,
    /// The person asked to change the Lead on the start screen.
    pub lead_repick: Signal<bool>,
    /// The person opened the Lead panel without picking first; it stays open.
    pub lead_opened: Signal<bool>,
    /// Which of the Lead's agents are folded or cleared.
    pub deck_memory: Signal<DeckMemory>,
    /// An agent to show in full in the middle: its job id, and a nonce so asking again works.
    pub show_agent: Signal<Option<(String, i64)>>,
    pub booted: Signal<bool>,
    pub project_request: Signal<u64>,
    pub project_switching: Signal<bool>,
    pub sidebar_filter: Signal<String>,
    pub lead_search_target: Signal<Option<String>>,
    /// Every screen agents use (open ones first, then the ones that closed lately).
    pub screens: Signal<Vec<legate_core::ScreenInfo>>,
    /// The screen the Screens panel shows large, if any.
    pub focus_screen: Signal<Option<String>>,
    /// The file picked in the Files panel, shown in the middle of the window.
    pub open_file: Signal<Option<OpenFile>>,
    /// The Lead plan whose worktrees are reviewed together in the middle, by its message id,
    /// with a nonce so asking again brings it back to the front.
    pub open_plan: Signal<Option<(String, i64)>>,
    /// When each thing waiting on the person started waiting, by its inbox key.
    pub inbox_since: Signal<HashMap<String, i64>>,
}

/// A file to show in the middle of the window: where it lives (the project, or a worktree),
/// its path, and a nonce so picking it again brings it back to the front.
#[derive(Clone, PartialEq, Debug)]
pub struct OpenFile {
    pub place: Option<String>,
    pub path: String,
    pub nonce: i64,
}

pub fn provide_store() -> Store {
    let store = Store {
        jobs: use_signal(Vec::new),
        plans: use_signal(|| None),
        changes: use_signal(Vec::new),
        prefs: use_signal(default_prefs),
        legit_confirmed: use_signal(|| false),
        terminals: use_signal(Vec::new),
        projects: use_signal(Vec::new),
        project: use_signal(|| None),
        chats: use_signal(Vec::new),
        github_available: use_signal(|| false),
        popped: use_signal(Vec::new),
        popped_panels: use_signal(Vec::new),
        error: use_signal(|| None),
        now: use_signal(now_ms),
        setup_open: use_signal(|| false),
        active_terminal: use_signal(String::new),
        place_terminal: use_signal(|| None),
        opening: use_signal(|| false),
        activity: use_signal(HashMap::new),
        selected: use_signal(|| vec![None]),
        pane_layout: use_signal(|| "auto".to_string()),
        drawer_tab: use_signal(|| "usage".to_string()),
        drawer_open: use_signal(|| true),
        sidebar_shown: use_signal(|| true),
        sidebar_width: use_signal(|| 240),
        drawer_width: use_signal(|| 420),
        bus: use_signal(make_bus),
        messages: use_signal(Vec::new),
        lead_mode: use_signal(|| None),
        goals_waiting: use_signal(Vec::new),
        primary: use_signal(|| None),
        editor_dirty: use_signal(|| None),
        selected_job: use_signal(|| None),
        show_job: use_signal(|| None),
        selected_change: use_signal(|| None),
        settings_nonce: use_signal(|| 0),
        lead_pick: use_signal(LeadPick::default),
        lead_repick: use_signal(|| false),
        lead_opened: use_signal(|| false),
        deck_memory: use_signal(DeckMemory::default),
        show_agent: use_signal(|| None),
        booted: use_signal(|| false),
        project_request: use_signal(|| 0),
        project_switching: use_signal(|| false),
        sidebar_filter: use_signal(String::new),
        lead_search_target: use_signal(|| None),
        screens: use_signal(Vec::new),
        focus_screen: use_signal(|| None),
        open_file: use_signal(|| None),
        open_plan: use_signal(|| None),
        inbox_since: use_signal(HashMap::new),
    };
    use_context_provider(|| store)
}

pub fn use_store() -> Store {
    use_context()
}

pub(crate) fn confirm_discard_editor(mut store: Store) -> bool {
    let Some(path) = store.editor_dirty.peek().clone() else {
        return true;
    };
    let confirmed = web_sys::window().is_some_and(|window| {
        window
            .confirm_with_message(&format!("Discard unsaved changes to {path}?"))
            .unwrap_or(false)
    });
    if confirmed {
        store.editor_dirty.set(None);
    }
    confirmed
}

pub fn boot(store: Store) {
    let clock = store.now;
    spawn_local(async move {
        // Listen first: a job that ends while the lists load would otherwise show as running on.
        listen(store).await;
        load(store).await;
    });
    spawn_local(async move {
        let mut clock = clock;
        loop {
            gloo_timers::future::TimeoutFuture::new(30_000).await;
            clock.set(now_ms());
        }
    });
}

/// Reads what a newly opened project remembers: its Lead, and the agents folded away.
pub async fn load_lead(mut store: Store, project: &str) {
    store
        .deck_memory
        .set(project_workspace::read(project, "agent-deck").unwrap_or_default());
    store.lead_repick.set(false);
    store.lead_opened.set(false);
    // If the answer never comes, show the panel as usual instead of asking.
    let pick = match api::get_project_lead().await {
        Ok(answer) => LeadPick::from_answer(answer.as_deref()),
        Err(_) => LeadPick::Picked(None),
    };
    store.lead_pick.set(pick);
    store.settings_nonce.with_mut(|nonce| *nonce += 1);
}

/// Folds, unfolds or clears agents, and remembers it for the project.
pub fn edit_deck(mut store: Store, change: impl FnOnce(&mut DeckMemory)) {
    let mut next = store.deck_memory.peek().clone();
    change(&mut next);
    {
        let jobs = store.jobs.peek();
        let known = |id: &String| jobs.iter().any(|job| &job.id == id);
        next.folded.retain(known);
        next.cleared.retain(known);
    }
    if let Some(project) = store.project.peek().as_ref() {
        project_workspace::write(&project.path, "agent-deck", &next);
    }
    store.deck_memory.set(next);
}

pub fn fold_agent(store: Store, id: String, fold: bool) {
    edit_deck(store, |memory| {
        memory.folded.retain(|item| item != &id);
        if fold {
            memory.folded.push(id);
        }
    });
}

async fn load(mut store: Store) {
    // First: the start screen depends on it, and the lists below can take a while.
    if let Ok(info) = api::get_project().await {
        load_lead(store, &info.path).await;
        store.project.set(Some(info));
    }
    if let Ok(list) = api::list_jobs().await {
        store.jobs.set(list);
    }
    if let Ok(list) = api::list_plans().await {
        store.plans.set(Some(list));
    }
    if let Ok(list) = api::list_changes().await {
        store.changes.set(list);
    }
    if let Ok(prefs) = api::get_prefs().await {
        store.prefs.set(prefs);
    }
    if let Ok(list) = api::list_project_terminals().await {
        if store.active_terminal.read().is_empty()
            && let Some(first) = list.first()
        {
            store.active_terminal.set(first.id.clone());
        }
        store.terminals.set(list);
    }
    if let Ok(list) = api::list_projects().await {
        store.projects.set(list);
    }
    if let Ok(list) = api::list_lead_chats().await {
        store.chats.set(list);
    }
    if let Ok(ready) = api::github_available().await {
        store.github_available.set(ready);
    }
    if let Ok(list) = api::popped_out().await {
        store.popped.set(list);
    }
    if let Ok(list) = api::popped_panels().await {
        store.popped_panels.set(list);
    }
    if let Ok(list) = api::list_lead_messages().await {
        store.messages.set(list);
    }
    if let Ok(mode) = api::get_lead_mode().await {
        store.lead_mode.set(mode);
    }
    if let Ok(list) = api::list_goals().await {
        store.goals_waiting.set(waiting_ids(&list));
    }
    if let Ok(list) = api::list_screens().await {
        store.screens.set(list);
    }
    store.booted.set(true);
}

/// How often one terminal's output counts as new activity. Well under a card's "working" time.
const ACTIVITY_EVERY_MS: i64 = 1_000;

async fn listen(store: Store) {
    let mut screens = store.screens;
    let _ = api::on_screens(move |list| screens.set(list)).await;
    let mut jobs = store.jobs;
    let _ = api::on_jobs(move |job| {
        jobs.with_mut(|list| upsert(list, job, |item| &item.id));
    })
    .await;
    let mut plans = store.plans;
    let _ = api::on_plans(move |list| plans.set(Some(list))).await;
    let mut changes = store.changes;
    let _ = api::on_changes(move |list| changes.set(list)).await;
    let mut prefs = store.prefs;
    let _ = api::on_prefs(move |next| prefs.set(next)).await;
    let mut terminals = store.terminals;
    let mut active = store.active_terminal;
    let _ = api::on_terminal_update(move |TerminalUpdate { info, removed }| {
        if removed {
            terminals.with_mut(|list| list.retain(|item| item.id != info.id));
            if active.read().as_str() == info.id {
                let next = terminals
                    .read()
                    .first()
                    .map(|item| item.id.clone())
                    .unwrap_or_default();
                active.set(next);
            }
            return;
        }
        if terminals.read().iter().any(|item| item.id == info.id) {
            terminals.with_mut(|list| upsert(list, info, |item| &item.id));
        } else {
            let generation = *store.project_request.read();
            spawn_local(async move {
                if let Ok(list) = api::list_project_terminals().await
                    && *store.project_request.read() == generation
                {
                    terminals.set(list);
                }
            });
        }
    })
    .await;
    let mut activity = store.activity;
    let mut now = store.now;
    let _ = api::on_terminal_data(move |TerminalData { id, data: _ }| {
        let stamp = now_ms();
        // Setting these redraws the whole window, and a busy agent prints many times a second.
        let last = activity.peek().get(&id).copied();
        if last.is_some_and(|last| (0..ACTIVITY_EVERY_MS).contains(&(stamp - last))) {
            return;
        }
        now.set(stamp);
        activity.with_mut(|map| {
            map.insert(id, stamp);
        });
    })
    .await;
    let mut popped = store.popped;
    let _ = api::on_popped_out(move |list| popped.set(list)).await;
    let mut panels = store.popped_panels;
    let _ = api::on_popped_panels(move |list| panels.set(list)).await;
    let mut messages = store.messages;
    let chats = store.chats;
    let _ = api::on_lead(move |LeadUpdate { message, chat_id }| {
        if *store.project_switching.read() {
            return;
        }
        // New chats receive their first messages before the refreshed chat list.
        // Reports from an older chat can also arrive while that new chat is open.
        let visible = chat_id.as_ref().is_none_or(|id| {
            let list = chats.peek();
            match list.iter().find(|chat| chat.active) {
                Some(active) => &active.id == id,
                None => !list.iter().any(|chat| &chat.id == id),
            }
        });
        if visible {
            messages.with_mut(|list| upsert(list, message, |item| &item.id));
        }
        let chats = chats;
        let generation = *store.project_request.read();
        spawn_local(async move {
            if let Ok(list) = api::list_lead_chats().await {
                let mut chats = chats;
                if *store.project_request.read() == generation {
                    chats.set(list);
                }
            }
        });
    })
    .await;
    let _ = api::on_chats(move |changed: Vec<String>| {
        if *store.project_switching.read() {
            return;
        }
        let open_changed = chats
            .peek()
            .iter()
            .any(|chat| chat.active && changed.contains(&chat.id));
        let generation = *store.project_request.read();
        spawn_local(async move {
            let list = api::list_lead_chats().await;
            let shown = if open_changed {
                api::list_lead_messages().await.ok()
            } else {
                None
            };
            if *store.project_request.read() != generation {
                return;
            }
            if let Ok(list) = list {
                let mut chats = chats;
                chats.set(list);
            }
            if let Some(shown) = shown {
                let mut messages = store.messages;
                messages.set(shown);
            }
        });
    })
    .await;
    let mut waiting = store.goals_waiting;
    let _ = api::on_goals(move |goal: Goal| {
        waiting.with_mut(|ids| {
            let here = goal.status == GoalStatus::Waiting;
            let has = ids.iter().any(|id| id == &goal.id);
            if here && !has {
                ids.push(goal.id);
            } else if !here {
                ids.retain(|id| id != &goal.id);
            }
        });
    })
    .await;
    let _ = api::on_triggers(move |_| {}).await;
}

fn waiting_ids(goals: &[Goal]) -> Vec<String> {
    goals
        .iter()
        .filter(|goal| goal.status == GoalStatus::Waiting)
        .map(|goal| goal.id.clone())
        .collect()
}

fn upsert<T>(list: &mut Vec<T>, next: T, id: impl Fn(&T) -> &str) {
    let key = id(&next).to_string();
    if let Some(slot) = list.iter_mut().find(|item| id(item) == key) {
        *slot = next;
    } else {
        list.push(next);
    }
}

fn make_bus() -> TerminalBus {
    let bus = create_terminal_bus(
        |mut deliver| {
            spawn_local(async move {
                let _ = api::on_terminal_data(move |chunk| {
                    deliver(chunk.id, chunk.data);
                })
                .await;
            });
            Box::new(|| {})
        },
        None,
    );
    let closed = bus.clone();
    spawn_local(async move {
        let _ = api::on_terminal_update(move |TerminalUpdate { info, removed }| {
            if removed {
                closed.forget(&info.id);
            }
        })
        .await;
    });
    bus
}

pub fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

/// A component's event subscriptions, ended when the component unmounts. One that resolves
/// after the unmount is ended at once.
#[derive(Clone, Default)]
pub struct Subscriptions(std::rc::Rc<std::cell::RefCell<SubscriptionSlot>>);

#[derive(Default)]
struct SubscriptionSlot {
    closed: bool,
    held: Vec<api::Subscription>,
}

impl Subscriptions {
    pub fn hold(&self, subscription: api::Subscription) {
        let mut slot = self.0.borrow_mut();
        if slot.closed {
            drop(slot);
            drop(subscription);
        } else {
            slot.held.push(subscription);
        }
    }

    fn close(&self) {
        let held = {
            let mut slot = self.0.borrow_mut();
            slot.closed = true;
            std::mem::take(&mut slot.held)
        };
        drop(held);
    }
}

pub fn use_subscriptions() -> Subscriptions {
    let subscriptions = use_hook(Subscriptions::default);
    let closing = subscriptions.clone();
    use_drop(move || closing.close());
    subscriptions
}

pub fn default_prefs() -> Prefs {
    Prefs {
        max_parallel: None,
        terminal_font_size: 13,
        notify: true,
        clone_dir: None,
        ui_scale: 100,
        usage_shows: UsageShows::Left,
        lead_mode: legate_core::LeadMode::Manual,
        cursor_models: CursorModels::Own,
        large_chats: legate_core::LargeChats::Ask,
        second_opinion: legate_core::SecondOpinionMode::Ask,
        usage_check: true,
        off_plans: Vec::new(),
        local_url: DEFAULT_LOCAL_URL.to_string(),
        local_model: DEFAULT_LOCAL_MODEL.to_string(),
        local_small_model: None,
        local_num_ctx: DEFAULT_LOCAL_NUM_CTX,
        computer: Default::default(),
        context_repos: Vec::new(),
    }
}

pub fn note_error(mut store: Store, result: Result<(), String>) {
    if let Err(text) = result {
        store.error.set(Some(text));
    }
}
