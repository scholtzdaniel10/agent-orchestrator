# Agents say done. Legate proves it.

Developers use coding agents but do not trust what they hand back. About 84% use AI tools and
about 29–33% trust the output (Stack Overflow 2026); the top complaint is code that is "almost
right". Review is now the slowest step: agent pull requests wait 5.3× longer for a reviewer and are
accepted 32.7% of the time, against 84.4% for human ones (LinearB 2026). Agents also report success
they did not earn: they edit tests, hard-code expected output and say "all tests pass" when they do
not. What reliably helps is a check the agent cannot touch.

Legate is in a position no single-vendor tool is in:

- It owns the worktree and the process, so it can run the checks itself instead of trusting the
  agent's word.
- It knows the base the worktree started from, so it can see every change to the tests.
- It drives several vendors on plans the person already pays for, so a second opinion can come from
  a different vendor without an API bill.

**The pitch:** _Agents say done. Legate proves it. Every change comes with tests Legate ran itself, a
guard on your tests, and a second vendor's review, on the AI plans you already pay for._

This plan builds **Proof** first, then the tools that make agents cheaper and measurably better on big codebases.

---

## 1. Proof (the headline)

Every worktree change gets a **Proof card**, built after an editing job finishes (access `edit` or
`full`) and rebuilt when the worktree changes again.

```
Proof                                              copied to PR ✓
  Asked     Add a --name flag and a test
  Changed   3 files  +41 −8
  Checks    ✓ cargo test (Legate ran it, 38 s)      ✓ cargo clippy
  Tests     ✓ No test was changed or skipped        (or: ⚠ 2 tests edited, 1 skip added)
  Review    ✓ Checked by Codex: LGTM                (or: 2 issues, listed)
```

### 1a. Checks Legate runs itself

- Each project has a **Checks** list next to its setup commands (Settings → Projects). Legate
  suggests one from the project: `cargo test` for `Cargo.toml`, the `test` script for
  `package.json`, `pytest` for `pyproject.toml`/`pytest.ini`, `go test ./...` for `go.mod`. The
  person can edit or clear it.
- When an editing job finishes, Legate runs the checks in that job's worktree with the goal check
  runner (`run_goal_check`: 20 minute limit, 200 KB output cap). The result is stored with the
  change: command, exit code, duration, output tail.
- The agent's own claims are never used. The card says "Legate ran it".
- A check runs again after a later job in the same worktree, or on **Run checks**.

### 1b. Test guard

From `git diff <base>...<worktree>`, Legate lists changes to test files:

- Test files: paths under `tests/`, `test/`, `__tests__/`, `spec/`, and names like `*_test.*`,
  `*.test.*`, `*.spec.*`, `test_*.py`, `*_tests.rs`. Rust inline tests (`#[cfg(test)]` blocks) count
  when the changed lines are inside one.
- Flags: tests **deleted**, tests **edited**, and **skips added** in added lines (`#[ignore]`,
  `.skip(`, `xit(`, `xdescribe(`, `@pytest.mark.skip`, `@unittest.skip`, `t.Skip(`).
- **Added** tests are fine and shown as such.
- When the request asked for test changes (it mentions test, tests, spec), edits are shown, not
  flagged.
- No blocking in the first version: the card says what happened, and Merge asks once when there are
  flags.

### 1c. Second opinion from another vendor

- Vendor groups: Claude, Codex, Cursor (Cursor and Grok share one plan), Local. The reviewer is the
  best-scoring available plan for `review` outside the writer's group. With none, the card says
  "No second opinion: no other plan is available."
- A read-only `review` job with a fixed prompt: the original request, the diff, the check results,
  and "Report problems in this change: bugs, missed cases, tests that do not test the change. Say
  LGTM if there are none. Do not edit files."
- **Settings → Agents → Second opinion:** Off, **Ask** (default: a button on the card, so nothing
  spends allowance by surprise), or Always.

### 1d. Where it shows

- **Review** (beside the terminals) and **Changes**: the card above the diff.
- **Copy proof**: the card as Markdown, for a pull request description. From a terminal:
  `legate pr "<title>" --body "$(legate proof <change-id>)"`.
- **CLI:** `legate proof <change-id>` prints the card; `--json` for scripts.
- **Lead:** reports name the proof ("checks passed, Codex found 1 issue") instead of repeating the
  worker's claims. A report waits up to 30 minutes for Legate's checks on its changes, then goes
  without them.

### Done when

- Unit tests: suggested checks per project type; test-file and skip detection on fixture diffs (Rust,
  TS, Python, Go); reviewer never in the writer's group; the review job is read-only.
- A real run on a throwaway repo: a Grok edit job's card shows Legate's own `cargo test`, the test
  guard, and a Codex or Claude review.
- A planted case: a job that deletes a failing test gets flagged.

---

## 2. The Legate toolkit: scouts instead of whole files

Some projects have files of 40,000 lines or more. An agent that reads one whole loses most of its
context to it, and accuracy drops as irrelevant text piles up ("context rot").

Built: each running job gets its own loopback MCP server, **legate-tools**, that opens only the
folder the job runs in (its worktree for an editing job) and closes when the job ends. Claude Code,
Codex and the Cursor CLI get it next to a screen's `computer` server, with a note on when to use it:

- `outline(path)`: the functions, types and their line ranges in a file, without the bodies.
- `find_symbol(name)` and `references(name)`: where something is defined and used, across the files
  git sees (tracked and new, not ignored).
- `read_symbol(path, name)`: one function or type, not the file around it. `Parent::name` picks a
  method.

The outliner reads Rust, TypeScript/JavaScript, PHP, Go, Python and C-like files with a small
lexer and brace or indent matching, not a parser. Checked on files of 1,700 to 3,400 lines in
Rust, TypeScript and Python: every range starts on its declaration and ends on its closing line.

Not yet: `liteagent` (local models have no MCP client), `diagnostics`, and `run(script)` (Code Mode
in QuickJS: 10 s, 64 MB, no network).

Tested first on the largest file in a real project. Public tests put symbol navigation at 15–66%
fewer tokens; Legate claims a number only after its own bench (below).

## 3. Bench: which model is best on your code

Replay 10–15 past jobs from the project's history against each plan and model, in fresh worktrees,
and score them with the project's own checks (Proof 1a). Show pass rate, time and allowance used per
plan. Run it again when a new model ships. Only possible because Legate drives several vendors on
plans the person already pays for. It also measures what the toolkit saves.

## 4. Warm start and split-file jobs

- **Warm start:** Legate keeps a short project map (modules, how to build and test, the checks) and
  every job starts with it. Lessons from Proof feed it ("the last job skipped tests in X").
- **Big-file guard (built):** the Proof card's Size row, `legate proof` and the Lead's reports name
  each file that had 1,000 lines or more and grew by 300 or more in the change.
- **Split-file jobs (built as an offer):** when a proof names a big file, the Lead's report offers to
  split it into modules, one job per piece, with Proof's checks confirming nothing broke before
  merge. The Lead proposes that plan only when the person asks.

## 5. Spare allowance

A **When spare** queue holds jobs, routines, second opinions and bench runs that run only when a
plan turns `at_risk` (about to reset unused). Codex reports no quota, so it never counts. CLI:
`legate job "…" --when-spare`, `legate spare`.

Built for jobs: the router holds a When spare job outside every plan's queue and checks on its
5-second heartbeat; the first plan that turns `at_risk` takes it (a plan the person chose must be
the one). A held job is not "busy", survives a restart, and an app takes over one whose command line
has exited. In the app: New task → Background → When → On spare allowance. The Lead can mark a
planned job `whenSpare`, and the plan card has the same When choice. Not yet: routines and second
opinions.

---

## Order and size

| Step | Size | State |
| --- | --- | --- |
| 1a + 1b. Checks Legate runs, test guard, Proof card | about 2 days | built |
| 1c. Second opinion from another vendor | about 1 day | built |
| 1d. `legate proof` CLI, Lead reports cite the proof | half a day | built |
| 2. Toolkit: outline, find_symbol, read_symbol | about 3 days | built |
| 3. Bench | about 2 days | next |
| 4. Warm start, big-file guard, split-file jobs | about 2 days | guard and split offer built; warm start not built |
| 5. Spare allowance | about a day | built for jobs |

Each step keeps `cargo fmt`, `clippy -D warnings` and the workspace tests green, and adds tests for
what it changes.

## Sources

Chroma "context rot" benchmark (2025), Stack Overflow 2026 survey (via byteiota, aioapex), LinearB 2026 benchmarks, Harvard study on
review load (via complexdiscovery), Anthropic Code Review launch (TechCrunch), reward-hacking
write-ups (Handshake, digitalapplied, btsavvy), Omnigent docs and reviews, Claude Code, Codex app
and Cursor 3 guides, the token-consumption benchmark and arXiv 2608.13568 on language servers.
