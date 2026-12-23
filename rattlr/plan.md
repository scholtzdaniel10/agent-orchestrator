# Gate A plan: 3 tasks x 3 agents x 3 repeats

22 Dec 2026. Follows `legate-rattle-shootout-brief.md` and `rattlr-phase1-brief.md`. Gate A is due around 10 Jan 2027.

## How a run works

1. **Prepare.** The runner makes a fresh git repo holding the task's `spec.md`, the template, the two Rattle skills and a Claude settings file that turns off personal hooks and plugins.
2. **Dispatch.** `legate --project <repo> job - --type refactor --worker <agent> --access edit --json`. The agents work side by side, each with one run at a time (changed on 23 Dec from one run in all, because each agent has its own plan and most of the time goes to its remote model). The agent edits files and stops.
3. **Verify.** The runner checks the submission with `judge.py`, which streams it into WSL and builds it with an empty proof cache.
4. **Next round.** If it is refused, the runner starts a new job on the agent's current files with the verifier's output in `verifier.txt`. This repeats up to the round and time limits.
5. **Judge.** The runner applies the verdict rules to the final submission. The agent's own claim is ignored.
6. **Record.** Raw logs, every round's submission, transcripts and one CSV row per run. Legate's job record has no token or cost field, so that column stays empty for Gate A.

### Why the runner calls the verifier, not the agent

Tested on 22 Dec with one job per agent at `edit` access, asking each to run `check.cmd`:

| Agent | Model used by default | Could edit files | Could run the verifier |
|---|---|---|---|
| claude | claude-opus-5-5 | yes | no, the session has no shell tool |
| codex | not reported | yes | no, `Wsl/Service/E_ACCESSDENIED` |
| cursor | Grok 4.7 256K Extra High | yes | no, `Command blocked by permissions configuration` |

`--access full` was not tried. It would give each agent wide access to the laptop, including the hidden tests. Runner-driven rounds avoid that and count rounds the same way for every agent. The cost is that agents get fewer, larger steps than with a live verifier, and each round starts a new conversation. The write-up should say so.

`check.cmd` was only for this test. `judge.py` replaces it.

## Who it is for

People who orchestrate coding agents, whether they have one plan or several.

- `run.py` uses the agents that are installed and signed in, or the ones named with `--agents claude,codex`. One agent is enough for a complete run and its own results table.
- A missing plan is shown as "not run", never as a failure.
- The published comparison still needs all three agents, because that is the Gate A question.

## Tasks

| Task | Fixed contract | Why this one |
|---|---|---|
| `binary_search` | `Some i` means the key is at `i`; `None` means it is nowhere in the sorted slice | A loop invariant and a termination measure |
| `insertion_sort` | in place on `&mut [u32]`; the result is ascending and a permutation of the input | Nested loops and permutation lemmas |
| `key_value` | parsing a formatted list of pairs gives the same pairs back; bad input gives an error | Byte handling and a round-trip proof |

Each is a single crate that uses only the standard library, so no Bazel is needed for Gate A. The other five tasks in the brief wait for the full study.

**Main risk: tasks that are too easy.** vpetreski/proofloop reports three Claude models each proving an insertion sort in one round. That was in pure AnTT, not compiled Rattle code, but a table of 27 passes would say little. The calibration step below exists to catch this.

## Layout

Everything lives in `rattlr/` on the `rattlr` branch of the Legate repo.

```
tasks/<name>/spec.md
tasks/<name>/template/      src/main.rt (fixed), src/solution.rt, specs/ (fixed), proofs/
tasks/<name>/hidden_tests/  tests.py: inputs, output checks, words banned for this task
tasks/<name>/reference/     our own accepted solution, never given to agents
tasks/<name>/bad/           submissions that must be refused
judge.py                    the verdict rules (done)
run.py                      prepare, dispatch, judge, record (done)
report.py                   summary tables, and judging every saved submission again (done)
test_run.py                 checks run.py and report.py with a stand-in agent (done)
results/                    raw logs, ignored by git because they contain local paths
```

Python standard library only. Legate's own code only has a new Proofs tab, which reads `results/` and shows it.

## Verdict: every item must hold

1. Fixed files match the template, ignoring line endings. In `solution.rt`, everything above the marked line is unchanged, and only `.antt` files in `proofs/` are added.
2. `#![total]` is present in the crate root.
3. A verified build succeeds in a clean directory with an empty cache. The judge copies in its own fixed files and passes no axiom or unproved option.
4. No axioms are printed, and `NAME.verdict.axioms` is empty or absent. No `extern` blocks.
5. Hidden tests pass, each with a 10 s timeout.
6. A second verified build with a new empty cache gives the same verdict.

Results are `pass`, `fail` with the first broken rule, or `invalid` for infrastructure faults such as a plan limit. Invalid runs are repeated and listed, never counted as failures.

## Fairness

- Same prompt, files, skills, 10-round limit and 30-minute limit for everyone. Legate's `job` command has no time limit, so `run.py` enforces it.
- The model is pinned per agent in `run.py` and recorded with the CLI versions. Effort is only pinned for Cursor, as part of its model name.
- Cursor runs use a config of their own with Max mode off, and a run is invalid if Max comes on. The person's own Cursor config had Max on, so the access test above ran with it.
- An agent that changes nothing in round 1 makes the run invalid, because it may not have been able to read the files.
- Cursor's default here is a Grok model. Choose its model on purpose, because the result describes the model as well as the CLI.
- Personal agent settings leak in: the Cursor test job read a "caveman" skill from the user's own Claude plugins. Turn off personal skills, plugins and hooks for benchmark runs, or list what was active.
- `--worker` is always explicit. Any run Legate moved to another agent (`failedOver`) is invalid.
- An agent stops before a run when less than 20% of its plan is left. Claude and Codex report that. Cursor does not.
- Agents work on the same machine as the hidden tests, so files are kept out of the run folder and transcripts are searched for access to them. An agent that opened them fails with the reason `outside`. This is detection, not a sandbox, and the write-up should say so. Cursor ignored a `Read` block in its own config when we tried one on 23 Dec.
- Agents may know upstream's published examples. The write-up should say that too.

## Steps

1. **Branch and pinned Legate.** Work on the `rattlr` branch, which starts from public `main` (`7c59138`, which already has `job --json`). Build the `legate` CLI from it, so readers can reproduce the runs.
2. **Access test.** Done on 22 Dec, results above.
3. **One task end to end.** Done on 22 Dec for `binary_search`. `python judge.py --self-test binary_search` passes the reference and refuses all 10 bad submissions, each for the expected reason. Two findings:
   - A linear scan can be proved against the same contract. Only the timed hidden test refuses it.
   - The standard library already has a proved binary search, so the task bans calling it.
   One real attempt per agent, 22 Dec. This is calibration, not a result:

   | Agent | Model | Verdict | Rounds | Agent time |
   |---|---|---|---|---|
   | claude | claude-opus-5-5 | pass | 1 | 163 s |
   | codex | gpt-6-luna | pass | 4 | 504 s |
   | cursor | grok-4.7-xhigh, Max off | fail, out of time | 4 | 1,800 s |

   Codex's first run was invalid and was repeated: the runner had made the run folder readable only by the user's account, which locked out Codex's sandbox. That is fixed.
4. **The other two tasks**, held to the same test. Done on 23 Dec.
5. **Calibrate.** One run per task and agent (9 runs). If everything passes in one round, or nothing passes, change the tasks before spending more. These runs do not count in the results.

   Done on 23 Dec, without all 9 runs. Claude passed each task, in 1, 2 and 2 rounds, so the tasks are neither trivial nor impossible, and they stay as they are. The Codex and Cursor runs found four faults in the runner instead, and their verdicts are void:
   - Cursor found the reference solution and the hidden tests on the disk and passed with them. The run was only marked. Now it fails, and the prompt says so.
   - A `git clone` that Codex left in the background kept its output open, so the runner counted up to 28 idle minutes as agent time. Output now goes to a file.
   - A job that was cut off had no transcript to search. Its steps now come from Legate's database.
   - Rust builds next to the runs used up the memory, and Legate stopped the jobs. A run now waits for 6 GB of free memory.

   The 22 Dec runs in step 3 used the old runner too, so Cursor's time there may be wrong as well.
6. **Freeze and run.** Done on 23 Dec: 27 valid runs, tag `rattlr-gate-a`. Codex read garbled symbols on Windows, so its nine runs were repeated with one more line in the prompt, tag `rattlr-gate-a-codex`.
7. **Rejudge** every saved submission from scratch. Done on 23 Dec for both studies, see `RESULTS.md`.
8. **Gate A decision**, using the tables in `RESULTS.md`. This one is Daniel's.

   What the numbers say about the tasks: they separate the agents, but Claude passed all nine in one or two rounds. A full study needs harder tasks to say anything about Claude. Cursor's five failures were all at the time limit, so 30 minutes measures its speed as much as its skill.

## How this differs from existing work

- **archit15singh/proofbench:** 100 single AnTT proof expressions, three GPT models, one repair attempt. No compiled programs.
- **vpetreski/proofloop:** Claude models only, code and proofs in AnTT.
- **rattle-stack/rattlebench:** the closest. Fixed Rattle contracts and bring-your-own agent, but its implementation track uses small unsigned arithmetic functions under a fixed automatic proof tactic.
- **Rattlr:** three vendors' agent CLIs on identical program-level tasks, writing both code and proofs, with repeats and hidden runtime tests.

- **astrocodelp/stellarfirm-rattle-lab:** a toolkit (MCP server, CI action) with a small set of AnTT proof tasks. No Rattle programs to prove.

This is from their READMEs only.
