"use strict";

const $ = (x) => document.getElementById(x);
const token = document.querySelector("meta[name=session]").content;

/* ---------- State ---------- */
let demo = false;
let tab = 0;
let lastRenderedTab = -1;
let lastTabDemo = null;
let lastRenderSig = "";
let state = null;
let seq = 0;
let note = "";
let btReport = null;
let btLedger = "capped";
let btBusy = false;
let btScenario = null;
let mcpTools = null;
let autoDetailsOpen = false;
let autoPollTick = 0;
let signalQuery = "";
let signalGate = "all";
let gestureActive = false;

let btParams = {
  cap_dollars: 500,
  starting_cash_dollars: 500,
  hold_sessions: 3,
  approval_delay_secs: 0,
  spread_multiplier: 1.0,
  fee_dollars: 0.65,
  random_controls: 1000,
  bootstrap_iters: 1000,
  research_expense_dollars: 0,
  feed_filter: "any",
};

let scParams = {
  right: "put",
  entry_spot: 10.0,
  exit_spot: 9.7,
  strike: 10.0,
  entry_days: 35,
  exit_days: 28,
  entry_bid: 0.46,
  entry_ask: 0.49,
  entry_iv: "",
  iv_shock: 0.16,
  spread_multiplier: 2.0,
  fees_dollars: 0,
};

const titles = [
  "Overview",
  "Signals",
  "Alpaca Paper",
  "Filings",
  "Research",
  "Backtest",
  "Local agent",
  "Activity",
  "Settings",
];

/* ---------- Crisp SVG Icons ---------- */
const tabIcons = [
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2" width="5" height="5" rx="1.4"/><rect x="9" y="2" width="5" height="5" rx="1.4"/><rect x="2" y="9" width="5" height="5" rx="1.4"/><rect x="9" y="9" width="5" height="5" rx="1.4"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12l3.5-4 3 2.5L14 4"/><path d="M10.5 4H14v3.5"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3.5" width="12" height="9" rx="2"/><path d="M2 6.8h12"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M4 2h5.5L13 5.5V14H4z"/><path d="M9.5 2v3.5H13"/><path d="M6.2 8.5h4.6M6.2 11h3.2"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2.5v4l-3.2 5.6A1.3 1.3 0 003.9 14h8.2a1.3 1.3 0 001.1-1.9L10 6.5v-4"/><path d="M5 2.5h6"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 13V9.5M6.5 13V6M10 13V8M13.5 13V3.5"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="3" width="11" height="8" rx="2.2"/><path d="M5.5 13.5h5M8 11v2.5"/><circle cx="6" cy="7" r="0.8" fill="currentColor"/><circle cx="10" cy="7" r="0.8" fill="currentColor"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8h2.6l1.7-4 2.4 8 1.8-4H14"/></svg>',
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"/><circle cx="5.5" cy="4.5" r="1.4" fill="currentColor"/><circle cx="10.5" cy="8" r="1.4" fill="currentColor"/><circle cx="6.5" cy="11.5" r="1.4" fill="currentColor"/></svg>',
];

const emptySvg =
  '<div class="empty-icon" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8"/><path d="M12 8v4l2.5 2"/></svg></div>';

/* ---------- Apple Spring & Gesture Physics Engine ---------- */
const reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
const prefersReducedMotion = () => reducedMotionQuery.matches;

class Spring {
  constructor(value = 0, response = 0.35, dampingRatio = 1.0) {
    this.value = value;
    this.target = value;
    this.velocity = 0;
    this.response = response;
    this.dampingRatio = dampingRatio;
    this.active = false;
  }
  setParams(response, dampingRatio) {
    this.response = response;
    this.dampingRatio = dampingRatio;
  }
  setTarget(target, initialVelocity = null) {
    this.target = target;
    if (initialVelocity !== null) this.velocity = initialVelocity;
    if (prefersReducedMotion()) {
      this.value = target;
      this.velocity = 0;
      this.active = false;
    } else {
      this.active = true;
    }
  }
  snap(value) {
    this.value = value;
    this.target = value;
    this.velocity = 0;
    this.active = false;
  }
  step(dt) {
    if (!this.active) return false;
    if (prefersReducedMotion()) {
      this.snap(this.target);
      return false;
    }
    const clampedDt = Math.min(dt, 0.032);
    const sub = 2;
    const h = clampedDt / sub;
    const omega = (2 * Math.PI) / Math.max(0.06, this.response);
    const k = omega * omega;
    const c = 2 * this.dampingRatio * omega;
    for (let i = 0; i < sub; i++) {
      const accel = k * (this.target - this.value) - c * this.velocity;
      this.velocity += accel * h;
      this.value += this.velocity * h;
    }
    if (Math.abs(this.target - this.value) < 0.08 && Math.abs(this.velocity) < 0.35) {
      this.snap(this.target);
      return false;
    }
    return true;
  }
}

function project(velocityPxPerSec, decelerationRate = 0.995) {
  return ((velocityPxPerSec / 1000) * decelerationRate) / (1 - decelerationRate);
}

function rubberband(overshoot, dimension, constant = 0.55) {
  if (!dimension) return 0;
  return (overshoot * dimension * constant) / (dimension + constant * Math.abs(overshoot));
}

class VelocityTracker {
  constructor() {
    this.samples = [];
  }
  reset() {
    this.samples.length = 0;
  }
  push(x, y, t = performance.now()) {
    this.samples.push({ x, y, t });
    if (this.samples.length > 6) this.samples.shift();
  }
  velocity() {
    const now = performance.now();
    const recent = this.samples.filter((s) => now - s.t <= 110);
    if (recent.length < 2) return { vx: 0, vy: 0 };
    const first = recent[0];
    const last = recent[recent.length - 1];
    const dt = (last.t - first.t) / 1000;
    if (dt <= 0.002) return { vx: 0, vy: 0 };
    return {
      vx: (last.x - first.x) / dt,
      vy: (last.y - first.y) / dt,
    };
  }
}

let animFrame = null;
let lastFrameTs = 0;
const animators = new Set();

function registerAnimator(fn) {
  animators.add(fn);
  ensureAnimLoop();
}

function ensureAnimLoop() {
  if (animFrame !== null) return;
  lastFrameTs = performance.now();
  const tick = (now) => {
    const dt = Math.max(0.001, (now - lastFrameTs) / 1000);
    lastFrameTs = now;
    let keepGoing = false;
    for (const fn of animators) {
      if (fn(dt)) keepGoing = true;
    }
    if (keepGoing) {
      animFrame = requestAnimationFrame(tick);
    } else {
      animFrame = null;
    }
  };
  animFrame = requestAnimationFrame(tick);
}

/* ---------- Formatters & HTML Helpers ---------- */
const esc = (x) =>
  String(x ?? "—").replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );

const usd = (x) =>
  x == null || Number.isNaN(Number(x))
    ? "—"
    : Number(x).toLocaleString("en-US", { style: "currency", currency: "USD" });

const dt = (t) =>
  t
    ? new Date(t * 1000).toLocaleString("en-US", {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "—";

const tag = (s, k = "") => '<span class="tag ' + k + '">' + esc(s) + "</span>";

const btn = (s, ac, k = "", cl = "", dis = false, extra = "") =>
  '<button type="button" data-a="' +
  esc(ac) +
  '" data-k="' +
  esc(k) +
  '" class="' +
  esc(cl) +
  '" ' +
  (dis ? "disabled " : "") +
  extra +
  ">" +
  esc(s) +
  "</button>";

const go = (i, s) => btn(s, "nav", i, "tiny");

const card = (name, sub, body, action = "") =>
  '<section class="card glass-rim"><div class="bar split"><div><h2>' +
  esc(name) +
  "</h2>" +
  (sub ? "<p>" + esc(sub) + "</p>" : "") +
  "</div>" +
  action +
  "</div>" +
  body +
  "</section>";

const blank = (a, b, c = "") =>
  '<div class="empty">' +
  emptySvg +
  "<h3>" +
  esc(a) +
  "</h3><p>" +
  esc(b) +
  "</p>" +
  (c ? '<div class="actions">' + c + "</div>" : "") +
  "</div>";

const table = (h, rows, opts = {}) =>
  '<div class="scroller"><table' +
  (opts.id ? ' id="' + esc(opts.id) + '"' : "") +
  "><thead><tr>" +
  h.map((x) => "<th>" + esc(x) + "</th>").join("") +
  "</tr></thead><tbody>" +
  rows
    .map((row) => {
      if (row && typeof row === "object" && !Array.isArray(row)) {
        const attrs = row.attrs || "";
        const cls = row.cls ? ' class="' + esc(row.cls) + '"' : "";
        return (
          "<tr" +
          cls +
          " " +
          attrs +
          ">" +
          row.cells.map((v) => "<td>" + v + "</td>").join("") +
          "</tr>"
        );
      }
      return "<tr>" + row.map((v) => "<td>" + v + "</td>").join("") + "</tr>";
    })
    .join("") +
  "</tbody></table></div>";

const stat = (a, b, c) =>
  '<div class="stat"><div class="eyebrow">' +
  esc(a) +
  '</div><div class="number">' +
  esc(b) +
  "</div><p>" +
  esc(c) +
  "</p></div>";

const wrap = (v) =>
  '<div style="white-space:normal;min-width:140px;max-width:370px;overflow-wrap:anywhere">' +
  esc(v) +
  "</div>";

const kpi = (a, b) =>
  '<div class="rule split"><span>' + esc(a) + "</span>" + b + "</div>";

const stack = (x) => '<div class="stack">' + x + "</div>";
const pad = (x) => '<div class="pad">' + x + "</div>";

const num = (n, d = 2) =>
  n == null || Number.isNaN(Number(n))
    ? "—"
    : '<span class="mono ' +
      (n < 0 ? "neg" : "pos") +
      '">' +
      (n > 0 ? "+" : "") +
      Number(n).toFixed(d) +
      "</span>";

const title = (a, b, c = "") =>
  '<div class="page-head"><div><h1>' +
  esc(a) +
  "</h1><p>" +
  esc(b) +
  '</p></div><div class="actions">' +
  c +
  "</div></div>";

function gateTagClass(g) {
  if (g === "Paper eligible") return "";
  if (g === "Study only") return "neutral";
  if (g === "Risk pause" || g === "Cost limit") return "bad";
  return "warn";
}

/* ---------- Theme Switcher (Auto / Light / Dark) ---------- */
function applyTheme(theme) {
  const valid = ["auto", "light", "dark"].includes(theme) ? theme : "auto";
  try {
    localStorage.setItem("dg_theme", valid);
  } catch (_) {}
  if (valid === "auto") {
    document.documentElement.removeAttribute("data-theme");
  } else {
    document.documentElement.dataset.theme = valid;
  }
  document.querySelectorAll("#theme-seg button").forEach((b) => {
    b.classList.toggle("on", b.dataset.theme === valid);
  });
}

(function initTheme() {
  let saved = "auto";
  try {
    saved = localStorage.getItem("dg_theme") || "auto";
  } catch (_) {}
  applyTheme(saved);
  $("theme-seg")?.addEventListener("click", (e) => {
    const b = e.target.closest("button[data-theme]");
    if (b) applyTheme(b.dataset.theme);
  });
})();

/* ---------- Swipeable Liquid Glass Toast ---------- */
const toastY = new Spring(26, 0.30, 0.86);
const toastX = new Spring(0, 0.30, 0.86);
const toastOpacity = new Spring(0, 0.24, 1.0);
let toastTimer = null;
let toastVisible = false;
let toastDragging = false;
let toastTracker = new VelocityTracker();
let toastStart = { x: 0, y: 0, baseX: 0, baseY: 0 };

registerAnimator((dtSec) => {
  const el = $("toast");
  if (!el || toastDragging) return false;
  const m1 = toastX.step(dtSec);
  const m2 = toastY.step(dtSec);
  const m3 = toastOpacity.step(dtSec);
  if (toastVisible || m1 || m2 || m3) {
    el.style.transform =
      "translate3d(" +
      toastX.value.toFixed(2) +
      "px," +
      toastY.value.toFixed(2) +
      "px,0)";
    el.style.opacity = Math.max(0, Math.min(1, toastOpacity.value)).toFixed(3);
  }
  if (!toastVisible && !m1 && !m2 && !m3 && toastOpacity.value < 0.02) {
    el.hidden = true;
  }
  return m1 || m2 || m3;
});

function hideToast(vx = 0, vy = 0) {
  clearTimeout(toastTimer);
  toastVisible = false;
  toastX.setParams(0.28, 0.96);
  toastY.setParams(0.28, 0.96);
  if (Math.abs(vx) > Math.abs(vy) && Math.abs(vx) > 120) {
    toastX.setTarget(vx >= 0 ? 220 : -220, vx);
  } else {
    toastY.setTarget(42, vy);
  }
  toastOpacity.setTarget(0);
  ensureAnimLoop();
}

function toast(x, bad = false) {
  const t = $("toast");
  t.hidden = false;
  t.textContent = x;
  t.className = bad ? "err" : "";
  toastVisible = true;
  if (toastOpacity.value < 0.05) {
    toastX.snap(0);
    toastY.snap(24);
    toastOpacity.snap(0);
  }
  toastX.setParams(0.32, 0.86);
  toastY.setParams(0.32, 0.84);
  toastX.setTarget(0);
  toastY.setTarget(0);
  toastOpacity.setTarget(1);
  ensureAnimLoop();
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => hideToast(0, 60), 4500);
}

(function wireToastGesture() {
  const el = $("toast");
  if (!el) return;
  el.addEventListener("pointerdown", (e) => {
    toastDragging = true;
    gestureActive = true;
    clearTimeout(toastTimer);
    el.setPointerCapture(e.pointerId);
    toastTracker.reset();
    toastTracker.push(e.clientX, e.clientY);
    toastStart = {
      x: e.clientX,
      y: e.clientY,
      baseX: toastX.value,
      baseY: toastY.value,
    };
    toastX.snap(toastX.value);
    toastY.snap(toastY.value);
  });
  el.addEventListener("pointermove", (e) => {
    if (!toastDragging) return;
    toastTracker.push(e.clientX, e.clientY);
    const dx = e.clientX - toastStart.x;
    const dy = e.clientY - toastStart.y;
    const curX = toastStart.baseX + dx;
    const curY =
      dy < 0
        ? toastStart.baseY + rubberband(dy, 60, 0.45)
        : toastStart.baseY + dy;
    toastX.snap(curX);
    toastY.snap(curY);
    const dist = Math.hypot(curX, Math.max(0, curY));
    const op = Math.max(0.15, 1 - dist / 180);
    toastOpacity.snap(op);
    el.style.transform =
      "translate3d(" + curX.toFixed(1) + "px," + curY.toFixed(1) + "px,0)";
    el.style.opacity = op.toFixed(3);
  });
  const endDrag = (e) => {
    if (!toastDragging) return;
    toastDragging = false;
    gestureActive = false;
    try {
      el.releasePointerCapture(e.pointerId);
    } catch (_) {}
    const { vx, vy } = toastTracker.velocity();
    const projX = toastX.value + project(vx, 0.992);
    const projY = toastY.value + project(vy, 0.992);
    if (Math.abs(projX) > 95 || projY > 44) {
      hideToast(vx, vy);
    } else {
      toastX.setParams(0.32, 0.8);
      toastY.setParams(0.32, 0.8);
      toastX.setTarget(0, vx);
      toastY.setTarget(0, vy);
      toastOpacity.setTarget(1);
      ensureAnimLoop();
      toastTimer = setTimeout(() => hideToast(0, 60), 3200);
    }
  };
  el.addEventListener("pointerup", endDrag);
  el.addEventListener("pointercancel", endDrag);
})();

/* ---------- Liquid Glass Tab Pill Spring ---------- */
const pillX = new Spring(0, 0.34, 0.88);
const pillW = new Spring(80, 0.34, 0.90);
let pillInitialized = false;

registerAnimator((dtSec) => {
  const pill = document.querySelector("#tabs .tab-pill");
  if (!pill) return false;
  const mx = pillX.step(dtSec);
  const mw = pillW.step(dtSec);
  if (pillInitialized || mx || mw) {
    const stretch = Math.min(1.045, 1 + Math.abs(pillX.velocity) / 4200);
    pill.style.opacity = "1";
    pill.style.width = Math.max(24, pillW.value).toFixed(2) + "px";
    pill.style.transform =
      "translate3d(" +
      pillX.value.toFixed(2) +
      "px,0,0) scaleX(" +
      stretch.toFixed(4) +
      ")";
  }
  return mx || mw;
});

function ensureTabs() {
  const nav = $("tabs");
  if (!nav) return;
  if (lastTabDemo !== demo || !nav.children.length) {
    lastTabDemo = demo;
    pillInitialized = false;
    const items = titles
      .map((s, i) => {
        if (demo && i === 8) return "";
        return (
          '<button type="button" role="tab" data-a="nav" data-k="' +
          i +
          '" aria-selected="' +
          (tab === i ? "true" : "false") +
          '" class="' +
          (tab === i ? "on" : "") +
          '">' +
          tabIcons[i] +
          "<span>" +
          esc(s) +
          "</span></button>"
        );
      })
      .join("");
    nav.innerHTML = '<div class="tab-pill" aria-hidden="true"></div>' + items;
  } else {
    nav.querySelectorAll("button[data-a='nav']").forEach((b) => {
      const active = Number(b.dataset.k) === tab;
      b.classList.toggle("on", active);
      b.setAttribute("aria-selected", active ? "true" : "false");
    });
  }
}

function syncTabPill(animate = true) {
  const nav = $("tabs");
  const pill = nav?.querySelector(".tab-pill");
  const activeBtn = nav?.querySelector("button.on");
  if (!nav || !pill || !activeBtn) return;
  const x = activeBtn.offsetLeft;
  const w = activeBtn.offsetWidth;
  if (!w) return;
  if (!pillInitialized || !animate || prefersReducedMotion()) {
    pillX.snap(x);
    pillW.snap(w);
    pill.style.opacity = "1";
    pill.style.width = w.toFixed(2) + "px";
    pill.style.transform = "translate3d(" + x.toFixed(2) + "px,0,0)";
    pillInitialized = true;
  } else {
    pillX.setTarget(x);
    pillW.setTarget(w);
    ensureAnimLoop();
  }
  const scroller = $("nav-scroller");
  if (scroller && scroller.scrollWidth > scroller.clientWidth) {
    const targetScroll = x - scroller.clientWidth / 2 + w / 2;
    scroller.scrollTo({
      left: Math.max(0, targetScroll),
      behavior: prefersReducedMotion() ? "auto" : "smooth",
    });
  }
}

window.addEventListener("resize", () => {
  syncTabPill(false);
  if (sheetOpen) {
    updateSheetAxis();
    applySheetTransform(sheetPos.value);
  }
});
document.fonts?.ready?.then(() => syncTabPill(false));

/* ---------- Draggable Liquid Glass Inspector Sheet (1:1 Pointer + Velocity Handoff) ---------- */
const sheetPos = new Spring(1, 0.34, 0.88); // 0 = open, 1 = closed
let sheetOpen = false;
let sheetDragging = false;
let sheetAxis = "x"; // "x" on desktop, "y" on mobile
let sheetDim = 470;
let sheetTracker = new VelocityTracker();
let sheetDragStart = { x: 0, y: 0, basePx: 0 };

function updateSheetAxis() {
  const isCompact = window.innerWidth <= 760;
  sheetAxis = isCompact ? "y" : "x";
  const el = $("sheet");
  if (!el) return;
  const rect = el.getBoundingClientRect();
  sheetDim = isCompact
    ? Math.max(260, rect.height || window.innerHeight * 0.72)
    : Math.max(300, (rect.width || 460) + 28);
}

function applySheetTransform(normProgress) {
  const el = $("sheet");
  const bg = $("sheet-backdrop");
  const stage = $("app-stage");
  if (!el || !bg) return;
  const openFrac = Math.max(0, Math.min(1, 1 - normProgress));
  const px = normProgress * sheetDim;
  el.style.transform =
    sheetAxis === "y"
      ? "translate3d(0," + px.toFixed(2) + "px,0)"
      : "translate3d(" + px.toFixed(2) + "px,0,0)";
  el.style.opacity = Math.max(0, Math.min(1, 0.25 + 0.75 * openFrac)).toFixed(3);
  bg.style.opacity = openFrac.toFixed(3);
  if (stage && !prefersReducedMotion()) {
    const s = 1 - 0.012 * openFrac;
    stage.style.transform = s < 0.9995 ? "scale(" + s.toFixed(4) + ")" : "";
  }
}

registerAnimator((dtSec) => {
  if (sheetDragging) return false;
  const moving = sheetPos.step(dtSec);
  const el = $("sheet");
  const bg = $("sheet-backdrop");
  if (!el || !bg) return false;
  if (sheetOpen || moving) {
    applySheetTransform(sheetPos.value);
  }
  if (!sheetOpen && !moving && sheetPos.value >= 0.99) {
    el.classList.remove("visible");
    el.setAttribute("aria-hidden", "true");
    bg.classList.remove("open");
    bg.setAttribute("aria-hidden", "true");
    document.body.classList.remove("sheet-open");
    if ($("app-stage")) $("app-stage").style.transform = "";
  }
  return moving;
});

function openSheet({ eyebrow, title: heading, html, footerHtml = "" }) {
  updateSheetAxis();
  $("sheet-eyebrow").textContent = eyebrow || "Inspector";
  $("sheet-title").textContent = heading || "Details";
  $("sheet-body").innerHTML = html;
  const foot = $("sheet-foot");
  if (footerHtml) {
    foot.innerHTML = footerHtml;
    foot.hidden = false;
  } else {
    foot.innerHTML = "";
    foot.hidden = true;
  }
  const el = $("sheet");
  const bg = $("sheet-backdrop");
  el.classList.add("visible");
  el.setAttribute("aria-hidden", "false");
  bg.classList.add("open");
  bg.setAttribute("aria-hidden", "false");
  document.body.classList.add("sheet-open");
  if (!sheetOpen) {
    sheetPos.snap(1);
    applySheetTransform(1);
  }
  sheetOpen = true;
  sheetPos.setParams(0.34, 0.88);
  sheetPos.setTarget(0);
  ensureAnimLoop();
}

function closeSheet(releaseVelocityPx = 0) {
  if (!sheetOpen) return;
  updateSheetAxis();
  sheetOpen = false;
  const relVel = releaseVelocityPx / Math.max(1, sheetDim);
  sheetPos.setParams(0.30, 0.95);
  sheetPos.setTarget(1, relVel);
  ensureAnimLoop();
}

(function wireSheetGestures() {
  const head = $("sheet-head");
  const sheetEl = $("sheet");
  const bg = $("sheet-backdrop");
  const closeBtn = $("sheet-close");
  if (!head || !sheetEl) return;

  closeBtn?.addEventListener("click", () => closeSheet(0));
  bg?.addEventListener("click", () => closeSheet(0));

  head.addEventListener("pointerdown", (e) => {
    if (e.target.closest("button")) return;
    updateSheetAxis();
    sheetDragging = true;
    gestureActive = true;
    head.setPointerCapture(e.pointerId);
    sheetTracker.reset();
    sheetTracker.push(e.clientX, e.clientY);
    const currentPx = sheetPos.value * sheetDim;
    sheetPos.snap(sheetPos.value);
    sheetDragStart = { x: e.clientX, y: e.clientY, basePx: currentPx };
  });

  head.addEventListener("pointermove", (e) => {
    if (!sheetDragging) return;
    sheetTracker.push(e.clientX, e.clientY);
    const rawDelta =
      sheetAxis === "y"
        ? e.clientY - sheetDragStart.y
        : e.clientX - sheetDragStart.x;
    const rawPx = sheetDragStart.basePx + rawDelta;
    const clampedPx =
      rawPx < 0 ? rubberband(rawPx, sheetDim, 0.55) : rawPx;
    const norm = clampedPx / Math.max(1, sheetDim);
    sheetPos.snap(norm);
    applySheetTransform(norm);
  });

  const endDrag = (e) => {
    if (!sheetDragging) return;
    sheetDragging = false;
    gestureActive = false;
    try {
      head.releasePointerCapture(e.pointerId);
    } catch (_) {}
    const { vx, vy } = sheetTracker.velocity();
    const vPx = sheetAxis === "y" ? vy : vx;
    const curPx = sheetPos.value * sheetDim;
    const projectedPx = curPx + project(vPx, 0.994);
    if (projectedPx > sheetDim * 0.32) {
      closeSheet(vPx);
    } else {
      sheetOpen = true;
      sheetPos.setParams(0.32, 0.82);
      sheetPos.setTarget(0, vPx / Math.max(1, sheetDim));
      ensureAnimLoop();
    }
  };
  head.addEventListener("pointerup", endDrag);
  head.addEventListener("pointercancel", endDrag);
})();

/* ---------- Anchored Liquid Glass Confirmation Modal ---------- */
const confirmAnim = new Spring(0, 0.28, 0.96);
let confirmOpen = false;
let confirmResolver = null;

registerAnimator((dtSec) => {
  const m = confirmAnim.step(dtSec);
  const bg = $("confirm-backdrop");
  const modal = $("confirm-modal");
  const stage = $("app-stage");
  if (!bg || !modal) return false;
  if (confirmOpen || m) {
    const p = Math.max(0, Math.min(1.06, confirmAnim.value));
    const op = Math.max(0, Math.min(1, p));
    bg.style.opacity = op.toFixed(3);
    modal.style.opacity = op.toFixed(3);
    const sc = 0.91 + 0.09 * p;
    modal.style.transform = "scale(" + sc.toFixed(4) + ")";
    if (stage && !prefersReducedMotion() && !sheetOpen) {
      const s = 1 - 0.012 * op;
      stage.style.transform = s < 0.9995 ? "scale(" + s.toFixed(4) + ")" : "";
    }
  }
  if (!confirmOpen && !m && confirmAnim.value <= 0.01) {
    bg.classList.remove("open");
    bg.setAttribute("aria-hidden", "true");
    if (!sheetOpen && stage) stage.style.transform = "";
  }
  return m;
});

function askConfirm({
  eyebrow = "Confirmation",
  title: heading = "Confirm action",
  message = "",
  summary = [],
  confirmLabel = "Confirm",
  confirmClass = "primary",
  originEl = null,
}) {
  return new Promise((resolve) => {
    if (confirmResolver) confirmResolver(false);
    confirmResolver = resolve;
    $("confirm-eyebrow").textContent = eyebrow;
    $("confirm-title").textContent = heading;
    $("confirm-message").textContent = message;
    const sumEl = $("confirm-summary");
    if (summary.length) {
      sumEl.innerHTML = summary
        .map(
          ([k, v]) =>
            '<div class="split"><span>' +
            esc(k) +
            "</span><b>" +
            esc(v) +
            "</b></div>",
        )
        .join("");
      sumEl.hidden = false;
    } else {
      sumEl.innerHTML = "";
      sumEl.hidden = true;
    }
    const okBtn = $("confirm-ok");
    okBtn.textContent = confirmLabel;
    okBtn.className = confirmClass;

    const modal = $("confirm-modal");
    if (originEl && modal) {
      const r = originEl.getBoundingClientRect();
      const ox = r.left + r.width / 2 - window.innerWidth / 2;
      const oy = r.top + r.height / 2 - window.innerHeight / 2;
      modal.style.transformOrigin =
        "calc(50% + " +
        Math.round(ox * 0.45) +
        "px) calc(50% + " +
        Math.round(oy * 0.45) +
        "px)";
    } else if (modal) {
      modal.style.transformOrigin = "center center";
    }

    const bg = $("confirm-backdrop");
    bg.classList.add("open");
    bg.setAttribute("aria-hidden", "false");
    confirmOpen = true;
    confirmAnim.snap(0);
    confirmAnim.setTarget(1);
    ensureAnimLoop();
    setTimeout(() => okBtn.focus(), 20);
  });
}

function resolveConfirm(val) {
  if (!confirmOpen) return;
  confirmOpen = false;
  confirmAnim.setTarget(0);
  ensureAnimLoop();
  const r = confirmResolver;
  confirmResolver = null;
  if (r) r(val);
}

$("confirm-cancel")?.addEventListener("click", () => resolveConfirm(false));
$("confirm-ok")?.addEventListener("click", () => resolveConfirm(true));
$("confirm-backdrop")?.addEventListener("click", (e) => {
  if (e.target === $("confirm-backdrop")) resolveConfirm(false);
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (confirmOpen) resolveConfirm(false);
    else if (sheetOpen) closeSheet(0);
  }
});

/* ---------- Instant Pointer-Down Press Feedback ---------- */
document.addEventListener("pointerdown", (e) => {
  const b = e.target.closest("button, .btn");
  if (!b || b.disabled) return;
  b.classList.add("is-pressed");
  const clear = () => b.classList.remove("is-pressed");
  b.addEventListener("pointerup", clear, { once: true });
  b.addEventListener("pointercancel", clear, { once: true });
  b.addEventListener("pointerleave", clear, { once: true });
});

/* ---------- API Client ---------- */
async function request(actionName, data = {}) {
  let r = await fetch("/api", {
    method: "POST",
    cache: "no-store",
    headers: { "Content-Type": "application/json", "X-DeepGreen": token },
    body: JSON.stringify({ action: actionName, demo, ...data }),
  });
  if (!r.ok) throw Error("Connection expired. Reload the page.");
  let v = await r.json();
  if (v.error) throw Error(v.error);
  return v;
}

const syncButton = () =>
  btn(
    state.paper_busy ? "Syncing…" : "Sync Alpaca",
    "sync",
    "",
    "tiny",
    !state.config.alpaca || !state.paper_keys || state.paper_busy,
  );

/* ---------- View Builders ---------- */
function filteredSignals() {
  let rows = state.rankings || [];
  const qLower = signalQuery.trim().toLowerCase();
  return rows.filter((o) => {
    if (signalGate === "eligible" && o.gate !== "Paper eligible") return false;
    if (signalGate === "study" && o.gate !== "Study only") return false;
    if (
      signalGate === "other" &&
      (o.gate === "Paper eligible" || o.gate === "Study only")
    )
      return false;
    if (qLower) {
      const hay =
        (o.row.ticker || "") +
        " " +
        (o.row.evidence || "") +
        " " +
        (o.gate || "");
      if (!hay.toLowerCase().includes(qLower)) return false;
    }
    return true;
  });
}

function signalsBodyHtml(rows, short = false) {
  const actionable =
    state.config.alpaca && state.writes && state.paper_keys && !demo;
  return rows.length
    ? table(
        [
          "Symbol",
          "Score",
          ...(short ? [] : ["Evidence", "Observed", "Option ask"]),
          "Screen",
          ...(short ? [] : ["Actions"]),
        ],
        rows.map((o) => {
          const r = o.row;
          const q = r.option;
          const m =
            '<span class="meter"><i class="' +
            (o.score < 0 ? "down" : "") +
            '" style="left:' +
            Math.min(50, 50 + 50 * o.score) +
            "%;width:" +
            Math.abs(50 * o.score) +
            '%"></i></span>';
          const ask = q ? esc(q.right) + " " + usd(q.ask / 100) : "—";
          const acts = [];
          if (!r.verified) {
            acts.push(btn("Verify", "verify_row", o.key, "tiny secondary"));
          }
          if (actionable && q) {
            acts.push(
              btn(
                "Check & submit",
                "buy",
                o.key,
                "tiny",
                state.paper_busy || state.book.halted,
              ),
            );
          }
          return {
            cls: "clickable-row",
            attrs: 'data-a="inspect_signal" data-k="' + esc(o.key) + '"',
            cells: [
              "<b>" + esc(r.ticker) + "</b>",
              m + num(o.score),
              ...(short ? [] : [wrap(r.evidence), dt(r.at), ask]),
              tag(o.gate, gateTagClass(o.gate)),
              ...(short
                ? []
                : [
                    acts.length
                      ? '<div class="actions">' + acts.join("") + "</div>"
                      : "—",
                  ]),
            ],
          };
        }),
      )
    : blank(
        state.rankings.length ? "No matching signals" : "No imported signals",
        state.rankings.length
          ? "Adjust your search or gate filter to inspect the rest of the ranked universe."
          : "Run the built-in signal generator (TFT + Kronos-small + Chronos-Bolt-small) or import JSON.",
        state.rankings.length
          ? btn("Reset filters", "sig_reset", "", "secondary")
          : btn("Generate signals", "generate_signals", "", "primary", state.signal_busy) +
              btn("Explore sample", "swap", "", "secondary"),
      );
}

function updateFilteredSignalsUI() {
  const host = $("sig-table-host");
  if (!host) return false;
  const rows = filteredSignals();
  host.innerHTML = signalsBodyHtml(rows, false);
  const countEl = $("sig-count");
  if (countEl) countEl.textContent = rows.length + " / " + state.rankings.length + " symbols";
  document.querySelectorAll("[data-a='sig_gate']").forEach((b) => {
    b.classList.toggle("on", b.dataset.k === signalGate);
  });
  return true;
}

function signals(short = false) {
  const rows = short ? (state.rankings || []).slice(0, 7) : filteredSignals();

  const filterBar =
    !short && state.rankings.length
      ? '<div class="filter-bar">' +
        '<div class="search-box">' +
        '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><circle cx="7" cy="7" r="4.8"/><path d="M10.8 10.8L14 14"/></svg>' +
        '<input id="sig-search" class="search-input" type="search" placeholder="Filter symbol, evidence, gate…" value="' +
        esc(signalQuery) +
        '">' +
        "</div>" +
        '<div class="seg" role="group" aria-label="Gate filter">' +
        [
          ["all", "All"],
          ["eligible", "Eligible"],
          ["study", "Study only"],
          ["other", "Blocked"],
        ]
          .map(
            ([id, label]) =>
              '<button type="button" data-a="sig_gate" data-k="' +
              id +
              '" class="' +
              (signalGate === id ? "on" : "") +
              '">' +
              esc(label) +
              "</button>",
          )
          .join("") +
        "</div></div>"
      : "";

  const bodyHtml = short
    ? signalsBodyHtml(rows, true)
    : '<div id="sig-table-host">' + signalsBodyHtml(rows, false) + "</div>";

  return card(
    short ? "Latest signals" : "Ranked observations",
    short
      ? "One observation per symbol · Tap any row to inspect"
      : "Composite mean of available signed features · Tap any row for full option & feature breakdown.",
    filterBar + bodyHtml,
    short
      ? go(1, "View all")
      : '<span id="sig-count" class="tag neutral">' +
          esc(rows.length + " / " + state.rankings.length + " symbols") +
          "</span>",
  );
}

function alphaOptimizationCard() {
  const la = state.latest_alpha;
  if (!la || !la.portfolio || !la.assets?.length) {
    return card(
      "Beta neutralization & portfolio optimization",
      "Cross-sectional factor residualization (MktBeta, SMB, sectors) + Black-Litterman + constrained MVO",
      blank(
        "No optimization run yet",
        "Run Generate signals to score TFT, Kronos-small, and Chronos-Bolt-small through beta neutralization and MVO.",
        btn(
          state.signal_busy ? "Running models…" : "Generate signals & optimize",
          "generate_signals",
          "",
          "primary",
          state.signal_busy,
        ),
      ),
    );
  }
  const p = la.portfolio;
  const detMap = Object.fromEntries((la.details || []).map((d) => [d.ticker, d]));
  const summaryStrip = pad(
    '<div class="stats">' +
      stat("Models", (la.models_used || []).length, (la.models_used || []).join(", ")) +
      stat("Portfolio Net Beta", Number(p.net_beta).toFixed(4), "Beta-neutral MVO target") +
      stat("Alpha-Beta Corr", Number(p.alpha_beta_corr).toFixed(4), "Residual orthogonality") +
      stat("Expected Sharpe", Number(p.expected_sharpe).toFixed(2), "Annualized BL+MVO (" + esc(p.covariance_method) + ")") +
      "</div>",
  );
  const rows = table(
    [
      "Ticker",
      "Sector",
      "Close",
      "TFT / Kronos / Chronos",
      "Mkt Beta",
      "SMB",
      "Alpha Pure",
      "Sigma Idio",
      "MVO Weight",
      "Target $",
      "Opt Signal",
    ],
    la.assets.map((a) => {
      const d = detMap[a.ticker] || {};
      const fmtR = (v) => (v == null ? "—" : (v * 100).toFixed(2) + "%");
      return {
        cls: "clickable-row",
        attrs: 'data-a="inspect_alpha" data-k="' + esc(a.ticker) + '"',
        cells: [
          "<b>" + esc(a.ticker) + "</b>",
          esc(a.sector),
          usd(a.close),
          esc(fmtR(d.tft_r_hat_h) + " / " + fmtR(d.kronos_r_hat_h) + " / " + fmtR(d.chronos_r_hat_h)),
          num(a.mkt_beta),
          num(a.smb_exposure),
          num(a.alpha_pure),
          (Number(a.sigma_idio_daily) * 100).toFixed(2) + "%",
          (Number(a.opt_weight) * 100).toFixed(2) + "%",
          usd(a.target_dollars),
          num(a.option_signal),
        ],
      };
    }),
  );
  return card(
    "Beta neutralization & portfolio optimization",
    "Factors: " +
      (p.factor_columns || []).join(", ") +
      " · Gross " +
      (p.gross_exposure * 100).toFixed(1) +
      "% · Net " +
      (p.net_exposure * 100).toFixed(1) +
      "% · " +
      p.active_positions +
      " active",
    summaryStrip + rows,
    tag(dt(la.as_of), "neutral"),
  );
}

function automationDetailsHtml() {
  if (demo || !state) return "";
  const c = state.config || {};
  const prog = state.automation_progress || {};
  const la = state.latest_alpha || {};
  const busy = Boolean(
    state.signal_busy || state.paper_busy || state.llm_busy || prog.active,
  );
  const phase = prog.phase || (busy ? "running" : "idle");
  const step = Number(prog.step || 0);
  const total = Number(prog.total || 0);
  const pct =
    total > 0
      ? Math.max(4, Math.min(100, Math.round((step / total) * 100)))
      : prog.active
        ? 18
        : phase === "done"
          ? 100
          : 0;
  const modelsUsed = la.models_used?.length
    ? la.models_used.join(" + ")
    : "TFT + Kronos + Chronos";
  const steps = Array.isArray(prog.steps) ? prog.steps.slice(-16).reverse() : [];
  const warnings = Array.isArray(la.warnings) ? la.warnings : [];
  const wlLabel =
    !c.watchlist?.length ||
    c.watchlist.some((w) => ["*", "UNIVERSE", "ALL"].includes(w))
      ? "UNIVERSE (US equity screen)"
      : c.watchlist.length + " symbols";
  const phaseLabels = {
    universe: "Discovering Alpaca equity universe",
    bars: "Loading Alpaca OHLCV history",
    events: "Loading news & EDGAR filings",
    "chronos-bolt-small": "Running Chronos-Bolt-small forecasts",
    "kronos-small": "Running Kronos-small forecasts",
    "tempus-tft": "Running Tempus TFT (ONNX) inference",
    "alpha-mvo": "Running Beta Neutralization & MVO",
    options: "Fetching live candidate option chains",
    pricing: "Section 6 binomial pricing",
    saving: "Saving SQLite batch & alpha",
    done: "Last cycle completed",
    error: "Run error",
  };
  const phaseLabel = phaseLabels[phase] || (busy ? "Running pipeline" : "Idle");
  const detailText = prog.detail
    ? " · " + esc(prog.detail)
    : prog.symbol
      ? " · " + esc(prog.symbol)
      : "";
  const countText = total > 0 ? " (" + step + "/" + total + ")" : "";
  return (
    '<details class="auto-details" ' +
    (autoDetailsOpen ? "open" : "") +
    ">" +
    "<summary>" +
    "<span>" +
    (busy ? '<span class="dot-live"></span>' : "") +
    "Signal & automation progress: <b>" +
    esc(phaseLabel) +
    "</b>" +
    esc(countText) +
    detailText +
    "</span>" +
    '<span class="badge-mini">' +
    esc(modelsUsed) +
    "</span></summary>" +
    '<div class="auto-body">' +
    (pct > 0 ? '<div class="pbar"><i style="width:' + pct + '%"></i></div>' : "") +
    '<div class="auto-meta">' +
    "<span><b>Scope:</b> " +
    esc(wlLabel) +
    "</span>" +
    "<span><b>Active step:</b> " +
    esc(prog.detail || prog.phase || "Waiting") +
    "</span>" +
    "<span><b>Updated:</b> " +
    (prog.updated_at ? esc(dt(prog.updated_at)) : "—") +
    "</span>" +
    (la.portfolio
      ? "<span><b>Universe scored:</b> " +
        esc(la.assets?.length || 0) +
        " tickers · <b>Active MVO:</b> " +
        esc(la.portfolio.active_positions) +
        " · <b>Net β:</b> " +
        Number(la.portfolio.net_beta).toFixed(3) +
        "</span>"
      : "") +
    "</div>" +
    (prog.error ? '<div class="alert error">' + esc(prog.error) + "</div>" : "") +
    (warnings.length
      ? '<div class="auto-meta"><b>Model warnings (' +
        warnings.length +
        "):</b> " +
        esc(warnings.slice(0, 6).join(" · ")) +
        "</div>"
      : "") +
    (steps.length
      ? '<ul class="steplist">' +
        steps
          .map(
            (s) =>
              '<li><span class="st-time">' +
              esc(dt(s.at)) +
              '</span><span class="st-phase">' +
              esc(s.phase) +
              "</span><span>" +
              esc(s.detail) +
              "</span></li>",
          )
          .join("") +
        "</ul>"
      : '<p style="margin:0;font-size:12px">No steps recorded in this session yet. Click "Run signals now" or "Start full automation" to stream live model execution.</p>') +
    "</div></details>"
  );
}

function autopilotCard() {
  if (demo) return "";
  const c = state.config;
  const active = Boolean(c.autopilot);
  const tradeReady =
    c.alpaca && state.paper_keys && state.writes && state.automation_enabled;
  const la = state.latest_alpha;
  const isUniverse =
    !c.watchlist?.length ||
    c.watchlist.some((w) => ["*", "UNIVERSE", "ALL"].includes(w));
  const actionBtn = active
    ? btn("Stop full automation", "autopilot_stop", "", "warn")
    : btn(
        state.signal_busy ? "Starting autopilot…" : "Start full automation",
        "autopilot_start",
        "",
        "primary",
        state.signal_busy,
      );
  return (
    '<section class="card focus glass-rim"><div class="split"><div>' +
    '<div class="eyebrow">Autonomous workstation</div>' +
    "<h2>" +
    (active ? "Full automation is running" : "One-click autonomous operations") +
    "</h2>" +
    "<p>" +
    (active
      ? "Loop active every " +
        esc(c.signal_interval_mins) +
        " min across " +
        (isUniverse ? "full US equity universe" : c.watchlist.length + " symbols") +
        ": TFT + Kronos-small + Chronos-Bolt-small → Beta Neutralization & MVO → Local Ollama agent → Alpaca Paper " +
        (c.automation && tradeReady ? "(auto orders live)." : "(monitoring / sync mode).")
      : "Starts continuous model signal generation, beta-neutralized MVO portfolio optimization, local Ollama agent reviews, EDGAR/news checks, and scheduled Alpaca Paper execution.") +
    "</p>" +
    '<div class="actions" style="margin-top:8px">' +
    tag(active ? "Autopilot ON" : "Autopilot OFF", active ? "" : "neutral") +
    tag(
      state.signal_busy
        ? "Models running"
        : state.last_signals
          ? "Last run " + dt(state.last_signals)
          : "Awaiting first run",
      "neutral",
    ) +
    tag(
      tradeReady
        ? c.automation
          ? "Auto-trade ON"
          : "Paper ready"
        : "Read-only / check env",
      tradeReady ? "" : "neutral",
    ) +
    (la?.portfolio
      ? tag("Net Beta " + Number(la.portfolio.net_beta).toFixed(3), "neutral")
      : "") +
    "</div></div>" +
    '<div class="actions">' +
    actionBtn +
    btn(
      state.signal_busy ? "Generating…" : "Run signals now",
      "generate_signals",
      "",
      "secondary",
      state.signal_busy,
    ) +
    "</div></div>" +
    automationDetailsHtml() +
    "</section>"
  );
}

function logs(n = 60) {
  return card(
    "Activity log",
    "Latest local events",
    state.log.length
      ? pad(
          state.log
            .slice(0, n)
            .map(
              (x) =>
                '<div class="rule"><div class="split"><b>' +
                esc(x.kind) +
                "</b><small>" +
                dt(x.at) +
                "</small></div><p>" +
                esc(x.detail) +
                "</p></div>",
            )
            .join(""),
        )
      : blank("No activity yet", "Checks and reports will appear here."),
    n < 60 ? go(7, "See log") : "",
  );
}

function checks() {
  const a = state.paper;
  const age = a ? state.at - a.synced : Infinity;
  return card(
    "System checks",
    "Live service & guard status",
    pad(
      kpi(
        "Alpaca Paper",
        demo
          ? tag("Sample only", "neutral")
          : !state.paper_keys
            ? tag("Keys missing", "warn")
            : !state.config.alpaca
              ? tag("Off", "neutral")
              : state.paper_error || age > 90
                ? tag("Check sync", "warn")
                : tag("Synced"),
      ) +
        kpi(
          "Order access",
          tag(
            state.writes && state.config.alpaca && state.paper_keys
              ? "Paper only"
              : "Disabled",
            "neutral",
          ),
        ) +
        kpi(
          "Scheduled orders",
          tag(
            state.automation_enabled &&
              state.config.automation &&
              state.paper_keys
              ? "Paper enabled"
              : "Off",
            state.automation_enabled && state.config.automation
              ? "warn"
              : "neutral",
          ),
        ) +
        kpi(
          "SEC monitor",
          tag(
            state.sec_busy
              ? "Polling"
              : state.config.edgar
                ? state.last_sec
                  ? dt(state.last_sec)
                  : "Waiting"
                : "Off",
            state.config.edgar ? "" : "neutral",
          ),
        ) +
        kpi(
          "Local model",
          tag(state.llm_busy ? "Working" : state.config.model, "neutral"),
        ) +
        kpi(
          "Auto briefs",
          tag(
            state.config.agent ? "On" : "Off",
            state.config.agent ? "" : "neutral",
          ),
        ),
    ),
    demo ? "" : go(8, "Configure"),
  );
}

function summary() {
  const p = state.paper;
  const a = p?.account;
  const stats = demo
    ? stat("Sample universe", state.rankings.length, "Fictional symbols") +
      stat(
        "Priced candidates",
        state.rankings.filter((r) => r.row.option).length,
        "Synthetic quotes",
      ) +
      stat("Cost ceiling", "$10.00", "Illustrative 2% cap") +
      stat("Study dates", state.research.dates, "With verified rows")
    : stat(
        "Paper equity",
        usd(a?.equity),
        p ? "Synced " + dt(p.synced) : "Awaiting Alpaca",
      ) +
      stat("Cash", usd(a?.cash), "Alpaca account") +
      stat(
        "Entry budget",
        usd(state.budget / 100),
        p ? "2% · capped at $10" : "Default $500 plan",
      ) +
      stat(
        "Open positions",
        p ? p.positions.length : "—",
        state.book.halted
          ? "Entries paused"
          : p?.blocked
            ? "Check working orders"
            : "Single-contract policy",
      );

  const lead =
    !demo && !p
      ? '<section class="card focus glass-rim"><div class="eyebrow">Getting started</div><h2>Connect your Alpaca paper account</h2><p>Use paper keys to pull balances, orders, positions and fills. Run the sample first to inspect the research workflow without credentials.</p><div class="actions">' +
        btn("Open settings", "nav", 8, "primary") +
        btn("Explore sample", "swap", "", "secondary") +
        "</div></section>"
      : "";

  return (
    title(
      "Operations overview",
      demo
        ? "A fictional case study for testing signals, backtests, and option screening."
        : "Daily monitoring, multi-model inference, and paper execution in one local workspace.",
      demo
        ? btn("Advance sample", "tick") +
            btn(
              state.signal_busy ? "Running models…" : "Generate sample signals",
              "generate_signals",
              "",
              "primary",
              state.signal_busy,
            )
        : (state.config.autopilot
            ? btn("Stop automation", "autopilot_stop", "", "warn")
            : btn(
                "Start full automation",
                "autopilot_start",
                "",
                "primary",
                state.signal_busy,
              )) +
            syncButton() +
            go(6, "Run brief"),
    ) +
    '<div class="stats glass-rim">' +
    stats +
    "</div>" +
    autopilotCard() +
    '<div class="cols">' +
    stack(lead + signals(true) + positions()) +
    stack(checks() + logs(4)) +
    "</div>"
  );
}

function positions() {
  const rows = state.paper?.positions || [];
  return card(
    "Positions",
    "Long options can carry exercise risk near expiry.",
    rows.length
      ? table(
          ["Instrument", "Qty", "Value", "Open P&L", ""],
          rows.map((p) => [
            "<b>" + esc(p.symbol) + "</b>",
            esc(p.qty),
            usd(p.market_value),
            num(Number(p.unrealized_pl), 2),
            p.asset_class === "us_option" &&
            p.side === "long" &&
            Number(p.qty) === 1
              ? btn(
                  "Close at bid",
                  "sell",
                  p.symbol,
                  "tiny",
                  !state.writes || state.paper_busy || !state.config.alpaca,
                )
              : tag("Monitor", "neutral"),
          ]),
        )
      : blank(
          demo
            ? "Sample is read-only"
            : state.paper
              ? "No open positions"
              : "No account snapshot",
          demo
            ? "Only Alpaca can fill a paper order."
            : "Positions appear here after Alpaca confirms them.",
        ),
  );
}

function broker() {
  const p = state.paper;
  let ui = title(
    "Alpaca Paper",
    p
      ? "Broker snapshot · " + dt(p.synced)
      : "Order and fill records come directly from Alpaca.",
    syncButton() + go(8, "Settings"),
  );
  if (!p) return ui + checks() + positions();
  ui +=
    '<div class="stats glass-rim">' +
    stat("Equity", usd(p.account.equity), p.account.status) +
    stat("Cash", usd(p.account.cash), "Paper cash") +
    stat("Buying power", usd(p.account.buying_power), "Broker limit") +
    stat(
      "Market",
      p.clock?.is_open ? "Open" : "Closed",
      p.blocked ? "Orders unresolved" : "No order block",
    ) +
    "</div>";
  if (p.unresolved?.length)
    ui +=
      '<div class="alert">Unconfirmed order IDs · ' +
      esc(p.unresolved.join(", ")) +
      " · Reconcile in Alpaca before resuming.</div>";
  return (
    ui +
    positions() +
    card(
      "Orders",
      "Recent broker history and open orders",
      p.orders.length
        ? table(
            [
              "Symbol",
              "Side",
              "Quantity",
              "Limit",
              "Filled",
              "Average price",
              "Status",
              "Client ID",
            ],
            p.orders.map((o) => [
              "<b>" + esc(o.symbol) + "</b>",
              esc(o.side),
              esc(o.qty),
              usd(o.limit_price),
              esc(o.filled_qty),
              usd(o.filled_avg_price),
              tag(o.status, "neutral"),
              '<span class="mono">' + esc(o.client_order_id) + "</span>",
            ]),
          )
        : blank(
            "No orders",
            "Accepted orders remain open until Alpaca updates their status.",
          ),
    ) +
    card(
      "Fill activity",
      "Most recent 100 broker fills",
      p.fills.length
        ? table(
            ["Time", "Instrument", "Side", "Quantity", "Price", "Order ID"],
            p.fills.map((x) => [
              esc(x.transaction_time),
              "<b>" + esc(x.symbol) + "</b>",
              esc(x.side),
              esc(x.qty),
              usd(x.price),
              '<span class="mono">' + esc(x.order_id) + "</span>",
            ]),
          )
        : blank("No fills", "DeepGreen never assumes an order was filled."),
    )
  );
}

function research() {
  const tests = state.research.tests || [];
  const composite = tests[6] || { eligible: 0, n: 0 };
  return (
    title(
      "Weekend research",
      "First verified observation per symbol and UTC date. Three-session outcomes are supplied separately.",
      go(5, "Open backtest") +
        go(6, "Agent review") +
        btn("Export results", "export", "", "primary"),
    ) +
    card(
      "Cross-sectional evidence",
      "Daily Spearman correlation and top-minus-bottom spread against supplied peer-relative returns.",
      table(
        [
          "Signal family",
          "Observations",
          "Matched",
          "IC dates",
          "Mean IC",
          "Spread dates",
          "Spread (bp)",
        ],
        tests.map((x) => [
          "<b>" + esc(x.name) + "</b>",
          x.eligible,
          x.n,
          x.dates,
          num(x.ic, 3),
          x.spread_dates,
          num(x.spread, 1),
        ]),
      ) +
        '<div class="hint">IC requires three distinct observations and variation. Spreads use at least five names. Neither statistic measures option profits.</div>',
    ) +
    '<div class="half">' +
    card(
      "Data quality",
      "Verification & outcome coverage",
      pad(
        kpi("Total rows", tag(state.research.rows, "neutral")) +
          kpi("Verified study dates", tag(state.research.dates, "neutral")) +
          kpi("Missing outcomes", tag(composite.eligible - composite.n, "warn")),
      ),
    ) +
    card(
      "Review before promotion",
      "Section 8 research boundaries",
      pad(
        "<p>Inspect missing data, event timestamps, losing trades and quote coverage. Compare results across independent periods. No model can change paper controls.</p>",
      ),
    ) +
    "</div>"
  );
}

function filings() {
  return (
    title(
      "SEC filings",
      "Public submissions and evidence reviews for the monitored issuers.",
      btn(
        state.sec_busy ? "Checking…" : "Check SEC",
        "sec",
        "",
        "primary",
        state.sec_busy || !state.config.edgar,
      ) + go(8, "Edit watchlist"),
    ) +
    (!demo ? archiveCard() : "") +
    card(
      "Recent records",
      "Up to 60 records ordered by first local observation.",
      state.filings.length
        ? table(
            ["Issuer", "Form", "Filed", "Items", "Source"],
            state.filings.map((f) => [
              wrap(f.issuer),
              tag(f.type, "neutral"),
              esc(f.filed),
              esc(f.items),
              '<a target="_blank" rel="noreferrer" href="' +
                esc(f.link) +
                '">' +
                esc(f.id) +
                "</a>",
            ]),
          )
        : blank(
            "No SEC records yet",
            "Enable SEC monitoring in Settings to collect filings for the signal watchlist.",
            go(8, "Configure"),
          ),
    ) +
    logs(3)
  );
}

function equitySvg(capped, uncapped) {
  const cPts = capped?.equity_curve || [];
  const uPts = uncapped?.equity_curve || [];
  if (cPts.length < 2 && uPts.length < 2) return "";
  const norm = (pts, start) =>
    pts.map((p) => ({
      at: p.at,
      ret: ((p.equity_cents - start) / Math.max(1, start)) * 100,
    }));
  const cs = norm(cPts, capped.starting_cash_cents);
  const us = norm(uPts, uncapped.starting_cash_cents);
  const all = [...cs, ...us];
  const minT = Math.min(...all.map((p) => p.at));
  const maxT = Math.max(...all.map((p) => p.at));
  const minR = Math.min(0, ...all.map((p) => p.ret));
  const maxR = Math.max(0.5, ...all.map((p) => p.ret));
  const W = 760;
  const H = 164;
  const P = 18;
  const x = (t) => P + ((t - minT) / Math.max(1, maxT - minT)) * (W - 2 * P);
  const y = (r) =>
    H - P - ((r - minR) / Math.max(0.01, maxR - minR)) * (H - 2 * P);
  const path = (arr) =>
    arr
      .map((p, i) => (i ? "L" : "M") + x(p.at).toFixed(1) + "," + y(p.ret).toFixed(1))
      .join(" ");
  const area = (arr) => {
    if (arr.length < 2) return "";
    return (
      path(arr) +
      " L" +
      x(arr[arr.length - 1].at).toFixed(1) +
      "," +
      y(0).toFixed(1) +
      " L" +
      x(arr[0].at).toFixed(1) +
      "," +
      y(0).toFixed(1) +
      " Z"
    );
  };
  const y0 = y(0).toFixed(1);
  return (
    '<div class="chartbox">' +
    '<div class="split" style="margin-bottom:8px">' +
    '<small>Cumulative return % over simulated sessions</small>' +
    '<div class="actions">' +
    '<small><span class="pos">● Capped ($' +
    (capped.starting_cash_cents / 100).toFixed(0) +
    ')</span> &nbsp; <span style="color:var(--blue)">● Uncapped</span></small>' +
    "</div></div>" +
    '<div class="chart-readout" id="eq-readout">Hover curve to inspect session return</div>' +
    '<svg id="eq-svg" viewBox="0 0 ' +
    W +
    " " +
    H +
    '" preserveAspectRatio="none">' +
    "<defs>" +
    '<linearGradient id="eqCapFill" x1="0" y1="0" x2="0" y2="1">' +
    '<stop offset="0%" stop-color="var(--accent)" stop-opacity="0.28"/>' +
    '<stop offset="100%" stop-color="var(--accent)" stop-opacity="0.01"/>' +
    "</linearGradient>" +
    "</defs>" +
    '<line x1="' +
    P +
    '" y1="' +
    y0 +
    '" x2="' +
    (W - P) +
    '" y2="' +
    y0 +
    '" stroke="var(--hairline-strong)" stroke-dasharray="4 4"/>' +
    (cs.length > 1 ? '<path d="' + area(cs) + '" fill="url(#eqCapFill)"/>' : "") +
    (us.length > 1
      ? '<path d="' + path(us) + '" fill="none" stroke="var(--blue)" stroke-width="2" stroke-linejoin="round"/>'
      : "") +
    (cs.length > 1
      ? '<path d="' + path(cs) + '" fill="none" stroke="var(--accent)" stroke-width="2.5" stroke-linejoin="round"/>'
      : "") +
    '<line id="eq-cross" x1="0" y1="' +
    P +
    '" x2="0" y2="' +
    (H - P) +
    '" stroke="var(--muted)" stroke-width="1" stroke-dasharray="3 3" opacity="0"/>' +
    "</svg></div>"
  );
}

function wireEquityChart(capped, uncapped) {
  const svg = $("eq-svg");
  const readout = $("eq-readout");
  const cross = $("eq-cross");
  if (!svg || !readout || !cross) return;
  const norm = (pts, start) =>
    pts.map((p) => ({
      at: p.at,
      ret: ((p.equity_cents - start) / Math.max(1, start)) * 100,
    }));
  const cs = norm(capped?.equity_curve || [], capped.starting_cash_cents);
  const us = norm(uncapped?.equity_curve || [], uncapped.starting_cash_cents);
  const all = [...cs, ...us];
  if (all.length < 2) return;
  const minT = Math.min(...all.map((p) => p.at));
  const maxT = Math.max(...all.map((p) => p.at));
  const W = 760;
  const P = 18;
  const nearest = (arr, targetAt) => {
    if (!arr.length) return null;
    let best = arr[0];
    let bestD = Math.abs(arr[0].at - targetAt);
    for (const pt of arr) {
      const d = Math.abs(pt.at - targetAt);
      if (d < bestD) {
        best = pt;
        bestD = d;
      }
    }
    return best;
  };
  svg.addEventListener("pointermove", (e) => {
    const r = svg.getBoundingClientRect();
    if (!r.width) return;
    const fx = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
    const svgX = P + fx * (W - 2 * P);
    const targetAt = minT + fx * Math.max(1, maxT - minT);
    const cp = nearest(cs, targetAt);
    const up = nearest(us, targetAt);
    cross.setAttribute("x1", svgX.toFixed(1));
    cross.setAttribute("x2", svgX.toFixed(1));
    cross.setAttribute("opacity", "0.75");
    readout.textContent =
      dt(Math.round(targetAt)) +
      (cp ? "  ·  Capped " + (cp.ret >= 0 ? "+" : "") + cp.ret.toFixed(2) + "%" : "") +
      (up ? "  ·  Uncapped " + (up.ret >= 0 ? "+" : "") + up.ret.toFixed(2) + "%" : "");
  });
  svg.addEventListener("pointerleave", () => {
    cross.setAttribute("opacity", "0");
    readout.textContent = "Hover curve to inspect session return";
  });
}

function readBtForm() {
  const f = $("btparams");
  if (!f) return;
  const g = (k) => Number(f.elements[k]?.value);
  btParams = {
    cap_dollars: g("cap_dollars") || 500,
    starting_cash_dollars: g("starting_cash_dollars") || 500,
    hold_sessions: Math.max(1, Math.round(g("hold_sessions") || 3)),
    approval_delay_secs: Math.max(0, Math.round(g("approval_delay_secs") || 0)),
    spread_multiplier: Math.max(1, g("spread_multiplier") || 1),
    fee_dollars: Math.max(0, g("fee_dollars") || 0),
    random_controls: Math.max(0, Math.round(g("random_controls") || 0)),
    bootstrap_iters: Math.max(0, Math.round(g("bootstrap_iters") || 0)),
    research_expense_dollars: Math.max(0, g("research_expense_dollars") || 0),
    feed_filter: f.elements.feed_filter?.value || "any",
  };
}

function readScForm() {
  const f = $("scparams");
  if (!f) return;
  const g = (n) => Number(f.elements[n]?.value);
  scParams = {
    right: f.elements.right?.value || "put",
    entry_spot: g("entry_spot"),
    exit_spot: g("exit_spot"),
    strike: g("strike"),
    entry_days: Math.round(g("entry_days")),
    exit_days: Math.round(g("exit_days")),
    entry_bid: g("entry_bid"),
    entry_ask: g("entry_ask"),
    entry_iv: f.elements.entry_iv?.value.trim() || "",
    iv_shock: g("iv_shock"),
    spread_multiplier: 2.0,
    fees_dollars: 0,
  };
}

function btConfigPayload() {
  readBtForm();
  return {
    cap_cents: Math.round(btParams.cap_dollars * 100),
    starting_cash_cents: Math.round(btParams.starting_cash_dollars * 100),
    hold_sessions: btParams.hold_sessions,
    approval_delay_secs: btParams.approval_delay_secs,
    spread_multiplier: btParams.spread_multiplier,
    fee_cents_per_contract: Math.round(btParams.fee_dollars * 100),
    random_controls: btParams.random_controls,
    bootstrap_iters: btParams.bootstrap_iters,
    research_expense_cents: Math.round(btParams.research_expense_dollars * 100),
    feed_filter: btParams.feed_filter,
  };
}

function backtestView() {
  const r = btReport;
  const inp = (name, label, val, step = "any") =>
    '<label class="field" style="margin:0"><small>' +
    esc(label) +
    '</small><input type="number" step="' +
    step +
    '" name="' +
    name +
    '" value="' +
    esc(val) +
    '"></label>';

  const formCard = card(
    "Replay parameters & controls",
    "Point-in-time frozen decisions, standard 100-share options, and Section 8 validation.",
    pad(
      '<form id="btparams" class="grid5">' +
        inp("cap_dollars", "Cap ($)", btParams.cap_dollars, "50") +
        inp("starting_cash_dollars", "Start cash ($)", btParams.starting_cash_dollars, "50") +
        inp("hold_sessions", "Hold sessions", btParams.hold_sessions, "1") +
        inp("approval_delay_secs", "Delay (sec)", btParams.approval_delay_secs, "1") +
        inp("spread_multiplier", "Spread mult", btParams.spread_multiplier, "0.25") +
        inp("fee_dollars", "Fee / ctr ($)", btParams.fee_dollars, "0.05") +
        inp("random_controls", "Random ctrls", btParams.random_controls, "50") +
        inp("bootstrap_iters", "Bootstrap", btParams.bootstrap_iters, "50") +
        inp("research_expense_dollars", "Data cost ($)", btParams.research_expense_dollars, "1") +
        '<label class="field" style="margin:0"><small>Quote feed</small><select name="feed_filter">' +
        ["any", "indicative", "confirmed", "synthetic"]
          .map(
            (v) =>
              '<option value="' +
              v +
              '"' +
              (btParams.feed_filter === v ? " selected" : "") +
              ">" +
              v +
              "</option>",
          )
          .join("") +
        "</select></label>" +
        "</form>",
    ),
    tag(
      "Variants tried: " + (state.variants_tried || 0),
      (state.variants_tried || 0) > 1 ? "warn" : "neutral",
    ),
  );

  const scenCard = card(
    "Option scenario & IV calculator",
    "CRR 1,200-step American tree with midpoint IV inversion, IV crush, and doubled-spread stress.",
    pad(
      '<form id="scparams" class="grid5">' +
        '<label class="field" style="margin:0"><small>Right</small><select name="right"><option value="put"' +
        (scParams.right === "put" ? " selected" : "") +
        '>put</option><option value="call"' +
        (scParams.right === "call" ? " selected" : "") +
        ">call</option></select></label>" +
        inp("entry_spot", "Entry spot ($)", scParams.entry_spot, "0.01") +
        inp("exit_spot", "Exit spot ($)", scParams.exit_spot, "0.01") +
        inp("strike", "Strike ($)", scParams.strike, "0.5") +
        inp("entry_days", "Entry DTE", scParams.entry_days, "1") +
        inp("exit_days", "Exit DTE", scParams.exit_days, "1") +
        inp("entry_bid", "Bid ($)", scParams.entry_bid, "0.01") +
        inp("entry_ask", "Ask ($)", scParams.entry_ask, "0.01") +
        '<label class="field" style="margin:0"><small>Entry IV (blank=solve)</small><input name="entry_iv" placeholder="auto" value="' +
        esc(scParams.entry_iv) +
        '"></label>' +
        inp("iv_shock", "IV drop", scParams.iv_shock, "0.01") +
        "</form>" +
        (btScenario
          ? '<div class="grid4" style="margin-top:14px">' +
            '<div class="mini-stat"><div class="eyebrow">Solved / Entry IV</div><div class="number">' +
            (btScenario.entry_iv * 100).toFixed(2) +
            '%</div><p>Entry theo ' +
            usd(btScenario.entry_theo) +
            "</p></div>" +
            '<div class="mini-stat"><div class="eyebrow">Exit (IV held)</div><div class="number">' +
            usd(btScenario.exit_iv_held_theo) +
            "</div><p>Base exit bid " +
            usd(btScenario.base_exit_bid) +
            "</p></div>" +
            '<div class="mini-stat"><div class="eyebrow">Exit (IV crush)</div><div class="number">' +
            usd(btScenario.exit_iv_crush_theo) +
            "</div><p>Stress exit bid " +
            usd(btScenario.stress_exit_bid) +
            "</p></div>" +
            '<div class="mini-stat"><div class="eyebrow">Base / Stress Net</div><div class="number">' +
            usd(btScenario.base_net_cents / 100) +
            " / " +
            usd(btScenario.stress_net_cents / 100) +
            "</div><p>Zero-bid " +
            usd(btScenario.zero_bid_net_cents / 100) +
            "</p></div>" +
            "</div>"
          : ""),
    ),
    btn("Price scenario", "bt_price", "", "tiny primary"),
  );

  const runsCard = state.backtest_runs?.length
    ? card(
        "Saved workspace backtest runs",
        "Isolated from Alpaca Paper orders and fills.",
        table(
          ["Run ID", "Dataset", "When", "Capped", "Uncapped", "Chronology", ""],
          state.backtest_runs.map((x) => [
            '<span class="mono">' + esc(x.id) + "</span>",
            wrap(x.dataset_name),
            dt(x.created_at),
            usd(x.capped_net_cents / 100) + " (" + x.capped_trades + ")",
            usd(x.uncapped_net_cents / 100) + " (" + x.uncapped_trades + ")",
            tag(x.chronology_passed ? "PASS" : "FAIL", x.chronology_passed ? "" : "bad"),
            btn("Load", "bt_load", x.id, "tiny"),
          ]),
        ),
      )
    : "";

  const body =
    title(
      "Historical backtest",
      "Point-in-time replay, dual $500-capped vs uncapped ledgers, and Section 8 validation.",
      btn(btBusy ? "Running…" : "Run sample", "bt_sample", "", "primary", btBusy) +
        (demo ? "" : btn("Run workspace", "bt_workspace", "", "", btBusy)) +
        btn("Upload JSON", "bt_upload", "", "", btBusy) +
        btn("Verify chronology", "bt_verify", "", "", btBusy) +
        (r ? btn("Export report", "bt_export") : ""),
    ) + formCard;

  if (!r) {
    return (
      body +
      card(
        "No backtest loaded yet",
        "Simulated fills stay isolated from Alpaca Paper.",
        blank(
          "Run the point-in-time historical engine",
          "Run the built-in 16-session sample dataset (covering versioned filings, withdrawals, ticker renames, corporate actions, and $500 cap vs uncapped contracts) or upload your own BacktestDataset JSON.",
          btn("Run sample backtest", "bt_sample", "", "primary", btBusy),
        ),
      ) +
      scenCard +
      runsCard
    );
  }

  const c = r.capped_ledger;
  const u = r.uncapped_ledger;
  const rc = r.random_controls;
  const chk = r.chronology;
  const activeLedger = btLedger === "uncapped" ? u : c;

  let banners =
    '<div class="alert ' +
    (chk.passed ? "ok" : "error") +
    '"><div><b>Chronology prefix-invariance: ' +
    (chk.passed ? "PASS" : "FAIL") +
    "</b> · Cutoff " +
    dt(chk.cutoff) +
    " · " +
    chk.checked_decisions +
    " decisions, " +
    chk.checked_intents +
    ' intents · SHA-256 <span class="mono">' +
    esc(chk.prefix_hash.slice(0, 16)) +
    "</span></div></div>";
  if (r.warnings?.length) {
    banners +=
      '<div class="alert"><div>' +
      r.warnings.map((w) => "• " + esc(w)).join("<br>") +
      "</div></div>";
  }

  const kpis =
    '<div class="stats glass-rim">' +
    stat(
      "Capped ($" + (r.config.cap_cents / 100).toFixed(0) + ") Net P&L",
      usd(c.net_pnl_cents / 100),
      c.total_return_pct.toFixed(2) + "% · " + c.trade_count + " fills · DD " + usd(c.max_drawdown_cents / 100),
    ) +
    stat(
      "Uncapped Net P&L",
      usd(u.net_pnl_cents / 100),
      u.total_return_pct.toFixed(2) + "% · " + u.trade_count + " fills · DD " + usd(u.max_drawdown_cents / 100),
    ) +
    stat(
      "Random controls (N=" + rc.iterations + ")",
      rc.capped_p_value != null ? "p=" + rc.capped_p_value.toFixed(3) : "—",
      "Capped pct " +
        (rc.capped_percentile != null ? rc.capped_percentile.toFixed(1) + "%" : "—") +
        " · Uncap p=" +
        (rc.uncapped_p_value != null ? rc.uncapped_p_value.toFixed(3) : "—"),
    ) +
    stat(
      "Combined ex-research cost",
      usd(r.combined_capped_net_cents / 100),
      "Uncapped " +
        usd(r.combined_uncapped_net_cents / 100) +
        " · Cost " +
        usd(r.research_expense_cents / 100),
    ) +
    "</div>";

  const ledgerComp = card(
    "Dual ledger & equity curve",
    esc(r.dataset_name) + " · Simulated research only (never enters Alpaca tables)",
    equitySvg(c, u) +
      table(
        ["Metric", esc(c.label), esc(u.label)],
        [
          ["Starting cash", usd(c.starting_cash_cents / 100), usd(u.starting_cash_cents / 100)],
          ["Ending equity", usd(c.ending_equity_cents / 100), usd(u.ending_equity_cents / 100)],
          ["Gross P&L", usd(c.gross_pnl_cents / 100), usd(u.gross_pnl_cents / 100)],
          ["Total fees", usd(c.total_fees_cents / 100), usd(u.total_fees_cents / 100)],
          ["Net P&L", usd(c.net_pnl_cents / 100), usd(u.net_pnl_cents / 100)],
          ["Premium deployed", usd(c.total_premium_deployed_cents / 100), usd(u.total_premium_deployed_cents / 100)],
          ["Premium loss (sum losers)", usd(c.premium_loss_cents / 100), usd(u.premium_loss_cents / 100)],
          [
            "Max drawdown",
            usd(c.max_drawdown_cents / 100) + " (" + c.max_drawdown_pct.toFixed(2) + "%)",
            usd(u.max_drawdown_cents / 100) + " (" + u.max_drawdown_pct.toFixed(2) + "%)",
          ],
          ["Idle cash %", c.idle_cash_pct.toFixed(1) + "%", u.idle_cash_pct.toFixed(1) + "%"],
          [
            "Trades (W / L · Win%)",
            c.trade_count + " (" + c.wins + "/" + c.losses + " · " + c.win_rate.toFixed(0) + "%)",
            u.trade_count + " (" + u.wins + "/" + u.losses + " · " + u.win_rate.toFixed(0) + "%)",
          ],
          [
            "Profit factor",
            c.profit_factor != null ? c.profit_factor.toFixed(2) : "—",
            u.profit_factor != null ? u.profit_factor.toFixed(2) : "—",
          ],
          ["Combined ex-data cost", usd(r.combined_capped_net_cents / 100), usd(r.combined_uncapped_net_cents / 100)],
        ],
      ),
  );

  const funnelBase = Math.max(1, c.funnel.total_observations || 1);
  const fBar = (val) =>
    '<div class="funnel-cell"><div class="funnel-track"><i style="width:' +
    Math.min(100, Math.round((val / funnelBase) * 100)) +
    '%"></i></div><span>' +
    esc(val) +
    "</span></div>";

  const funnelCard = card(
    "Conversion funnel & rejections",
    "Instrument selection precedes affordability; rejections are preserved.",
    table(
      ["Stage / Gate", "Capped", "Uncapped"],
      [
        ["Total observations", fBar(c.funnel.total_observations), u.funnel.total_observations],
        ["Verified + fresh event", fBar(c.funnel.verified_with_event), u.funnel.verified_with_event],
        ["Optionable", fBar(c.funnel.optionable), u.funnel.optionable],
        ["Liquid", fBar(c.funnel.liquid), u.funnel.liquid],
        ["Positive base & stress edge", fBar(c.funnel.positive_edge), u.funnel.positive_edge],
        ["Affordable", fBar(c.funnel.affordable), u.funnel.affordable],
        ["Risk eligible", fBar(c.funnel.risk_eligible), u.funnel.risk_eligible],
        ["Attempted entries", fBar(c.funnel.attempted_entries), u.funnel.attempted_entries],
        ["Filled entries", fBar(c.funnel.filled_entries), u.funnel.filled_entries],
        [
          "Unfilled limits / Missing quotes",
          c.funnel.unfilled_limits + " / " + c.funnel.missing_quotes,
          u.funnel.unfilled_limits + " / " + u.funnel.missing_quotes,
        ],
        [
          "Unfilled exits / Partial fills",
          c.funnel.unfilled_exits + " / " + c.funnel.partial_fills,
          u.funnel.unfilled_exits + " / " + u.funnel.partial_fills,
        ],
        ...Array.from(
          new Set([
            ...Object.keys(c.funnel.rejections_by_reason || {}),
            ...Object.keys(u.funnel.rejections_by_reason || {}),
          ]),
        )
          .sort()
          .map((k) => [
            "Rejected: " + esc(k),
            c.funnel.rejections_by_reason?.[k] || 0,
            u.funnel.rejections_by_reason?.[k] || 0,
          ]),
      ],
    ),
  );

  const bootCard = card(
    "Date-block bootstrap CIs",
    "Block length >= max(3, hold sessions).",
    table(
      ["Metric", "Mean", "2.5%", "Median", "97.5%", "Includes 0?"],
      r.bootstrap.map((b) => [
        "<b>" + esc(b.metric) + "</b>",
        b.mean != null ? b.mean.toFixed(2) : "—",
        b.p02_5 != null ? b.p02_5.toFixed(2) : "—",
        b.p50 != null ? b.p50.toFixed(2) : "—",
        b.p97_5 != null ? b.p97_5.toFixed(2) : "—",
        tag(b.ci95_includes_zero ? "Yes" : "No", b.ci95_includes_zero ? "warn" : ""),
      ]),
    ),
  );

  const concCard = card(
    "Concentration, ex-top-5 & execution stress",
    "Matched controls median: capped " +
      (rc.capped_ctrl_median_cents != null
        ? usd(rc.capped_ctrl_median_cents / 100)
        : "—") +
      ", uncapped " +
      (rc.uncapped_ctrl_median_cents != null
        ? usd(rc.uncapped_ctrl_median_cents / 100)
        : "—"),
    pad(
      kpi(
        "Top-1 / Top-5 issuer share (capped)",
        tag(
          r.concentration_capped.top1_issuer_share_pct.toFixed(1) +
            "% / " +
            r.concentration_capped.top5_issuer_share_pct.toFixed(1) +
            "%",
          "neutral",
        ),
      ) +
        kpi(
          "Top matter share / HHI (capped)",
          tag(
            r.concentration_capped.top_matter_share_pct.toFixed(1) +
              "% / " +
              r.concentration_capped.issuer_hhi.toFixed(2),
            "neutral",
          ),
        ) +
        kpi(
          "Ex-top-5 net P&L (capped / uncapped)",
          tag(
            usd(r.concentration_capped.ex_top5_capped_net_cents / 100) +
              " / " +
              usd(r.concentration_uncapped.ex_top5_uncapped_net_cents / 100),
            "neutral",
          ),
        ),
    ) +
      table(
        ["Stress test", "Delay", "Spread", "Capped net", "Uncapped net", "Fills"],
        r.sensitivity.map((s) => [
          "<b>" + esc(s.label) + "</b>",
          s.delay_secs + "s",
          s.spread_multiplier.toFixed(2) + "x",
          usd(s.capped_net_cents / 100),
          usd(s.uncapped_net_cents / 100),
          s.capped_fills + " / " + s.uncapped_fills,
        ]),
      ),
  );

  const wfCard = card(
    "Walk-forward purged cross-validation",
    esc(r.walk_forward.note),
    r.walk_forward.folds.length
      ? table(
          [
            "Fold",
            "Train",
            "Test",
            "Train/Purged/Embargo",
            "Test Obs",
            "OOS IC",
            "OOS Spread",
            "Capped",
            "Uncapped",
          ],
          [
            ...r.walk_forward.folds.map((f) => [
              f.fold,
              esc(f.train_start) + " → " + esc(f.train_end),
              esc(f.test_start) + " → " + esc(f.test_end),
              f.train_obs + " / " + f.purged_obs + " / " + f.embargoed_obs,
              f.test_obs,
              num(f.test_mean_ic, 3),
              num(f.test_mean_spread_bps, 1),
              usd(f.test_capped_net_cents / 100),
              usd(f.test_uncapped_net_cents / 100),
            ]),
            [
              "<b>Pooled OOS</b>",
              "—",
              "—",
              "—",
              "—",
              num(r.walk_forward.pooled_oos_ic, 3),
              num(r.walk_forward.pooled_oos_spread_bps, 1),
              usd(r.walk_forward.pooled_oos_capped_net_cents / 100),
              usd(r.walk_forward.pooled_oos_uncapped_net_cents / 100),
            ],
          ],
        )
      : blank("Too few dates", r.walk_forward.note),
  );

  const modelCard = card(
    "Model & signal family comparison",
    "Evaluated at identical cutoffs on the frozen universe (equal-weight benchmark: " +
      (rc.equal_weight_universe_bps != null
        ? rc.equal_weight_universe_bps.toFixed(1) + " bp"
        : "—") +
      ").",
    table(
      [
        "Model / Family",
        "Obs",
        "Matched",
        "IC dates",
        "Mean IC",
        "Spread dates",
        "Spread (bp)",
        "Coverage",
      ],
      r.model_comparison.map((m) => [
        "<b>" + esc(m.name) + "</b>",
        m.observations,
        m.matched_outcomes,
        m.ic_dates,
        num(m.mean_ic, 3),
        m.spread_dates,
        num(m.mean_spread_bps, 1),
        m.coverage_pct.toFixed(1) + "%",
      ]),
    ),
  );

  const ledgerSeg =
    '<div class="seg" role="group" aria-label="Ledger view">' +
    '<button type="button" data-a="bt_ledger" data-k="capped" class="' +
    (btLedger === "capped" ? "on" : "") +
    '">Capped</button>' +
    '<button type="button" data-a="bt_ledger" data-k="uncapped" class="' +
    (btLedger === "uncapped" ? "on" : "") +
    '">Uncapped</button>' +
    "</div>";

  const tradesCard = card(
    "Simulated research trades (" + activeLedger.label + ")",
    "Historical simulated fills never enter Alpaca order or fill tables · Tap any row to audit.",
    activeLedger.trades.length
      ? table(
          [
            "#",
            "Contract",
            "Entry",
            "Exit",
            "Entry Ask",
            "Exit Bid",
            "Fees",
            "Net P&L",
            "Status / Reason",
          ],
          activeLedger.trades.map((tr) => ({
            cls: "clickable-row",
            attrs: 'data-a="inspect_trade" data-k="' + esc(tr.seq) + '"',
            cells: [
              tr.seq,
              "<b>" +
                esc(tr.option_symbol) +
                "</b><br><small>" +
                esc(tr.sector) +
                " · " +
                esc(tr.feed) +
                "</small>",
              dt(tr.entry_at),
              tr.exit_at ? dt(tr.exit_at) : "Open MTM",
              usd(tr.entry_ask_cents / 100),
              usd(tr.exit_bid_cents / 100),
              usd(tr.fees_cents / 100),
              num(tr.net_pnl_cents / 100, 2),
              tag(
                tr.status + " · " + tr.exit_reason,
                tr.net_pnl_cents > 0 ? "" : "warn",
              ),
            ],
          })),
        )
      : blank("No simulated fills", "Inspect the conversion funnel rejections above."),
    ledgerSeg,
  );

  return (
    body +
    banners +
    kpis +
    '<div class="half">' +
    ledgerComp +
    funnelCard +
    '</div><div class="half">' +
    bootCard +
    concCard +
    "</div>" +
    wfCard +
    modelCard +
    tradesCard +
    scenCard +
    runsCard
  );
}

function agent() {
  const controls = pad(
    '<p>Runs against local Ollama. Only use public notes. Backtest audit can invoke read-only MCP tools. The agent cannot place trades.</p><label class="field">Optional public evidence<textarea maxlength="3500" rows="5" id="note" placeholder="Paste disclosure excerpts or a question to investigate.">' +
      esc(note) +
      '</textarea></label><div class="actions">' +
      btn("Daily brief", "daily", "", "primary", state.llm_busy) +
      btn("Weekend review", "research", "", "", state.llm_busy) +
      btn("Backtest audit (MCP)", "backtest", "", "", state.llm_busy) +
      btn("Check model", "probe", "", "", state.llm_busy) +
      "</div>",
  );
  const mcpCard = card(
    "MCP read-only research server",
    "Callable by external MCP hosts or the local Ollama backtest audit.",
    pad(
      '<p class="path">DeepGreen --mcp' +
        (demo ? "" : " --data " + esc(state.directory)) +
        "</p><p style='margin:10px 0'>Exposes only read-only tools: run_backtest, verify_backtest_chronology, list_backtest_runs, get_backtest_run, price_option_scenario, get_research_summary.</p>" +
        btn("Inspect MCP schema", "mcp_tools", "", "tiny primary") +
        (mcpTools
          ? '<div style="margin-top:12px">' +
            mcpTools
              .map(
                (t) =>
                  '<div class="rule split"><div><b>' +
                  esc(t.name) +
                  "</b><br><small>" +
                  esc(t.description) +
                  "</small></div>" +
                  btn("Run", "inspect_mcp", t.name, "tiny") +
                  "</div>",
              )
              .join("") +
            "</div>"
          : ""),
    ),
  );
  return (
    title(
      "Local research agent",
      state.llm_busy
        ? "Working locally…"
        : state.config.model + " · 127.0.0.1:11434",
      go(8, "Model settings"),
    ) +
    '<div class="cols">' +
    stack(
      card("Research prompt", "Public-data synthesis & audit", controls) +
        state.briefs
          .map((b) =>
            card(
              b.kind === "daily"
                ? "Daily brief"
                : b.kind === "backtest"
                  ? "Backtest audit (MCP)"
                  : "Weekend review",
              dt(b.at) +
                " · " +
                esc(b.model) +
                (b.mcp_tools?.length ? " · MCP: " + esc(b.mcp_tools.join(", ")) : ""),
              pad(
                '<div class="brief">' +
                  ["summary", "risk", "next_test"]
                    .map(
                      (k, i) =>
                        "<h3>" +
                        ["Summary", "Risk", "Next test"][i] +
                        "</h3><p>" +
                        esc(b.report[k]) +
                        "</p>",
                    )
                    .join("") +
                  "</div>",
              ),
            ),
          )
          .join(""),
    ) +
    stack(mcpCard + logs(4)) +
    "</div>"
  );
}

function settings() {
  const c = state.config;
  const check = (k, v) =>
    '<label class="check"><span>' +
    esc(v) +
    '</span><input type="checkbox" class="switch" name="' +
    k +
    '" ' +
    (c[k] ? "checked" : "") +
    "></label>";
  const field = (k, label, value, hint) =>
    '<label class="field">' +
    esc(label) +
    '<input name="' +
    k +
    '" value="' +
    esc(value) +
    '"><small>' +
    esc(hint) +
    "</small></label>";

  return (
    title(
      "Settings",
      "Preferences are stored locally on this computer.",
      btn("Save settings", "save", "", "primary"),
    ) +
    '<form id="settings" class="half">' +
    stack(
      card(
        "Alpaca Paper",
        "Use a private .env file beside DeepGreen or set the keys in your shell. Restart after edits.",
        pad(
          kpi(
            "Paper keys",
            tag(
              state.paper_keys ? "Available" : "Not set",
              state.paper_keys ? "" : "warn",
            ),
          ) +
            kpi(
              "Submission switch",
              tag(state.writes ? "Paper enabled" : "Read only", "neutral"),
            ) +
            check("alpaca", "Sync paper account every 30 seconds") +
            check("indicative", "Use indicative quotes for paper trials") +
            check(
              "automation",
              "Allow automatic paper entries and three-session exits",
            ) +
            '<p style="margin-top:10px;font-size:12px">Automatic orders also require DG_PAPER_AUTOMATION=1. Use a dedicated paper account and trusted inputs. Check fills and manage missed exits in Alpaca.</p>' +
            '<p style="margin-top:6px;font-size:12px">Use DG_ALPACA_PAPER_KEY and DG_ALPACA_PAPER_SECRET. To submit paper limit orders, also set DG_PAPER_ORDERS=1. The alternate quote feed requires OPRA access.</p>',
        ),
      ) +
        card(
          "Local agent",
          "Ollama local model & scheduled review cadence",
          pad(
            field(
              "model",
              "Ollama model",
              c.model,
              "Use an installed local tag, for example qwen3:4b.",
            ) +
              check("agent", "Schedule daily and weekend briefs") +
              '<p style="margin-top:8px;font-size:12px">Weekdays at 13:00 UTC and Saturdays at 15:00 UTC while the application is running.</p>',
          ),
        ) +
        card(
          "Signal generator & autopilot",
          "Tempus TFT + Kronos-small + Chronos-Bolt-small · Beta Neutralization + MVO",
          pad(
            field(
              "watchlist",
              "Signal watchlist",
              (c.watchlist || []).join(", "),
              'Use "UNIVERSE" for the forecast screen of up to 150 US equities, or list up to 1,500 comma-separated symbols.',
            ) +
              field(
                "signal_interval_mins",
                "Signal run interval (minutes)",
                String(c.signal_interval_mins ?? 60),
                "Autopilot schedule interval (5–1440 minutes).",
              ) +
              field(
                "risk_aversion",
                "MVO risk aversion",
                String(c.risk_aversion ?? 3.0),
                "Mean-variance penalty λ (default 3.0).",
              ) +
              field(
                "max_positions",
                "MVO max positions",
                String(c.max_positions ?? 30),
                "Maximum active target positions (1–100).",
              ) +
              check("autopilot", "Schedule signals independently of evidence review"),
          ),
        ),
    ) +
    stack(
      card(
        "SEC collection",
        "Evidence archive · collection works with automation off",
        pad(
          field(
            "contact",
            "EDGAR user agent",
            c.contact,
            state.sources?.sec
              ? "DG_SEC_USER_AGENT overrides this saved contact."
              : "Include your name and an email address for SEC requests.",
          ) +
            check("follow_watchlist", "Resolve CIKs from the signal watchlist") +
            '<small>Uses every selected forecast symbol, even when the model scheduler is off. See SEC filings for matches and unresolved symbols.</small>' +
            check("edgar", "Monitor SEC submissions") +
            check("archive", "Archive complete filings and make daily backups") +
            check("massive_filings", "Reconcile daily with the Massive EDGAR index") +
            field("history_days", "Filing history in days", String(c.history_days), "1–3650 days. SEC-only history depends on the recent submissions list.") +
            '<details><summary>Optional extra CIKs and issuer overrides</summary>' +
            field("ciks", "Additional CIKs", c.ciks.join(", "), "Optional filing-only additions, separated by commas.") +
            '<label class="field">Reviewed issuer mappings<textarea rows="5" name="issuer_book" placeholder="320193 | AAPL | Technology | Large | common">' +
            esc(c.issuer_book || "") +
            '</textarea><small>One line per security. Enter CIK | ticker | sector | size group | class | aliases | subsidiaries. Only CIK and ticker are required. These rows take priority over automatic matches. Use a stable class across renames.</small></label></details>' +
            check("capture_quotes", "Record IEX prices and option chains for mapped issuers") +
            '<small>Confirm market data retention rights first. Uses your selected option feed and paper credentials. Leave orders and full automation off for collection.</small>',
        ),
      ) +
        card(
          "Data credentials",
          "Local configuration only. Access has not been tested.",
          pad(
            [
              ["Alpaca quotes", state.sources?.alpaca_data],
              ["SEC contact", state.sources?.sec || c.contact.includes("@")],
              ["FRED", state.sources?.fred],
              ["CourtListener", state.sources?.courtlistener],
              ["Massive / Polygon", state.sources?.massive],
              ["Tradier", state.sources?.tradier],
            ]
              .map(([label, set]) =>
                kpi(label, tag(set ? "Set" : "Unset", set ? "" : "neutral")),
              )
              .join("") +
              '<p style="margin-top:10px;font-size:12px">Run DeepGreen --init-env to create a template. Use --check-env to inspect settings and --fetch for one-time downloads. Local Ollama needs no key.</p>',
          ),
        ) +
        card(
          "Workspace",
          "Local SQLite storage & JSON inbox",
          pad(
            '<p class="path">' +
              esc(state.directory) +
              "</p>" +
              check("inbox", "Import JSON from the inbox folder") +
              '<p style="margin-top:8px;font-size:12px">Write a temporary file and rename it to .json once complete. The app moves each batch into processed or rejected.</p>',
          ),
        ),
    ) +
    "</form>"
  );
}

/* ---------- Inspector Sheet Builders ---------- */
function openSignalInspector(key) {
  const o = state?.rankings?.find((x) => x.key === key);
  if (!o) return;
  const r = o.row;
  const q = r.option;
  const fam = ["Legal", "Earnings", "Footnotes", "Insiders", "BDC", "Forecast"];
  const actionable =
    state.config.alpaca && state.writes && state.paper_keys && !demo;

  const sigRows = fam
    .map((label, idx) => {
      const val = r.signals[idx];
      const bar =
        val == null
          ? "—"
          : '<span class="meter"><i class="' +
            (val < 0 ? "down" : "") +
            '" style="left:' +
            Math.min(50, 50 + 50 * val) +
            "%;width:" +
            Math.abs(50 * val) +
            '%"></i></span>' +
            num(val, 3);
      return kpi(label, "<span>" + bar + "</span>");
    })
    .join("");

  const optBlock = q
    ? '<section class="card"><div class="bar split"><h3>Candidate option contract</h3>' +
      tag(q.right.toUpperCase() + " · " + q.feed, "neutral") +
      "</div>" +
      pad(
        kpi("Strike & expiry", "<b>" + usd(q.strike / 100) + " · " + esc(q.expiry) + "</b>") +
          kpi("Bid / Ask (per share)", "<b>" + usd(q.bid / 100) + " / " + usd(q.ask / 100) + "</b>") +
          kpi("Max single-contract outlay", "<b>" + usd(q.ask) + "</b>") +
          kpi("Delta / OI / Size", esc(Number(q.delta).toFixed(2) + " · " + q.oi + " · " + q.size)) +
          kpi("Base / Stress net", num(q.base_net / 100, 2) + " / " + num(q.stress_net / 100, 2)),
      ) +
      "</section>"
    : '<div class="alert info">No option quote attached to this observation.</div>';

  const html =
    '<div class="actions">' +
    tag(o.gate, gateTagClass(o.gate)) +
    tag(r.verified ? "Verified" : "Unverified", r.verified ? "" : "warn") +
    tag("Composite " + (o.score > 0 ? "+" : "") + o.score.toFixed(3), "neutral") +
    "</div>" +
    '<section class="card"><div class="bar"><h3>Evidence &amp; chronology</h3></div>' +
    pad(
      '<p style="color:var(--ink)">' +
        esc(r.evidence) +
        "</p>" +
        '<div style="margin-top:10px">' +
        kpi("Observed at", '<span class="mono">' + esc(dt(r.at)) + "</span>") +
        kpi("Event at", '<span class="mono">' + esc(dt(r.event_at)) + "</span>") +
        "</div>",
    ) +
    "</section>" +
    '<section class="card"><div class="bar"><h3>Signed signal families</h3></div>' +
    pad(sigRows) +
    "</section>" +
    optBlock;

  const foot =
    (!r.verified ? btn("Verify observation", "verify_row", o.key, "secondary") : "") +
    (actionable && q
      ? btn(
          "Check & submit paper order",
          "buy",
          o.key,
          "primary",
          state.paper_busy || state.book.halted,
        )
      : "");

  openSheet({
    eyebrow: "Observation inspector",
    title: r.ticker,
    html,
    footerHtml: foot,
  });
}

function openAlphaInspector(ticker) {
  const la = state?.latest_alpha;
  const a = la?.assets?.find((x) => x.ticker === ticker);
  if (!a) return;
  const d = (la.details || []).find((x) => x.ticker === ticker) || {};
  const fmtR = (v) => (v == null ? "—" : (v * 100).toFixed(2) + "%");
  const html =
    '<div class="actions">' +
    tag(a.sector, "neutral") +
    tag("MVO Weight " + (Number(a.opt_weight) * 100).toFixed(2) + "%", "") +
    "</div>" +
    '<section class="card"><div class="bar"><h3>Model return forecasts</h3></div>' +
    pad(
      kpi("Tempus TFT", "<b>" + esc(fmtR(d.tft_r_hat_h)) + "</b>") +
        kpi("Kronos-small", "<b>" + esc(fmtR(d.kronos_r_hat_h)) + "</b>") +
        kpi("Chronos-Bolt-small", "<b>" + esc(fmtR(d.chronos_r_hat_h)) + "</b>"),
    ) +
    "</section>" +
    '<section class="card"><div class="bar"><h3>Factor neutralization &amp; sizing</h3></div>' +
    pad(
      kpi("Close", usd(a.close)) +
        kpi("Market Beta", num(a.mkt_beta, 3)) +
        kpi("SMB Exposure", num(a.smb_exposure, 3)) +
        kpi("Alpha Pure", num(a.alpha_pure, 4)) +
        kpi("Sigma Idio (daily)", (Number(a.sigma_idio_daily) * 100).toFixed(2) + "%") +
        kpi("Target Dollars", usd(a.target_dollars)) +
        kpi("Option Signal", num(a.option_signal, 3)),
    ) +
    "</section>";
  openSheet({
    eyebrow: "Alpha & factor breakdown",
    title: a.ticker,
    html,
  });
}

function openTradeInspector(seqId) {
  const r = btReport;
  if (!r) return;
  const ledger = btLedger === "uncapped" ? r.uncapped_ledger : r.capped_ledger;
  const tr = ledger?.trades?.find((x) => String(x.seq) === String(seqId));
  if (!tr) return;
  const html =
    '<div class="actions">' +
    tag(ledger.label, "neutral") +
    tag(tr.status, tr.net_pnl_cents > 0 ? "" : "warn") +
    "</div>" +
    '<section class="card"><div class="bar"><h3>Simulated contract execution</h3></div>' +
    pad(
      kpi("Trade #", tr.seq) +
        kpi("Sector / Feed", esc(tr.sector + " · " + tr.feed)) +
        kpi("Entry time", dt(tr.entry_at)) +
        kpi("Exit time", tr.exit_at ? dt(tr.exit_at) : "Open MTM") +
        kpi("Entry ask", usd(tr.entry_ask_cents / 100)) +
        kpi("Exit bid", usd(tr.exit_bid_cents / 100)) +
        kpi("Fees", usd(tr.fees_cents / 100)) +
        kpi("Net P&L", num(tr.net_pnl_cents / 100, 2)) +
        kpi("Exit reason", esc(tr.exit_reason)),
    ) +
    "</section>" +
    '<div class="alert info">Simulated historical trades live exclusively in isolated backtest tables and never touch Alpaca Paper ledgers.</div>';
  openSheet({
    eyebrow: "Simulated trade audit",
    title: tr.option_symbol,
    html,
  });
}

function openMcpInspector(toolName) {
  const t = mcpTools?.find((x) => x.name === toolName);
  if (!t) return;
  const defaults = {
    run_backtest: { source: "sample", config: { cap_cents: 50000, random_controls: 100, bootstrap_iters: 100 } },
    verify_backtest_chronology: { source: "sample" },
    list_backtest_runs: { limit: 10 },
    get_backtest_run: { id: state.backtest_runs?.[0]?.id || "" },
    price_option_scenario: {
      right: "put",
      entry_spot: 10,
      exit_spot: 9.7,
      strike: 10,
      entry_days: 35,
      exit_days: 28,
      entry_bid: 0.46,
      entry_ask: 0.49,
      iv_shock: 0.16,
    },
    get_research_summary: {},
  };
  const html =
    '<p>' +
    esc(t.description) +
    "</p>" +
    '<label class="field">Arguments (JSON)<textarea id="mcp-args-input" rows="6">' +
    esc(JSON.stringify(defaults[t.name] || {}, null, 2)) +
    "</textarea></label>" +
    '<div class="actions">' +
    btn("Run read-only tool", "run_mcp_tool", t.name, "primary") +
    "</div>" +
    '<div id="mcp-output" class="code-box" hidden></div>' +
    '<div><div class="eyebrow" style="margin-bottom:6px">Input schema</div><pre class="code-box">' +
    esc(JSON.stringify(t.inputSchema || {}, null, 2)) +
    "</pre></div>";
  openSheet({
    eyebrow: "MCP read-only tool",
    title: t.name,
    html,
  });
}

/* ---------- Render & Scroll Preservation ---------- */
function computeRenderSig() {
  return JSON.stringify({
    demo,
    tab,
    btBusy,
    btLedger,
    btId: btReport?.id || null,
    btSc: btScenario?.entry_iv || null,
    mcpN: mcpTools?.length || 0,
    signalGate,
    signalQuery,
    state,
  });
}

function captureScrolls() {
  const view = $("view");
  if (!view) return [];
  const list = [];
  view.querySelectorAll(".scroller, .steplist").forEach((el, idx) => {
    list.push({ idx, top: el.scrollTop, left: el.scrollLeft });
  });
  return list;
}

function restoreScrolls(list) {
  const view = $("view");
  if (!view || !list.length) return;
  const targets = view.querySelectorAll(".scroller, .steplist");
  for (const item of list) {
    const el = targets[item.idx];
    if (el) {
      el.scrollTop = item.top;
      el.scrollLeft = item.left;
    }
  }
}

function render(forceDom = false) {
  if (!state) return;
  if (demo && tab === 8) tab = 0;

  $("mode").textContent = demo ? "Sample" : "Alpaca Paper";
  $("mode").className = demo ? "badge demo" : "badge";
  $("mode-desk").classList.toggle("on", !demo);
  $("swap").classList.toggle("on", demo);
  $("swap").textContent = demo ? "Sample active" : "Explore sample";

  ensureTabs();
  const prevTab = lastRenderedTab;
  const tabChanged = prevTab !== -1 && prevTab !== tab;
  syncTabPill(tabChanged || prevTab !== -1);

  const sig = computeRenderSig();
  if (!forceDom && sig === lastRenderSig && !tabChanged) {
    return;
  }
  lastRenderSig = sig;
  lastRenderedTab = tab;

  const scrolls = tabChanged ? [] : captureScrolls();

  let html = demo
    ? '<div class="alert"><div>Fictional data · No account, orders or fills. The sample resets at restart.</div></div>'
    : "";
  if (state.config.autopilot && !demo)
    html +=
      '<div class="alert ok"><div>Autopilot active: running TFT + Kronos + Chronos signals, Beta-Neutral MVO, local Ollama reviews, and Alpaca monitor every ' +
      esc(state.config.signal_interval_mins) +
      " min.</div></div>";
  if (state.signal_busy)
    html +=
      '<div class="alert info"><div>Running end-to-end inference (' +
      esc(
        state.automation_progress?.detail ||
          "Tempus TFT + Kronos-small + Chronos-Bolt-small & Beta-Neutral MVO",
      ) +
      ")…</div></div>";
  if (
    tab === 1 &&
    !demo &&
    (state.signal_busy || state.automation_progress?.phase !== "idle")
  )
    html +=
      '<section class="card glass-rim" style="padding:12px 16px">' +
      automationDetailsHtml() +
      "</section>";
  if (state.automation_enabled && state.config.automation && state.paper_keys)
    html +=
      '<div class="alert"><div>Automatic Alpaca Paper orders enabled. Pausing entries still allows scheduled exits.</div></div>';
  if (state.paper_error)
    html += '<div class="alert error"><div>' + esc(state.paper_error) + "</div></div>";
  if (state.paper && state.at - state.paper.synced > 90)
    html +=
      '<div class="alert"><div>Alpaca snapshot is stale. Verify positions at the broker.</div></div>';
  if (state.book.halted)
    html +=
      '<div class="alert"><div>New entries paused. Existing orders require separate management in Alpaca.</div></div>';

  const content = [
    summary,
    () =>
      title(
        "Signal review",
        "Inspect model forecasts, beta-neutralized alpha, evidence and single-contract cost before any paper order.",
        btn(
          state.signal_busy
            ? "Generating…"
            : "Generate signals (TFT+Kronos+Chronos)",
          "generate_signals",
          "",
          "primary",
          state.signal_busy,
        ) +
          (demo
            ? btn("Advance sample", "tick")
            : btn("Upload study JSON", "sig_upload", "", "secondary", state.signal_busy) +
              btn("Import JSON", "import") +
              btn(
                state.book.halted ? "Resume entries" : "Pause entries",
                state.book.halted ? "resume" : "pause",
              )) +
          btn("Export", "export"),
      ) +
      signals() +
      alphaOptimizationCard() +
      card(
        "Signal inputs",
        "Legal, earnings, footnotes, insiders, BDC and pretrained forecast (beta-neutralized rank)",
        state.rankings.length
          ? table(
              ["Ticker", "Legal", "EPS", "Notes", "Insider", "BDC", "Forecast"],
              state.rankings.map((x) => [
                "<b>" + esc(x.row.ticker) + "</b>",
                ...x.row.signals.map((n) => num(n)),
              ]),
            )
          : blank("No data", "Run Generate signals or import JSON."),
      ),
    broker,
    filings,
    research,
    backtestView,
    agent,
    () =>
      title(
        "Activity",
        "Latest 60 local events. Broker fills appear under Alpaca Paper.",
        btn("Export", "export"),
      ) + logs(),
    settings,
  ];

  const view = $("view");
  view.innerHTML = html + content[tab]();
  restoreScrolls(scrolls);

  if (tabChanged && !prefersReducedMotion() && view.animate) {
    const dir = tab > prevTab ? 1 : -1;
    view.animate(
      [
        { opacity: 0.45, transform: "translate3d(" + dir * 12 + "px, 0, 0)" },
        { opacity: 1, transform: "translate3d(0, 0, 0)" },
      ],
      { duration: 240, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
    );
  }

  if ($("note")) $("note").oninput = (e) => (note = e.target.value);
  if ($("sig-search")) {
    $("sig-search").oninput = (e) => {
      signalQuery = e.target.value;
      lastRenderSig = computeRenderSig();
      updateFilteredSignalsUI();
    };
  }
  if ($("btparams")) {
    $("btparams").addEventListener("input", readBtForm);
    $("btparams").addEventListener("change", readBtForm);
  }
  if ($("scparams")) {
    $("scparams").addEventListener("input", readScForm);
    $("scparams").addEventListener("change", readScForm);
  }
  if (tab === 5 && btReport) {
    wireEquityChart(btReport.capped_ledger, btReport.uncapped_ledger);
  }
  document.querySelectorAll("details.auto-details").forEach((el) => {
    el.ontoggle = () => {
      autoDetailsOpen = el.open;
    };
  });
}

/* ---------- Refresh Loop ---------- */
async function refresh(force = true) {
  let id = ++seq;
  try {
    const v = await request("state");
    if (id !== seq) return;
    state = v;
    $("status").innerHTML = "";
    const editing =
      tab === 8 ||
      tab === 5 ||
      gestureActive ||
      document.activeElement === $("note") ||
      document.activeElement === $("sig-search") ||
      Boolean(document.activeElement?.closest?.("input,select,textarea"));
    if (force || !editing) render(force);
  } catch (e) {
    $("status").innerHTML =
      '<div class="alert error"><div>Disconnected · ' +
      esc(e.message) +
      "</div></div>";
  }
}

/* ---------- Action Dispatcher ---------- */
async function action(a, k, originEl = null) {
  if (a === "queue" || a === "queue_all") return showQueue(a === "queue_all", Number(k));
  if (a === "document") return showDocument(k);
  if (a === "copy_span") {
    const src = $("archived-source");
    if (src.selectionStart === src.selectionEnd) throw Error("Select a passage in the source first.");
    $("review-passage").value = src.value.slice(src.selectionStart, src.selectionEnd);
    return;
  }
  if (a === "review") {
    const form = $("filing-review");
    if (!form.reportValidity()) return;
    const review = Object.fromEntries(new FormData(form));
    review.key = k;
    review.signal = review.signal === "" ? null : Number(review.signal);
    originEl.disabled = true;
    try {
      const result = await request("review", { review });
      closeSheet();
      toast(result.message);
      await refresh(true);
    } finally { originEl.disabled = false; }
    return;
  }
  if (a === "nav") {
    tab = Number(k);
    window.scrollTo({ top: 0, behavior: prefersReducedMotion() ? "auto" : "smooth" });
    render(true);
    return;
  }
  if (a === "swap") {
    if (demo && originEl?.id === "swap") return;
    demo = !demo;
    tab = 0;
    note = "";
    btReport = null;
    closeSheet(0);
    await refresh(true);
    return;
  }
  if (a === "sig_gate") {
    signalGate = k || "all";
    lastRenderSig = computeRenderSig();
    if (!updateFilteredSignalsUI()) render(true);
    return;
  }
  if (a === "sig_reset") {
    signalGate = "all";
    signalQuery = "";
    if ($("sig-search")) $("sig-search").value = "";
    lastRenderSig = computeRenderSig();
    if (!updateFilteredSignalsUI()) render(true);
    return;
  }
  if (a === "inspect_signal") {
    openSignalInspector(k);
    return;
  }
  if (a === "inspect_alpha") {
    openAlphaInspector(k);
    return;
  }
  if (a === "inspect_trade") {
    openTradeInspector(k);
    return;
  }
  if (a === "inspect_mcp") {
    openMcpInspector(k);
    return;
  }
  if (a === "run_mcp_tool") {
    const argsRaw = $("mcp-args-input")?.value || "{}";
    let parsedArgs = {};
    try {
      parsedArgs = JSON.parse(argsRaw);
    } catch (e) {
      throw Error("Invalid JSON arguments: " + e.message);
    }
    const res = await request("mcp_call", { name: k, arguments: parsedArgs });
    const outEl = $("mcp-output");
    if (outEl) {
      outEl.hidden = false;
      outEl.textContent = JSON.stringify(res.result, null, 2);
    }
    toast(res.message);
    return;
  }
  if (a === "import") {
    $("upload").click();
    return;
  }
  if (a === "sig_upload") {
    $("sigupload").click();
    return;
  }
  if (a === "bt_upload") {
    $("btupload").click();
    return;
  }
  if (a === "autopilot_start") {
    const ok = await askConfirm({
      eyebrow: "Autonomous workstation",
      title: "Start full automation?",
      message:
        "DeepGreen will run Tempus TFT + Kronos-small + Chronos-Bolt-small signals, beta neutralization + MVO optimization, local Ollama agent briefs, SEC/market checks, and scheduled Alpaca Paper monitoring.",
      summary: [
        [
          "Schedule interval",
          (state.config.signal_interval_mins || 60) + " min",
        ],
        [
          "Scheduled orders",
          state.automation_enabled && state.writes
            ? "Enabled (DG_PAPER_AUTOMATION=1)"
            : "Monitoring / sync only",
        ],
      ],
      confirmLabel: "Start automation",
      confirmClass: "primary",
      originEl,
    });
    if (!ok) return;
    const res = await request("autopilot_start", {
      auto_trade: Boolean(state.automation_enabled && state.writes),
    });
    toast(res.message);
    await refresh(true);
    return;
  }
  if (a === "autopilot_stop") {
    const res = await request("autopilot_stop");
    toast(res.message);
    await refresh(true);
    return;
  }
  if (a === "bt_toggle") {
    btLedger = btLedger === "capped" ? "uncapped" : "capped";
    render(true);
    return;
  }
  if (a === "bt_ledger") {
    btLedger = k === "uncapped" ? "uncapped" : "capped";
    render(true);
    return;
  }
  if (a === "bt_export" && btReport) {
    const u = URL.createObjectURL(
      new Blob([JSON.stringify(btReport, null, 2)], { type: "application/json" }),
    );
    const el = document.createElement("a");
    el.href = u;
    el.download = "DeepGreen-Backtest-" + btReport.id + ".json";
    el.click();
    setTimeout(() => URL.revokeObjectURL(u), 5000);
    return;
  }
  if (a === "bt_sample" || a === "bt_workspace" || a === "bt_verify") {
    const config = btConfigPayload();
    btBusy = true;
    render(true);
    try {
      const src = a === "bt_workspace" ? "workspace" : "sample";
      if (a === "bt_verify") {
        const res = await request("backtest_verify", { source: src });
        toast(
          res.message + " (SHA " + res.chronology.prefix_hash.slice(0, 12) + ")",
        );
      } else {
        const res = await request("backtest_run", { source: src, config });
        btReport = res.report;
        toast(res.message);
      }
    } finally {
      btBusy = false;
    }
    await refresh(true);
    return;
  }
  if (a === "bt_load") {
    const res = await request("backtest_get", { id: k });
    btReport = res.report;
    toast("Loaded backtest " + k);
    render(true);
    return;
  }
  if (a === "bt_price") {
    readScForm();
    const input = {
      right: scParams.right,
      entry_spot: scParams.entry_spot,
      exit_spot: scParams.exit_spot,
      strike: scParams.strike,
      entry_days: scParams.entry_days,
      exit_days: scParams.exit_days,
      entry_bid: scParams.entry_bid,
      entry_ask: scParams.entry_ask,
      iv_shock: scParams.iv_shock,
      spread_multiplier: 2.0,
      ...(scParams.entry_iv ? { entry_iv: Number(scParams.entry_iv) } : {}),
    };
    const res = await request("price_scenario", { input });
    btScenario = res.scenario;
    toast("Scenario priced");
    render(true);
    return;
  }
  if (a === "mcp_tools") {
    const res = await request("mcp_tools");
    mcpTools = res.tools;
    toast("Loaded " + mcpTools.length + " read-only MCP tools");
    render(true);
    return;
  }
  if (a === "export") {
    const b = await request(a);
    const u = URL.createObjectURL(
      new Blob([JSON.stringify(b, null, 2)], { type: "application/json" }),
    );
    const el = document.createElement("a");
    el.href = u;
    el.download = "DeepGreen-" + (demo ? "sample-" : "") + state.at + ".json";
    el.click();
    setTimeout(() => URL.revokeObjectURL(u), 5000);
    return;
  }
  let payload = { key: k, note };
  if (a === "save") {
    const f = new FormData($("settings"));
    let config = { ...state.config };
    for (const key of [
      "agent",
      "inbox",
      "edgar",
      "alpaca",
      "indicative",
      "automation",
      "autopilot",
      "archive",
      "capture_quotes",
      "follow_watchlist",
      "massive_filings",
    ])
      config[key] = f.has(key);
    config.contact = f.get("contact").trim();
    config.issuer_book = f.get("issuer_book").trim();
    config.history_days = Number(f.get("history_days"));
    config.model = f.get("model").trim();
    config.ciks = f
      .get("ciks")
      .split(/[, ]+/)
      .filter(Boolean)
      .map((x) => x.padStart(10, "0"));
    config.watchlist = (f.get("watchlist") || "")
      .split(/[, \n]+/)
      .map((x) => x.trim().toUpperCase())
      .filter(Boolean);
    config.signal_interval_mins = Math.round(
      Number(f.get("signal_interval_mins") || 60),
    );
    config.risk_aversion = Number(f.get("risk_aversion") || 3.0);
    config.max_positions = Math.round(Number(f.get("max_positions") || 30));
    a = "settings";
    payload = { config };
  }
  if (a === "settings" && payload.config.automation && !state.config.automation) {
    const ok = await askConfirm({
      eyebrow: "Paper order control",
      title: "Allow automatic paper orders?",
      message:
        "Allow automatic paper orders from verified imports when DG_PAPER_ORDERS=1 and DG_PAPER_AUTOMATION=1 are enabled at startup.",
      summary: [["Endpoint", "Alpaca Paper only"]],
      confirmLabel: "Enable automatic orders",
      confirmClass: "warn",
      originEl,
    });
    if (!ok) return;
  }
  if (a === "buy" || a === "sell") {
    const r = state.rankings.find((x) => x.key === k)?.row;
    const q = r?.option;
    const ok = await askConfirm({
      eyebrow: "Alpaca Paper order",
      title: a === "sell" ? "Sell to close 1 contract" : "Buy to open 1 contract",
      message: "Requests a DAY limit order in Alpaca Paper only.",
      summary:
        a === "sell"
          ? [
              ["Symbol", k],
              ["Side", "Sell to close (refreshed bid)"],
              ["Time in force", "DAY limit"],
            ]
          : [
              ["Underlying", r.ticker],
              [
                "Contract",
                q.expiry + " " + usd(q.strike / 100) + " " + q.right.toUpperCase(),
              ],
              ["Max total premium", usd(q.ask)],
              ["Time in force", "DAY limit"],
            ],
      confirmLabel: a === "sell" ? "Submit sell order" : "Submit buy order",
      confirmClass: "primary",
      originEl,
    });
    if (!ok) return;
  }
  const r = await request(a, payload);
  toast(r.message);
  await refresh(true);
  if (a === "verify_row" && sheetOpen) closeSheet();
  if ((a === "buy" || a === "sell") && sheetOpen) closeSheet(0);
}

/* ---------- Event Wiring ---------- */
document.addEventListener("click", (ev) => {
  if (ev.target.closest("a")) return;
  const actBtn = ev.target.closest("button[data-a]");
  if (actBtn) {
    ev.stopPropagation();
    action(actBtn.dataset.a, actBtn.dataset.k, actBtn).catch((e) =>
      toast(e.message, true),
    );
    return;
  }
  const rowEl = ev.target.closest("tr[data-a]");
  if (rowEl) {
    action(rowEl.dataset.a, rowEl.dataset.k, rowEl).catch((e) =>
      toast(e.message, true),
    );
  }
});

$("swap").onclick = () => {
  if (!demo) action("swap", "", $("swap"));
};
$("mode-desk").onclick = () => {
  if (demo) action("swap", "", $("mode-desk"));
};

$("upload").onchange = async (e) => {
  try {
    const file = e.target.files[0];
    if (!file) return;
    if (demo) throw Error("Return to the desk first");
    if (file.size > 4000000) throw Error("File limit is 4 MB");
    const r = await request("import", { batch: JSON.parse(await file.text()) });
    toast(r.message);
    await refresh(true);
  } catch (err) {
    toast(err.message, true);
  } finally {
    e.target.value = "";
  }
};

$("sigupload").onchange = async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  try {
    if (file.size > 16000000) throw Error("Study limit is 16 MB");
    const study = JSON.parse(await file.text());
    toast("Running TFT + Kronos + Chronos & MVO optimization…");
    const res = await request("generate_signals", { study });
    toast(res.message);
    await refresh(true);
  } catch (err) {
    toast(err.message, true);
  } finally {
    e.target.value = "";
  }
};

$("btupload").onchange = async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  btBusy = true;
  render(true);
  try {
    if (file.size > 16000000) throw Error("Dataset limit is 16 MB");
    const parsed = JSON.parse(await file.text());
    const config = btConfigPayload();
    const res = await request("backtest_run", {
      source: "dataset",
      dataset: parsed,
      archive: !demo,
      config,
    });
    btReport = res.report;
    toast(res.message);
    await refresh(true);
  } catch (err) {
    toast(err.message, true);
  } finally {
    btBusy = false;
    e.target.value = "";
    render(true);
  }
};

function clock() {
  $("time").textContent =
    new Date().toLocaleString("en-US", {
      timeZone: "America/New_York",
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    }) + " ET";
}

clock();
setInterval(clock, 1000);
refresh(true);
setInterval(() => {
  autoPollTick = (autoPollTick + 1) % 4;
  const activeRun =
    state?.signal_busy ||
    state?.paper_busy ||
    state?.llm_busy ||
    state?.automation_progress?.active;
  if (activeRun || autoPollTick === 0) refresh(false);
}, 1500);

function issuerCoverage(a) {
  const u = a.universe;
  const header = state.config.follow_watchlist
    ? u
      ? "<p>" + u.resolved + " of " + u.selected + " forecast symbols matched · " +
        esc(u.source) + " directory " + esc(dt(u.directory_at)) +
        " · Screen " + esc(dt(u.selected_at)) + "</p>" +
        (Object.keys(u.filing_only || {}).length
          ? "<p>Filing history only · " + esc(Object.entries(u.filing_only)
              .map(([ticker, cik]) => ticker + " (" + cik + ")").join(", ")) + "</p>" : "") +
        (u.missing.length ? "<p>Missing CIK · " + esc(u.missing.join(", ")) + "</p>" : "") +
        (u.ambiguous.length ? "<p>Multiple CIKs · " + esc(u.ambiguous.join(", ")) + "</p>" : "") +
        (u.overrides.length ? "<p>Manual overrides · " + esc(u.overrides.join(", ")) + "</p>" : "")
      : "<p>Automatic CIK matching runs on the next SEC check.</p>"
    : "";
  return header + (a.issuers.length
    ? "<details><summary>" + a.issuers.length + " unique CIKs · " + a.mapped.length +
      " mapped securities</summary>" +
      (a.mapped.length ? table(["Ticker", "CIK"], a.mapped.map(([ticker, cik]) =>
        [esc(ticker), esc(cik)])) : "") +
      (state.config.ciks.length ? "<p>Additional CIKs · " + esc(state.config.ciks.join(", ")) + "</p>" : "") +
      "</details>"
    : "");
}

function archiveCard() {
  const a = state.archive;
  const last = a.last_capture;
  const sources = a.sources.map(s => [
    esc(s.source), esc(dt(s.attempt)), esc(dt(s.success)),
    s.error ? tag(s.error, "warn") : tag("OK"),
  ]);
  return card("Evidence archive", state.config.archive
    ? "Ten-minute SEC checks · daily backups · review required"
    : "Enable document collection in Settings",
    pad(issuerCoverage(a) + '<div class="actions">' +
      tag(a.filings + " filings") + tag(a.documents + " documents") +
      tag(a.pending + " queued") + tag(a.retrying + " retrying", a.retrying ? "warn" : "") +
      tag(a.reviews + " reviews") + "</div>" +
      "<p>" + a.panels + " frozen sessions · " + a.measurements + " outcomes · " +
      a.waiting + " pending · " + a.gaps + " missing</p>" +
      (a.missed.length ? "<p>Missed sessions · " + esc(a.missed.join(", ")) + "</p>" : "") +
      a.retries.map(r => "<p>" + esc(r.key) + " · " + esc(r.error) + " · Retry " + esc(dt(r.retry)) + "</p>").join("") +
      (last ? "<p>Last IEX sample " + esc(dt(last.at)) + " · " + last.fresh + " of " +
        last.requested + " fresh</p>" : "") +
      '<div class="actions">' + btn("Review queue", "queue", "0", "primary") +
      btn("All documents", "queue_all", "0", "secondary") +
      btn("Back up now", "backup", "", "secondary") + "</div>") +
    (sources.length ? "<details><summary>Source checks · " +
      a.sources.filter(s => s.error).length + " errors</summary>" +
      table(["Source", "Checked", "Last success", "Status"], sources) + "</details>" : ""));
}

async function showQueue(all, offset) {
  const rows = await request("queue", { all, offset });
  const action = all ? "queue_all" : "queue";
  const body = rows.slice(0, 30).map(row => {
    const f = row.filing;
    return card(esc(f.issuer || f.cik), esc(f.type) + " · " + esc(f.filed),
      pad("<p>" + esc(row.key) + "</p><p>First seen " + esc(dt(row.seen)) +
        " · Saved " + esc(dt(row.retrieved)) + "</p>" +
        (row.last ? tag(row.last) : "") + btn("Inspect", "document", row.key, "secondary")));
  }).join("");
  openSheet({
    eyebrow: "Evidence archive",
    title: all ? "All documents" : "Awaiting review",
    html: body || "<p>No matching documents.</p>",
    footerHtml: btn("Previous", action, String(offset - 30), "secondary", !offset) +
      btn("Next", action, String(offset + 30), "secondary", rows.length <= 30),
  });
  $("sheet-body").scrollTop = 0;
}

async function showDocument(key) {
  const d = await request("document", { key });
  const choices = (name, label, values) =>
    '<label class="field">' + label + '<select name="' + name + '" required>' +
    values.map(x => "<option>" + esc(x) + "</option>").join("") + "</select></label>";
  openSheet({
    eyebrow: "Complete SEC submission",
    title: key,
    html: '<a target="_blank" rel="noreferrer" href="' + esc(d.url) + '">View on SEC.gov</a>' +
      '<p class="code-box">SHA-256 ' + esc(d.hash) + "</p>" +
      d.reviews.map(r => "<p>" + esc(dt(r.validated)) + " · " + esc(r.label) +
        " · " + esc(r.status) + " · " + esc(r.note) + "</p>").join("") +
      '<label class="field">Archived source<textarea readonly id="archived-source" rows="12" spellcheck="false"></textarea></label>' +
      (d.symbols.length ? btn("Use selected passage", "copy_span", "", "secondary") +
      '<form id="filing-review"><input type="hidden" name="hash" value="' + esc(d.hash) + '">' +
      '<label class="field">Exact evidence passage<textarea id="review-passage" required name="passage" rows="4"></textarea></label>' +
      choices("ticker", "Security", d.symbols) +
      choices("family", "Family", ["legal", "footnotes", "earnings", "insiders", "bdc"]) +
      choices("label", "Finding", ["ambiguous", "changed", "unchanged", "rejected", "withdrawn"]) +
      '<label class="field">Signed score for a change<input name="signal" type="number" min="-1" max="1" step="any"></label>' +
      '<label class="field">Matter ID<input name="matter" maxlength="100"></label>' +
      '<label class="field">Original key for an amendment or correction<input name="parent" placeholder="CIK/accession"></label>' +
      '<label class="field">Review note<textarea name="note" required rows="3"></textarea></label></form>' +
      '<p>Missing timing evidence, old filings and ambiguous findings are quarantined. A new revision applies only to future decisions.</p>'
      : "<p>Map this CIK to a security in Settings before reviewing it.</p>"),
    footerHtml: d.symbols.length ? btn("Save review", "review", key, "primary") : "",
  });
  $("archived-source").value = d.text;
  $("sheet-body").scrollTop = 0;
}
