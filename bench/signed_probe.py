"""Copy a tree with 8 threads from python.exe (signed by the Python Software Foundation),
using the same Windows copy API as robocopy (CopyFile2 via shutil on Python 3.12+).
Used by defender_probe.ps1 to see whether Defender's cost depends on the copying program."""
import os
import shutil
import sys
from concurrent.futures import ThreadPoolExecutor

src, dst = sys.argv[1], sys.argv[2]
files = []
for root, dirs, names in os.walk(src):
    rel = os.path.relpath(root, src)
    os.makedirs(os.path.join(dst, rel), exist_ok=True)
    files += [(os.path.join(root, n), os.path.join(dst, rel, n)) for n in names]
with ThreadPoolExecutor(8) as ex:
    list(ex.map(lambda p: shutil.copy2(*p), files))
print(len(files))
