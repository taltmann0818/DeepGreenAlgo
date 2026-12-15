"use strict";
const $ = (x) => document.getElementById(x),
  token = document.querySelector("meta[name=session]").content;
let demo = false,
  tab = 0,
  state = null,
  seq = 0,
  note = "",
  toastId;
const titles = [
  "Overview",
  "Signals",
  "Alpaca Paper",
  "Filings",
  "Research",
  "Local agent",
  "Activity",
  "Settings",
];
const esc = (x) =>
  String(x ?? "—").replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );
const usd = (x) =>
  x == null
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
const btn = (s, ac, k = "", cl = "", dis = false) =>
  '<button data-a="' +
  ac +
  '" data-k="' +
  esc(k) +
  '" class="' +
  cl +
  '" ' +
  (dis ? "disabled" : "") +
  ">" +
  esc(s) +
  "</button>";
const go = (i, s) => btn(s, "nav", i, "tiny");
const card = (name, sub, body, action = "") =>
  '<section class="card"><div class="bar split"><div><h2>' +
  esc(name) +
  "</h2>" +
  (sub ? "<p>" + esc(sub) + "</p>" : "") +
  "</div>" +
  action +
  "</div>" +
  body +
  "</section>";
const blank = (a, b, c = "") =>
  '<div class="empty"><h3>' +
  esc(a) +
  "</h3><p>" +
  esc(b) +
  "</p>" +
  c +
  "</div>";
const table = (h, rows) =>
  '<div class="scroller"><table><thead><tr>' +
  h.map((x) => "<th>" + esc(x) + "</th>").join("") +
  "</tr></thead><tbody>" +
  rows
    .map(
      (row) => "<tr>" + row.map((v) => "<td>" + v + "</td>").join("") + "</tr>",
    )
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
const stack = (x) => '<div class="stack">' + x + "</div>",
  pad = (x) => '<div class="pad">' + x + "</div>";
const num = (n, d = 2) =>
  n == null
    ? "—"
    : '<span class="mono ' +
      (n < 0 ? "neg" : "pos") +
      '">' +
      (n > 0 ? "+" : "") +
      n.toFixed(d) +
      "</span>";
const title = (a, b, c) =>
  '<div class="split"><div><h1>' +
  esc(a) +
  "</h1><p>" +
  esc(b) +
  '</p></div><div class="actions">' +
  c +
  "</div></div>";
function toast(x, bad = false) {
  let t = $("toast");
  t.hidden = false;
  t.textContent = x;
  t.className = bad ? "err" : "";
  clearTimeout(toastId);
  toastId = setTimeout(() => (t.hidden = true), 4500);
}
async function request(action, data = {}) {
  let r = await fetch("/api", {
    method: "POST",
    cache: "no-store",
    headers: { "Content-Type": "application/json", "X-DeepGreen": token },
    body: JSON.stringify({ action, demo, ...data }),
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
function signals(short = false) {
  const rows = state.rankings.slice(0, short ? 7 : undefined);
  const actionable =
    state.config.alpaca && state.writes && state.paper_keys && !demo;
  return card(
    short ? "Latest signals" : "Ranked observations",
    short
      ? "One observation per symbol"
      : "The composite is the mean of available signed features. Missing values are excluded.",
    rows.length
      ? table(
          [
            "Symbol",
            "Score",
            ...(short ? [] : ["Evidence", "Observed", "Option ask"]),
            "Screen",
            ...(short || !actionable ? [] : ["Paper only"]),
          ],
          rows.map((o) => {
            const r = o.row,
              q = r.option;
            const m =
              '<span class="meter"><i class="' +
              (o.score < 0 ? "down" : "") +
              '" style="left:' +
              Math.min(50, 50 + 50 * o.score) +
              "%;width:" +
              Math.abs(50 * o.score) +
              '%"></i></span>';
            const ask = q ? esc(q.right) + " " + usd(q.ask / 100) : "—";
            return [
              "<b>" + esc(r.ticker) + "</b>",
              m + num(o.score),
              ...(short ? [] : [wrap(r.evidence), dt(r.at), ask]),
              tag(
                o.gate,
                o.gate === "Paper eligible"
                  ? ""
                  : o.gate === "Study only"
                    ? "neutral"
                    : "warn",
              ),
              ...(short || !actionable
                ? []
                : [
                    q
                      ? btn(
                          "Check & submit",
                          "buy",
                          o.key,
                          "tiny",
                          state.paper_busy || state.book.halted,
                        )
                      : "—",
                  ]),
            ];
          }),
        )
      : blank(
          "No imported signals",
          "Import normalized research rows or explore the separate sample workspace.",
          btn("Explore sample", "swap", "", "primary"),
        ),
    short ? go(1, "View all") : tag(rows.length + " symbols", "neutral"),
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
    n < 60 ? go(6, "See log") : "",
  );
}
function checks() {
  const a = state.paper,
    age = a ? state.at - a.synced : Infinity;
  return card(
    "System checks",
    "",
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
    demo ? "" : go(7, "Configure"),
  );
}
function summary() {
  const p = state.paper,
    a = p?.account;
  let stats = demo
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
      ? '<div class="card focus"><div class="eyebrow">Getting started</div><h2>Connect your Alpaca paper account</h2><p>Use paper keys to pull balances, orders, positions and fills. Run the sample first to inspect the research workflow without credentials.</p><div class="actions">' +
        btn("Open settings", "nav", 7) +
        btn("Explore sample", "swap", "", "secondary") +
        "</div></div>"
      : "";
  return (
    title(
      "Operations overview",
      demo
        ? "A fictional case study for testing the interface."
        : "Daily monitoring and research in one local workspace.",
      demo ? btn("Advance sample", "tick") : syncButton() + go(5, "Run brief"),
    ) +
    '<div class="stats">' +
    stats +
    '</div><div class="cols">' +
    stack(lead + signals(true) + positions()) +
    stack(checks() + logs(3)) +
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
            usd(p.unrealized_pl),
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
              : "Monitor",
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
    syncButton() + go(7, "Settings"),
  );
  if (!p) return ui + checks() + positions();
  ui +=
    '<div class="stats">' +
    stat("Equity", usd(p.account.equity), p.account.status) +
    stat("Cash", usd(p.account.cash), "Paper cash") +
    stat("Buying power", usd(p.account.buying_power), "Broker limit") +
    stat(
      "Market",
      p.clock?.is_open ? "Open" : "Closed",
      p.blocked ? "Orders unresolved" : "No order block",
    ) +
    "</div>";
  if (p.unresolved.length)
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
              esc(o.symbol),
              esc(o.side),
              esc(o.qty),
              usd(o.limit_price),
              esc(o.filled_qty),
              usd(o.filled_avg_price),
              tag(o.status, "neutral"),
              esc(o.client_order_id),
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
              esc(x.symbol),
              esc(x.side),
              esc(x.qty),
              usd(x.price),
              esc(x.order_id),
            ]),
          )
        : blank("No fills", "DeepGreen never assumes an order was filled."),
    )
  );
}
function research() {
  const tests = state.research.tests;
  return (
    title(
      "Weekend research",
      "First verified observation per symbol and UTC date. Three-session outcomes are supplied separately.",
      go(5, "Agent review") + btn("Export results", "export"),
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
      "",
      pad(
        kpi("Total rows", tag(state.research.rows, "neutral")) +
          kpi("Verified study dates", tag(state.research.dates, "neutral")) +
          kpi("Missing outcomes", tag(tests[6].eligible - tests[6].n, "warn")),
      ),
    ) +
    card(
      "Review before promotion",
      "",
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
      "Metadata from EDGAR for your watchlist. Review the original document before drawing conclusions.",
      btn(
        state.sec_busy ? "Checking…" : "Check SEC",
        "sec",
        "",
        "",
        state.sec_busy || !state.config.edgar,
      ) + go(7, "Edit watchlist"),
    ) +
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
            "Enable the SEC monitor and add an issuer CIK to begin collecting records.",
            go(7, "Configure"),
          ),
    ) +
    logs(3)
  );
}
function agent() {
  const controls = pad(
    '<p>Runs against local Ollama. Only use public notes. The agent cannot place trades.</p><label class="field">Optional public evidence<textarea maxlength="3500" rows="5" id="note" placeholder="Paste disclosure excerpts or a question to investigate.">' +
      esc(note) +
      '</textarea></label><div class="actions">' +
      btn("Daily brief", "daily", "", "primary", state.llm_busy) +
      btn("Weekend review", "research", "", "", state.llm_busy) +
      btn("Check model", "probe", "", "", state.llm_busy) +
      "</div>",
  );
  return (
    title(
      "Local research agent",
      state.llm_busy
        ? "Working locally…"
        : state.config.model + " · 127.0.0.1:11434",
      go(7, "Model settings"),
    ) +
    '<div class="cols">' +
    stack(
      card("Research prompt", "", controls) +
        state.briefs
          .map((b) =>
            card(
              b.kind === "daily" ? "Daily brief" : "Weekend review",
              dt(b.at) + " · " + b.model,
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
    stack(logs(4)) +
    "</div>"
  );
}
function settings() {
  const c = state.config;
  const check = (k, v) =>
    '<label class="check"><input type="checkbox" name="' +
    k +
    '" ' +
    (c[k] ? "checked" : "") +
    ">" +
    v +
    "</label>";
  const field = (k, label, value, hint) =>
    '<label class="field">' +
    label +
    '<input name="' +
    k +
    '" value="' +
    esc(value) +
    '"><small>' +
    hint +
    "</small></label>";
  return (
    title(
      "Settings",
      "Preferences are stored on this computer.",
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
            "<p>Automatic orders also require DG_PAPER_AUTOMATION=1. Use a dedicated paper account and trusted inputs. Check fills and manage missed exits in Alpaca.</p>" +
            "<p>Use DG_ALPACA_PAPER_KEY and DG_ALPACA_PAPER_SECRET. To submit paper limit orders, also set DG_PAPER_ORDERS=1. The alternate quote feed requires OPRA access.</p>",
        ),
      ) +
        card(
          "Local agent",
          "",
          pad(
            field(
              "model",
              "Ollama model",
              c.model,
              "Use an installed local tag, for example qwen3:4b.",
            ) +
              check("agent", "Schedule daily and weekend briefs") +
              "<p>Weekdays at 13:00 UTC and Saturdays at 15:00 UTC while the application is running.</p>",
          ),
        ),
    ) +
    stack(
      card(
        "SEC watchlist",
        "Public filing metadata only",
        pad(
          field(
            "contact",
            "EDGAR user agent",
            c.contact,
            state.sources.sec
              ? "DG_SEC_USER_AGENT overrides this saved contact."
              : "Include your name and an email address for SEC requests.",
          ) +
            field(
              "ciks",
              "Issuer CIKs",
              c.ciks.join(", "),
              "Up to 20 identifiers, separated by commas.",
            ) +
            check("edgar", "Check EDGAR every 30 minutes"),
        ),
      ) +
        card(
          "Data credentials",
          "Local configuration only. Access has not been tested.",
          pad(
            [
              ["Alpaca quotes", state.sources.alpaca_data],
              ["SEC contact", state.sources.sec || c.contact.includes("@")],
              ["FRED", state.sources.fred],
              ["CourtListener", state.sources.courtlistener],
              ["Massive / Polygon", state.sources.massive],
              ["Tradier", state.sources.tradier],
            ]
              .map(([label, set]) =>
                kpi(label, tag(set ? "Set" : "Unset", set ? "" : "neutral")),
              )
              .join("") +
              "<p>Run DeepGreen --init-env to create a template. Use --check-env to inspect settings and --fetch for one-time downloads. Local Ollama needs no key.</p>",
          ),
        ) +
        card(
          "Workspace",
          "",
          pad(
            '<p class="path">' +
              esc(state.directory) +
              "</p>" +
              check("inbox", "Import JSON from the inbox folder") +
              "<p>Write a temporary file and rename it to .json once complete. The app moves each batch into processed or rejected.</p>",
          ),
        ),
    ) +
    "</form>"
  );
}
function render() {
  if (demo && tab === 7) {
    tab = 0;
  }
  $("mode").textContent = demo ? "Sample" : "Alpaca Paper";
  $("mode").className = demo ? "badge demo" : "badge";
  $("swap").textContent = demo ? "Return to desk" : "Explore sample";
  $("tabs").innerHTML = titles
    .map((s, i) =>
      demo && i === 7 ? "" : btn(s, "nav", i, tab === i ? "on" : ""),
    )
    .join("");
  let html = demo
    ? '<div class="alert">Fictional data · No account, orders or fills. The sample resets at restart.</div>'
    : "";
  if (state.automation_enabled && state.config.automation && state.paper_keys)
    html +=
      '<div class="alert">Automatic Alpaca Paper orders enabled. Pausing entries still allows scheduled exits.</div>';
  if (state.paper_error)
    html += '<div class="alert error">' + esc(state.paper_error) + "</div>";
  if (state.paper && state.at - state.paper.synced > 90)
    html +=
      '<div class="alert">Alpaca snapshot is stale. Verify positions at the broker.</div>';
  if (state.book.halted)
    html +=
      '<div class="alert">New entries paused. Existing orders require separate management in Alpaca.</div>';
  const content = [
    summary,
    () =>
      title(
        "Signal review",
        "Inspect the evidence and single-contract cost before any paper order.",
        (demo
          ? btn("Advance sample", "tick")
          : btn("Import JSON", "import") +
            btn(
              state.book.halted ? "Resume entries" : "Pause entries",
              state.book.halted ? "resume" : "pause",
            )) + btn("Export", "export"),
      ) +
      signals() +
      card(
        "Signal inputs",
        "Legal, earnings, footnotes, insiders, BDC and pretrained forecast",
        state.rankings.length
          ? table(
              ["Ticker", "Legal", "EPS", "Notes", "Insider", "BDC", "Forecast"],
              state.rankings.map((x) => [
                esc(x.row.ticker),
                ...x.row.signals.map((n) => num(n)),
              ]),
            )
          : blank("No data", "See the included example JSON for input fields."),
      ),
    broker,
    filings,
    research,
    agent,
    () =>
      title(
        "Activity",
        "Latest 60 local events. Broker fills appear under Alpaca Paper.",
        btn("Export", "export"),
      ) + logs(),
    settings,
  ];
  $("view").innerHTML = html + content[tab]();
  if ($("note")) $("note").oninput = (e) => (note = e.target.value);
}
async function refresh(force = true) {
  let id = ++seq;
  try {
    const v = await request("state");
    if (id !== seq) return;
    state = v;
    $("status").innerHTML = "";
    if (force || !(tab === 7 || document.activeElement === $("note"))) render();
  } catch (e) {
    $("status").innerHTML =
      '<div class="alert error">Disconnected · ' + esc(e.message) + "</div>";
  }
}
async function action(a, k) {
  if (a === "nav") {
    tab = Number(k);
    window.scrollTo(0, 0);
    render();
    return;
  }
  if (a === "swap") {
    demo = !demo;
    tab = 0;
    note = "";
    await refresh();
    return;
  }
  if (a === "import") {
    $("upload").click();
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
    ])
      config[key] = f.has(key);
    config.contact = f.get("contact").trim();
    config.model = f.get("model").trim();
    config.ciks = f
      .get("ciks")
      .split(/[, ]+/)
      .filter(Boolean)
      .map((x) => x.padStart(10, "0"));
    a = "settings";
    payload = { config };
  }
  if (
    a === "settings" &&
    payload.config.automation &&
    !state.config.automation &&
    !confirm(
      "Allow automatic paper orders from verified imports when both startup switches are enabled?",
    )
  )
    return;
  if (a === "buy" || a === "sell") {
    let r = state.rankings.find((x) => x.key === k)?.row,
      q = r?.option;
    let label =
      a === "sell"
        ? "Sell to close one " + k + " at the refreshed bid"
        : "Buy to open one " +
          r.ticker +
          " " +
          q.expiry +
          " " +
          usd(q.strike / 100) +
          " " +
          q.right +
          " at no more than " +
          usd(q.ask) +
          " total premium";
    if (!confirm(label + " in Alpaca Paper? This requests a DAY limit order."))
      return;
  }
  const r = await request(a, payload);
  toast(r.message);
  await refresh();
}
document.addEventListener("click", (ev) => {
  const b = ev.target.closest("[data-a]");
  if (b) action(b.dataset.a, b.dataset.k).catch((e) => toast(e.message, true));
});
$("swap").onclick = () => action("swap");
$("upload").onchange = async (e) => {
  try {
    let file = e.target.files[0];
    if (!file) return;
    if (demo) throw Error("Return to the desk first");
    if (file.size > 4000000) throw Error("File limit is 4 MB");
    let r = await request("import", { batch: JSON.parse(await file.text()) });
    toast(r.message);
    await refresh();
  } catch (e) {
    toast(e.message, true);
  } finally {
    e.target.value = "";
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
refresh();
setInterval(() => refresh(false), 6000);
