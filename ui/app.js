"use strict";
const $ = (x) => document.getElementById(x),
  token = document.querySelector("meta[name=session]").content;
let demo = false,
  tab = 0,
  state = null,
  seq = 0,
  note = "",
  btReport = null,
  btLedger = "capped",
  btBusy = false,
  btScenario = null,
  mcpTools = null,
  btParams = {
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
  },
  scParams = {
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
  },
  toastId;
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
    n < 60 ? go(7, "See log") : "",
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
    demo ? "" : go(8, "Configure"),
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
        btn("Open settings", "nav", 8) +
        btn("Explore sample", "swap", "", "secondary") +
        "</div></div>"
      : "";
  return (
    title(
      "Operations overview",
      demo
        ? "A fictional case study for testing the interface."
        : "Daily monitoring and research in one local workspace.",
      demo ? btn("Advance sample", "tick") : syncButton() + go(6, "Run brief"),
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
    syncButton() + go(8, "Settings"),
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
      go(5, "Open backtest") + go(6, "Agent review") + btn("Export results", "export"),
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
      ) + go(8, "Edit watchlist"),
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
            go(8, "Configure"),
          ),
    ) +
    logs(3)
  );
}
function equitySvg(capped, uncapped) {
  const cPts = capped?.equity_curve || [],
    uPts = uncapped?.equity_curve || [];
  if (cPts.length < 2 && uPts.length < 2) return "";
  const norm = (pts, start) => pts.map((p) => ({ at: p.at, ret: ((p.equity_cents - start) / Math.max(1, start)) * 100 }));
  const cs = norm(cPts, capped.starting_cash_cents),
    us = norm(uPts, uncapped.starting_cash_cents);
  const all = [...cs, ...us];
  const minT = Math.min(...all.map((p) => p.at)),
    maxT = Math.max(...all.map((p) => p.at));
  const minR = Math.min(0, ...all.map((p) => p.ret)),
    maxR = Math.max(0.5, ...all.map((p) => p.ret));
  const W = 760,
    H = 140,
    P = 14;
  const x = (t) => P + ((t - minT) / Math.max(1, maxT - minT)) * (W - 2 * P);
  const y = (r) => H - P - ((r - minR) / Math.max(0.01, maxR - minR)) * (H - 2 * P);
  const path = (arr) =>
    arr.map((p, i) => (i ? "L" : "M") + x(p.at).toFixed(1) + "," + y(p.ret).toFixed(1)).join(" ");
  const y0 = y(0).toFixed(1);
  return (
    '<div class="chartbox"><div class="split" style="margin-bottom:6px"><small>Cumulative return % over simulated sessions</small><small><span class="pos">■ Capped ($' +
    (capped.starting_cash_cents / 100).toFixed(0) +
    ')</span> &nbsp; <span style="color:#1b4d89">■ Uncapped</span></small></div><svg viewBox="0 0 ' +
    W +
    " " +
    H +
    '" preserveAspectRatio="none"><line x1="' +
    P +
    '" y1="' +
    y0 +
    '" x2="' +
    (W - P) +
    '" y2="' +
    y0 +
    '" stroke="#d7e0d8" stroke-dasharray="4 4"/>' +
    (us.length > 1 ? '<path d="' + path(us) + '" fill="none" stroke="#1b4d89" stroke-width="2"/>' : "") +
    (cs.length > 1 ? '<path d="' + path(cs) + '" fill="none" stroke="#06624d" stroke-width="2.4"/>' : "") +
    "</svg></div>"
  );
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
            stat("Solved / Entry IV", (btScenario.entry_iv * 100).toFixed(2) + "%", "Entry theo " + usd(btScenario.entry_theo)) +
            stat("Exit (IV held)", usd(btScenario.exit_iv_held_theo), "Base exit bid " + usd(btScenario.base_exit_bid)) +
            stat("Exit (IV crush)", usd(btScenario.exit_iv_crush_theo), "Stress exit bid " + usd(btScenario.stress_exit_bid)) +
            stat("Base / Stress Net", usd(btScenario.base_net_cents / 100) + " / " + usd(btScenario.stress_net_cents / 100), "Zero-bid " + usd(btScenario.zero_bid_net_cents / 100)) +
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

  let body =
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

  const c = r.capped_ledger,
    u = r.uncapped_ledger,
    rc = r.random_controls,
    chk = r.chronology,
    activeLedger = btLedger === "uncapped" ? u : c;

  let banners =
    '<div class="alert ' +
    (chk.passed ? "" : "error") +
    '"><b>Chronology prefix-invariance: ' +
    (chk.passed ? "PASS" : "FAIL") +
    "</b> · Cutoff " +
    dt(chk.cutoff) +
    " · " +
    chk.checked_decisions +
    " decisions, " +
    chk.checked_intents +
    ' intents · SHA-256 <span class="mono">' +
    esc(chk.prefix_hash.slice(0, 16)) +
    "</span></div>";
  if (r.warnings?.length) {
    banners +=
      '<div class="alert">' +
      r.warnings.map((w) => "• " + esc(w)).join("<br>") +
      "</div>";
  }

  const kpis =
    '<div class="stats">' +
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
      "Capped pct " + (rc.capped_percentile != null ? rc.capped_percentile.toFixed(1) + "%" : "—") + " · Uncap p=" + (rc.uncapped_p_value != null ? rc.uncapped_p_value.toFixed(3) : "—"),
    ) +
    stat(
      "Combined ex-research cost",
      usd(r.combined_capped_net_cents / 100),
      "Uncapped " + usd(r.combined_uncapped_net_cents / 100) + " · Cost " + usd(r.research_expense_cents / 100),
    ) +
    "</div>";

  const ledgerComp = card(
    "Dual ledger & equity curve",
    r.dataset_name + " · Simulated research only (never enters Alpaca tables)",
    equitySvg(c, u) +
      table(
        ["Metric", c.label, u.label],
        [
          ["Starting cash", usd(c.starting_cash_cents / 100), usd(u.starting_cash_cents / 100)],
          ["Ending equity", usd(c.ending_equity_cents / 100), usd(u.ending_equity_cents / 100)],
          ["Gross P&L", usd(c.gross_pnl_cents / 100), usd(u.gross_pnl_cents / 100)],
          ["Total fees", usd(c.total_fees_cents / 100), usd(u.total_fees_cents / 100)],
          ["Net P&L", usd(c.net_pnl_cents / 100), usd(u.net_pnl_cents / 100)],
          ["Premium deployed", usd(c.total_premium_deployed_cents / 100), usd(u.total_premium_deployed_cents / 100)],
          ["Premium loss (sum losers)", usd(c.premium_loss_cents / 100), usd(u.premium_loss_cents / 100)],
          ["Max drawdown", usd(c.max_drawdown_cents / 100) + " (" + c.max_drawdown_pct.toFixed(2) + "%)", usd(u.max_drawdown_cents / 100) + " (" + u.max_drawdown_pct.toFixed(2) + "%)"],
          ["Idle cash %", c.idle_cash_pct.toFixed(1) + "%", u.idle_cash_pct.toFixed(1) + "%"],
          ["Trades (W / L · Win%)", c.trade_count + " (" + c.wins + "/" + c.losses + " · " + c.win_rate.toFixed(0) + "%)", u.trade_count + " (" + u.wins + "/" + u.losses + " · " + u.win_rate.toFixed(0) + "%)"],
          ["Profit factor", c.profit_factor != null ? c.profit_factor.toFixed(2) : "—", u.profit_factor != null ? u.profit_factor.toFixed(2) : "—"],
          ["Combined ex-data cost", usd(r.combined_capped_net_cents / 100), usd(r.combined_uncapped_net_cents / 100)],
        ],
      ),
  );

  const funnelCard = card(
    "Conversion funnel & rejections",
    "Instrument selection precedes affordability; rejections are preserved.",
    table(
      ["Stage / Gate", "Capped", "Uncapped"],
      [
        ["Total observations", c.funnel.total_observations, u.funnel.total_observations],
        ["Verified + fresh event", c.funnel.verified_with_event, u.funnel.verified_with_event],
        ["Optionable", c.funnel.optionable, u.funnel.optionable],
        ["Liquid", c.funnel.liquid, u.funnel.liquid],
        ["Positive base & stress edge", c.funnel.positive_edge, u.funnel.positive_edge],
        ["Affordable", c.funnel.affordable, u.funnel.affordable],
        ["Risk eligible", c.funnel.risk_eligible, u.funnel.risk_eligible],
        ["Attempted entries", c.funnel.attempted_entries, u.funnel.attempted_entries],
        ["Filled entries", c.funnel.filled_entries, u.funnel.filled_entries],
        ["Unfilled limits / Missing quotes", c.funnel.unfilled_limits + " / " + c.funnel.missing_quotes, u.funnel.unfilled_limits + " / " + u.funnel.missing_quotes],
        ["Unfilled exits / Partial fills", c.funnel.unfilled_exits + " / " + c.funnel.partial_fills, u.funnel.unfilled_exits + " / " + u.funnel.partial_fills],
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
      (rc.capped_ctrl_median_cents != null ? usd(rc.capped_ctrl_median_cents / 100) : "—") +
      ", uncapped " +
      (rc.uncapped_ctrl_median_cents != null ? usd(rc.uncapped_ctrl_median_cents / 100) : "—"),
    pad(
      kpi("Top-1 / Top-5 issuer share (capped)", tag(r.concentration_capped.top1_issuer_share_pct.toFixed(1) + "% / " + r.concentration_capped.top5_issuer_share_pct.toFixed(1) + "%", "neutral")) +
        kpi("Top matter share / HHI (capped)", tag(r.concentration_capped.top_matter_share_pct.toFixed(1) + "% / " + r.concentration_capped.issuer_hhi.toFixed(2), "neutral")) +
        kpi("Ex-top-5 net P&L (capped / uncapped)", tag(usd(r.concentration_capped.ex_top5_capped_net_cents / 100) + " / " + usd(r.concentration_uncapped.ex_top5_uncapped_net_cents / 100), "neutral")),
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
    r.walk_forward.note,
    r.walk_forward.folds.length
      ? table(
          ["Fold", "Train", "Test", "Train/Purged/Embargo", "Test Obs", "OOS IC", "OOS Spread", "Capped", "Uncapped"],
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
      (rc.equal_weight_universe_bps != null ? rc.equal_weight_universe_bps.toFixed(1) + " bp" : "—") +
      ").",
    table(
      ["Model / Family", "Obs", "Matched", "IC dates", "Mean IC", "Spread dates", "Spread (bp)", "Coverage"],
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

  const tradesCard = card(
    "Simulated research trades (" + activeLedger.label + ")",
    "Historical simulated fills never enter Alpaca order or fill tables.",
    activeLedger.trades.length
      ? table(
          ["#", "Contract", "Entry", "Exit", "Entry Ask", "Exit Bid", "Fees", "Net P&L", "Status / Reason"],
          activeLedger.trades.map((tr) => [
            tr.seq,
            "<b>" + esc(tr.option_symbol) + "</b><br><small>" + esc(tr.sector) + " · " + esc(tr.feed) + "</small>",
            dt(tr.entry_at),
            tr.exit_at ? dt(tr.exit_at) : "Open MTM",
            usd(tr.entry_ask_cents / 100),
            usd(tr.exit_bid_cents / 100),
            usd(tr.fees_cents / 100),
            num(tr.net_pnl_cents / 100, 2),
            tag(tr.status + " · " + tr.exit_reason, tr.net_pnl_cents > 0 ? "" : "warn"),
          ]),
        )
      : blank("No simulated fills", "Inspect the conversion funnel rejections above."),
    btn(btLedger === "capped" ? "Show uncapped trades" : "Show capped trades", "bt_toggle", "", "tiny"),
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
        btn("Inspect MCP schema", "mcp_tools", "", "tiny") +
        (mcpTools
          ? '<div style="margin-top:12px">' +
            mcpTools
              .map(
                (t) =>
                  '<div class="rule"><b>' +
                  esc(t.name) +
                  "</b><br><small>" +
                  esc(t.description) +
                  "</small></div>",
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
      card("Research prompt", "", controls) +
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
                b.model +
                (b.mcp_tools?.length ? " · MCP: " + b.mcp_tools.join(", ") : ""),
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
  if (demo && tab === 8) {
    tab = 0;
  }
  $("mode").textContent = demo ? "Sample" : "Alpaca Paper";
  $("mode").className = demo ? "badge demo" : "badge";
  $("swap").textContent = demo ? "Return to desk" : "Explore sample";
  $("tabs").innerHTML = titles
    .map((s, i) =>
      demo && i === 8 ? "" : btn(s, "nav", i, tab === i ? "on" : ""),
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
    const editing =
      tab === 8 ||
      tab === 5 ||
      document.activeElement === $("note") ||
      Boolean(document.activeElement?.closest?.("input,select,textarea"));
    if (force || !editing) render();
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
    btReport = null;
    await refresh();
    return;
  }
  if (a === "import") {
    $("upload").click();
    return;
  }
  if (a === "bt_upload") {
    $("btupload").click();
    return;
  }
  if (a === "bt_toggle") {
    btLedger = btLedger === "capped" ? "uncapped" : "capped";
    render();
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
    render();
    try {
      const src = a === "bt_workspace" ? "workspace" : "sample";
      if (a === "bt_verify") {
        const res = await request("backtest_verify", { source: src });
        toast(res.message + " (SHA " + res.chronology.prefix_hash.slice(0, 12) + ")");
      } else {
        const res = await request("backtest_run", { source: src, config });
        btReport = res.report;
        toast(res.message);
      }
    } finally {
      btBusy = false;
    }
    await refresh();
    return;
  }
  if (a === "bt_load") {
    const res = await request("backtest_get", { id: k });
    btReport = res.report;
    toast("Loaded backtest " + k);
    render();
    return;
  }
  if (a === "bt_price") {
    const f = $("scparams");
    if (f) {
      const g = (n) => Number(f.elements[n]?.value);
      scParams = {
        right: f.elements.right.value,
        entry_spot: g("entry_spot"),
        exit_spot: g("exit_spot"),
        strike: g("strike"),
        entry_days: Math.round(g("entry_days")),
        exit_days: Math.round(g("exit_days")),
        entry_bid: g("entry_bid"),
        entry_ask: g("entry_ask"),
        entry_iv: f.elements.entry_iv.value.trim(),
        iv_shock: g("iv_shock"),
        spread_multiplier: 2.0,
        fees_dollars: 0,
      };
    }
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
    render();
    return;
  }
  if (a === "mcp_tools") {
    const res = await request("mcp_tools");
    mcpTools = res.tools;
    toast("Loaded " + mcpTools.length + " read-only MCP tools");
    render();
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
$("btupload").onchange = async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  btBusy = true;
  render();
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
    await refresh();
  } catch (err) {
    toast(err.message, true);
  } finally {
    btBusy = false;
    e.target.value = "";
    render();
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
