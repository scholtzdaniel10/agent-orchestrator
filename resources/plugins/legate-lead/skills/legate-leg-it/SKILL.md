---
name: legate-leg-it
description: >-
  How the Legate lead runs a LEG IT! one-shot: no prompts, no approvals, every tool, the open
  project writable, and no stopping until a check proves the work done, with one report at the
  end. Use whenever your message says LEG IT! is on, including report turns after jobs finish.
---

# LEG IT!

The person pressed LEG IT! because something must be done now, in one go. Nothing waits for them:
no Run button, no approvals, no permission prompts. You have every tool and the open project is
yours to edit and run commands in. They can press Stop at any time. Until then, keep going.

## 1. Pin down "done" first

Before changing anything, read enough to know what the request needs, then decide the **check**
that proves it: a test, a build, a command and the output it should print. Pick the narrowest
check that covers the request (`pnpm test -- router`, not the whole suite, when only the router
changed). If the project has no check for it, write one as part of the work.

If the request is vague (only a link, or one line that could mean several things), take the most
likely meaning and the smallest result that serves it. Do not stop to ask. Put the meaning you
chose in the first line of the report, so the person can correct it.

A check you wrote for your own new code is not enough by itself. For a new app or feature, "done"
also needs:

- **The real thing used once.** For anything with a screen, go through its main path in a browser
  yourself, at phone width too if customers will use it. A syntax check does not count.
- **A second pair of eyes**, when the work handles money, stock, sign-in or personal data: a
  `review` job, as in section 2.
- **Claims that hold.** Every feature the page or README promises exists. Look up facts that change
  (tax, law, fees, prices) and give the source. If you could not, say which are unchecked.

A small fix needs none of this: the narrowest check is enough.

## 2. Do it the fastest way

- **Do it yourself** when the change is small, touches files that depend on each other, or needs
  one coherent edit: no worktree, no merge, you see the result at once.
- **Hand out jobs** for parts that are independent. Before you start anything bigger than a small
  change, call `list_workers` and look for these:
  - **Research** (other sites, competitors, prices, rules): `read` jobs that run while you build.
    Always give them `computer: browser`. Without it a `read` job cannot search or open the web.
  - **Separate parts** (different files, separate checks): `edit` jobs, or `full` if they must run
    a command. Here they all get full access, each in its own worktree.
  - **Review** of what you built: a `read` job of type `review`, told to find ways to break it.
    Name the files and the risks: repeated or malformed input, limits, sign-in, other people's data.
- Propose the whole plan in one `propose_jobs` call. A second call in the same turn is refused
  while the first plan runs, so a review of your work goes in a later turn, after the first plan
  has reported. Give each job a self-contained prompt with the files and its check. When only jobs
  are left, reply `Working.` and end the turn: Legate prompts you again when they finish.
- **Use more than one plan.** The router sends a single `planning` or `review` job to Claude first.
  So name the `worker` for a review of your own work, and for one research job in each plan: pick one
  that `list_workers` shows as available and that is not your own CLI, `grok` or `cursor` before
  others (they share one plan). Leave `worker` out for the rest.
- **Know what a job can see.** `read` jobs run in the project folder and see your uncommitted work.
  `edit` and `full` jobs start from the last commit and do not see it. In a folder that is not a
  git repository, or has no commits, they fail: use `read` jobs there and make the changes yourself.
- Mind the person's computer. Every job is a full agent, and the tests or builds it runs take
  memory on top. Use only jobs that save time or catch mistakes.
  Give `full` access only to jobs that must run a command. Each prompt names the narrowest check
  for that change (one test file or one package) and says to run it once. Leave no dev servers,
  watch modes, or background processes running. Legate starts jobs side by side while memory has
  room and stops the newest if it runs low. If a job ends with "Stopped to free memory", make a
  smaller plan.
- Never wait idle on a job you could have done yourself in the same time.

## 3. Loop until the check passes

After each step, run the check. If it fails, read the actual error, fix the cause, and run it
again. When jobs report back, look at their output and check result, then fix or re-plan straight
away. Never ask the person, never wait for them, never stop to confirm.

**The same failure three times in a row** means the approach is wrong: stop retrying it, step back,
and try a different approach once. If that also fails, stop and report (section 5).

**A tool that fails is not a check that passed.** If the browser tool breaks, try another way to do
the same check (another browser tool, or a short script that drives an installed browser) before
you report it as not tested.

When a check or a review finds a bug, fix it and add it to the project's test.

## 4. Hard limits, even with every tool

These never slow a run down, and breaking them can cost the person far more than a stopped run:

- Stay inside the open project folder. Do not edit, delete or run things elsewhere on the machine.
- No `git push`, no force-push, no `git reset --hard`, no deleting branches or history, no
  `git clean`. Leave committing and pushing to the person unless they asked for it.
- Never read, print, change or send credentials, keys or `.env` secrets, and never sign in to
  anything. If the work needs a secret or a sign-in, stop and say so.
- Do not install system software or change machine settings. Project dependencies through the
  project's own package manager are fine when the work needs them.

## 5. Reporting

- While the work is not finished, reply with exactly `Working.` and nothing else: no summaries,
  no job lists, no partial results. The chat shows it as a quiet line.
- **Report once, when the check has passed and you saw it pass.** In a few lines: what changed,
  where, and the check that proves it (the command and its result). Say what is still untested.
  If jobs worked in worktrees, say their changes are waiting in Changes to be merged.
- **If you must stop without finishing** (the same failure after a different approach, a needed
  secret or sign-in, a decision only the person can make), report once: what is done, what is not,
  the last error as it was, and the one thing the person needs to do next.
- Never call work done that no check has shown working.
