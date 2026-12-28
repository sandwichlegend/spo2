// A small copy of the app's menu bar renderer (app/src/strip.rs), fed with simulated readings.
const METRICS = {
  cpu: { name: "CPU", short: "CPU", looks: ["value", "label", "stacked", "bar", "column", "ring", "ringValue", "gauge", "pie", "disc", "graph", "graphValue", "bars", "cores"], widest: "100%" },
  gpu: { name: "GPU", short: "GPU", looks: ["value", "label", "stacked", "bar", "column", "ring", "ringValue", "gauge", "pie", "disc", "graph", "graphValue", "bars"], widest: "100%" },
  memory: { name: "Memory", short: "MEM", looks: ["value", "label", "stacked", "bar", "column", "ring", "ringValue", "gauge", "pie", "disc", "graph", "graphValue", "bars"], widest: "100%" },
  clock: { name: "Clock", short: "CLK", looks: ["value", "label", "stacked", "graph", "graphValue", "bars"], widest: "4.4 GHz" },
  temperature: { name: "Temperature", short: "TEMP", looks: ["value", "label", "stacked", "bar", "column", "ring", "ringValue", "gauge", "pie", "disc", "graph", "graphValue", "bars"], widest: "100°" },
  power: { name: "Power", short: "PWR", looks: ["value", "label", "stacked", "graph", "graphValue", "bars"], widest: "100 W" },
  fan: { name: "Fan", short: "FAN", looks: ["value", "label", "stacked"], widest: "8888 rpm" },
  network: { name: "Network", short: "NET", looks: ["stacked", "value", "graph", "bars"], widest: "↓888 MB ↑888 MB" },
  disk: { name: "Disk", short: "DISK", looks: ["stacked", "value", "graph", "bars"], widest: "R 888 MB W 888 MB" },
};
const LOOKS = { value: "Value", label: "Label", stacked: "Stacked", bar: "Bar", column: "Column", ring: "Doughnut", ringValue: "Doughnut + value", gauge: "Gauge", pie: "Pie", disc: "Circle", bars: "Bar chart", graph: "Graph", graphValue: "Graph + value", cores: "Cores" };
const NAMINGS = { icon: "Icon", caption: "Caption", nothing: "Nothing" };
const LETTERS = { temperature: "TMP", disk: "DSK" };
const POINTS = 32;
const KEPT = 120;

// Simulated readings
const noise = (t, k) => Math.abs((Math.sin(t * 12.9898 + k) * 43758.547) % 1);
const swell = (t, every, at, width) => Math.exp(-((((t + every * 9 - at) % every - every / 2) / width) ** 2));
function read(t) {
  const cpu = 14 + 7 * noise(t, 1) + 5 * Math.sin(t / 5) + 48 * swell(t, 47, 5, 5) + 20 * swell(t, 31, 0, 4);
  return {
    cpu, gpu: 12 + 5 * noise(t, 2) + 55 * swell(t, 53, 12, 6), memory: 55 + 2 * Math.sin(t / 17),
    clock: 2.7 + 1.7 * Math.min(1, cpu / 45), temperature: 47 + 17 * swell(t, 47, 9, 9), power: 11 + 1.5 * noise(t, 4) + 26 * swell(t, 47, 6, 6),
    fan: 1320 + 180 * swell(t, 47, 14, 12), network: [.4 + noise(t, 5) + 21 * swell(t, 37, 3, 4), .2 + .5 * noise(t, 6) + 6 * swell(t, 41, 20, 4)],
    disk: [3 * noise(t, 7) + 150 * swell(t, 59, 0, 3), 5 * noise(t, 8) + 80 * swell(t, 59, 6, 4)],
    cores: Array.from({ length: 12 }, (_, i) => Math.min(98, Math.max(4, cpu * (1.5 - .09 * i) + 18 * noise(t, i * 3.1)))),
  };
}
let now = 130;
const past = Array.from({ length: KEPT }, (_, i) => read(now - KEPT + 1 + i));
const latest = () => past[KEPT - 1];

const rate = mb => mb < .9995 ? `${Math.round(mb * 1000)} KB` : mb < 9.95 ? `${mb.toFixed(1)} MB` : `${Math.round(mb)} MB`;
function words(metric, s) {
  switch (metric) {
    case "clock": return `${s.clock.toFixed(1)} GHz`;
    case "temperature": return `${Math.round(s.temperature)}°`;
    case "power": return `${Math.round(s.power)} W`;
    case "fan": return `${Math.round(s.fan)} rpm`;
    case "network": return `↓${rate(s.network[0])} ↑${rate(s.network[1])}`;
    case "disk": return `R ${rate(s.disk[0])} W ${rate(s.disk[1])}`;
    default: return `${Math.round(s[metric])}%`;
  }
}

// Drawing, in points on a bar 22 points tall
const ruler = document.createElement("canvas").getContext("2d");
const root = document.documentElement;
const themed = name => root.dataset.theme === name;
// The bar's lettering in each theme, and the weight of its plain text.
const FACES = { instrument: ["system-ui, sans-serif", 500], aqua: ["'Lucida Grande', 'Lucida Sans Unicode', Verdana, sans-serif", 400], classic: ["Geneva, Verdana, sans-serif", 400] };
let [family, plain] = FACES[root.dataset.theme];
const widths = new Map();
function width(text, size, weight) {
  const key = `${size}${weight}${text}`;
  if (!widths.has(key)) {
    ruler.font = `${weight} ${size}px ${family}`;
    widths.set(key, ruler.measureText(text).width);
  }
  return widths.get(key);
}
const text = (x, y, words, size, weight = plain, opacity = 1, anchor = "start") =>
  `<text x="${x}" y="${y}" font-size="${size}" font-weight="${weight}" opacity="${opacity}" text-anchor="${anchor}">${words}</text>`;
const rect = (x, y, w, h, opacity = 1) => `<rect x="${x}" y="${y}" width="${w}" height="${h}" opacity="${opacity}"/>`;

function graph(metric) {
  const pair = metric === "network" || metric === "disk";
  const lines = pair ? [0, 1].map(i => past.slice(-POINTS).map(s => s[metric][i])) : [past.slice(-POINTS).map(s => s[metric])];
  const [low, least] = { clock: [0, 4], temperature: [20, 100], power: [0, 20], network: [0, .1], disk: [0, 1] }[metric] || [0, 100];
  const high = Math.max(least, ...lines.flat());
  const frame = `<rect x=".5" y="4" width="${POINTS + 3}" height="14" rx="3" fill="none" stroke="currentColor" opacity=".45"/>`;
  return frame + lines.map((line, n) => {
    const path = line.map((v, i) => `${i + 2.5},${(16 - (v - low) / (high - low) * 10).toFixed(2)}`).join(" ");
    return (n ? "" : `<polygon points="2.5,16.5 ${path} ${POINTS + 1.5},16.5" opacity=".45"/>`)
      + `<polyline points="${path}" fill="none" stroke="currentColor" stroke-linejoin="round"/>`;
  }).join("");
}

const DIAL = 7.5;
const point = (turn, r) => [DIAL + r * Math.sin(turn * 2 * Math.PI), 11 - r * Math.cos(turn * 2 * Math.PI)].map(v => v.toFixed(3)).join(" ");
// Part of a ring between two radii. Angles are in turns, clockwise from the top.
function sector(inner, outer, from, to, opacity) {
  if (to - from <= 0.001) return "";
  if (to - from > .999) return sector(inner, outer, from, from + .5, opacity) + sector(inner, outer, from + .5, to - .0001, opacity);
  const far = to - from > .5 ? 1 : 0;
  return `<path opacity="${opacity}" d="M${point(from, outer)}A${outer} ${outer} 0 ${far} 1 ${point(to, outer)}L${point(to, inner)}`
    + (inner ? `A${inner} ${inner} 0 ${far} 0 ${point(from, inner)}` : "") + `Z"/>`;
}
const fraction = (metric, s) => metric === "temperature" ? (s.temperature - 20) / 80 : s[metric] / 100;
// Memory shows what it is made of: apps, wired, compressed.
function shares(inner, metric, s) {
  const all = fraction(metric, s), parts = metric === "memory" ? [all * .64, all * .2, all * .16] : [all];
  let from = 0;
  return parts.map((part, i) => { from += part; return sector(inner, DIAL, from - part, from, [1, .72, .5][i]); }).join("");
}
const initial = caption => text(DIAL, 13.7, caption[0], 7.5, 600, .9, "middle");
const ring = (metric, s, letter) => sector(5, DIAL, 0, 1, .3) + shares(5, metric, s) + letter;

// The newest samples as separate bars. Two series grow apart from a shared middle.
function bars(metric) {
  const recent = past.slice(-9), pair = Array.isArray(recent[0][metric]);
  const lines = pair ? [0, 1].map(i => recent.map(s => s[metric][i])) : [recent.map(s => s[metric])];
  const [low, least] = { clock: [0, 4], temperature: [20, 100], power: [0, 20], network: [0, .1], disk: [0, 1] }[metric] || [0, 100];
  const high = Math.max(least, ...lines.flat());
  return lines.map((line, n) => line.map((v, i) => {
    const h = Math.max(.5, (v - low) / (high - low) * (pair ? 7 : 14));
    return pair && !n ? rect(i * 4, 11.5, 3, h) : rect(i * 4, (pair ? 11 : 18) - h, 3, h, pair ? .6 : 1);
  }).join("")).join("");
}

// Looks that don't write out the metric leave room for what names it.
const takesNaming = ({ metric, look }) => look === "stacked" ? Array.isArray(latest()[metric]) : look !== "label" && look !== "bar";
function named(it) {
  if (!takesNaming(it) || it.naming === "nothing") return [0, ""];
  if (it.naming === "icon") {
    // Its arrows say it already.
    if (it.metric === "network" && it.look === "stacked") return [0, ""];
    return [17, `<svg y="4" width="14" height="14" viewBox="0 0 24 24">${ICONS[it.metric]}</svg>`];
  }
  const letters = [...(LETTERS[it.metric] || METRICS[it.metric].short)], w = Math.max(...letters.map(l => width(l, 6.5, 600)));
  return [w + 3, letters.map((l, i) => text(w / 2, 7.4 + i * 6, l, 6.5, 600, .9, "middle")).join("")];
}

function draw(it) {
  const { metric, look, naming } = it;
  const s = latest(), m = METRICS[metric], value = words(metric, s);
  const caption = m.short, letter = naming === "nothing" ? initial(caption) : "";
  const room = Math.max(width(m.widest, 12, plain), width(value, 12, plain));
  let w, body;
  if (look === "value") {
    w = room; body = text(0, 15.2, value, 12);
  } else if (look === "label") {
    w = width(caption, 12, plain) + 4 + room;
    body = text(0, 15.2, caption, 12, plain, .7) + text(w - room, 15.2, value, 12);
  } else if (look === "stacked" && Array.isArray(s[metric])) {
    const rows = metric === "network" ? [["↑", s.network[1]], ["↓", s.network[0]]] : [["R", s.disk[0]], ["W", s.disk[1]]];
    w = Math.max(...rows.map(r => width(r[0], 9, plain))) + 3 + width("888 MB", 9, plain);
    body = rows.map(([sign, v], i) => text(0, i ? 18.8 : 9.4, sign, 9, plain, .7) + text(w, i ? 18.8 : 9.4, rate(v), 9, plain, 1, "end")).join("");
  } else if (look === "stacked") {
    w = Math.max(width(caption, 7.5, 600), width(m.widest, 10.5, 600));
    body = text(w / 2, 8.6, caption, 7.5, 600, .7, "middle") + text(w / 2, 18.4, value, 10.5, 600, 1, "middle");
  } else if (look === "bar") {
    w = Math.max(width(caption, 7.5, 600), 26);
    body = text(w / 2, 9.6, caption, 7.5, 600, .7, "middle") + rect(0, 13, w, 4, .3) + rect(0, 13, w * fraction(metric, s), 4);
  } else if (look === "column") {
    const h = 14 * fraction(metric, s);
    w = 6; body = rect(0, 4, 6, 14, .3) + rect(0, 18 - h, 6, h);
  } else if (look === "ring") {
    w = DIAL * 2; body = ring(metric, s, letter);
  } else if (look === "ringValue") {
    w = DIAL * 2 + 4 + room; body = ring(metric, s, letter) + text(w - room, 15.2, value, 12);
  } else if (look === "gauge") {
    w = DIAL * 2;
    body = sector(5, DIAL, -.375, .375, .3) + sector(5, DIAL, -.375, .75 * fraction(metric, s) - .375, 1) + letter;
  } else if (look === "pie") {
    w = DIAL * 2; body = sector(0, DIAL, 0, 1, .3) + shares(0, metric, s);
  } else if (look === "disc") {
    w = DIAL * 2; body = sector(6.75, DIAL, 0, 1, .5) + sector(0, 5.75 * Math.sqrt(fraction(metric, s)), 0, 1, 1);
  } else if (look === "bars") {
    w = 35; body = bars(metric);
  } else if (look === "cores") {
    let x = 0;
    body = s.cores.map((usage, i) => {
      if (i) x += i === 6 || i === 8 ? 3 : 1;
      const fill = 14 * usage / 100, bar = rect(x, 4, 3, 14, .3) + rect(x, 18 - fill, 3, fill);
      x += 3;
      return bar;
    }).join("");
    w = x;
  } else {
    w = POINTS + 4; body = graph(metric);
    if (look === "graphValue") { w += 4 + room; body += text(w - room, 15.2, value, 12); }
  }
  const [lead, name] = named(it);
  if (lead) { w += lead; body = `${name}<g transform="translate(${lead})">${body}</g>`; }
  w = Math.ceil(w * 2) / 2;
  return `<svg viewBox="0 0 ${w} 22" style="aspect-ratio:${w}/22" fill="currentColor" font-family="${family}" aria-hidden="true">${body}</svg>`;
}

// Composer
const $ = id => document.getElementById(id);
let serial = 0;
const item = (metric, look, naming = "icon") => ({ metric, look, naming, id: ++serial });
let items = [item("cpu", "graphValue"), item("memory", "ringValue"), item("temperature", "stacked"), item("network", "stacked")];
let picked = items[0].id;
const nodes = new Map();
const say = words => { $("said").textContent = words; };

function tick() {
  $("tray").innerHTML = items.map(draw).join("");
  for (const it of items) nodes.get(it.id).innerHTML = draw(it);
  const chosen = items.find(it => it.id === picked);
  for (const button of $("looks").children) button.innerHTML = draw({ ...chosen, look: button.dataset.look });
}

function layout() {
  for (const [id, node] of nodes) if (!items.some(it => it.id === id)) { node.remove(); nodes.delete(id); }
  items.forEach((it, i) => {
    if (!nodes.has(it.id)) nodes.set(it.id, handle(it.id));
    const node = nodes.get(it.id);
    node.setAttribute("aria-label", `${METRICS[it.metric].name}, ${LOOKS[it.look]}`);
    node.setAttribute("aria-pressed", it.id === picked);
    // Moving a node that is already in place would drop keyboard focus.
    if ($("strip").children[i] !== node) $("strip").insertBefore(node, $("strip").children[i] || null);
  });
  const at = items.findIndex(it => it.id === picked), chosen = items[at];
  $("picked-name").textContent = METRICS[chosen.metric].name;
  $("left").disabled = at === 0;
  $("right").disabled = at === items.length - 1;
  $("remove").disabled = items.length === 1;
  const looks = METRICS[chosen.metric].looks;
  if ($("looks").dataset.metric !== chosen.metric) {
    $("looks").dataset.metric = chosen.metric;
    $("looks").replaceChildren(...looks.map(look => {
      const button = document.createElement("button");
      button.type = "button";
      button.dataset.look = look;
      button.setAttribute("aria-label", LOOKS[look]);
      button.title = LOOKS[look];
      button.onclick = () => { items.find(it => it.id === picked).look = look; layout(); };
      return button;
    }));
  }
  for (const button of $("looks").children) button.setAttribute("aria-pressed", button.dataset.look === chosen.look);
  $("namings").hidden = !takesNaming(chosen);
  for (const button of $("namings").querySelectorAll("button")) button.setAttribute("aria-pressed", button.dataset.naming === chosen.naming);
  tick();
}

function move(id, to) {
  const from = items.findIndex(it => it.id === id);
  if (to < 0 || to >= items.length || to === from) return;
  items.splice(to, 0, ...items.splice(from, 1));
  layout();
  say(`${METRICS[items[to].metric].name} is now ${to + 1} of ${items.length}`);
}

function handle(id) {
  const node = document.createElement("button");
  node.type = "button";
  node.onclick = () => { picked = id; layout(); };
  node.onpointerdown = down => {
    if (down.button) return;
    let dragging = false;
    const drag = e => {
      if (!dragging && Math.abs(e.clientX - down.clientX) < 6) return;
      if (!dragging) { dragging = true; picked = id; node.classList.add("held"); layout(); }
      const over = items.findIndex(it => {
        const box = nodes.get(it.id).getBoundingClientRect();
        return e.clientX >= box.left && e.clientX < box.right && e.clientY >= box.top - 20 && e.clientY < box.bottom + 20;
      });
      if (over < 0 || items[over].id === id) return;
      // Swap only past the middle, or parts of unequal width flicker back and forth.
      const box = nodes.get(items[over].id).getBoundingClientRect(), from = items.findIndex(it => it.id === id);
      const past = e.clientX > box.left + box.width / 2;
      if (over > from ? past : !past) move(id, over);
    };
    const drop = () => {
      node.classList.remove("held");
      removeEventListener("pointermove", drag);
      removeEventListener("pointerup", drop);
      removeEventListener("pointercancel", drop);
    };
    addEventListener("pointermove", drag);
    addEventListener("pointerup", drop);
    addEventListener("pointercancel", drop);
  };
  return node;
}

$("left").onclick = () => move(picked, items.findIndex(it => it.id === picked) - 1);
$("right").onclick = () => move(picked, items.findIndex(it => it.id === picked) + 1);
$("remove").onclick = () => {
  const at = items.findIndex(it => it.id === picked);
  const [gone] = items.splice(at, 1);
  picked = items[Math.min(at, items.length - 1)].id;
  layout();
  say(`${METRICS[gone.metric].name} removed`);
};
for (const [naming, name] of Object.entries(NAMINGS)) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = name;
  button.dataset.naming = naming;
  button.onclick = () => { items.find(it => it.id === picked).naming = naming; layout(); };
  $("namings").append(button);
}
for (const [metric, m] of Object.entries(METRICS)) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = m.name;
  button.onclick = () => {
    const added = item(metric, m.looks.includes("stacked") ? "stacked" : "value", items.at(-1).naming);
    items.push(added);
    picked = added.id;
    layout();
    say(`${m.name} added`);
  };
  $("adds").append(button);
}


// The popover, live. `moment` is the sample being pointed at, or null for now.
let moment = null;
const busiest = s => [
  ["clang", Math.max(1.2, (s.cpu - 22) * 5)], ["Xcode", 14 + s.cpu * .9], ["Safari", 9 + s.gpu * .5], ["WindowServer", 6 + s.gpu * .4], ["Music", 2.1 + s.power * .1], ["mds_stores", .6 + s.disk[0] * .3],
].sort((a, b) => b[1] - a[1]).slice(0, 5);
const cylinders = parts => parts.map((share, i) => `<i class="tone${i}" style="width:${(share * 100).toFixed(1)}%"></i>`).join("");
// Stepped in Classic, as in 1998. The first series is filled.
function plot(series, high) {
  const lines = series.map((line, n) => {
    const top = v => (40 - Math.min(1, v / high) * 36).toFixed(1);
    const path = themed("classic")
      ? line.map((v, i) => `${i ? "" : `M0 ${top(v)}`}V${top(v)}H${i + 1}`).join("")
      : line.map((v, i) => `${i ? "L" : "M"}${(i * KEPT / (KEPT - 1)).toFixed(2)} ${top(v)}`).join("");
    return (n ? "" : `<path class="area" d="${path}V40H0Z"/>`) + `<path class="line${n}" d="${path}"/>`;
  }).join("");
  const at = moment === null ? "" : `<path class="at" d="M${moment + .5} 0V40"/>`;
  return `<svg viewBox="0 0 ${KEPT} 40" preserveAspectRatio="none" aria-hidden="true"><path class="grid" d="M0 10H${KEPT}M0 20H${KEPT}M0 30H${KEPT}"/>${lines}${at}</svg>`;
}
function popover() {
  const s = past[moment ?? KEPT - 1], high = s.cpu >= 60, ago = (KEPT - 1 - (moment ?? KEPT - 1)) * 2;
  $("live-head").textContent = high ? "CPU is high" : "All clear";
  const when = ago ? ago < 60 ? `Showing ${ago}s ago` : `Showing ${Math.floor(ago / 60)}m ${ago % 60}s ago` : "Now";
  $("live-note").textContent = `${when} · ${busiest(s)[0][0]} is busiest`;
  for (const key of ["cpu", "memory", "gpu", "temperature"]) {
    const all = fraction(key, s);
    const parts = key === "memory" ? [all * .64, all * .2, all * .16] : [all];
    $(`g-${key}`).innerHTML = cylinders(parts);
    // The same parts as a ring, for the themes that draw one.
    let end = 0;
    parts.forEach((part, i) => $(`g-${key}`).style.setProperty(`--end${i}`, `${((end += part) * 100).toFixed(1)}%`));
    $(`v-${key}`).textContent = words(key, s);
  }
  $("scrub").innerHTML = plot([past.map(p => p.cpu)], 100);
  $("scrub").setAttribute("aria-valuenow", moment ?? KEPT - 1);
  $("scrub").setAttribute("aria-valuetext", `${when}, CPU ${words("cpu", s)}`);
  for (const [id, key] of [["net", "network"], ["dsk", "disk"]]) {
    const lines = [0, 1].map(i => past.map(p => p[key][i]));
    $(id).innerHTML = plot(lines, Math.max(...lines.flat()));
    $(`r-${id}`).innerHTML = [0, 1].map(i => `<span>${(id === "net" ? "↓↑" : "RW")[i]} ${rate(s[key][i])}/s</span>`).join("");
  }
  $("tasks").innerHTML = busiest(s).map(([name, share]) => `<li><span>${name}</span><span>${share.toFixed(1)}%</span></li>`).join("");
}
const visit = at => { moment = at === null || at >= KEPT - 1 ? null : Math.max(0, at); popover(); };
const pointAt = e => { const box = $("scrub").getBoundingClientRect(); visit(Math.floor((e.clientX - box.left) / box.width * KEPT)); };
$("scrub").onpointerdown = $("scrub").onpointermove = pointAt;
$("scrub").onpointerleave = $("scrub").onblur = () => visit(null);
$("scrub").onkeydown = e => {
  const by = { ArrowLeft: -1, ArrowRight: 1, PageUp: 15, PageDown: -15 }[e.key], at = moment ?? KEPT - 1;
  if (!by && e.key !== "Home" && e.key !== "End") return;
  e.preventDefault();
  visit(e.key === "Home" ? 0 : e.key === "End" ? null : at + by);
};

// Windows roll up, come forward and move, as they did.
const windows = [...document.querySelectorAll(".window")];
let depth = 1;
const activate = win => { for (const other of windows) other.classList.toggle("active", other === win); };
for (const win of windows) {
  const bar = win.querySelector(".bar"), shade = win.querySelector(".shade"), title = win.querySelector(".title").textContent;
  const roll = () => {
    const up = win.classList.toggle("rolled");
    shade.setAttribute("aria-expanded", !up);
    shade.setAttribute("aria-label", `${up ? "Roll down" : "Roll up"} ${title}`);
  };
  let x = 0, y = 0;
  shade.onclick = roll;
  bar.ondblclick = e => { if (e.target !== shade) roll(); };
  win.addEventListener("pointerdown", () => { activate(win); win.style.zIndex = ++depth; });
  bar.onpointerdown = down => {
    if (down.button || down.pointerType !== "mouse" || down.target === shade) return;
    down.preventDefault();
    const box = win.getBoundingClientRect(), [fromX, fromY] = [x, y];
    // Some of the title bar stays on the page, so a window can always come back.
    const room = [60 - box.right, document.documentElement.clientWidth - 60 - box.left];
    bar.setPointerCapture(down.pointerId);
    bar.onpointermove = e => {
      x = fromX + Math.min(room[1], Math.max(room[0], e.clientX - down.clientX));
      y = Math.max(fromY - box.top - scrollY + 40, fromY + e.clientY - down.clientY);
      win.style.translate = `${x}px ${y}px`;
    };
    bar.onpointerup = bar.onpointercancel = () => { bar.onpointermove = null; };
  };
}
// The window being read is the active one.
const reading = new IntersectionObserver(entries => { for (const e of entries) if (e.isIntersecting) activate(e.target); }, { rootMargin: "-35% 0px -60% 0px" });
windows.forEach(win => reading.observe(win));
activate(windows[0]);
for (const link of document.querySelectorAll(".go a")) link.onclick = () => { document.querySelector(".go").open = false; };

$("copy").onclick = async () => {
  try {
    await navigator.clipboard.writeText($("commands").textContent);
    $("copy").textContent = "Copied";
  } catch {
    getSelection().selectAllChildren($("commands"));
    $("copy").textContent = "Selected";
  }
  setTimeout(() => { $("copy").textContent = "Copy"; }, 1600);
};

const clock = () => { $("clock").textContent = new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }); };

// Dresses the page in a theme of the app.
function wear(theme) {
  root.dataset.theme = theme;
  [family, plain] = FACES[theme];
  widths.clear();
  $("theme").value = theme;
  document.querySelector(`[name=theme][value=${theme}]`).checked = true;
  for (const picture of document.querySelectorAll("[data-shot]")) {
    const shot = name => `assets/shots/${name}-${picture.dataset.shot}.png`;
    picture.querySelector("source").srcset = shot(theme === "instrument" ? "instrument-dark" : theme);
    picture.querySelector("img").src = shot(theme);
  }
  document.querySelector("[name=theme-color]").content = getComputedStyle(root).backgroundColor;
  tick();
  popover();
}
const choose = e => {
  wear(e.target.value);
  try { localStorage.theme = e.target.value; } catch { /* Private windows may refuse. The choice lasts as long as the page. */ }
};
for (const control of [$("theme"), ...document.querySelectorAll("[name=theme]")]) control.onchange = choose;

layout();
clock();
wear(root.dataset.theme);
setInterval(() => {
  past.shift();
  past.push(read(++now));
  // The moment pointed at moves left with the graph.
  if (moment !== null) moment = Math.max(0, moment - 1);
  tick();
  clock();
  popover();
}, 2000);
