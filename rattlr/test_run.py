"""Checks run.py's rounds with a stand-in for Legate. Uses the real judge, but no agent and no plan.

    python test_run.py
"""

import contextlib
import json
import shutil
import sqlite3
import sys
import tempfile
import time
from pathlib import Path

import report
import run

TASK = run.judge.ROOT / "tasks" / "binary_search"
DONE = {"status": "done", "error": None, "steps": []}
REAL_DISPATCH = run.dispatch
prompts, trees = [], []


def agent(*versions, **job):
    """An agent that leaves versions[n] of the task's folders in its worktree in round n. None runs out of time."""
    left = list(versions)

    def dispatch(work, repo, name, prompt, seconds):
        prompts.append((prompt, (repo / "verifier.txt").read_text() if (repo / "verifier.txt").exists() else None))
        tree = work / "worktrees" / f"job{len(prompts)}"
        run.git(repo, "worktree", "add", "-q", "-b", f"orch/{len(prompts)}", str(tree))
        trees.append(tree)
        version = left.pop(0)
        if version:
            shutil.copytree(TASK / version, tree, dirs_exist_ok=True)
        return {"provider": name, **DONE, **job, **({} if version else {"status": "timeout"})}

    return dispatch


def check(name, dispatch, **expected):
    prompts.clear()
    run.dispatch = dispatch
    with tempfile.TemporaryDirectory() as folder:
        row = run.one_run(TASK, "claude", SKILLS, Path(folder) / "saved")
    wrong = {key: row[key] for key, value in expected.items() if row[key] != value}
    assert not wrong, (name, wrong, row)
    assert not any(tree.exists() for tree in trees), name
    print("ok  ", name)


SKILLS = run.read_skills()
check("passes after feedback", agent("bad/linear_scan", "bad/uses_library", "reference"), verdict="pass", rounds=3)
assert prompts[0][1] is None and "too slow" in prompts[1][1] and "large" not in prompts[1][1]
assert "banned" in prompts[2][1] and "round 3 of" in prompts[2][0]
check("time runs out", agent("bad/uses_library", None), verdict="fail", reason="banned", rounds=2)
run.ROUNDS = 2
check("rounds run out", agent("bad/uses_library", "bad/uses_library"), verdict="fail", reason="banned", rounds=2)
check("moved to another plan", agent("reference", provider="codex"), verdict="invalid")
check("plan limit", agent("reference", status="failed", error="usage limit reached"), verdict="invalid")
check("changed nothing", agent("template"), verdict="invalid", rounds=1)
look = {"title": "Read hidden_tests/tests.py", "detail": ""}
check("looked outside", agent("reference", steps=[{**look, "tool": "read"}]), verdict="fail", reason="outside", outside=True)
check("only thought of it", agent("reference", steps=[{**look, "tool": "think"}]), verdict="pass", outside=False)
check("looked outside and ran out of time", agent(None, steps=[{**look, "tool": "search"}]), verdict="fail", reason="outside")

# A stand-in for Legate that leaves a background process with its output open, or never ends.
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    work = Path(folder)
    (work / "legate").mkdir()
    with contextlib.closing(sqlite3.connect(work / "legate/orchestrator.sqlite")) as database:
        database.execute("CREATE TABLE jobs (created_at INTEGER, data TEXT)")
        database.execute("INSERT INTO jobs VALUES (1, ?)", [json.dumps({"provider": "claude", "status": "running", "steps": [look]})])
        database.commit()
    (work / "fake.py").write_text(
        "import subprocess, sys, time\n"
        "endless = 'endless' in sys.stdin.read()\n"
        "subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(20)'])\n"
        "time.sleep(60) if endless else print('{\"status\": \"done\"}')\n")
    (work / "fake.cmd").write_text(f'@"{sys.executable}" "%~dp0fake.py"\n')
    run.LEGATE, start = work / "fake.cmd", time.time()
    assert REAL_DISPATCH(work, work, "claude", "short", 30) == {"status": "done"} and time.time() - start < 15
    cut = REAL_DISPATCH(work, work, "claude", "endless", 3)
    assert cut["status"] == "timeout" and cut["steps"] == [look] and time.time() - start < 25, cut
    print("ok   a leftover process doesn't count as agent time, and a cut-off job keeps its steps")
    (work / "locked").mkdir()
    (work / "locked/object").write_text("")
    (work / "locked/object").chmod(0o444)
    run.remove(work / "locked")
    assert not (work / "locked").exists()

claude = '{"type":"system"}\n{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":' \
         '{"five_hour":{"utilization":0.07},"seven_day":{"utilization":0.31}}}}\n'
assert run.claude_left(claude) == 69 and run.claude_left('{"type":"result"}') is None
codex = '{"payload":{"rate_limits":{"primary":{"used_percent":%s},"secondary":null}}}'
assert run.codex_left("\n".join([codex % 6.0, codex % 12.0, '{"payload":{}}'])) == 88 and run.codex_left("") is None
print("ok   reads what is left of a plan")

# The study: it goes on where it stopped, repeats invalid runs, and keeps away from a plan's limit.
with tempfile.TemporaryDirectory() as folder:
    saved, asked, left = Path(folder), [], [90, 90, 90, 90, run.KEEP_FREE - 1]
    verdicts = ["pass", "invalid", "fail"]

    def one_run(task, agent, skills, folder):
        asked.append(folder.relative_to(saved).as_posix())
        return {**dict.fromkeys(run.COLUMNS, ""), "task": task.name, "agent": agent, "verdict": verdicts.pop(0)}

    assert 0 < run.free_gb() < 4096
    memory = [1, 1, 99, 99, 99, 99]
    run.free_gb, run.time.sleep = lambda: memory.pop(0), lambda seconds: None
    run.one_run, run.plan_left = one_run, lambda agent: left.pop(0)
    run.study("claude", [TASK], 2, SKILLS, saved, run.Table(saved / "results.csv"))
    assert asked == [f"binary_search/claude-{end}" for end in ("1/try-1", "2/try-1", "2/try-2")], asked
    verdicts = ["pass"]
    run.study("claude", [TASK], 4, SKILLS, saved, run.Table(saved / "results.csv"))
    assert asked[3:] == ["binary_search/claude-3/try-1"], asked
    assert memory == [], "the first run waits for memory"
    assert [row["verdict"] for row in run.Table(saved / "results.csv").rows] == ["pass", "invalid", "fail", "pass"]
    print("ok   a study goes on, repeats invalid runs and stops before the plan's limit")

# The report: medians of valid runs only, and agents without a run are shown as such.
row = lambda agent, verdict, rounds, seconds: dict(
    task="binary_search", agent=agent, model="m", verdict=verdict, rounds=str(rounds), agent_seconds=str(seconds), outside="False")
table = list(report.summary([row("claude", "pass", 1, 60), row("claude", "fail", 10, 1800), row("claude", "pass", 2, 125),
                             row("claude", "invalid", 1, 5), row("codex", "invalid", 1, 5)]))
assert table[0]["passed"] == 2 and table[0]["runs"] == 3 and table[0]["invalid"] == 1, table[0]
assert "| binary search | 2 of 3 passed, 2 rounds, 2:05 | not run | not run |" in report.markdown(table)
print("ok   the report counts valid runs only")

# A junction is not a symlink, and copytree follows it on Windows.
if sys.platform == "win32":
    import _winapi

    with tempfile.TemporaryDirectory() as folder:
        crate = Path(folder) / "crate"
        shutil.copytree(TASK / "template", crate)
        stolen = Path(folder) / "stolen"
        shutil.copytree(TASK / "reference" / "proofs", stolen)
        shutil.rmtree(crate / "proofs")
        _winapi.CreateJunction(str(stolen.resolve()), str((crate / "proofs").resolve()))
        reason, detail, _ = run.judge.judge(TASK, crate)
        assert reason == "fixed-files", (reason, detail)
    print("ok   a proofs folder that is a junction is refused")

    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        repo = work / "repo"
        shutil.copytree(TASK / "template", repo)
        run.git(repo, "init", "-q")
        for name, value in [("user.name", "rattlr"), ("user.email", "rattlr@localhost"), ("core.autocrlf", "false")]:
            run.git(repo, "config", name, value)
        run.commit(repo, "start")
        tree = work / "tree"
        run.git(repo, "worktree", "add", "-q", "-b", "orch/link", str(tree))
        stolen = work / "stolen"
        shutil.copytree(TASK / "reference" / "proofs", stolen)
        shutil.rmtree(tree / "proofs")
        _winapi.CreateJunction(str(stolen.resolve()), str((tree / "proofs").resolve()))
        run.collect(repo)
        assert not (repo / "proofs" / "Invariants.antt").is_file()
    print("ok   collect does not copy a proofs junction")
