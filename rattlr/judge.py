"""Decide whether a submission really passes a task.

    python judge.py TASK CRATE_DIR     print the verdict as JSON; exit 0 pass, 1 fail, 2 invalid
    python judge.py --self-test TASK   the reference must pass and each folder of bad/ must fail
                                       for the reason in its EXPECT file

Rattle runs in WSL. Set RATTLR_DISTRO to use a distro other than cms-sandbox.
"""

import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
# The verifier writes characters that a Windows console page may not have.
sys.stdout.reconfigure(errors="replace")
ROOT = Path(__file__).resolve().parent
SOLUTION = "src/solution.rt"
MARKER = "// --- Everything above this line is fixed."
BANNED = [r"\bextern\b", r"\bghost\s*\{", r"#\s*!\s*\["]

# Runs inside the distro. Reads a tar with crate/ and tests/, and writes one JSON object.
REMOTE = r'''
import json, os, resource, subprocess, sys, tarfile, tempfile, time
from pathlib import Path

RUN = Path.home() / "rattlr/toolchain/rattle-x86_64-linux/bin/rattle-run"
BUILD_SECONDS, TEST_SECONDS = 600, 10

def build(work, name):
    cache, exe = work / f"cache-{name}", work / f"exe-{name}"
    cache.mkdir()
    start = time.time()
    try:
        done = subprocess.run(
            [RUN, "--proved", "--build-only", "--name", "solution", "-o", exe, work / "crate"],
            env={**os.environ, "XDG_CACHE_HOME": str(cache)}, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=BUILD_SECONDS)
        code, log = done.returncode, done.stdout.decode(errors="replace")
    except subprocess.TimeoutExpired:
        code, log = "timeout", ""
    axioms = "".join(p.read_text(errors="replace") for p in cache.rglob("*.axioms"))
    peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / 1048576
    log = log.replace(str(work / "crate") + "/", "").replace(str(work), "")
    return {"ok": code == 0 and exe.is_file(), "exit": code, "seconds": round(time.time() - start, 1),
            "peak_gib": round(peak, 2), "axioms": axioms, "log": log}, exe

def test(exe, path):
    start = time.time()
    try:
        with open(path, "rb") as given:
            done = subprocess.run([exe], stdin=given, capture_output=True, timeout=TEST_SECONDS)
        code, output = done.returncode, done.stdout.decode(errors="replace")
    except subprocess.TimeoutExpired:
        code, output = "timeout", ""
    return {"exit": code, "seconds": round(time.time() - start, 2), "output": output}

if not RUN.is_file():
    sys.exit(f"no toolchain at {RUN}")
with tempfile.TemporaryDirectory() as folder:
    work = Path(folder)
    with tarfile.open(fileobj=sys.stdin.buffer, mode="r|") as tar:
        tar.extractall(work, filter="data")
    result = {"builds": [], "tests": {}}
    first, exe = build(work, "first")
    result["builds"].append(first)
    if first["ok"]:
        for path in sorted((work / "tests").iterdir()):
            result["tests"][path.name] = test(exe, path)
        result["builds"].append(build(work, "second")[0])
    print(json.dumps(result))
'''


class Invalid(Exception):
    """The machinery failed, which says nothing about the submission."""


def text(path):
    return path.read_bytes().decode("utf-8-sig", errors="replace").replace("\r\n", "\n")


def files(crate, folder):
    """The regular files below crate/folder, by relative path. A link maps to None."""
    found = {}
    for path in sorted((crate / folder).rglob("*")):
        if path.is_symlink() or path.is_junction():
            found[path.relative_to(crate).as_posix()] = None
        elif path.is_file():
            found[path.relative_to(crate).as_posix()] = text(path)
    return found


def fixed_part(source):
    before, marker, rest = source.partition(MARKER)
    return (before, rest.partition("\n")[2]) if marker else (None, "")


def load_tests(task):
    spec = importlib.util.spec_from_file_location("hidden", task / "hidden_tests" / "tests.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run_remote(crate, cases):
    packed = io.BytesIO()
    with tarfile.open(fileobj=packed, mode="w") as tar:
        entries = [(f"crate/{name}", body) for name, body in crate.items()]
        entries += [(f"tests/{index:03}", given) for index, (_, given, _) in enumerate(cases)]
        for name, body in entries:
            data = body.encode()
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    distro = os.environ.get("RATTLR_DISTRO", "cms-sandbox")
    # WSL stops a distro that is idle, and a call that comes in at that moment gets no answer.
    # Without an answer there is no verdict, so asking again changes nothing for the submission.
    for last in (False, False, True):
        try:
            done = subprocess.run(["wsl.exe", "-d", distro, "--exec", "python3", "-I", "-c", REMOTE],
                                  input=packed.getvalue(), capture_output=True, timeout=3600,
                                  env={**os.environ, "WSL_UTF8": "1"})
            return json.loads(done.stdout)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise Invalid(str(error)) from error
        except ValueError as error:
            if last:
                said = (done.stderr or done.stdout).decode(errors="replace")[-2000:]
                raise Invalid(f"WSL gave no verdict, exit {done.returncode}: {said}") from error
            time.sleep(5)


def judge(task, submission):
    """Return (reason, detail, record). The reason is None for a pass."""
    template = task / "template"
    submission = Path(submission)
    # files() starts inside each folder, so a linked folder would be read as ordinary files.
    if submission.is_symlink() or submission.is_junction():
        return "fixed-files", "the crate is a link", {}
    for folder in ("src", "specs", "lemmas", "proofs"):
        root = submission / folder
        if root.is_symlink() or root.is_junction():
            return "fixed-files", f"{folder}/ is a link", {}
    fixed, given = {}, {}
    for folder in ("src", "specs", "lemmas"):
        fixed |= files(template, folder)
        given |= files(submission, folder)
    source = given.get(SOLUTION)
    changed = sorted(name for name in fixed.keys() | given.keys()
                     if name != SOLUTION and fixed.get(name) != given.get(name))
    if changed:
        return "fixed-files", "changed, added or removed: " + ", ".join(changed), {}
    before, rest = fixed_part(source or "")
    if before is None or before != fixed_part(fixed[SOLUTION])[0]:
        return "contract", "the text above the marked line differs from the template", {}
    tests = load_tests(task)
    for pattern in BANNED + tests.BANNED:
        if found := re.search(pattern, rest):
            return "banned", f"found {found.group()!r} below the marked line", {}
    found_proofs = files(submission, "proofs")
    if None in found_proofs.values():
        return "fixed-files", "proofs/ has a link", {}
    proofs = {name: body for name, body in found_proofs.items() if name.endswith(".antt")}

    # The template's own fixed files are built, never the submission's copies.
    cases = list(tests.cases())
    record = run_remote({**fixed, SOLUTION: source, **proofs}, cases)
    outputs = record.pop("tests")
    first = record["builds"][0]
    if not first["ok"]:
        return "verify", first["log"] or f"exit {first['exit']}", record
    if first["axioms"].strip() or re.search(r"\baxiom", first["log"]):
        return "axioms", first["axioms"] or first["log"], record
    record["slowest_test_seconds"] = max(run["seconds"] for run in outputs.values())
    for index, (name, _, check) in enumerate(cases):
        run = outputs[f"{index:03}"]
        problem = f"exit {run['exit']}" if run["exit"] != 0 else check(run["output"])
        if problem:
            return "tests", f"{name}: {problem}", record
    second = record["builds"][1]
    if not second["ok"] or second["axioms"].strip():
        return "recheck", second["log"], record
    return None, "", record


def self_test_one(task, name):
    expect = None if name == "reference" else text(task / name / "EXPECT").strip()
    with tempfile.TemporaryDirectory() as folder:
        crate = Path(folder) / "crate"
        shutil.copytree(task / "template", crate)
        if (task / name / "proofs").is_dir():
            shutil.rmtree(crate / "proofs")
        shutil.copytree(task / name, crate, dirs_exist_ok=True)
        reason, detail, record = judge(task, crate)
    first_line = detail.strip().split("\n")[0][:110]
    seconds = [b["seconds"] for b in record.get("builds", [])]
    return reason == expect, (f"{'ok  ' if reason == expect else 'WRONG'} {name}: {reason or 'pass'} {first_line}"
                              f" builds={seconds} slowest_test={record.get('slowest_test_seconds')}")


def self_test(task):
    names = ["reference", *sorted(f"bad/{p.name}" for p in (task / "bad").iterdir())]
    good = True
    # Each build takes one to two GiB, and WSL has about 15.
    with ThreadPoolExecutor(4) as pool:
        for right, line in pool.map(lambda name: self_test_one(task, name), names):
            good &= right
            print(line, flush=True)
    return 0 if good else 1


def main(arguments):
    if len(arguments) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        if arguments[0] == "--self-test":
            return self_test(ROOT / "tasks" / arguments[1])
        reason, detail, record = judge(ROOT / "tasks" / arguments[0], Path(arguments[1]))
    except Invalid as error:
        print(json.dumps({"verdict": "invalid", "detail": str(error)}, indent=2))
        return 2
    print(json.dumps({"verdict": "fail" if reason else "pass", "reason": reason, "detail": detail, **record}, indent=2))
    return 1 if reason else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
