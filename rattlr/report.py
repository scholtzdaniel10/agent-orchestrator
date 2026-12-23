"""Sum up a study, or check its verdicts again.

    python report.py NAME             write summary.md and summary.csv next to the study's results.csv
    python report.py NAME --rejudge   judge every submission that the study saved once more; exit 1 if
                                      a verdict differs

Neither starts an agent. Invalid runs say nothing about an agent, so the tables only count them.
A median of an even number of runs is the lower middle one, so that it is always a real run.
"""

import csv
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from statistics import median_low

import judge
import run

COLUMNS = ["task", "agent", "model", "runs", "passed", "median_rounds", "median_agent_seconds", "invalid", "outside"]


def summary(rows):
    """One row for each task and agent, also for those that never ran."""
    tasks = sorted({row["task"] for row in rows})
    for task in tasks:
        for agent in run.MODELS:
            mine = [row for row in rows if (row["task"], row["agent"]) == (task, agent)]
            valid = [row for row in mine if row["verdict"] != "invalid"]
            middle = lambda name: median_low(int(row[name]) for row in valid) if valid else ""
            yield {"task": task, "agent": agent, "model": ", ".join(sorted({row["model"] for row in mine})),
                   "runs": len(valid), "passed": sum(row["verdict"] == "pass" for row in valid),
                   "median_rounds": middle("rounds"), "median_agent_seconds": middle("agent_seconds"),
                   "invalid": len(mine) - len(valid), "outside": sum(row["outside"] == "True" for row in valid)}


def markdown(table):
    lines = ["| Task | " + " | ".join(run.MODELS) + " |", "|---" * (len(run.MODELS) + 1) + "|"]
    for task in dict.fromkeys(row["task"] for row in table):
        cells = []
        for row in (row for row in table if row["task"] == task):
            seconds = row["median_agent_seconds"]
            cells.append(f"{row['passed']} of {row['runs']} passed, {row['median_rounds']} "
                         f"round{'' if row['median_rounds'] == 1 else 's'}, {seconds // 60}:{seconds % 60:02}"
                         if row["runs"] else "not run")
        lines.append(f"| {task.replace('_', ' ')} | " + " | ".join(cells) + " |")
    models = (f"{agent}: {model}" for agent in run.MODELS
              for model in {row["model"]: 0 for row in table if row["agent"] == agent and row["model"]})
    return "\n".join([*lines, "", "Rounds and agent time (minutes:seconds) are medians. Models: " + ", ".join(models) + "."]) + "\n"


def rejudge(study):
    """Judge every saved submission again and return how many verdicts differ."""
    saved = sorted(study.glob("*/*/try-*/round-*/verdict.json"))

    def again(path):
        name = path.parent.relative_to(study).as_posix()
        before = json.loads(path.read_text(encoding="utf-8"))["reason"]
        try:
            now = judge.judge(judge.ROOT / "tasks" / name.split("/")[0], path.parent / "crate")[0]
        except judge.Invalid as error:
            now = f"invalid: {error}"
        same = before == now
        change = "" if same else f", now {now or 'pass'}"
        print(f"{'ok  ' if same else 'DIFF'} {name}: {before or 'pass'}{change}", flush=True)
        return same

    with ThreadPoolExecutor(4) as pool:
        same = list(pool.map(again, saved))
    print(f"{sum(same)} of {len(same)} verdicts are the same")
    return len(same) - sum(same) if same else 1


def main(arguments):
    if len(arguments) not in (1, 2) or arguments[1:] not in ([], ["--rejudge"]):
        sys.exit(__doc__)
    study = judge.ROOT / "results" / arguments[0]
    if not (study / "results.csv").is_file():
        sys.exit(f"{study} has no results.csv")
    if arguments[1:]:
        sys.exit(1 if rejudge(study) else 0)
    table = list(summary(run.Table(study / "results.csv").rows))
    with open(study / "summary.csv", "w", newline="", encoding="utf-8") as output:
        writer = csv.DictWriter(output, COLUMNS)
        writer.writeheader()
        writer.writerows(table)
    text = markdown(table)
    (study / "summary.md").write_text(text, encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main(sys.argv[1:])
