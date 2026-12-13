{
  // Measured medians (seconds, lower is faster). Source: published historical medians in results/windows-baseline.csv.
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
      note: "The same 18,573 files, SSD → spinning hard disk. Process-exit times. Including the sampled flush raises CopyWiz to 63.2 s and robocopy /MT:8 to 78.7 s.",
      lanes: [
        ["CopyWiz", 28.44, true],
        ["robocopy /MT:8", 42.19],
        ["robocopy /MT:32", 43.56],
        ["xcopy", 61.27, false, "skipped 961 files"],
        ["robocopy (1 thread)", 64.95],
      ],
    },
    hddssd: {
      note: "The same 18,573 files, spinning hard disk → SSD. CopyWiz 0.4 reads a spinning source in on-disk order. Medians of five rounds.",
      lanes: [
        ["CopyWiz 0.4", 12.70, true],
        ["robocopy /MT:32", 13.95],
        ["robocopy /MT:8", 15.21],
        ["CopyWiz 0.3", 15.56, true],
      ],
    },
  };

  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const body = document.getElementById("race-lanes");
  const note = document.getElementById("race-note");
  const panel = document.getElementById("race-panel");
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
    for (const tab of tabs) {
      const selected = tab.dataset.race === key;
      tab.setAttribute("aria-selected", String(selected));
      tab.tabIndex = selected ? 0 : -1;
      if (selected) panel.setAttribute("aria-labelledby", tab.id);
    }
  }

  for (const t of tabs) t.addEventListener("click", () => show(t.dataset.race));
  tabs[0].parentElement.addEventListener("keydown", (event) => {
    const current = tabs.indexOf(document.activeElement);
    const destinations = {
      ArrowLeft: (current + tabs.length - 1) % tabs.length,
      ArrowRight: (current + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    };
    if (current < 0 || !Object.hasOwn(destinations, event.key)) return;
    event.preventDefault();
    const next = tabs[destinations[event.key]];
    show(next.dataset.race);
    next.focus();
  });
  show("big");
}
