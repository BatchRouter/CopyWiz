#!/usr/bin/env python3
"""CopyWiz benchmark harness (formerly zipline): same datasets, same rules, every copy tool, results in SQLite.

    python bench.py gen     --data DIR                 # create datasets (once)
    python bench.py run     --data DIR --dst DIR [...] # benchmark every available tool
    python bench.py report  [--db results.db]          # markdown summary of the database
    python bench.py tools                              # which tools are available here

Rules every tool is held to:
  * The destination is deleted before each run (not timed).
  * Source files are read once beforehand, so every tool starts with a warm source cache.
  * wall_s = process start -> process exit. flush_s = time to fsync files >= 1 MiB afterwards
    (data a tool left in the OS write cache). Both are stored.
  * A run only counts if every file arrived with the right size and SHA-256.
  * Fidelity is measured, not assumed: mtime, directory mtime, read-only and hidden attributes,
    and NTFS alternate data streams (Windows).
"""
from __future__ import annotations

import argparse
import concurrent.futures as cf
import datetime as dt
import hashlib
import json
import os
import platform
import random
import shutil
import sqlite3
import stat
import statistics
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_DB = HERE / "results.db"
# The binary benchmarked as tool "zipline" (the v0.1 baseline keeps its old name so the paused
# campaign stays comparable). CWZ_BIN wins; ZIPLINE_BIN is the old name of the same setting.
ZL = Path(os.environ.get("CWZ_BIN") or os.environ.get("ZIPLINE_BIN")
          or Path(os.environ.get("CARGO_TARGET_DIR") or HERE.parent / "target") / "release" / ("cwz.exe" if os.name == "nt" else "cwz"))
IS_WIN = os.name == "nt"
ADS_NAME = "zl_ads"
ADS_DATA = b"alternate-data-stream-payload"

# --------------------------------------------------------------------------------------------
# Datasets
# --------------------------------------------------------------------------------------------

DATASETS = {
    # name: list of (count, min_bytes, max_bytes, files_per_dir)
    "small": {"groups": [(20_000, 256, 64 << 10, 100)], "special": 50},
    "large": {"groups": [(2, 2 << 30, 2 << 30, 1)], "special": 0},
    "mixed": {"groups": [(5_000, 256, 64 << 10, 100), (50, 1 << 20, 32 << 20, 10), (1, 1 << 30, 1 << 30, 1)], "special": 20},
}


def gen_dataset(root: Path, name: str) -> None:
    spec = DATASETS[name]
    ds = root / name
    src = ds / "src"
    if (ds / "manifest.json").exists():
        print(f"[gen] {name}: exists")
        return
    if src.exists():
        rmtree(src)
    rng = random.Random(f"zipline-{name}")
    files = []
    for gi, (count, lo, hi, per_dir) in enumerate(spec["groups"]):
        for i in range(count):
            d = src / f"g{gi}" / f"d{i // (per_dir * 10):03d}" / f"e{(i // per_dir) % 10}"
            d.mkdir(parents=True, exist_ok=True)
            # log-uniform sizes: many tiny files, some bigger ones, like real trees
            size = lo if lo == hi else int(round(lo * (hi / lo) ** rng.random()))
            p = d / f"f{i:06d}.bin"
            write_random(p, size)
            files.append(p)
    # Special files that test fidelity: old mtimes, read-only, hidden, alternate data streams.
    special = spec["special"]
    old = time.time() - 400 * 86400
    for i, p in enumerate(files[: special * 4]):
        os.utime(p, ns=(int(old * 1e9) + i * 1_000_003, int(old * 1e9) + i * 1_000_003))
    if IS_WIN:
        for p in files[:special]:
            set_attr(p, readonly=True)
        for p in files[special: 2 * special]:
            subprocess.run(["attrib", "+H", str(p)], check=True, capture_output=True)
        for p in files[2 * special: 3 * special]:
            with open(f"{p}:{ADS_NAME}", "wb") as f:
                f.write(ADS_DATA)
            os.utime(p, ns=(int(old * 1e9), int(old * 1e9)))
    # Give directories distinctive old mtimes too (deepest first so parents keep theirs).
    dirs = sorted((d for d in src.rglob("*") if d.is_dir()), key=lambda d: -len(d.parts))
    for i, d in enumerate(dirs):
        os.utime(d, ns=(int((old - i) * 1e9), int((old - i) * 1e9)))
    print(f"[gen] {name}: hashing")
    manifest = build_manifest(src)
    (ds / "manifest.json").write_text(json.dumps(manifest))
    print(f"[gen] {name}: {manifest['files']} files, {manifest['bytes'] / 1e9:.2f} GB")


def write_random(p: Path, size: int) -> None:
    with open(p, "wb") as f:
        left = size
        while left:
            n = min(left, 64 << 20)
            f.write(os.urandom(n))
            left -= n


def build_manifest(src: Path) -> dict:
    entries = {}
    dirs = {}
    paths = []
    for root, dnames, fnames in os.walk(src):
        for d in dnames:
            full = Path(root) / d
            dirs[rel(full, src)] = os.stat(full).st_mtime_ns
        for fn in fnames:
            paths.append(Path(root) / fn)
    with cf.ThreadPoolExecutor(16) as ex:
        for p, info in zip(paths, ex.map(file_info, paths)):
            entries[rel(p, src)] = info
    return {
        "files": len(entries),
        "dirs": len(dirs),
        "bytes": sum(e["size"] for e in entries.values()),
        "entries": entries,
        "dir_mtimes": dirs,
    }


def file_info(p: Path) -> dict:
    st = os.stat(p)
    with open(p, "rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    attrs = getattr(st, "st_file_attributes", 0)
    has_ads = False
    if IS_WIN:
        try:
            with open(f"{p}:{ADS_NAME}", "rb") as f:
                has_ads = f.read() == ADS_DATA
        except OSError:
            pass
    return {
        "size": st.st_size,
        "sha256": digest,
        "mtime_ns": st.st_mtime_ns,
        "readonly": bool(attrs & stat.FILE_ATTRIBUTE_READONLY) if IS_WIN else None,
        "hidden": bool(attrs & stat.FILE_ATTRIBUTE_HIDDEN) if IS_WIN else None,
        "ads": has_ads,
    }


def rel(p: Path, root: Path) -> str:
    return p.relative_to(root).as_posix()


def set_attr(p: Path, readonly: bool) -> None:
    mode = os.stat(p).st_mode
    os.chmod(p, (mode & ~stat.S_IWRITE) if readonly else (mode | stat.S_IWRITE))


def rmtree(p: Path) -> None:
    # Safety: this harness only ever deletes inside its own zipline-bench folders.
    if not any(t in str(p.resolve()) for t in ("zipline-bench", "copywiz-bench")):
        raise SystemExit(f"refusing to delete {p}: not inside a copywiz-bench (or older zipline-bench) folder")

    def onexc(func, path, exc):
        try:
            os.chmod(path, stat.S_IWRITE)
            func(path)
        except OSError:
            pass
    if p.exists():
        shutil.rmtree(p, onexc=onexc)


def evict(src: Path) -> None:
    """Drop source files from the Windows file cache without admin rights.

    Opening a file with FILE_FLAG_NO_BUFFERING makes the cache manager flush and purge that
    file's cached pages, so the next tool really reads from the disk (or the NAS).
    `bench.py cachetest` measures whether this works on a given volume.
    """
    if not IS_WIN:
        return
    import ctypes
    from ctypes import wintypes
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.CreateFileW.restype = wintypes.HANDLE
    k32.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                                wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    GENERIC_READ, SHARE_ALL, OPEN_EXISTING = 0x80000000, 0x7, 3
    NO_BUFFERING = 0x20000000
    invalid = wintypes.HANDLE(-1).value
    paths = [os.path.join(r, f) for r, _, fs in os.walk(src) for f in fs]

    def one(p):
        h = k32.CreateFileW("\\\\?\\" + os.path.abspath(p), GENERIC_READ, SHARE_ALL, None, OPEN_EXISTING, NO_BUFFERING, None)
        if h and h != invalid:
            k32.CloseHandle(h)
    with cf.ThreadPoolExecutor(16) as ex:
        list(ex.map(one, paths))


def is_network(path: Path) -> bool:
    if not IS_WIN:
        return False
    import ctypes
    return ctypes.windll.kernel32.GetDriveTypeW(str(path.resolve().anchor)) == 4  # DRIVE_REMOTE


def fresh_remote_copy(ds: Path) -> Path:
    """For a NAS source: make a brand-new copy of src *on the NAS* and return it.

    The Windows SMB client keeps file data in its own cache, and a no-admin process cannot purge
    it. A copy made with CopyFileEx between two paths on the same share is done by the server
    (SMB copy offload), so its bytes never pass through this PC and cannot be in its cache.
    """
    fresh = ds / "fresh"
    rmtree(fresh)
    rc = subprocess.run([str(ZL), "copy", "--no-clone", "--chunk-threshold-mib", "1000000000", "-j", "16",
                         str(ds / "src"), str(fresh)], capture_output=True, text=True).returncode
    if rc != 0:
        raise SystemExit(f"fresh remote copy failed ({rc}) for {ds}")
    return fresh


def warm(src: Path) -> None:
    """Read every source file once so all tools start with the same (warm) cache."""
    paths = [Path(r) / f for r, _, fs in os.walk(src) for f in fs]

    def read(p):
        with open(p, "rb") as f:
            while f.read(8 << 20):
                pass
    with cf.ThreadPoolExecutor(16) as ex:
        list(ex.map(read, paths))


# --------------------------------------------------------------------------------------------
# Tools
# --------------------------------------------------------------------------------------------

@dataclass
class Tool:
    name: str
    variant: str
    license: str
    argv: callable  # (src, dst) -> list[str]
    ok_codes: callable = lambda rc: rc == 0
    needs_dst: bool = False
    exe: str | None = None
    version_cmd: list[str] = field(default_factory=list)

    @property
    def key(self) -> str:
        return f"{self.name}[{self.variant}]"

    def available(self) -> bool:
        return self.exe is None or shutil.which(self.exe) is not None or Path(self.exe).exists()

    def version(self) -> str:
        if not self.version_cmd:
            return platform.version()
        try:
            out = subprocess.run(self.version_cmd, capture_output=True, text=True, timeout=30)
            return (out.stdout or out.stderr).strip().splitlines()[0][:80]
        except Exception as e:  # noqa: BLE001
            return f"unknown ({e})"


ROBO_BASE = ["/E", "/COPY:DAT", "/DCOPY:DAT", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]


def tools() -> list[Tool]:
    zl = str(ZL)
    t = [
        Tool("zipline", "auto", "MIT/Apache-2.0", lambda s, d: [zl, "copy", s, d], exe=zl, version_cmd=[zl, "--version"]),
        Tool("zipline", "no-chunk", "MIT/Apache-2.0", lambda s, d: [zl, "copy", "--chunk-threshold-mib", "1000000000", s, d], exe=zl, version_cmd=[zl, "--version"]),
        Tool("zipline", "verify", "MIT/Apache-2.0", lambda s, d: [zl, "copy", "--verify", s, d], exe=zl, version_cmd=[zl, "--version"]),
        Tool("python-shutil", "copytree", "PSF", lambda s, d: [sys.executable, "-c", "import shutil,sys; shutil.copytree(sys.argv[1], sys.argv[2], dirs_exist_ok=True)", s, d], version_cmd=[sys.executable, "--version"]),
        Tool("rclone", "t32", "MIT", lambda s, d: ["rclone", "copy", s, d, "--transfers", "32", "--checkers", "32", "--multi-thread-streams", "8", "--local-no-check-updated"], exe="rclone", version_cmd=["rclone", "version"]),
    ]
    if IS_WIN:
        robo_ok = lambda rc: rc < 8  # robocopy: 0-7 success, >=8 failure
        t += [
            Tool("robocopy", "single", "Windows built-in", lambda s, d: ["robocopy", s, d, *ROBO_BASE], robo_ok, exe="robocopy"),
            Tool("robocopy", "mt8", "Windows built-in", lambda s, d: ["robocopy", s, d, *ROBO_BASE, "/MT:8"], robo_ok, exe="robocopy"),
            Tool("robocopy", "mt32", "Windows built-in", lambda s, d: ["robocopy", s, d, *ROBO_BASE, "/MT:32"], robo_ok, exe="robocopy"),
            Tool("robocopy", "mt32-J", "Windows built-in", lambda s, d: ["robocopy", s, d, *ROBO_BASE, "/MT:32", "/J"], robo_ok, exe="robocopy"),
            Tool("xcopy", "default", "Windows built-in", lambda s, d: ["xcopy", s, d, "/E", "/I", "/Q", "/H", "/K", "/Y", "/R"], exe="xcopy"),
            Tool("powershell", "Copy-Item", "Windows built-in", lambda s, d: ["powershell", "-NoProfile", "-Command", f"Copy-Item -Path '{s}\\*' -Destination '{d}' -Recurse -Force"], needs_dst=True, exe="powershell"),
        ]
    else:
        t += [
            Tool("cp", "-a", "GPL (coreutils)", lambda s, d: ["cp", "-a", f"{s}/.", d], needs_dst=True, exe="cp", version_cmd=["cp", "--version"]),
            Tool("rsync", "-aHAX", "GPL-3", lambda s, d: ["rsync", "-aHAX", f"{s}/", d], exe="rsync", version_cmd=["rsync", "--version"]),
        ]
    return t


# --------------------------------------------------------------------------------------------
# Measurement
# --------------------------------------------------------------------------------------------

def check(dst: Path, manifest: dict) -> dict:
    entries = manifest["entries"]
    paths = list(entries)

    def one(r):
        p = dst / r
        try:
            return r, file_info(p)
        except OSError:
            return r, None
    with cf.ThreadPoolExecutor(16) as ex:
        got = dict(ex.map(one, paths))
    missing = sum(1 for v in got.values() if v is None)
    wrong = sum(1 for r, v in got.items() if v and (v["size"] != entries[r]["size"] or v["sha256"] != entries[r]["sha256"]))
    present = [(entries[r], v) for r, v in got.items() if v]

    def frac(pred, sel=lambda e: True):
        pool = [(e, v) for e, v in present if sel(e)]
        return round(sum(1 for e, v in pool if pred(e, v)) / len(pool), 4) if pool else None

    dir_ok = dir_n = 0
    for d, mt in manifest["dir_mtimes"].items():
        try:
            dir_n += 1
            dir_ok += os.stat(dst / d).st_mtime_ns == mt
        except OSError:
            pass
    return {
        "files_missing": missing,
        "files_wrong": wrong,
        "content_ok": int(missing == 0 and wrong == 0),
        "mtime_exact": frac(lambda e, v: e["mtime_ns"] == v["mtime_ns"]),
        "dir_mtime_exact": round(dir_ok / dir_n, 4) if dir_n else None,
        "readonly_kept": frac(lambda e, v: v["readonly"], lambda e: e["readonly"]),
        "hidden_kept": frac(lambda e, v: v["hidden"], lambda e: e["hidden"]),
        "ads_kept": frac(lambda e, v: v["ads"], lambda e: e["ads"]),
    }


def flush(dst: Path) -> float:
    t0 = time.perf_counter()
    for r, _, fs in os.walk(dst):
        for f in fs:
            p = os.path.join(r, f)
            try:
                if os.path.getsize(p) >= (1 << 20):
                    fd = os.open(p, os.O_RDWR | getattr(os, "O_BINARY", 0))
                    try:
                        os.fsync(fd)
                    finally:
                        os.close(fd)
            except OSError:
                pass
    return time.perf_counter() - t0


def run_once(tool: Tool, src: Path, dst: Path, manifest: dict) -> dict:
    rmtree(dst)
    dst.parent.mkdir(parents=True, exist_ok=True)
    if tool.needs_dst:
        dst.mkdir()
    argv = tool.argv(str(src), str(dst))
    t0 = time.perf_counter()
    p = subprocess.run(argv, capture_output=True, text=True, errors="replace", timeout=3600)
    wall = time.perf_counter() - t0
    flush_s = flush(dst)
    res = check(dst, manifest)
    res.update(
        exit_code=p.returncode,
        ok=int(tool.ok_codes(p.returncode) and res["content_ok"]),
        wall_s=round(wall, 4),
        flush_s=round(flush_s, 4),
        mb_s=round(manifest["bytes"] / wall / 1e6, 2),
        files_s=round(manifest["files"] / wall, 1),
        stderr_tail=(p.stderr or p.stdout or "")[-500:],
    )
    return res


# --------------------------------------------------------------------------------------------
# Database
# --------------------------------------------------------------------------------------------

SCHEMA = """
CREATE TABLE IF NOT EXISTS machines(
  id INTEGER PRIMARY KEY, fingerprint TEXT UNIQUE, os TEXT, cpu TEXT, logical_cpus INT, ram_gb REAL, json TEXT);
CREATE TABLE IF NOT EXISTS datasets(
  id INTEGER PRIMARY KEY, name TEXT, spec_json TEXT, files INT, dirs INT, bytes INT, UNIQUE(name, spec_json));
CREATE TABLE IF NOT EXISTS tools(
  id INTEGER PRIMARY KEY, name TEXT, variant TEXT, version TEXT, license TEXT, UNIQUE(name, variant, version));
CREATE TABLE IF NOT EXISTS sessions(
  id INTEGER PRIMARY KEY, started TEXT, machine_id INT REFERENCES machines(id), campaign TEXT, route TEXT, phase TEXT,
  src_volume TEXT, dst_volume TEXT, src_media TEXT, dst_media TEXT, cache_state TEXT, notes TEXT);
CREATE TABLE IF NOT EXISTS runs(
  id INTEGER PRIMARY KEY, session_id INT REFERENCES sessions(id), tool_id INT REFERENCES tools(id),
  dataset_id INT REFERENCES datasets(id), rep INT, started TEXT, exit_code INT, ok INT,
  wall_s REAL, flush_s REAL, mb_s REAL, files_s REAL, content_ok INT, files_missing INT, files_wrong INT,
  mtime_exact REAL, dir_mtime_exact REAL, readonly_kept REAL, hidden_kept REAL, ads_kept REAL, stderr_tail TEXT);
CREATE VIEW IF NOT EXISTS run_view AS
  SELECT r.*, t.name AS tool, t.variant, t.version, d.name AS dataset, d.files AS ds_files, d.bytes AS ds_bytes,
         s.campaign, s.route, s.phase, s.src_media, s.dst_media, s.src_volume, s.dst_volume, s.cache_state, m.cpu, m.os
  FROM runs r JOIN tools t ON t.id = r.tool_id JOIN datasets d ON d.id = r.dataset_id
  JOIN sessions s ON s.id = r.session_id JOIN machines m ON m.id = s.machine_id;
"""


def db_open(path: Path) -> sqlite3.Connection:
    con = sqlite3.connect(path)
    con.executescript(SCHEMA)
    return con


def upsert(con, table: str, keys: dict, extra: dict | None = None) -> int:
    where = " AND ".join(f"{k} IS ?" for k in keys)
    row = con.execute(f"SELECT id FROM {table} WHERE {where}", tuple(keys.values())).fetchone()
    if row:
        return row[0]
    cols = {**keys, **(extra or {})}
    cur = con.execute(f"INSERT INTO {table}({','.join(cols)}) VALUES({','.join('?' * len(cols))})", tuple(cols.values()))
    return cur.lastrowid


def machine_info() -> dict:
    info = {"os": f"{platform.system()} {platform.release()} {platform.version()}", "cpu": platform.processor(), "logical_cpus": os.cpu_count()}
    if IS_WIN:
        ps = "(Get-CimInstance Win32_Processor).Name; [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory/1GB,1)"
        out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True).stdout.split("\n")
        info["cpu"] = out[0].strip() or info["cpu"]
        try:
            info["ram_gb"] = float(out[1])
        except (IndexError, ValueError):
            info["ram_gb"] = None
    # Anonymous fingerprint: shareable database without host names.
    info["fingerprint"] = hashlib.sha256(f"{platform.node()}|{info['cpu']}".encode()).hexdigest()[:16]
    return info


def volume_media(path: Path) -> str:
    if not IS_WIN:
        return "unknown"
    drive = str(path.resolve())[:2]
    ps = (f"$l = Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='{drive}'\"; "
          "if ($l.DriveType -eq 4) { 'NAS/SMB ' + $l.ProviderName + ' / ' + $l.FileSystem } else { "
          "$dd = $l | Get-CimAssociatedInstance -ResultClassName Win32_DiskPartition | "
          "Get-CimAssociatedInstance -ResultClassName Win32_DiskDrive | Select-Object -First 1; "
          "$pd = Get-PhysicalDisk | Where-Object FriendlyName -eq $dd.Model | Select-Object -First 1; "
          "\"$($pd.MediaType) $($pd.BusType) $($dd.Model) / $($l.FileSystem)\" }")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True)
    return out.stdout.strip() or "unknown"


# --------------------------------------------------------------------------------------------
# Commands
# --------------------------------------------------------------------------------------------

ROBO_STAGE = ["/E", "/MT:16", "/COPY:DAT", "/DCOPY:DAT", "/R:1", "/W:1", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]


def robocopy(src: Path, dst: Path, *extra: str) -> None:
    rc = subprocess.run(["robocopy", str(src), str(dst), *ROBO_STAGE, *extra], capture_output=True, text=True).returncode
    if rc >= 8:
        raise SystemExit(f"robocopy staging failed ({rc}): {src} -> {dst}")


def cmd_gen(a):
    root = Path(a.data)
    for name in a.datasets:
        gen_dataset(root, name)


def cmd_import(a):
    """Copy real data (a repo, a movie) into a dataset. The original is only read."""
    ds = Path(a.data) / a.name
    src = ds / "src"
    rmtree(ds)
    src.mkdir(parents=True)
    origin = Path(a.source)
    if origin.is_file():
        robocopy(origin.parent, src, origin.name, "/LEV:1")
    else:
        robocopy(origin, src, "/XJ")  # links (pnpm junctions) excluded: link handling is a separate fidelity test
    manifest = build_manifest(src)
    manifest["spec"] = {"kind": "imported", "label": a.label or a.name, "origin_name": origin.name, "links": "excluded"}
    (ds / "manifest.json").write_text(json.dumps(manifest))
    print(f"[import] {a.name}: {manifest['files']} files, {manifest['dirs']} dirs, {manifest['bytes'] / 1e9:.2f} GB")


def cmd_stage(a):
    """Replicate datasets to another disk and prove the copy is identical before using it."""
    for name in a.datasets:
        src_ds, dst_ds = Path(a.from_data) / name, Path(a.to_data) / name
        ref = json.loads((src_ds / "manifest.json").read_text())
        rmtree(dst_ds)
        robocopy(src_ds / "src", dst_ds / "src")
        got = build_manifest(dst_ds / "src")
        bad = [r for r, e in ref["entries"].items()
               if r not in got["entries"] or got["entries"][r]["sha256"] != e["sha256"]]
        if bad or got["files"] != ref["files"]:
            raise SystemExit(f"[stage] {name}: staged copy differs ({len(bad)} files)")
        got["spec"] = ref.get("spec")
        (dst_ds / "manifest.json").write_text(json.dumps(got))
        print(f"[stage] {name} -> {dst_ds}: {got['files']} files verified identical")


def cmd_cachetest(a):
    """Does evict() really force the next read to come from the device?"""
    src = Path(a.data) / a.dataset / "src"
    if a.fresh:
        t0 = time.perf_counter()
        src = fresh_remote_copy(Path(a.data) / a.dataset)
        print(f"fresh server-side copy took {time.perf_counter() - t0:.1f}s")
        paths = [Path(r) / f for r, _, fs in os.walk(src) for f in fs]
        total = sum(p.stat().st_size for p in paths)
        t0 = time.perf_counter()
        for p in paths:
            with open(p, "rb") as f:
                while f.read(8 << 20):
                    pass
        print(f"first read of fresh copy: {total / (time.perf_counter() - t0) / 1e6:,.0f} MB/s "
              f"(1 GbE wire limit is ~118 MB/s; much higher means it came from cache)")
        return
    paths = [Path(r) / f for r, _, fs in os.walk(src) for f in fs]
    total = sum(p.stat().st_size for p in paths)

    def read_all():
        t0 = time.perf_counter()
        for p in paths:
            with open(p, "rb") as f:
                while f.read(8 << 20):
                    pass
        return total / (time.perf_counter() - t0) / 1e6
    warm(src)
    w = read_all()
    evict(src)
    c = read_all()
    print(f"{a.dataset} on {src.anchor}: warm {w:,.0f} MB/s, after evict {c:,.0f} MB/s "
          f"-> eviction {'WORKS' if c < w / 2 else 'NOT effective (cache still hot)'}")


def cmd_tools(a):
    for t in tools():
        print(f"{'yes' if t.available() else ' - '}  {t.key:28} {t.license}")


def cmd_run(a):
    data, dst_root = Path(a.data), Path(a.dst)
    con = db_open(Path(a.db))
    mi = machine_info()
    machine_id = upsert(con, "machines", {"fingerprint": mi["fingerprint"]},
                        {"os": mi["os"], "cpu": mi["cpu"], "logical_cpus": mi["logical_cpus"], "ram_gb": mi.get("ram_gb"), "json": json.dumps(mi)})
    if a.cache != "cold":
        cache_state = "warm-source"
    elif is_network(data):
        cache_state = "cold (fresh server-side copy on the NAS before each run)"
    else:
        cache_state = "cold (noncached-open eviction before each run)"
    session_id = con.execute(
        "INSERT INTO sessions(started, machine_id, campaign, route, phase, src_volume, dst_volume, src_media, dst_media, cache_state, notes) "
        "VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        (now(), machine_id, a.campaign, a.route, a.mode, str(data.resolve().anchor), str(dst_root.resolve().anchor),
         volume_media(data), volume_media(dst_root), cache_state, a.notes),
    ).lastrowid
    con.commit()
    selected = [t for t in tools() if t.available() and (not a.tools or any(s in t.key for s in a.tools))]
    for spec in a.zl or []:
        # --zl "label=C:\path\cwz.exe --flag value": benchmark any CopyWiz build with any flags.
        label, _, rest = spec.partition("=")
        exe, *flags = rest.split()
        selected.append(Tool("copywiz-dev", label, "MIT/Apache-2.0",
                             lambda s, d, exe=exe, flags=flags: [exe, "copy", *flags, s, d],
                             exe=exe, version_cmd=[exe, "--version"]))
    log = HERE / "interference.log"
    with log.open("a", encoding="utf-8") as f:
        f.write(f"{now()} START session-pending campaign={a.campaign} route={a.route} data={data} dst={dst_root}\n")
    print(f"session {session_id} [{a.campaign} {a.route} {a.mode}]: {', '.join(t.key for t in selected)}", flush=True)
    tool_ids = {t.key: upsert(con, "tools", {"name": t.name, "variant": t.variant, "version": t.version()}, {"license": t.license}) for t in selected}
    prepare = evict if a.cache == "cold" else warm
    for name in a.datasets:
        ds = data / name
        manifest = json.loads((ds / "manifest.json").read_text())
        spec = manifest.get("spec") or DATASETS.get(name)
        dataset_id = upsert(con, "datasets", {"name": name, "spec_json": json.dumps(spec)},
                            {"files": manifest["files"], "dirs": manifest["dirs"], "bytes": manifest["bytes"]})
        con.commit()
        print(f"\n== {name}: {manifest['files']} files, {manifest['bytes'] / 1e9:.2f} GB", flush=True)
        if a.mode == "solo":
            # Each tool on its own, back to back, in a fixed order.
            schedule = [(rep, t) for t in selected for rep in range(1, a.reps + 1)]
        else:
            # Full rounds; every round shuffles the order so no tool always follows the same one.
            rng = random.Random(f"{a.seed}-{a.route}-{name}")
            schedule = []
            for rep in range(1, a.reps + 1):
                order = selected[:]
                rng.shuffle(order)
                schedule += [(rep, t) for t in order]
        dst = dst_root / f"{name}-dst"
        remote_cold = a.cache == "cold" and is_network(ds)
        for rep, t in schedule:
            if a.settle:
                time.sleep(a.settle)  # let antivirus finish scanning the previous tool's output
            if remote_cold:
                src = fresh_remote_copy(ds)  # SMB cache can't be purged without admin: use never-seen bytes
            else:
                src = ds / "src"
                prepare(src)
            try:
                r = run_once(t, src, dst, manifest)
            except subprocess.TimeoutExpired:
                r = {"ok": 0, "exit_code": -1, "stderr_tail": "timeout"}
            con.execute(
                f"INSERT INTO runs(session_id, tool_id, dataset_id, rep, started, {','.join(r)}) VALUES(?,?,?,?,?,{','.join('?' * len(r))})",
                (session_id, tool_ids[t.key], dataset_id, rep, now(), *r.values()),
            )
            con.commit()
            flag = "OK " if r.get("ok") else "BAD"
            print(f"  {a.route} rep{rep} {flag} {t.key:26} {r.get('wall_s', 0):8.2f}s {r.get('mb_s', 0):8.1f} MB/s "
                  f"{r.get('files_s', 0):9.0f} files/s flush {r.get('flush_s', 0):6.2f}s mtime {r.get('mtime_exact')} "
                  f"dirmt {r.get('dir_mtime_exact')}", flush=True)
        rmtree(dst)
        if remote_cold:
            rmtree(ds / "fresh")
    with log.open("a", encoding="utf-8") as f:
        f.write(f"{now()} END   session={session_id} campaign={a.campaign} route={a.route}\n")


def cmd_report(a):
    con = db_open(Path(a.db))
    con.row_factory = sqlite3.Row
    campaign = a.campaign or con.execute("SELECT campaign FROM sessions ORDER BY id DESC LIMIT 1").fetchone()[0]
    rows = con.execute("SELECT * FROM run_view WHERE campaign = ? AND phase = ? AND session_id NOT IN "
                       "(SELECT id FROM sessions WHERE notes LIKE 'ABORTED%') ORDER BY route, dataset",
                       (campaign, a.phase)).fetchall()
    if not rows:
        print("no runs")
        return
    s = rows[0]
    lines = [f"# Copy benchmark: campaign `{campaign}`, phase `{a.phase}`", "",
             f"- Machine: {s['cpu']}, {s['os']}",
             f"- Cache: {s['cache_state']}",
             "- Time = median wall-clock from process start to exit. A run counts only if every file arrived byte-identical (SHA-256).",
             "- `+flush` = extra seconds to fsync files >= 1 MiB the tool left in the write cache.",
             "- mtime / dir mtime = share of files / folders whose modified time survived exactly.", ""]
    by = {}
    for r in rows:
        by.setdefault((r["route"], r["dataset"]), {}).setdefault(f"{r['tool']}[{r['variant']}]", []).append(r)
    for (route, ds), per_tool in by.items():
        any_r = next(iter(per_tool.values()))[0]
        lines += [f"## {route}: {ds} ({any_r['ds_files']:,} files, {any_r['ds_bytes'] / 1e9:.2f} GB)",
                  f"_{any_r['src_media']} -> {any_r['dst_media']}_", "",
                  "| # | Tool | OK runs | Median s | Min-max s | MB/s | files/s | +flush s | mtime | dir mtime |",
                  "|---|---|---|---|---|---|---|---|---|---|"]
        table = []
        for key, rs in per_tool.items():
            good = [r for r in rs if r["ok"]]
            walls = [r["wall_s"] for r in good]
            med = statistics.median(walls) if walls else None

            def m(col, rs=good):
                vals = [r[col] for r in rs if r[col] is not None]
                return statistics.median(vals) if vals else None
            table.append((med if med is not None else 1e18, key, len(good), len(rs), med,
                          (min(walls), max(walls)) if walls else None, m("mb_s"), m("files_s"), m("flush_s"),
                          m("mtime_exact", rs), m("dir_mtime_exact", rs)))
        for i, row in enumerate(sorted(table), 1):
            _, key, ok, n, med, rng_, mbs, fps, fl, mt, dmt = row
            f = lambda v, p="{:.0%}": "-" if v is None else p.format(v)
            spread = f"{rng_[0]:.2f}-{rng_[1]:.2f}" if rng_ else "-"
            lines.append(f"| {i} | {key} | {ok}/{n} | {f(med, '{:.2f}')} | {spread} | {f(mbs, '{:.0f}')} | {f(fps, '{:.0f}')} | "
                         f"{f(fl, '{:.2f}')} | {f(mt)} | {f(dmt)} |")
        lines.append("")
    text = "\n".join(lines)
    print(text)
    if a.out:
        Path(a.out).write_text(text, encoding="utf-8")


def now() -> str:
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("gen"); g.add_argument("--data", required=True); g.add_argument("--datasets", nargs="+", default=list(DATASETS))
    i = sub.add_parser("import"); i.add_argument("--data", required=True); i.add_argument("--name", required=True)
    i.add_argument("--source", required=True); i.add_argument("--label")
    st = sub.add_parser("stage"); st.add_argument("--from-data", required=True); st.add_argument("--to-data", required=True)
    st.add_argument("--datasets", nargs="+", required=True)
    c = sub.add_parser("cachetest"); c.add_argument("--data", required=True); c.add_argument("--dataset", required=True)
    c.add_argument("--fresh", action="store_true", help="test the fresh server-side copy method (NAS)")
    sub.add_parser("tools")
    r = sub.add_parser("run")
    r.add_argument("--data", required=True); r.add_argument("--dst", required=True)
    r.add_argument("--datasets", nargs="+", required=True); r.add_argument("--tools", nargs="*")
    r.add_argument("--mode", choices=["solo", "round"], default="round"); r.add_argument("--reps", type=int, default=5)
    r.add_argument("--route", required=True); r.add_argument("--campaign", required=True)
    r.add_argument("--cache", choices=["cold", "warm"], default="cold")
    r.add_argument("--seed", type=int, default=1); r.add_argument("--db", default=str(DEFAULT_DB)); r.add_argument("--notes", default="")
    r.add_argument("--settle", type=float, default=0, help="seconds to idle before each run (untimed)")
    r.add_argument("--zl", action="append", help='extra zipline build: "label=PATH\\zl.exe [flags]"')
    p = sub.add_parser("report"); p.add_argument("--db", default=str(DEFAULT_DB)); p.add_argument("--campaign")
    p.add_argument("--phase", default="round"); p.add_argument("--out")
    a = ap.parse_args()
    {"gen": cmd_gen, "import": cmd_import, "stage": cmd_stage, "cachetest": cmd_cachetest, "tools": cmd_tools,
     "run": cmd_run, "report": cmd_report}[a.cmd](a)


if __name__ == "__main__":
    main()
