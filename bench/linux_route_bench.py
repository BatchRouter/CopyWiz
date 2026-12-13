"""Copy race on a real Linux machine between two storage locations (SSD, HDD, network share).

Each trial: evict the source files from the page cache with posix_fadvise(DONTNEED) (only these
files, no root, the rest of the system keeps its cache), copy into a fresh destination folder,
time until the tool exits and until `sync -f` has flushed the destination filesystem, then check
file count and total bytes. Rounds shuffle the tool order. Destinations must be inside a folder
whose path contains "cwz-bench" or "zipline-bench"; nothing else is ever deleted.

Usage: python3 linux_route_bench.py --route NAME --src DIR --dst DIR --datasets node movie
         --tool 'cwz 0.4=/path/cwz' --tool 'cwz 0.3=/path/cwz' [--rounds 3] [--out results.jsonl]
DIR/<dataset> must hold each dataset's files.
"""
import argparse, json, os, random, shutil, statistics, subprocess, sys, time
from pathlib import Path


def evict(root: Path):
    for dp, _, fs in os.walk(root):
        for f in fs:
            try:
                fd = os.open(os.path.join(dp, f), os.O_RDONLY)
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
                os.close(fd)
            except OSError:
                pass


def census(root: Path):
    n = total = 0
    for dp, _, fs in os.walk(root):
        for f in fs:
            n += 1
            total += os.path.getsize(os.path.join(dp, f))
    return n, total


def safe_rmtree(p: Path):
    if "cwz-bench" not in str(p) and "zipline-bench" not in str(p):
        sys.exit(f"refusing to delete {p}: not inside a cwz-bench or zipline-bench folder")
    shutil.rmtree(p, ignore_errors=True)
    if p.exists():
        # Some SMB servers refuse to delete files they hide (for example Samba's "hide dot
        # files"); move the leftover aside so the next trial starts with an empty folder.
        aside = p.with_name(f"trash-{time.time_ns()}")
        p.rename(aside)
        print(f"  (could not fully delete {p}; moved it to {aside})", flush=True)


def commands(tools):
    out = {}
    for spec in tools:
        label, _, exe = spec.partition("=")
        out[label] = lambda s, d, exe=exe: [exe, "copy", s, d]
    out["cp -a"] = lambda s, d: ["cp", "-a", s + "/.", d]
    if shutil.which("rsync"):
        out["rsync -a"] = lambda s, d: ["rsync", "-a", s + "/", d + "/"]
    out["tar pipe"] = lambda s, d: f"tar -C '{s}' -cf - . | tar -C '{d}' -xf -"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--route", required=True)
    ap.add_argument("--src", required=True)
    ap.add_argument("--dst", required=True)
    ap.add_argument("--datasets", nargs="+", default=["node", "movie"])
    ap.add_argument("--tool", action="append", default=[])
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--settle", type=float, default=3)
    ap.add_argument("--out", default="results.jsonl")
    a = ap.parse_args()
    src, dst = Path(a.src), Path(a.dst)
    expect = {ds: census(src / ds) for ds in a.datasets}
    cmds = commands(a.tool)
    rng = random.Random(f"{a.route}-3")
    rows = []
    with open(a.out, "a") as log:
        for rnd in range(1, a.rounds + 1):
            for ds in a.datasets:
                order = list(cmds.items())
                rng.shuffle(order)
                for name, mk in order:
                    target = dst / "out"
                    safe_rmtree(target)
                    subprocess.run(["sync", "-f", str(dst)])
                    if name.startswith(("cp", "rsync", "tar")):
                        target.mkdir(parents=True)
                    evict(src / ds)
                    time.sleep(a.settle)
                    cmd = mk(str(src / ds), str(target))
                    t0 = time.perf_counter()
                    r = subprocess.run(cmd, shell=isinstance(cmd, str), capture_output=True, text=True)
                    t1 = time.perf_counter()
                    subprocess.run(["sync", "-f", str(target)])
                    t2 = time.perf_counter()
                    ok = r.returncode == 0 and census(target) == expect[ds]
                    row = {"route": a.route, "dataset": ds, "tool": name, "round": rnd, "exit": t1 - t0,
                           "synced": t2 - t0, "ok": ok, "note": "" if ok else (r.stderr or r.stdout)[-200:]}
                    rows.append(row)
                    log.write(json.dumps(row) + "\n")
                    log.flush()
                    print(f"r{rnd} {ds:6s} {name:10s} exit {t1 - t0:7.2f}s  synced {t2 - t0:7.2f}s  {'ok' if ok else 'BAD ' + row['note']}", flush=True)
    safe_rmtree(dst / "out")
    print(f"\n== {a.route}: medians of {a.rounds} (exit / synced), files {expect}")
    for ds in a.datasets:
        res = []
        for name in cmds:
            good = [r for r in rows if r["dataset"] == ds and r["tool"] == name and r["ok"]]
            bad = sum(1 for r in rows if r["dataset"] == ds and r["tool"] == name and not r["ok"])
            if good:
                res.append((statistics.median(r["exit"] for r in good), statistics.median(r["synced"] for r in good), name, bad))
        for e, s, name, bad in sorted(res):
            print(f"  {ds:6s} {name:10s} {e:7.2f}s / {s:7.2f}s" + (f"  ({bad} failed)" if bad else ""))


if __name__ == "__main__":
    main()
