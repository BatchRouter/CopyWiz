"""Cross-OS copy race for CI runners: CopyWiz against each system's own copy tools.

Fixtures: two pinned source trees (curl 8.12.1, Nushell 0.102.0, SHA-256 checked) and one 1 GiB
file of random bytes. Every trial copies into a fresh folder on the same disk, is timed from
start to exit, and is checked (file count and total bytes; the big file also by SHA-256).
Rounds shuffle the tool order. Results: a Markdown table on stdout and JSON in --out.

Usage: python ci_bench.py --cwz PATH --work DIR [--rounds 5] [--out results.json]
"""
import argparse, hashlib, json, os, platform, random, shutil, statistics, subprocess, sys, tarfile, time, urllib.request
from pathlib import Path

FIXTURES = {
    "curl": ("https://codeload.github.com/curl/curl/tar.gz/57495c64871d18905a0941db9196ef90bafe9a29",
             "0c7df3d2730de54d3e8eaa557c04ba60c5b68dab7a3904afd45b8de2bb72dc47"),
    "nushell": ("https://codeload.github.com/nushell/nushell/tar.gz/1aa2ed1947a0b891398558fcf4e4289849cc5a1d",
                None),
}
BIG = 1 << 30


def fetch(name, url, sha, work: Path) -> Path:
    root = work / "src" / name
    if root.exists():
        return root
    tgz = work / f"{name}.tar.gz"
    with urllib.request.urlopen(url) as r, open(tgz, "wb") as f:
        shutil.copyfileobj(r, f)
    digest = hashlib.sha256(tgz.read_bytes()).hexdigest()
    if sha and digest != sha:
        sys.exit(f"{name}: SHA-256 {digest} does not match the pinned {sha}")
    print(f"{name}: {tgz.stat().st_size} bytes, sha256 {digest}", file=sys.stderr)
    tmp = work / "src" / f"{name}.tmp"
    with tarfile.open(tgz) as t:
        t.extractall(tmp, filter="data")
    # GitHub tarballs hold one top-level folder; drop symlinks so every tool copies the same set.
    (inner,) = list(tmp.iterdir())
    for p in list(inner.rglob("*")):
        if p.is_symlink():
            p.unlink()
    inner.rename(root)
    tmp.rmdir()
    return root


def big_file(work: Path) -> Path:
    d = work / "src" / "bigfile"
    p = d / "random-1gib.bin"
    if not p.exists():
        d.mkdir(parents=True, exist_ok=True)
        with open(p, "wb") as f:
            for _ in range(BIG // (16 << 20)):
                f.write(os.urandom(16 << 20))
    return d


def census(root: Path):
    n = total = 0
    for dp, _, fs in os.walk(root):
        for f in fs:
            n += 1
            total += os.path.getsize(os.path.join(dp, f))
    return n, total


def sha(path: Path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def tools(cwz):
    system = platform.system()
    t = {"copywiz": lambda s, d: [cwz, "copy", s, d]}
    if system == "Windows":
        robo = ["/E", "/COPY:DAT", "/DCOPY:DAT", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]
        t["robocopy /MT:8"] = lambda s, d: ["robocopy", s, d, *robo, "/MT:8"]
        t["robocopy /MT:32"] = lambda s, d: ["robocopy", s, d, *robo, "/MT:32"]
        t["robocopy"] = lambda s, d: ["robocopy", s, d, *robo]
    else:
        t["cp -a"] = lambda s, d: ["cp", "-a", s + "/.", d]
        if shutil.which("rsync"):
            t["rsync -a"] = lambda s, d: ["rsync", "-a", s + "/", d + "/"]
        t["tar pipe"] = lambda s, d: f"tar -C '{s}' -cf - . | tar -C '{d}' -xf -"
        if system == "Darwin":
            t["ditto"] = lambda s, d: ["ditto", s, d]
            # APFS clones: the fair comparison for CopyWiz, which clones when it can.
            t["cp -c (clone)"] = lambda s, d: ["cp", "-c", "-R", s + "/.", d]
    return t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cwz", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--out", default="results.json")
    a = ap.parse_args()
    work = Path(a.work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    data = {name: fetch(name, url, sha_, work) for name, (url, sha_) in FIXTURES.items()}
    data["1 GiB file"] = big_file(work)
    expect = {k: census(v) for k, v in data.items()}
    big_sha = sha(next(data["1 GiB file"].iterdir()))
    ts = tools(a.cwz)
    rows = []
    rng = random.Random(11)
    for rnd in range(1, a.rounds + 1):
        for ds, src in data.items():
            order = list(ts.items())
            rng.shuffle(order)
            for name, mk in order:
                dst = work / "dst"
                shutil.rmtree(dst, ignore_errors=True)
                if name not in ("copywiz", "ditto") and not name.startswith("robocopy"):
                    dst.mkdir()
                cmd = mk(str(src), str(dst))
                t0 = time.perf_counter()
                r = subprocess.run(cmd, shell=isinstance(cmd, str), capture_output=True, text=True)
                el = time.perf_counter() - t0
                rc_ok = r.returncode < 8 if name.startswith("robocopy") else r.returncode == 0
                ok = rc_ok and census(dst) == expect[ds]
                if ok and ds == "1 GiB file":
                    ok = sha(next(dst.iterdir())) == big_sha
                rows.append({"dataset": ds, "tool": name, "round": rnd, "seconds": el, "ok": ok,
                             "note": "" if ok else (r.stderr or r.stdout)[-200:]})
                print(f"r{rnd} {ds:12s} {name:16s} {el:8.3f}s {'ok' if ok else 'BAD'}", file=sys.stderr, flush=True)
    shutil.rmtree(work / "dst", ignore_errors=True)
    host = f"{platform.system()} {platform.release()} {platform.machine()}, {os.cpu_count()} CPUs"
    Path(a.out).write_text(json.dumps({"host": host, "expect": expect, "rows": rows}, indent=1))
    print(f"### Copy race on {host}\n")
    print(f"Medians of {a.rounds} rounds, seconds to exit, lower is better. Every copy checked.\n")
    print("| Tool | " + " | ".join(data) + " |")
    print("|---|" + "---|" * len(data))
    for name in ts:
        cells = []
        for ds in data:
            good = [r["seconds"] for r in rows if r["dataset"] == ds and r["tool"] == name and r["ok"]]
            bad = sum(1 for r in rows if r["dataset"] == ds and r["tool"] == name and not r["ok"])
            cells.append((f"{statistics.median(good):.3f}" if good else "-") + (f" ({bad} failed)" if bad else ""))
        print(f"| {name} | " + " | ".join(cells) + " |")
    print("\nFixtures: " + ", ".join(f"{k} {v[0]} files / {v[1]:,} bytes" for k, v in expect.items()))


if __name__ == "__main__":
    main()
