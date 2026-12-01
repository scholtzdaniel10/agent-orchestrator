# Three things only Legate does

Parallel agents in git worktrees are now standard: Claude Code, the Codex app and Cursor 3 all ship
them inside their own vendor. Omnigent (Databricks, June 2026) also drives several CLIs on your
subscriptions. Legate needs reasons to pick it that those don't have. This plan adds three, in the
order they will be built.

**The pitch:** _Legate makes your AI plans last. It spends each plan before it resets, gives every
agent tools that cut tokens, and has a second vendor check every change. Native on Windows._

---

## 1. Spare allowance: work that waits for allowance that would expire

### What exists

The router already scores a plan higher when its allowance is about to reset unused
(`at_risk` in `crates/legate-router/src/usage.rs`: slack ≥ `pace.atRiskSlack` and less than
`pace.atRiskLeft` of the window left, with more than 10% still unused). That only helps a job that
happens to be sent at that moment. If nobody sends one, the allowance is lost.

### What it adds

A **Spare allowance** queue: jobs you would like done, but not at the cost of allowance you need.

- Any routine, job or goal round can be marked **When spare**. Instead of starting, it waits in the
  queue (stored with the jobs, status `waiting-spare`).
- A plan that turns `at_risk` pulls from the queue: the router picks the first queued job whose
  rule order includes that plan, and starts it on that plan only. One job at a time per plan, so a
  plan that recovers is not drained.
- Suggested spare work ships as routines the person can switch on: "Review the last day's commits",
  "Add tests for files changed this week", "Update the README for this week's changes".
- Usage shows it: _"Claude: about 40% will reset unused in 1h 50m. 2 jobs are waiting for spare
  allowance."_ with **Run one now**.
- The CLI: `legate job "…" --when-spare`, and `legate spare` lists the queue.

### Not doing

- No starting work the person did not ask for. Everything in the queue was put there by them.
- No guessing for Codex: it reports no quota, so it never counts as `at_risk`.

### Done when

- Router unit tests: a queued spare job starts on a plan only when it turns `at_risk`, never on a
  plan that is fine, and never two at once on one plan.
- A test copy: a plan forced `at_risk` with a fake reading starts the queued job; the Usage line
  appears.

---

## 2. A second vendor checks every change

### What exists

Review jobs route to Claude first. Routines can follow a finished job of a given type
(`Routine.after` in `crates/legate-lead/src/routines.rs`). Nothing reviews a change by default, and
a review may land on the same vendor that wrote it.

### What it adds

**Cross-check**: when an editing job (access `edit` or `full`) finishes with a change, Legate starts a
read-only review of that change on a **different plan** than the one that wrote it.

- Vendor groups: Claude, Codex, Cursor (Cursor and Grok share a plan, so Grok's work is never
  checked by Cursor), Local. The reviewer is the best-scoring plan for `review` outside the writer's
  group; with none available the change says _"Not cross-checked: no other plan available."_
- The prompt is fixed and short: the original request, the diff, and "Report problems in this
  change: bugs, missed cases, broken tests. Say LGTM if there are none. Do not edit files."
- The result is attached to the change: Review shows **Checked by Claude: 2 issues** with the
  findings above the diff, and Merge asks once if issues were found.
- Settings → Agents: **Cross-check changes**: Off / Ask / Always (default: Ask, which adds a
  **Cross-check** button on each change instead of running on its own, so nothing spends allowance
  by surprise).
- Cross-checks use Spare allowance when the setting says so.

### Done when

- Tests: the reviewer is never in the writer's group; with only one group available the change is
  marked not cross-checked; the review job is read-only.
- A real run: a Grok edit job gets a Claude review attached to its change.

---

## 3. The Legate toolkit: fewer tokens for every agent

### What exists

Workers get no tools from Legate: Claude runs with `--strict-mcp-config` and no config, Codex with
`mcp_servers={}`. Only the Lead gets Legate's MCP bridge. Local models (`liteagent`) have four basic
tools.

### Evidence behind the choice

- Code navigation by symbols (language servers, tree-sitter code graphs) cut agent tokens 15–66%
  in the more careful public tests (Serena, CodeGraph, Codebase-Memory). Grep-and-read is what
  burns context.
- Code Mode (the model writes one script against a typed API) wins with many tools or
  data-heavy chains, and loses with under about ten tools. So it is a layer on top, not the core.

### What it adds

A per-job MCP server, **legate-tools**, on the same loopback bridge the Lead uses, with a token that
only opens that job's worktree. Given to Claude, Codex, Cursor and Grok workers through each CLI's
own MCP flag, and to `liteagent` directly.

| Tool | What it returns |
| --- | --- |
| `outline(path)` | The symbols in a file (functions, types, methods) with line ranges, from tree-sitter |
| `find_symbol(name)` | Where a symbol is defined, across the worktree |
| `references(name)` | Where it is used |
| `read_symbol(name)` | Just that symbol's source, not the whole file |
| `diagnostics(path)` | Compiler or language-server errors after an edit, when a server is available |
| `run(script)` | Code Mode: a short JavaScript program (QuickJS, through `rquickjs`) calling the tools above plus `read`, `search` and `test`, returning only what the script prints |

- Every call inside a script still appears in Activity as its own step.
- Sandbox: the job's worktree only, 10 s and 64 MB per script, output capped like local shell
  commands, no network.
- A bundled skill (`legate-toolkit`) tells each CLI when the tools beat grep.
- Languages first: Rust, TypeScript/JavaScript, Python (tree-sitter grammars), then more.

### Proof before the claim

A benchmark in `crates/liteagent` style: the same 10 tasks on this repository, each run with and
without legate-tools, on Claude and on Grok, counting turns and tokens from each CLI's own usage
events. The README claims a number only after this runs, and states the method.

### Done when

- Unit tests for each tool on fixture repos (Rust, TS, Python).
- Each CLI lists and calls the tools in a real job.
- The benchmark runs and its result is written to `docs/toolkit-benchmark.md`.

---

## Order and size

| Step | Size | Ships as |
| --- | --- | --- |
| 1. Spare allowance | about a day | its own PR |
| 2. Cross-check | about a day | its own PR |
| 3a. legate-tools: tree-sitter tools for `liteagent` + benchmark harness | 2–3 days | PR |
| 3b. legate-tools over MCP for the CLIs + skill | about 2 days | PR |
| 3c. `run(script)` Code Mode + benchmark result | about 2 days | PR |

Each step keeps `cargo fmt`, `clippy -D warnings` and the workspace tests green, and adds tests for
what it changes.
