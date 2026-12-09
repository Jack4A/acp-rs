#!/usr/bin/env python3
"""Sample the release load example and its descendants; macOS/Unix, no extra deps."""
import csv
import datetime
import json
import os
from pathlib import Path
import signal
import shutil
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]


def processes():
    result = subprocess.run(
        ["ps", "-axo", "pid=,ppid=,rss=,time=,comm="],
        capture_output=True, text=True, check=True,
    )
    rows = {}
    for line in result.stdout.splitlines():
        parts = line.split(None, 4)
        if len(parts) != 5:
            continue
        pid, parent, rss, cpu, command = parts
        seconds = 0.0
        days = 0
        if "-" in cpu:
            day, cpu = cpu.split("-", 1)
            days = int(day)
        for component in cpu.split(":"):
            seconds = seconds * 60 + float(component)
        rows[int(pid)] = (int(parent), int(rss), seconds + days * 86400, command)
    return rows


def summarize(points):
    result = {}
    groups = {p["phase"] for p in points}
    groups.add("all")
    for phase in sorted(groups):
        selected = points if phase == "all" else [p for p in points if p["phase"] == phase]
        duration = sum(p["interval_s"] for p in selected)
        rolling = []
        for end in selected:
            window = [p for p in points if end["time_s"] - 1 <= p["time_s"] <= end["time_s"]]
            span = sum(p["interval_s"] for p in window)
            if span >= 0.8:
                rolling.append(100 * sum(p["cpu_delta_s"] for p in window) / span)
        result[phase] = {
            "duration_s": round(duration, 3),
            "mean_cpu_percent_one_core": round(100 * sum(p["cpu_delta_s"] for p in selected) / duration, 2),
            "peak_rolling_cpu_percent_one_core": round(max(rolling, default=0), 2),
            "mean_rss_mib": round(sum(p["rss_mib"] * p["interval_s"] for p in selected) / duration, 2),
            "peak_rss_mib": round(max(p["rss_mib"] for p in selected), 2),
            "peak_rust_rss_mib": round(max(p["rust_rss_mib"] for p in selected), 2),
            "peak_child_rss_mib": round(max(p["child_rss_mib"] for p in selected), 2),
            "peak_processes": max(p["processes"] for p in selected),
        }
    return result


def measure(mode, count, output, environment):
    output.mkdir(parents=True)
    with (output / "stdout.log").open("w") as stdout, (output / "stderr.log").open("w") as stderr:
        start = previous = time.monotonic()
        child = subprocess.Popen(
            [str(ROOT / "target/release/examples/load"), mode, str(count), str(output),
             environment.get("OPENCODE_PATH") or shutil.which("opencode") or "opencode", "acp"],
            env=environment, cwd=ROOT, stdout=stdout, stderr=stderr,
        )
        known = {child.pid}
        latest_cpu = {}
        points = []
        last_phase = None
        monitor_error = None
        try:
            while child.poll() is None:
                table = processes()
                alive = known.intersection(table)
                while True:
                    added = {pid for pid, row in table.items() if row[0] in alive} - alive
                    if not added:
                        break
                    alive.update(added)
                known.update(alive)
                delta = 0.0
                for pid in alive:
                    cpu = table[pid][2]
                    delta += max(0, cpu - latest_cpu.get(pid, 0))
                    latest_cpu[pid] = cpu
                now = time.monotonic()
                phase_file = output / "phase.txt"
                phase = phase_file.read_text().strip() if phase_file.exists() else "startup"
                if phase != last_phase:
                    print(f"{mode}/{count}: {phase} ({now-start:.1f}s)", flush=True)
                    last_phase = phase
                rss = sum(table[pid][1] for pid in alive) / 1024
                rust_rss = table.get(child.pid, (0, 0))[1] / 1024
                points.append({"time_s": now-start, "interval_s": now-previous,
                               "phase": phase, "cpu_delta_s": delta,
                               "rss_mib": rss, "rust_rss_mib": rust_rss,
                               "child_rss_mib": rss-rust_rss, "processes": len(alive)})
                previous = now
                if now - start > int(environment.get("LOAD_CASE_TIMEOUT_SECONDS", "300")):
                    monitor_error = "resource probe exceeded case timeout"
                    break
                if rss > float(environment.get("LOAD_MAX_RSS_MIB", "16384")):
                    monitor_error = "test process-tree RSS exceeded configured guard"
                    break
                time.sleep(max(0, 0.25 - (time.monotonic() - now)))
        finally:
            if child.poll() is None:
                # Only terminate this run's process groups, never pre-existing agents.
                for pid in known - {child.pid}:
                    try:
                        pgid = os.getpgid(pid)
                        if pgid != os.getpgrp():
                            os.killpg(pgid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                child.terminate()
                child.wait(timeout=10)
        with (output / "samples.csv").open("w", newline="") as file:
            writer = csv.DictWriter(file, fieldnames=list(points[0]))
            writer.writeheader()
            writer.writerows(points)
        table = processes()
        remaining = sorted(known.intersection(table) - {child.pid})
        agent_path = output / "agent.json"
        agent = json.loads(agent_path.read_text()) if agent_path.exists() else None
        result = {"mode": mode, "sessions": count, "exit_code": child.returncode,
                  "agent": agent, "phases": summarize(points),
                  "monitor_error": monitor_error,
                  "remaining_pids_after_exit": remaining, "sample_count": len(points)}
        (output / "resources.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps({"mode": mode, "sessions": count, "exit": child.returncode,
                          "all": result["phases"]["all"], "remaining": remaining}), flush=True)
        return result


def main():
    date = datetime.datetime.now().astimezone().isoformat()
    destination = ROOT / "test-results" / ("resources-" + datetime.datetime.now().strftime("%Y%m%d-%H%M%S"))
    destination.mkdir(parents=True)
    environment = os.environ.copy()
    config_path = Path.home() / ".config/opencode/opencode.json"
    config = json.loads(config_path.read_text())
    model = config.get("model")
    override = {"permission": {"*": "ask"}}
    if model:
        override["model"] = model
    environment["OPENCODE_CONFIG_CONTENT"] = json.dumps(override)
    metadata = {
        "date": date, "model": model,
        "hardware": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
        "logical_cpus": int(subprocess.check_output(["sysctl", "-n", "hw.logicalcpu"], text=True)),
        "memory_bytes": int(subprocess.check_output(["sysctl", "-n", "hw.memsize"], text=True)),
        "opencode_version": subprocess.check_output([str(Path.home()/".opencode/bin/opencode"), "--version"], text=True).strip(),
        "sample_interval_s": 0.25, "cpu_definition": "100 percent = one core; cumulative ps CPU-time deltas",
        "memory_definition": "sum of sampled RSS of Rust root and descendants, shared pages can be counted repeatedly",
        "workload": "10s idle; concurrent memory ACK round; concurrent 250-word explanation with memory recall; 10s idle",
        "cases": [],
    }
    for mode, count in [("independent", 1), ("independent", 10), ("shared", 10)]:
        metadata["cases"].append(measure(mode, count, destination/f"{mode}-{count}", environment))
        (destination/"report.json").write_text(json.dumps(metadata, indent=2) + "\n")
    print(f"REPORT={destination/'report.json'}", flush=True)
    if any(c["exit_code"] or not c["agent"]["passed"] or c["remaining_pids_after_exit"] for c in metadata["cases"]):
        raise SystemExit("one or more cases failed; inspect report")


if __name__ == "__main__":
    main()
