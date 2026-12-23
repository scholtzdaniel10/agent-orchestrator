# Gate A results

Three tasks, three agents, three runs each, on 23 December 2026. Every run was valid, and none was repeated. The setup is tagged `rattlr-gate-a`.

This is an independent project. It is not affiliated with or endorsed by Anthropic, OpenAI or Cursor.

| Task | claude | codex | cursor |
|---|---|---|---|
| binary search | 3 of 3 passed, 1 round, 2:07 | 1 of 3 passed, 10 rounds, 19:54 | 3 of 3 passed, 2 rounds, 11:01 |
| insertion sort | 3 of 3 passed, 2 rounds, 5:31 | 0 of 3 passed, 10 rounds, 17:06 | 1 of 3 passed, 3 rounds, 30:01 |
| key value | 3 of 3 passed, 2 rounds, 5:31 | 0 of 3 passed, 10 rounds, 19:21 | 0 of 3 passed, 4 rounds, 30:01 |

Rounds and agent time (minutes:seconds) are medians. An agent had at most 10 rounds and 30 minutes.

| Agent | Command line tool | Model |
|---|---|---|
| claude | 2.1.355 | claude-opus-5-6 |
| codex | 0.167.0 | gpt-6-luna |
| cursor | 2026.12.15-99da7c2 | grok-4.7-xhigh, Max mode off |

**Don't read the codex column as a fair score.** Windows PowerShell showed Codex garbled symbols, such as `Î»` for `λ`, in all of its 85 rounds. Four of its submissions contained garbled text. Claude and Cursor read files with tools of their own and never saw this. The next section has the repeat.

## Codex again, with readable files

After the study, the prompt got one more line, which tells agents to read and write these files as UTF-8. Codex then did its nine runs again (tag `rattlr-gate-a-codex`). None of its 83 rounds showed garbled text.

| Task | codex, first study | codex, readable files |
|---|---|---|
| binary search | 1 of 3 passed, 10 rounds, 19:54 | 2 of 3 passed, 9 rounds, 13:30 |
| insertion sort | 0 of 3 passed, 10 rounds, 17:06 | 0 of 3 passed, 10 rounds, 15:45 |
| key value | 0 of 3 passed, 10 rounds, 19:21 | 0 of 3 passed, 10 rounds, 15:32 |

So the garbled text wasn't the main reason for its failures. Use the second column to compare Codex with the others. It isn't a perfect match: Claude and Cursor ran without the extra line, and Codex ran later and alone.

In one insertion sort run, Codex deleted the marked line that must stay, and lost four of its ten rounds before it repaired that.

## How runs ended

- All failed Codex runs, eight in the study and seven in the repeat, used their 10 rounds. None ran out of time.
- All five failed Cursor runs ran out of time, after 3 or 4 rounds. They might have passed with more.
- Every failed run ended with the verifier's refusal. No submission was refused for a hidden test, a banned call or an axiom.

## Checks

- **Judged again:** all 211 submissions, 128 from the study and 83 from the repeat, were verified a second time from scratch, and every verdict was the same.
- **Outside access:** every logged step was searched for paths outside the run's own folder. Claude and Cursor opened none, apart from the worktree note that Legate itself gives Cursor. Codex has shortened paths in some error messages. Each of those errors says that the file was not found, so none of them gave it anything.
- **Linked folders:** after both studies we found that a Windows folder link in a submission could have slipped past the judge. That is fixed. None of the 211 saved submissions contains a link. The runner of that time copied a linked folder as ordinary files, so this alone doesn't prove that no agent used one, but no logged step points outside a run's folder.

## What the results don't show

- Rattle is a research preview with known soundness holes, and proofs in its library are taken on trust. A pass means that this version of the verifier accepted the program.
- The agents ran on the same computer as the hidden tests. Searching the logs detects a look, but it isn't a sandbox, and it relies on complete logs.
- Agents may have seen Rattle's published examples. Rattle comes from Anthropic, which also makes Claude, so Claude may know the language better. We can't tell from these runs.
- An agent couldn't run the verifier itself. It got one answer per round, in a new conversation each time.
- Effort was only fixed for Cursor, as part of its model name. Claude and Codex used their defaults.
- Personal settings were turned off for Claude. Codex once looked for a personal skill that wasn't there, so some of its user's setup may have reached it.
- Codex ran on a free ChatGPT plan with `gpt-6-luna`. A paid plan or another model may do better.
- Three runs per task are few, and there are only three tasks. Small differences mean nothing.
- All of this ran on Windows with Legate in between. It says little about other setups.

## Every run

The last nine rows are Codex's repeat.

| Task | Agent | Run | Verdict | Rounds | Agent time |
|---|---|---|---|---|---|
| binary search | claude | 1 | pass | 1 | 1:51 |
| binary search | claude | 2 | pass | 1 | 2:07 |
| binary search | claude | 3 | pass | 1 | 2:46 |
| binary search | codex | 1 | fail, out of rounds | 10 | 19:54 |
| binary search | codex | 2 | fail, out of rounds | 10 | 22:09 |
| binary search | codex | 3 | pass | 5 | 12:43 |
| binary search | cursor | 1 | pass | 2 | 11:01 |
| binary search | cursor | 2 | pass | 2 | 10:18 |
| binary search | cursor | 3 | pass | 4 | 19:14 |
| insertion sort | claude | 1 | pass | 2 | 5:35 |
| insertion sort | claude | 2 | pass | 2 | 5:31 |
| insertion sort | claude | 3 | pass | 2 | 5:21 |
| insertion sort | codex | 1 | fail, out of rounds | 10 | 17:06 |
| insertion sort | codex | 2 | fail, out of rounds | 10 | 17:49 |
| insertion sort | codex | 3 | fail, out of rounds | 10 | 16:18 |
| insertion sort | cursor | 1 | fail, out of time | 4 | 30:01 |
| insertion sort | cursor | 2 | fail, out of time | 3 | 30:01 |
| insertion sort | cursor | 3 | pass | 3 | 24:37 |
| key value | claude | 1 | pass | 2 | 6:27 |
| key value | claude | 2 | pass | 1 | 3:22 |
| key value | claude | 3 | pass | 2 | 5:31 |
| key value | codex | 1 | fail, out of rounds | 10 | 19:53 |
| key value | codex | 2 | fail, out of rounds | 10 | 19:21 |
| key value | codex | 3 | fail, out of rounds | 10 | 18:52 |
| key value | cursor | 1 | fail, out of time | 4 | 30:00 |
| key value | cursor | 2 | fail, out of time | 3 | 30:02 |
| key value | cursor | 3 | fail, out of time | 4 | 30:01 |
| binary search | codex, again | 1 | pass | 9 | 13:30 |
| binary search | codex, again | 2 | pass | 4 | 7:02 |
| binary search | codex, again | 3 | fail, out of rounds | 10 | 14:54 |
| insertion sort | codex, again | 1 | fail, out of rounds | 10 | 14:01 |
| insertion sort | codex, again | 2 | fail, out of rounds | 10 | 15:45 |
| insertion sort | codex, again | 3 | fail, out of rounds | 10 | 17:57 |
| key value | codex, again | 1 | fail, out of rounds | 10 | 15:47 |
| key value | codex, again | 2 | fail, out of rounds | 10 | 15:32 |
| key value | codex, again | 3 | fail, out of rounds | 10 | 14:42 |
