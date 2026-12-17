//! View builders for all DeepGreen native Iced screens, inspector sheets, modals, and toasts.

use crate::backtest::BacktestReport;
use crate::calendar::et_offset_secs;
use crate::desktop::{
    BtLedgerChoice, ConfirmState, DesktopApp, InspectorKind, Message, SignalGateFilter,
};
use crate::desktop::glass::{
    self, AlertTone, BtnKind, EquityCurveChart, EquitySample, FONT_BOLD, FONT_MONO,
    FONT_MONO_BOLD, FONT_REGULAR, FONT_SEMIBOLD, GlassPalette, TagTone, alert_box, badge_pill,
    bipolar_meter, brand_mark_box, capsule_btn, card_style, focus_card_style, glass_button_style,
    glass_editor_style, glass_input_style, glass_menu_style, glass_pick_list_style,
    glass_scrollable_style, glass_toggler_style, link_button_style, padded_card, progress_track,
    row_button_style, seg_button_style, sheet_style, tag_pill, toast_style, well_style,
};
use chrono::DateTime;
use iced::border::Radius;
use iced::widget::{
    button, canvas, column, container, mouse_area, pick_list, row, scrollable, space, text,
    text_editor, text_input, toggler,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Shadow};
use serde_json::Value;
use std::collections::BTreeSet;

pub const TAB_TITLES: [&str; 9] = [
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

/* ---------- Formatting Helpers ---------- */

pub fn fmt_usd_opt(v: Option<f64>) -> String {
    match v {
        Some(n) if n.is_finite() => fmt_usd(n),
        _ => "—".into(),
    }
}

pub fn fmt_usd(n: f64) -> String {
    if !n.is_finite() {
        return "—".into();
    }
    let neg = n < 0.0;
    let abs = n.abs();
    let cents = (abs * 100.0).round() as u64;
    let whole = cents / 100;
    let frac = cents % 100;
    let whole_str = format_commas(whole);
    if neg {
        format!("-${whole_str}.{frac:02}")
    } else {
        format!("${whole_str}.{frac:02}")
    }
}

pub fn fmt_cents(cents: i64) -> String {
    fmt_usd(cents as f64 / 100.0)
}

fn format_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn fmt_signed(n: Option<f64>, decimals: usize) -> String {
    match n {
        Some(v) if v.is_finite() => {
            if v > 0.0 {
                format!("+{v:.decimals$}")
            } else {
                format!("{v:.decimals$}")
            }
        }
        _ => "—".into(),
    }
}

pub fn fmt_dt(ts: i64) -> String {
    if ts <= 0 {
        return "—".into();
    }
    let offset = et_offset_secs(ts);
    let Some(dt) = DateTime::from_timestamp(ts + offset, 0) else {
        return "—".into();
    };
    dt.format("%b %d, %H:%M ET").to_string()
}

pub fn fmt_et_clock(ts: i64) -> String {
    let offset = et_offset_secs(ts);
    let Some(dt) = DateTime::from_timestamp(ts + offset, 0) else {
        return "--:--:-- ET".into();
    };
    dt.format("%a %I:%M:%S %p ET").to_string()
}

fn val_f64(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok())
}

fn val_str(v: &Value) -> String {
    v.as_str()
        .map(ToString::to_string)
        .unwrap_or_else(|| "—".into())
}

fn gate_tone(gate: &str) -> TagTone {
    match gate {
        "Paper eligible" => TagTone::Pos,
        "Study only" => TagTone::Neutral,
        "Risk pause" | "Cost limit" => TagTone::Bad,
        _ => TagTone::Warn,
    }
}

/* ---------- Top Chrome Header & Navigation Rail ---------- */

pub fn topbar<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let brand = row![
        brand_mark_box(38.0),
        column![
            text("DeepGreen").size(18).font(FONT_BOLD).color(p.ink),
            text("Research & paper desk")
                .size(11.5)
                .color(p.muted),
        ]
        .spacing(1),
        space().width(6),
        badge_pill(p, if app.demo { "SAMPLE" } else { "ALPACA PAPER" }, app.demo),
    ]
    .align_y(Alignment::Center)
    .spacing(10);

    let clock_pill = container(
        row![
            container(space().width(6).height(6)).style(move |_| container::Style {
                background: Some(Background::Color(p.pos)),
                border: Border {
                    color: p.pos_bg,
                    width: 2.0,
                    radius: Radius::new(999.0),
                },
                ..container::Style::default()
            }),
            text(&app.clock_text)
                .size(12)
                .font(FONT_MONO)
                .color(p.ink_2),
        ]
        .align_y(Alignment::Center)
        .spacing(7),
    )
    .padding([6, 12])
    .style(well_style(p, 999.0));

    let theme_seg = container(
        row![
            seg_chip(p, "Auto", app.appearance == glass::AppearanceMode::Auto, Message::SetAppearance(glass::AppearanceMode::Auto)),
            seg_chip(p, "Light", app.appearance == glass::AppearanceMode::Light, Message::SetAppearance(glass::AppearanceMode::Light)),
            seg_chip(p, "Dark", app.appearance == glass::AppearanceMode::Dark, Message::SetAppearance(glass::AppearanceMode::Dark)),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(well_style(p, 999.0));

    let mode_seg = container(
        row![
            seg_chip(
                p,
                "Paper",
                !app.demo,
                Message::SetDemoMode(false),
            ),
            seg_chip(
                p,
                if app.demo { "Sample active" } else { "Explore sample" },
                app.demo,
                Message::SetDemoMode(true),
            ),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(well_style(p, 999.0));

    let top_row = row![
        brand,
        space::horizontal(),
        row![clock_pill, theme_seg, mode_seg]
            .align_y(Alignment::Center)
            .spacing(8),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let items: Vec<glass::GlassTabItem> = TAB_TITLES
        .iter()
        .enumerate()
        .filter(|(i, _)| !(app.demo && *i == 8))
        .map(|(i, label)| glass::GlassTabItem {
            index: i,
            label,
            icon: match i {
                0 => glass::TabIconKind::Overview,
                1 => glass::TabIconKind::Signals,
                2 => glass::TabIconKind::Paper,
                3 => glass::TabIconKind::Filings,
                4 => glass::TabIconKind::Research,
                5 => glass::TabIconKind::Backtest,
                6 => glass::TabIconKind::Agent,
                7 => glass::TabIconKind::Activity,
                _ => glass::TabIconKind::Settings,
            },
        })
        .collect();

    let nav = scrollable(glass::GlassTabBar::new(items, app.tab, p, Message::SelectTab))
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(0),
        ))
        .style(glass_scrollable_style(p));

    container(
        column![top_row, nav]
            .spacing(10)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([12, 16])
    .style(chrome_style_export(p))
    .into()
}

fn chrome_style_export(p: GlassPalette) -> impl Fn(&iced::Theme) -> container::Style {
    glass::chrome_style(p)
}

fn seg_chip<'a>(
    p: GlassPalette,
    label: &'a str,
    active: bool,
    msg: Message,
) -> Element<'a, Message> {
    button(
        text(label)
            .size(12)
            .font(if active { FONT_SEMIBOLD } else { FONT_REGULAR }),
    )
    .padding([5, 11])
    .on_press(msg)
    .style(seg_button_style(p, active))
    .into()
}

/* ---------- Shared Layout Building Blocks ---------- */

fn page_head<'a>(
    p: GlassPalette,
    heading: &'a str,
    subtitle: String,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut act_row = row![].spacing(8).align_y(Alignment::Center);
    for a in actions {
        act_row = act_row.push(a);
    }
    row![
        column![
            text(heading).size(26).font(FONT_BOLD).color(p.ink),
            text(subtitle).size(13.5).color(p.muted),
        ]
        .spacing(4)
        .width(Length::Fill),
        act_row,
    ]
    .align_y(Alignment::End)
    .spacing(16)
    .width(Length::Fill)
    .into()
}

fn stat_strip<'a>(
    p: GlassPalette,
    cells: Vec<(&'a str, String, String)>,
) -> Element<'a, Message> {
    let mut r = row![].width(Length::Fill);
    let len = cells.len();
    for (idx, (eyebrow, value, sub)) in cells.into_iter().enumerate() {
        let cell = container(
            column![
                text(eyebrow.to_ascii_uppercase())
                    .size(11)
                    .font(FONT_BOLD)
                    .color(p.muted),
                text(value).size(23).font(FONT_BOLD).color(p.ink),
                text(sub).size(12).color(p.muted),
            ]
            .spacing(3),
        )
        .padding([16, 20])
        .width(Length::FillPortion(1));
        r = r.push(cell);
        if idx + 1 < len {
            r = r.push(
                container(space().width(1).height(64))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(p.hairline)),
                        ..container::Style::default()
                    }),
            );
        }
    }
    container(r).width(Length::Fill).style(card_style(p)).into()
}

fn mini_stat_box<'a>(
    p: GlassPalette,
    eyebrow: &'a str,
    value: String,
    sub: String,
) -> Element<'a, Message> {
    container(
        column![
            text(eyebrow.to_ascii_uppercase())
                .size(11)
                .font(FONT_BOLD)
                .color(p.muted),
            text(value).size(20).font(FONT_BOLD).color(p.ink),
            text(sub).size(12).color(p.muted),
        ]
        .spacing(3),
    )
    .padding([13, 15])
    .width(Length::FillPortion(1))
    .style(well_style(p, 16.0))
    .into()
}

fn kpi_row<'a>(
    p: GlassPalette,
    label: impl Into<String>,
    right: Element<'a, Message>,
) -> Element<'a, Message> {
    row![
        text(label.into()).size(13).color(p.ink_2).width(Length::Fill),
        right,
    ]
    .align_y(Alignment::Center)
    .spacing(10)
    .width(Length::Fill)
    .into()
}

fn rule_divider<'a>(p: GlassPalette) -> Element<'a, Message> {
    container(space().width(Length::Fill).height(1))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.hairline)),
            ..container::Style::default()
        })
        .into()
}

fn empty_state<'a>(
    p: GlassPalette,
    heading: impl Into<String>,
    detail: impl Into<String>,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let icon_badge = container(
        text("◯").size(18).font(FONT_BOLD).color(p.accent),
    )
    .width(44)
    .height(44)
    .center_x(44)
    .center_y(44)
    .style(well_style(p, 14.0));

    let mut col = column![
        icon_badge,
        text(heading.into()).size(14.5).font(FONT_SEMIBOLD).color(p.ink),
        text(detail.into()).size(13).color(p.muted),
    ]
    .align_x(Alignment::Center)
    .spacing(8);

    if !actions.is_empty() {
        let mut r = row![].spacing(8).align_y(Alignment::Center);
        for a in actions {
            r = r.push(a);
        }
        col = col.push(container(r).padding(Padding {
            top: 6.0,
            ..Padding::ZERO
        }));
    }

    container(col)
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding([32, 24])
        .into()
}

fn table_header<'a>(
    p: GlassPalette,
    cols: &[(&'a str, u16)],
) -> Element<'a, Message> {
    let mut r = row![].spacing(10).align_y(Alignment::Center).width(Length::Fill);
    for (title, portion) in cols {
        r = r.push(
            text(title.to_ascii_uppercase())
                .size(11)
                .font(FONT_BOLD)
                .color(p.muted)
                .width(Length::FillPortion(*portion)),
        );
    }
    container(r)
        .width(Length::Fill)
        .padding([10, 18])
        .style(move |_| container::Style {
            background: Some(Background::Color(p.well)),
            border: Border {
                color: p.hairline,
                width: 0.0,
                radius: Radius::default(),
            },
            ..container::Style::default()
        })
        .into()
}

fn table_row_static<'a>(
    _p: GlassPalette,
    cells: Vec<(Element<'a, Message>, u16)>,
) -> Element<'a, Message> {
    let mut r = row![].spacing(10).align_y(Alignment::Center).width(Length::Fill);
    for (el, portion) in cells {
        r = r.push(container(el).width(Length::FillPortion(portion)));
    }
    container(r).width(Length::Fill).padding([10, 18]).into()
}

fn table_row_clickable<'a>(
    p: GlassPalette,
    cells: Vec<(Element<'a, Message>, u16)>,
    on_press: Message,
) -> Element<'a, Message> {
    let mut r = row![].spacing(10).align_y(Alignment::Center).width(Length::Fill);
    for (el, portion) in cells {
        r = r.push(container(el).width(Length::FillPortion(portion)));
    }
    button(r)
        .padding([10, 18])
        .width(Length::Fill)
        .on_press(on_press)
        .style(row_button_style(p))
        .into()
}

fn signed_text<'a>(p: GlassPalette, val: Option<f64>, decimals: usize) -> Element<'a, Message> {
    let txt = fmt_signed(val, decimals);
    let col = match val {
        Some(v) if v < 0.0 => p.neg,
        Some(_) => p.pos,
        None => p.muted,
    };
    text(txt).size(12.5).font(FONT_MONO).color(col).into()
}

/* ---------- Status Banners Above Active Tab ---------- */

pub fn global_banners<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let mut col = column![].spacing(10).width(Length::Fill);

    if let Some(err) = &app.connection_error {
        col = col.push(alert_box(p, AlertTone::Error, format!("Workspace issue · {err}")));
    }
    if app.demo {
        col = col.push(alert_box(
            p,
            AlertTone::Warn,
            "Fictional data · No account, orders or fills. The sample resets at restart.",
        ));
    } else if s["config"]["autopilot"].as_bool() == Some(true) {
        let mins = s["config"]["signal_interval_mins"].as_i64().unwrap_or(60);
        col = col.push(alert_box(
            p,
            AlertTone::Ok,
            format!(
                "Autopilot runs signals and portfolio optimization every {mins} min. See Local agent for the review schedule."
            ),
        ));
    }
    if s["signal_busy"].as_bool() == Some(true) {
        let detail = s["automation_progress"]["detail"]
            .as_str()
            .filter(|x| !x.is_empty())
            .unwrap_or("Tempus TFT + Kronos-small + Chronos-Bolt-small & Beta-Neutral MVO");
        col = col.push(alert_box(
            p,
            AlertTone::Info,
            format!("Running end-to-end inference ({detail})…"),
        ));
    }
    if s["llm_busy"].as_bool() == Some(true) {
        let latest = &s["agent_activity"]["latest"];
        let job_label = agent_job(&latest["kind"]);
        let detail = latest["detail"]
            .as_str()
            .filter(|x| !x.is_empty())
            .unwrap_or("Local Ollama review");
        col = col.push(alert_box(
            p,
            AlertTone::Info,
            format!("Running local AI · {job_label} ({detail})…"),
        ));
    }
    if !app.demo
        && s["automation_enabled"].as_bool() == Some(true)
        && s["config"]["scheduled_long_orders"].as_bool() == Some(true)
        && s["paper_keys"].as_bool() == Some(true)
    {
        col = col.push(alert_box(
            p,
            AlertTone::Warn,
            "Automatic Alpaca Paper orders enabled. Pausing entries still allows scheduled exits.",
        ));
    }
    if let Some(issues)=s["paper_issues"].as_array().filter(|a|!a.is_empty()) {
        let extra=if issues.len()>1 {format!(" · {} more in Alpaca Paper",issues.len()-1)} else {String::new()};
        col=col.push(alert_box(p,AlertTone::Warn,format!("{}{}", val_str(&issues[0]),extra)));
    }
    if let Some(pe) = s["paper_error"].as_str().filter(|x| !x.is_empty()) {
        col = col.push(alert_box(p, AlertTone::Error, pe));
    }
    let at = s["at"].as_i64().unwrap_or(0);
    if let Some(synced) = s["paper"]["synced"].as_i64() {
        if at - synced > 90 {
            col = col.push(alert_box(
                p,
                AlertTone::Warn,
                "Alpaca snapshot is stale. Verify positions at the broker.",
            ));
        }
    }
    if s["book"]["halted"].as_bool() == Some(true) {
        col = col.push(alert_box(
            p,
            AlertTone::Warn,
            "New entries paused. Existing orders require separate management in Alpaca.",
        ));
    }
    col.into()
}

/* ---------- Active Tab Router ---------- */

pub fn active_tab_view<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    match app.tab {
        0 => overview_tab(app, p),
        1 => signals_tab(app, p),
        2 => broker_tab(app, p),
        3 => filings_tab(app, p),
        4 => research_tab(app, p),
        5 => backtest_tab(app, p),
        6 => agent_tab(app, p),
        7 => activity_tab(app, p),
        8 if !app.demo => settings_tab(app, p),
        _ => overview_tab(app, p),
    }
}

/* ---------- Tab 0: Overview ---------- */

fn sync_button<'a>(app: &DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let busy = s["paper_busy"].as_bool() == Some(true);
    let enabled = s["config"]["alpaca"].as_bool() == Some(true)
        && s["paper_keys"].as_bool() == Some(true)
        && !app.demo
        && !busy;
    capsule_btn(
        p,
        if busy { "Syncing…" } else { "Sync Alpaca" },
        BtnKind::Default,
        enabled.then_some(Message::SyncAlpaca),
        true,
    )
    .into()
}

fn overview_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let signal_busy = s["signal_busy"].as_bool() == Some(true);
    let autopilot = s["config"]["autopilot"].as_bool() == Some(true);
    let ranks = s["rankings"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);

    let head_actions: Vec<Element<'a, Message>> = if app.demo {
        vec![
            capsule_btn(p, "Advance sample", BtnKind::Default, Some(Message::TickSample), false).into(),
            capsule_btn(
                p,
                if signal_busy { "Running models…" } else { "Generate sample signals" },
                BtnKind::Primary,
                (!signal_busy).then_some(Message::GenerateSignals),
                false,
            )
            .into(),
        ]
    } else {
        vec![
            if autopilot {
                capsule_btn(p, "Stop automation", BtnKind::Warn, Some(Message::AutopilotStop), false).into()
            } else {
                capsule_btn(
                    p,
                    "Start full automation",
                    BtnKind::Primary,
                    (!signal_busy).then_some(Message::ConfirmAutopilotStart),
                    false,
                )
                .into()
            },
            sync_button(app, p),
            capsule_btn(p, "Run brief", BtnKind::Default, Some(Message::SelectTab(6)), true).into(),
        ]
    };

    let head = page_head(
        p,
        "Operations overview",
        if app.demo {
            "A fictional case study for testing signals, backtests, and option screening.".into()
        } else {
            "Daily monitoring, multi-model inference, and paper execution in one local workspace.".into()
        },
        head_actions,
    );

    let paper = &s["paper"];
    let has_paper = !paper.is_null();
    let kpis = if app.demo {
        let priced = ranks.iter().filter(|r| !r["row"]["option"].is_null()).count();
        let dates = s["research"]["dates"].as_u64().unwrap_or(0);
        stat_strip(
            p,
            vec![
                ("Sample universe", ranks.len().to_string(), "Fictional symbols".into()),
                ("Priced candidates", priced.to_string(), "Synthetic quotes".into()),
                ("Cost ceiling", "$10.00".into(), "Illustrative 2% cap".into()),
                ("Study dates", dates.to_string(), "With verified rows".into()),
            ],
        )
    } else {
        let equity = fmt_usd_opt(val_f64(&paper["account"]["equity"]));
        let cash = fmt_usd_opt(val_f64(&paper["account"]["cash"]));
        let synced_str = paper["synced"]
            .as_i64()
            .map(|t| format!("Synced {}", fmt_dt(t)))
            .unwrap_or_else(|| "Awaiting Alpaca".into());
        let budget = fmt_cents(s["budget"].as_i64().unwrap_or(1000));
        let pos_count = paper["positions"]
            .as_array()
            .map(|v| v.len().to_string())
            .unwrap_or_else(|| "—".into());
        let pos_sub = if s["book"]["halted"].as_bool() == Some(true) {
            "Entries paused"
        } else if paper["blocked"].as_bool() == Some(true) {
            "Check working orders"
        } else {
            "One long position"
        };
        stat_strip(
            p,
            vec![
                ("Paper equity", equity, synced_str),
                ("Cash", cash, "Alpaca account".into()),
                (
                    "Entry budget",
                    budget,
                    if has_paper {
                        format!("{:.2}% · {} reserve", s["config"]["risk"]["entry_bps"].as_f64().unwrap_or(200.) / 100.,
                            fmt_cents(s["config"]["risk"]["reserve_cents"].as_i64().unwrap_or(100)))
                    } else { "Preview until sync".into() },
                ),
                ("Open positions", pos_count, pos_sub.into()),
            ],
        )
    };

    let mut left_col = column![].spacing(16).width(Length::FillPortion(2));
    if !app.demo && !has_paper {
        let get_started = container(
            column![
                text("GETTING STARTED").size(11).font(FONT_BOLD).color(p.mint),
                text("Connect your Alpaca paper account")
                    .size(20)
                    .font(FONT_BOLD)
                    .color(Color::WHITE),
                text("Use paper keys to pull balances, orders, positions and fills. Run the sample first to inspect the research workflow without credentials.")
                    .size(13.5)
                    .color(Color::from_rgba8(215, 240, 228, 0.88)),
                row![
                    capsule_btn(p, "Open settings", BtnKind::FocusPrimary, Some(Message::SelectTab(8)), false),
                    capsule_btn(p, "Explore sample", BtnKind::FocusSecondary, Some(Message::SetDemoMode(true)), false),
                ]
                .spacing(10),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding([20, 22])
        .style(focus_card_style(p));
        left_col = left_col.push(get_started);
    }
    left_col = left_col.push(signals_card(app, p, true));
    left_col = left_col.push(positions_card(app, p));

    let right_col = column![checks_card(app, p), logs_card(app, p, 4)]
        .spacing(16)
        .width(Length::FillPortion(1));

    let mut page = column![head, kpis].spacing(16).width(Length::Fill);
    if !app.demo {
        page = page.push(autopilot_focus_card(app, p));
    }
    page = page.push(row![left_col, right_col].spacing(16).width(Length::Fill));
    page.into()
}

fn autopilot_focus_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let c = &s["config"];
    let active = c["autopilot"].as_bool() == Some(true);
    let signal_busy = s["signal_busy"].as_bool() == Some(true);
    let trade_ready = c["alpaca"].as_bool() == Some(true)
        && s["paper_keys"].as_bool() == Some(true)
        && s["writes"].as_bool() == Some(true)
        && s["automation_enabled"].as_bool() == Some(true);
    let wl = c["watchlist"].as_array();
    let is_universe = wl.is_none_or(|arr| {
        arr.is_empty()
            || arr
                .iter()
                .any(|x| matches!(x.as_str(), Some("*" | "UNIVERSE" | "ALL")))
    });
    let mins = c["signal_interval_mins"].as_i64().unwrap_or(60);
    let wl_desc = if is_universe {
        "full US equity universe".to_string()
    } else {
        format!("{} symbols", wl.map(|a| a.len()).unwrap_or(0))
    };

    let sub = if active {
        format!(
            "Signals and portfolio optimization every {mins} min across {wl_desc}. Agent reviews {}. Alpaca Paper {}",
            if c["agent"] == true { "on" } else { "off" },
            if c["scheduled_long_orders"].as_bool() == Some(true) && trade_ready {
                "orders enabled."
            } else if c["alpaca"] != true || s["paper_keys"] != true {
                "sync off."
            } else {
                "monitoring enabled."
            }
        )
    } else {
        "Starts continuous model signal generation, beta-neutralized MVO portfolio optimization, local Ollama agent reviews, and EDGAR/news checks. Scheduled paper orders require separate approval in Settings.".into()
    };

    let last_sig = s["last_signals"].as_i64().unwrap_or(0);
    let mut tags_row = row![
        tag_pill(
            p,
            if active { "Autopilot ON" } else { "Autopilot OFF" },
            if active { TagTone::FocusMint } else { TagTone::FocusNeutral },
        ),
        tag_pill(
            p,
            if signal_busy {
                "Models running".into()
            } else if last_sig > 0 {
                format!("Last run {}", fmt_dt(last_sig))
            } else {
                "Awaiting first run".into()
            },
            TagTone::FocusNeutral,
        ),
        tag_pill(
            p,
            if trade_ready {
                if c["scheduled_long_orders"].as_bool() == Some(true) {
                    "Auto-trade ON"
                } else {
                    "Paper ready"
                }
            } else {
                "Read-only / check env"
            },
            if trade_ready { TagTone::FocusMint } else { TagTone::FocusNeutral },
        ),
    ]
    .spacing(8);

    if let Some(nb) = s["latest_alpha"]["portfolio"]["net_beta"].as_f64() {
        tags_row = tags_row.push(tag_pill(
            p,
            format!("Net Beta {nb:.3}"),
            TagTone::FocusNeutral,
        ));
    }

    let action_btn = if active {
        capsule_btn(p, "Stop full automation", BtnKind::FocusWarn, Some(Message::AutopilotStop), false)
    } else {
        capsule_btn(
            p,
            if signal_busy { "Starting autopilot…" } else { "Start full automation" },
            BtnKind::FocusPrimary,
            (!signal_busy).then_some(Message::ConfirmAutopilotStart),
            false,
        )
    };

    let run_now_btn = capsule_btn(
        p,
        if signal_busy { "Generating…" } else { "Run signals now" },
        BtnKind::FocusSecondary,
        (!signal_busy).then_some(Message::GenerateSignals),
        false,
    );

    let top = row![
        column![
            text("AUTONOMOUS WORKSTATION")
                .size(11)
                .font(FONT_BOLD)
                .color(p.mint),
            text(if active {
                "Full automation is running"
            } else {
                "One-click autonomous operations"
            })
            .size(21)
            .font(FONT_BOLD)
            .color(Color::WHITE),
            text(sub)
                .size(13)
                .color(Color::from_rgba8(215, 240, 228, 0.88)),
            tags_row,
        ]
        .spacing(8)
        .width(Length::Fill),
        row![action_btn, run_now_btn].spacing(8),
    ]
    .align_y(Alignment::Start)
    .spacing(16);

    let mut focus_col = column![top, automation_drawer(app, p, true)]
        .spacing(12)
        .width(Length::Fill);
    if s["llm_busy"].as_bool() == Some(true) || !s["agent_activity"]["latest"].is_null() {
        focus_col = focus_col.push(agent_progress_drawer(app, p, true));
    }

    container(focus_col)
        .width(Length::Fill)
        .padding([20, 22])
        .style(focus_card_style(p))
        .into()
}

fn fmt_elapsed(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}

fn live_dot<'a>() -> Element<'a, Message> {
    container(space().width(8).height(8))
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(0x3b, 0xe2, 0x9e))),
            border: Border {
                color: Color::from_rgba8(59, 226, 158, 0.35),
                width: 2.0,
                radius: Radius::new(999.0),
            },
            ..container::Style::default()
        })
        .into()
}

fn progress_steps_list<'a>(
    p: GlassPalette,
    steps: Option<&'a Vec<Value>>,
    empty_msg: &'a str,
    on_focus_card: bool,
    fg: Color,
    sub_fg: Color,
    max_items: usize,
) -> Element<'a, Message> {
    let Some(steps) = steps.filter(|a| !a.is_empty()) else {
        return text(empty_msg).size(12).color(sub_fg).into();
    };
    let mut list_col = column![].spacing(4).width(Length::Fill);
    for st in steps.iter().rev().take(max_items) {
        let st_row = container(
            row![
                text(fmt_dt(st["at"].as_i64().unwrap_or(0)))
                    .size(11.5)
                    .font(FONT_MONO)
                    .color(sub_fg),
                text(val_str(&st["phase"]))
                    .size(11.5)
                    .font(FONT_MONO_BOLD)
                    .color(if on_focus_card { p.mint } else { p.accent })
                    .width(110),
                text(val_str(&st["detail"]))
                    .size(11.5)
                    .font(FONT_MONO)
                    .color(fg)
                    .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([5, 8])
        .style(move |_| container::Style {
            background: Some(Background::Color(if on_focus_card {
                Color::from_rgba8(255, 255, 255, 0.08)
            } else {
                p.input_bg
            })),
            border: Border {
                color: if on_focus_card {
                    Color::from_rgba8(255, 255, 255, 0.10)
                } else {
                    p.hairline
                },
                width: 1.0,
                radius: Radius::new(8.0),
            },
            ..container::Style::default()
        });
        list_col = list_col.push(st_row);
    }
    scrollable(list_col)
        .height(175)
        .style(glass_scrollable_style(p))
        .into()
}

fn progress_drawer_shell<'a>(
    p: GlassPalette,
    header: Element<'a, Message>,
    body: Option<Element<'a, Message>>,
    on_focus_card: bool,
) -> Element<'a, Message> {
    let mut outer = column![header].width(Length::Fill);
    if let Some(b) = body {
        outer = outer.push(container(b).padding([12, 14]));
    }
    container(outer)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(if on_focus_card {
                Color::from_rgba8(255, 255, 255, 0.08)
            } else {
                p.well
            })),
            border: Border {
                color: if on_focus_card {
                    Color::from_rgba8(190, 238, 212, 0.24)
                } else {
                    p.hairline
                },
                width: 1.0,
                radius: Radius::new(16.0),
            },
            ..container::Style::default()
        })
        .into()
}

fn automation_drawer<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    on_focus_card: bool,
) -> Element<'a, Message> {
    let s = &app.snapshot;
    let prog = &s["automation_progress"];
    let la = &s["latest_alpha"];
    let c = &s["config"];
    let busy = s["signal_busy"].as_bool() == Some(true)
        || s["paper_busy"].as_bool() == Some(true)
        || prog["active"].as_bool() == Some(true);

    let phase = prog["phase"].as_str().unwrap_or(if busy { "running" } else { "idle" });
    let step = prog["step"].as_u64().unwrap_or(0);
    let total = prog["total"].as_u64().unwrap_or(0);
    let frac = if total > 0 {
        (step as f32 / total as f32).clamp(0.04, 1.0)
    } else if prog["active"].as_bool() == Some(true) {
        0.18
    } else if phase == "done" {
        1.0
    } else {
        0.0
    };

    let phase_label = match phase {
        "universe" => "Discovering Alpaca equity universe",
        "bars" => "Loading Alpaca OHLCV history",
        "events" => "Loading news & EDGAR filings",
        "chronos-bolt-small" => "Running Chronos-Bolt-small forecasts",
        "kronos-small" => "Running Kronos-small forecasts",
        "tempus-tft" => "Running Tempus v3.2 NextGen (ONNX) inference",
        "alpha-mvo" => "Running Beta Neutralization & MVO",
        "options" => "Fetching live candidate option chains",
        "pricing" => "Section 6 binomial pricing",
        "saving" => "Saving SQLite batch & alpha",
        "done" => "Last cycle completed",
        "error" => "Run error",
        _ if busy => "Running pipeline",
        _ => "Idle",
    };

    let models_used = la["models_used"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" + ")
        })
        .unwrap_or_else(|| "TFT + Kronos + Chronos".into());

    let detail = prog["detail"].as_str().unwrap_or("");
    let count_txt = if total > 0 {
        format!(" ({step}/{total})")
    } else {
        String::new()
    };
    let summary_text = if detail.is_empty() {
        format!("Signal & automation progress: {phase_label}{count_txt}")
    } else {
        format!("Signal & automation progress: {phase_label}{count_txt} · {detail}")
    };

    let fg = if on_focus_card { Color::WHITE } else { p.ink };
    let sub_fg = if on_focus_card {
        Color::from_rgba8(220, 245, 234, 0.85)
    } else {
        p.muted
    };

    let summary_btn = button(
        row![
            if busy {
                live_dot()
            } else {
                space().width(0).into()
            },
            text(summary_text)
                .size(13)
                .font(FONT_SEMIBOLD)
                .color(fg)
                .width(Length::Fill),
            container(text(models_used).size(11).font(FONT_SEMIBOLD).color(fg))
                .padding([3, 9])
                .style(move |_| container::Style {
                    background: Some(Background::Color(if on_focus_card {
                        Color::from_rgba8(255, 255, 255, 0.14)
                    } else {
                        p.well_hover
                    })),
                    border: Border {
                        radius: Radius::new(999.0),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            text(if app.auto_details_open { "⌄" } else { "›" })
                .size(15)
                .font(FONT_BOLD)
                .color(sub_fg),
        ]
        .align_y(Alignment::Center)
        .spacing(8),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .on_press(Message::ToggleAutoDetails)
    .style(move |_, status| button::Style {
        background: if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            Some(Background::Color(if on_focus_card {
                Color::from_rgba8(255, 255, 255, 0.08)
            } else {
                p.well_hover
            }))
        } else {
            None
        },
        text_color: fg,
        border: Border::default(),
        shadow: Shadow::default(),
        snap: true,
    });

    let body = if app.auto_details_open {
        let wl = c["watchlist"].as_array();
        let wl_label = if wl.is_none_or(|a| {
            a.is_empty()
                || a.iter()
                    .any(|w| matches!(w.as_str(), Some("*" | "UNIVERSE" | "ALL")))
        }) {
            "UNIVERSE (US equity screen)".to_string()
        } else {
            format!("{} symbols", wl.map(|a| a.len()).unwrap_or(0))
        };

        let mut body = column![].spacing(10).width(Length::Fill);
        if frac > 0.0 {
            body = body.push(progress_track(frac, p, Length::Fill, 7.0, on_focus_card));
        }
        let updated = prog["updated_at"].as_i64().unwrap_or(0);
        let meta_txt = format!(
            "Scope: {wl_label}  ·  Active step: {}  ·  Updated: {}",
            if detail.is_empty() { phase } else { detail },
            if updated > 0 { fmt_dt(updated) } else { "—".into() }
        );
        body = body.push(text(meta_txt).size(12).color(sub_fg));

        if let Some(port) = la.get("portfolio").filter(|x| !x.is_null()) {
            let n_assets = la["assets"].as_array().map(|a| a.len()).unwrap_or(0);
            let act_pos = port["active_positions"].as_u64().unwrap_or(0);
            let nb = port["net_beta"].as_f64().unwrap_or(0.0);
            body = body.push(
                text(format!(
                    "Universe scored: {n_assets} tickers · Active MVO: {act_pos} · Net β: {nb:.3}"
                ))
                .size(12)
                .color(sub_fg),
            );
        }
        if let Some(err) = prog["error"].as_str().filter(|x| !x.is_empty()) {
            body = body.push(alert_box(p, AlertTone::Error, err));
        }
        if let Some(warns) = la["warnings"].as_array().filter(|w| !w.is_empty()) {
            let joined = warns
                .iter()
                .take(6)
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            body = body.push(
                text(format!("Model warnings ({}): {joined}", warns.len()))
                    .size(12)
                    .color(sub_fg),
            );
        }

        body = body.push(progress_steps_list(
            p,
            prog["steps"].as_array(),
            "No steps recorded in this session yet. Click \"Run signals now\" or \"Start full automation\" to stream live model execution.",
            on_focus_card,
            fg,
            sub_fg,
            16,
        ));
        Some(body.into())
    } else {
        None
    };

    progress_drawer_shell(p, summary_btn.into(), body, on_focus_card)
}

fn agent_progress_drawer<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    on_focus_card: bool,
) -> Element<'a, Message> {
    let s = &app.snapshot;
    let latest = &s["agent_activity"]["latest"];
    let busy = s["llm_busy"].as_bool() == Some(true) || latest["active"].as_bool() == Some(true);

    let (status_label, status_tone) = if busy {
        (
            "Running",
            if on_focus_card { TagTone::FocusMint } else { TagTone::Accent },
        )
    } else if latest["ok"] == false {
        ("Failed", TagTone::Bad)
    } else if latest["ok"] == true {
        (
            "Complete",
            if on_focus_card { TagTone::FocusMint } else { TagTone::Pos },
        )
    } else {
        (
            "Idle",
            if on_focus_card { TagTone::FocusNeutral } else { TagTone::Neutral },
        )
    };

    let model_name = latest["model"]
        .as_str()
        .filter(|m| !m.is_empty())
        .or_else(|| s["config"]["model"].as_str().filter(|m| !m.is_empty()))
        .unwrap_or("Ollama");
    let phase = latest["phase"].as_str().unwrap_or(if busy {
        "running"
    } else if latest["ok"] == true {
        "done"
    } else if latest["ok"] == false {
        "error"
    } else {
        "idle"
    });
    let step = latest["step"].as_u64().unwrap_or(0);
    let total = latest["total"].as_u64().unwrap_or(0);
    let frac = if total > 0 {
        (step as f32 / total as f32).clamp(0.04, 1.0)
    } else if busy {
        0.22
    } else if phase == "done" || latest["ok"] == true {
        1.0
    } else {
        0.0
    };

    let phase_label = match phase {
        "starting" => "Starting",
        "model" => "Verifying local model",
        "context" => "Loading workspace context",
        "mcp" => "Calling read-only MCP tools",
        "inference" => "Generating local AI response",
        "validate" => "Validating structured output",
        "saving" => "Saving report",
        "done" => "Completed",
        "error" => "Run failed",
        _ if busy => "Working",
        _ => "Idle",
    };

    let count_txt = if total > 0 {
        format!(" ({step}/{total})")
    } else {
        String::new()
    };
    let detail = latest["detail"].as_str().unwrap_or("");
    let job_label = agent_job(&latest["kind"]);
    let summary_text = if latest.is_null() {
        "Local AI progress: Idle · Choose a daily brief, backtest audit, or weekend review.".to_string()
    } else if detail.is_empty() {
        format!("Local AI progress: {job_label} · {phase_label}{count_txt}")
    } else {
        format!("Local AI progress: {job_label} · {phase_label}{count_txt} · {detail}")
    };

    let fg = if on_focus_card { Color::WHITE } else { p.ink };
    let sub_fg = if on_focus_card {
        Color::from_rgba8(220, 245, 234, 0.85)
    } else {
        p.muted
    };

    let header_btn = button(
        row![
            if busy {
                live_dot()
            } else {
                space().width(0).into()
            },
            tag_pill(p, status_label, status_tone),
            text(summary_text)
                .size(13)
                .font(FONT_SEMIBOLD)
                .color(fg)
                .width(Length::Fill),
            container(text(model_name).size(11).font(FONT_SEMIBOLD).color(fg))
                .padding([3, 9])
                .style(move |_| container::Style {
                    background: Some(Background::Color(if on_focus_card {
                        Color::from_rgba8(255, 255, 255, 0.14)
                    } else {
                        p.well_hover
                    })),
                    border: Border {
                        radius: Radius::new(999.0),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            text(if app.agent_details_open {
                "Hide ⌄"
            } else {
                "Details ›"
            })
            .size(12)
            .font(FONT_SEMIBOLD)
            .color(sub_fg),
        ]
        .align_y(Alignment::Center)
        .spacing(8),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .on_press(Message::ToggleAgentDetails)
    .style(move |_, status| button::Style {
        background: if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            Some(Background::Color(if on_focus_card {
                Color::from_rgba8(255, 255, 255, 0.08)
            } else {
                p.well_hover
            }))
        } else {
            None
        },
        text_color: fg,
        border: Border::default(),
        shadow: Shadow::default(),
        snap: true,
    });

    let body = if app.agent_details_open {
        let mut body = column![].spacing(10).width(Length::Fill);
        if frac > 0.0 {
            body = body.push(progress_track(frac, p, Length::Fill, 7.0, on_focus_card));
        }
        if latest.is_null() {
            body = body.push(
                text(format!(
                    "Configured model: {model_name} · Ready for daily briefs, backtest audits, and weekend research."
                ))
                .size(12)
                .color(sub_fg),
            );
        } else {
            let trigger = val_str(&latest["trigger"]);
            let started = latest["started"].as_i64().unwrap_or(0);
            let finished = latest["finished"].as_i64().unwrap_or(0);
            let updated = latest["updated_at"]
                .as_i64()
                .filter(|&x| x > 0)
                .or_else(|| (finished > 0).then_some(finished))
                .or_else(|| (started > 0).then_some(started))
                .unwrap_or(0);
            let elapsed = if busy && started > 0 {
                format!("{} (running)", fmt_elapsed(app.wall_unix.saturating_sub(started)))
            } else if finished >= started && started > 0 {
                fmt_elapsed(finished - started)
            } else {
                "—".into()
            };
            let digest_part = latest["model_digest"]
                .as_str()
                .filter(|d| !d.is_empty())
                .map(|d| format!(" ({d})"))
                .unwrap_or_default();

            body = body.push(
                text(format!(
                    "Task: {job_label}  ·  Trigger: {trigger}  ·  Phase: {phase_label}{count_txt}  ·  Updated: {}",
                    if updated > 0 { fmt_dt(updated) } else { "—".into() }
                ))
                .size(12)
                .color(sub_fg),
            );
            body = body.push(
                text(format!(
                    "Model: {model_name}{digest_part}  ·  Started: {}  ·  Elapsed: {elapsed}",
                    if started > 0 { fmt_dt(started) } else { "—".into() }
                ))
                .size(12)
                .color(sub_fg),
            );

            let ctx_sum = latest["context_summary"].as_str().unwrap_or("");
            let note_chars = latest["note_chars"].as_u64().unwrap_or(0);
            if !ctx_sum.is_empty() || note_chars > 0 {
                let mut parts = Vec::new();
                if !ctx_sum.is_empty() {
                    parts.push(format!("Context: {ctx_sum}"));
                }
                if note_chars > 0 {
                    parts.push(format!("Input: {note_chars} chars"));
                }
                body = body.push(text(parts.join("  ·  ")).size(12).color(sub_fg));
            }

            if let Some(tools) = latest["tools_used"].as_array().filter(|a| !a.is_empty()) {
                let list = tools
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if !list.is_empty() {
                    body = body.push(text(format!("MCP tools: {list}")).size(12).color(sub_fg));
                }
            }

            let inf = &latest["inference"];
            let calls = inf["calls"].as_u64().unwrap_or(0);
            if calls > 0 {
                let mut inf_parts = vec![
                    format!("{calls} Ollama call{}", if calls == 1 { "" } else { "s" }),
                    format!("{} prompt chars", inf["prompt_chars"].as_u64().unwrap_or(0)),
                    format!("{} output chars", inf["response_chars"].as_u64().unwrap_or(0)),
                ];
                let p_tok = inf["prompt_tokens"].as_u64().unwrap_or(0);
                let o_tok = inf["output_tokens"].as_u64().unwrap_or(0);
                if p_tok > 0 || o_tok > 0 {
                    inf_parts.push(format!("{p_tok} in / {o_tok} out tokens"));
                }
                let load_ms = inf["load_ms"].as_u64().unwrap_or(0);
                let eval_ms = inf["eval_ms"].as_u64().unwrap_or(0);
                let wall_ms = inf["wall_ms"].as_u64().unwrap_or(0);
                if load_ms > 0 || eval_ms > 0 {
                    inf_parts.push(format!(
                        "load {:.1}s · gen {:.1}s",
                        load_ms as f64 / 1000.0,
                        eval_ms as f64 / 1000.0
                    ));
                } else if wall_ms > 0 {
                    inf_parts.push(format!("call time {:.1}s", wall_ms as f64 / 1000.0));
                }
                body = body.push(text(format!("Inference: {}", inf_parts.join("  ·  "))).size(12).color(sub_fg));
            }
        }

        if let Some(err) = latest["error"]
            .as_str()
            .filter(|x| !x.is_empty())
            .or_else(|| {
                (latest["ok"] == false)
                    .then_some(detail)
                    .filter(|x| !x.is_empty())
            })
        {
            body = body.push(alert_box(p, AlertTone::Error, err));
        }

        body = body.push(progress_steps_list(
            p,
            latest["steps"].as_array(),
            "No step-by-step trace recorded yet. Run a daily brief, weekend review, or backtest audit to view live local AI progress.",
            on_focus_card,
            fg,
            sub_fg,
            24,
        ));
        Some(body.into())
    } else {
        None
    };

    progress_drawer_shell(p, header_btn.into(), body, on_focus_card)
}

fn checks_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let paper = &s["paper"];
    let at = s["at"].as_i64().unwrap_or(0);
    let age = paper["synced"].as_i64().map(|sy| at - sy).unwrap_or(i64::MAX);

    let alpaca_tag = if app.demo {
        tag_pill(p, "Sample only", TagTone::Neutral)
    } else if s["paper_keys"].as_bool() != Some(true) {
        tag_pill(p, "Keys missing", TagTone::Warn)
    } else if s["config"]["alpaca"].as_bool() != Some(true) {
        tag_pill(p, "Off", TagTone::Neutral)
    } else if s["paper_error"].as_str().is_some_and(|x| !x.is_empty()) || age > 90 {
        tag_pill(p, "Check sync", TagTone::Warn)
    } else {
        tag_pill(p, "Synced", TagTone::Pos)
    };

    let order_access = tag_pill(
        p,
        if s["writes"].as_bool() == Some(true)
            && s["config"]["alpaca"].as_bool() == Some(true)
            && s["paper_keys"].as_bool() == Some(true)
        {
            "Paper only"
        } else {
            "Disabled"
        },
        TagTone::Neutral,
    );

    let sched_on = s["automation_enabled"].as_bool() == Some(true)
        && s["config"]["scheduled_long_orders"].as_bool() == Some(true)
        && s["paper_keys"].as_bool() == Some(true);
    let sched_tag = tag_pill(
        p,
        if sched_on { "Paper enabled" } else { "Off" },
        if s["automation_enabled"].as_bool() == Some(true)
            && s["config"]["scheduled_long_orders"].as_bool() == Some(true)
        {
            TagTone::Warn
        } else {
            TagTone::Neutral
        },
    );

    let sec_busy = s["sec_busy"].as_bool() == Some(true);
    let edgar_on = s["config"]["edgar"].as_bool() == Some(true);
    let last_sec = s["last_sec"].as_i64().unwrap_or(0);
    let sec_label = if sec_busy {
        "Polling".to_string()
    } else if edgar_on {
        if last_sec > 0 { fmt_dt(last_sec) } else { "Waiting".into() }
    } else {
        "Off".into()
    };
    let sec_tag = tag_pill(
        p,
        sec_label,
        if edgar_on { TagTone::Pos } else { TagTone::Neutral },
    );

    let model_tag = tag_pill(
        p,
        if s["llm_busy"].as_bool() == Some(true) {
            "Working".into()
        } else {
            val_str(&s["config"]["model"])
        },
        TagTone::Neutral,
    );
    let briefs_on = s["config"]["agent"].as_bool() == Some(true);
    let briefs_tag = tag_pill(
        p,
        if briefs_on { "On" } else { "Off" },
        if briefs_on { TagTone::Pos } else { TagTone::Neutral },
    );

    let az_ready = s["azure_ready"].as_bool() == Some(true);
    let az_env_on = s["azure_enabled"].as_bool() == Some(true);
    let az_cfg_on = s["config"]["azure_telemetry"].as_bool() != Some(false);
    let az_busy = s["azure_busy"].as_bool() == Some(true);
    let az_last = s["last_azure_sync"].as_i64().unwrap_or(0);
    let az_err = s["azure_sync_error"].as_str().unwrap_or("");
    let az_tag = if app.demo {
        tag_pill(p, "Sample only", TagTone::Neutral)
    } else if !az_ready {
        tag_pill(p, "Not set", TagTone::Neutral)
    } else if !az_env_on || !az_cfg_on {
        tag_pill(p, "Off", TagTone::Neutral)
    } else if az_busy {
        tag_pill(p, "Syncing", TagTone::Neutral)
    } else if !az_err.is_empty() {
        tag_pill(p, "Check sync", TagTone::Warn)
    } else if az_last > 0 {
        tag_pill(p, fmt_dt(az_last), TagTone::Pos)
    } else {
        tag_pill(p, "Ready", TagTone::Pos)
    };

    let body = container(
        column![
            kpi_row(p, "Alpaca Paper", alpaca_tag.into()),
            rule_divider(p),
            kpi_row(p, "Order access", order_access.into()),
            rule_divider(p),
            kpi_row(p, "Scheduled orders", sched_tag.into()),
            rule_divider(p),
            kpi_row(p, "SEC monitor", sec_tag.into()),
            rule_divider(p),
            kpi_row(p, "Local model", model_tag.into()),
            rule_divider(p),
            kpi_row(p, "Auto briefs", briefs_tag.into()),
            rule_divider(p),
            kpi_row(p, "Azure SQL", az_tag.into()),
        ]
        .spacing(10),
    )
    .padding([16, 20]);

    padded_card(
        p,
        "System checks",
        "Live service & guard status",
        if app.demo {
            None
        } else {
            Some(capsule_btn(p, "Configure", BtnKind::Default, Some(Message::SelectTab(8)), true).into())
        },
        body.into(),
    )
}

fn logs_card<'a>(app: &'a DesktopApp, p: GlassPalette, max_items: usize) -> Element<'a, Message> {
    let entries = app.snapshot["log"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let body: Element<'a, Message> = if entries.is_empty() {
        empty_state(
            p,
            "No activity yet",
            "Checks and reports will appear here.",
            vec![],
        )
    } else {
        let mut col = column![].spacing(10).width(Length::Fill);
        for (idx, item) in entries.iter().take(max_items).enumerate() {
            if idx > 0 {
                col = col.push(rule_divider(p));
            }
            col = col.push(
                column![
                    row![
                        text(val_str(&item["kind"]))
                            .size(13)
                            .font(FONT_SEMIBOLD)
                            .color(p.ink)
                            .width(Length::Fill),
                        text(fmt_dt(item["at"].as_i64().unwrap_or(0)))
                            .size(11.5)
                            .font(FONT_MONO)
                            .color(p.muted),
                    ]
                    .align_y(Alignment::Center),
                    text(val_str(&item["detail"])).size(12.5).color(p.muted),
                ]
                .spacing(3),
            );
        }
        container(col).padding([16, 20]).into()
    };

    padded_card(
        p,
        "Activity log",
        "Latest local events",
        if max_items < 60 {
            Some(capsule_btn(p, "See log", BtnKind::Default, Some(Message::SelectTab(7)), true).into())
        } else {
            None
        },
        body,
    )
}

fn positions_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let paper = &app.snapshot["paper"];
    let rows = paper["positions"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let can_write = app.snapshot["writes"].as_bool() == Some(true)
        && app.snapshot["paper_busy"].as_bool() != Some(true)
        && app.snapshot["config"]["alpaca"].as_bool() == Some(true);

    let body: Element<'a, Message> = if rows.is_empty() {
        empty_state(
            p,
            if app.demo {
                "Sample is read-only"
            } else if !paper.is_null() {
                "No open positions"
            } else {
                "No account snapshot"
            },
            if app.demo {
                "Only Alpaca can fill a paper order."
            } else {
                "Positions appear here after Alpaca confirms them."
            },
            vec![],
        )
    } else {
        let mut col = column![table_header(
            p,
            &[
                ("Instrument", 3),
                ("Qty", 2),
                ("Value", 2),
                ("Open P&L", 2),
                ("", 2),
            ],
        )]
        .width(Length::Fill);
        for (idx, pos) in rows.iter().enumerate() {
            if idx > 0 {
                col = col.push(rule_divider(p));
            }
            let sym = val_str(&pos["symbol"]);
            let qty = val_str(&pos["qty"]);
            let action_cell: Element<'a, Message> = if crate::alpaca::close_quantity(pos).is_ok() {
                capsule_btn(
                    p,
                    "Close at bid",
                    BtnKind::Default,
                    can_write.then(|| Message::ConfirmOrder {
                        action: "sell".into(),
                        key: sym.clone(),
                    }),
                    true,
                )
                .into()
            } else {
                tag_pill(p, "Monitor", TagTone::Neutral).into()
            };
            col = col.push(table_row_static(
                p,
                vec![
                    (text(sym).size(13).font(FONT_SEMIBOLD).color(p.ink).into(), 3),
                    (text(qty).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (text(fmt_usd_opt(val_f64(&pos["market_value"]))).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (signed_text(p, val_f64(&pos["unrealized_pl"]), 2), 2),
                    (action_cell, 2),
                ],
            ));
        }
        col.into()
    };

    padded_card(
        p,
        "Positions",
        "Long options can carry exercise risk near expiry.",
        None,
        body,
    )
}

/* ---------- Tab 1: Signals ---------- */

fn entry_status(o: &Value) -> &str {
    if o["scheduled_candidate"]==true {return "Scheduled candidate";}
    let opt = o["gate"].as_str().unwrap_or("Study only");
    let stock = o["stock_gate"].as_str().unwrap_or("Study only");
    if stock == "Paper eligible" || opt == "Study only" { stock } else { opt }
}

fn counts(v: &Value) -> String {
    v.as_object().into_iter().flatten()
        .map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join("  ·  ")
}

fn screen_card<'a>(p: GlassPalette, report: &Value) -> Element<'a, Message> {
    let s = &report["summary"];
    let rows = report["symbols"].as_array().map(Vec::as_slice).unwrap_or_default();
    let feed = rows.first().and_then(|r| r["feed"].as_str()).unwrap_or("—").to_uppercase();
    let mut detail = column![
        text(format!("{} listed  ·  {} qualified  ·  {} fit the original $500 plan  ·  {} fit this run’s budget",
            s["listed"],s["qualified"],s["fits_500"],s["fits_budget"])).size(13).color(p.ink),
        text(format!("{} selected before cost  ·  {} within budget  ·  {} reviewed symbols",
            s["selected"],s["selected_fits_budget"],s["reviewed"])).size(13).font(FONT_SEMIBOLD).color(p.ink),
    ].spacing(8);
    if let Some(excluded)=report["excluded_before_inference"].as_array().filter(|v|!v.is_empty()) {
        let names=excluded.iter().filter_map(|x|x.as_str()).take(12).collect::<Vec<_>>().join(", ");
        detail=detail.push(text(format!("{} excluded for price or history requirements · {names}",excluded.len())).size(12).color(p.muted));
    }
    let stocks=counts(&s["stock_outcomes"]);
    if !stocks.is_empty() { detail=detail.push(text(format!("Stocks · {stocks}")).size(12).color(p.ink_2)); }
    let rejected = counts(&s["rejected"]);
    if !rejected.is_empty() {
        detail = detail.push(text(rejected).size(12).color(p.muted));
    }
    if let Some(error) = rows.iter().find_map(|r| r["error"].as_str()) {
        detail = detail.push(alert_box(p, AlertTone::Warn,
            format!("{} failed checks · {error}", s["failed"])));
    }
    let mut list = column![table_header(p, &[("Ticker",2),("Listed",2),("Qualified",2),("Option",5),("Stock",5)])].spacing(4);
    for r in rows {
        let cell = |v: String| text(v).size(12.5).color(p.ink_2).into();
        list = list.push(table_row_static(p, vec![
            (cell(val_str(&r["ticker"])),2), (cell(r["listed"].to_string()),2),
            (cell(r["qualified"].to_string()),2),
            (cell(val_str(&r["outcome"])),5), (cell(val_str(&r["stock_outcome"])),5),
        ]));
    }
    detail = detail.push(rule_divider(p)).push(scrollable(list).height(Length::Fixed(154.)));
    padded_card(p, "Latest market screen",
        format!("{} · {feed} · {} of {} symbols checked · open a signal for details",
            fmt_dt(report["at"].as_i64().unwrap_or(0)),s["symbols"],report["panel"]),
        None,container(detail).padding([14,18]).into())
}

fn filtered_rankings(app: &DesktopApp) -> Vec<&Value> {
    let rows = app.snapshot["rankings"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let q_lower = app.sig_query.trim().to_ascii_lowercase();
    rows.iter()
        .filter(|o| {
            let gate = entry_status(o);
            match app.sig_gate {
                SignalGateFilter::All => {}
                SignalGateFilter::Eligible => {
                    if o["option_requestable"] != true && o["stock_requestable"] != true && o["scheduled_candidate"] != true {
                        return false;
                    }
                }
                SignalGateFilter::StudyOnly => {
                    if gate != "Study only" {
                        return false;
                    }
                }
                SignalGateFilter::Blocked => {
                    if o["option_requestable"] == true || o["stock_requestable"] == true || o["scheduled_candidate"] == true || gate == "Study only" {
                        return false;
                    }
                }
            }
            if !q_lower.is_empty() {
                let hay = format!(
                    "{} {} {}",
                    o["row"]["ticker"].as_str().unwrap_or(""),
                    o["row"]["evidence"].as_str().unwrap_or(""),
                    gate
                )
                .to_ascii_lowercase();
                if !hay.contains(&q_lower) {
                    return false;
                }
            }
            true
        })
        .collect()
}

fn signals_card<'a>(app: &'a DesktopApp, p: GlassPalette, short: bool) -> Element<'a, Message> {
    let all_rows = app.snapshot["rankings"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let rows: Vec<&Value> = if short {
        all_rows.iter().take(7).collect()
    } else {
        filtered_rankings(app)
    };
    let signal_busy = app.snapshot["signal_busy"].as_bool() == Some(true);
    let paper_busy = app.snapshot["paper_busy"].as_bool() == Some(true);
    let halted = app.snapshot["book"]["halted"].as_bool() == Some(true);
    let actionable = app.snapshot["config"]["alpaca"].as_bool() == Some(true)
        && app.snapshot["writes"].as_bool() == Some(true)
        && app.snapshot["paper_keys"].as_bool() == Some(true)
        && !app.demo;

    let mut content = column![].width(Length::Fill);

    if !short && !all_rows.is_empty() {
        let search = text_input("Filter symbol, evidence, gate…", &app.sig_query)
            .on_input(Message::SigQueryChanged)
            .padding([8, 14])
            .size(13)
            .width(280)
            .style(glass_input_style(p, 999.0));

        let gate_seg = container(
            row![
                seg_chip(p, "All", app.sig_gate == SignalGateFilter::All, Message::SetSigGate(SignalGateFilter::All)),
                seg_chip(p, "Eligible", app.sig_gate == SignalGateFilter::Eligible, Message::SetSigGate(SignalGateFilter::Eligible)),
                seg_chip(p, "Study only", app.sig_gate == SignalGateFilter::StudyOnly, Message::SetSigGate(SignalGateFilter::StudyOnly)),
                seg_chip(p, "Blocked", app.sig_gate == SignalGateFilter::Blocked, Message::SetSigGate(SignalGateFilter::Blocked)),
            ]
            .spacing(2),
        )
        .padding(3)
        .style(well_style(p, 999.0));

        content = content.push(
            container(
                row![search, space::horizontal(), gate_seg]
                    .align_y(Alignment::Center)
                    .spacing(12)
                    .width(Length::Fill),
            )
            .padding([12, 18])
            .style(move |_| container::Style {
                background: Some(Background::Color(p.well)),
                ..container::Style::default()
            }),
        );
        content = content.push(rule_divider(p));
    }

    if rows.is_empty() {
        let es = if !all_rows.is_empty() {
            empty_state(
                p,
                "No matching signals",
                "Adjust your search or gate filter to inspect the rest of the ranked universe.",
                vec![capsule_btn(
                    p,
                    "Reset filters",
                    BtnKind::Secondary,
                    Some(Message::ResetSigFilters),
                    false,
                )
                .into()],
            )
        } else {
            empty_state(
                p,
                "No imported signals",
                "Run the built-in signal generator (TFT + Kronos-small + Chronos-Bolt-small) or import JSON.",
                vec![
                    capsule_btn(
                        p,
                        "Generate signals",
                        BtnKind::Primary,
                        (!signal_busy).then_some(Message::GenerateSignals),
                        false,
                    )
                    .into(),
                    capsule_btn(
                        p,
                        "Explore sample",
                        BtnKind::Secondary,
                        Some(Message::SetDemoMode(true)),
                        false,
                    )
                    .into(),
                ],
            )
        };
        content = content.push(es);
    } else if short {
        content = content.push(table_header(p, &[("Symbol", 2), ("Score", 3), ("Screen", 2)]));
        for (idx, o) in rows.iter().enumerate() {
            if idx > 0 {
                content = content.push(rule_divider(p));
            }
            let key = val_str(&o["key"]);
            let ticker = val_str(&o["row"]["ticker"]);
            let score = o["score"].as_f64().unwrap_or(0.0);
            let gate = entry_status(o).to_string();
            content = content.push(table_row_clickable(
                p,
                vec![
                    (text(ticker).size(13).font(FONT_BOLD).color(p.ink).into(), 2),
                    (
                        row![
                            bipolar_meter(score, p),
                            signed_text(p, Some(score), 2),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(8)
                        .into(),
                        3,
                    ),
                    (tag_pill(p, gate.clone(), gate_tone(&gate)).into(), 2),
                ],
                Message::InspectSignal(key),
            ));
        }
    } else {
        content = content.push(table_header(
            p,
            &[
                ("Symbol", 2),
                ("Score", 3),
                ("Evidence", 5),
                ("Observed", 3),
                ("Ask", 2),
                ("Screen", 2),
                ("Actions", 3),
            ],
        ));
        for (idx, o) in rows.iter().enumerate() {
            if idx > 0 {
                content = content.push(rule_divider(p));
            }
            let key = val_str(&o["key"]);
            let r = &o["row"];
            let q = &r["option"];
            let ticker = val_str(&r["ticker"]);
            let score = o["score"].as_f64().unwrap_or(0.0);
            let evidence = val_str(&r["evidence"]);
            let observed = fmt_dt(r["at"].as_i64().unwrap_or(0));
            let mut asks = Vec::new();
            if let Some(ask) = q["ask"].as_i64() {
                asks.push(format!("{} {}", val_str(&q["right"]),fmt_cents(ask)));
            }
            if let Some(ask) = r["stock"]["iex"]["ask"].as_i64() {
                asks.push(format!("Stock {}", fmt_cents(ask)));
            }
            let ask = if asks.is_empty() { "—".into() } else { asks.join("\n") };
            let gate = entry_status(o).to_string();

            let mut acts = column![].spacing(5);
            let mut has_act = false;
            if r["verified"].as_bool() != Some(true) && r["signals"].as_array().is_some_and(|v|v.iter().take(5).any(|x|!x.is_null())) {
                has_act = true;
                acts = acts.push(capsule_btn(
                    p,
                    "Verify",
                    BtnKind::Secondary,
                    Some(Message::VerifyRow(key.clone())),
                    true,
                ));
            }
            if actionable && r["verified"] == true && !r["stock"].is_null() {
                has_act = true;
                acts = acts.push(capsule_btn(p,"Buy stock", BtnKind::Default,
                    (!paper_busy && !halted && o["stock_requestable"]==true).then(|| Message::ConfirmOrder {
                        action: "buy_stock".into(), key: key.clone(),
                    }),true));
            }
            if actionable && !q.is_null() && r["verified"] == true {
                has_act = true;
                acts = acts.push(capsule_btn(
                    p,
                    "Buy option",
                    BtnKind::Default,
                    (!(paper_busy || halted)).then(|| Message::ConfirmOrder {
                        action: "buy".into(),
                        key: key.clone(),
                    }),
                    true,
                ));
            }
            let act_el: Element<'a, Message> = if has_act {
                acts.into()
            } else {
                text("—").size(12.5).color(p.muted).into()
            };

            content = content.push(table_row_clickable(
                p,
                vec![
                    (text(ticker).size(13).font(FONT_BOLD).color(p.ink).into(), 2),
                    (
                        row![
                            bipolar_meter(score, p),
                            signed_text(p, Some(score), 2),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(8)
                        .into(),
                        3,
                    ),
                    (text(evidence).size(12.5).color(p.ink_2).into(), 5),
                    (text(observed).size(12).font(FONT_MONO).color(p.muted).into(), 3),
                    (text(ask).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (tag_pill(p, gate.clone(), gate_tone(&gate)).into(), 2),
                    (act_el, 3),
                ],
                Message::InspectSignal(key),
            ));
        }
    }

    padded_card(
        p,
        if short { "Latest signals" } else { "Ranked observations" },
        if short {
            "One observation per symbol · Click any row to inspect"
        } else {
            "Open a row to inspect stock and option estimates, review evidence or refresh prices."
        },
        if short {
            Some(capsule_btn(p, "View all", BtnKind::Default, Some(Message::SelectTab(1)), true).into())
        } else {
            Some(
                tag_pill(
                    p,
                    format!("{} / {} symbols", rows.len(), all_rows.len()),
                    TagTone::Neutral,
                )
                .into(),
            )
        },
        content.into(),
    )
}

fn signals_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let signal_busy = s["signal_busy"].as_bool() == Some(true);
    let halted = s["book"]["halted"].as_bool() == Some(true);

    let mut head_actions = vec![capsule_btn(
        p,
        if signal_busy {
            "Generating…"
        } else {
            "Generate signals (TFT+Kronos+Chronos)"
        },
        BtnKind::Primary,
        (!signal_busy).then_some(Message::GenerateSignals),
        false,
    )
    .into()];

    if app.demo {
        head_actions.push(
            capsule_btn(p, "Advance sample", BtnKind::Default, Some(Message::TickSample), false).into(),
        );
    } else {
        head_actions.push(
            capsule_btn(
                p,
                "Upload study JSON",
                BtnKind::Secondary,
                (!signal_busy).then_some(Message::PickStudyUpload),
                false,
            )
            .into(),
        );
        head_actions.push(
            capsule_btn(p, "Import JSON", BtnKind::Default, Some(Message::PickImportBatch), false)
                .into(),
        );
        head_actions.push(
            capsule_btn(
                p,
                if halted { "Resume entries" } else { "Pause entries" },
                BtnKind::Default,
                Some(Message::TogglePause(!halted)),
                false,
            )
            .into(),
        );
    }
    head_actions.push(
        capsule_btn(p, "Export", BtnKind::Default, Some(Message::PickExportWorkspace), false).into(),
    );

    let mut col = column![page_head(
        p,
        "Signal review",
        "Check evidence, stock allocations and contract costs before placing a paper order.".into(),
        head_actions,
    )]
    .spacing(16)
    .width(Length::Fill);

    let phase = s["automation_progress"]["phase"].as_str().unwrap_or("idle");
    if !app.demo && (signal_busy || phase != "idle") {
        col = col.push(
            container(automation_drawer(app, p, false))
                .padding([12, 16])
                .width(Length::Fill)
                .style(card_style(p)),
        );
    }

    if !s["last_screen"].is_null() {
        col = col.push(screen_card(p,&s["last_screen"]));
    }
    col = col.push(signals_card(app, p, false));
    col = col.push(alpha_optimization_card(app, p));

    // Signal inputs card
    let ranks = s["rankings"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let inputs_body: Element<'a, Message> = if ranks.is_empty() {
        empty_state(
            p,
            "No data",
            "Run Generate signals or import JSON.",
            vec![],
        )
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("Ticker", 2),
                ("Legal", 1),
                ("EPS", 1),
                ("Notes", 1),
                ("Insider", 1),
                ("BDC", 1),
                ("Forecast", 1),
            ],
        )]
        .width(Length::Fill);
        for (idx, x) in ranks.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            let sigs = x["row"]["signals"].as_array();
            let get_s = |i: usize| sigs.and_then(|a| a.get(i)).and_then(|v| v.as_f64());
            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (
                        text(val_str(&x["row"]["ticker"]))
                            .size(13)
                            .font(FONT_BOLD)
                            .color(p.ink)
                            .into(),
                        2,
                    ),
                    (signed_text(p, get_s(0), 2), 1),
                    (signed_text(p, get_s(1), 2), 1),
                    (signed_text(p, get_s(2), 2), 1),
                    (signed_text(p, get_s(3), 2), 1),
                    (signed_text(p, get_s(4), 2), 1),
                    (signed_text(p, get_s(5), 2), 1),
                ],
            ));
        }
        tbl.into()
    };

    col = col.push(padded_card(
        p,
        "Signal inputs",
        "Legal, earnings, footnotes, insiders, BDC and pretrained forecast (beta-neutralized rank)",
        None,
        inputs_body,
    ));

    col.into()
}

fn alpha_optimization_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let la = &app.snapshot["latest_alpha"];
    let assets = la["assets"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let port = &la["portfolio"];
    if la.is_null() || port.is_null() || assets.is_empty() {
        let signal_busy = app.snapshot["signal_busy"].as_bool() == Some(true);
        return padded_card(
            p,
            "Beta neutralization & portfolio optimization",
            "Cross-sectional factor residualization (MktBeta, SMB, sectors) + Black-Litterman + constrained MVO",
            None,
            empty_state(
                p,
                "No optimization run yet",
                "Run Generate signals to score TFT, Kronos-small, and Chronos-Bolt-small through beta neutralization and MVO.",
                vec![capsule_btn(
                    p,
                    if signal_busy {
                        "Running models…"
                    } else {
                        "Generate signals & optimize"
                    },
                    BtnKind::Primary,
                    (!signal_busy).then_some(Message::GenerateSignals),
                    false,
                )
                .into()],
            ),
        );
    }

    let models = la["models_used"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>())
        .unwrap_or_default();
    let nb = port["net_beta"].as_f64().unwrap_or(0.0);
    let abc = port["alpha_beta_corr"].as_f64().unwrap_or(0.0);
    let sharpe = port["expected_sharpe"].as_f64().unwrap_or(0.0);
    let cov = val_str(&port["covariance_method"]);

    let summary_strip = container(
        stat_strip(
            p,
            vec![
                ("Models", models.len().to_string(), models.join(", ")),
                ("Portfolio Net Beta", format!("{nb:.4}"), "Beta-neutral MVO target".into()),
                ("Alpha-Beta Corr", format!("{abc:.4}"), "Residual orthogonality".into()),
                ("Expected Sharpe", format!("{sharpe:.2}"), format!("Annualized BL+MVO ({cov})")),
            ],
        ),
    )
    .padding([14, 18]);

    let details = la["details"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let fmt_pct = |v: Option<f64>| -> String {
        match v {
            Some(n) if n.is_finite() => format!("{:.2}%", n * 100.0),
            _ => "—".into(),
        }
    };

    let mut tbl = column![table_header(
        p,
        &[
            ("Ticker", 2),
            ("Sector", 2),
            ("Close", 2),
            ("TFT / Kronos / Chronos", 4),
            ("Mkt β", 2),
            ("SMB", 2),
            ("Alpha Pure", 2),
            ("Sigma Idio", 2),
            ("MVO Wt", 2),
            ("Target $", 2),
            ("Opt Sig", 2),
        ],
    )]
    .width(1140);

    for (idx, a) in assets.iter().enumerate() {
        if idx > 0 {
            tbl = tbl.push(rule_divider(p));
        }
        let ticker = val_str(&a["ticker"]);
        let d = details
            .iter()
            .find(|x| x["ticker"].as_str() == Some(&ticker));
        let model_str = format!(
            "{} / {} / {}",
            fmt_pct(d.and_then(|x| x["tft_r_hat_h"].as_f64())),
            fmt_pct(d.and_then(|x| x["kronos_r_hat_h"].as_f64())),
            fmt_pct(d.and_then(|x| x["chronos_r_hat_h"].as_f64())),
        );
        tbl = tbl.push(table_row_clickable(
            p,
            vec![
                (text(ticker.clone()).size(13).font(FONT_BOLD).color(p.ink).into(), 2),
                (text(val_str(&a["sector"])).size(12.5).color(p.ink_2).into(), 2),
                (text(fmt_usd_opt(a["close"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                (text(model_str).size(12).font(FONT_MONO).color(p.ink_2).into(), 4),
                (signed_text(p, a["mkt_beta"].as_f64(), 2), 2),
                (signed_text(p, a["smb_exposure"].as_f64(), 2), 2),
                (signed_text(p, a["alpha_pure"].as_f64(), 3), 2),
                (text(fmt_pct(a["sigma_idio_daily"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(fmt_pct(a["opt_weight"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                (text(fmt_usd_opt(a["target_dollars"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                (signed_text(p, a["option_signal"].as_f64(), 2), 2),
            ],
            Message::InspectAlpha(ticker),
        ));
    }

    let hscroll = scrollable(tbl)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(6).scroller_width(6),
        ))
        .style(glass_scrollable_style(p));

    let factors = port["factor_columns"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    let gross = port["gross_exposure"].as_f64().unwrap_or(0.0) * 100.0;
    let net = port["net_exposure"].as_f64().unwrap_or(0.0) * 100.0;
    let act_pos = port["active_positions"].as_u64().unwrap_or(0);

    padded_card(
        p,
        "Beta neutralization & portfolio optimization",
        format!("Factors: {factors} · Gross {gross:.1}% · Net {net:.1}% · {act_pos} active"),
        Some(tag_pill(p, fmt_dt(la["as_of"].as_i64().unwrap_or(0)), TagTone::Neutral).into()),
        column![summary_strip, hscroll].width(Length::Fill).into(),
    )
}

/* ---------- Tab 2: Alpaca Paper ---------- */

fn alerts_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a,Message> {
    let s=&app.snapshot;
    let mut body=column![].spacing(10);
    let issues=s["paper_issues"].as_array().map(Vec::as_slice).unwrap_or_default();
    for issue in issues {
        body=body.push(alert_box(p,AlertTone::Warn,val_str(issue)));
    }
    let rows=s["paper_alerts"].as_array().map(Vec::as_slice).unwrap_or_default();
    if issues.is_empty() && rows.is_empty() {
        body=body.push(text("No paper alerts recorded.").size(13).color(p.muted));
    }
    for alert in rows.iter().take(6) {
        body=body.push(rule_divider(p)).push(
            row![
                text(fmt_dt(alert["at"].as_i64().unwrap_or(0))).size(12).color(p.muted),
                text(val_str(&alert["message"])).size(13).color(p.ink).width(Length::Fill),
                text(val_str(&alert["delivery"])).size(12).color(p.muted)
            ].spacing(14));
    }
    padded_card(p,"Paper alerts","Current issues and recent notifications. Check Alpaca for final order status.",None,container(body).padding([14,18]).into())
}

fn broker_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let paper = &s["paper"];
    let head = page_head(
        p,
        "Alpaca Paper",
        if !paper.is_null() {
            format!("Broker snapshot · {}", fmt_dt(paper["synced"].as_i64().unwrap_or(0)))
        } else {
            "Order and fill records come directly from Alpaca.".into()
        },
        vec![
            sync_button(app, p),
            capsule_btn(
                p,
                "Settings",
                BtnKind::Default,
                (!app.demo).then_some(Message::SelectTab(8)),
                true,
            )
            .into(),
        ],
    );

    if paper.is_null() {
        return column![head, checks_card(app, p), positions_card(app, p),alerts_card(app,p)]
            .spacing(16)
            .width(Length::Fill)
            .into();
    }

    let kpis = stat_strip(
        p,
        vec![
            (
                "Equity",
                fmt_usd_opt(val_f64(&paper["account"]["equity"])),
                val_str(&paper["account"]["status"]),
            ),
            (
                "Cash",
                fmt_usd_opt(val_f64(&paper["account"]["cash"])),
                "Paper cash".into(),
            ),
            (
                "Buying power",
                fmt_usd_opt(val_f64(&paper["account"]["buying_power"])),
                "Broker limit".into(),
            ),
            (
                "Market",
                if paper["clock"]["is_open"].as_bool() == Some(true) {
                    "Open".into()
                } else {
                    "Closed".into()
                },
                if paper["blocked"].as_bool() == Some(true) {
                    "Orders unresolved".into()
                } else {
                    "No order block".into()
                },
            ),
        ],
    );

    let mut col = column![head, kpis].spacing(16).width(Length::Fill);

    if let Some(unres) = paper["unresolved"].as_array().filter(|a| !a.is_empty()) {
        let joined = unres
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        col = col.push(alert_box(
            p,
            AlertTone::Warn,
            format!("Unconfirmed order IDs · {joined} · Reconcile in Alpaca before resuming."),
        ));
    }

    col = col.push(positions_card(app, p)).push(alerts_card(app,p));

    // Orders table
    let orders = paper["orders"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let orders_body: Element<'a, Message> = if orders.is_empty() {
        empty_state(
            p,
            "No orders",
            "Accepted orders remain open until Alpaca updates their status.",
            vec![],
        )
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("Symbol", 3),
                ("Side", 1),
                ("Qty", 1),
                ("Limit", 2),
                ("Filled", 1),
                ("Avg price", 2),
                ("Status", 2),
                ("Client ID", 3),
            ],
        )]
        .width(960);
        for (idx, o) in orders.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (text(val_str(&o["symbol"])).size(13).font(FONT_BOLD).color(p.ink).into(), 3),
                    (text(val_str(&o["side"])).size(12.5).color(p.ink_2).into(), 1),
                    (text(val_str(&o["qty"])).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 1),
                    (text(fmt_usd_opt(val_f64(&o["limit_price"]))).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (text(val_str(&o["filled_qty"])).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 1),
                    (text(fmt_usd_opt(val_f64(&o["filled_avg_price"]))).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (tag_pill(p, val_str(&o["status"]), TagTone::Neutral).into(), 2),
                    (text(val_str(&o["client_order_id"])).size(11.5).font(FONT_MONO).color(p.muted).into(), 3),
                ],
            ));
        }
        scrollable(tbl)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(6).scroller_width(6),
            ))
            .style(glass_scrollable_style(p))
            .into()
    };

    col = col.push(padded_card(
        p,
        "Orders",
        "Recent broker history and open orders",
        None,
        orders_body,
    ));

    // Fills table
    let fills = paper["fills"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let fills_body: Element<'a, Message> = if fills.is_empty() {
        empty_state(
            p,
            "No fills",
            "DeepGreen never assumes an order was filled.",
            vec![],
        )
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("Time", 3),
                ("Instrument", 3),
                ("Side", 1),
                ("Qty", 1),
                ("Price", 2),
                ("Order ID", 3),
            ],
        )]
        .width(920);
        for (idx, x) in fills.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (text(val_str(&x["transaction_time"])).size(12).font(FONT_MONO).color(p.muted).into(), 3),
                    (text(val_str(&x["symbol"])).size(13).font(FONT_BOLD).color(p.ink).into(), 3),
                    (text(val_str(&x["side"])).size(12.5).color(p.ink_2).into(), 1),
                    (text(val_str(&x["qty"])).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 1),
                    (text(fmt_usd_opt(val_f64(&x["price"]))).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (text(val_str(&x["order_id"])).size(11.5).font(FONT_MONO).color(p.muted).into(), 3),
                ],
            ));
        }
        scrollable(tbl)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(6).scroller_width(6),
            ))
            .style(glass_scrollable_style(p))
            .into()
    };

    col = col.push(padded_card(
        p,
        "Fill activity",
        "Most recent 100 broker fills",
        None,
        fills_body,
    ));

    col.into()
}

/* ---------- Tab 3: Filings ---------- */

fn filings_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let sec_busy = s["sec_busy"].as_bool() == Some(true);
    let edgar_on = s["config"]["edgar"].as_bool() == Some(true);

    let head = page_head(
        p,
        "SEC filings",
        "Public submissions and evidence reviews for the monitored issuers.".into(),
        vec![
            capsule_btn(
                p,
                if sec_busy { "Checking…" } else { "Check SEC" },
                BtnKind::Primary,
                (!sec_busy && edgar_on && !app.demo).then_some(Message::RunJob("sec".into())),
                false,
            )
            .into(),
            capsule_btn(
                p,
                "Edit watchlist",
                BtnKind::Default,
                (!app.demo).then_some(Message::SelectTab(8)),
                true,
            )
            .into(),
        ],
    );

    let filings = s["filings"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let body: Element<'a, Message> = if filings.is_empty() {
        empty_state(
            p,
            "No SEC records yet",
            "Enable SEC monitoring in Settings to collect filings for the signal watchlist.",
            if app.demo {
                vec![]
            } else {
                vec![capsule_btn(p, "Configure", BtnKind::Default, Some(Message::SelectTab(8)), false).into()]
            },
        )
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("Issuer", 4),
                ("Form", 2),
                ("Filed", 2),
                ("Items", 2),
                ("Source", 3),
            ],
        )]
        .width(Length::Fill);
        for (idx, f) in filings.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            let link = val_str(&f["link"]);
            let id = val_str(&f["id"]);
            let items = if let Some(arr) = f["items"].as_array() {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                val_str(&f["items"])
            };
            let src_btn = button(text(id).size(12.5).font(FONT_MONO))
                .padding([4, 8])
                .on_press(Message::OpenExternalUrl(link))
                .style(link_button_style(p));

            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (text(val_str(&f["issuer"])).size(13).color(p.ink).into(), 4),
                    (tag_pill(p, val_str(&f["type"]), TagTone::Neutral).into(), 2),
                    (text(val_str(&f["filed"])).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (text(items).size(12.5).color(p.muted).into(), 2),
                    (src_btn.into(), 3),
                ],
            ));
        }
        tbl.into()
    };

    let mut col = column![head].spacing(16).width(Length::Fill);
    if !app.demo {
        col = col.push(archive_card(app, p));
    }
    col = col.push(padded_card(
        p,
        "Recent records",
        "Up to 60 records ordered by first local observation.",
        None,
        body,
    ));
    col = col.push(logs_card(app, p, 3));
    col.into()
}

fn archive_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let a = &s["archive"];
    let archive_on = s["config"]["archive"].as_bool() == Some(true);
    let follow = s["config"]["follow_watchlist"].as_bool() == Some(true);

    let mut content = column![].spacing(10).width(Length::Fill);

    if follow {
        let u = &a["universe"];
        if u.is_null() {
            content = content.push(
                text("Automatic CIK matching runs on the next SEC check.")
                    .size(12.5)
                    .color(p.muted),
            );
        } else {
            let resolved = u["resolved"].as_u64().unwrap_or(0);
            let selected = u["selected"].as_u64().unwrap_or(0);
            let source = val_str(&u["source"]);
            let dir_at = u["directory_at"].as_i64().unwrap_or(0);
            let sel_at = u["selected_at"].as_i64().unwrap_or(0);
            content = content.push(
                text(format!(
                    "{resolved} of {selected} forecast symbols matched · {source} directory {} · Screen {}",
                    fmt_dt(dir_at),
                    fmt_dt(sel_at)
                ))
                .size(12.5)
                .color(p.ink_2),
            );
            if let Some(fo) = u["filing_only"].as_object() {
                if !fo.is_empty() {
                    let list = fo
                        .iter()
                        .map(|(tk, cik)| format!("{tk} ({})", cik.as_str().unwrap_or("—")))
                        .collect::<Vec<_>>()
                        .join(", ");
                    content = content.push(
                        text(format!("Filing history only · {list}"))
                            .size(12)
                            .color(p.muted),
                    );
                }
            }
            for (field, prefix) in [
                ("missing", "Missing CIK · "),
                ("ambiguous", "Multiple CIKs · "),
                ("overrides", "Manual overrides · "),
            ] {
                if let Some(arr) = u[field].as_array() {
                    if !arr.is_empty() {
                        let list = arr
                            .iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        if !list.is_empty() {
                            content = content.push(
                                text(format!("{prefix}{list}"))
                                    .size(12)
                                    .color(p.muted),
                            );
                        }
                    }
                }
            }
        }
    }

    let issuers = a["issuers"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let mapped = a["mapped"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    if !issuers.is_empty() {
        let cov_label = format!(
            "{} {} unique CIKs · {} mapped securities",
            if app.issuer_coverage_open { "▾" } else { "▸" },
            issuers.len(),
            mapped.len()
        );
        content = content.push(
            button(text(cov_label).size(12.5).font(FONT_SEMIBOLD))
                .padding([6, 12])
                .on_press(Message::ToggleIssuerCoverage)
                .style(glass_button_style(p, BtnKind::Default)),
        );
        if app.issuer_coverage_open {
            let mut cov_col = column![].spacing(8).width(Length::Fill);
            if !mapped.is_empty() {
                let mut tbl = column![table_header(p, &[("Ticker", 2), ("CIK", 3)])].width(Length::Fill);
                for (idx, pair) in mapped.iter().enumerate() {
                    if idx > 0 {
                        tbl = tbl.push(rule_divider(p));
                    }
                    let tk = pair[0].as_str().unwrap_or("—").to_string();
                    let cik = pair[1].as_str().unwrap_or("—").to_string();
                    tbl = tbl.push(table_row_static(
                        p,
                        vec![
                            (text(tk).size(12.5).font(FONT_BOLD).color(p.ink).into(), 2),
                            (text(cik).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 3),
                        ],
                    ));
                }
                cov_col = cov_col.push(tbl);
            }
            if let Some(ciks) = s["config"]["ciks"].as_array() {
                if !ciks.is_empty() {
                    let extra = ciks
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    if !extra.is_empty() {
                        cov_col = cov_col.push(
                            text(format!("Additional CIKs · {extra}"))
                                .size(12)
                                .color(p.muted),
                        );
                    }
                }
            }
            content = content.push(
                container(cov_col)
                    .width(Length::Fill)
                    .padding([10, 12])
                    .style(well_style(p, 12.0)),
            );
        }
    }

    let filings_n = a["filings"].as_u64().unwrap_or(0);
    let docs_n = a["documents"].as_u64().unwrap_or(0);
    let pending_n = a["pending"].as_u64().unwrap_or(0);
    let retrying_n = a["retrying"].as_u64().unwrap_or(0);
    let reviews_n = a["reviews"].as_u64().unwrap_or(0);
    content = content.push(
        row![
            tag_pill(p, format!("{filings_n} filings"), TagTone::Neutral),
            tag_pill(p, format!("{docs_n} documents"), TagTone::Neutral),
            tag_pill(p, format!("{pending_n} queued"), TagTone::Neutral),
            tag_pill(
                p,
                format!("{retrying_n} retrying"),
                if retrying_n > 0 { TagTone::Warn } else { TagTone::Neutral },
            ),
            tag_pill(p, format!("{reviews_n} reviews"), TagTone::Neutral),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );

    let panels_n = a["panels"].as_u64().unwrap_or(0);
    let meas_n = a["measurements"].as_u64().unwrap_or(0);
    let wait_n = a["waiting"].as_u64().unwrap_or(0);
    let gaps_n = a["gaps"].as_u64().unwrap_or(0);
    content = content.push(
        text(format!(
            "{panels_n} frozen sessions · {meas_n} outcomes · {wait_n} pending · {gaps_n} missing"
        ))
        .size(12.5)
        .color(p.ink_2),
    );

    if let Some(missed) = a["missed"].as_array() {
        if !missed.is_empty() {
            let list = missed
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            if !list.is_empty() {
                content = content.push(
                    text(format!("Missed sessions · {list}"))
                        .size(12)
                        .color(p.warn),
                );
            }
        }
    }

    if let Some(retries) = a["retries"].as_array() {
        for r in retries {
            let rk = val_str(&r["key"]);
            let rerr = val_str(&r["error"]);
            let rat = fmt_dt(r["retry"].as_i64().unwrap_or(0));
            content = content.push(
                text(format!("{rk} · {rerr} · Retry {rat}"))
                    .size(12)
                    .color(p.warn),
            );
        }
    }

    let last_cap = &a["last_capture"];
    if !last_cap.is_null() {
        let cap_at = fmt_dt(last_cap["at"].as_i64().unwrap_or(0));
        let fresh = last_cap["fresh"].as_u64().unwrap_or(0);
        let req = last_cap["requested"].as_u64().unwrap_or(0);
        content = content.push(
            text(format!("Last IEX sample {cap_at} · {fresh} of {req} fresh"))
                .size(12)
                .color(p.muted),
        );
    }

    if let Some(cap_feeds) = s["prospective_capture"]["by_feed"].as_object() {
        for (feed_name, fs) in cap_feeds {
            let entry_n = fs["entry_window_30_60_dte"].as_u64().unwrap_or(0);
            let qual_n = fs["quality_qualified"].as_u64().unwrap_or(0);
            let fit_n = fs["fits_10_dollar_qualified"].as_u64().unwrap_or(0);
            let sel_n = fs["selected_symbol_side_passes"].as_u64().unwrap_or(0);
            let sel_fit = fs["selected_fits_10_dollar"].as_u64().unwrap_or(0);
            content = content.push(
                text(format!(
                    "Quote capture ({}) · {entry_n} in 30–60d · {qual_n} qualified · {fit_n} fit $10 (≤ $0.09) · {sel_fit}/{sel_n} selected fit $10",
                    feed_name.to_uppercase()
                ))
                .size(12)
                .color(p.ink_2),
            );
        }
    }
    let baseline_n = s["baseline_features"].as_u64().unwrap_or(0);
    if baseline_n > 0 {
        content = content.push(
            text(format!("February baseline features archived · {baseline_n} rows"))
                .size(12)
                .color(p.muted),
        );
    }

    content = content.push(
        row![
            capsule_btn(
                p,
                "Review queue",
                BtnKind::Primary,
                Some(Message::OpenArchiveQueue {
                    all: false,
                    offset: 0,
                }),
                false,
            ),
            capsule_btn(
                p,
                "All documents",
                BtnKind::Default,
                Some(Message::OpenArchiveQueue {
                    all: true,
                    offset: 0,
                }),
                false,
            ),
            capsule_btn(p, "Run baselines", BtnKind::Default, Some(Message::RunBaselines), false),
            capsule_btn(p, "Back up now", BtnKind::Default, Some(Message::RunBackup), false),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );

    let sources = a["sources"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    if !sources.is_empty() {
        let err_count = sources
            .iter()
            .filter(|src| src["error"].as_str().is_some_and(|e| !e.is_empty()))
            .count();
        let src_btn_lbl = format!(
            "{} Source checks · {err_count} errors",
            if app.archive_sources_open { "▾" } else { "▸" }
        );
        content = content.push(rule_divider(p));
        content = content.push(
            button(text(src_btn_lbl).size(12.5).font(FONT_SEMIBOLD))
                .padding([6, 12])
                .on_press(Message::ToggleArchiveSources)
                .style(glass_button_style(p, BtnKind::Default)),
        );
        if app.archive_sources_open {
            let mut stbl = column![table_header(
                p,
                &[
                    ("Source", 3),
                    ("Checked", 3),
                    ("Last success", 3),
                    ("Status", 3),
                ],
            )]
            .width(Length::Fill);
            for (idx, src) in sources.iter().enumerate() {
                if idx > 0 {
                    stbl = stbl.push(rule_divider(p));
                }
                let serr = src["error"].as_str().filter(|e| !e.is_empty());
                let status_pill: Element<'a, Message> = match serr {
                    Some(e) => tag_pill(p, e.to_string(), TagTone::Warn).into(),
                    None => tag_pill(p, "OK", TagTone::Pos).into(),
                };
                stbl = stbl.push(table_row_static(
                    p,
                    vec![
                        (text(val_str(&src["source"])).size(12.5).font(FONT_SEMIBOLD).color(p.ink).into(), 3),
                        (text(fmt_dt(src["attempt"].as_i64().unwrap_or(0))).size(12).font(FONT_MONO).color(p.muted).into(), 3),
                        (text(fmt_dt(src["success"].as_i64().unwrap_or(0))).size(12).font(FONT_MONO).color(p.ink_2).into(), 3),
                        (status_pill, 3),
                    ],
                ));
            }
            content = content.push(stbl);
        }
    }

    padded_card(
        p,
        "Evidence archive",
        if archive_on {
            "Ten-minute SEC checks · daily backups · review required"
        } else {
            "Enable document collection in Settings"
        },
        None,
        container(content).padding([16, 20]).into(),
    )
}

/* ---------- Tab 4: Research ---------- */

fn research_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let res = &s["research"];
    let tests = res["tests"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let comp_elig = tests.get(6).and_then(|x| x["eligible"].as_i64()).unwrap_or(0);
    let comp_n = tests.get(6).and_then(|x| x["n"].as_i64()).unwrap_or(0);
    let busy = s["llm_busy"] == true;
    let latest = &s["agent_activity"]["latest"];
    let research_running = busy && latest["kind"].as_str() == Some("research");

    let head = page_head(
        p,
        "Weekend research",
        "First verified observation per symbol and UTC date. Three-session outcomes are supplied separately.".into(),
        vec![
            capsule_btn(p, "Open backtest", BtnKind::Default, Some(Message::SelectTab(5)), true).into(),
            capsule_btn(
                p,
                if research_running { "Reviewing…" } else { "Run weekend review" },
                BtnKind::Default,
                (!busy).then(|| Message::RunJob("research".into())),
                false,
            )
            .into(),
            capsule_btn(p, "Agent review", BtnKind::Default, Some(Message::SelectTab(6)), true).into(),
            capsule_btn(p, "Export results", BtnKind::Primary, Some(Message::PickExportWorkspace), false).into(),
        ],
    );

    let mut tbl = column![table_header(
        p,
        &[
            ("Signal family", 3),
            ("Observations", 2),
            ("Matched", 2),
            ("IC dates", 2),
            ("Mean IC", 2),
            ("Spread dates", 2),
            ("Spread (bp)", 2),
        ],
    )]
    .width(Length::Fill);

    for (idx, x) in tests.iter().enumerate() {
        if idx > 0 {
            tbl = tbl.push(rule_divider(p));
        }
        tbl = tbl.push(table_row_static(
            p,
            vec![
                (text(val_str(&x["name"])).size(13).font(FONT_SEMIBOLD).color(p.ink).into(), 3),
                (text(x["eligible"].as_i64().unwrap_or(0).to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(x["n"].as_i64().unwrap_or(0).to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(x["dates"].as_i64().unwrap_or(0).to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                (signed_text(p, x["ic"].as_f64(), 3), 2),
                (text(x["spread_dates"].as_i64().unwrap_or(0).to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                (signed_text(p, x["spread"].as_f64(), 1), 2),
            ],
        ));
    }
    let hint = container(
        text("IC requires three distinct observations and variation. Spreads use at least five names. Neither statistic measures option profits.")
            .size(12)
            .color(p.muted),
    )
    .width(Length::Fill)
    .padding([12, 18])
    .style(move |_| container::Style {
        background: Some(Background::Color(p.well)),
        ..container::Style::default()
    });

    let evidence_card = padded_card(
        p,
        "Cross-sectional evidence",
        "Daily Spearman correlation and top-minus-bottom spread against supplied peer-relative returns.",
        None,
        column![tbl, rule_divider(p), hint].width(Length::Fill).into(),
    );

    let quality_card = padded_card(
        p,
        "Data quality",
        "Verification & outcome coverage",
        None,
        container(
            column![
                kpi_row(
                    p,
                    "Total rows",
                    tag_pill(p, res["rows"].as_i64().unwrap_or(0).to_string(), TagTone::Neutral).into(),
                ),
                rule_divider(p),
                kpi_row(
                    p,
                    "Verified study dates",
                    tag_pill(p, res["dates"].as_i64().unwrap_or(0).to_string(), TagTone::Neutral).into(),
                ),
                rule_divider(p),
                kpi_row(
                    p,
                    "Missing outcomes",
                    tag_pill(p, (comp_elig - comp_n).to_string(), TagTone::Warn).into(),
                ),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let review_card = padded_card(
        p,
        "Review before promotion",
        "Section 8 research boundaries",
        None,
        container(
            text("Inspect missing data, event timestamps, losing trades and quote coverage. Compare results across independent periods. No model can change paper controls.")
                .size(13)
                .color(p.ink_2),
        )
        .padding([16, 20])
        .into(),
    );

    let mut page = column![head].spacing(16).width(Length::Fill);
    if latest["kind"].as_str() == Some("research") {
        page = page.push(
            container(agent_progress_drawer(app, p, false))
                .padding([12, 16])
                .width(Length::Fill)
                .style(card_style(p)),
        );
    }
    page
        .push(evidence_card)
        .push(
            row![
                container(quality_card).width(Length::FillPortion(1)),
                container(review_card).width(Length::FillPortion(1)),
            ]
            .spacing(16)
            .width(Length::Fill),
        )
        .into()
}

/* ---------- Tab 5: Backtest ---------- */

fn labeled_input<'a>(
    p: GlassPalette,
    label: &'a str,
    val: &'a str,
    placeholder: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    column![
        text(label).size(12).color(p.muted),
        text_input(placeholder, val)
            .on_input(on_input)
            .padding([8, 10])
            .size(13)
            .style(glass_input_style(p, 11.0)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1))
    .into()
}

fn backtest_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let mut head_actions = vec![capsule_btn(
        p,
        if app.bt_busy { "Running…" } else { "Run sample" },
        BtnKind::Primary,
        (!app.bt_busy).then_some(Message::RunBacktest("sample".into())),
        false,
    )
    .into()];
    if !app.demo {
        head_actions.push(
            capsule_btn(
                p,
                "Run workspace",
                BtnKind::Default,
                (!app.bt_busy).then_some(Message::RunBacktest("workspace".into())),
                false,
            )
            .into(),
        );
    }
    head_actions.push(
        capsule_btn(
            p,
            "Upload JSON",
            BtnKind::Default,
            (!app.bt_busy).then_some(Message::PickBacktestUpload),
            false,
        )
        .into(),
    );
    head_actions.push(
        capsule_btn(
            p,
            "Verify sample",
            BtnKind::Default,
            (!app.bt_busy).then_some(Message::VerifyBacktest),
            false,
        )
        .into(),
    );
    if app.bt_report.is_some() {
        head_actions.push(
            capsule_btn(p, "Export report", BtnKind::Default, Some(Message::PickExportBacktest), false)
                .into(),
        );
    }

    let head = page_head(
        p,
        "Historical backtest",
        "Compare capped and uncapped simulations without changing Paper settings.".into(),
        head_actions,
    );

    let variants = app.snapshot["variants_tried"].as_u64().unwrap_or(0);
    let bt = &app.bt_form;
    let feeds: &'static [&'static str] = &["any", "indicative", "confirmed", "synthetic"];
    let feed_picker = column![
        text("Quote feed").size(12).color(p.muted),
        pick_list(feeds, Some(bt.feed_filter.as_str()), |v| {
            Message::UpdateBtForm(BtFormField::FeedFilter(v.to_string()))
        })
        .padding([8, 10])
        .text_size(13)
        .width(Length::Fill)
        .style(glass_pick_list_style(p))
        .menu_style(glass_menu_style(p)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1));

    let preview = match bt.to_config() {
        Ok(cfg) => {
            let cash = cfg.starting_cash_cents;
            let budget = cfg.capped_entry_budget(cash, cash);
            let premium = (budget - cfg.reserve_cents).min(cash - cfg.fee_cents_per_contract);
            if premium < 100 {
                format!("Opening budget {} · No standard contract fits after the reserve and cash checks.", fmt_cents(budget))
            } else {
                format!(
                    "Capped ledger at start · {} per entry · {} available for premium · Max ask {} per share",
                    fmt_cents(budget), fmt_cents(premium), fmt_cents(premium / 100),
                )
            }
        }
        Err(message) => message,
    };
    let bt_form_card = padded_card(
        p,
        "Replay parameters & controls",
        preview,
        Some(
            tag_pill(
                p,
                format!("Variants tried: {variants}"),
                if variants > 1 { TagTone::Warn } else { TagTone::Neutral },
            )
            .into(),
        ),
        container(
            column![
                row![
                    labeled_input(p, "Cap ($)", &bt.cap_dollars, "500", |s| Message::UpdateBtForm(BtFormField::Cap(s))),
                    labeled_input(p, "Start cash ($)", &bt.starting_cash_dollars, "500", |s| Message::UpdateBtForm(BtFormField::StartCash(s))),
                    labeled_input(p, "Entry budget (%)", &bt.budget_percent, "0.1–100", |s| Message::UpdateBtForm(BtFormField::BudgetPercent(s))),
                    labeled_input(p, "Reserve ($)", &bt.reserve_dollars, "0–1,000", |s| Message::UpdateBtForm(BtFormField::ReserveDollars(s))),
                    labeled_input(p, "Max positions", &bt.max_open_positions, "1–50", |s| Message::UpdateBtForm(BtFormField::MaxPositions(s))),
                ]
                .spacing(10),
                row![
                    labeled_input(p, "Hold sessions", &bt.hold_sessions, "3", |s| Message::UpdateBtForm(BtFormField::HoldSessions(s))),
                    labeled_input(p, "Delay (sec)", &bt.approval_delay_secs, "0", |s| Message::UpdateBtForm(BtFormField::DelaySecs(s))),
                    labeled_input(p, "Spread mult", &bt.spread_multiplier, "1.0", |s| Message::UpdateBtForm(BtFormField::SpreadMult(s))),
                    labeled_input(p, "Fee / ctr ($)", &bt.fee_dollars, "0.65", |s| Message::UpdateBtForm(BtFormField::FeeDollars(s))),
                ]
                .spacing(10),
                row![
                    labeled_input(p, "Random ctrls", &bt.random_controls, "1000", |s| Message::UpdateBtForm(BtFormField::RandomCtrls(s))),
                    labeled_input(p, "Bootstrap", &bt.bootstrap_iters, "1000", |s| Message::UpdateBtForm(BtFormField::Bootstrap(s))),
                    labeled_input(p, "Data cost ($)", &bt.research_expense_dollars, "0", |s| Message::UpdateBtForm(BtFormField::ResearchCost(s))),
                    feed_picker,
                ]
                .spacing(10),
            ]
            .spacing(12),
        )
        .padding([16, 20])
        .into(),
    );

    let mut page = column![head, bt_form_card].spacing(16).width(Length::Fill);

    if let Some(r) = &app.bt_report {
        page = page.push(backtest_report_sections(app, r, p));
    } else {
        page = page.push(padded_card(
            p,
            "No backtest loaded yet",
            "Simulated fills stay isolated from Alpaca Paper.",
            None,
            empty_state(
                p,
                "Run the point-in-time historical engine",
                "Run the built-in 16-session sample dataset (covering versioned filings, withdrawals, ticker renames, corporate actions, and $500 cap vs uncapped contracts) or upload your own BacktestDataset JSON.",
                vec![capsule_btn(
                    p,
                    "Run sample backtest",
                    BtnKind::Primary,
                    (!app.bt_busy).then_some(Message::RunBacktest("sample".into())),
                    false,
                )
                .into()],
            ),
        ));
    }

    page = page.push(scenario_calculator_card(app, p));

    if let Some(runs) = app.snapshot["backtest_runs"].as_array().filter(|a| !a.is_empty()) {
        let mut tbl = column![table_header(
            p,
            &[
                ("Run ID", 3),
                ("Dataset", 4),
                ("When", 3),
                ("Capped", 2),
                ("Uncapped", 2),
                ("Chronology", 2),
                ("", 1),
            ],
        )]
        .width(Length::Fill);
        for (idx, x) in runs.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            let id = val_str(&x["id"]);
            let pass = x["chronology_passed"].as_bool() == Some(true);
            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (text(id.clone()).size(12).font(FONT_MONO).color(p.ink).into(), 3),
                    (text(val_str(&x["dataset_name"])).size(12.5).color(p.ink_2).into(), 4),
                    (text(fmt_dt(x["created_at"].as_i64().unwrap_or(0))).size(12).font(FONT_MONO).color(p.muted).into(), 3),
                    (
                        text(format!(
                            "{} ({})",
                            fmt_cents(x["capped_net_cents"].as_i64().unwrap_or(0)),
                            x["capped_trades"].as_u64().unwrap_or(0)
                        ))
                        .size(12.5)
                        .font(FONT_MONO)
                        .color(p.ink)
                        .into(),
                        2,
                    ),
                    (
                        text(format!(
                            "{} ({})",
                            fmt_cents(x["uncapped_net_cents"].as_i64().unwrap_or(0)),
                            x["uncapped_trades"].as_u64().unwrap_or(0)
                        ))
                        .size(12.5)
                        .font(FONT_MONO)
                        .color(p.ink)
                        .into(),
                        2,
                    ),
                    (
                        tag_pill(
                            p,
                            if pass { "PASS" } else { "FAIL" },
                            if pass { TagTone::Pos } else { TagTone::Bad },
                        )
                        .into(),
                        2,
                    ),
                    (
                        capsule_btn(p, "Load", BtnKind::Default, Some(Message::LoadBacktest(id)), true).into(),
                        1,
                    ),
                ],
            ));
        }
        page = page.push(padded_card(
            p,
            "Saved workspace backtest runs",
            "Isolated from Alpaca Paper orders and fills.",
            None,
            tbl.into(),
        ));
    }

    page.into()
}

fn equity_series(
    ledger: &crate::backtest::PortfolioLedgerSummary,
    markers: &mut Vec<glass::TradeMarker>,
) -> Vec<EquitySample> {
    let points: Vec<_> = ledger
        .equity_curve
        .iter()
        .map(|pt| EquitySample {
            at: pt.at,
            ret_pct: (pt.equity_cents - ledger.starting_cash_cents) as f64
                / ledger.starting_cash_cents.max(1) as f64
                * 100.0,
        })
        .collect();
    for (trade_index, trade) in ledger.trades.iter().enumerate() {
        let mut mark = |at, buy| {
            markers.push(glass::TradeMarker {
                at,
                ret_pct: glass::return_at(&points, at).unwrap_or_default(),
                buy,
                capped: ledger.capped,
                trade_index,
            });
        };
        mark(trade.entry_at, true);
        // An end-of-window mark or an expiration settlement is not a sale.
        if let Some(at) = trade.exit_at.filter(|_| trade.exit_reason != "expiration") {
            mark(at, false);
        }
    }
    points
}

fn fill_description(marker: &glass::TradeMarker, trade: &crate::backtest::SimTrade) -> String {
    let ledger = if marker.capped { "Capped" } else { "Uncapped" };
    let (side, price, extra) = if marker.buy {
        (
            "Buy",
            trade.entry_ask_cents,
            format!("Premium {}", fmt_cents(trade.entry_debit_cents)),
        )
    } else {
        (
            "Sell",
            trade.exit_bid_cents,
            format!(
                "Net {} · {}",
                fmt_cents(trade.net_pnl_cents),
                trade.exit_reason.replace('_', " ")
            ),
        )
    };
    format!(
        "{} · {ledger} #{} · {side} {} × {}\n{} @ {} · {extra}",
        fmt_dt(marker.at),
        trade.seq,
        trade.contracts,
        trade.ticker,
        trade.option_symbol,
        fmt_cents(price),
    )
}

fn backtest_report_sections<'a>(
    app: &'a DesktopApp,
    r: &'a BacktestReport,
    p: GlassPalette,
) -> Element<'a, Message> {
    let c = &r.capped_ledger;
    let u = &r.uncapped_ledger;
    let rc = &r.random_controls;
    let chk = &r.chronology;

    let mut col = column![].spacing(16).width(Length::Fill);

    let short_hash: String = chk.prefix_hash.chars().take(16).collect();
    col = col.push(alert_box(
        p,
        if chk.passed { AlertTone::Ok } else { AlertTone::Error },
        format!(
            "Chronology prefix-invariance: {} · Cutoff {} · {} decisions, {} intents · SHA-256 {}",
            if chk.passed { "PASS" } else { "FAIL" },
            fmt_dt(chk.cutoff),
            chk.checked_decisions,
            chk.checked_intents,
            short_hash
        ),
    ));

    if !r.warnings.is_empty() {
        let joined = r
            .warnings
            .iter()
            .map(|w| format!("• {w}"))
            .collect::<Vec<_>>()
            .join("\n");
        col = col.push(alert_box(p, AlertTone::Warn, joined));
    }

    let p_str = rc
        .capped_p_value
        .map(|v| format!("p={v:.3}"))
        .unwrap_or_else(|| "—".into());
    let pct_str = rc
        .capped_percentile
        .map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "—".into());
    let up_str = rc
        .uncapped_p_value
        .map(|v| format!("{v:.3}"))
        .unwrap_or_else(|| "—".into());

    let kpis = stat_strip(
        p,
        vec![
            (
                "Capped Net P&L",
                fmt_cents(c.net_pnl_cents),
                format!(
                    "{:.2}% · {} fills · DD {}",
                    c.total_return_pct,
                    c.trade_count,
                    fmt_cents(c.max_drawdown_cents)
                ),
            ),
            (
                "Uncapped Net P&L",
                fmt_cents(u.net_pnl_cents),
                format!(
                    "{:.2}% · {} fills · DD {}",
                    u.total_return_pct,
                    u.trade_count,
                    fmt_cents(u.max_drawdown_cents)
                ),
            ),
            (
                "Random controls",
                p_str,
                format!("N={} · Capped pct {} · Uncap p={}", rc.iterations, pct_str, up_str),
            ),
            (
                "Combined ex-research",
                fmt_cents(r.combined_capped_net_cents),
                format!(
                    "Uncapped {} · Cost {}",
                    fmt_cents(r.combined_uncapped_net_cents),
                    fmt_cents(r.research_expense_cents)
                ),
            ),
        ],
    );
    col = col.push(kpis);

    // Dual Ledger & Interactive Equity Curve + Funnel
    let mut markers = Vec::new();
    let c_pts = equity_series(c, &mut markers);
    let u_pts = equity_series(u, &mut markers);
    let mut details = column![].spacing(3);
    let hover_txt = match &app.eq_hover {
        Some(hover) => {
            for marker in &hover.trades {
                let ledger = if marker.capped { c } else { u };
                if let Some(trade) = ledger.trades.get(marker.trade_index) {
                    details = details.push(
                        text(fill_description(marker, trade))
                            .size(12)
                            .font(FONT_MONO)
                            .color(if marker.buy { p.pos } else { p.neg }),
                    );
                }
            }
            let (at, cp, up) = (hover.at, hover.capped, hover.uncapped);
            let c_str = cp
                .map(|v| format!("  ·  Capped {}{v:.2}%", if v >= 0.0 { "+" } else { "" }))
                .unwrap_or_default();
            let u_str = up
                .map(|v| format!("  ·  Uncapped {}{v:.2}%", if v >= 0.0 { "+" } else { "" }))
                .unwrap_or_default();
            format!("{}{c_str}{u_str}", fmt_dt(at))
        }
        None => "Hover the curve for returns or a triangle for trade details".into(),
    };

    let mut ledger_body = column![].width(Length::Fill);
    if c_pts.len() >= 2 || u_pts.len() >= 2 || !markers.is_empty() {
        let chart_block = container(
            column![
                row![
                    text("Cumulative return % over simulated sessions")
                        .size(12)
                        .color(p.muted)
                        .width(Length::Fill),
                    text(format!(
                        "● Capped (${:.0})   ",
                        c.starting_cash_cents as f64 / 100.0
                    ))
                    .size(12)
                    .color(p.pos),
                    text("● Uncapped    ").size(12).color(p.blue),
                    text("▲ Buy    ").size(12).color(p.pos),
                    text("▼ Sell").size(12).color(p.neg),
                ]
                .align_y(Alignment::Center),
                text(hover_txt).size(12).font(FONT_MONO).color(p.ink_2),
                canvas(EquityCurveChart {
                    capped: c_pts,
                    uncapped: u_pts,
                    markers,
                    palette: p,
                    on_hover: Box::new(Message::EquityHover),
                })
                .width(Length::Fill)
                .height(190),
                details,
            ]
            .spacing(6),
        )
        .padding([14, 18]);
        ledger_body = ledger_body.push(chart_block);
        ledger_body = ledger_body.push(rule_divider(p));
    }

    let ledger_rows = vec![
        ("Starting cash", fmt_cents(c.starting_cash_cents), fmt_cents(u.starting_cash_cents)),
        ("Entry budget", format!("{:.2}%", r.config.budget_pct * 100.0), "Available cash".into()),
        ("Reserve per entry", fmt_cents(r.config.reserve_cents), fmt_cents(r.config.reserve_cents)),
        (
            "Peak open positions",
            c.equity_curve.iter().map(|pt| pt.open_positions).max().unwrap_or(0).to_string(),
            u.equity_curve.iter().map(|pt| pt.open_positions).max().unwrap_or(0).to_string(),
        ),
        ("Ending equity", fmt_cents(c.ending_equity_cents), fmt_cents(u.ending_equity_cents)),
        ("Gross P&L", fmt_cents(c.gross_pnl_cents), fmt_cents(u.gross_pnl_cents)),
        ("Total fees", fmt_cents(c.total_fees_cents), fmt_cents(u.total_fees_cents)),
        ("Net P&L", fmt_cents(c.net_pnl_cents), fmt_cents(u.net_pnl_cents)),
        ("Premium deployed", fmt_cents(c.total_premium_deployed_cents), fmt_cents(u.total_premium_deployed_cents)),
        ("Premium loss", fmt_cents(c.premium_loss_cents), fmt_cents(u.premium_loss_cents)),
        (
            "Max drawdown",
            format!("{} ({:.2}%)", fmt_cents(c.max_drawdown_cents), c.max_drawdown_pct),
            format!("{} ({:.2}%)", fmt_cents(u.max_drawdown_cents), u.max_drawdown_pct),
        ),
        ("Idle cash %", format!("{:.1}%", c.idle_cash_pct), format!("{:.1}%", u.idle_cash_pct)),
        (
            "Trades (W/L · Win%)",
            format!("{} ({}/{} · {:.0}%)", c.trade_count, c.wins, c.losses, c.win_rate),
            format!("{} ({}/{} · {:.0}%)", u.trade_count, u.wins, u.losses, u.win_rate),
        ),
        (
            "Profit factor",
            c.profit_factor.map(|x| format!("{x:.2}")).unwrap_or_else(|| "—".into()),
            u.profit_factor.map(|x| format!("{x:.2}")).unwrap_or_else(|| "—".into()),
        ),
        ("Combined ex-data cost", fmt_cents(r.combined_capped_net_cents), fmt_cents(r.combined_uncapped_net_cents)),
    ];

    ledger_body = ledger_body.push(table_header(p, &[("Metric", 4), ("Capped", 3), ("Uncapped", 3)]));
    for (idx, (m, cv, uv)) in ledger_rows.into_iter().enumerate() {
        if idx > 0 {
            ledger_body = ledger_body.push(rule_divider(p));
        }
        ledger_body = ledger_body.push(table_row_static(
            p,
            vec![
                (text(m).size(12.5).color(p.ink_2).into(), 4),
                (text(cv).size(12.5).font(FONT_MONO).color(p.ink).into(), 3),
                (text(uv).size(12.5).font(FONT_MONO).color(p.ink).into(), 3),
            ],
        ));
    }

    let ledger_card = padded_card(
        p,
        "Dual ledger & equity curve",
        format!("{} · Up to {} open per ledger · Simulated research only", r.dataset_name, r.config.max_open_positions),
        None,
        ledger_body.into(),
    );

    // Funnel card
    let fbase = c.funnel.total_observations.max(1) as f32;
    let fcell = |val: usize| -> Element<'a, Message> {
        row![
            progress_track((val as f32 / fbase).clamp(0.0, 1.0), p, 64, 6.0, false),
            text(val.to_string()).size(12.5).font(FONT_MONO).color(p.ink),
        ]
        .align_y(Alignment::Center)
        .spacing(8)
        .into()
    };

    let mut funnel_col = column![table_header(p, &[("Stage / Gate", 5), ("Capped", 3), ("Uncapped", 2)])].width(Length::Fill);
    let funnel_stages = [
        ("Total observations", c.funnel.total_observations, u.funnel.total_observations),
        ("Verified + fresh event", c.funnel.verified_with_event, u.funnel.verified_with_event),
        ("Optionable", c.funnel.optionable, u.funnel.optionable),
        ("Liquid", c.funnel.liquid, u.funnel.liquid),
        ("Positive base & stress edge", c.funnel.positive_edge, u.funnel.positive_edge),
        ("Affordable", c.funnel.affordable, u.funnel.affordable),
        ("Risk eligible", c.funnel.risk_eligible, u.funnel.risk_eligible),
        ("Attempted entries", c.funnel.attempted_entries, u.funnel.attempted_entries),
        ("Filled entries", c.funnel.filled_entries, u.funnel.filled_entries),
    ];
    for (idx, (name, cv, uv)) in funnel_stages.into_iter().enumerate() {
        if idx > 0 {
            funnel_col = funnel_col.push(rule_divider(p));
        }
        funnel_col = funnel_col.push(table_row_static(
            p,
            vec![
                (text(name).size(12.5).color(p.ink_2).into(), 5),
                (fcell(cv), 3),
                (text(uv.to_string()).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
            ],
        ));
    }
    funnel_col = funnel_col.push(rule_divider(p));
    funnel_col = funnel_col.push(table_row_static(
        p,
        vec![
            (text("Unfilled limits / Missing quotes").size(12.5).color(p.ink_2).into(), 5),
            (text(format!("{} / {}", c.funnel.unfilled_limits, c.funnel.missing_quotes)).size(12.5).font(FONT_MONO).color(p.ink).into(), 3),
            (text(format!("{} / {}", u.funnel.unfilled_limits, u.funnel.missing_quotes)).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
        ],
    ));
    funnel_col = funnel_col.push(rule_divider(p));
    funnel_col = funnel_col.push(table_row_static(
        p,
        vec![
            (text("Unfilled exits / Partial fills").size(12.5).color(p.ink_2).into(), 5),
            (text(format!("{} / {}", c.funnel.unfilled_exits, c.funnel.partial_fills)).size(12.5).font(FONT_MONO).color(p.ink).into(), 3),
            (text(format!("{} / {}", u.funnel.unfilled_exits, u.funnel.partial_fills)).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
        ],
    ));

    let reason_keys: BTreeSet<String> = c
        .funnel
        .rejections_by_reason
        .keys()
        .chain(u.funnel.rejections_by_reason.keys())
        .cloned()
        .collect();
    for rk in reason_keys {
        funnel_col = funnel_col.push(rule_divider(p));
        let cv = c.funnel.rejections_by_reason.get(&rk).copied().unwrap_or(0);
        let uv = u.funnel.rejections_by_reason.get(&rk).copied().unwrap_or(0);
        funnel_col = funnel_col.push(table_row_static(
            p,
            vec![
                (text(format!("Rejected: {rk}")).size(12.5).color(p.muted).into(), 5),
                (text(cv.to_string()).size(12.5).font(FONT_MONO).color(p.ink).into(), 3),
                (text(uv.to_string()).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
            ],
        ));
    }

    let funnel_card = padded_card(
        p,
        "Conversion funnel & rejections",
        "Instrument selection precedes affordability; rejections are preserved.",
        None,
        funnel_col.into(),
    );

    col = col.push(
        row![
            container(ledger_card).width(Length::FillPortion(1)),
            container(funnel_card).width(Length::FillPortion(1)),
        ]
        .spacing(16)
        .width(Length::Fill),
    );

    // Bootstrap & Concentration
    let mut boot_tbl = column![table_header(
        p,
        &[("Metric", 4), ("Mean", 2), ("2.5%", 2), ("Median", 2), ("97.5%", 2), ("Incl 0?", 2)],
    )]
    .width(Length::Fill);
    for (idx, b) in r.bootstrap.iter().enumerate() {
        if idx > 0 {
            boot_tbl = boot_tbl.push(rule_divider(p));
        }
        let fmt_b = |v: Option<f64>| v.map(|x| format!("{x:.2}")).unwrap_or_else(|| "—".into());
        boot_tbl = boot_tbl.push(table_row_static(
            p,
            vec![
                (text(&b.metric).size(12.5).font(FONT_SEMIBOLD).color(p.ink).into(), 4),
                (text(fmt_b(b.mean)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(fmt_b(b.p02_5)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(fmt_b(b.p50)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(fmt_b(b.p97_5)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (
                    tag_pill(
                        p,
                        if b.ci95_includes_zero { "Yes" } else { "No" },
                        if b.ci95_includes_zero { TagTone::Warn } else { TagTone::Pos },
                    )
                    .into(),
                    2,
                ),
            ],
        ));
    }
    let boot_card = padded_card(
        p,
        "Date-block bootstrap CIs",
        "Block length >= max(3, hold sessions).",
        None,
        boot_tbl.into(),
    );

    let conc_kpis = container(
        column![
            kpi_row(
                p,
                "Top-1 / Top-5 issuer share (capped)",
                tag_pill(
                    p,
                    format!(
                        "{:.1}% / {:.1}%",
                        r.concentration_capped.top1_issuer_share_pct,
                        r.concentration_capped.top5_issuer_share_pct
                    ),
                    TagTone::Neutral,
                )
                .into(),
            ),
            rule_divider(p),
            kpi_row(
                p,
                "Top matter share / HHI (capped)",
                tag_pill(
                    p,
                    format!(
                        "{:.1}% / {:.2}",
                        r.concentration_capped.top_matter_share_pct,
                        r.concentration_capped.issuer_hhi
                    ),
                    TagTone::Neutral,
                )
                .into(),
            ),
            rule_divider(p),
            kpi_row(
                p,
                "Ex-top-5 net P&L (capped / uncapped)",
                tag_pill(
                    p,
                    format!(
                        "{} / {}",
                        fmt_cents(r.concentration_capped.ex_top5_capped_net_cents),
                        fmt_cents(r.concentration_uncapped.ex_top5_uncapped_net_cents)
                    ),
                    TagTone::Neutral,
                )
                .into(),
            ),
        ]
        .spacing(10),
    )
    .padding([16, 20]);

    let mut sens_tbl = column![table_header(
        p,
        &[("Stress test", 3), ("Delay", 2), ("Spread", 2), ("Capped net", 2), ("Uncapped net", 2), ("Fills", 2)],
    )]
    .width(Length::Fill);
    for (idx, st) in r.sensitivity.iter().enumerate() {
        if idx > 0 {
            sens_tbl = sens_tbl.push(rule_divider(p));
        }
        sens_tbl = sens_tbl.push(table_row_static(
            p,
            vec![
                (text(&st.label).size(12.5).font(FONT_SEMIBOLD).color(p.ink).into(), 3),
                (text(format!("{}s", st.delay_secs)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(format!("{:.2}x", st.spread_multiplier)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                (text(fmt_cents(st.capped_net_cents)).size(12).font(FONT_MONO).color(p.ink).into(), 2),
                (text(fmt_cents(st.uncapped_net_cents)).size(12).font(FONT_MONO).color(p.ink).into(), 2),
                (text(format!("{} / {}", st.capped_fills, st.uncapped_fills)).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
            ],
        ));
    }

    let conc_card = padded_card(
        p,
        "Concentration, ex-top-5 & execution stress",
        format!(
            "Matched controls median: capped {}, uncapped {}",
            rc.capped_ctrl_median_cents
                .map(|v| fmt_cents(v.round() as i64))
                .unwrap_or_else(|| "—".into()),
            rc.uncapped_ctrl_median_cents
                .map(|v| fmt_cents(v.round() as i64))
                .unwrap_or_else(|| "—".into())
        ),
        None,
        column![conc_kpis, rule_divider(p), sens_tbl].width(Length::Fill).into(),
    );

    col = col.push(
        row![
            container(boot_card).width(Length::FillPortion(1)),
            container(conc_card).width(Length::FillPortion(1)),
        ]
        .spacing(16)
        .width(Length::Fill),
    );

    // Walk-forward purged CV
    let wf_body: Element<'a, Message> = if r.walk_forward.folds.is_empty() {
        empty_state(p, "Too few dates", &r.walk_forward.note, vec![])
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("Fold", 1),
                ("Train", 4),
                ("Test", 4),
                ("Train/Purged/Embargo", 3),
                ("Test Obs", 2),
                ("OOS IC", 2),
                ("OOS Spread", 2),
                ("Capped", 2),
                ("Uncapped", 2),
            ],
        )]
        .width(1040);
        for (idx, f) in r.walk_forward.folds.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            tbl = tbl.push(table_row_static(
                p,
                vec![
                    (text(f.fold.to_string()).size(12.5).font(FONT_MONO).color(p.ink).into(), 1),
                    (text(format!("{} → {}", f.train_start, f.train_end)).size(12).font(FONT_MONO).color(p.ink_2).into(), 4),
                    (text(format!("{} → {}", f.test_start, f.test_end)).size(12).font(FONT_MONO).color(p.ink_2).into(), 4),
                    (text(format!("{} / {} / {}", f.train_obs, f.purged_obs, f.embargoed_obs)).size(12).font(FONT_MONO).color(p.muted).into(), 3),
                    (text(f.test_obs.to_string()).size(12).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (signed_text(p, f.test_mean_ic, 3), 2),
                    (signed_text(p, f.test_mean_spread_bps, 1), 2),
                    (text(fmt_cents(f.test_capped_net_cents)).size(12).font(FONT_MONO).color(p.ink).into(), 2),
                    (text(fmt_cents(f.test_uncapped_net_cents)).size(12).font(FONT_MONO).color(p.ink).into(), 2),
                ],
            ));
        }
        tbl = tbl.push(rule_divider(p));
        tbl = tbl.push(table_row_static(
            p,
            vec![
                (text("Pooled OOS").size(12.5).font(FONT_BOLD).color(p.ink).into(), 1),
                (text("—").size(12).color(p.muted).into(), 4),
                (text("—").size(12).color(p.muted).into(), 4),
                (text("—").size(12).color(p.muted).into(), 3),
                (text("—").size(12).color(p.muted).into(), 2),
                (signed_text(p, r.walk_forward.pooled_oos_ic, 3), 2),
                (signed_text(p, r.walk_forward.pooled_oos_spread_bps, 1), 2),
                (text(fmt_cents(r.walk_forward.pooled_oos_capped_net_cents)).size(12.5).font(FONT_MONO_BOLD).color(p.ink).into(), 2),
                (text(fmt_cents(r.walk_forward.pooled_oos_uncapped_net_cents)).size(12.5).font(FONT_MONO_BOLD).color(p.ink).into(), 2),
            ],
        ));
        scrollable(tbl)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(6).scroller_width(6),
            ))
            .style(glass_scrollable_style(p))
            .into()
    };

    col = col.push(padded_card(
        p,
        "Walk-forward purged cross-validation",
        &r.walk_forward.note,
        None,
        wf_body,
    ));

    let build_model_table = |rows: &'a [crate::backtest::ModelComparisonRow]| -> Element<'a, Message> {
        let mut mod_tbl = column![table_header(
            p,
            &[
                ("Model / Family", 4),
                ("Obs", 2),
                ("Matched", 2),
                ("IC dates", 2),
                ("Mean IC", 2),
                ("Spread dates", 2),
                ("Spread (bp)", 2),
                ("Coverage", 2),
            ],
        )]
        .width(Length::Fill);
        for (idx, m) in rows.iter().enumerate() {
            if idx > 0 {
                mod_tbl = mod_tbl.push(rule_divider(p));
            }
            mod_tbl = mod_tbl.push(table_row_static(
                p,
                vec![
                    (text(&m.name).size(13).font(FONT_SEMIBOLD).color(p.ink).into(), 4),
                    (text(m.observations.to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (text(m.matched_outcomes.to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (text(m.ic_dates.to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (signed_text(p, m.mean_ic, 3), 2),
                    (text(m.spread_dates.to_string()).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                    (signed_text(p, m.mean_spread_bps, 1), 2),
                    (text(format!("{:.1}%", m.coverage_pct)).size(12.5).font(FONT_MONO).color(p.ink_2).into(), 2),
                ],
            ));
        }
        mod_tbl.into()
    };

    col = col.push(padded_card(
        p,
        "Model & signal family comparison",
        format!(
            "Evaluated at identical cutoffs on the frozen universe (equal-weight benchmark: {}).",
            rc.equal_weight_universe_bps
                .map(|x| format!("{x:.1} bp"))
                .unwrap_or_else(|| "—".into())
        ),
        None,
        build_model_table(&r.model_comparison),
    ));

    if !r.horizon_10_comparison.is_empty() {
        col = col.push(padded_card(
            p,
            "10-session continuation comparison",
            "Causal 10-trading-session excess return evaluation for event & baseline families.",
            None,
            build_model_table(&r.horizon_10_comparison),
        ));
    }

    // Simulated trades table
    let active_ledger = match app.bt_ledger {
        BtLedgerChoice::Capped => c,
        BtLedgerChoice::Uncapped => u,
    };
    let ledger_seg = container(
        row![
            seg_chip(p, "Capped", app.bt_ledger == BtLedgerChoice::Capped, Message::SetBtLedger(BtLedgerChoice::Capped)),
            seg_chip(p, "Uncapped", app.bt_ledger == BtLedgerChoice::Uncapped, Message::SetBtLedger(BtLedgerChoice::Uncapped)),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(well_style(p, 999.0));

    let trades_body: Element<'a, Message> = if active_ledger.trades.is_empty() {
        empty_state(
            p,
            "No simulated fills",
            "Inspect the conversion funnel rejections above.",
            vec![],
        )
    } else {
        let mut tbl = column![table_header(
            p,
            &[
                ("#", 1),
                ("Contract", 4),
                ("Entry", 3),
                ("Exit", 3),
                ("Entry Ask", 2),
                ("Exit Bid", 2),
                ("Fees", 2),
                ("Net P&L", 2),
                ("Status / Reason", 4),
            ],
        )]
        .width(1040);
        for (idx, tr) in active_ledger.trades.iter().enumerate() {
            if idx > 0 {
                tbl = tbl.push(rule_divider(p));
            }
            tbl = tbl.push(table_row_clickable(
                p,
                vec![
                    (text(tr.seq.to_string()).size(12.5).font(FONT_MONO).color(p.muted).into(), 1),
                    (
                        column![
                            text(&tr.option_symbol).size(12.5).font(FONT_BOLD).color(p.ink),
                            text(format!("{} · {}", tr.sector, tr.feed)).size(11.5).color(p.muted),
                        ]
                        .spacing(2)
                        .into(),
                        4,
                    ),
                    (text(fmt_dt(tr.entry_at)).size(12).font(FONT_MONO).color(p.ink_2).into(), 3),
                    (
                        text(tr.exit_at.map(fmt_dt).unwrap_or_else(|| "Open MTM".into()))
                            .size(12)
                            .font(FONT_MONO)
                            .color(p.ink_2)
                            .into(),
                        3,
                    ),
                    (text(fmt_cents(tr.entry_ask_cents)).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (text(fmt_cents(tr.exit_bid_cents)).size(12.5).font(FONT_MONO).color(p.ink).into(), 2),
                    (text(fmt_cents(tr.fees_cents)).size(12.5).font(FONT_MONO).color(p.muted).into(), 2),
                    (signed_text(p, Some(tr.net_pnl_cents as f64 / 100.0), 2), 2),
                    (
                        tag_pill(
                            p,
                            format!("{} · {}", tr.status, tr.exit_reason),
                            if tr.net_pnl_cents > 0 { TagTone::Pos } else { TagTone::Warn },
                        )
                        .into(),
                        4,
                    ),
                ],
                Message::InspectTrade(tr.seq),
            ));
        }
        scrollable(tbl)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(6).scroller_width(6),
            ))
            .style(glass_scrollable_style(p))
            .into()
    };

    col = col.push(padded_card(
        p,
        format!("Simulated research trades ({})", active_ledger.label),
        "Historical simulated fills never enter Alpaca order or fill tables · Click any row to audit.",
        Some(ledger_seg.into()),
        trades_body,
    ));

    col.into()
}

fn scenario_calculator_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let sc = &app.sc_form;
    let rights: &'static [&'static str] = &["put", "call"];
    let right_picker = column![
        text("Right").size(12).color(p.muted),
        pick_list(rights, Some(sc.right.as_str()), |v| {
            Message::UpdateScForm(ScFormField::Right(v.to_string()))
        })
        .padding([8, 10])
        .text_size(13)
        .width(Length::Fill)
        .style(glass_pick_list_style(p))
        .menu_style(glass_menu_style(p)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1));

    let mut body_col = column![
        row![
            right_picker,
            labeled_input(p, "Entry spot ($)", &sc.entry_spot, "10.0", |s| Message::UpdateScForm(ScFormField::EntrySpot(s))),
            labeled_input(p, "Exit spot ($)", &sc.exit_spot, "9.7", |s| Message::UpdateScForm(ScFormField::ExitSpot(s))),
            labeled_input(p, "Strike ($)", &sc.strike, "10.0", |s| Message::UpdateScForm(ScFormField::Strike(s))),
            labeled_input(p, "Entry DTE", &sc.entry_days, "35", |s| Message::UpdateScForm(ScFormField::EntryDays(s))),
        ]
        .spacing(10),
        row![
            labeled_input(p, "Exit DTE", &sc.exit_days, "28", |s| Message::UpdateScForm(ScFormField::ExitDays(s))),
            labeled_input(p, "Bid ($)", &sc.entry_bid, "0.46", |s| Message::UpdateScForm(ScFormField::EntryBid(s))),
            labeled_input(p, "Ask ($)", &sc.entry_ask, "0.49", |s| Message::UpdateScForm(ScFormField::EntryAsk(s))),
            labeled_input(p, "Entry IV (blank=solve)", &sc.entry_iv, "auto", |s| Message::UpdateScForm(ScFormField::EntryIv(s))),
            labeled_input(p, "IV drop", &sc.iv_shock, "0.16", |s| Message::UpdateScForm(ScFormField::IvShock(s))),
        ]
        .spacing(10),
    ]
    .spacing(12);

    if let Some(out) = &app.bt_scenario {
        body_col = body_col.push(
            row![
                mini_stat_box(
                    p,
                    "Solved / Entry IV",
                    format!("{:.2}%", out.entry_iv * 100.0),
                    format!("Entry theo {}", fmt_usd(out.entry_theo)),
                ),
                mini_stat_box(
                    p,
                    "Exit (IV held)",
                    fmt_usd(out.exit_iv_held_theo),
                    format!("Base exit bid {}", fmt_usd(out.base_exit_bid)),
                ),
                mini_stat_box(
                    p,
                    "Exit (IV crush)",
                    fmt_usd(out.exit_iv_crush_theo),
                    format!("Stress exit bid {}", fmt_usd(out.stress_exit_bid)),
                ),
                mini_stat_box(
                    p,
                    "Base / Stress Net",
                    format!("{} / {}", fmt_cents(out.base_net_cents), fmt_cents(out.stress_net_cents)),
                    format!("Zero-bid {}", fmt_cents(out.zero_bid_net_cents)),
                ),
            ]
            .spacing(10)
            .width(Length::Fill),
        );
    }

    padded_card(
        p,
        "Option scenario & IV calculator",
        "CRR 1,200-step American tree with midpoint IV inversion, IV crush, and doubled-spread stress.",
        Some(capsule_btn(p, "Price scenario", BtnKind::Primary, Some(Message::PriceScenario), true).into()),
        container(body_col).padding([16, 20]).into(),
    )
}

/* ---------- Tab 6: Local Agent ---------- */

fn agent_job(kind: &Value) -> &'static str {
    match kind.as_str() {
        Some("daily") => "Daily brief",
        Some("research") => "Weekend review",
        Some("backtest") => "Backtest audit",
        Some("probe") => "Model check",
        _ => "Review",
    }
}

fn monitoring_card<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let cfg = &s["config"];
    let scheduled = !app.demo && cfg["agent"] == true;
    let after_signals = scheduled && cfg["autopilot"] == true;
    let last = &s["agent_activity"]["automatic"];
    let due = s["next_brief"].as_i64().unwrap_or_default();
    let cadence = if app.demo {
        "Sample reviews run on demand. The Paper desk keeps its own schedule.".into()
    } else if !scheduled {
        "Enable scheduled briefs in Settings to review issuer signals, credit markets and paper activity while DeepGreen runs.".into()
    } else {
        let next = if due <= s["at"].as_i64().unwrap_or(0) {
            "Due when the agent is free".to_string()
        } else {
            format!("Next window · {}", fmt_dt(due))
        };
        format!("{next}\nWeekdays from 13:00 UTC · issuer signals, credit markets and paper activity.\nSaturday from 15:00 UTC · signal coverage and missing outcomes.")
    };
    let follow = if after_signals {
        let interval = cfg["signal_interval_mins"]
            .as_i64()
            .unwrap_or(60)
            .clamp(5, 1440);
        let status = if s["signal_busy"] == true {
            "Signals running"
        } else {
            "Autopilot on"
        };
        format!("{status} · {interval} min interval. Each successful signal run requests a daily brief if the agent is free.")
    } else if scheduled {
        "After signals · Off. Autopilot is off. Scheduled briefs still run.".into()
    } else {
        "After signals · Off".into()
    };
    let mut body = column![
        text(cadence).size(13).color(p.ink_2),
        rule_divider(p),
        text(follow).size(13).color(p.ink_2),
        text("Automated reviews never use your notes. The agent cannot place orders.")
            .size(12)
            .color(p.muted),
    ]
    .spacing(10);
    if !app.demo {
        let cadence = if s["credit_collection"] == true { "every 6 hours" } else { "manual collection" };
        let fresh = s["credit_markets"]["fresh_feeds"].as_u64().unwrap_or(0);
        body = body.push(text(format!("Credit markets · {fresh} of 4 feeds fresh · {cadence}"))
            .size(12).color(p.muted));
    }
    if !last.is_null() {
        body = body
            .push(rule_divider(p))
            .push(
                text(format!(
                    "{} · {}",
                    val_str(&last["trigger"]),
                    fmt_dt(last["finished"].as_i64().unwrap_or(0))
                ))
                .size(12)
                .font(FONT_SEMIBOLD)
                .color(p.muted),
            )
            .push(
                text(val_str(&last["detail"]))
                    .size(13)
                    .color(if last["ok"] == false { p.neg } else { p.ink }),
            );
    }
    padded_card(
        p,
        "Automatic reviews",
        "While DeepGreen is running",
        Some(
            tag_pill(
                p,
                if after_signals {
                    "Schedule + signals"
                } else if scheduled {
                    "Scheduled"
                } else {
                    "Off"
                },
                if scheduled {
                    TagTone::Pos
                } else {
                    TagTone::Neutral
                },
            )
            .into(),
        ),
        container(body).padding([16, 20]).into(),
    )
}

fn report_card<'a>(p: GlassPalette, b: &'a Value, archived: bool) -> Element<'a, Message> {
    let kind = agent_job(&b["kind"]);
    let mut sub = format!(
        "{} · {} · {}",
        fmt_dt(b["at"].as_i64().unwrap_or(0)),
        val_str(&b["model"]),
        b["trigger"].as_str().unwrap_or("Earlier report")
    );
    if let Some(tools) = b["mcp_tools"].as_array().filter(|a| !a.is_empty()) {
        sub.push_str(&format!(
            " · {}",
            tools
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let rep = &b["report"];
    let mut details = column![].spacing(6);
    for (label, key) in [
        ("Summary", "summary"),
        ("Risk", "risk"),
        ("Next test", "next_test"),
    ] {
        details = details
            .push(text(label).size(13).font(FONT_BOLD).color(p.ink))
            .push(text(val_str(&rep[key])).size(13).color(p.ink_2));
    }
    padded_card(
        p, kind, sub,
        Some(capsule_btn(
            p, if archived { "Restore" } else { "Archive" }, BtnKind::Default,
            b["id"].as_i64().map(|id| Message::MoveReport { id, archived: !archived }), true,
        ).into()),
        container(details).padding([16, 20]).into(),
    )
}

fn report_history<'a>(
    p: GlassPalette,
    archived: bool,
    page: &'a Value,
) -> (&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>) {
    let total = page["total"].as_i64().unwrap_or(0);
    let offset = page["offset"].as_i64().unwrap_or(0);
    let limit = page["limit"].as_i64().unwrap_or(0);
    let rows = page["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let end = offset + rows.len() as i64;
    let mut body = column![].spacing(14).width(Length::Fill);
    if rows.is_empty() {
        let label = if page.is_null() {
            "Loading reports…"
        } else if archived {
            "Archived reports will appear here."
        } else {
            "No active reports."
        };
        body = body.push(text(label).size(13).color(p.muted));
    }
    for b in rows {
        body = body.push(report_card(p, b, archived));
    }
    let mut controls = row![
        seg_chip(p, "Active", !archived, Message::ShowReports { archived: false, offset: 0 }),
        seg_chip(p, "Archived", archived, Message::ShowReports { archived: true, offset: 0 }),
        space::horizontal(),
    ].spacing(6).align_y(Alignment::Center);
    if !archived && total > 0 {
        controls = controls.push(capsule_btn(
            p, "Archive all…", BtnKind::Default,
            page["newest"].as_i64().map(|through| Message::ConfirmArchiveReports { through, total }), true,
        ));
    }
    let mut foot = column![controls].spacing(10);
    if total > limit {
        foot = foot.push(row![
            capsule_btn(p, "Newer", BtnKind::Default,
                (offset > 0).then_some(Message::ShowReports { archived, offset: offset - limit }), true),
            space::horizontal(),
            text(format!("{}–{end} of {total}",offset+1)).size(12).color(p.ink_2),
            space::horizontal(),
            capsule_btn(p, "Older", BtnKind::Default,
                (end < total).then_some(Message::ShowReports { archived, offset: end }), true),
        ].align_y(Alignment::Center));
    }
    let title = if archived { "Archived reports" } else { "Active reports" };
    ("Local agent", format!("{title} · {total}"), body.into(), Some(foot.into()))
}

fn agent_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let busy = s["llm_busy"] == true;
    let head = page_head(
        p,
        "Local agent",
        format!("Ollama · {} · read-only", val_str(&s["config"]["model"])),
        vec![
            capsule_btn(
                p,
                "Check model",
                BtnKind::Default,
                (!busy).then(|| Message::RunJob("probe".into())),
                true,
            )
            .into(),
            capsule_btn(
                p,
                "Model & schedule",
                BtnKind::Default,
                (!app.demo).then_some(Message::SelectTab(8)),
                true,
            )
            .into(),
        ],
    );
    let status = container(agent_progress_drawer(app, p, false))
        .padding([12, 16])
        .width(Length::Fill)
        .style(card_style(p));

    let kind = app.brief_kind;
    let (run, hint) = match kind {
        "research" => (
            "Run weekend review",
            "Review issuer outcomes and credit market coverage.",
        ),
        "backtest" => (
            "Run backtest audit",
            "Use read-only MCP tools to compare both ledgers, chronology and controls.",
        ),
        _ => (
            "Run daily brief",
            "Review all signal families, credit markets, quotes, filings and paper activity.",
        ),
    };
    let count = app.note_content.text().chars().count();
    let prompt_card = padded_card(
        p,
        "On demand",
        "Choose a task and optionally add public context.",
        None,
        container(
            column![
                container(
                    row![
                        seg_chip(
                            p,
                            "Daily brief",
                            kind == "daily",
                            Message::SelectBrief("daily")
                        ),
                        seg_chip(
                            p,
                            "Weekend review",
                            kind == "research",
                            Message::SelectBrief("research")
                        ),
                        seg_chip(
                            p,
                            "Backtest audit",
                            kind == "backtest",
                            Message::SelectBrief("backtest")
                        ),
                    ]
                    .spacing(2)
                )
                .padding(3)
                .style(well_style(p, 999.0)),
                text(hint).size(13).color(p.ink_2),
                text_editor(&app.note_content)
                    .placeholder("Public notes or a question for this review…")
                    .on_action(Message::NoteAction)
                    .height(80)
                    .padding([10, 12])
                    .style(glass_editor_style(p)),
                row![
                    capsule_btn(
                        p,
                        run,
                        BtnKind::Primary,
                        (!busy && count <= 3500).then(|| Message::RunJob(kind.into())),
                        false
                    ),
                    space::horizontal(),
                    text(format!("{count} / 3,500"))
                        .size(12)
                        .color(if count > 3500 { p.neg } else { p.muted }),
                ]
                .align_y(Alignment::Center)
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let mut left_col = column![
        prompt_card,
        row![
            text("Recent reports").size(18).font(FONT_SEMIBOLD).color(p.ink),
            space::horizontal(),
            capsule_btn(p, "View all", BtnKind::Default,
                Some(Message::ShowReports { archived: false, offset: 0 }), true),
        ].align_y(Alignment::Center).spacing(8)
    ]
    .spacing(16)
    .width(Length::FillPortion(3));
    if let Some(briefs) = s["briefs"].as_array() {
        if briefs.is_empty() {
            left_col = left_col.push(
                text("No active reports. Choose View all to browse the archive.")
                    .size(13)
                    .color(p.muted),
            );
        }
        for b in briefs {
            left_col = left_col.push(report_card(p, b, false));
        }
    }
    let dir = val_str(&s["directory"]);
    let mcp_cmd = if app.demo {
        "DeepGreen --mcp".to_string()
    } else {
        format!("DeepGreen --mcp --data \"{dir}\"")
    };
    let mut mcp_col = column![
        container(text(mcp_cmd).size(12).font(FONT_MONO).color(p.ink))
            .width(Length::Fill)
            .padding([10, 12])
            .style(well_style(p, 11.0)),
        text("Inspect local studies and test scenarios. No broker access.")
            .size(12.5)
            .color(p.muted),
        capsule_btn(
            p,
            "Inspect MCP schema",
            BtnKind::Primary,
            Some(Message::LoadMcpTools),
            true
        ),
    ]
    .spacing(10);

    if let Some(tools) = &app.mcp_tools {
        for t in tools {
            mcp_col = mcp_col.push(rule_divider(p));
            let tname = val_str(&t["name"]);
            mcp_col = mcp_col.push(
                row![
                    column![
                        text(tname.clone())
                            .size(13)
                            .font(FONT_SEMIBOLD)
                            .color(p.ink),
                        text(val_str(&t["description"])).size(11.5).color(p.muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    capsule_btn(
                        p,
                        "Run",
                        BtnKind::Default,
                        Some(Message::InspectMcp(tname)),
                        true
                    ),
                ]
                .align_y(Alignment::Center)
                .spacing(10),
            );
        }
    }

    let mcp_card = padded_card(
        p,
        "MCP read-only research server",
        "Callable by external MCP hosts or the local Ollama backtest audit.",
        None,
        container(mcp_col).padding([16, 20]).into(),
    );

    let right_col = column![monitoring_card(app, p), mcp_card]
        .spacing(16)
        .width(Length::FillPortion(2));

    column![
        head,
        status,
        row![left_col, right_col].spacing(16).width(Length::Fill),
    ]
    .spacing(16)
    .width(Length::Fill)
    .into()
}

/* ---------- Tab 7: Activity ---------- */

fn activity_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    column![
        page_head(
            p,
            "Activity",
            "Latest 60 local events. Broker fills appear under Alpaca Paper.".into(),
            vec![capsule_btn(p, "Export", BtnKind::Default, Some(Message::PickExportWorkspace), false).into()],
        ),
        logs_card(app, p, 60),
    ]
    .spacing(16)
    .width(Length::Fill)
    .into()
}

/* ---------- Tab 8: Settings ---------- */

fn settings_field<'a>(
    p: GlassPalette,
    label: &'a str,
    val: &'a str,
    hint: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    column![
        text(label).size(13).font(FONT_SEMIBOLD).color(p.ink),
        text_input("", val)
            .on_input(on_input)
            .padding([9, 12])
            .size(13)
            .style(glass_input_style(p, 11.0)),
        text(hint).size(12).color(p.muted),
    ]
    .spacing(5)
    .width(Length::Fill)
    .into()
}

fn settings_toggle<'a>(
    p: GlassPalette,
    label: &'a str,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        text(label).size(13).color(p.ink).width(Length::Fill),
        toggler(checked)
            .size(22)
            .on_toggle(on_toggle)
            .style(glass_toggler_style(p)),
    ]
    .align_y(Alignment::Center)
    .spacing(12)
    .width(Length::Fill)
    .into()
}

fn settings_tab<'a>(app: &'a DesktopApp, p: GlassPalette) -> Element<'a, Message> {
    let s = &app.snapshot;
    let sf = &app.settings_form;
    let src = &s["sources"];

    let head = page_head(
        p,
        "Settings",
        "Preferences are stored locally on this computer.".into(),
        vec![capsule_btn(p, "Save settings", BtnKind::Primary, Some(Message::SaveSettings), false).into()],
    );

    let alpaca_card = padded_card(
        p,
        "Alpaca Paper",
        "Use a private .env file beside DeepGreen or set the keys in your shell. Restart after edits.",
        None,
        container(
            column![
                kpi_row(
                    p,
                    "Paper keys",
                    tag_pill(
                        p,
                        if s["paper_keys"].as_bool() == Some(true) { "Available" } else { "Not set" },
                        if s["paper_keys"].as_bool() == Some(true) { TagTone::Pos } else { TagTone::Warn },
                    )
                    .into(),
                ),
                rule_divider(p),
                kpi_row(
                    p,
                    "Submission switch",
                    tag_pill(
                        p,
                        if s["writes"].as_bool() == Some(true) { "Paper enabled" } else { "Read only" },
                        TagTone::Neutral,
                    )
                    .into(),
                ),
                rule_divider(p),
                settings_toggle(p, "Sync paper account every 30 seconds", sf.alpaca, |b| Message::UpdateSettingsForm(SettingsField::Alpaca(b))),
                rule_divider(p),
                settings_toggle(p, "Desktop notifications for fills, order failures and account issues", sf.desktop_alerts, |b| Message::UpdateSettingsForm(SettingsField::DesktopAlerts(b))),
                text("Allow notifications in your system settings. For an independent scheduler check, run DeepGreen --watch-paper separately.").size(12).color(p.muted),
                rule_divider(p),
                settings_toggle(p, "Use indicative quotes for paper trials", sf.indicative, |b| Message::UpdateSettingsForm(SettingsField::Indicative(b))),
                rule_divider(p),
                settings_toggle(p, "Allow scheduled stock and option entries and three-session exits", sf.automation, |b| Message::UpdateSettingsForm(SettingsField::Automation(b))),
                settings_toggle(p, "Let the local model verify archived SEC passages during automation", sf.local_filing_review, |b| Message::UpdateSettingsForm(SettingsField::LocalFilingReview(b))),
                settings_toggle(p, "Allow pure alpha and MVO entries when the local model is unavailable", sf.alpha_fallback, |b| Message::UpdateSettingsForm(SettingsField::AlphaFallback(b))),
                text("These settings apply to scheduled paper entries. A reachable model with no supporting passage, a rejected filing or an invalid response cannot trigger fallback. Manual orders still require human review.").size(12).color(p.muted),
                text(s["last_screen"]["evidence_mode"].as_str().unwrap_or("No automated evidence check recorded.")).size(12).color(p.muted),
                text("Scheduled entries rank long stocks and options by stressed net return per dollar. Keep one dedicated paper account. Check fills and missed exits in Alpaca.")
                    .size(12)
                    .color(p.muted),
                text("Use DG_ALPACA_PAPER_KEY and DG_ALPACA_PAPER_SECRET. To submit paper limit orders, also set DG_PAPER_ORDERS=1. Turning off indicative quotes requires OPRA access.")
                    .size(12)
                    .color(p.muted),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let mut limits = column![].spacing(10);
    let hints = [
        "Sizing also uses the lower of cash and equity.",
        "Maximum share of capital for one position, including the reserve.",
        "Set aside for costs. A smaller reserve increases available funds.",
        "Pause entries when equity drops this much from the previous close.",
        "Pause entries when available cash while flat falls this far below peak equity.",
    ];
    for (i, label) in crate::risk::LABELS.iter().enumerate() {
        limits = limits.push(settings_field(p, label, &sf.risk[i], hints[i],
            move |v| Message::UpdateSettingsForm(SettingsField::Risk(i, v))));
    }
    let preview = match crate::risk::Risk::parse(&sf.risk) {
        Ok(r) => {
            let b = serde_json::from_value::<crate::engine::Book>(s["book"].clone()).unwrap_or_default();
            let source = if s["paper"].is_null() { "Illustrative balance" } else { "Last account sync" };
            format!("{source} · {} entry budget · {} after reserve · {} maximum option ask per share",
                fmt_cents(r.budget(&b)), fmt_cents(r.spendable(&b)), fmt_cents(r.spendable(&b) / 100))
        }
        Err(e) => e,
    };
    limits = limits.push(rule_divider(p)).push(text(preview).size(13).font(FONT_SEMIBOLD).color(p.ink));
    let risk_card = padded_card(
        p, "Paper risk", "Applies to stocks and options. Increases require confirmation.",
        None, container(limits).padding([16,20]).into(),
    );

    let agent_card = padded_card(
        p,
        "Local agent",
        "Ollama local model & scheduled review cadence",
        None,
        container(
            column![
                settings_field(
                    p,
                    "Ollama model",
                    &sf.model,
                    "Use an installed local tag, for example qwen3:4b.",
                    |v| Message::UpdateSettingsForm(SettingsField::Model(v)),
                ),
                rule_divider(p),
                settings_toggle(p, "Schedule briefs and review successful Autopilot signals", sf.agent, |b| Message::UpdateSettingsForm(SettingsField::Agent(b))),
                text("Weekdays at 13:00 UTC and Saturdays at 15:00 UTC while the application is running.")
                    .size(12)
                    .color(p.muted),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let sig_card = padded_card(
        p,
        "Signal generator & autopilot",
        "Tempus v3.2 NextGen + Kronos-small + Chronos-Bolt-small · Beta Neutralization + MVO",
        None,
        container(
            column![
                settings_field(
                    p,
                    "Signal watchlist",
                    &sf.watchlist,
                    "Use \"UNIVERSE\" for the forecast screen of up to 150 US equities, or list up to 1,500 comma-separated symbols.",
                    |v| Message::UpdateSettingsForm(SettingsField::Watchlist(v)),
                ),
                settings_field(
                    p,
                    "Signal run interval (minutes)",
                    &sf.signal_interval_mins,
                    "Autopilot schedule interval (5–1440 minutes).",
                    |v| Message::UpdateSettingsForm(SettingsField::SignalInterval(v)),
                ),
                settings_field(
                    p,
                    "MVO risk aversion",
                    &sf.risk_aversion,
                    "Mean-variance penalty λ (default 3.0).",
                    |v| Message::UpdateSettingsForm(SettingsField::RiskAversion(v)),
                ),
                settings_field(
                    p,
                    "MVO max positions",
                    &sf.max_positions,
                    "Maximum active target positions (1–100).",
                    |v| Message::UpdateSettingsForm(SettingsField::MaxPositions(v)),
                ),
                rule_divider(p),
                settings_toggle(p, "Schedule signals independently of evidence review", sf.autopilot, |b| Message::UpdateSettingsForm(SettingsField::Autopilot(b))),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let sec_hint = if src["sec"].as_bool() == Some(true) {
        "DG_SEC_USER_AGENT overrides this saved contact."
    } else {
        "Include your name and an email address for SEC requests."
    };
    let mut sec_col = column![
        settings_field(p, "EDGAR user agent", &sf.contact, sec_hint, |v| {
            Message::UpdateSettingsForm(SettingsField::Contact(v))
        }),
        rule_divider(p),
        settings_toggle(p, "Resolve CIKs from the signal watchlist", sf.follow_watchlist, |b| {
            Message::UpdateSettingsForm(SettingsField::FollowWatchlist(b))
        }),
        text("Uses every selected forecast symbol, even when the model scheduler is off. See SEC filings for matches and unresolved symbols.")
            .size(12)
            .color(p.muted),
        rule_divider(p),
        settings_toggle(p, "Monitor SEC submissions", sf.edgar, |b| {
            Message::UpdateSettingsForm(SettingsField::Edgar(b))
        }),
        rule_divider(p),
        settings_toggle(p, "Archive complete filings and make daily backups", sf.archive, |b| {
            Message::UpdateSettingsForm(SettingsField::Archive(b))
        }),
        rule_divider(p),
        settings_toggle(p, "Reconcile daily with the Massive EDGAR index", sf.massive_filings, |b| {
            Message::UpdateSettingsForm(SettingsField::MassiveFilings(b))
        }),
        rule_divider(p),
        settings_field(
            p,
            "Filing history in days",
            &sf.history_days,
            "1–3650 days. SEC-only history depends on the recent submissions list.",
            |v| Message::UpdateSettingsForm(SettingsField::HistoryDays(v)),
        ),
        rule_divider(p),
        button(
            text(format!(
                "{} Optional extra CIKs and issuer overrides",
                if app.issuer_overrides_open { "▾" } else { "▸" }
            ))
            .size(12.5)
            .font(FONT_SEMIBOLD),
        )
        .padding([6, 12])
        .on_press(Message::ToggleSecOverrides)
        .style(glass_button_style(p, BtnKind::Default)),
    ]
    .spacing(10)
    .width(Length::Fill);

    if app.issuer_overrides_open {
        sec_col = sec_col.push(
            container(
                column![
                    settings_field(
                        p,
                        "Additional CIKs",
                        &sf.ciks,
                        "Optional filing-only additions, separated by commas.",
                        |v| Message::UpdateSettingsForm(SettingsField::Ciks(v)),
                    ),
                    text("Reviewed issuer mappings").size(13).font(FONT_SEMIBOLD).color(p.ink),
                    text_editor(&app.issuer_book_content)
                        .on_action(|act| Message::UpdateSettingsForm(SettingsField::IssuerBookAction(act)))
                        .placeholder("320193 | AAPL | Technology | Large | common")
                        .height(110)
                        .padding([9, 12])
                        .font(FONT_MONO)
                        .style(glass_editor_style(p)),
                    text("One line per security. Enter CIK | ticker | sector | size group | class | aliases | subsidiaries. Only CIK and ticker are required. These rows take priority over automatic matches. Use a stable class across renames.")
                        .size(12)
                        .color(p.muted),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding([12, 14])
            .style(well_style(p, 12.0)),
        );
    }

    sec_col = sec_col
        .push(rule_divider(p))
        .push(settings_toggle(
            p,
            "Record IEX prices and option chains for mapped issuers",
            sf.capture_quotes,
            |b| Message::UpdateSettingsForm(SettingsField::CaptureQuotes(b)),
        ))
        .push(
            text("Confirm market data retention rights first. Uses your selected option feed and paper credentials. Leave orders and full automation off for collection.")
                .size(12)
                .color(p.muted),
        );

    let sec_card = padded_card(
        p,
        "SEC collection",
        "Evidence archive · collection works with automation off",
        None,
        container(sec_col).padding([16, 20]).into(),
    );

    let sec_ok = src["sec"].as_bool() == Some(true) || s["config"]["contact"].as_str().is_some_and(|c| c.contains('@'));
    let cred_rows = [
        ("Alpaca quotes", src["alpaca_data"].as_bool() == Some(true)),
        ("SEC contact", sec_ok),
        ("FRED", src["fred"].as_bool() == Some(true)),
        ("CourtListener", src["courtlistener"].as_bool() == Some(true)),
        ("Massive / Polygon", src["massive"].as_bool() == Some(true)),
        ("Tradier", src["tradier"].as_bool() == Some(true)),
        ("Azure SQL", src["azure_sql"].as_bool() == Some(true)),
    ];
    let mut cred_col = column![].spacing(10);
    for (idx, (lbl, set)) in cred_rows.into_iter().enumerate() {
        if idx > 0 {
            cred_col = cred_col.push(rule_divider(p));
        }
        cred_col = cred_col.push(kpi_row(
            p,
            lbl,
            tag_pill(
                p,
                if set { "Set" } else { "Unset" },
                if set { TagTone::Pos } else { TagTone::Neutral },
            )
            .into(),
        ));
    }
    cred_col = cred_col.push(
        text("Run DeepGreen --init-env to create a template. Use --check-env to inspect settings and --fetch for one-time downloads. Local Ollama needs no key.")
            .size(12)
            .color(p.muted),
    );
    let cred_card = padded_card(
        p,
        "Data credentials",
        "Local configuration only. Access has not been tested.",
        None,
        container(cred_col).padding([16, 20]).into(),
    );

    let az_ready = s["azure_ready"].as_bool() == Some(true);
    let az_env_on = s["azure_enabled"].as_bool() == Some(true);
    let az_busy = s["azure_busy"].as_bool() == Some(true);
    let az_last = s["last_azure_sync"].as_i64().unwrap_or(0);
    let az_err = s["azure_sync_error"].as_str().unwrap_or("");
    let az_info = &s["azure_sync_info"];
    let mut az_col = column![
        kpi_row(
            p,
            "SQL credentials",
            tag_pill(
                p,
                if az_ready { "Available" } else { "Not set" },
                if az_ready { TagTone::Pos } else { TagTone::Warn },
            )
            .into(),
        ),
        rule_divider(p),
        kpi_row(
            p,
            "Environment switch",
            tag_pill(
                p,
                if az_env_on { "Enabled" } else { "Disabled" },
                if az_env_on { TagTone::Pos } else { TagTone::Neutral },
            )
            .into(),
        ),
        rule_divider(p),
        kpi_row(
            p,
            "Last sync",
            tag_pill(
                p,
                if az_busy {
                    "Syncing…".into()
                } else if az_last > 0 {
                    fmt_dt(az_last)
                } else {
                    "Not synced".into()
                },
                if !az_err.is_empty() {
                    TagTone::Warn
                } else if az_last > 0 {
                    TagTone::Pos
                } else {
                    TagTone::Neutral
                },
            )
            .into(),
        ),
        rule_divider(p),
        settings_toggle(
            p,
            "Push ongoing operations telemetry to Azure SQL",
            sf.azure_telemetry,
            |b| Message::UpdateSettingsForm(SettingsField::AzureTelemetry(b)),
        ),
    ]
    .spacing(10);

    if let Some(srv) = az_info["server"].as_str().filter(|x| !x.is_empty()) {
        let db_name = az_info["database"].as_str().unwrap_or("");
        let inst = az_info["instance_id"].as_str().unwrap_or("");
        az_col = az_col.push(
            text(format!("Target: {srv} / {db_name} · Instance: {inst}"))
                .size(11.5)
                .font(FONT_MONO)
                .color(p.muted),
        );
    }
    if !az_err.is_empty() {
        az_col = az_col.push(alert_box(p, AlertTone::Warn, az_err));
    }
    az_col = az_col.push(
        text("Pushes heartbeats, pipeline progress, activity logs, Alpaca paper ledgers, model/MVO targets, briefs, and collector health. Raw SEC documents, quote samples, and raw bars are never pushed.")
            .size(12)
            .color(p.muted),
    );
    let azure_card = padded_card(
        p,
        "Azure SQL telemetry",
        "Remote operations monitoring · excludes raw collected data",
        Some(
            capsule_btn(
                p,
                if az_busy { "Syncing…" } else { "Push now" },
                BtnKind::Default,
                (az_ready && !az_busy).then_some(Message::SyncAzure),
                true,
            )
            .into(),
        ),
        container(az_col).padding([16, 20]).into(),
    );

    let ws_card = padded_card(
        p,
        "Workspace",
        "Local SQLite storage & JSON inbox",
        None,
        container(
            column![
                container(text(val_str(&s["directory"])).size(12).font(FONT_MONO).color(p.ink))
                    .width(Length::Fill)
                    .padding([10, 12])
                    .style(well_style(p, 11.0)),
                rule_divider(p),
                settings_toggle(p, "Import JSON from the inbox folder", sf.inbox, |b| Message::UpdateSettingsForm(SettingsField::Inbox(b))),
                text("Write a temporary file and rename it to .json once complete. The app moves each batch into processed or rejected.")
                    .size(12)
                    .color(p.muted),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    let a11y_card = padded_card(
        p,
        "Appearance & accessibility",
        "Liquid Glass materials & Apple motion preferences",
        None,
        container(
            column![
                settings_toggle(p, "Reduce motion (disable springs & slides)", app.reduced_motion, Message::SetReducedMotion),
                rule_divider(p),
                settings_toggle(p, "Reduce transparency (solid glass surfaces)", app.reduced_transparency, Message::SetReducedTransparency),
                rule_divider(p),
                settings_toggle(p, "Increase contrast (defined borders)", app.high_contrast, Message::SetHighContrast),
            ]
            .spacing(10),
        )
        .padding([16, 20])
        .into(),
    );

    column![
        head,
        row![
            column![alpaca_card, risk_card, agent_card, sig_card]
                .spacing(16)
                .width(Length::FillPortion(1)),
            column![sec_card, cred_card, azure_card, ws_card, a11y_card]
                .spacing(16)
                .width(Length::FillPortion(1)),
        ]
        .spacing(16)
        .width(Length::Fill),
    ]
    .spacing(16)
    .width(Length::Fill)
    .into()
}

/* ---------- Inspector Sheet Overlay ---------- */

pub fn inspector_sheet<'a>(app: &'a DesktopApp, p: GlassPalette) -> Option<Element<'a, Message>> {
    let kind = app.inspector.as_ref()?;
    let (eyebrow, heading, body, foot) = match kind {
        InspectorKind::Reports { archived, page, .. } => report_history(p, *archived, page),
        InspectorKind::Signal(key) => build_signal_inspector(app, p, key)?,
        InspectorKind::Alpha(ticker) => build_alpha_inspector(app, p, ticker)?,
        InspectorKind::Trade(seq) => build_trade_inspector(app, p, *seq)?,
        InspectorKind::McpTool { name, output } => build_mcp_inspector(app, p, name, output.as_deref())?,
        InspectorKind::ArchiveQueue { all, offset, rows } => {
            build_archive_queue_inspector(p, *all, *offset, rows)
        }
        InspectorKind::ArchiveDocument { key, doc } => {
            build_archive_document_inspector(app, p, key, doc)
        }
    };

    let head_inner = container(
        row![
            column![
                text(eyebrow.to_ascii_uppercase()).size(11).font(FONT_BOLD).color(p.muted),
                text(heading).size(18).font(FONT_BOLD).color(p.ink),
            ]
            .spacing(2)
            .width(Length::Fill),
            button(text("✕").size(13).font(FONT_BOLD))
                .width(32)
                .height(32)
                .on_press(Message::CloseSheet)
                .style(glass_button_style(p, BtnKind::Default)),
        ]
        .align_y(Alignment::Center)
        .spacing(10),
    )
    .width(Length::Fill)
    .padding([16, 20]);

    let drag_head = mouse_area(head_inner)
        .on_press(Message::SheetDragStart)
        .interaction(iced::mouse::Interaction::Grab);

    let mut sheet_col = column![
        drag_head,
        rule_divider(p),
        scrollable(container(body).width(Length::Fill).padding([18, 20]))
            .id(iced::widget::Id::new("inspector-scroll"))
            .height(Length::Fill)
            .style(glass_scrollable_style(p)),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    if let Some(foot_row) = foot {
        sheet_col = sheet_col.push(rule_divider(p));
        sheet_col = sheet_col.push(
            container(foot_row)
                .width(Length::Fill)
                .padding([14, 20])
                .style(move |_| container::Style {
                    background: Some(Background::Color(p.well)),
                    ..container::Style::default()
                }),
        );
    }

    Some(
        container(sheet_col)
            .width(470)
            .height(Length::Fill)
            .style(sheet_style(p))
            .into(),
    )
}

fn build_signal_inspector<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    key: &str,
) -> Option<(&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>)> {
    let o = app.snapshot["rankings"]
        .as_array()?
        .iter()
        .find(|x| x["key"].as_str() == Some(key))?;
    let r = &o["row"];
    let q = &r["option"];
    let ticker = val_str(&r["ticker"]);
    let gate = entry_status(o).to_string();
    let verified = r["verified"].as_bool() == Some(true);
    let score = o["score"].as_f64().unwrap_or(0.0);
    let actionable = app.snapshot["config"]["alpaca"].as_bool() == Some(true)
        && app.snapshot["writes"].as_bool() == Some(true)
        && app.snapshot["paper_keys"].as_bool() == Some(true)
        && !app.demo;

    let fam = ["Legal", "Earnings", "Footnotes", "Insiders", "BDC", "Forecast"];
    let mut sig_col = column![].spacing(10);
    for (idx, lbl) in fam.iter().enumerate() {
        if idx > 0 {
            sig_col = sig_col.push(rule_divider(p));
        }
        let val = r["signals"].as_array().and_then(|a| a.get(idx)).and_then(|v| v.as_f64());
        let right: Element<'a, Message> = match val {
            Some(v) => row![bipolar_meter(v, p), signed_text(p, Some(v), 3)]
                .align_y(Alignment::Center)
                .spacing(8)
                .into(),
            None => text("—").size(12.5).color(p.muted).into(),
        };
        sig_col = sig_col.push(kpi_row(p, *lbl, right));
    }

    let scan = app.snapshot["last_screen"]["symbols"].as_array().and_then(|items|
        items.iter().find(|x| x["ticker"] == ticker && x["at"] == r["at"]));
    let mut coverage = column![].spacing(8);
    if let Some(x) = scan {
        let reasons = counts(&x["rejected"]);
        coverage = coverage.push(text(format!("{} · {} listed · {} qualified · {} within budget",
            val_str(&x["feed"]), x["listed"],x["qualified"],x["fits_budget"])).size(13).color(p.ink_2));
        if !reasons.is_empty() {
            coverage = coverage.push(text(reasons).size(12).color(p.muted));
        }
        if let Some(e) = x["error"].as_str() {
            coverage = coverage.push(alert_box(p,AlertTone::Warn,e));
        }
        coverage = coverage.push(text(format!("Option · {}    Stock · {}",
            val_str(&x["outcome"]), val_str(&x["stock_outcome"]))).size(12.5).color(p.ink));
    }
    if let Some(stock) = r.get("stock").filter(|v| !v.is_null()) {
        let ticket = &o["stock_ticket"];
        let info = if ticket.is_null() { val_str(&o["stock_gate"]) } else {
            format!("{} shares · {} outlay · {} stressed net",
                val_str(&ticket["qty"]),fmt_cents(ticket["debit_cents"].as_i64().unwrap_or(0)),
                fmt_cents(ticket["stress_net"].as_i64().unwrap_or(0)))
        };
        coverage = coverage.push(padded_card(p,"Long stock",val_str(&o["stock_gate"]),None,
            container(column![
                text(format!("Pure alpha {:+.3} · MVO weight {:.2}%",stock["alpha_pure"].as_f64().unwrap_or(0.),
                    stock["opt_weight"].as_f64().unwrap_or(0.)*100.)).size(13).color(p.ink),
                text(format!("IEX bid {} · ask {}",fmt_cents(stock["iex"]["bid"].as_i64().unwrap_or(0)),
                    fmt_cents(stock["iex"]["ask"].as_i64().unwrap_or(0)))).size(13).color(p.ink),
                text(info).size(13).font(FONT_SEMIBOLD).color(p.ink),
            ].spacing(6)).padding([12,14]).into()));
    }
    let opt_block: Element<'a, Message> = if !q.is_null() {
        let right = val_str(&q["right"]).to_ascii_uppercase();
        let feed = val_str(&q["feed"]);
        let strike = fmt_usd_opt(q["strike"].as_f64().map(|x| x / 100.0));
        let expiry = val_str(&q["expiry"]);
        let bid = fmt_usd_opt(q["bid"].as_f64().map(|x| x / 100.0));
        let ask_sh = fmt_usd_opt(q["ask"].as_f64().map(|x| x / 100.0));
        let ask_ctr = fmt_usd_opt(q["ask"].as_f64());
        let delta = q["delta"].as_f64().unwrap_or(0.0);
        let oi = q["oi"].as_i64().unwrap_or(0);
        let sz = q["size"].as_i64().unwrap_or(0);

        padded_card(
            p,
            "Candidate option contract",
            val_str(&o["gate"]),
            Some(tag_pill(p, format!("{right} · {feed}"), TagTone::Neutral).into()),
            container(
                column![
                    kpi_row(p, "Strike & expiry", text(format!("{strike} · {expiry}")).size(12.5).font(FONT_BOLD).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Bid / Ask (per share)", text(format!("{bid} / {ask_sh}")).size(12.5).font(FONT_MONO_BOLD).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Max single-contract outlay", text(ask_ctr).size(12.5).font(FONT_MONO_BOLD).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Delta / OI / Size", text(format!("{delta:.2} · {oi} · {sz}")).size(12.5).font(FONT_MONO).color(p.ink_2).into()),
                    rule_divider(p),
                    kpi_row(
                        p,
                        "Base / Stress net",
                        row![
                            signed_text(p, q["base_net"].as_f64().map(|x| x / 100.0), 2),
                            text(" / ").size(12).color(p.muted),
                            signed_text(p, q["stress_net"].as_f64().map(|x| x / 100.0), 2),
                        ]
                        .into(),
                    ),
                ]
                .spacing(9),
            )
            .padding([14, 16])
            .into(),
        )
    } else {
        alert_box(p, AlertTone::Info, "No option quote attached to this observation.").into()
    };

    let body = column![
        row![
            tag_pill(p, gate.clone(), gate_tone(&gate)),
            tag_pill(
                p,
                if verified { "Verified" } else { o["scheduled_basis"].as_str().unwrap_or("Unverified") },
                if verified { TagTone::Pos } else { TagTone::Warn },
            ),
            tag_pill(
                p,
                format!("Composite {}{score:.3}", if score > 0.0 { "+" } else { "" }),
                TagTone::Neutral,
            ),
        ]
        .spacing(8),
        padded_card(
            p,
            "Evidence & chronology",
            "",
            None,
            container(
                column![
                    text(val_str(&r["evidence"])).size(13).color(p.ink),
                    rule_divider(p),
                    kpi_row(p, "Observed at", text(fmt_dt(r["at"].as_i64().unwrap_or(0))).size(12).font(FONT_MONO).color(p.ink_2).into()),
                    rule_divider(p),
                    kpi_row(p, "Event at", text(fmt_dt(r["event_at"].as_i64().unwrap_or(0))).size(12).font(FONT_MONO).color(p.ink_2).into()),
                ]
                .spacing(9),
            )
            .padding([14, 16])
            .into(),
        ),
        padded_card(
            p,
            "Signed signal families",
            "",
            None,
            container(sig_col).padding([14, 16]).into(),
        ),
        coverage,
        opt_block,
    ]
    .spacing(14)
    .width(Length::Fill);

    let mut foot_btns: Vec<Element<'a, Message>> = vec![];
    if !verified && r["signals"].as_array().is_some_and(|v|v.iter().take(5).any(|x|!x.is_null())) {
        foot_btns.push(
            capsule_btn(p, "Verify observation", BtnKind::Secondary, Some(Message::VerifyRow(key.to_string())), false)
                .into(),
        );
    }
    if verified && !app.demo && o["review_active"] == true && r["signals"].as_array().is_some_and(|v| v.iter().take(5).any(|x| !x.is_null())) {
        foot_btns.push(capsule_btn(p, "Refresh prices", BtnKind::Secondary,
            (app.snapshot["signal_busy"] != true).then(||Message::RefreshReview(key.to_string())), false).into());
    }
    if actionable && verified && !r["stock"].is_null() {
        let enabled = o["stock_requestable"]==true && app.snapshot["paper_busy"] != true && app.snapshot["book"]["halted"] != true;
        foot_btns.push(capsule_btn(p,"Buy stock",BtnKind::Primary,
            enabled.then(||Message::ConfirmOrder {action:"buy_stock".into(),key:key.to_string()}),false).into());
    }
    if actionable && !q.is_null() && verified {
        let disabled = o["option_requestable"]!=true || app.snapshot["paper_busy"].as_bool() == Some(true)
            || app.snapshot["book"]["halted"].as_bool() == Some(true);
        foot_btns.push(
            capsule_btn(
                p,
                "Buy option",
                BtnKind::Primary,
                (!disabled).then(|| Message::ConfirmOrder {
                    action: "buy".into(),
                    key: key.to_string(),
                }),
                false,
            )
            .into(),
        );
    }
    let foot = if foot_btns.is_empty() {
        None
    } else {
        let mut r = row![space::horizontal()].spacing(8).align_y(Alignment::Center);
        for b in foot_btns {
            r = r.push(b);
        }
        Some(r.into())
    };

    Some(("Observation inspector", ticker, body.into(), foot))
}

fn build_alpha_inspector<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    ticker: &str,
) -> Option<(&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>)> {
    let la = &app.snapshot["latest_alpha"];
    let a = la["assets"]
        .as_array()?
        .iter()
        .find(|x| x["ticker"].as_str() == Some(ticker))?;
    let d = la["details"]
        .as_array()
        .and_then(|arr| arr.iter().find(|x| x["ticker"].as_str() == Some(ticker)));
    let fmt_pct = |v: Option<f64>| -> String {
        v.filter(|n| n.is_finite())
            .map(|n| format!("{:.2}%", n * 100.0))
            .unwrap_or_else(|| "—".into())
    };

    let body = column![
        row![
            tag_pill(p, val_str(&a["sector"]), TagTone::Neutral),
            tag_pill(
                p,
                format!("MVO Weight {}", fmt_pct(a["opt_weight"].as_f64())),
                TagTone::Pos,
            ),
        ]
        .spacing(8),
        padded_card(
            p,
            "Model return forecasts",
            "",
            None,
            container(
                column![
                    kpi_row(p, "Tempus TFT", text(fmt_pct(d.and_then(|x| x["tft_r_hat_h"].as_f64()))).size(13).font(FONT_MONO_BOLD).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Kronos-small", text(fmt_pct(d.and_then(|x| x["kronos_r_hat_h"].as_f64()))).size(13).font(FONT_MONO_BOLD).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Chronos-Bolt-small", text(fmt_pct(d.and_then(|x| x["chronos_r_hat_h"].as_f64()))).size(13).font(FONT_MONO_BOLD).color(p.ink).into()),
                ]
                .spacing(9),
            )
            .padding([14, 16])
            .into(),
        ),
        padded_card(
            p,
            "Factor neutralization & sizing",
            "",
            None,
            container(
                column![
                    kpi_row(p, "Close", text(fmt_usd_opt(a["close"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Market Beta", signed_text(p, a["mkt_beta"].as_f64(), 3)),
                    rule_divider(p),
                    kpi_row(p, "SMB Exposure", signed_text(p, a["smb_exposure"].as_f64(), 3)),
                    rule_divider(p),
                    kpi_row(p, "Alpha Pure", signed_text(p, a["alpha_pure"].as_f64(), 4)),
                    rule_divider(p),
                    kpi_row(p, "Sigma Idio (daily)", text(fmt_pct(a["sigma_idio_daily"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink_2).into()),
                    rule_divider(p),
                    kpi_row(p, "Target Dollars", text(fmt_usd_opt(a["target_dollars"].as_f64())).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Option Signal", signed_text(p, a["option_signal"].as_f64(), 3)),
                ]
                .spacing(9),
            )
            .padding([14, 16])
            .into(),
        ),
    ]
    .spacing(14)
    .width(Length::Fill);

    Some(("Alpha & factor breakdown", ticker.to_string(), body.into(), None))
}

fn build_trade_inspector<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    seq: usize,
) -> Option<(&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>)> {
    let r = app.bt_report.as_ref()?;
    let ledger = match app.bt_ledger {
        BtLedgerChoice::Capped => &r.capped_ledger,
        BtLedgerChoice::Uncapped => &r.uncapped_ledger,
    };
    let tr = ledger.trades.iter().find(|x| x.seq == seq)?;

    let body = column![
        row![
            tag_pill(p, &ledger.label, TagTone::Neutral),
            tag_pill(
                p,
                &tr.status,
                if tr.net_pnl_cents > 0 { TagTone::Pos } else { TagTone::Warn },
            ),
        ]
        .spacing(8),
        padded_card(
            p,
            "Simulated contract execution",
            "",
            None,
            container(
                column![
                    kpi_row(p, "Trade #", text(tr.seq.to_string()).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Sector / Feed", text(format!("{} · {}", tr.sector, tr.feed)).size(12.5).color(p.ink_2).into()),
                    rule_divider(p),
                    kpi_row(p, "Entry time", text(fmt_dt(tr.entry_at)).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Exit time", text(tr.exit_at.map(fmt_dt).unwrap_or_else(|| "Open MTM".into())).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Entry ask", text(fmt_cents(tr.entry_ask_cents)).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Exit bid", text(fmt_cents(tr.exit_bid_cents)).size(12.5).font(FONT_MONO).color(p.ink).into()),
                    rule_divider(p),
                    kpi_row(p, "Fees", text(fmt_cents(tr.fees_cents)).size(12.5).font(FONT_MONO).color(p.muted).into()),
                    rule_divider(p),
                    kpi_row(p, "Net P&L", signed_text(p, Some(tr.net_pnl_cents as f64 / 100.0), 2)),
                    rule_divider(p),
                    kpi_row(p, "Exit reason", text(&tr.exit_reason).size(12.5).color(p.ink_2).into()),
                ]
                .spacing(9),
            )
            .padding([14, 16])
            .into(),
        ),
        alert_box(
            p,
            AlertTone::Info,
            "Simulated historical trades live exclusively in isolated backtest tables and never touch Alpaca Paper ledgers.",
        ),
    ]
    .spacing(14)
    .width(Length::Fill);

    Some(("Simulated trade audit", tr.option_symbol.clone(), body.into(), None))
}

fn build_mcp_inspector<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    name: &str,
    output: Option<&str>,
) -> Option<(&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>)> {
    let t = app
        .mcp_tools
        .as_ref()?
        .iter()
        .find(|x| x["name"].as_str() == Some(name))?;
    let schema = serde_json::to_string_pretty(&t["inputSchema"]).unwrap_or_else(|_| "{}".into());

    let mut col = column![
        text(val_str(&t["description"])).size(13).color(p.muted),
        column![
            text("Arguments (JSON)").size(12.5).font(FONT_SEMIBOLD).color(p.ink),
            text_editor(&app.mcp_args_content)
                .on_action(Message::McpArgsAction)
                .height(140)
                .padding([10, 12])
                .font(FONT_MONO)
                .style(glass_editor_style(p)),
        ]
        .spacing(6),
        capsule_btn(
            p,
            "Run read-only tool",
            BtnKind::Primary,
            Some(Message::RunMcpTool(name.to_string())),
            false,
        ),
    ]
    .spacing(12)
    .width(Length::Fill);

    if let Some(out) = output {
        col = col.push(
            column![
                text("TOOL OUTPUT").size(11).font(FONT_BOLD).color(p.muted),
                container(
                    scrollable(text(out.to_string()).size(11.5).font(FONT_MONO).color(p.ink))
                        .height(210)
                        .style(glass_scrollable_style(p))
                )
                .width(Length::Fill)
                .padding([10, 12])
                .style(well_style(p, 11.0)),
            ]
            .spacing(6),
        );
    }

    col = col.push(
        column![
            text("INPUT SCHEMA").size(11).font(FONT_BOLD).color(p.muted),
            container(
                scrollable(text(schema).size(11.5).font(FONT_MONO).color(p.ink_2))
                    .height(180)
                    .style(glass_scrollable_style(p))
            )
            .width(Length::Fill)
            .padding([10, 12])
            .style(well_style(p, 11.0)),
        ]
        .spacing(6),
    );

    Some(("MCP read-only tool", name.to_string(), col.into(), None))
}

fn build_archive_queue_inspector<'a>(
    p: GlassPalette,
    all: bool,
    offset: i64,
    rows: &'a [Value],
) -> (&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>) {
    let mut col = column![].spacing(10).width(Length::Fill);
    let shown = &rows[..rows.len().min(30)];
    if shown.is_empty() {
        col = col.push(
            text("No matching documents.")
                .size(13)
                .color(p.muted),
        );
    } else {
        for r in shown {
            let f = &r["filing"];
            let rkey = val_str(&r["key"]);
            let issuer = f["issuer"]
                .as_str()
                .filter(|x| !x.is_empty())
                .or_else(|| f["cik"].as_str())
                .unwrap_or("—")
                .to_string();
            let ftype = val_str(&f["type"]);
            let filed = val_str(&f["filed"]);
            let seen = fmt_dt(r["seen"].as_i64().unwrap_or(0));
            let ret = fmt_dt(r["retrieved"].as_i64().unwrap_or(0));
            let last_lbl = r["last"].as_str().filter(|s| !s.is_empty());

            let mut item = column![
                row![
                    column![
                        text(issuer).size(14).font(FONT_BOLD).color(p.ink),
                        text(format!("{ftype} · {filed}")).size(12).color(p.muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    capsule_btn(
                        p,
                        "Inspect",
                        BtnKind::Default,
                        Some(Message::OpenArchiveDocument(rkey.clone())),
                        true,
                    ),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
                text(rkey).size(12).font(FONT_MONO).color(p.ink_2),
                text(format!("First seen {seen} · Saved {ret}"))
                    .size(12)
                    .color(p.muted),
            ]
            .spacing(6);

            if let Some(lbl) = last_lbl {
                item = item.push(tag_pill(p, lbl.to_string(), TagTone::Neutral));
            }

            col = col.push(
                container(item)
                    .width(Length::Fill)
                    .padding([12, 14])
                    .style(well_style(p, 12.0)),
            );
        }
    }

    let foot = row![
        capsule_btn(
            p,
            "Previous",
            BtnKind::Default,
            (offset > 0).then(|| Message::OpenArchiveQueue {
                all,
                offset: (offset - 30).max(0),
            }),
            false,
        ),
        capsule_btn(
            p,
            "Next",
            BtnKind::Default,
            (rows.len() > 30).then(|| Message::OpenArchiveQueue {
                all,
                offset: offset + 30,
            }),
            false,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    (
        "Evidence archive",
        if all {
            "All documents".into()
        } else {
            "Awaiting review".into()
        },
        col.into(),
        Some(foot.into()),
    )
}

fn build_archive_document_inspector<'a>(
    app: &'a DesktopApp,
    p: GlassPalette,
    key: &str,
    doc: &'a Value,
) -> (&'static str, String, Element<'a, Message>, Option<Element<'a, Message>>) {
    let url = val_str(&doc["url"]);
    let hash = val_str(&doc["hash"]);
    let meta = &doc["metadata"];
    let reviews = doc["reviews"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let symbols: Vec<String> = doc["symbols"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut meta_lines = vec![format!("SHA-256 {hash}")];
    if !meta.is_null() {
        let ev_date = meta["event_date"].as_str().unwrap_or("—");
        let seen = fmt_dt(meta["first_seen_at"].as_i64().unwrap_or(0));
        let pub_t = fmt_dt(meta["public_at"].as_i64().unwrap_or(0));
        let ret_t = fmt_dt(meta["retrieved_at"].as_i64().unwrap_or(0));
        meta_lines.push(format!(
            "Filed {ev_date} · Seen {seen} · Public {pub_t} · Retrieved {ret_t}"
        ));
        if let Some(parent) = meta["amendment_parent"].as_str().filter(|s| !s.is_empty()) {
            meta_lines.push(format!("Amendment parent {parent}"));
        }
    }

    let mut col = column![
        row![
            button(text("View on SEC.gov").size(12.5).font(FONT_SEMIBOLD))
                .padding([5, 10])
                .on_press(Message::OpenExternalUrl(url))
                .style(link_button_style(p)),
            space::horizontal(),
        ],
        container(text(meta_lines.join("\n")).size(11.5).font(FONT_MONO).color(p.ink_2))
            .width(Length::Fill)
            .padding([8, 12])
            .style(well_style(p, 10.0)),
    ]
    .spacing(10)
    .width(Length::Fill);

    for rv in reviews {
        let vt = fmt_dt(rv["validated"].as_i64().unwrap_or(0));
        let lbl = val_str(&rv["label"]);
        let st = val_str(&rv["status"]);
        let nt = val_str(&rv["note"]);
        col = col.push(
            text(format!("{vt} · {lbl} · {st} · {nt}"))
                .size(12)
                .color(p.ink_2),
        );
    }

    col = col.push(
        column![
            text("Archived source").size(12.5).font(FONT_SEMIBOLD).color(p.ink),
            text_editor(&app.archive_review.source_content)
                .on_action(Message::ArchiveSourceAction)
                .height(210)
                .padding([10, 12])
                .font(FONT_MONO)
                .style(glass_editor_style(p)),
        ]
        .spacing(6),
    );

    if symbols.is_empty() {
        col = col.push(
            text("Map this CIK to a security in Settings before reviewing it.")
                .size(12.5)
                .color(p.warn),
        );
        return (
            "Complete SEC submission",
            key.to_string(),
            col.into(),
            None,
        );
    }

    let ar = &app.archive_review;
    let families: &'static [&'static str] = &["legal", "footnotes", "earnings", "insiders", "bdc"];
    let labels: &'static [&'static str] =
        &["ambiguous", "changed", "unchanged", "rejected", "withdrawn"];

    col = col.push(capsule_btn(
        p,
        "Use selected passage",
        BtnKind::Default,
        Some(Message::CopySelectedPassage),
        false,
    ));

    col = col.push(
        column![
            text("Exact evidence passage").size(12.5).font(FONT_SEMIBOLD).color(p.ink),
            text_editor(&ar.passage)
                .on_action(|a| Message::UpdateArchiveReview(ReviewField::PassageAction(a)))
                .placeholder("Select text above and click Use selected passage, or paste exact substring")
                .height(95)
                .padding([9, 12])
                .font(FONT_MONO)
                .style(glass_editor_style(p)),
        ]
        .spacing(5),
    );

    let sym_picker = column![
        text("Security").size(12).color(p.muted),
        pick_list(symbols, Some(ar.ticker.clone()), |v| {
            Message::UpdateArchiveReview(ReviewField::Ticker(v))
        })
        .padding([8, 10])
        .text_size(13)
        .width(Length::Fill)
        .style(glass_pick_list_style(p))
        .menu_style(glass_menu_style(p)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1));

    let fam_picker = column![
        text("Family").size(12).color(p.muted),
        pick_list(families, Some(ar.family.as_str()), |v| {
            Message::UpdateArchiveReview(ReviewField::Family(v.to_string()))
        })
        .padding([8, 10])
        .text_size(13)
        .width(Length::Fill)
        .style(glass_pick_list_style(p))
        .menu_style(glass_menu_style(p)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1));

    let lbl_picker = column![
        text("Finding").size(12).color(p.muted),
        pick_list(labels, Some(ar.label.as_str()), |v| {
            Message::UpdateArchiveReview(ReviewField::Label(v.to_string()))
        })
        .padding([8, 10])
        .text_size(13)
        .width(Length::Fill)
        .style(glass_pick_list_style(p))
        .menu_style(glass_menu_style(p)),
    ]
    .spacing(4)
    .width(Length::FillPortion(1));

    col = col.push(row![sym_picker, fam_picker, lbl_picker].spacing(8).width(Length::Fill));

    col = col.push(
        row![
            labeled_input(p, "Signed score (−1..1)", &ar.signal, "optional unless changed", |v| {
                Message::UpdateArchiveReview(ReviewField::Signal(v))
            }),
            labeled_input(p, "Matter ID", &ar.matter, "optional", |v| {
                Message::UpdateArchiveReview(ReviewField::Matter(v))
            }),
            labeled_input(p, "Original key (amendment)", &ar.parent, "CIK/accession", |v| {
                Message::UpdateArchiveReview(ReviewField::Parent(v))
            }),
        ]
        .spacing(8)
        .width(Length::Fill),
    );

    col = col.push(
        row![
            labeled_input(p, "Issuer role", &ar.issuer_role, "defendant / issuer", |v| {
                Message::UpdateArchiveReview(ReviewField::IssuerRole(v))
            }),
            labeled_input(p, "Event type", &ar.event_type, "reserve / ruling / eps", |v| {
                Message::UpdateArchiveReview(ReviewField::EventType(v))
            }),
            labeled_input(p, "Stage", &ar.stage, "allegation / settlement", |v| {
                Message::UpdateArchiveReview(ReviewField::Stage(v))
            }),
        ]
        .spacing(8)
        .width(Length::Fill),
    );

    col = col.push(
        row![
            labeled_input(p, "Min amount", &ar.amount_min, "optional", |v| {
                Message::UpdateArchiveReview(ReviewField::AmountMin(v))
            }),
            labeled_input(p, "Max amount", &ar.amount_max, "optional", |v| {
                Message::UpdateArchiveReview(ReviewField::AmountMax(v))
            }),
            labeled_input(p, "Currency", &ar.currency, "USD", |v| {
                Message::UpdateArchiveReview(ReviewField::Currency(v))
            }),
        ]
        .spacing(8)
        .width(Length::Fill),
    );

    col = col.push(
        column![
            text("Review note").size(12.5).font(FONT_SEMIBOLD).color(p.ink),
            text_editor(&ar.note)
                .on_action(|a| Message::UpdateArchiveReview(ReviewField::NoteAction(a)))
                .height(80)
                .padding([9, 12])
                .style(glass_editor_style(p)),
        ]
        .spacing(5),
    );

    col = col.push(
        text("Missing timing evidence, old filings and ambiguous findings are quarantined. A new revision applies only to future decisions.")
            .size(12)
            .color(p.muted),
    );

    let foot = capsule_btn(
        p,
        "Save review",
        BtnKind::Primary,
        Some(Message::SubmitArchiveReview(key.to_string())),
        false,
    );

    (
        "Complete SEC submission",
        key.to_string(),
        col.into(),
        Some(foot.into()),
    )
}

/* ---------- Confirmation Modal & Swipeable Toast ---------- */

pub fn confirm_modal<'a>(c: &'a ConfirmState, p: GlassPalette) -> Element<'a, Message> {
    let mut col = column![
        column![
            text(c.eyebrow.to_ascii_uppercase())
                .size(11)
                .font(FONT_BOLD)
                .color(p.muted),
            text(&c.title).size(18).font(FONT_BOLD).color(p.ink),
        ]
        .spacing(3),
        text(&c.message).size(13.5).color(p.ink_2),
    ]
    .spacing(12);

    if !c.summary.is_empty() {
        let mut sum_col = column![].spacing(6);
        for (k, v) in &c.summary {
            sum_col = sum_col.push(
                row![
                    text(k).size(12.5).color(p.muted).width(Length::Fill),
                    text(v).size(12.5).font(FONT_BOLD).color(p.ink),
                ]
                .align_y(Alignment::Center),
            );
        }
        col = col.push(
            container(sum_col)
                .width(Length::Fill)
                .padding([12, 14])
                .style(well_style(p, 16.0)),
        );
    }

    col = col.push(
        row![
            space::horizontal(),
            capsule_btn(p, "Cancel", BtnKind::Default, Some(Message::ConfirmResolve(false)), false),
            capsule_btn(
                p,
                &c.confirm_label,
                c.confirm_kind,
                Some(Message::ConfirmResolve(true)),
                false,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );

    container(col)
        .width(460)
        .padding([22, 24])
        .style(sheet_style(p))
        .into()
}

pub fn toast_pill<'a>(msg: &'a str, bad: bool, p: GlassPalette) -> Element<'a, Message> {
    let dot_c = if bad { p.neg } else { p.pos };
    let dot_bg = if bad { p.neg_bg } else { p.pos_bg };
    let inner = container(
        row![
            container(space().width(8).height(8)).style(move |_| container::Style {
                background: Some(Background::Color(dot_c)),
                border: Border {
                    color: dot_bg,
                    width: 2.0,
                    radius: Radius::new(999.0),
                },
                ..container::Style::default()
            }),
            text(msg)
                .size(13)
                .font(FONT_SEMIBOLD)
                .color(if bad { p.neg } else { p.ink }),
        ]
        .align_y(Alignment::Center)
        .spacing(10),
    )
    .max_width(420)
    .padding([11, 18])
    .style(toast_style(p, bad));

    mouse_area(inner)
        .on_press(Message::ToastDragStart)
        .interaction(iced::mouse::Interaction::Grab)
        .into()
}

/* ---------- Form Field Enums ---------- */

#[derive(Debug, Clone)]
pub enum BtFormField {
    Cap(String),
    StartCash(String),
    BudgetPercent(String),
    ReserveDollars(String),
    MaxPositions(String),
    HoldSessions(String),
    DelaySecs(String),
    SpreadMult(String),
    FeeDollars(String),
    RandomCtrls(String),
    Bootstrap(String),
    ResearchCost(String),
    FeedFilter(String),
}

#[derive(Debug, Clone)]
pub enum ScFormField {
    Right(String),
    EntrySpot(String),
    ExitSpot(String),
    Strike(String),
    EntryDays(String),
    ExitDays(String),
    EntryBid(String),
    EntryAsk(String),
    EntryIv(String),
    IvShock(String),
}

#[derive(Debug, Clone)]
pub enum SettingsField {
    Model(String),
    Contact(String),
    Ciks(String),
    Watchlist(String),
    SignalInterval(String),
    RiskAversion(String),
    Risk(usize, String),
    MaxPositions(String),
    Alpaca(bool),
    DesktopAlerts(bool),
    Indicative(bool),
    Automation(bool),
    LocalFilingReview(bool),
    AlphaFallback(bool),
    Agent(bool),
    Autopilot(bool),
    FollowWatchlist(bool),
    Archive(bool),
    MassiveFilings(bool),
    CaptureQuotes(bool),
    HistoryDays(String),
    IssuerBookAction(text_editor::Action),
    Edgar(bool),
    Inbox(bool),
    AzureTelemetry(bool),
}

#[derive(Debug, Clone)]
pub enum ReviewField {
    Ticker(String),
    Family(String),
    Label(String),
    PassageAction(text_editor::Action),
    Signal(String),
    Matter(String),
    Parent(String),
    IssuerRole(String),
    EventType(String),
    Stage(String),
    AmountMin(String),
    AmountMax(String),
    Currency(String),
    NoteAction(text_editor::Action),
}

#[cfg(test)]
mod equity_series_tests {
    use super::*;
    use crate::backtest::{run_backtest, BacktestConfig, BacktestDataset};

    #[test]
    fn chart_marks_fills_and_skips_settlements_and_open_marks() {
        let ds = BacktestDataset::example();
        let cfg = BacktestConfig {
            max_open_positions: 3,
            random_controls: 0,
            bootstrap_iters: 0,
            ..Default::default()
        };
        let report = run_backtest(&ds, &cfg).unwrap();
        assert!(report.chronology.passed);
        let mut ledger = report.uncapped_ledger;
        ledger.trades.truncate(3);
        ledger.trades[1].exit_at = None;
        ledger.trades[1].status = "open_mtm".into();
        ledger.trades[2].exit_reason = "expiration".into();
        let mut markers = Vec::new();
        let points = equity_series(&ledger, &mut markers);
        assert_eq!(markers.iter().filter(|m| m.buy).count(), 3);
        assert_eq!(markers.iter().filter(|m| !m.buy).count(), 1);
        for m in markers {
            let trade = &ledger.trades[m.trade_index];
            assert_eq!(
                m.at,
                if m.buy {
                    trade.entry_at
                } else {
                    trade.exit_at.unwrap()
                }
            );
            assert!(points
                .iter()
                .any(|p| p.at == m.at && p.ret_pct == m.ret_pct));
            let text = fill_description(&m, trade);
            assert!(text.contains(&trade.option_symbol));
            assert!(text.contains(if m.buy { "Premium" } else { "Net" }));
        }
    }
}
