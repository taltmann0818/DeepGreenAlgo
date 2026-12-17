-- DeepGreen Operational Telemetry & Monitoring Schema (Azure SQL Database)
-- Strictly excludes raw collected data (SEC documents, market quote samples,
-- OHLCV bars, option chain snapshots, raw discoveries, and raw review passages).

IF SCHEMA_ID(N'ops') IS NULL
    EXEC(N'CREATE SCHEMA ops');
GO

IF OBJECT_ID(N'ops.instances', N'U') IS NULL
CREATE TABLE ops.instances (
    instance_id                  NVARCHAR(64)   NOT NULL PRIMARY KEY,
    host_name                    NVARCHAR(128)  NOT NULL,
    os_platform                  NVARCHAR(32)   NOT NULL,
    app_version                  NVARCHAR(32)   NOT NULL,
    started_at_utc               BIGINT         NOT NULL,
    last_heartbeat_utc           BIGINT         NOT NULL,
    last_heartbeat_dt            AS DATEADD(SECOND, last_heartbeat_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    autopilot_enabled            BIT            NOT NULL,
    agent_enabled                BIT            NOT NULL,
    alpaca_enabled               BIT            NOT NULL,
    indicative_quotes            BIT            NOT NULL,
    paper_automation_enabled     BIT            NOT NULL,
    paper_orders_env_enabled     BIT            NOT NULL,
    paper_automation_env_enabled BIT            NOT NULL,
    edgar_enabled                BIT            NOT NULL,
    archive_enabled              BIT            NOT NULL,
    massive_filings_enabled      BIT            NOT NULL,
    capture_quotes_enabled       BIT            NOT NULL,
    inbox_enabled                BIT            NOT NULL,
    ollama_model                 NVARCHAR(96)   NOT NULL,
    signal_interval_mins         INT            NOT NULL,
    risk_aversion                FLOAT          NOT NULL,
    max_positions                INT            NOT NULL,
    watchlist_count              INT            NOT NULL,
    sec_busy                     BIT            NOT NULL,
    paper_busy                   BIT            NOT NULL,
    llm_busy                     BIT            NOT NULL,
    signal_busy                  BIT            NOT NULL,
    collectors_busy_mask         INT            NOT NULL,
    last_sec_utc                 BIGINT         NOT NULL,
    last_scan_utc                BIGINT         NOT NULL,
    last_signals_utc             BIGINT         NOT NULL,
    last_backup_utc              BIGINT         NOT NULL,
    last_capture_utc             BIGINT         NOT NULL,
    capture_requested            INT            NOT NULL,
    capture_fresh                INT            NOT NULL,
    latest_review_utc            BIGINT         NULL,
    filings_count                INT            NOT NULL,
    pending_downloads_count      INT            NOT NULL,
    retrying_downloads_count     INT            NOT NULL,
    documents_count              INT            NOT NULL,
    reviews_count                INT            NOT NULL,
    panels_count                 INT            NOT NULL,
    measurements_complete        INT            NOT NULL,
    measurements_gaps            INT            NOT NULL,
    measurements_waiting         INT            NOT NULL,
    missed_sessions_count        INT            NOT NULL,
    mapped_issuers_count         INT            NOT NULL,
    obs_count                    INT            NOT NULL,
    labels_count                 INT            NOT NULL,
    variants_tried               INT            NOT NULL,
    universe_selected_count      INT            NULL,
    universe_resolved_count      INT            NULL,
    universe_missing_count       INT            NULL,
    universe_ambiguous_count     INT            NULL,
    universe_source              NVARCHAR(32)   NULL,
    paper_error                  NVARCHAR(1024) NOT NULL,
    azure_sync_error             NVARCHAR(1024) NOT NULL
);
GO

IF OBJECT_ID(N'ops.pipeline_progress', N'U') IS NULL
CREATE TABLE ops.pipeline_progress (
    instance_id    NVARCHAR(64)   NOT NULL PRIMARY KEY,
    active         BIT            NOT NULL,
    job            NVARCHAR(64)   NOT NULL,
    phase          NVARCHAR(64)   NOT NULL,
    step           INT            NOT NULL,
    total          INT            NOT NULL,
    symbol         NVARCHAR(64)   NOT NULL,
    detail         NVARCHAR(1024) NOT NULL,
    started_at_utc BIGINT         NOT NULL,
    updated_at_utc BIGINT         NOT NULL,
    updated_at_dt  AS DATEADD(SECOND, updated_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    error_text     NVARCHAR(1024) NULL,
    steps_json     NVARCHAR(MAX)  NOT NULL
);
GO

IF OBJECT_ID(N'ops.activity_log', N'U') IS NULL
CREATE TABLE ops.activity_log (
    instance_id NVARCHAR(64)  NOT NULL,
    log_id      BIGINT        NOT NULL,
    at_utc      BIGINT        NOT NULL,
    at_dt       AS DATEADD(SECOND, at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    kind        NVARCHAR(64)  NOT NULL,
    detail      NVARCHAR(MAX) NOT NULL,
    CONSTRAINT PK_ops_activity_log PRIMARY KEY (instance_id, log_id)
);
GO

IF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = N'IX_ops_activity_log_at' AND object_id = OBJECT_ID(N'ops.activity_log'))
CREATE INDEX IX_ops_activity_log_at ON ops.activity_log (at_utc DESC, log_id DESC);
GO

IF OBJECT_ID(N'ops.paper_account_state', N'U') IS NULL
CREATE TABLE ops.paper_account_state (
    instance_id              NVARCHAR(64)  NOT NULL PRIMARY KEY,
    synced_at_utc            BIGINT        NOT NULL,
    synced_at_dt             AS DATEADD(SECOND, synced_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    account_binding_hash     NVARCHAR(128) NOT NULL,
    account_status           NVARCHAR(32)  NOT NULL,
    cash_cents               BIGINT        NOT NULL,
    equity_cents             BIGINT        NOT NULL,
    buying_power_cents       BIGINT        NOT NULL,
    last_equity_cents        BIGINT        NOT NULL,
    high_watermark_cents     BIGINT        NOT NULL,
    daily_pnl_cents          BIGINT        NOT NULL,
    book_date                NVARCHAR(16)  NOT NULL,
    last_trade_utc           BIGINT        NOT NULL,
    book_busy                BIT           NOT NULL,
    book_halted              BIT           NOT NULL,
    broker_blocked           BIT           NOT NULL,
    trading_blocked          BIT           NOT NULL,
    account_blocked          BIT           NOT NULL,
    options_trading_level    INT           NULL,
    options_approved_level   INT           NULL,
    market_is_open           BIT           NOT NULL,
    open_orders_count        INT           NOT NULL,
    positions_count          INT           NOT NULL,
    unresolved_intents_count INT           NOT NULL
);
GO

IF OBJECT_ID(N'ops.equity_history', N'U') IS NULL
CREATE TABLE ops.equity_history (
    instance_id  NVARCHAR(64) NOT NULL,
    at_utc       BIGINT       NOT NULL,
    at_dt        AS DATEADD(SECOND, at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    cash_cents   BIGINT       NOT NULL,
    equity_cents BIGINT       NOT NULL,
    CONSTRAINT PK_ops_equity_history PRIMARY KEY (instance_id, at_utc)
);
GO

IF OBJECT_ID(N'ops.paper_orders', N'U') IS NULL
CREATE TABLE ops.paper_orders (
    instance_id      NVARCHAR(64)  NOT NULL,
    order_id         NVARCHAR(128) NOT NULL,
    client_order_id  NVARCHAR(128) NULL,
    submitted_at_utc BIGINT        NULL,
    submitted_at_dt  AS CASE WHEN submitted_at_utc IS NULL THEN NULL ELSE DATEADD(SECOND, submitted_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))) END,
    symbol           NVARCHAR(64)  NOT NULL,
    qty              NVARCHAR(32)  NOT NULL,
    side             NVARCHAR(16)  NOT NULL,
    status           NVARCHAR(32)  NOT NULL,
    filled_qty       NVARCHAR(32)  NULL,
    filled_avg_price NVARCHAR(32)  NULL,
    filled_at_utc    BIGINT        NULL,
    limit_price      NVARCHAR(32)  NULL,
    position_intent  NVARCHAR(32)  NULL,
    updated_at_utc   BIGINT        NOT NULL,
    CONSTRAINT PK_ops_paper_orders PRIMARY KEY (instance_id, order_id)
);
GO

IF OBJECT_ID(N'ops.paper_fills', N'U') IS NULL
CREATE TABLE ops.paper_fills (
    instance_id        NVARCHAR(64)  NOT NULL,
    fill_id            NVARCHAR(128) NOT NULL,
    order_id           NVARCHAR(128) NULL,
    transaction_at_utc BIGINT        NOT NULL,
    transaction_at_dt  AS DATEADD(SECOND, transaction_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    symbol             NVARCHAR(64)  NOT NULL,
    price              NVARCHAR(32)  NOT NULL,
    qty                NVARCHAR(32)  NOT NULL,
    side               NVARCHAR(16)  NOT NULL,
    fill_type          NVARCHAR(32)  NULL,
    CONSTRAINT PK_ops_paper_fills PRIMARY KEY (instance_id, fill_id)
);
GO

IF OBJECT_ID(N'ops.paper_intents', N'U') IS NULL
CREATE TABLE ops.paper_intents (
    instance_id NVARCHAR(64)  NOT NULL,
    cid         NVARCHAR(128) NOT NULL,
    at_utc      BIGINT        NOT NULL,
    at_dt       AS DATEADD(SECOND, at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    symbol      NVARCHAR(64)  NULL,
    side        NVARCHAR(16)  NULL,
    limit_price NVARCHAR(32)  NULL,
    terminal    BIT           NOT NULL,
    body_json   NVARCHAR(MAX) NOT NULL,
    CONSTRAINT PK_ops_paper_intents PRIMARY KEY (instance_id, cid)
);
GO

IF OBJECT_ID(N'ops.paper_positions', N'U') IS NULL
CREATE TABLE ops.paper_positions (
    instance_id     NVARCHAR(64) NOT NULL,
    symbol          NVARCHAR(64) NOT NULL,
    synced_at_utc   BIGINT       NOT NULL,
    synced_at_dt    AS DATEADD(SECOND, synced_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    asset_class     NVARCHAR(32) NOT NULL,
    qty             NVARCHAR(32) NOT NULL,
    side            NVARCHAR(16) NOT NULL,
    avg_entry_price NVARCHAR(32) NULL,
    market_value    NVARCHAR(32) NULL,
    unrealized_pl   NVARCHAR(32) NULL,
    current_price   NVARCHAR(32) NULL,
    is_open         BIT          NOT NULL,
    CONSTRAINT PK_ops_paper_positions PRIMARY KEY (instance_id, symbol)
);
GO

IF OBJECT_ID(N'ops.signal_runs', N'U') IS NULL
CREATE TABLE ops.signal_runs (
    instance_id            NVARCHAR(64)  NOT NULL,
    as_of_utc              BIGINT        NOT NULL,
    as_of_dt               AS DATEADD(SECOND, as_of_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    models_used            NVARCHAR(256) NOT NULL,
    warnings_count         INT           NOT NULL,
    warnings_json          NVARCHAR(MAX) NOT NULL,
    assets_scored          INT           NOT NULL,
    active_positions       INT           NOT NULL,
    net_exposure           FLOAT         NOT NULL,
    gross_exposure         FLOAT         NOT NULL,
    net_beta               FLOAT         NOT NULL,
    net_smb                FLOAT         NOT NULL,
    alpha_beta_corr        FLOAT         NOT NULL,
    expected_annual_return FLOAT         NOT NULL,
    annual_volatility      FLOAT         NOT NULL,
    expected_sharpe        FLOAT         NOT NULL,
    covariance_method      NVARCHAR(64)  NOT NULL,
    leftover_cash          FLOAT         NOT NULL,
    CONSTRAINT PK_ops_signal_runs PRIMARY KEY (instance_id, as_of_utc)
);
GO

IF OBJECT_ID(N'ops.signal_targets', N'U') IS NULL
CREATE TABLE ops.signal_targets (
    instance_id       NVARCHAR(64) NOT NULL,
    as_of_utc         BIGINT       NOT NULL,
    ticker            NVARCHAR(16) NOT NULL,
    sector            NVARCHAR(64) NOT NULL,
    close_px          FLOAT        NOT NULL,
    tft_r_hat_h       FLOAT        NULL,
    tft_sigma_h       FLOAT        NULL,
    kronos_r_hat_h    FLOAT        NULL,
    kronos_sigma_h    FLOAT        NULL,
    chronos_r_hat_h   FLOAT        NULL,
    chronos_sigma_h   FLOAT        NULL,
    ensemble_r_hat_h  FLOAT        NOT NULL,
    ensemble_sigma_h  FLOAT        NOT NULL,
    ir_norm           FLOAT        NOT NULL,
    mkt_beta          FLOAT        NOT NULL,
    smb_exposure      FLOAT        NOT NULL,
    alpha_pure        FLOAT        NOT NULL,
    sigma_idio_daily  FLOAT        NOT NULL,
    bl_posterior_mu   FLOAT        NOT NULL,
    opt_weight        FLOAT        NOT NULL,
    target_dollars    FLOAT        NOT NULL,
    target_shares     FLOAT        NOT NULL,
    option_signal     FLOAT        NOT NULL,
    CONSTRAINT PK_ops_signal_targets PRIMARY KEY (instance_id, as_of_utc, ticker)
);
GO

-- Keep legacy nullable forecast columns for historical runs.
IF COL_LENGTH(N'ops.signal_targets', N'kit_r_hat_h') IS NULL
    ALTER TABLE ops.signal_targets ADD kit_r_hat_h FLOAT NULL;
IF COL_LENGTH(N'ops.signal_targets', N'kit_sigma_h') IS NULL
    ALTER TABLE ops.signal_targets ADD kit_sigma_h FLOAT NULL;
GO

IF OBJECT_ID(N'ops.source_coverage', N'U') IS NULL
CREATE TABLE ops.source_coverage (
    instance_id NVARCHAR(64)   NOT NULL,
    source      NVARCHAR(64)   NOT NULL,
    attempt_utc BIGINT         NOT NULL,
    attempt_dt  AS DATEADD(SECOND, attempt_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    success_utc BIGINT         NULL,
    success_dt  AS CASE WHEN success_utc IS NULL THEN NULL ELSE DATEADD(SECOND, success_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))) END,
    error_text  NVARCHAR(1024) NULL,
    CONSTRAINT PK_ops_source_coverage PRIMARY KEY (instance_id, source)
);
GO

IF OBJECT_ID(N'ops.missed_sessions', N'U') IS NULL
CREATE TABLE ops.missed_sessions (
    instance_id  NVARCHAR(64) NOT NULL,
    session_date NVARCHAR(16) NOT NULL,
    detected_utc BIGINT       NOT NULL,
    detected_dt  AS DATEADD(SECOND, detected_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    CONSTRAINT PK_ops_missed_sessions PRIMARY KEY (instance_id, session_date)
);
GO

IF OBJECT_ID(N'ops.briefs', N'U') IS NULL
CREATE TABLE ops.briefs (
    instance_id    NVARCHAR(64)  NOT NULL,
    brief_id       BIGINT        NOT NULL,
    at_utc         BIGINT        NOT NULL,
    at_dt          AS DATEADD(SECOND, at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    kind           NVARCHAR(32)  NOT NULL,
    model          NVARCHAR(96)  NOT NULL,
    model_digest   NVARCHAR(128) NOT NULL,
    prompt_hash    NVARCHAR(128) NOT NULL,
    mcp_tools_json NVARCHAR(512) NOT NULL,
    summary        NVARCHAR(MAX) NOT NULL,
    risk           NVARCHAR(MAX) NOT NULL,
    next_test      NVARCHAR(MAX) NOT NULL,
    CONSTRAINT PK_ops_briefs PRIMARY KEY (instance_id, brief_id)
);
GO

IF OBJECT_ID(N'ops.backtest_runs', N'U') IS NULL
CREATE TABLE ops.backtest_runs (
    instance_id               NVARCHAR(64)  NOT NULL,
    run_id                    NVARCHAR(128) NOT NULL,
    created_at_utc            BIGINT        NOT NULL,
    created_at_dt             AS DATEADD(SECOND, created_at_utc, CAST('1970-01-01T00:00:00' AS DATETIME2(0))),
    dataset_name              NVARCHAR(256) NOT NULL,
    eval_cutoff_utc           BIGINT        NOT NULL,
    resolved_decisions        INT           NOT NULL,
    quarantined_events        INT           NOT NULL,
    capped_net_cents          BIGINT        NOT NULL,
    capped_trades             INT           NOT NULL,
    capped_dd_cents           BIGINT        NOT NULL,
    uncapped_net_cents        BIGINT        NOT NULL,
    uncapped_trades           INT           NOT NULL,
    uncapped_dd_cents         BIGINT        NOT NULL,
    chronology_passed         BIT           NOT NULL,
    capped_p_value            FLOAT         NULL,
    uncapped_p_value          FLOAT         NULL,
    combined_capped_net_cents BIGINT        NOT NULL,
    combined_uncapped_net_cents BIGINT      NOT NULL,
    warnings_json             NVARCHAR(MAX) NOT NULL,
    CONSTRAINT PK_ops_backtest_runs PRIMARY KEY (instance_id, run_id)
);
GO

IF OBJECT_ID(N'ops.research_metrics', N'U') IS NULL
CREATE TABLE ops.research_metrics (
    instance_id    NVARCHAR(64) NOT NULL,
    family_name    NVARCHAR(32) NOT NULL,
    updated_at_utc BIGINT       NOT NULL,
    eligible       INT          NOT NULL,
    n_outcomes     INT          NOT NULL,
    dates          INT          NOT NULL,
    ic             FLOAT        NULL,
    spread_bps     FLOAT        NULL,
    spread_dates   INT          NOT NULL,
    CONSTRAINT PK_ops_research_metrics PRIMARY KEY (instance_id, family_name)
);
GO

CREATE OR ALTER VIEW ops.vw_latest_status AS
SELECT
    i.instance_id,
    i.host_name,
    i.os_platform,
    i.app_version,
    i.last_heartbeat_dt,
    DATEDIFF(SECOND, i.last_heartbeat_dt, SYSUTCDATETIME()) AS heartbeat_age_secs,
    i.autopilot_enabled,
    i.alpaca_enabled,
    i.paper_automation_enabled,
    i.edgar_enabled,
    i.archive_enabled,
    i.capture_quotes_enabled,
    i.sec_busy,
    i.paper_busy,
    i.llm_busy,
    i.signal_busy,
    p.active AS pipeline_active,
    p.job AS pipeline_job,
    p.phase AS pipeline_phase,
    p.step AS pipeline_step,
    p.total AS pipeline_total,
    p.detail AS pipeline_detail,
    p.updated_at_dt AS pipeline_updated_dt,
    p.error_text AS pipeline_error,
    a.equity_cents / 100.0 AS equity_usd,
    a.cash_cents / 100.0 AS cash_usd,
    a.daily_pnl_cents / 100.0 AS daily_pnl_usd,
    a.book_halted,
    a.broker_blocked,
    a.positions_count,
    a.open_orders_count,
    a.market_is_open,
    i.filings_count,
    i.pending_downloads_count,
    i.retrying_downloads_count,
    i.documents_count,
    i.reviews_count,
    i.measurements_complete,
    i.measurements_gaps,
    i.measurements_waiting,
    i.missed_sessions_count,
    i.paper_error,
    i.azure_sync_error
FROM ops.instances i
LEFT JOIN ops.pipeline_progress p ON p.instance_id = i.instance_id
LEFT JOIN ops.paper_account_state a ON a.instance_id = i.instance_id;
GO

CREATE OR ALTER VIEW ops.vw_open_positions AS
SELECT
    instance_id,
    symbol,
    synced_at_dt,
    asset_class,
    qty,
    side,
    avg_entry_price,
    market_value,
    unrealized_pl,
    current_price
FROM ops.paper_positions
WHERE is_open = 1;
GO

CREATE OR ALTER VIEW ops.vw_recent_activity AS
SELECT TOP 500
    instance_id,
    log_id,
    at_dt,
    kind,
    detail
FROM ops.activity_log
ORDER BY at_utc DESC, log_id DESC;
GO

CREATE OR ALTER VIEW ops.vw_collector_health AS
SELECT
    instance_id,
    source,
    attempt_dt,
    success_dt,
    CASE WHEN error_text IS NOT NULL AND LEN(error_text) > 0 THEN 1 ELSE 0 END AS has_error,
    error_text
FROM ops.source_coverage;
GO

CREATE OR ALTER VIEW ops.vw_latest_signal_portfolio AS
SELECT
    t.instance_id,
    r.as_of_dt,
    r.models_used,
    r.expected_sharpe,
    r.net_beta,
    t.ticker,
    t.sector,
    t.close_px,
    t.ensemble_r_hat_h,
    t.ensemble_sigma_h,
    t.alpha_pure,
    t.opt_weight,
    t.target_dollars,
    t.target_shares,
    t.option_signal
FROM ops.signal_targets t
INNER JOIN ops.signal_runs r
    ON r.instance_id = t.instance_id AND r.as_of_utc = t.as_of_utc
INNER JOIN (
    SELECT instance_id, MAX(as_of_utc) AS latest_as_of
    FROM ops.signal_runs
    GROUP BY instance_id
) latest
    ON latest.instance_id = r.instance_id AND latest.latest_as_of = r.as_of_utc;
GO
