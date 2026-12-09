#!/usr/bin/env python3
"""Real OpenCode TTFT/latency comparison and an increasing shared-session sweep."""
import datetime
import json
import math
import os
from pathlib import Path
import statistics
import shutil
import subprocess
import sys
import time

from perf_opencode import ROOT, measure


def distribution(values):
    values = sorted(v for v in values if v is not None)
    if not values:
        return None
    return {"n": len(values), "p50": statistics.median(values),
            "p95": values[math.ceil(.95*len(values))-1], "max": values[-1]}


def metrics(case):
    agent = case.get("agent") or {}
    rounds = {}
    for timing in agent.get("round_timings", []):
        number = timing["round"]
        turns = [t for t in agent["turns"] if t["round"] == number]
        rounds[str(number)] = {
            "wall_ms": timing["wall_ms"],
            "passed": sum(t["passed"] for t in turns), "requests": len(turns),
            "ttft_ms": distribution(t.get("first_text_ms") for t in turns),
            "latency_ms": distribution(t["elapsed_ms"] for t in turns),
            "output_bytes": sum(t["output_bytes"] for t in turns),
            "errors": [t.get("error") for t in turns if not t["passed"]],
        }
    return {"mode": case["mode"], "sessions": case["sessions"],
            "passed": bool(agent.get("passed")) and case["exit_code"] == 0,
            "peak_rss_mib": case["phases"]["all"]["peak_rss_mib"],
            "peak_cpu_one_core": case["phases"]["all"]["peak_rolling_cpu_percent_one_core"],
            "rounds": rounds, "monitor_error": case.get("monitor_error")}


def main():
    directory = ROOT / "test-results" / ("concurrency-" + datetime.datetime.now().strftime("%Y%m%d-%H%M%S"))
    directory.mkdir(parents=True)
    environment = os.environ.copy()
    config = json.loads((Path.home()/".config/opencode/opencode.json").read_text())
    model = environment.get("LOAD_MODEL") or config.get("model")
    if not model:
        recent = json.loads((Path.home()/".local/state/opencode/model.json").read_text())["recent"][0]
        model = recent["providerID"]+"/"+recent["modelID"]
    environment["OPENCODE_CONFIG_CONTENT"] = json.dumps({"model":model,"permission":{"*":"ask"}})
    environment.update(LOAD_TIMEOUT_SECONDS="180", LOAD_IDLE_SECONDS="3", LOAD_ROUNDS="2",
                       LOAD_CASE_TIMEOUT_SECONDS="420", LOAD_MAX_RSS_MIB="12288")
    report = {"date":datetime.datetime.now().astimezone().isoformat(),
              "model":model,"opencode_version":subprocess.check_output([environment.get("OPENCODE_PATH") or shutil.which("opencode") or "opencode","--version"],text=True).strip(),
              "workload":"barrier-started ACK memory round, then barrier-started ~250-word text round; no tools",
              "limits":{"turn_timeout_s":180,"case_timeout_s":420,"process_tree_rss_guard_mib":12288},
              "cases":[],"summaries":[]}

    def run(mode, count, name):
        case = measure(mode,count,directory/name,environment)
        report["cases"].append(case)
        summary = metrics(case)
        summary["name"] = name
        report["summaries"].append(summary)
        (directory/"report.json").write_text(json.dumps(report,indent=2)+"\n")
        print("METRICS="+json.dumps(summary),flush=True)
        return summary

    if "--cooldown-control" in sys.argv:
        print("Cooling down 75s before a separate 40-session control", flush=True)
        for _ in range(3):
            time.sleep(25)
            print("cooldown tick", flush=True)
        environment.update(LOAD_INTER_ROUND_IDLE_SECONDS="75", LOAD_CASE_TIMEOUT_SECONDS="510")
        report["cooldown_control"] = {"before_s":75,"between_rounds_s":75,"case_timeout_s":510}
        run("shared",40,"cooldown-control-40")
        print("REPORT="+str(directory/"report.json"),flush=True)
        return

    run("shared",1,"baseline-1")
    run("shared",5,"sweep-5")
    # Three comparisons; reverse order in the middle pair to reduce order bias.
    for index, modes in enumerate([("independent","shared"),("shared","independent"),("independent","shared")],1):
        for mode in modes:
            run(mode,10,f"pair-{index}-{mode}-10")
    for count in [20,40]:
        result=run("shared",count,f"sweep-{count}")
        second=result["rounds"].get("2")
        if not result["passed"] or not second or second["ttft_ms"]["p95"]>120000:
            report["stop_reason"]="failure or second-round p95 TTFT above 120s; not evidence of a hardware maximum"
            (directory/"report.json").write_text(json.dumps(report,indent=2)+"\n")
            break
    print("REPORT="+str(directory/"report.json"),flush=True)


if __name__ == "__main__":
    main()
