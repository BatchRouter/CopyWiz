{
  // Measured medians (seconds, lower is faster). Source: bench/dev.db in the CopyWiz repo.
  // Windows 11, Ryzen 5 3600, NVMe SSD / SATA HDD, Defender on, cold cache, 3 rounds each.
  const races = {
    big: {
      note: "One 3.65 GB movie, SSD → SSD.",
      lanes: [
        ["CopyWiz", 1.93, true],
        ["robocopy /MT:8", 1.94],
        ["robocopy /MT:32", 2.03],
        ["xcopy", 2.14],
      ],
    },
    small: {
      note: "A real 18,573-file node project, SSD → SSD.",
      lanes: [
        ["robocopy /MT:8", 2.89],
        ["CopyWiz", 3.55, true],
        ["robocopy (1 thread)", 8.72],
        ["Python copytree", 9.09],
        ["xcopy", 9.54, false, "skipped 961 files"],
        ["CopyWiz v0.1", 17.96, true],
      ],
    },
    hdd: {
      note: "The same 18,573 files, SSD → spinning hard disk. Time until the tool finishes; the disk still writes out its cache afterwards for every tool (counting that too: CopyWiz 63 s, robocopy /MT:8 79 s).",
      lanes: [
        ["CopyWiz", 28.44, true],
        ["robocopy /MT:8", 42.19],
        ["robocopy /MT:32", 43.56],
        ["xcopy", 61.27, false, "skipped 961 files"],
        ["robocopy (1 thread)", 64.95],
      ],
    },
  };

  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const body = document.getElementById("race-lanes");
  const note = document.getElementById("race-note");
  const tabs = [...document.querySelectorAll(".race-tabs button")];

  function show(key) {
    const race = races[key];
    const max = Math.max(...race.lanes.map((l) => l[1]));
    note.textContent = race.note;
    body.innerHTML = race.lanes
      .map(([name, s, us, warn]) =>
        `<div class="lane${us ? " cwz" : ""}"><b>${esc(name)}${warn ? `<small>${esc(warn)}</small>` : ""}</b>` +
        `<div class="track"><div class="bar" data-w="${((s / max) * 100).toFixed(1)}"></div></div><span>${s.toFixed(2)} s</span></div>`)
      .join("");
    requestAnimationFrame(() => requestAnimationFrame(() => {
      for (const bar of body.querySelectorAll(".bar")) bar.style.width = bar.dataset.w + "%";
    }));
    for (const t of tabs) t.setAttribute("aria-selected", String(t.dataset.race === key));
  }

  for (const t of tabs) t.addEventListener("click", () => show(t.dataset.race));
  document.addEventListener("keydown", (e) => {
    if (!tabs.includes(document.activeElement) || !["ArrowLeft", "ArrowRight"].includes(e.key)) return;
    const i = tabs.indexOf(document.activeElement) + (e.key === "ArrowRight" ? 1 : -1);
    const next = tabs[(i + tabs.length) % tabs.length];
    next.focus();
    show(next.dataset.race);
  });
  show("big");
}
