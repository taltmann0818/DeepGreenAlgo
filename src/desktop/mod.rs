//! Native Apple Liquid Glass desktop workstation powered by Iced.

pub(crate) mod glass;
mod views;

use crate::backtest::{BacktestConfig, BacktestReport};
use self::glass::{
    AppearanceMode, BtnKind, GlassPalette, Spring, VelocityTracker, glass_scrollable_style,
    project, rubberband,
};
use crate::pricing::ScenarioOutput;
use crate::risk::{Risk, LABELS};
use self::views::{BtFormField, ReviewField, ScFormField, SettingsField};
use crate::{App, DEMO_START, R, dispatch, environment};
use iced::event::{self, Event};
use iced::keyboard::{self, Event as KeyEvent, Key, key::Named};
use iced::mouse;
use iced::system;
use iced::theme::Mode;
use iced::time::Instant;
use iced::widget::{
    canvas, column, container, mouse_area, operation, scrollable, space, stack, text, text_editor,
    Id as WidgetId,
};
use iced::{
    Alignment, Background, Element, Length, Padding, Point, Size, Subscription, Task, Theme,
    Vector, window,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_IMPORT_BYTES: usize = 4_000_000;
const MAX_BACKTEST_UPLOAD_BYTES: usize = 16_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalGateFilter {
    All,
    Eligible,
    StudyOnly,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtLedgerChoice {
    Capped,
    Uncapped,
}

#[derive(Debug, Clone)]
pub enum InspectorKind {
    Reports { archived: bool, offset: i64, page: Value },
    Signal(String),
    Alpha(String),
    Trade(usize),
    McpTool {
        name: String,
        output: Option<String>,
    },
    ArchiveQueue {
        all: bool,
        offset: i64,
        rows: Vec<Value>,
    },
    ArchiveDocument {
        key: String,
        doc: Value,
    },
}

pub struct ArchiveReviewFormState {
    pub ticker: String,
    pub family: String,
    pub label: String,
    pub passage: text_editor::Content,
    pub signal: String,
    pub matter: String,
    pub parent: String,
    pub issuer_role: String,
    pub event_type: String,
    pub stage: String,
    pub amount_min: String,
    pub amount_max: String,
    pub currency: String,
    pub note: text_editor::Content,
    pub source_content: text_editor::Content,
}

impl Default for ArchiveReviewFormState {
    fn default() -> Self {
        Self {
            ticker: String::new(),
            family: "legal".into(),
            label: "ambiguous".into(),
            passage: text_editor::Content::new(),
            signal: String::new(),
            matter: String::new(),
            parent: String::new(),
            issuer_role: String::new(),
            event_type: String::new(),
            stage: String::new(),
            amount_min: String::new(),
            amount_max: String::new(),
            currency: String::new(),
            note: text_editor::Content::new(),
            source_content: text_editor::Content::new(),
        }
    }
}

impl ArchiveReviewFormState {
    fn load_doc(&mut self, doc: &Value) {
        let symbols = doc["symbols"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(ToString::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.ticker = symbols.into_iter().next().unwrap_or_default();
        self.family = "legal".into();
        self.label = "ambiguous".into();
        self.passage = text_editor::Content::new();
        self.signal.clear();
        self.matter.clear();
        self.parent = doc["metadata"]["amendment_parent"]
            .as_str()
            .unwrap_or("")
            .to_string();
        self.issuer_role.clear();
        self.event_type.clear();
        self.stage.clear();
        self.amount_min.clear();
        self.amount_max.clear();
        self.currency.clear();
        self.note = text_editor::Content::new();
        let txt = doc["text"].as_str().unwrap_or("");
        self.source_content = text_editor::Content::with_text(txt);
    }

    fn to_review_json(&self, key: &str, hash: &str) -> R<Value> {
        let parse_opt_f64 = |raw: &str, label: &str| -> R<Option<f64>> {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let v: f64 = trimmed
                .parse()
                .map_err(|_| format!("{label} must be a number"))?;
            if !v.is_finite() {
                return Err(format!("{label} must be finite"));
            }
            Ok(Some(v))
        };
        let signal = parse_opt_f64(&self.signal, "Signed score")?;
        let amount_min = parse_opt_f64(&self.amount_min, "Min amount")?;
        let amount_max = parse_opt_f64(&self.amount_max, "Max amount")?;
        let opt_str = |raw: &str| -> Option<String> {
            let t = raw.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        Ok(json!({
            "key": key,
            "hash": hash,
            "ticker": self.ticker,
            "family": self.family,
            "label": self.label,
            "passage": self.passage.text(),
            "note": self.note.text(),
            "matter": self.matter.trim(),
            "signal": signal,
            "parent": self.parent.trim(),
            "issuer_role": opt_str(&self.issuer_role),
            "event_type": opt_str(&self.event_type),
            "stage": opt_str(&self.stage),
            "amount_min": amount_min,
            "amount_max": amount_max,
            "currency": opt_str(&self.currency),
        }))
    }
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    ArchiveReports(i64),
    Order(crate::alpaca::Approval),
    AutopilotStart,
    Risk { config: Value, before: Risk, after: Risk },
}

#[derive(Debug, Clone)]
pub struct ConfirmState {
    pub eyebrow: String,
    pub title: String,
    pub message: String,
    pub summary: Vec<(String, String)>,
    pub confirm_label: String,
    pub confirm_kind: BtnKind,
    pub action: ConfirmAction,
}

#[derive(Debug, Clone)]
pub struct BtFormState {
    pub cap_dollars: String,
    pub starting_cash_dollars: String,
    pub budget_percent: String,
    pub reserve_dollars: String,
    pub max_open_positions: String,
    pub hold_sessions: String,
    pub approval_delay_secs: String,
    pub spread_multiplier: String,
    pub fee_dollars: String,
    pub random_controls: String,
    pub bootstrap_iters: String,
    pub research_expense_dollars: String,
    pub feed_filter: String,
}

impl Default for BtFormState {
    fn default() -> Self {
        Self {
            cap_dollars: "500".into(),
            starting_cash_dollars: "500".into(),
            budget_percent: "2".into(),
            reserve_dollars: "1.00".into(),
            max_open_positions: "1".into(),
            hold_sessions: "3".into(),
            approval_delay_secs: "0".into(),
            spread_multiplier: "1.0".into(),
            fee_dollars: "0.65".into(),
            random_controls: "1000".into(),
            bootstrap_iters: "1000".into(),
            research_expense_dollars: "0".into(),
            feed_filter: "any".into(),
        }
    }
}

impl BtFormState {
    fn to_config(&self) -> R<BacktestConfig> {
        let parse_f = |label: &str, s: &str| -> R<f64> {
            let v: f64 = s
                .trim()
                .parse()
                .map_err(|_| format!("Invalid {label}: {s}"))?;
            if !v.is_finite() {
                return Err(format!("Invalid {label}: {s}"));
            }
            Ok(v)
        };
        let parse_u = |label: &str, s: &str| -> R<usize> {
            s.trim()
                .parse::<usize>()
                .map_err(|_| format!("Invalid {label}: {s}"))
        };
        let parse_i = |label: &str, s: &str| -> R<i64> {
            s.trim()
                .parse::<i64>()
                .map_err(|_| format!("Invalid {label}: {s}"))
        };
        let dollars_to_cents = |label: &str, s: &str| -> R<i64> {
            let v = parse_f(label, s)?;
            if v < 0.0 || v > 1_000_000_000.0 {
                return Err(format!("{label} out of range"));
            }
            Ok((v * 100.0).round() as i64)
        };

        let max_open = parse_u("Max positions", &self.max_open_positions)?;
        if !(1..=50).contains(&max_open) {
            return Err("Max positions must be between 1 and 50".into());
        }
        let budget_percent = parse_f("Entry budget (%)", &self.budget_percent)?;
        if !(0.1..=100.0).contains(&budget_percent) {
            return Err("Entry budget must be between 0.1% and 100%".into());
        }
        let reserve = parse_f("Reserve ($)", &self.reserve_dollars)?;
        if !(0.0..=1000.0).contains(&reserve) || (reserve * 100.0).round() / 100.0 != reserve {
            return Err("Reserve must be $0 to $1,000 in whole cents".into());
        }
        let cfg = BacktestConfig {
            budget_pct: budget_percent / 100.0,
            reserve_cents: (reserve * 100.0).round() as i64,
            max_open_positions: max_open,
            cap_cents: dollars_to_cents("Cap ($)", &self.cap_dollars)?,
            starting_cash_cents: dollars_to_cents("Start cash ($)", &self.starting_cash_dollars)?,
            hold_sessions: parse_u("Hold sessions", &self.hold_sessions)?,
            approval_delay_secs: parse_i("Delay (sec)", &self.approval_delay_secs)?,
            spread_multiplier: parse_f("Spread mult", &self.spread_multiplier)?,
            fee_cents_per_contract: dollars_to_cents("Fee / ctr ($)", &self.fee_dollars)?,
            random_controls: parse_u("Random ctrls", &self.random_controls)?,
            bootstrap_iters: parse_u("Bootstrap", &self.bootstrap_iters)?,
            research_expense_cents: dollars_to_cents("Data cost ($)", &self.research_expense_dollars)?,
            feed_filter: self.feed_filter.clone(),
            ..BacktestConfig::default()
        };
        cfg.validate()?;
        Ok(cfg)
    }
}

#[derive(Debug, Clone)]
pub struct ScFormState {
    pub right: String,
    pub entry_spot: String,
    pub exit_spot: String,
    pub strike: String,
    pub entry_days: String,
    pub exit_days: String,
    pub entry_bid: String,
    pub entry_ask: String,
    pub entry_iv: String,
    pub iv_shock: String,
}

impl Default for ScFormState {
    fn default() -> Self {
        Self {
            right: "put".into(),
            entry_spot: "10.0".into(),
            exit_spot: "9.7".into(),
            strike: "10.0".into(),
            entry_days: "35".into(),
            exit_days: "28".into(),
            entry_bid: "0.46".into(),
            entry_ask: "0.49".into(),
            entry_iv: String::new(),
            iv_shock: "0.16".into(),
        }
    }
}

impl ScFormState {
    fn to_input_json(&self) -> R<Value> {
        let parse_f = |label: &str, s: &str| -> R<f64> {
            let v: f64 = s
                .trim()
                .parse()
                .map_err(|_| format!("Invalid {label}: {s}"))?;
            if !v.is_finite() {
                return Err(format!("Invalid {label}: {s}"));
            }
            Ok(v)
        };
        let parse_u32 = |label: &str, s: &str| -> R<u32> {
            s.trim()
                .parse::<u32>()
                .map_err(|_| format!("Invalid {label}: {s}"))
        };
        let entry_iv: Option<f64> = if self.entry_iv.trim().is_empty() {
            None
        } else {
            Some(parse_f("Entry IV", &self.entry_iv)?)
        };
        Ok(json!({
            "right": self.right,
            "entry_spot": parse_f("Entry spot", &self.entry_spot)?,
            "exit_spot": parse_f("Exit spot", &self.exit_spot)?,
            "strike": parse_f("Strike", &self.strike)?,
            "entry_days": parse_u32("Entry DTE", &self.entry_days)?,
            "exit_days": parse_u32("Exit DTE", &self.exit_days)?,
            "entry_bid": parse_f("Bid", &self.entry_bid)?,
            "entry_ask": parse_f("Ask", &self.entry_ask)?,
            "entry_iv": entry_iv,
            "iv_shock": parse_f("IV drop", &self.iv_shock)?,
        }))
    }
}

#[derive(Debug, Clone)]
pub struct SettingsFormState {
    pub model: String,
    pub contact: String,
    pub ciks: String,
    pub watchlist: String,
    pub issuer_book: String,
    pub history_days: String,
    pub signal_interval_mins: String,
    pub risk_aversion: String,
    pub risk: [String; 5],
    pub max_positions: String,
    pub alpaca: bool,
    pub desktop_alerts: bool,
    pub indicative: bool,
    pub automation: bool,
    pub local_filing_review: bool,
    pub alpha_fallback: bool,
    pub agent: bool,
    pub autopilot: bool,
    pub follow_watchlist: bool,
    pub archive: bool,
    pub massive_filings: bool,
    pub capture_quotes: bool,
    pub edgar: bool,
    pub inbox: bool,
    pub azure_telemetry: bool,
}

impl Default for SettingsFormState {
    fn default() -> Self {
        Self {
            model: "qwen3:4b".into(),
            contact: String::new(),
            ciks: String::new(),
            watchlist: "UNIVERSE".into(),
            issuer_book: String::new(),
            history_days: "365".into(),
            signal_interval_mins: "60".into(),
            risk_aversion: "3.0".into(),
            risk: Risk::default().fields(),
            max_positions: "30".into(),
            alpaca: false,
            desktop_alerts: true,
            indicative: false,
            automation: false,
            local_filing_review: false,
            alpha_fallback: false,
            agent: false,
            autopilot: false,
            follow_watchlist: true,
            archive: false,
            massive_filings: false,
            capture_quotes: false,
            edgar: false,
            inbox: false,
            azure_telemetry: true,
        }
    }
}

impl SettingsFormState {
    fn sync_from_snapshot(&mut self, snap: &Value) {
        let s = &snap["config"];
        if s.is_null() {
            return;
        }
        if let Some(m) = s["model"].as_str() {
            self.model = m.to_string();
        }
        if let Some(c) = s["contact"].as_str() {
            self.contact = c.to_string();
        }
        if let Some(arr) = s["ciks"].as_array() {
            self.ciks = arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ");
        }
        if let Some(arr) = s["watchlist"].as_array() {
            self.watchlist = arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ");
        }
        self.issuer_book = s["issuer_book"].as_str().unwrap_or("").to_string();
        if let Some(v) = s["history_days"].as_i64() {
            self.history_days = v.to_string();
        }
        if let Some(v) = s["signal_interval_mins"].as_i64() {
            self.signal_interval_mins = v.to_string();
        }
        if let Some(v) = s["risk_aversion"].as_f64() {
            self.risk_aversion = format!("{v}");
        }
        if let Some(v) = s["max_positions"].as_u64() {
            self.max_positions = v.to_string();
        }
        self.risk = serde_json::from_value::<Risk>(s["risk"].clone()).unwrap_or_default().fields();
        self.alpaca = s["alpaca"].as_bool().unwrap_or(false);
        self.desktop_alerts = s["desktop_alerts"].as_bool().unwrap_or(true);
        self.indicative = s["indicative"].as_bool().unwrap_or(false);
        self.automation = s["scheduled_long_orders"].as_bool().unwrap_or(false);
        self.local_filing_review = s["local_filing_review"] == true;
        self.alpha_fallback = s["alpha_fallback"] == true;
        self.agent = s["agent"].as_bool().unwrap_or(false);
        self.autopilot = s["autopilot"].as_bool().unwrap_or(false);
        self.follow_watchlist = s["follow_watchlist"].as_bool().unwrap_or(true);
        self.archive = s["archive"].as_bool().unwrap_or(false);
        self.massive_filings = s["massive_filings"].as_bool().unwrap_or(false);
        self.capture_quotes = s["capture_quotes"].as_bool().unwrap_or(false);
        self.edgar = s["edgar"].as_bool().unwrap_or(false);
        self.inbox = s["inbox"].as_bool().unwrap_or(false);
        self.azure_telemetry = s["azure_telemetry"].as_bool().unwrap_or(true);
    }

    fn to_config_json(&self) -> R<Value> {
        let signal_interval_mins: i64 = self
            .signal_interval_mins
            .trim()
            .parse()
            .map_err(|_| "Invalid signal interval (minutes)".to_string())?;
        let history_days: i64 = self
            .history_days
            .trim()
            .parse()
            .map_err(|_| "Invalid filing history days (1–3650)".to_string())?;
        let risk_aversion: f64 = self
            .risk_aversion
            .trim()
            .parse()
            .map_err(|_| "Invalid MVO risk aversion".to_string())?;
        if !risk_aversion.is_finite() {
            return Err("Invalid MVO risk aversion".into());
        }
        let max_positions: usize = self
            .max_positions
            .trim()
            .parse()
            .map_err(|_| "Invalid MVO max positions".to_string())?;
        let ciks: Vec<String> = self
            .ciks
            .split([',', ';', '\n', '\t', ' '])
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        let mut watchlist: Vec<String> = self
            .watchlist
            .split([',', ';', '\n', '\t', ' '])
            .map(|x| x.trim().to_ascii_uppercase())
            .filter(|x| !x.is_empty())
            .collect();
        if watchlist.is_empty() {
            watchlist.push("UNIVERSE".into());
        }
        Ok(json!({
            "model": self.model.trim(),
            "contact": self.contact.trim(),
            "ciks": ciks,
            "follow_watchlist": self.follow_watchlist,
            "edgar": self.edgar,
            "agent": self.agent,
            "inbox": self.inbox,
            "alpaca": self.alpaca,
            "desktop_alerts": self.desktop_alerts,
            "indicative": self.indicative,
            "scheduled_long_orders": self.automation,
            "local_filing_review": self.local_filing_review,
            "alpha_fallback": self.alpha_fallback,
            "watchlist": watchlist,
            "autopilot": self.autopilot,
            "archive": self.archive,
            "massive_filings": self.massive_filings,
            "capture_quotes": self.capture_quotes,
            "issuer_book": self.issuer_book.trim(),
            "history_days": history_days,
            "signal_interval_mins": signal_interval_mins,
            "risk_aversion": risk_aversion,
            "risk": Risk::parse(&self.risk)?,
            "max_positions": max_positions,
            "azure_telemetry": self.azure_telemetry,
        }))
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    SystemTheme(Mode),
    TickClock(Instant),
    RefreshPoll,
    AnimationFrame(Instant),
    GlobalEvent(Event),
    KeyboardEvent(KeyEvent),

    StateLoaded {
        for_demo: bool,
        result: R<Value>,
    },
    ActionDone {
        for_demo: bool,
        result: R<Value>,
        refresh: bool,
    },
    BacktestDone {
        for_demo: bool,
        result: R<Value>,
    },
    BacktestLoaded(R<Value>),
    VerifyBacktestDone(R<Value>),
    ScenarioDone(R<Value>),
    McpToolsLoaded(R<Value>),
    McpCallDone {
        tool: String,
        result: R<Value>,
    },
    VerifyRowDone {
        for_demo: bool,
        result: R<Value>,
    },
    ArchiveQueueLoaded {
        all: bool,
        offset: i64,
        result: R<Value>,
    },
    ArchiveDocumentLoaded {
        key: String,
        result: R<Value>,
    },
    ArchiveReviewDone {
        for_demo: bool,
        result: R<Value>,
    },

    PickStudyUpload,
    StudyFilePicked(Option<PathBuf>),
    PickImportBatch,
    ImportBatchPicked(Option<PathBuf>),
    PickExportWorkspace,
    ExportWorkspacePicked(Option<PathBuf>),
    ExportWorkspaceDone(R<String>),
    PickBacktestUpload,
    BacktestFilePicked(Option<PathBuf>),
    PickExportBacktest,
    ExportBacktestPicked(Option<PathBuf>),
    ExportBacktestDone(R<String>),

    SetAppearance(AppearanceMode),
    SetDemoMode(bool),
    SelectTab(usize),

    TickSample,
    GenerateSignals,
    SyncAlpaca,
    SyncAzure,
    AutopilotStop,
    ConfirmAutopilotStart,
    ToggleAutoDetails,
    ToggleAgentDetails,
    ConfirmOrder {
        action: String,
        key: String,
    },
    SigQueryChanged(String),
    SetSigGate(SignalGateFilter),
    ResetSigFilters,
    InspectSignal(String),
    VerifyRow(String),
    RefreshReview(String),
    TogglePause(bool),
    InspectAlpha(String),
    RunJob(String),
    OpenExternalUrl(String),

    UpdateBtForm(BtFormField),
    RunBacktest(String),
    VerifyBacktest,
    LoadBacktest(String),
    EquityHover(Option<glass::EquityHover>),
    SetBtLedger(BtLedgerChoice),
    InspectTrade(usize),

    UpdateScForm(ScFormField),
    PriceScenario,

    NoteAction(text_editor::Action),
    SelectBrief(&'static str),
    ShowReports { archived: bool, offset: i64 },
    MoveReport { id: i64, archived: bool },
    ConfirmArchiveReports { through: i64, total: i64 },
    LoadMcpTools,
    InspectMcp(String),
    McpArgsAction(text_editor::Action),
    RunMcpTool(String),

    ToggleSecOverrides,
    ToggleIssuerCoverage,
    ToggleArchiveSources,
    OpenArchiveQueue {
        all: bool,
        offset: i64,
    },
    OpenArchiveDocument(String),
    ArchiveSourceAction(text_editor::Action),
    CopySelectedPassage,
    UpdateArchiveReview(ReviewField),
    SubmitArchiveReview(String),
    RunBackup,
    RunBaselines,

    SaveSettings,
    UpdateSettingsForm(SettingsField),
    SetReducedMotion(bool),
    SetReducedTransparency(bool),
    SetHighContrast(bool),

    CloseSheet,
    SheetDragStart,
    ConfirmResolve(bool),
    ToastDragStart,
}

pub struct DesktopApp {
    pub normal: Arc<App>,
    pub demo_app: Arc<App>,
    pub demo: bool,
    pub tab: usize,
    pub snapshot: Value,
    pub connection_error: Option<String>,
    pub clock_text: String,

    pub appearance: AppearanceMode,
    pub system_dark: bool,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    pub high_contrast: bool,
    pub ambient_canvas: glass::AmbientCanvas,

    pub sig_query: String,
    pub sig_gate: SignalGateFilter,
    pub auto_details_open: bool,
    pub agent_details_open: bool,
    pub wall_unix: i64,
    poll_in_flight: bool,

    pub bt_form: BtFormState,
    pub sc_form: ScFormState,
    pub bt_report: Option<BacktestReport>,
    pub bt_busy: bool,
    pub bt_ledger: BtLedgerChoice,
    pub bt_scenario: Option<ScenarioOutput>,
    pub eq_hover: Option<glass::EquityHover>,

    pub note_content: text_editor::Content,
    pub brief_kind: &'static str,
    pub mcp_tools: Option<Vec<Value>>,
    pub mcp_args_content: text_editor::Content,

    pub settings_form: SettingsFormState,
    pub issuer_book_content: text_editor::Content,
    settings_dirty: bool,
    pub issuer_overrides_open: bool,
    pub issuer_coverage_open: bool,
    pub archive_sources_open: bool,
    pub archive_review: ArchiveReviewFormState,

    pub inspector: Option<InspectorKind>,
    pub confirm: Option<ConfirmState>,
    pub toast: Option<(String, bool, Instant)>,

    view_slide_x: Spring,
    sheet_y: Spring,
    sheet_dragging: bool,
    sheet_drag_anchored: bool,
    sheet_drag_start_y: f32,
    sheet_vel: VelocityTracker,
    closing_sheet: bool,
    confirm_scale: Spring,
    toast_x: Spring,
    toast_y: Spring,
    toast_dragging: bool,
    toast_drag_anchored: bool,
    toast_drag_start: Point,
    toast_vel: VelocityTracker,
    toast_dismissing: bool,

    last_frame: Option<Instant>,
    main_scroll_id: WidgetId,
}

impl DesktopApp {
    fn boot(normal: Arc<App>, demo_app: Arc<App>) -> (Self, Task<Message>) {
        let initial_snap = match dispatch(&normal, &json!({ "action": "state" })) {
            Ok(v) => v,
            Err(_) => Value::Null,
        };
        let palette = GlassPalette::resolve(AppearanceMode::Auto, false, false, false, false);
        let mut settings_form = SettingsFormState::default();
        settings_form.sync_from_snapshot(&initial_snap);

        let issuer_book_content = text_editor::Content::with_text(&settings_form.issuer_book);

        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let app = Self {
            normal: normal.clone(),
            demo_app,
            demo: false,
            tab: 0,
            snapshot: initial_snap,
            connection_error: None,
            clock_text: views::fmt_et_clock(now_unix),
            appearance: AppearanceMode::Auto,
            system_dark: false,
            reduced_motion: false,
            reduced_transparency: false,
            high_contrast: false,
            ambient_canvas: glass::AmbientCanvas::new(palette),
            sig_query: String::new(),
            sig_gate: SignalGateFilter::All,
            auto_details_open: false,
            agent_details_open: false,
            wall_unix: now_unix,
            poll_in_flight: true,
            bt_form: BtFormState::default(),
            sc_form: ScFormState::default(),
            bt_report: None,
            bt_busy: false,
            bt_ledger: BtLedgerChoice::Capped,
            bt_scenario: None,
            eq_hover: None,
            note_content: text_editor::Content::new(),
            brief_kind: "daily",
            mcp_tools: None,
            mcp_args_content: text_editor::Content::with_text("{}"),
            settings_form,
            issuer_book_content,
            settings_dirty: false,
            issuer_overrides_open: false,
            issuer_coverage_open: false,
            archive_sources_open: false,
            archive_review: ArchiveReviewFormState::default(),
            inspector: None,
            confirm: None,
            toast: None,
            view_slide_x: Spring::new(0.0, 0.34, 0.88),
            sheet_y: Spring::new(560.0, 0.36, 0.86),
            sheet_dragging: false,
            sheet_drag_anchored: false,
            sheet_drag_start_y: 0.0,
            sheet_vel: VelocityTracker::default(),
            closing_sheet: false,
            confirm_scale: Spring::new(1.0, 0.32, 0.84),
            toast_x: Spring::new(0.0, 0.30, 0.85),
            toast_y: Spring::new(0.0, 0.34, 0.84),
            toast_dragging: false,
            toast_drag_anchored: false,
            toast_drag_start: Point::ORIGIN,
            toast_vel: VelocityTracker::default(),
            toast_dismissing: false,
            last_frame: None,
            main_scroll_id: WidgetId::unique(),
        };

        let init_tasks = Task::batch([
            system::theme().map(Message::SystemTheme),
            spawn_dispatch(normal, json!({ "action": "state" }), |result| {
                Message::StateLoaded {
                    for_demo: false,
                    result,
                }
            }),
        ]);
        (app, init_tasks)
    }

    fn current_app(&self) -> Arc<App> {
        if self.demo {
            self.demo_app.clone()
        } else {
            self.normal.clone()
        }
    }

    fn palette(&self) -> GlassPalette {
        GlassPalette::resolve(
            self.appearance,
            self.system_dark,
            self.reduced_motion,
            self.reduced_transparency,
            self.high_contrast,
        )
    }

    fn refresh_ambient_palette(&mut self) {
        let p = self.palette();
        if self.ambient_canvas.palette != p {
            self.ambient_canvas.palette = p;
            self.ambient_canvas.cache.clear();
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>, bad: bool) {
        self.toast = Some((msg.into(), bad, Instant::now()));
        self.toast_dismissing = false;
        self.toast_dragging = false;
        if self.reduced_motion {
            self.toast_x.snap(0.0);
            self.toast_y.snap(0.0);
        } else {
            self.toast_x.snap(0.0);
            self.toast_y.value = 34.0;
            self.toast_y.velocity = 0.0;
            self.toast_y.set_target(0.0, None, false);
        }
    }

    fn open_sheet(&mut self, kind: InspectorKind) {
        let already_open = self.inspector.is_some();
        self.inspector = Some(kind);
        self.closing_sheet = false;
        self.sheet_dragging = false;
        if self.reduced_motion {
            self.sheet_y.snap(0.0);
        } else if !already_open {
            self.sheet_y.value = 560.0;
            self.sheet_y.velocity = 0.0;
            self.sheet_y.set_target(0.0, None, false);
        } else {
            self.sheet_y.set_target(0.0, None, false);
        }
    }

    fn close_sheet(&mut self) {
        if self.inspector.is_none() {
            return;
        }
        self.sheet_dragging = false;
        if self.reduced_motion {
            self.inspector = None;
            self.closing_sheet = false;
            self.sheet_y.snap(560.0);
        } else {
            self.closing_sheet = true;
            self.sheet_y.set_target(560.0, None, false);
        }
    }

    fn open_confirm(&mut self, confirm: ConfirmState) {
        self.confirm = Some(confirm);
        if self.reduced_motion {
            self.confirm_scale.snap(1.0);
        } else {
            self.confirm_scale.value = 0.93;
            self.confirm_scale.velocity = 0.0;
            self.confirm_scale.set_target(1.0, None, false);
        }
    }

    fn update_clock(&mut self) {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.wall_unix = wall;
        let unix = if self.demo {
            self.snapshot["time"].as_i64().unwrap_or(DEMO_START)
        } else {
            wall
        };
        self.clock_text = views::fmt_et_clock(unix);
    }

    fn has_active_motion(&self) -> bool {
        self.view_slide_x.active
            || self.sheet_y.active
            || self.confirm_scale.active
            || self.toast_x.active
            || self.toast_y.active
    }

    fn select_tab(&mut self, idx: usize) -> Task<Message> {
        let max_tab = if self.demo { 7 } else { 8 };
        let next = idx.min(max_tab);
        if next == self.tab {
            return Task::none();
        }
        let dir = if next > self.tab { 1.0 } else { -1.0 };
        self.tab = next;
        self.eq_hover = None;
        if self.reduced_motion {
            self.view_slide_x.snap(0.0);
        } else {
            self.view_slide_x.value = dir * 24.0;
            self.view_slide_x.velocity = 0.0;
            self.view_slide_x.set_target(0.0, None, false);
        }
        let mut tasks = vec![operation::snap_to(
            self.main_scroll_id.clone(),
            operation::RelativeOffset::START,
        )];
        if next == 6 && self.mcp_tools.is_none() {
            tasks.push(spawn_dispatch(
                self.current_app(),
                json!({ "action": "mcp_tools" }),
                Message::McpToolsLoaded,
            ));
        }
        Task::batch(tasks)
    }

    fn title(&self) -> String {
        if self.demo {
            "DeepGreen · Sample".into()
        } else {
            "DeepGreen · Paper".into()
        }
    }

    fn theme(&self) -> Theme {
        if self.palette().is_dark {
            Theme::Dark
        } else {
            Theme::Light
        }
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::SystemTheme(mode) => {
                self.system_dark = matches!(mode, Mode::Dark);
                self.refresh_ambient_palette();
                Task::none()
            }
            Message::TickClock(now) => {
                self.update_clock();
                if let Some((_, _, started)) = self.toast {
                    if !self.toast_dragging
                        && !self.toast_dismissing
                        && now.saturating_duration_since(started) >= Duration::from_secs(6)
                    {
                        if self.reduced_motion {
                            self.toast = None;
                        } else {
                            self.toast_dismissing = true;
                            self.toast_x.set_target(420.0, None, false);
                        }
                    }
                }
                if (self.snapshot["llm_busy"] == true || self.snapshot["signal_busy"] == true)
                    && !self.poll_in_flight
                {
                    return self.update(Message::RefreshPoll);
                }
                Task::none()
            }
            Message::RefreshPoll => {
                self.poll_in_flight = true;
                let for_demo = self.demo;
                let app = self.current_app();
                let request = match &self.inspector {
                    Some(InspectorKind::Reports { archived, offset, .. }) =>
                        json!({"action":"state","report_archive":archived,"offset":offset}),
                    _ => json!({"action":"state"}),
                };
                spawn_dispatch(app, request, move |result| {
                    Message::StateLoaded { for_demo, result }
                })
            }
            Message::AnimationFrame(now) => {
                let dt = self
                    .last_frame
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                    .unwrap_or(1.0 / 60.0);
                self.last_frame = Some(now);

                let rm = self.reduced_motion;
                self.view_slide_x.step(dt, rm);
                self.confirm_scale.step(dt, rm);

                let sheet_still = self.sheet_y.step(dt, rm);
                if self.closing_sheet && !sheet_still {
                    self.closing_sheet = false;
                    self.inspector = None;
                }

                let tx = self.toast_x.step(dt, rm);
                let ty = self.toast_y.step(dt, rm);
                if self.toast_dismissing && !tx && !ty {
                    self.toast_dismissing = false;
                    self.toast = None;
                }

                if !self.has_active_motion() {
                    self.last_frame = None;
                }
                Task::none()
            }
            Message::GlobalEvent(ev) => match ev {
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    let now = Instant::now();
                    if self.sheet_dragging {
                        if !self.sheet_drag_anchored {
                            self.sheet_drag_start_y = position.y - self.sheet_y.value;
                            self.sheet_drag_anchored = true;
                        }
                        let raw_dy = position.y - self.sheet_drag_start_y;
                        let adjusted = if raw_dy < 0.0 {
                            rubberband(raw_dy, 280.0, 0.42)
                        } else {
                            raw_dy
                        };
                        self.sheet_y.value = adjusted;
                        self.sheet_vel.push(position, now);
                    }
                    if self.toast_dragging {
                        if !self.toast_drag_anchored {
                            self.toast_drag_start = Point::new(
                                position.x - self.toast_x.value,
                                position.y - self.toast_y.value,
                            );
                            self.toast_drag_anchored = true;
                        }
                        let dx = position.x - self.toast_drag_start.x;
                        let dy = position.y - self.toast_drag_start.y;
                        self.toast_x.value = dx;
                        self.toast_y.value = rubberband(dy, 110.0, 0.35);
                        self.toast_vel.push(position, now);
                    }
                    Task::none()
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    let now = Instant::now();
                    if self.sheet_dragging {
                        self.sheet_dragging = false;
                        self.sheet_drag_anchored = false;
                        let vel = self.sheet_vel.velocity(now);
                        let proj_y = self.sheet_y.value + project(vel.y, 0.996);
                        if proj_y > 140.0 || vel.y > 650.0 {
                            if self.reduced_motion {
                                self.inspector = None;
                                self.closing_sheet = false;
                                self.sheet_y.snap(560.0);
                            } else {
                                self.closing_sheet = true;
                                self.sheet_y.set_target(
                                    560.0,
                                    Some(vel.y.max(260.0)),
                                    false,
                                );
                            }
                        } else {
                            self.closing_sheet = false;
                            self.sheet_y.set_target(0.0, Some(vel.y), self.reduced_motion);
                        }
                    }
                    if self.toast_dragging {
                        self.toast_dragging = false;
                        self.toast_drag_anchored = false;
                        let vel = self.toast_vel.velocity(now);
                        let proj_x = self.toast_x.value + project(vel.x, 0.995);
                        if proj_x.abs() > 95.0 || vel.x.abs() > 420.0 {
                            if self.reduced_motion {
                                self.toast = None;
                                self.toast_dismissing = false;
                            } else {
                                let dir = if proj_x >= 0.0 { 1.0 } else { -1.0 };
                                self.toast_dismissing = true;
                                self.toast_x.set_target(dir * 440.0, Some(vel.x), false);
                                self.toast_y.set_target(0.0, Some(vel.y), false);
                            }
                        } else {
                            self.toast_x.set_target(0.0, Some(vel.x), self.reduced_motion);
                            self.toast_y.set_target(0.0, Some(vel.y), self.reduced_motion);
                        }
                    }
                    Task::none()
                }
                _ => Task::none(),
            },
            Message::KeyboardEvent(KeyEvent::KeyPressed { key, modifiers, .. }) => {
                if key == Key::Named(Named::Escape) {
                    if self.confirm.is_some() {
                        self.confirm = None;
                    } else if self.inspector.is_some() {
                        self.close_sheet();
                    }
                    return Task::none();
                }
                if modifiers.command() && self.confirm.is_none() {
                    if let Key::Character(c) = &key {
                        if let Some(d) = c.chars().next().and_then(|ch| ch.to_digit(10)) {
                            if (1..=9).contains(&d) {
                                return self.select_tab((d - 1) as usize);
                            }
                        }
                    }
                }
                Task::none()
            }
            Message::KeyboardEvent(_) => Task::none(),

            Message::StateLoaded { for_demo, result } => {
                if for_demo != self.demo {
                    return Task::none();
                }
                self.poll_in_flight = false;
                match result {
                    Ok(mut snap) => {
                        if let Some(InspectorKind::Reports { archived, offset, page }) = &mut self.inspector {
                            let next = &mut snap["report_page"];
                            if next["archived"] == *archived && next["requested"] == *offset {
                                *offset = next["offset"].as_i64().unwrap_or(0);
                                *page = next.take();
                            }
                        }
                        self.connection_error = None;
                        self.snapshot = snap;
                        if !self.settings_dirty {
                            self.settings_form.sync_from_snapshot(&self.snapshot);
                            self.issuer_book_content = text_editor::Content::with_text(
                                &self.settings_form.issuer_book,
                            );
                        }
                        self.update_clock();
                    }
                    Err(e) => {
                        self.connection_error = Some(e);
                    }
                }
                Task::none()
            }
            Message::ActionDone {
                for_demo,
                result,
                refresh,
            } => {
                if for_demo != self.demo {
                    return Task::none();
                }
                match result {
                    Ok(v) => {
                        let m = v["message"].as_str().unwrap_or("Completed").to_string();
                        self.show_toast(m, false);
                        if refresh {
                            return self.update(Message::RefreshPoll);
                        }
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::BacktestDone { for_demo, result } => {
                self.bt_busy = false;
                if for_demo != self.demo {
                    return Task::none();
                }
                match result {
                    Ok(v) => {
                        let msg = v["message"]
                            .as_str()
                            .unwrap_or("Backtest completed")
                            .to_string();
                        match serde_json::from_value::<BacktestReport>(v["report"].clone()) {
                            Ok(report) => {
                                self.bt_report = Some(report);
                                self.eq_hover = None;
                                self.show_toast(msg, false);
                            }
                            Err(e) => self.show_toast(format!("Failed to decode report: {e}"), true),
                        }
                        let app = self.current_app();
                        return spawn_dispatch(app, json!({ "action": "state" }), move |res| {
                            Message::StateLoaded {
                                for_demo,
                                result: res,
                            }
                        });
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::BacktestLoaded(result) => {
                self.bt_busy = false;
                match result {
                    Ok(v) => match serde_json::from_value::<BacktestReport>(v["report"].clone()) {
                        Ok(report) => {
                            let id = report.id.clone();
                            self.bt_report = Some(report);
                            self.eq_hover = None;
                            self.show_toast(format!("Loaded backtest {id}"), false);
                        }
                        Err(e) => self.show_toast(format!("Decode error: {e}"), true),
                    },
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::VerifyBacktestDone(result) => {
                self.bt_busy = false;
                match result {
                    Ok(v) => {
                        let msg = v["message"]
                            .as_str()
                            .unwrap_or("Chronology checked")
                            .to_string();
                        let passed = v["chronology"]["passed"].as_bool().unwrap_or(false);
                        self.show_toast(msg, !passed);
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::ScenarioDone(result) => match result {
                Ok(v) => {
                    match serde_json::from_value::<ScenarioOutput>(v["scenario"].clone()) {
                        Ok(out) => {
                            self.bt_scenario = Some(out);
                            self.show_toast("Option scenario priced", false);
                        }
                        Err(e) => self.show_toast(format!("Decode error: {e}"), true),
                    }
                    Task::none()
                }
                Err(e) => {
                    self.show_toast(e, true);
                    Task::none()
                }
            },
            Message::McpToolsLoaded(result) => {
                match result {
                    Ok(v) => {
                        if let Some(arr) = v["tools"].as_array() {
                            self.mcp_tools = Some(arr.clone());
                        } else {
                            self.show_toast("No MCP tools returned", true);
                        }
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::McpCallDone { tool, result } => {
                match result {
                    Ok(v) => {
                        let formatted = serde_json::to_string_pretty(&v["result"])
                            .unwrap_or_else(|_| v["result"].to_string());
                        if let Some(InspectorKind::McpTool { name, output }) = &mut self.inspector {
                            if name == &tool {
                                *output = Some(formatted);
                            }
                        }
                        self.show_toast(
                            v["message"]
                                .as_str()
                                .unwrap_or("MCP tool completed")
                                .to_string(),
                            false,
                        );
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }

            Message::PickStudyUpload => Task::perform(pick_json_file(), Message::StudyFilePicked),
            Message::StudyFilePicked(None) => Task::none(),
            Message::StudyFilePicked(Some(path)) => {
                match read_json_file(&path, MAX_BACKTEST_UPLOAD_BYTES) {
                    Ok(v) => {
                        let for_demo = self.demo;
                        let app = self.current_app();
                        spawn_dispatch(
                            app,
                            json!({ "action": "generate_signals", "study": v }),
                            move |result| Message::ActionDone {
                                for_demo,
                                result,
                                refresh: true,
                            },
                        )
                    }
                    Err(e) => {
                        self.show_toast(e, true);
                        Task::none()
                    }
                }
            }

            Message::PickImportBatch => Task::perform(pick_json_file(), Message::ImportBatchPicked),
            Message::ImportBatchPicked(None) => Task::none(),
            Message::ImportBatchPicked(Some(path)) => {
                if self.demo {
                    self.show_toast("Import is only available in Paper mode", true);
                    return Task::none();
                }
                match read_json_file(&path, MAX_IMPORT_BYTES) {
                    Ok(v) => {
                        let app = self.current_app();
                        spawn_dispatch(
                            app,
                            json!({ "action": "import", "batch": v }),
                            move |result| Message::ActionDone {
                                for_demo: false,
                                result,
                                refresh: true,
                            },
                        )
                    }
                    Err(e) => {
                        self.show_toast(e, true);
                        Task::none()
                    }
                }
            }

            Message::PickExportWorkspace => {
                let default_name = if self.demo {
                    "deepgreen-sample.json".to_string()
                } else {
                    "deepgreen-paper.json".to_string()
                };
                Task::perform(save_json_file(default_name), Message::ExportWorkspacePicked)
            }
            Message::ExportWorkspacePicked(None) => Task::none(),
            Message::ExportWorkspacePicked(Some(path)) => {
                let app = self.current_app();
                Task::perform(
                    async move {
                        let (tx, rx) = iced::futures::channel::oneshot::channel();
                        std::thread::spawn(move || {
                            let res = dispatch(&app, &json!({ "action": "export" })).and_then(
                                |val| {
                                    let bytes = serde_json::to_vec_pretty(&val)
                                        .map_err(|e| e.to_string())?;
                                    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                                    Ok(format!("Exported {}", path.display()))
                                },
                            );
                            let _ = tx.send(res);
                        });
                        rx.await.unwrap_or_else(|_| Err("Export cancelled".into()))
                    },
                    Message::ExportWorkspaceDone,
                )
            }
            Message::ExportWorkspaceDone(Ok(msg)) => {
                self.show_toast(msg, false);
                Task::none()
            }
            Message::ExportWorkspaceDone(Err(e)) => {
                self.show_toast(e, true);
                Task::none()
            }

            Message::PickBacktestUpload => {
                Task::perform(pick_json_file(), Message::BacktestFilePicked)
            }
            Message::BacktestFilePicked(None) => Task::none(),
            Message::BacktestFilePicked(Some(path)) => {
                let cfg = match self.bt_form.to_config() {
                    Ok(c) => c,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                match read_json_file(&path, MAX_BACKTEST_UPLOAD_BYTES) {
                    Ok(v) => {
                        self.bt_busy = true;
                        let for_demo = self.demo;
                        let app = self.current_app();
                        spawn_dispatch(
                            app,
                            json!({
                                "action": "backtest_run",
                                "source": "dataset",
                                "dataset": v,
                                "archive": !for_demo,
                                "config": cfg,
                            }),
                            move |result| Message::BacktestDone { for_demo, result },
                        )
                    }
                    Err(e) => {
                        self.show_toast(e, true);
                        Task::none()
                    }
                }
            }

            Message::PickExportBacktest => {
                let Some(rep) = &self.bt_report else {
                    self.show_toast("Run or load a backtest report first", true);
                    return Task::none();
                };
                let name = format!("deepgreen-backtest-{}.json", rep.id);
                Task::perform(save_json_file(name), Message::ExportBacktestPicked)
            }
            Message::ExportBacktestPicked(None) => Task::none(),
            Message::ExportBacktestPicked(Some(path)) => {
                let Some(rep) = self.bt_report.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let (tx, rx) = iced::futures::channel::oneshot::channel();
                        std::thread::spawn(move || {
                            let res = serde_json::to_vec_pretty(&rep)
                                .map_err(|e| e.to_string())
                                .and_then(|bytes| {
                                    std::fs::write(&path, bytes).map_err(|e| e.to_string())
                                })
                                .map(|_| format!("Saved {}", path.display()));
                            let _ = tx.send(res);
                        });
                        rx.await.unwrap_or_else(|_| Err("Export cancelled".into()))
                    },
                    Message::ExportBacktestDone,
                )
            }
            Message::ExportBacktestDone(Ok(msg)) => {
                self.show_toast(msg, false);
                Task::none()
            }
            Message::ExportBacktestDone(Err(e)) => {
                self.show_toast(e, true);
                Task::none()
            }

            Message::SetAppearance(mode) => {
                self.appearance = mode;
                self.refresh_ambient_palette();
                Task::none()
            }
            Message::SetDemoMode(demo) => {
                if self.demo == demo {
                    return Task::none();
                }
                self.demo = demo;
                self.note_content = text_editor::Content::new();
                self.inspector = None;
                self.confirm = None;
                self.closing_sheet = false;
                self.sheet_y.snap(560.0);
                self.bt_report = None;
                self.eq_hover = None;
                self.settings_dirty = false;
                if self.demo && self.tab == 8 {
                    self.tab = 0;
                }
                self.show_toast(
                    if self.demo {
                        "Switched to isolated in-memory Sample desk"
                    } else {
                        "Switched to local Alpaca Paper desk"
                    },
                    false,
                );
                let for_demo = self.demo;
                let app = self.current_app();
                self.poll_in_flight = true;
                spawn_dispatch(app, json!({ "action": "state" }), move |result| {
                    Message::StateLoaded { for_demo, result }
                })
            }
            Message::SelectTab(idx) => self.select_tab(idx),

            Message::TickSample => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": "tick" }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::GenerateSignals => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "generate_signals" }),
                    move |result| Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    },
                )
            }
            Message::SyncAlpaca => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": "sync" }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::SyncAzure => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": "azure_sync" }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::AutopilotStop => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "autopilot_stop" }),
                    move |result| Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    },
                )
            }
            Message::ConfirmAutopilotStart => {
                if self.demo {
                    self.show_toast("Autopilot runs only in Paper mode", true);
                    return Task::none();
                }
                let keys = self.snapshot["paper_keys"].as_bool() == Some(true);
                let writes = self.snapshot["writes"].as_bool() == Some(true);
                let auto_env = self.snapshot["automation_enabled"].as_bool() == Some(true);
                let orders_live = keys && writes && auto_env
                    && self.snapshot["config"]["scheduled_long_orders"] == true;
                let summary = vec![
                    (
                        "Signals".into(),
                        "Tempus TFT + Kronos-small + Chronos-Bolt-small + MVO".into(),
                    ),
                    ("Filing review".into(), if self.snapshot["config"]["local_filing_review"]==true {"Local SEC review enabled"}else{"Human review only"}.into()),
                    ("Offline fallback".into(),if self.snapshot["config"]["alpha_fallback"]==true {"Pure alpha and MVO permitted"}else{"Off"}.into()),
                    (
                        "Local agent".into(),
                        "Weekday & weekend Ollama briefs enabled".into(),
                    ),
                    (
                        "Broker mode".into(),
                        if orders_live {
                            "Stock and option entries plus three-session exits".into()
                        } else {
                            "Research and monitoring only. Check Settings and both process switches for scheduled orders.".into()
                        },
                    ),
                ];
                self.open_confirm(ConfirmState {
                    eyebrow: "Full automation".into(),
                    title: "Start autonomous signal & paper loop?".into(),
                    message: "DeepGreen will schedule periodic multi-model signal runs, sync your local Alpaca Paper state, and enable scheduled Ollama agent briefs.".into(),
                    summary,
                    confirm_label: "Start automation".into(),
                    confirm_kind: if orders_live {
                        BtnKind::Warn
                    } else {
                        BtnKind::Primary
                    },
                    action: ConfirmAction::AutopilotStart,
                });
                Task::none()
            }
            Message::ToggleAutoDetails => {
                self.auto_details_open = !self.auto_details_open;
                Task::none()
            }
            Message::ToggleAgentDetails => {
                self.agent_details_open = !self.agent_details_open;
                Task::none()
            }
            Message::ConfirmOrder { action, key } => {
                if self.demo {
                    self.show_toast("Order placement is disabled in Sample mode", true);
                    return Task::none();
                }
                let preview = match crate::alpaca::preview(&self.snapshot, &action, &key) {
                    Ok(p) => p,
                    Err(e) => {
                        self.show_toast(e,true);
                        return Task::none();
                    }
                };
                let sell = action == "sell";
                let kind = if preview.stock { "shares" } else { "contract" };
                let mut summary = vec![
                    ("Instrument".into(),preview.symbol.clone()),
                    ("Quantity".into(),format!("{} {kind}",preview.qty)),
                    ("Order".into(), if sell { "Sell to close · DAY limit" } else { "Buy to open · DAY limit" }.into()),
                    ("Feed".into(),if preview.stock { "IEX" } else if preview.indicative { "Indicative" } else { "OPRA" }.into()),
                ];
                if let (Some(bid),Some(ask),Some(debit)) = (preview.bid,preview.ask,preview.debit) {
                    summary.push(("Observed bid / ask".into(),format!("{} / {}",views::fmt_cents(bid),views::fmt_cents(ask))));
                    summary.push(("Maximum debit".into(),views::fmt_cents(debit)));
                    summary.push(("Reserve".into(),views::fmt_cents(preview.risk.reserve_cents)));
                } else {
                    summary.push(("Price".into(),"Refreshed bid".into()));
                }
                self.open_confirm(ConfirmState {
                    title: if sell { format!("Close {}?", preview.symbol) } else { format!("Buy {} {}?",preview.ticker,if preview.stock {"stock"} else {"option"}) },
                    eyebrow: "Alpaca Paper".into(),
                    message: if sell {
                        "Closes the displayed long quantity at the refreshed bid. Check Alpaca for the final fill or any remaining shares."
                    } else {
                        "DeepGreen will recheck the account, evidence and quotes. The limit cannot exceed the displayed ask."
                    }.into(),
                    summary,
                    confirm_label: if sell {"Close at bid"} else {"Submit paper order"}.into(),
                    confirm_kind: if sell {BtnKind::Warn} else {BtnKind::Primary},
                    action: ConfirmAction::Order(preview),
                });
                Task::none()
            }
            Message::SigQueryChanged(q) => {
                self.sig_query = q;
                Task::none()
            }
            Message::SetSigGate(gate) => {
                self.sig_gate = gate;
                Task::none()
            }
            Message::ResetSigFilters => {
                self.sig_query.clear();
                self.sig_gate = SignalGateFilter::All;
                Task::none()
            }
            Message::InspectSignal(key) => {
                self.open_sheet(InspectorKind::Signal(key));
                Task::none()
            }
            Message::RefreshReview(key) => {
                if self.demo { return Task::none(); }
                self.close_sheet();
                spawn_dispatch(self.current_app(), json!({"action":"refresh_review","key":key}),
                    |result| Message::ActionDone { for_demo:false, result, refresh:true })
            }
            Message::VerifyRow(key) => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "verify_row", "key": key }),
                    move |result| Message::VerifyRowDone { for_demo, result },
                )
            }
            Message::VerifyRowDone { for_demo, result } => {
                if for_demo != self.demo {
                    return Task::none();
                }
                match result {
                    Ok(v) => {
                        let m = v["message"].as_str().unwrap_or("Verified").to_string();
                        self.show_toast(m, false);
                        if matches!(self.inspector, Some(InspectorKind::Signal(_))) {
                            self.close_sheet();
                        }
                        let app = self.current_app();
                        return spawn_dispatch(app, json!({ "action": "state" }), move |res| {
                            Message::StateLoaded {
                                for_demo,
                                result: res,
                            }
                        });
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::ToggleSecOverrides => {
                self.issuer_overrides_open = !self.issuer_overrides_open;
                Task::none()
            }
            Message::ToggleIssuerCoverage => {
                self.issuer_coverage_open = !self.issuer_coverage_open;
                Task::none()
            }
            Message::ToggleArchiveSources => {
                self.archive_sources_open = !self.archive_sources_open;
                Task::none()
            }
            Message::OpenArchiveQueue { all, offset } => {
                if self.demo {
                    self.show_toast("Evidence archive is available in Paper mode", true);
                    return Task::none();
                }
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "queue", "all": all, "offset": offset }),
                    move |result| Message::ArchiveQueueLoaded {
                        all,
                        offset,
                        result,
                    },
                )
            }
            Message::ArchiveQueueLoaded {
                all,
                offset,
                result,
            } => {
                match result {
                    Ok(val) => {
                        let rows = val.as_array().cloned().unwrap_or_default();
                        self.open_sheet(InspectorKind::ArchiveQueue { all, offset, rows });
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::OpenArchiveDocument(key) => {
                if self.demo {
                    return Task::none();
                }
                let app = self.current_app();
                let doc_key = key.clone();
                spawn_dispatch(
                    app,
                    json!({ "action": "document", "key": doc_key }),
                    move |result| Message::ArchiveDocumentLoaded { key, result },
                )
            }
            Message::ArchiveDocumentLoaded { key, result } => {
                match result {
                    Ok(doc) => {
                        self.archive_review.load_doc(&doc);
                        self.open_sheet(InspectorKind::ArchiveDocument { key, doc });
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::ArchiveSourceAction(action) => {
                if !matches!(action, text_editor::Action::Edit(_)) {
                    self.archive_review.source_content.perform(action);
                }
                Task::none()
            }
            Message::CopySelectedPassage => {
                if let Some(sel) = self.archive_review.source_content.selection() {
                    if !sel.is_empty() {
                        self.archive_review.passage = text_editor::Content::with_text(&sel);
                        return Task::none();
                    }
                }
                self.show_toast("Select a passage in the archived source first", true);
                Task::none()
            }
            Message::UpdateArchiveReview(field) => {
                match field {
                    ReviewField::Ticker(v) => self.archive_review.ticker = v,
                    ReviewField::Family(v) => self.archive_review.family = v,
                    ReviewField::Label(v) => self.archive_review.label = v,
                    ReviewField::PassageAction(act) => self.archive_review.passage.perform(act),
                    ReviewField::Signal(v) => self.archive_review.signal = v,
                    ReviewField::Matter(v) => self.archive_review.matter = v,
                    ReviewField::Parent(v) => self.archive_review.parent = v,
                    ReviewField::IssuerRole(v) => self.archive_review.issuer_role = v,
                    ReviewField::EventType(v) => self.archive_review.event_type = v,
                    ReviewField::Stage(v) => self.archive_review.stage = v,
                    ReviewField::AmountMin(v) => self.archive_review.amount_min = v,
                    ReviewField::AmountMax(v) => self.archive_review.amount_max = v,
                    ReviewField::Currency(v) => self.archive_review.currency = v,
                    ReviewField::NoteAction(act) => self.archive_review.note.perform(act),
                }
                Task::none()
            }
            Message::SubmitArchiveReview(key) => {
                if self.demo {
                    return Task::none();
                }
                let hash = match &self.inspector {
                    Some(InspectorKind::ArchiveDocument { key: cur, doc }) if cur == &key => {
                        doc["hash"].as_str().unwrap_or("").to_string()
                    }
                    _ => return Task::none(),
                };
                let review = match self.archive_review.to_review_json(&key, &hash) {
                    Ok(v) => v,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "review", "review": review }),
                    move |result| Message::ArchiveReviewDone { for_demo, result },
                )
            }
            Message::ArchiveReviewDone { for_demo, result } => {
                if for_demo != self.demo {
                    return Task::none();
                }
                match result {
                    Ok(v) => {
                        let m = v["message"].as_str().unwrap_or("Review saved").to_string();
                        self.show_toast(m, false);
                        self.close_sheet();
                        let app = self.current_app();
                        return spawn_dispatch(app, json!({ "action": "state" }), move |res| {
                            Message::StateLoaded {
                                for_demo,
                                result: res,
                            }
                        });
                    }
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }
            Message::RunBackup => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": "backup" }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::RunBaselines => {
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": "run_baselines" }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::TogglePause(halt) => {
                let action = if halt { "pause" } else { "resume" };
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(app, json!({ "action": action }), move |result| {
                    Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    }
                })
            }
            Message::InspectAlpha(sym) => {
                self.open_sheet(InspectorKind::Alpha(sym));
                Task::none()
            }
            Message::RunJob(kind) => {
                let for_demo = self.demo;
                let app = self.current_app();
                let note = match kind.as_str() {
                    "daily" | "research" | "backtest" => self.note_content.text(),
                    _ => String::new(),
                };
                spawn_dispatch(
                    app,
                    json!({ "action": kind, "note": note }),
                    move |result| Message::ActionDone {
                        for_demo,
                        result,
                        refresh: true,
                    },
                )
            }
            Message::OpenExternalUrl(url) => {
                match open_https_url(&url) {
                    Ok(()) => self.show_toast("Opened public link in browser", false),
                    Err(e) => self.show_toast(e, true),
                }
                Task::none()
            }

            Message::UpdateBtForm(field) => {
                match field {
                    BtFormField::Cap(v) => self.bt_form.cap_dollars = v,
                    BtFormField::StartCash(v) => self.bt_form.starting_cash_dollars = v,
                    BtFormField::BudgetPercent(v) => self.bt_form.budget_percent = v,
                    BtFormField::ReserveDollars(v) => self.bt_form.reserve_dollars = v,
                    BtFormField::MaxPositions(v) => self.bt_form.max_open_positions = v,
                    BtFormField::HoldSessions(v) => self.bt_form.hold_sessions = v,
                    BtFormField::DelaySecs(v) => self.bt_form.approval_delay_secs = v,
                    BtFormField::SpreadMult(v) => self.bt_form.spread_multiplier = v,
                    BtFormField::FeeDollars(v) => self.bt_form.fee_dollars = v,
                    BtFormField::RandomCtrls(v) => self.bt_form.random_controls = v,
                    BtFormField::Bootstrap(v) => self.bt_form.bootstrap_iters = v,
                    BtFormField::ResearchCost(v) => self.bt_form.research_expense_dollars = v,
                    BtFormField::FeedFilter(v) => self.bt_form.feed_filter = v,
                }
                Task::none()
            }
            Message::RunBacktest(source) => {
                let cfg = match self.bt_form.to_config() {
                    Ok(c) => c,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                self.bt_busy = true;
                let for_demo = self.demo;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({
                        "action": "backtest_run",
                        "source": source,
                        "config": cfg,
                    }),
                    move |result| Message::BacktestDone { for_demo, result },
                )
            }
            Message::VerifyBacktest => {
                let cfg = match self.bt_form.to_config() {
                    Ok(cfg) => cfg,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                self.bt_busy = true;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "backtest_verify", "source": "sample", "config": cfg }),
                    Message::VerifyBacktestDone,
                )
            }
            Message::LoadBacktest(id) => {
                self.bt_busy = true;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "backtest_get", "id": id }),
                    Message::BacktestLoaded,
                )
            }
            Message::EquityHover(pt) => {
                self.eq_hover = pt;
                Task::none()
            }
            Message::SetBtLedger(choice) => {
                self.bt_ledger = choice;
                Task::none()
            }
            Message::InspectTrade(seq) => {
                self.open_sheet(InspectorKind::Trade(seq));
                Task::none()
            }

            Message::UpdateScForm(field) => {
                match field {
                    ScFormField::Right(v) => self.sc_form.right = v,
                    ScFormField::EntrySpot(v) => self.sc_form.entry_spot = v,
                    ScFormField::ExitSpot(v) => self.sc_form.exit_spot = v,
                    ScFormField::Strike(v) => self.sc_form.strike = v,
                    ScFormField::EntryDays(v) => self.sc_form.entry_days = v,
                    ScFormField::ExitDays(v) => self.sc_form.exit_days = v,
                    ScFormField::EntryBid(v) => self.sc_form.entry_bid = v,
                    ScFormField::EntryAsk(v) => self.sc_form.entry_ask = v,
                    ScFormField::EntryIv(v) => self.sc_form.entry_iv = v,
                    ScFormField::IvShock(v) => self.sc_form.iv_shock = v,
                }
                Task::none()
            }
            Message::PriceScenario => {
                let input = match self.sc_form.to_input_json() {
                    Ok(v) => v,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "price_scenario", "input": input }),
                    Message::ScenarioDone,
                )
            }

            Message::NoteAction(action) => {
                self.note_content.perform(action);
                Task::none()
            }
            Message::SelectBrief(kind) => {
                self.brief_kind = kind;
                Task::none()
            }
            Message::ShowReports { archived, offset } => {
                self.open_sheet(InspectorKind::Reports { archived, offset, page: Value::Null });
                Task::batch([
                    self.update(Message::RefreshPoll),
                    operation::snap_to(WidgetId::new("inspector-scroll"), operation::RelativeOffset::START),
                ])
            }
            Message::MoveReport { id, archived } => {
                let for_demo = self.demo;
                spawn_dispatch(
                    self.current_app(),
                    json!({"action":"move_report","id":id,"archived":archived}),
                    move |result| Message::ActionDone { for_demo, result, refresh:true },
                )
            }
            Message::ConfirmArchiveReports { through, total } => {
                self.open_confirm(ConfirmState {
                    eyebrow: "Local agent".into(),
                    title: "Archive all active reports?".into(),
                    message: "This clears Recent reports. You can restore individual reports from View all → Archived.".into(),
                    summary: vec![("Active reports".into(),total.to_string())],
                    confirm_label: "Archive all".into(),
                    confirm_kind: BtnKind::Primary,
                    action: ConfirmAction::ArchiveReports(through),
                });
                Task::none()
            }
            Message::LoadMcpTools => {
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "mcp_tools" }),
                    Message::McpToolsLoaded,
                )
            }
            Message::InspectMcp(name) => {
                self.mcp_args_content = text_editor::Content::with_text(default_mcp_args(&name));
                self.open_sheet(InspectorKind::McpTool { name, output: None });
                Task::none()
            }
            Message::McpArgsAction(action) => {
                self.mcp_args_content.perform(action);
                Task::none()
            }
            Message::RunMcpTool(name) => {
                let raw = self.mcp_args_content.text();
                let args: Value = if raw.trim().is_empty() {
                    json!({})
                } else {
                    match serde_json::from_str(&raw) {
                        Ok(v) => v,
                        Err(e) => {
                            self.show_toast(format!("Invalid JSON arguments: {e}"), true);
                            return Task::none();
                        }
                    }
                };
                let tool = name.clone();
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "mcp_call", "name": name, "arguments": args }),
                    move |result| Message::McpCallDone { tool, result },
                )
            }

            Message::SaveSettings => {
                if self.demo {
                    self.show_toast("Settings are not saved in Sample mode", true);
                    return Task::none();
                }
                let config = match self.settings_form.to_config_json() {
                    Ok(c) => c,
                    Err(e) => {
                        self.show_toast(e, true);
                        return Task::none();
                    }
                };
                let before = serde_json::from_value::<Risk>(self.snapshot["config"]["risk"].clone()).unwrap_or_default();
                let after = serde_json::from_value::<Risk>(config["risk"].clone()).expect("validated form");
                if after.increases_from(before) {
                    let (old, new) = (before.fields(), after.fields());
                    let summary = LABELS.iter().enumerate().filter(|(i, _)| old[*i] != new[*i])
                        .map(|(i, label)| (label.to_string(), format!("{} → {}", old[i], new[i]))).collect();
                    self.open_confirm(ConfirmState {
                        eyebrow: "Paper risk".into(),
                        title: "Increase paper risk limits?".into(),
                        message: "These settings affect new stock and option entries, including scheduled orders. Existing positions and working orders stay open.".into(),
                        summary,
                        confirm_label: "Save new limits".into(),
                        confirm_kind: BtnKind::Warn,
                        action: ConfirmAction::Risk { config, before, after },
                    });
                    return Task::none();
                }
                self.settings_dirty = false;
                let app = self.current_app();
                spawn_dispatch(
                    app,
                    json!({ "action": "settings", "config": config }),
                    move |result| Message::ActionDone {
                        for_demo: false,
                        result,
                        refresh: true,
                    },
                )
            }
            Message::UpdateSettingsForm(field) => {
                self.settings_dirty = true;
                match field {
                    SettingsField::Model(v) => self.settings_form.model = v,
                    SettingsField::Contact(v) => self.settings_form.contact = v,
                    SettingsField::Ciks(v) => self.settings_form.ciks = v,
                    SettingsField::Watchlist(v) => self.settings_form.watchlist = v,
                    SettingsField::IssuerBookAction(act) => {
                        self.issuer_book_content.perform(act);
                        self.settings_form.issuer_book = self.issuer_book_content.text();
                    }
                    SettingsField::HistoryDays(v) => self.settings_form.history_days = v,
                    SettingsField::SignalInterval(v) => self.settings_form.signal_interval_mins = v,
                    SettingsField::Risk(i, v) => self.settings_form.risk[i] = v,
                    SettingsField::RiskAversion(v) => self.settings_form.risk_aversion = v,
                    SettingsField::MaxPositions(v) => self.settings_form.max_positions = v,
                    SettingsField::Alpaca(b) => self.settings_form.alpaca = b,
                    SettingsField::DesktopAlerts(b) => self.settings_form.desktop_alerts = b,
                    SettingsField::Indicative(b) => self.settings_form.indicative = b,
                    SettingsField::Automation(b) => self.settings_form.automation = b,
                    SettingsField::LocalFilingReview(b) => {
                        self.settings_form.local_filing_review = b
                    }
                    SettingsField::AlphaFallback(b) => self.settings_form.alpha_fallback = b,
                    SettingsField::Agent(b) => self.settings_form.agent = b,
                    SettingsField::Autopilot(b) => self.settings_form.autopilot = b,
                    SettingsField::FollowWatchlist(b) => self.settings_form.follow_watchlist = b,
                    SettingsField::Archive(b) => self.settings_form.archive = b,
                    SettingsField::MassiveFilings(b) => self.settings_form.massive_filings = b,
                    SettingsField::CaptureQuotes(b) => self.settings_form.capture_quotes = b,
                    SettingsField::Edgar(b) => self.settings_form.edgar = b,
                    SettingsField::Inbox(b) => self.settings_form.inbox = b,
                    SettingsField::AzureTelemetry(b) => self.settings_form.azure_telemetry = b,
                }
                Task::none()
            }
            Message::SetReducedMotion(b) => {
                self.reduced_motion = b;
                self.refresh_ambient_palette();
                Task::none()
            }
            Message::SetReducedTransparency(b) => {
                self.reduced_transparency = b;
                self.refresh_ambient_palette();
                Task::none()
            }
            Message::SetHighContrast(b) => {
                self.high_contrast = b;
                self.refresh_ambient_palette();
                Task::none()
            }

            Message::CloseSheet => {
                self.close_sheet();
                Task::none()
            }
            Message::SheetDragStart => {
                if self.inspector.is_some() {
                    self.sheet_dragging = true;
                    self.sheet_drag_anchored = false;
                    self.closing_sheet = false;
                    self.sheet_y.active = false;
                    self.sheet_vel.reset();
                }
                Task::none()
            }
            Message::ConfirmResolve(accepted) => {
                let Some(c) = self.confirm.take() else {
                    return Task::none();
                };
                if !accepted {
                    return Task::none();
                }
                let for_demo = self.demo;
                let app = self.current_app();
                let payload = match c.action {
                    ConfirmAction::ArchiveReports(through) => json!({"action":"archive_reports","through":through}),
                    ConfirmAction::Order(preview) => json!({ "action": preview.action, "key": preview.key, "approval":preview }),
                    ConfirmAction::Risk { config, before, after } => {
                        self.settings_dirty = false;
                        json!({"action":"settings","config":config,"confirmed_risk":{"before":before,"after":after}})
                    }
                    ConfirmAction::AutopilotStart => json!({ "action": "autopilot_start" }),
                };
                spawn_dispatch(app, payload, move |result| Message::ActionDone {
                    for_demo,
                    result,
                    refresh: true,
                })
            }
            Message::ToastDragStart => {
                if self.toast.is_some() {
                    self.toast_dragging = true;
                    self.toast_drag_anchored = false;
                    self.toast_dismissing = false;
                    self.toast_x.active = false;
                    self.toast_y.active = false;
                    self.toast_vel.reset();
                }
                Task::none()
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let p = self.palette();

        let ambient = canvas(&self.ambient_canvas)
            .width(Length::Fill)
            .height(Length::Fill);

        let topbar = views::topbar(self, p);
        let banners = views::global_banners(self, p);
        let tab_body = views::active_tab_view(self, p);
        let slid_body = glass::GlassMotionLayer::new(tab_body)
            .offset(Vector::new(self.view_slide_x.value, 0.0));

        let dir_str = self.snapshot["directory"]
            .as_str()
            .unwrap_or("Local workspace")
            .to_string();
        let footer = container(
            iced::widget::row![
                text("DeepGreen 0.3.0 · Local research and paper workflow · Research is not investment advice")
                    .size(12)
                    .color(p.muted),
                space::horizontal(),
                text(dir_str).size(12).color(p.muted),
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding {
            top: 14.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        });

        let centered_page = container(
            container(
                column![banners, slid_body, footer]
                    .spacing(16)
                    .width(Length::Fill),
            )
            .max_width(1260)
            .width(Length::Fill),
        )
        .center_x(Length::Fill)
        .padding(Padding {
            top: 18.0,
            right: 22.0,
            bottom: 48.0,
            left: 22.0,
        });

        let main_scroll = scrollable(centered_page)
            .id(self.main_scroll_id.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(glass_scrollable_style(p));

        let main_chrome = column![topbar, main_scroll]
            .width(Length::Fill)
            .height(Length::Fill);

        let mut layers: Vec<Element<'_, Message>> = vec![ambient.into(), main_chrome.into()];

        if let Some(sheet) = views::inspector_sheet(self, p) {
            let scrim_color = p.scrim;
            let scrim = mouse_area(
                container(space().width(Length::Fill).height(Length::Fill)).style(move |_| {
                    container::Style {
                        background: Some(Background::Color(scrim_color)),
                        ..container::Style::default()
                    }
                }),
            )
            .on_press(Message::CloseSheet);

            let sheet_layer = glass::GlassMotionLayer::new(sheet)
                .offset(Vector::new(0.0, self.sheet_y.value));

            let positioned = container(sheet_layer)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_right(Length::Fill)
                .padding([14, 14]);

            layers.push(scrim.into());
            layers.push(positioned.into());
        }

        if let Some(c) = &self.confirm {
            let scrim_color = p.scrim;
            let scrim = mouse_area(
                container(space().width(Length::Fill).height(Length::Fill)).style(move |_| {
                    container::Style {
                        background: Some(Background::Color(scrim_color)),
                        ..container::Style::default()
                    }
                }),
            )
            .on_press(Message::ConfirmResolve(false));

            let modal = glass::GlassMotionLayer::new(views::confirm_modal(c, p))
                .scale(self.confirm_scale.value);

            let centered = container(modal)
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .padding(24);

            layers.push(scrim.into());
            layers.push(centered.into());
        }

        if let Some((msg, bad, _)) = &self.toast {
            let pill = views::toast_pill(msg, *bad, p);
            let moved = glass::GlassMotionLayer::new(pill)
                .offset(Vector::new(self.toast_x.value, self.toast_y.value));
            let positioned = container(moved)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_right(Length::Fill)
                .align_bottom(Length::Fill)
                .padding([24, 24]);
            layers.push(positioned.into());
        }

        stack(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            system::theme_changes().map(Message::SystemTheme),
            Subscription::run(heartbeat_stream),
            keyboard::listen().map(Message::KeyboardEvent),
        ];

        if self.has_active_motion() {
            subs.push(window::frames().map(Message::AnimationFrame));
        }

        if self.sheet_dragging || self.toast_dragging {
            subs.push(event::listen_with(|ev, _status, _id| match ev {
                Event::Mouse(mouse::Event::CursorMoved { .. })
                | Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::GlobalEvent(ev))
                }
                _ => None,
            }));
        }

        Subscription::batch(subs)
    }
}

/* ---------- Async Worker Helpers ---------- */

fn spawn_dispatch<F>(app: Arc<App>, payload: Value, map: F) -> Task<Message>
where
    F: FnOnce(R<Value>) -> Message + Send + 'static,
{
    Task::perform(
        async move {
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let res = dispatch(&app, &payload);
                let _ = tx.send(res);
            });
            rx.await
                .unwrap_or_else(|_| Err("Worker task exited unexpectedly".into()))
        },
        map,
    )
}

fn heartbeat_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(8, async move |mut sender| {
        use iced::futures::{SinkExt as _, StreamExt as _};
        let (mut tx, mut rx) = iced::futures::channel::mpsc::channel::<Instant>(2);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                match tx.try_send(Instant::now()) {
                    Ok(()) => {}
                    Err(e) if e.is_disconnected() => break,
                    Err(_) => {}
                }
            }
        });
        let mut count: u8 = 0;
        while let Some(now) = rx.next().await {
            if sender.send(Message::TickClock(now)).await.is_err() {
                break;
            }
            count = count.wrapping_add(1);
            if count % 4 == 0 && sender.send(Message::RefreshPoll).await.is_err() {
                break;
            }
        }
    })
}

async fn pick_json_file() -> Option<PathBuf> {
    let handle = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .pick_file()
        .await?;
    Some(handle.path().to_path_buf())
}

async fn save_json_file(default_name: String) -> Option<PathBuf> {
    let handle = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .set_file_name(&default_name)
        .save_file()
        .await?;
    Some(handle.path().to_path_buf())
}

fn read_json_file(path: &PathBuf, limit: usize) -> R<Value> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Cannot read file: {e}"))?;
    if meta.len() > limit as u64 {
        return Err(format!(
            "File exceeds {} MB limit",
            limit / 1_000_000
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read file: {e}"))?;
    if bytes.len() > limit {
        return Err(format!(
            "File exceeds {} MB limit",
            limit / 1_000_000
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("Invalid JSON: {e}"))
}

fn default_mcp_args(name: &str) -> &'static str {
    match name {
        "run_backtest" | "verify_backtest_chronology" => "{\n  \"source\": \"sample\"\n}",
        "list_backtest_runs" => "{\n  \"limit\": 10\n}",
        "get_backtest_run" => "{\n  \"run_id\": \"\"\n}",
        "price_option_scenario" => "{\n  \"right\": \"put\",\n  \"entry_spot\": 10.0,\n  \"exit_spot\": 9.7,\n  \"strike\": 10.0,\n  \"entry_days\": 35,\n  \"exit_days\": 28,\n  \"entry_bid\": 0.46,\n  \"entry_ask\": 0.49\n}",
        _ => "{}",
    }
}

fn open_https_url(url: &str) -> R<()> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Only clean https:// URLs can be opened".into());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("/usr/bin/open");
        cmd.arg(trimmed);
        environment::strip_env(&mut cmd);
        cmd.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("rundll32.exe");
        cmd.args(["url.dll,FileProtocolHandler", trimmed]);
        environment::strip_env(&mut cmd);
        cmd.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(trimmed);
        environment::strip_env(&mut cmd);
        cmd.spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn detach_standalone_console() {
    unsafe extern "system" {
        fn GetConsoleProcessList(lpdwProcessList: *mut u32, dwProcessCount: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut pids = [0u32; 4];
    let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 4) };
    if count == 1 {
        unsafe {
            FreeConsole();
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn detach_standalone_console() {}

pub fn run(normal: Arc<App>, demo_app: Arc<App>) -> R<()> {
    detach_standalone_console();
    let icon = window::icon::from_rgba(glass::WINDOW_ICON_RGBA.to_vec(), 64, 64).ok();
    let win = window::Settings {
        size: Size::new(1340.0, 860.0),
        min_size: Some(Size::new(860.0, 620.0)),
        position: window::Position::Centered,
        icon,
        ..Default::default()
    };

    iced::application(
        move || DesktopApp::boot(normal.clone(), demo_app.clone()),
        DesktopApp::update,
        DesktopApp::view,
    )
    .title(DesktopApp::title)
    .theme(DesktopApp::theme)
    .subscription(DesktopApp::subscription)
    .window(win)
    .antialiasing(true)
    .run()
    .map_err(|e| format!("Desktop UI error: {e}"))
}

#[cfg(test)]
mod backtest_form_tests {
    use super::*;
    use crate::backtest::{run_backtest, BacktestDataset};

    #[test]
    fn budget_and_reserve_are_validated_in_display_units() {
        let mut form = BtFormState::default();
        let cfg = form.to_config().unwrap();
        assert_eq!(cfg.budget_pct, BacktestConfig::default().budget_pct);
        assert_eq!(cfg.reserve_cents, BacktestConfig::default().reserve_cents);
        assert_eq!(cfg.capped_entry_budget(50_000, 50_000), 1_000);
        for invalid in ["", "0", "0.09", "100.1", "NaN"] {
            form.budget_percent = invalid.into();
            assert!(form.to_config().is_err());
        }
        form.budget_percent = "0.1".into();
        assert_eq!(form.to_config().unwrap().budget_pct, 0.001);
        form.budget_percent = "100".into();
        for invalid in ["", "-0.01", "0.005", "1000.01", "inf"] {
            form.reserve_dollars = invalid.into();
            assert!(form.to_config().is_err());
        }
        form.reserve_dollars = "1000".into();
        assert_eq!(form.to_config().unwrap().reserve_cents, 100_000);
        form.reserve_dollars = "0".into();
        let cfg = form.to_config().unwrap();
        assert_eq!(cfg.reserve_cents, 0);
        assert_eq!(cfg.capped_entry_budget(50_000, 50_000), 50_000);
    }

    #[test]
    fn changing_the_reserve_unlocks_more_sample_positions_at_500_dollars() {
        let ds = BacktestDataset::example();
        let mut form = BtFormState {
            max_open_positions: "3".into(),
            random_controls: "0".into(),
            bootstrap_iters: "0".into(),
            ..Default::default()
        };
        let replay = |form: &BtFormState| {
            let cfg = form.to_config().unwrap();
            assert_eq!((cfg.cap_cents, cfg.starting_cash_cents), (50_000, 50_000));
            let report = run_backtest(&ds, &cfg).unwrap();
            assert!(report.chronology.passed);
            report.capped_ledger
        };
        let baseline = replay(&form);
        form.budget_percent = "9.9".into();
        form.reserve_dollars = "0.51".into();
        let tight = replay(&form);
        // At $49.50 per entry, a $49 contract fits with exactly $0.50 left.
        form.reserve_dollars = "0.50".into();
        let expanded = replay(&form);
        assert!(expanded.trade_count > baseline.trade_count);
        assert!(expanded.trade_count > tight.trade_count);
        assert_eq!(expanded.equity_curve[0].open_positions, 3);
        assert!(expanded.equity_curve.iter().all(|pt| pt.cash_cents >= 0));
    }
}

#[cfg(test)]
mod agent_view_tests {
    use super::*;

    #[test]
    fn history_and_export_include_only_supported_reports() {
        let desk = Arc::new(crate::tests::desk(DEMO_START));
        for kind in ["daily", "research", "backtest", "experiment", "retired"] {
            desk.db().unwrap().conn.execute(
                "INSERT INTO briefs(t,v) VALUES(?1,?2)",
                rusqlite::params![DEMO_START, json!({"kind":kind}).to_string()],
            ).unwrap();
        }
        desk.db().unwrap().conn.execute("INSERT INTO archived_briefs VALUES(5,?1)", [DEMO_START]).unwrap();
        desk.db().unwrap().conn.execute_batch(
            "INSERT INTO log(t,kind,detail) VALUES
             (1,'experiment','Old report'), (2,'Error','experiment · Old error'),
             (3,'Error','daily · Check connection');",
        ).unwrap();
        for action in ["state", "export"] {
            let result = dispatch(&desk, &json!({"action":action})).unwrap();
            let journal = if action == "state" { "log" } else { "journal" };
            let rows = result[journal].as_array().unwrap();
            assert!(rows.iter().any(|row| row["detail"] == "daily · Check connection"));
            assert!(!rows.iter().any(|row| row["detail"].as_str().unwrap().contains("Old ")));
            let kinds: Vec<_> = result["briefs"].as_array().unwrap().iter()
                .map(|r| r["kind"].as_str().unwrap()).collect();
            assert_eq!(kinds, ["backtest", "research", "daily"]);
        }
        let db = desk.db().unwrap();
        assert_eq!(db.brief_page(false, 0).unwrap()["total"], 3);
        assert_eq!(db.brief_page(true, 0).unwrap()["total"], 0);
        assert!(db.set_brief_archived(4, true, DEMO_START).is_err());
        assert!(db.set_brief_archived(5, false, DEMO_START).is_err());
        assert_eq!(db.archive_briefs_through(5, DEMO_START).unwrap(), "Archived 3 reports");
        assert_eq!(db.conn.query_row("SELECT count(*) FROM briefs", [], |r| r.get::<_, i64>(0)).unwrap(), 5);
    }

    #[test]
    fn report_history_paginates_archives_and_restores_without_rewriting_briefs() {
        let desk = Arc::new(crate::tests::desk(DEMO_START));
        let add = |i| {
            let b = json!({"at":DEMO_START,"kind":"daily","model":"local",
                "report":{"summary":format!("Brief {i}"),"risk":"Risk","next_test":"Check"}});
            desk.db().unwrap().conn.execute("INSERT INTO briefs(t,v) VALUES(?1,?2)",
                rusqlite::params![DEMO_START,b.to_string()]).unwrap();
        };
        for i in 1..=22 { add(i); }
        let state = || dispatch(&desk, &json!({"action":"state"})).unwrap();
        let page = |archived, offset| dispatch(&desk, &json!({
            "action":"state","report_archive":archived,"offset":offset
        })).unwrap();
        assert_eq!(state()["briefs"].as_array().unwrap().len(), 5);
        assert_eq!(state()["briefs"][4]["id"],18);
        assert_eq!(page(false,20)["report_page"]["rows"][1]["id"],1);
        let (mut ui, _) = DesktopApp::boot(
            desk.clone(), Arc::new(App::new(PathBuf::new(),true).unwrap())
        );
        let _ = ui.update(Message::SelectTab(6));
        let _ = ui.update(Message::ShowReports { archived:false, offset:20 });
        let _ = ui.update(Message::StateLoaded { for_demo:false, result:Ok(page(false,20)) });
        assert!(views::inspector_sheet(&ui,ui.palette()).is_some());
        let _ = ui.update(Message::ConfirmArchiveReports { through:22, total:22 });
        let _ = ui.update(Message::ConfirmResolve(false));
        assert_eq!(page(false,0)["report_page"]["total"],22);
        let move_report = |id,archived| dispatch(&desk,
            &json!({"action":"move_report","id":id,"archived":archived}));
        move_report(22,true).unwrap();
        assert_eq!(state()["briefs"][0]["id"],21);
        assert_eq!(state()["briefs"][4]["id"],17);
        move_report(21,true).unwrap();
        assert_eq!(page(false,20)["report_page"]["offset"],10);
        assert!(move_report(999,true).is_err());
        move_report(22,false).unwrap();
        let cutoff = page(false,0)["report_page"]["newest"].clone();
        add(23);
        dispatch(&desk,&json!({"action":"archive_reports","through":cutoff})).unwrap();
        assert_eq!(state()["briefs"].as_array().unwrap().len(),1);
        assert_eq!(state()["briefs"][0]["id"],23);
        move_report(23,true).unwrap();
        assert!(state()["briefs"].as_array().unwrap().is_empty());
        assert_eq!(page(true,0)["report_page"]["total"],23);
        move_report(1,false).unwrap();
        assert_eq!(state()["briefs"][0]["report"]["summary"],"Brief 1");
        assert_eq!(desk.db().unwrap().conn.query_row(
            "SELECT count(*) FROM briefs WHERE json_extract(v,'$.id') IS NULL", [],
            |r| r.get::<_,i64>(0)).unwrap(),23);
    }

    #[test]
    fn evidence_switches_round_trip_independently_of_order_permission() {
        let mut form=SettingsFormState::default();
        assert!(!form.local_filing_review && !form.alpha_fallback);
        form.local_filing_review=true;
        form.alpha_fallback=true;
        let cfg:crate::store::Settings=serde_json::from_value(form.to_config_json().unwrap()).unwrap();
        cfg.validate().unwrap();
        assert!(!cfg.scheduled_long_orders && !cfg.autopilot);
        let mut restored=SettingsFormState::default();
        restored.sync_from_snapshot(&json!({"config":cfg}));
        assert!(restored.local_filing_review && restored.alpha_fallback);
    }

    #[test]
    fn paper_dialog_shows_the_exact_ticket_and_cancellation_leaves_state_untouched() {
        let t = crate::now();
        let desk = Arc::new(crate::tests::desk(t));
        let stock = crate::tests::paper::stock_row(t);
        desk.db()
            .unwrap()
            .save_batch(
                crate::engine::Batch {
                    rows: vec![stock],
                    ..Default::default()
                },
                t,
            )
            .unwrap();
        let (mut ui, _) = DesktopApp::boot(
            desk.clone(),
            Arc::new(App::new(PathBuf::new(), true).unwrap()),
        );
        for (action, ticker, qty) in [("buy", "ALDR", "1"), ("buy_stock", "EQTY", "0.09")] {
            let _ = ui.update(Message::SelectTab(1));
            let _ = ui.update(Message::ConfirmOrder {
                action: action.into(),
                key: crate::engine::id(ticker, t),
            });
            let c = ui.confirm.as_ref().unwrap();
            let ConfirmAction::Order(ticket) = &c.action else {
                panic!("Expected an order")
            };
            assert_eq!(ticket.ticker, ticker);
            assert_eq!(ticket.qty, qty);
            assert_eq!(ticket.debit, Some(900));
            assert!(c
                .summary
                .iter()
                .any(|(label, value)| label == "Instrument" && value == &ticket.symbol));
            let _ = ui.view();
            let _ = ui.update(Message::ConfirmResolve(false));
        }
        let _ = ui.update(Message::SelectTab(8));
        let _ = ui.update(Message::UpdateSettingsForm(SettingsField::Risk(
            1,
            "3.00".into(),
        )));
        let _ = ui.update(Message::SaveSettings);
        let ConfirmAction::Risk { before, after, .. } = &ui.confirm.as_ref().unwrap().action else {
            panic!("Expected a risk confirmation")
        };
        assert_eq!((before.entry_bps, after.entry_bps), (200, 300));
        let _ = ui.view();
        let _ = ui.update(Message::ConfirmResolve(false));
        let db = desk.db().unwrap();
        assert_eq!(db.config().unwrap().risk, Risk::default());
        assert_eq!(
            db.conn
                .query_row("SELECT count(*) FROM intents", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn agent_progress_drawer_toggles_details_across_briefs_audits_and_research() {
        let desk = || Arc::new(App::new(PathBuf::new(), true).unwrap());
        let (mut ui, _) = DesktopApp::boot(desk(), desk());
        assert!(!ui.agent_details_open);
        assert!(!ui.auto_details_open);

        // Toggle local AI details independently of signal/automation details
        let _ = ui.update(Message::ToggleAgentDetails);
        assert!(ui.agent_details_open);
        assert!(!ui.auto_details_open);

        // Active daily brief on Local agent & Overview tabs
        ui.snapshot["llm_busy"] = json!(true);
        ui.snapshot["agent_activity"]["latest"] = json!({
            "active": true,
            "trigger": "Manual",
            "kind": "daily",
            "model": "qwen3:4b",
            "model_digest": "abcdef012345",
            "phase": "inference",
            "step": 3,
            "total": 5,
            "detail": "Generating daily brief commentary",
            "started": DEMO_START,
            "updated_at": DEMO_START + 4,
            "note_chars": 42,
            "context_summary": "10 symbols · 2 filings · 4/4 credit feeds fresh",
            "tools_used": [],
            "inference": {
                "calls": 1,
                "prompt_chars": 1200,
                "response_chars": 240,
                "prompt_tokens": 310,
                "output_tokens": 75,
                "load_ms": 1100,
                "eval_ms": 3400,
                "wall_ms": 4500
            },
            "steps": [
                {"at": DEMO_START, "phase": "starting", "detail": "Starting daily brief"},
                {"at": DEMO_START + 1, "phase": "model", "detail": "Model qwen3:4b verified"},
                {"at": DEMO_START + 2, "phase": "context", "detail": "Context ready"},
                {"at": DEMO_START + 3, "phase": "inference", "detail": "Generating daily brief commentary"}
            ]
        });
        let _ = ui.update(Message::SelectTab(6));
        let _ = ui.view();
        let _ = ui.update(Message::SelectTab(0));
        let _ = ui.view();

        // Completed backtest audit with MCP replay tool & telemetry
        ui.snapshot["llm_busy"] = json!(false);
        ui.snapshot["agent_activity"]["latest"]["active"] = json!(false);
        ui.snapshot["agent_activity"]["latest"]["kind"] = json!("backtest");
        ui.snapshot["agent_activity"]["latest"]["phase"] = json!("done");
        ui.snapshot["agent_activity"]["latest"]["ok"] = json!(true);
        ui.snapshot["agent_activity"]["latest"]["step"] = json!(7);
        ui.snapshot["agent_activity"]["latest"]["total"] = json!(7);
        ui.snapshot["agent_activity"]["latest"]["finished"] = json!(DEMO_START + 12);
        ui.snapshot["agent_activity"]["latest"]["tools_used"] = json!(["run_backtest"]);
        let _ = ui.update(Message::SelectTab(6));
        let _ = ui.view();

        // Weekend research (failed run) rendered on both Research tab (4) and Local agent tab (6)
        ui.snapshot["agent_activity"]["latest"]["kind"] = json!("research");
        ui.snapshot["agent_activity"]["latest"]["phase"] = json!("error");
        ui.snapshot["agent_activity"]["latest"]["ok"] = json!(false);
        ui.snapshot["agent_activity"]["latest"]["error"] = json!("Local Ollama unavailable");
        let _ = ui.update(Message::SelectTab(4));
        let _ = ui.view();
        let _ = ui.update(Message::SelectTab(6));
        let _ = ui.view();

        // Collapse details cleanly
        let _ = ui.update(Message::ToggleAgentDetails);
        assert!(!ui.agent_details_open);
        let _ = ui.view();
    }
}
