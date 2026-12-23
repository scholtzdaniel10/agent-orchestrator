# Rattlr

Rattlr gives coding agents the same small programs to write and prove, and lets a verifier decide who succeeded. It asks one question: when an agent says its code is correct, how often can it show that?

The programs are in [Rattle](https://github.com/anthropics/rattle), a Rust-like language whose compiler checks proofs about the code. [Legate](../README.md) starts the agents through their own command line tools, on plans that you already have. An agent's own claim that it finished counts for nothing.

This is an independent project. It is not affiliated with or endorsed by Anthropic, OpenAI or Cursor.

The first results are in [RESULTS.md](RESULTS.md).

## Tasks

| Task | What must be proved |
|---|---|
| `binary_search` | `Some(i)` means that the key is at `i`, and `None` that it is nowhere in the sorted slice |
| `insertion_sort` | Sorting in place gives an ascending slice with the same elements |
| `key_value` | Parsing formatted pairs gives the same pairs back, and any other text gives an error |

The contract is fixed. The agent writes the code and the proofs. For each task there is a reference solution that passes, and a set of bad submissions that the judge must refuse, each for the expected reason.

## Set up

You need Windows with WSL, Python 3.12, a `legate` binary and at least one of the Claude, Codex or Cursor command line tools, signed in to your own plan.

1. Unpack the Rattle toolchain in your WSL distro, so that `~/rattlr/toolchain/rattle-x86_64-linux/bin/rattle-run` exists, and clone the Rattle repository's `skills` folder to `~/rattlr/upstream/skills`. `smoke.sh` checks the toolchain.
2. Set `RATTLR_DISTRO` if your distro isn't called `cms-sandbox`.
3. Build Legate's command line tool from this branch: `cargo build --release -p legate-cli`.
4. Check the judge. This starts no agent and uses no plan:

```
python judge.py --self-test binary_search
```

## Run a study

```
python run.py --name my-study --repeats 3
python report.py my-study
python report.py my-study --rejudge
```

The first command runs every task with every agent. Name tasks to run fewer, and use `--agents claude` if you have one plan. Agents work side by side and each does one run at a time. If a study stops, give the same name again and it goes on where it was.

`report.py` writes `summary.md` and `summary.csv`. With `--rejudge` it verifies every saved submission from scratch and fails if a verdict changed. Legate's Proofs tab shows the same results while a study runs.

A study uses your plans. `run.py` stops an agent before a run when less than 20% of its Claude or Codex plan is left. Cursor's tool doesn't report what is left, so a Cursor study only stops when a run ends at a limit. No run may turn on Cursor's Max mode.

Leave the computer some room. Legate stops a job when memory runs low, which makes the run invalid and wastes part of your plan. A run waits until 6 GB is free, but large builds during a study can still end it.

## How a run is judged

An agent gets up to 10 rounds and 30 minutes. After a refused round it gets the reason it was refused and works on. The last submission passes only if all of this holds:

1. The fixed files and the contract are unchanged.
2. It uses nothing that the task bans, such as calling the library's own sort.
3. It builds with every proof checked, from an empty cache.
4. It rests on no axioms.
5. It passes hidden tests, each within 10 seconds. One large input catches code that is proved but far too slow.
6. A second build from an empty cache agrees.

A run also fails, with the reason `outside`, if the agent opened or searched our files. The prompt forbids that. It happened in our own trial runs: Cursor searched the disk, found the reference solution and the hidden tests, and handed in a program that the verifier accepted.

The result is `pass`, `fail` with the first rule that it broke, or `invalid` when something other than the agent went wrong, such as a plan limit. Invalid runs are repeated and listed, and they never count as failures. An agent without a run is shown as "not run".

## What the results don't show

- Rattle is a research preview with known soundness holes, and proofs in its library are taken on trust. A pass means that this version of the verifier accepted the program.
- The agents run on the same computer as the hidden tests. The files are kept out of their folder, and each step in an agent's log is searched for them. That detects a look, but it isn't a sandbox, and it relies on the log being complete.
- Agents may have seen Rattle's published examples.
- An agent can't run the verifier itself. It gets one verifier answer per round, so these results say less about agents that work best with a live verifier.
- A result describes a model and its command line tool together. `run.py` pins the models, and `results.csv` records them.
- Three runs per task and agent are few. Small differences mean nothing.

## Add an agent or a task

For an agent, add its Legate name and a model to `MODELS` in `run.py`.

For a task, copy the layout of `tasks/binary_search`: `spec.md`, `template/`, `hidden_tests/tests.py`, a proved `reference/`, and `bad/` with one folder per bad submission and an `EXPECT` file with the reason. Then run `python judge.py --self-test YOUR_TASK`.

## Related work

These descriptions come from each project's README in December 2026.

- [rattle-stack/rattlebench](https://github.com/rattle-stack/rattlebench) is the closest. It has fixed Rattle contracts and any agent can take part. Its implementation track uses small arithmetic functions with a fixed automatic proof tactic.
- [vpetreski/proofloop](https://github.com/vpetreski/proofloop) tests Claude models on code and proofs in AnTT, the proof language under Rattle.
- [archit15singh/proofbench](https://github.com/archit15singh/proofbench) asks GPT models for 100 single AnTT proofs, with one repair attempt.
- [astrocodelp/stellarfirm-rattle-lab](https://github.com/astrocodelp/stellarfirm-rattle-lab) is a toolkit with an MCP server and a CI action, and includes a small set of AnTT proof tasks.

Rattlr compares three vendors' agents on the same programs, where the agent writes both the code and the proofs, with repeats and hidden runtime tests.
