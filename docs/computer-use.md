# Computer use

A job can work on a screen: open a site, fill in a form, click through a sign-up flow, check a running app. You watch it live in **Screens**, and you can take over at any time.

## Screens

| Screen | What it is | Background | Visible |
| ------ | ---------- | ---------- | ------- |
| **Browser** | Legate's own Chrome or Edge, with a profile of its own (never your everyday one) | Headless: no window, nothing takes focus | An ordinary browser window you can watch |
| **Virtual desktop** | A Linux desktop on a virtual display (Xvfb). On Windows it runs in WSL | Always: no window exists | — |
| **My desktop** | Your own Windows desktop: the agent moves your real mouse and types on your real keyboard | — | Always, with an orange frame while the agent drives |

**In the background** is the default. Nothing appears in front of you and nothing takes focus, so you can keep working. **Visible** is for when you want to see the work in a real window. Either way, the Screens panel streams every open screen live.

A background browser can switch to visible, and back, while it works (**Show window** / **Back to background**). The browser restarts on the same profile and reopens its pages. Signed-in sites stay signed in; a half-filled form does not survive the switch.

## Giving a job a screen

- **The Lead.** Ask for something that needs a screen ("check that the sign-up form on staging works"). The Lead proposes a job with a computer, and each plan card has a **Computer** picker.
- **New task.** For a background job, choose a **Computer**.
- **The command line.** For example:

  ```
  legate job "Open https://example.com and report the heading" --computer browser
  ```

  It takes `browser`, `visible-browser`, `virtual-desktop` or `my-desktop`.

## What the agent gets

Each screen is served to its job's run as an MCP server of its own, called `computer`. It listens on 127.0.0.1 with its own token and goes away when the screen closes. Claude Code, Codex and the Cursor CLI all get it; a worker with a screen gets nothing else from MCP. The server has three tools:

- **`computer`**: see and drive the screen with screenshots, mouse and keyboard. The actions follow Anthropic's computer-use tool: `screenshot`, `left_click`, `double_click`, `type`, `key`, `scroll`, `left_click_drag`, `zoom` and the rest. Every action returns a fresh screenshot. Pictures are at most 1280 pixels on the long side, and coordinates are in the picture.
- **`browser`** (browser screens only): work with the page directly. `snapshot` gives an outline of the page in which every control has a ref (`e12`); `click`, `type`, `select` and `hover` take that ref. There is also `navigate`, `back`, `text`, `find`, `wait_for`, tabs, and answering dialogs. This is faster and surer than pixels.
- **`screen`**: `info`, and `ask_person`. With `ask_person` the agent hands the screen to you with a reason (sign in, a CAPTCHA, a payment, a decision that is yours) and waits until you hand it back. Legate notifies you when no window is focused. On a virtual desktop, a job with full access can also `launch` programs.

## Taking over

**Take over** gives you the screen. The agent's next action waits until you **Hand back** (or ten minutes pass). While you drive, clicks, scrolling and keys in the live view go to the screen, and a browser gets an address bar.

On your own desktop the agent also pauses whenever you touch the mouse or keyboard, and goes on three seconds after you stop. To turn this off, untick **Pause while I use the mouse or keyboard** in Settings.

## Settings, Computer use

| Setting | Default | |
| ------- | ------- | - |
| Jobs may use a computer | on | |
| Screens open | In the background | Or Visible |
| Browser | Chrome, else Edge | Or Chrome, or Edge |
| Keep sites signed in | on | One kept profile, so a site you sign in to stays signed in for later jobs. While one screen uses it, other screens get a fresh profile each |
| Sign in to sites | | Opens Legate's browser in a window to sign in once |
| Virtual desktop | | Shows whether WSL (or Linux) has Xvfb, xdotool and a screenshot tool, and the command that installs them. Legate never installs them for you |
| Jobs may use my desktop | off | |
| Pause while I use the mouse or keyboard | on | |
| Screens at once | 4 | Up to 8 |

These settings are stored under `prefs.computer` in `settings.json`.

## Safety

- The browser's profile is Legate's own: an agent sees only the sites you signed in to inside Legate's screens. Legate never reads or stores cookies or passwords, and no tool returns them.
- An agent may not open browser internals (`chrome://`, `edge://`) or `javascript:` addresses.
- Agents are told never to type passwords, payment details or other secrets, and never to get past a sign-in or a CAPTCHA themselves, but to ask you with `ask_person`.
- Your own desktop is off unless you allow it. While an agent drives it, an orange frame (left out of the agent's screenshots) shows on screen.
- Each screen's MCP server and live view listen on 127.0.0.1 only, behind a random secret, and stop when the screen closes.

## Where things live

- `crates/legate-computer`: the screens (`browser.rs`, `virtual_display.rs`, `desktop.rs`), the hub (`hub.rs`), the MCP tools (`tools.rs`) and the live view (`live.rs`, MJPEG).
- `crates/legate-core/src/computer.rs`: the shared types.
- The orchestrator opens a job's screen before its run starts and closes it when the job ends (`Screens` in `legate-router`).
- `apps/ui/src/components/screens_panel.rs`: the Screens panel.

Tests that start a real browser are ignored by default:

```bash
cargo test -p legate-computer -- --ignored
```
