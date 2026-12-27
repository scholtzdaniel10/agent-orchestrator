![Legate: one lead, every plan you already pay for](docs/banner.png)

# Legate

In the Roman army a **legate** was the officer a general sent to act in his name. He was given an order, a body of soldiers and the authority to carry it out, and he reported back.

Legate does that for coding work. You give one order. It hands the work to agents running on the AI plans you already pay for, keeps each of them in its own git worktree, and reports every file read, edit, and command as it happens.

It is a **Rust** workspace: a Tauri 2 + Dioxus desktop app and a `legate` command line that share one SQLite database. Cloud work uses the official `claude`, `codex`, and Cursor `agent` CLIs you sign into yourself. Local work uses a model you already run (Ollama, llama.cpp’s `llama-server`, or another OpenAI-compatible server).

**Status:** `0.2.0-rc.5`. The desktop installer is a Windows x86_64 NSIS preview (unsigned; automatic updates are off). The CLI and library crates also build and are tested on Ubuntu. See [CHANGELOG.md](CHANGELOG.md), [docs/windows.md](docs/windows.md), and [CONTRIBUTING.md](CONTRIBUTING.md).

## Why Legate

- **No API bill for cloud plans.** Legate drives Claude Code, Codex, and the Cursor CLI on subscriptions you already pay for, and routes work by job type and remaining allowance. Coding prefers Grok (on your Cursor plan); planning and review prefer Claude. Local jobs use your own GPU or CPU.
- **Nothing is a black box.** Every file an agent reads, every edit, and every command appears as it happens, in the app and on the command line.
- **Agents that can use a computer.** A job can get a screen of its own: Legate's browser, a virtual Linux desktop, or (if you allow it) your desktop. It runs in the background without taking focus, or in a window you watch. Either way you see it live in Screens and can take over at any time. See [Computer use](#computer-use).
- **Agentic, with you in charge.** Give a goal and, if you like, a check such as `cargo test`. Legate plans a round, runs agents in parallel worktrees, folds their work together, and runs the check, asking you before every round (unless you pass `--yes`). Triggers start goals on a schedule, or when CI fails, an issue is opened, or your default branch breaks.

|                                 | One agent CLI on its own   | With Legate                                              |
| ------------------------------- | -------------------------- | -------------------------------------------------------- |
| Plans used                      | One                        | Claude, Codex, Cursor, Grok, and local, routed by allowance |
| Several agents at once          | One terminal each, by hand | Each in its own worktree, side by side                   |
| Seeing what agents do           | Scroll each terminal       | Every step of every agent in one place                   |
| Keep going until the tests pass | You re-prompt              | Goals: rounds you approve, a check after each            |
| Work that starts itself         | No                         | Triggers: schedules, CI failures, new issues             |
| Review and merge                | Git by hand                | Diffs per worktree, merge with one click                 |
| Using a website or an app       | Set up a browser tool yourself | A screen per job, in the background or visible, watched live |

![A goal, round by round](docs/goal-loop.png)

## In the app

![The window: projects and worktrees on the left, a live agent in the centre, files on the right](docs/screenshot.png)

The window is a workspace. Projects and their worktrees sit on the left, agents work in the centre, and a panel on the right holds the rest. The rail always shows **Lead**, **Jobs**, **Changes** and **Usage**; **More** opens Files, Screens, Routines, Activity, History, Goals, Source control and Benchmark. A panel under More shows by itself while it is open, while an agent has a screen, or when a goal waits for you. **Layout** puts the panels on the right (Classic), under the projects (Side), below the terminals (Bottom) or out of the way (Focus); drag a rail icon to an edge, or pop a panel out into its own window. **Files** has a built-in editor, and **Source control** commits, pushes and opens pull requests. **Benchmark** shows the results of [Rattlr](rattlr/README.md), a benchmark that lets a verifier judge what each agent wrote.

### Themes

![Orbit: teal dots on black, the Lead as a glowing planet horizon and each agent a moon crossing the sky](docs/theme-orbit.png)

**Orbit** draws the Lead as a ringed planet on the horizon in dithered dots, and each agent as a moon crossing the sky: working ones bright with a trail, queued ones dim. The other looks:

![Every theme: Ember, Orbit, Paper, Ultramarine, Phosphor, Graphite, Dusk, Orchid, Dolphin in Abyss, Lagoon, Bottlenose, Shallows and Coral, Spreadsheet, Windows XP, Frutiger Aero, Dark Aero, Windows 7 and Crabd](docs/themes.png)

**Dolphin** is a quieter layout in neutral greys, with a lighter sidebar and thin borders, in five palettes: Abyss, Lagoon, Bottlenose, Shallows and Coral.

**Spreadsheet** looks like a workbook: a green title bar, square cells with column letters and row numbers, and selections drawn as a selected cell.

Windows XP, Frutiger Aero, Dark Aero, Windows 7 and Crabd are experimental. Pick one in Settings → General → Look. System themes, Dolphin and Windows backgrounds each sit under one Look entry, with a **Theme** row to choose between their themes.

### The lead

The first time you open a project you see only your projects and the map, and Legate asks who leads it. The pick is kept per project; change it on the start screen or under **Runs on** in the Lead panel. The Lead then gets half the window, and a third once agents or terminals are open (drag the divider to choose, double-click it to hand that back). Its agents open as panes beside your terminals, so the **Panes** buttons arrange both. Each has **Take over**, **Stop**, full view and fold. When they are all done they fold into a strip; click one to read what the Lead asked and what the agent did.

![The Lead: a plan of two jobs waiting for Run](docs/lead.png)

Tell the lead what you want. It reads the code and proposes jobs as cards you can edit; in **Manual** nothing starts until you press **Run**. **Auto** runs its plans straight away, and **LEG IT!** also gives editing jobs full access. Paste, drop or pick images into a message. A running reply shows how long it has run and which step it is on. Chats from the Claude app and the Claude Code CLI open here too; a long one asks before you send, because each send makes Claude re-read the whole chat.

### Activity

![Activity: the router, each plan, and a log of every step](docs/activity.png)

Where each request went: you, the lead, the router, each plan, and every step as it happens.

### Goals

![A goal waiting for you to approve the next round](docs/goals.png)

A goal works round by round until its check passes, and waits for your OK before each round.

### Changes

![Worktrees in Changes, with the diff ready to merge](docs/changes.png)

Every agent that edits works in its own worktree. Read the diff, then merge, discard or open a pull request.

### Screens

![Screens: a live browser a job is driving, with Take over](docs/screens.png)

When a job uses a computer, you watch its screen here. Take over at any time; if the agent hits a sign-in or a CAPTCHA it hands the screen to you. See [Computer use](#computer-use).

### Usage

![Usage: remaining allowance on each plan you already pay for](docs/usage.png)

What is left on each plan and when it resets. Each plan has an on/off switch, and a resting plan has **Wake now**. Codex reports no quota through its CLI, so Legate says "Usage unknown" instead of guessing. Cursor's is read from the Cursor CLI's own `/usage` screen, which sends no prompt.

### Settings

![Settings → General](docs/settings.png)

Interface size, the [themes](#themes), models per plan, skills, terminal text size, [computer use](#computer-use), CLI updates and shortcuts.

## Supported providers

These are the workers in `ProviderId` (`crates/legate-core`). There are no API-key cloud backends: Legate launches the CLIs you already signed in, or a local HTTP server.

| Id       | What it runs | Auth / plan | Notes |
| -------- | ------------ | ----------- | ----- |
| `claude` | Claude Code CLI (`claude`) | `claude auth login` | Tested CLI `2.1.292`. Planning and review are first in the default router rules. |
| `codex`  | Official Codex CLI (`codex`) | `codex login` with a **ChatGPT** account | Tested CLI `0.167.0-alpha.3.2`. API-key-only auth is not treated as a subscription: `OPENAI_API_KEY` and `CODEX_API_KEY` are stripped from the process environment. Codex does not expose subscription quota through this CLI, so Legate does not invent a percentage. |
| `cursor` | Cursor CLI (`agent`) | `agent login` | Tested CLI `2026.10.01-e373342`. |
| `grok`   | The same Cursor CLI, on a Grok model | Spends the **Cursor** plan | Default model `grok-4.7-high` when none is set. Coding jobs (debugging, refactor, boilerplate) prefer Grok in the default rules. |
| `local`  | HTTP model via the in-tree `liteagent` crate | None (your server) | Auto-detects Ollama (`/api/version`), llama.cpp `llama-server` (`/props` or `/health`), or any server that answers `/v1/models` (OpenAI-compatible `/v1/chat/completions`). Unlimited router headroom; last in every default rule list. |

At least one of Git plus a signed-in cloud CLI, or a local server, is enough to run jobs. GitHub CLI (`gh`) is optional (clone and pull requests).

Every Claude Code, Codex and Cursor job also gets Legate's code tools, an MCP server called `legate-tools` that opens only the job's folder: `outline` lists a file's functions and types with their line ranges, `read_symbol` returns one of them, and `find_symbol` and `references` find where a name is defined and used. Agents read a big file by item instead of whole.

## Computer use

A job can work on a screen of its own: open a site, fill in a form, click through a sign-up flow, or check a running app. You watch it live in **Screens** and can take over at any time.

| Screen | What it is | Needs |
| ------ | ---------- | ----- |
| **Browser** | Legate's own Chrome or Edge, with its own profile (never your everyday one) | Chrome or Edge |
| **Virtual desktop** | A Linux desktop no one sees; in WSL on Windows | Xvfb, xdotool and ImageMagick (see below) |
| **My desktop** | Your own Windows desktop: your real mouse and keyboard | Turned on in Settings |

A screen runs **in the background** (the default), so nothing appears in front of you and nothing takes focus, or **visible**, in a real window you can watch.

### Your first job with a browser

1. Open **Settings → Computer use** and check that **Browser** names Chrome or Edge.
2. Ask the Lead for something that needs a browser, for example:

   > Check that the sign-up form on https://staging.example.com rejects an email without an @.

   The Lead proposes a job with **Computer: Browser, in the background**. Press **Run**.
3. Open **Screens** on the rail. The job's screen is there, live. Click it to enlarge it.
4. When the job ends, its answer says what it did and saw on the screen. The screen stays in **Finished** with its last picture until you dismiss it.

Other ways to give a job a screen:

- **On a Lead plan card,** set **Computer** before you press Run.
- **In New task,** choose a background job and set **Computer**.
- **From the command line:**

  ```
  legate job "Open https://example.com and tell me where its link goes" --computer browser
  ```

  `--computer` takes `browser`, `visible-browser`, `virtual-desktop` or `my-desktop`.

### Watching and taking over

Each screen in **Screens** shows what the agent did last and how many actions it has taken:

- **Take over** gives you the screen. Clicks, scrolling and keys in the picture go to it, and a browser gets an address bar. The agent's next action waits.
- **Hand back** lets the agent go on.
- **Show window** restarts a background browser in a window you can see, with its pages reopened. **Back to background** hides it again.
- **Job** jumps to the job, and **Close** ends the screen (the agent loses it).

When an agent hits something that's yours to do, such as a sign-in, a CAPTCHA, a payment or a decision, it hands you the screen and says why. The screen card turns yellow, the Screens icon shows **!**, and if no Legate window is focused, Legate sends a desktop notification (with **Notifications** on in Settings). Do the step on the screen, then press **Done, hand it back**.

### Signing in to sites once

Agents never type passwords. To let jobs use a site you have an account on:

1. In **Screens** (or **Settings → Computer use**), press **Sign in to sites**. Legate's browser opens in a window.
2. Sign in to the sites you want, then close the screen.
3. With **Keep sites signed in** on (the default), later jobs find those sites signed in.

### Setting up the virtual desktop

The virtual desktop is for apps beyond the browser. On Windows it runs in WSL, so you need a WSL distribution such as Ubuntu. Install what it needs once, in a terminal:

```powershell
wsl -d Ubuntu -- sudo apt-get install -y xvfb xdotool imagemagick openbox xterm
```

Legate uses WSL's default distribution. If that is `docker-desktop`, change it with `wsl --set-default Ubuntu`.

**Settings → Computer use → Virtual desktop** then says **Ready**; until then it lists what's missing. Use the **Virtual desktop** button in Screens to open one yourself, or give a job **Computer: Virtual desktop**. It starts with a terminal. A job needs **full** access to start other programs on it.

### Letting a job use your own desktop

This is off by default. To turn it on, tick **Jobs may use my desktop** in **Settings → Computer use**. While an agent drives your desktop:

- An orange frame shows around the screen. Agents' screenshots leave the frame out.
- If you move the mouse or type, the agent pauses, and goes on three seconds after you stop. To turn this off, untick **Pause while I use the mouse or keyboard**.

Use a browser or a virtual desktop when you can, so you can keep working while the agent does.

### Good to know

- Each job gets one screen, opened when the job starts and closed when it ends. **Screens at once** (default 4, up to 8) limits how many can be open together.
- A worker with a screen gets an MCP server called `computer` with three tools: `computer` (screenshots, mouse and keyboard), `browser` (reads the page and acts on its controls, faster and surer than pixels) and `screen` (asks you for help). Claude Code, Codex and the Cursor CLI all support it.
- If a job fails with "could not open its screen", the reason follows: no Chrome or Edge, the screen limit reached, computer use off, or your desktop not allowed.

[docs/computer-use.md](docs/computer-use.md) has the full reference: every setting, the tools, and the safety rules.

## Architecture

```
Cargo.toml                 workspace (edition 2024, version 0.2.0-rc.5)
crates/legate-core         types, settings, paths, ids, router rules (no tokio; builds for wasm32)
crates/legate-store        SQLite via rusqlite (bundled). `turso` is an optional cargo feature, not the default
crates/legate-router       job router and orchestrator (allowance, pace, worktrees, memory guard)
crates/legate-providers    claude, codex, cursor/grok, local adapters
crates/liteagent           local agent loop: prefix cache, tool grammar, cascade, loop guard
crates/legate-pty          interactive PTY sessions
crates/legate-git          worktrees, diffs, history, files, GitHub
crates/legate-lead         lead chat, goals, routines, triggers, plugins, setup
crates/legate-computer     screens agents see and drive (browser, virtual Linux desktop, own desktop)
crates/legate-bridge       localhost MCP bridge (JSON-RPC on 127.0.0.1, fresh bearer token each start)
crates/legate-app          main-process service shared by the desktop app and CLI
crates/legate-cli          `legate` binary (clap + ratatui TUI)
apps/ui                    Dioxus 0.7 UI, compiled to WASM
apps/desktop/src-tauri     Tauri 2 shell (`legate-desktop`)
resources/plugins          bundled agent skills (delegate, review, worktree, CLI)
```

The desktop app and the CLI share `orchestrator.sqlite` and `settings.json` in the data folder. The orchestrator runs on one thread (`tokio::task::LocalSet`); the MCP bridge, terminals, and git commands use the multi-thread runtime around it.

Default router order (from `crates/legate-core/rules.json`):

| Job type     | Preference order |
| ------------ | ---------------- |
| planning     | claude, codex, cursor, grok, local |
| review       | claude, codex, cursor, grok, local |
| debugging    | grok, cursor, codex, claude, local |
| refactor     | grok, cursor, codex, claude, local |
| boilerplate  | grok, cursor, codex, claude, local |

A missing, signed-out, switched-off, or resting plan is skipped for the next available one.

## Prerequisites

- **Rust:** stable toolchain with the 2024 edition (**1.85 or later**). CI installs current stable (`dtolnay/rust-toolchain@stable`).
- **Git:** required for worktrees.
- **Desktop (Windows):** [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), MSVC toolchain, `wasm32-unknown-unknown`, [tauri-cli](https://crates.io/crates/tauri-cli) 2.x, and [dioxus-cli](https://crates.io/crates/dioxus-cli) **0.7.10** (the version CI pins).
- **Optional tools:** Claude Code, Codex, Cursor CLI, GitHub CLI, [Ollama](https://ollama.com) or llama-server, `bacon` for the save-on-check loop.

`rusqlite` is built with the `bundled` feature, so you do not need a system SQLite.

## Install

### From this checkout

CLI (Linux, macOS, or Windows):

```bash
cargo build -p legate-cli --release --locked
# binary: target/release/legate
```

Desktop installer (Windows; from the repository root after the UI toolchain is installed):

```bash
cd apps/desktop/src-tauri
cargo tauri build
```

The NSIS installer lands under `target/release/bundle/nsis/`. Windows SmartScreen warns because it is not signed: **More info** → **Run anyway**. Details: [docs/windows.md](docs/windows.md).

`.github/workflows/release.yml` also builds a standalone `legate-cli-windows-x86_64.exe` and the NSIS installer when a `v*.*.*` tag is pushed. Automatic updates in the installed app are compiled off (`UPDATER_ENABLED` is false).

The GitHub “latest” release named **0.1.0** is the previous Electron app, not this tree. Build from this checkout (or a matching `0.2.0-rc.*` tag) for the Rust app.

### Plan CLIs (or local only)

Git, then at least one worker:

| Tool | Windows | macOS / Linux | Sign in |
| ---- | ------- | ------------- | ------- |
| Git | `winget install --id Git.Git -e` | macOS: `xcode-select --install`; Debian/Ubuntu: `sudo apt install git` | — |
| Claude Code | `winget install --id Anthropic.ClaudeCode -e` | `npm install -g @anthropic-ai/claude-code` | `claude auth login` |
| Codex | `npm install -g @openai/codex` | same | `codex login` (ChatGPT account) |
| Cursor CLI | `irm 'https://cursor.com/install?win32=true' \| iex` | `curl https://cursor.com/install -fsS \| bash` | `agent login` |
| GitHub CLI (optional) | `winget install --id GitHub.cli -e` | macOS: `brew install gh`; Debian/Ubuntu: `sudo apt install gh` | `gh auth login` |
| Local | Run [Ollama](https://ollama.com) or llama-server | same | none |

The first start walks you through three steps: how Legate works, connecting your plans, and opening a project. **Settings → Agents → Open setup** shows it again.

![Welcome to Legate: you give an order, agents work side by side, you check and merge](docs/welcome.png)

You sign in to each cloud tool yourself. Legate never sees a password or token. Setup in the desktop app lists these tools and their install commands.

## Configuration

### Data folder

Override with `LEGATE_DATA`. Otherwise:

| Platform | Default |
| -------- | ------- |
| Windows | `%APPDATA%\Legate` |
| macOS | `~/Library/Application Support/Legate` |
| Linux | `$XDG_CONFIG_HOME/Legate` or `~/.config/Legate` |

Files there:

- `settings.json` — project list, per-plan models, lead plan/access, skill folders, prefs
- `orchestrator.sqlite` — jobs, goals, chats, usage, worktrees
- `lead/` — saved lead chats

The desktop app and `legate` share this folder.

### Environment

| Variable | Effect |
| -------- | ------ |
| `LEGATE_DATA` | Data folder (database + settings) |
| `ORCH_WORKTREES` | Worktree root (default `~/.orchestrator/wt`) |
| `ORCH_CWD` | Folder jobs run in when the app does not already have a project |
| `ORCH_LEAD` | Force the lead plan: `claude`, `codex`, `cursor`, `grok`, or `local` |
| `ORCH_RULES` | Path to a router-rules JSON file (otherwise the embedded `rules.json`) |

### `settings.json`

Top-level fields the app reads and writes:

| Field | Meaning |
| ----- | ------- |
| `project` / `projects` | Active project path and the project list |
| `models` | Per-provider model id (`claude`, `codex`, `cursor`, `grok`, `local`) |
| `leadModels` | Optional lead-only model, separate from the worker model |
| `leadEfforts` | Optional lead-only effort per plan (Claude's `--effort`, Codex's `model_reasoning_effort`) |
| `lead` | Default Lead plan id |
| `projectLeads` | The Lead picked per project folder: a plan id or `auto` |
| `leadAccess` | `read`, `edit`, or `full` |
| `skillFolders` | Extra skill directories loaded only into agents Legate starts |
| `prefs` | See below |

`prefs` keys (camelCase, matching the Settings page):

| Key | Default | Meaning |
| --- | ------- | ------- |
| `maxParallel` | rules file (`6`) | Jobs one plan may run at once (`1`–`8`) |
| `terminalFontSize` | `13` | Terminal text size (`10`–`22`) |
| `notify` | `true` | Desktop notification when a job ends while no window is focused |
| `cloneDir` | unset | Folder for GitHub clones |
| `uiScale` | `90` | UI scale percent: `80`, `90`, `100`, `110`, or `120` |
| `usageShows` | `left` | Usage meter: `left` or `used` |
| `leadMode` | `manual` | `manual`, `auto`, or `legit` (LEG IT!) |
| `cursorModels` | `own` | Cursor model picker: `own` or `all` |
| `largeChats` | `ask` | Sending to a large chat from the Claude app or CLI (100K tokens or more): `ask` first or keep it `readonly` |
| `computer` | see [Computer use](docs/computer-use.md) | Screens for jobs: `enabled`, `defaultMode` (`background` or `visible`), `browser` (`auto`, `chrome`, `edge`, or a path), `keepSignIns`, `allowDesktop` (`false`), `pauseOnInput`, `wslDistro`, `maxScreens` (`1`–`8`) |
| `usageCheck` | `true` | Poll live usage |
| `offPlans` | `[]` | Plan ids that must not be checked or routed |
| `localUrl` | `http://127.0.0.1:11434` | Local model server |
| `localModel` | `coder-agent` | Model name (Ollama / OpenAI-compatible; llama-server ignores it) |
| `localSmallModel` | unset | Optional cascade draft model |
| `localNumCtx` | `65536` | Ollama `num_ctx` (`4096`–`262144`) |

## Command line

`legate` is the `legate-cli` binary. It uses the same database as the desktop app.

```
legate [--project <path>] <command>
legate                       open the terminal UI (also: legate ui)
legate status [--json]       each plan, and what is running here
legate plans [--json]        same as status
legate job "<prompt>" [--type planning|debugging|review|refactor|boilerplate]
                            [--worker auto|claude|codex|cursor|grok|local]
                            [--access read|edit|full]
                            [--computer browser|visible-browser|virtual-desktop|my-desktop]
                            [--when-spare] [--json] [--quiet] [--verbose]
legate jobs [--limit N] [--json]
legate spare [--json]        jobs waiting for spare allowance
legate search "<text>" [--limit N] [--json]
legate show <job-id>
legate changes [--json]
legate diff <change-id>
legate proof <change-id> [--json]
legate merge <change-id>
legate discard <change-id> [--yes]
legate pr "<title>" [--body "<text>"]
legate worktree create [name]
legate worktree list
legate worktree path <change-id-or-name>
legate routine list
legate routine run "<name>" [--json] [--quiet] [--verbose]
legate goal "<what should be true>" [--check "<command>"] [--rounds N] [--yes]
legate goals
```

From a checkout:

```bash
cargo run -p legate-cli -- --help
cargo run -p legate-cli -- status
cargo run -p legate-cli -- job "summarize the router" --type review --access read
cargo run -p legate-cli -- goal "cargo test passes" --check "cargo test --workspace --exclude legate-desktop --locked"
```

`--project` selects the git top-level (or the given folder). `legate search` matches words in saved chats and jobs (default limit 30).

`--when-spare` holds a job until a plan is about to reset with allowance left over (the same "at risk" the router reports), then runs it there; the command returns at once and the desktop app keeps the job, across restarts too. Codex reports no quota, so it never has spare allowance. In the app: New task → Background → When → On spare allowance.

## Local models

Point `prefs.localUrl` at the server. `Backend::connect` in `liteagent` probes the URL:

1. Ollama if `/api/version` answers
2. llama-server if `/props` or `/health` answers
3. OpenAI-compatible if `/v1/models` answers

On llama-server, the system prompt and tool list can be saved and restored as a slot prefix (`--slot-save-path`). Ollama has no slot files; the message list is still append-only so Ollama’s own prompt cache can hit. A small model, when set, tries each step and hands hard or invalid steps to the big model.

Local jobs always start a fresh conversation (`resume` is ignored). Shell commands from a local job run in the work folder (`powershell` on Windows, `sh` elsewhere), time out after 60 seconds, and are truncated at 8,000 characters. File writes are jailed to that folder.

Standalone crate notes and a bench binary: [crates/liteagent/README.md](crates/liteagent/README.md).

```bash
cargo test -p liteagent --locked
cargo run -p liteagent --bin liteagent-bench -- --help
```

## Develop

```bash
bacon                         # check on save (see bacon.toml)
cargo test --workspace --exclude legate-desktop --locked
cargo clippy --workspace --exclude legate-desktop --all-targets --locked -- -D warnings
cargo fmt --all --check

# desktop (Windows; in apps/desktop/src-tauri)
# first: cargo install tauri-cli --version "^2" --locked
#        cargo install dioxus-cli --version 0.7.10 --locked
#        rustup target add wasm32-unknown-unknown
cargo tauri dev
cargo tauri build             # NSIS installer

# UI only
cd apps/ui
dx serve                      # Dioxus dev server (Tauri uses port 8080)
dx build --release --platform web

# desktop checks (from the repository root, after building UI assets above)
cargo clippy -p legate-desktop --all-targets --locked -- -D warnings
cargo test -p legate-desktop --locked
```

README screenshots come from the web build with demo data (no personal names or paths):

```bash
cd apps/ui && dx build --release --platform web
cd ../../scripts/readme-shots && npm ci
node capture.mjs          # on Windows: set CHROME_PATH to chrome.exe or msedge.exe first
```

CI (`.github/workflows/rust.yml`) runs format, clippy, and tests on Windows and Ubuntu, wasm browser smokes on Ubuntu, and the desktop crate on Windows after `dx build`. A separate [click-through](.github/workflows/clickthrough.yml) workflow drives the real Windows app.

The UI’s screens only compile for wasm, so `cargo test --workspace` never runs them. Browser smokes:

```bash
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # match wasm-bindgen in Cargo.lock
# needs CHROMEDRIVER, GECKODRIVER, or MSEDGEDRIVER on PATH
cargo test -p legate-ui --target wasm32-unknown-unknown --test app_smoke --test setup_smoke --locked
```

## Codex notes

Background Codex jobs use native `read-only`, `workspace-write`, or explicit full access. Workspace-write also permits shell commands inside the sandbox. On Windows the preview selects the legacy unelevated sandbox backend because ignoring user config otherwise produced read-only jobs on the tested CLI; its network isolation is weaker than MXC. Lead jobs stay read-only unless Auto/LEG IT! raises access, and they use the Legate MCP bridge.

New interactive Codex terminals work. Automatic session restoration after restarting Legate is not supported; use Codex’s own resume picker when needed. Background jobs and worker takeover retain the session ID from Codex events.

## Security (short)

- Cloud workers are the official CLIs you signed in; Legate does not hold their tokens.
- Full access runs shell commands in a job’s worktree without asking — only in folders you trust.
- **Auto** and **LEG IT!** start the lead’s plans without Run. LEG IT! gives editing jobs full access, lets the lead edit the project and run commands, and opens Claude and Cursor terminals with `bypassPermissions` and `--force`, respectively. The first switch to LEG IT! in each window asks for confirmation.
- On Windows and Linux, Legate starts jobs side by side while memory has room and stops the newest running job if free memory drops critically low. The desktop app and the `legate` command both use this guard.
- The lead’s MCP bridge listens on loopback only, with a fresh bearer token each start. So does each job screen’s MCP server, which closes with its screen, and each job’s `legate-tools` server, which reads only that job’s folder and closes when the job ends.
- Computer use runs Legate’s own browser profile, never yours. Driving your own desktop is off until you allow it, pauses while you use the mouse or keyboard, and shows a frame while it runs. Agents hand sign-ins, CAPTCHAs and payments to you.
- The Files panel cannot leave the project or worktree folder.

## Why the name

A legate carried someone else’s authority and answered for how he used it. The repository keeps its first name, `agent-orchestrator`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Before a PR:

```bash
cargo fmt --all --check
cargo clippy --workspace --exclude legate-desktop --all-targets --locked -- -D warnings
cargo test --workspace --exclude legate-desktop --locked
```

## License

MIT
