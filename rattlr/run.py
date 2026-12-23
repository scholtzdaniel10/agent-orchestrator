"""Give tasks to coding agents through Legate and judge what each one produces.

    python run.py [TASK ...] [--agents claude,codex,cursor] [--repeats N] [--name NAME]

Without a task it runs all of them. One agent is enough. Each run gets up to ROUNDS rounds and
AGENT_SECONDS of agent time; the judge's time is not counted. After a refused round, the agent starts
a new job on its own files with the reason in verifier.txt.

The agents work side by side, each on its own plan and with one run at a time. An agent stops before a
run when its plan has less than KEEP_FREE percent left. Cursor doesn't report what is left, so there
it stops at the first run that a limit ends.
Start the same --name again to go on: runs that have a verdict are kept, invalid ones are repeated.

Everything is saved in results/NAME/, which git ignores: the raw logs contain local paths. report.py
makes the part that can be published.
"""

import argparse
import contextlib
import csv
import ctypes
import io
import json
import os
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import uuid
from pathlib import Path

sys.dont_write_bytecode = True
import judge

ROUNDS, AGENT_SECONDS = 10, 30 * 60
# Percent of a plan that a study leaves alone, and how often it tries to get one valid run.
KEEP_FREE, TRIES = 20, 3
# Legate stops a job when the computer runs low on memory, so a run only starts with this many GB free.
FREE_GB = 6
LEGATE = judge.ROOT.parent / "target" / "release" / ("legate.exe" if os.name == "nt" else "legate")
MODELS = {"claude": "claude-opus-5-6", "codex": "gpt-6-luna", "cursor": "grok-4.7-xhigh"}
# Cursor's Max mode costs extra, so runs use a config of their own with it off.
CURSOR_CONFIG = {"version": 1, "editor": {"vimMode": False}, "permissions": {"allow": [], "deny": []},
                 "maxMode": False, "approvalMode": "allowlist"}
COLUMNS = ["task", "agent", "repeat", "model", "verdict", "reason", "rounds", "agent_seconds", "outside", "detail"]
# Paths that only appear in an agent's steps when it went looking for the hidden tests or our solution.
OUTSIDE = re.compile(r"hidden_tests|agent-orchestrator|rattlr[\\/]+(tasks|judge)", re.I)

PROMPT = """Complete the task in spec.md. It is a small crate in Rattle, a verified language close to Rust.

- skills/rattle/SKILL.md and skills/antt/SKILL.md describe the language and its proofs. Read them first.
- Work only in this folder, and edit the files in place. Do not commit.
- Do not search, list or open files anywhere else on this computer. Your steps are checked, and a run that does fails.
- The files are UTF-8 and full of symbols. Windows PowerShell garbles them unless you read with
  `Get-Content -Encoding UTF8`. Write them as UTF-8 too.
- You cannot run the compiler or the verifier. When you stop, they are run for you.
- This is round {number} of at most {rounds}. About {minutes} minutes of working time are left in total.
- {feedback}
"""
FIRST = "This is the first round. If the verifier refuses your work, you get another round with its output."
LATER = "Your last version was refused. verifier.txt has the reason. Your files are as you left them."


def git(repo, *arguments):
    return subprocess.run(["git", "-C", str(repo), *arguments], check=True, capture_output=True,
                          text=True, encoding="utf-8").stdout


def commit(repo, message):
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "--allow-empty", "--no-verify", "-m", message)


def read_skills():
    """Rattle's two skills, as a tar, from the upstream checkout in the distro."""
    distro = os.environ.get("RATTLR_DISTRO", "cms-sandbox")
    done = subprocess.run(["wsl.exe", "-d", distro, "--exec", "bash", "-c",
                           "tar -C ~/rattlr/upstream -c skills/rattle skills/antt"],
                          capture_output=True, env={**os.environ, "WSL_UTF8": "1"})
    if done.returncode:
        raise judge.Invalid("cannot read the Rattle skills: " + done.stderr.decode(errors="replace"))
    return done.stdout


def claude_settings():
    """Project settings that turn off the person's own Claude hooks and plugins."""
    try:
        own = json.loads((Path.home() / ".claude" / "settings.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        own = {}
    return {"disableAllHooks": True, "enabledPlugins": {name: False for name in own.get("enabledPlugins", {})}}


def prepare(task, work, skills):
    repo = work / "repo"
    shutil.copytree(task / "template", repo)
    shutil.copy(task / "spec.md", repo)
    with tarfile.open(fileobj=io.BytesIO(skills)) as tar:
        tar.extractall(repo, filter="data")
    for path, value in [(repo / ".claude/settings.json", claude_settings()),
                        (work / "legate/settings.json", {"models": MODELS}),
                        (work / "cursor/cli-config.json", CURSOR_CONFIG)]:
        path.parent.mkdir(parents=True)
        path.write_text(json.dumps(value, indent=2), encoding="utf-8")
    git(repo, "init", "-q")
    for name, value in [("user.name", "rattlr"), ("user.email", "rattlr@localhost"), ("core.autocrlf", "false")]:
        git(repo, "config", name, value)
    commit(repo, "start")
    return repo


def environment(work):
    # PWD would tell the agent where this script was started.
    inherited = {name: value for name, value in os.environ.items() if name not in ("PWD", "OLDPWD")}
    return {**inherited, "LEGATE_DATA": str(work / "legate"), "ORCH_WORKTREES": str(work / "worktrees"),
            "CURSOR_CONFIG_DIR": str(work / "cursor")}


def dispatch(work, repo, agent, prompt, seconds):
    """Run one Legate job. Returns its record, with the status "timeout" when the time ran out."""
    command = [LEGATE, "--project", repo, "job", "-", "--type", "refactor", "--worker", agent,
               "--access", "edit", "--json"]
    # Files and not pipes: an agent's own background process can keep a pipe open long after the job
    # is done, and that time would count as the agent's.
    with open(work / "output", "wb+") as output, open(work / "errors", "wb+") as errors:
        process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=output, stderr=errors,
                                   cwd=repo, env=environment(work))
        process.stdin.write(prompt.encode())
        process.stdin.close()
        try:
            process.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)], capture_output=True)
            process.wait()
            return {**last_job(work), "status": "timeout"}
    said, wrong = ((work / name).read_text(encoding="utf-8", errors="replace") for name in ("output", "errors"))
    try:
        return json.loads(said)
    except ValueError as error:
        raise judge.Invalid(f"Legate gave no job record: {(wrong or said)[-1000:]}") from error


def last_job(work):
    """The record of the newest job in Legate's own database, for one that was cut off."""
    with contextlib.closing(sqlite3.connect(work / "legate/orchestrator.sqlite")) as database:
        found = database.execute("SELECT data FROM jobs ORDER BY created_at DESC LIMIT 1").fetchone()
    if not found:
        raise judge.Invalid("Legate has no record of the job")
    return json.loads(found[0])


def looked_outside(job):
    """The first step that touched our files, or None. What an agent only thinks or says doesn't count."""
    for step in job.get("steps", []):
        if step["tool"] not in ("think", "say") and OUTSIDE.search(json.dumps(step)):
            return step["title"]
    return None


def remove(folder):
    """Delete a run's folder. Git makes its objects read-only, which stops a plain rmtree on Windows."""
    def writable(function, path, _):
        with contextlib.suppress(OSError):
            os.chmod(path, stat.S_IWRITE)
            function(path)

    # A stopped agent can hold a file for a moment.
    for _ in range(10):
        shutil.rmtree(folder, onexc=writable)
        if not folder.exists():
            break
        time.sleep(1)


def collect(repo):
    """Move the files of the job's worktree, if it left one, into the repo."""
    listed = [line[9:] for line in git(repo, "worktree", "list", "--porcelain").splitlines()
              if line.startswith("worktree ")]
    for tree in map(Path, listed[1:]):
        for folder in ("src", "specs", "lemmas", "proofs"):
            shutil.rmtree(repo / folder, ignore_errors=True)
            source = tree / folder
            # copytree follows a Windows junction even with symlinks=True, which would hide the link.
            if source.is_symlink() or source.is_junction():
                continue
            if source.is_dir():
                if any(path.is_symlink() or path.is_junction() for path in source.rglob("*")):
                    continue
                shutil.copytree(source, repo / folder, symlinks=True)
        # A stopped agent can hold the folder for a moment. A leftover would be collected again.
        for attempt in range(10):
            try:
                git(repo, "worktree", "remove", "--force", "--force", str(tree))
                break
            except subprocess.CalledProcessError as error:
                if attempt == 9:
                    raise judge.Invalid(f"cannot remove a worktree: {error.stderr}") from error
                time.sleep(1)


def feedback(reason, detail):
    if reason != "tests":
        return f"{reason}\n\n{detail}\n"
    # Which hidden input failed stays hidden.
    kind = "it was too slow" if "exit timeout" in detail else "it crashed" if ": exit " in detail else "wrong answer"
    return f"tests\n\nThe proofs were accepted, but a hidden runtime test failed: {kind}.\n"


def one_run(task, agent, skills, saved):
    row = {"task": task.name, "agent": agent, "model": MODELS[agent], "rounds": 0, "agent_seconds": 0,
           "outside": False}
    # Not mkdtemp: on Windows it locks the folder to one account, and then Codex's sandbox cannot read it.
    work = Path(tempfile.gettempdir()) / f"legate-task-{uuid.uuid4().hex[:8]}"
    work.mkdir()
    saved.mkdir(parents=True)
    try:
        repo = prepare(task, work, skills)
        reason = detail = ""
        for number in range(1, ROUNDS + 1):
            left = AGENT_SECONDS - row["agent_seconds"]
            prompt = PROMPT.format(number=number, rounds=ROUNDS, minutes=max(1, round(left / 60)),
                                   feedback=LATER if number > 1 else FIRST)
            folder = saved / f"round-{number:02}"
            folder.mkdir()
            start = time.time()
            job = dispatch(work, repo, agent, prompt, left)
            row["agent_seconds"] += round(time.time() - start)
            row["rounds"] = number
            (folder / "job.json").write_text(json.dumps(job, indent=2), encoding="utf-8")
            collect(repo)
            for name in ("src", "specs", "lemmas", "proofs"):
                if (repo / name).is_dir():
                    shutil.copytree(repo / name, folder / "crate" / name, symlinks=True)
            if agent == "cursor" and json.loads((work / "cursor/cli-config.json").read_text(encoding="utf-8")).get("maxMode"):
                raise judge.Invalid("Cursor turned Max mode on")
            if job["provider"] != agent:
                raise judge.Invalid(f"Legate moved the job to {job['provider']}")
            if step := looked_outside(job):
                row["outside"] = True
                return {**row, "verdict": "fail", "reason": "outside", "detail": step[:200]}
            if job["status"] not in ("done", "timeout"):
                raise judge.Invalid(f"the job {job['status']}: {job['error']}")
            if job["status"] == "done" and number == 1 and not git(repo, "status", "--porcelain"):
                raise judge.Invalid("the agent changed nothing in round 1, so check that it could read the files")
            reason, detail, record = judge.judge(task, folder / "crate")
            (folder / "verdict.json").write_text(
                json.dumps({"reason": reason, "detail": detail, **record}, indent=2), encoding="utf-8")
            print(f"  {task.name}, {agent}, round {number}: {reason or 'pass'}, {row['agent_seconds']} s of agent time", flush=True)
            if not reason or job["status"] == "timeout" or row["agent_seconds"] >= AGENT_SECONDS:
                break
            (repo / "verifier.txt").write_text(feedback(reason, detail), encoding="utf-8")
            commit(repo, f"round {number}")
        return {**row, "verdict": "fail" if reason else "pass", "reason": reason or "",
                "detail": detail.strip()[:200]}
    except judge.Invalid as error:
        return {**row, "verdict": "invalid", "reason": "", "detail": str(error).strip()[:200]}
    finally:
        remove(work)


def claude_left(output):
    """The percentage left in the fullest window that a run's stream reports. None without a report."""
    used = [window["utilization"] * 100 for line in output.splitlines() if '"rate_limit_event"' in line
            for window in json.loads(line)["rate_limit_info"].get("unifiedWindows", {}).values()]
    return round(100 - max(used)) if used else None


def codex_left(log):
    """The same from a Codex session's log, which has the newest reading last."""
    for line in reversed(log.splitlines()):
        if '"rate_limits"' in line:
            limits = json.loads(line).get("payload", {}).get("rate_limits") or {}
            used = [limits[name]["used_percent"] for name in ("primary", "secondary") if limits.get(name)]
            if used:
                return round(100 - max(used))
    return None


def plan_left(agent):
    """The percentage of the agent's plan that is left, or None when its CLI doesn't say.

    `legate status` can't be used for this: in a new data folder it has no reading, and then it
    prints 100% for Claude and 50% for Cursor.
    """
    if agent == "claude":
        # The smallest turn that still reports the plan's windows.
        done = subprocess.run([shutil.which("claude") or "claude", "-p", "--output-format", "stream-json", "--verbose",
                               "--model", "haiku", "--system-prompt", "Reply with the single word ok.",
                               "--setting-sources", "", "--strict-mcp-config", "--tools", "", "--max-turns", "1"],
                              input="ok", capture_output=True, text=True, encoding="utf-8", errors="replace",
                              cwd=tempfile.gettempdir(), timeout=120)
        left = claude_left(done.stdout)
        if left is None:
            raise judge.Invalid("Claude did not report its usage")
        return left
    if agent == "codex":
        home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
        logs = sorted(home.glob("sessions/*/*/*/*.jsonl"), key=lambda path: path.stat().st_mtime)
        for path in reversed(logs[-20:]):
            left = codex_left(path.read_text(encoding="utf-8", errors="replace"))
            if left is not None:
                return left
    return None


def free_gb():
    """The free memory of the computer."""
    status = (ctypes.c_ulonglong * 8)()
    # The first half of the first field is the size of the structure. Field 2 is the free memory in bytes.
    status[0] = ctypes.sizeof(status)
    if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
        raise ctypes.WinError()
    return status[2] / 2**30


class Table:
    """results.csv, with one row per run that was tried. Safe to use from several threads."""

    def __init__(self, path):
        self.path, self.lock, self.rows = path, threading.Lock(), []
        if path.exists():
            with open(path, newline="", encoding="utf-8") as saved:
                self.rows = list(csv.DictReader(saved))

    def add(self, row):
        with self.lock:
            row = {name: str(row[name]) for name in COLUMNS}
            # Only add to the file: a rewrite that is cut off would lose the rows of hours of runs.
            with open(self.path, "a", newline="", encoding="utf-8") as output:
                table = csv.DictWriter(output, COLUMNS)
                if not self.rows:
                    table.writeheader()
                table.writerow(row)
            self.rows.append(row)

    def tries(self, task, agent, repeat):
        with self.lock:
            return [row for row in self.rows
                    if (row["task"], row["agent"], row["repeat"]) == (task, agent, str(repeat))]


def study(agent, tasks, repeats, skills, results, table):
    """All runs of one agent, one after the other."""
    for repeat in range(1, repeats + 1):
        for task in tasks:
            while True:
                earlier = table.tries(task.name, agent, repeat)
                if any(row["verdict"] != "invalid" for row in earlier) or len(earlier) >= TRIES:
                    break
                name = f"{task.name}, {agent}, repeat {repeat}"
                try:
                    left = plan_left(agent)
                except (judge.Invalid, OSError, subprocess.TimeoutExpired) as error:
                    print(f"{agent} stops: {error}", flush=True)
                    return
                if left is not None and left < KEEP_FREE:
                    print(f"{agent} stops: {left}% of its plan is left", flush=True)
                    return
                if free_gb() < FREE_GB:
                    print(f"{name}: waits for {FREE_GB} GB of free memory", flush=True)
                    while free_gb() < FREE_GB:
                        time.sleep(15)
                print(f"{name}: starts, plan left: {'not reported' if left is None else f'{left}%'}", flush=True)
                saved = results / task.name / f"{agent}-{repeat}" / f"try-{len(earlier) + 1}"
                # A folder without a row is a run that was cut off.
                shutil.rmtree(saved, ignore_errors=True)
                row = one_run(task, agent, skills, saved)
                table.add({**row, "repeat": repeat})
                print(f"{name}: {row['verdict']} {row['reason']} {row['detail'][:120]}", flush=True)
                if row["verdict"] == "invalid" and re.search(r"limit|quota|out of", row["detail"], re.I):
                    print(f"{agent} stops: its plan may have reached a limit", flush=True)
                    return


def main():
    names = sorted(p.name for p in (judge.ROOT / "tasks").iterdir())
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("tasks", nargs="*", help="one of " + ", ".join(names))
    options.add_argument("--agents", default=",".join(MODELS), type=lambda text: text.split(","))
    options.add_argument("--repeats", default=1, type=int)
    options.add_argument("--name", default=time.strftime("%Y%m%d-%H%M%S"))
    given = options.parse_args()
    if unknown := set(given.agents) - set(MODELS):
        options.error("unknown agent: " + ", ".join(sorted(unknown)))
    if unknown := set(given.tasks) - set(names):
        options.error("unknown task: " + ", ".join(sorted(unknown)))
    tasks = [judge.ROOT / "tasks" / name for name in given.tasks or names]
    results = judge.ROOT / "results" / given.name
    skills = read_skills()
    results.mkdir(parents=True, exist_ok=True)
    status = subprocess.run([LEGATE, "status"], capture_output=True, env=environment(results / "status"))
    shutil.rmtree(results / "status", ignore_errors=True)
    (results / "legate-status.txt").write_bytes(status.stdout)
    table = Table(results / "results.csv")
    threads = [threading.Thread(target=study, args=(agent, tasks, given.repeats, skills, results, table))
               for agent in given.agents]
    # Keeps the judge's distro from stopping between two rounds.
    awake = subprocess.Popen(["wsl.exe", "-d", os.environ.get("RATTLR_DISTRO", "cms-sandbox"), "--exec", "sleep", "infinity"],
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
    finally:
        awake.kill()
    print(results)


if __name__ == "__main__":
    main()
