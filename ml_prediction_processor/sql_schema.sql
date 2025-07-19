-- SQL Schema for ML Prediction Trading Function Logging
-- =====================================================
-- 
-- This script creates the necessary tables for comprehensive trade execution logging
-- combining ML predictions, alpha signals, and trade execution data.

-- Drop tables if they exist (for development/testing)
-- Uncomment the following lines if you need to recreate tables
-- DROP TABLE IF EXISTS TradeExecutionLog;
-- DROP TABLE IF EXISTS ExecutionAuditLog;

-- Main trade execution log table
-- Stores detailed records for each ticker combining prediction, alpha, and trade data
CREATE TABLE TradeExecutionLog (
    -- Primary identifiers
    LogId UNIQUEIDENTIFIER PRIMARY KEY DEFAULT NEWID(),
    RunId NVARCHAR(100) NOT NULL,
    ExecutionTimestamp DATETIME2 DEFAULT GETUTCDATE(),
    Ticker NVARCHAR(10) NOT NULL,
    
    -- ML Prediction Data
    PredictedReturn DECIMAL(10,6) NULL,
    PredictionConfidenceLow DECIMAL(10,6) NULL,
    PredictionConfidenceHigh DECIMAL(10,6) NULL,
    PredictionSigma DECIMAL(10,6) NULL,
    
    -- Alpha Signal Data
    AlphaSignal DECIMAL(10,6) NULL,
    AlphaPure DECIMAL(10,6) NULL,
    AlphaShrunk DECIMAL(10,6) NULL,
    MarketBeta DECIMAL(8,4) NULL,
    SectorExposure NVARCHAR(50) NULL,
    SMBExposure DECIMAL(8,4) NULL,
    
    -- Portfolio Optimization Data
    TargetWeight DECIMAL(8,6) NULL,
    CurrentWeight DECIMAL(8,6) NULL,
    WeightChange DECIMAL(8,6) NULL,
    
    -- Trade Execution Data
    TradeAction NVARCHAR(10) NULL, -- 'BUY', 'SELL', 'HOLD'
    SharesTraded DECIMAL(12,2) NULL,
    ExecutionPrice DECIMAL(10,4) NULL,
    TradeValue DECIMAL(15,2) NULL,
    AlpacaOrderId NVARCHAR(50) NULL,
    TradeStatus NVARCHAR(20) NULL,
    
    -- Metadata and Performance
    ProcessingDurationMs INT NULL,
    ErrorMessage NVARCHAR(MAX) NULL,
    
    -- Indexes for common queries
    INDEX IX_TradeExecutionLog_RunId (RunId),
    INDEX IX_TradeExecutionLog_Ticker (Ticker),
    INDEX IX_TradeExecutionLog_ExecutionTimestamp (ExecutionTimestamp),
    INDEX IX_TradeExecutionLog_RunId_Ticker (RunId, Ticker)
);

-- High-level audit log table
-- Stores summary information for each complete pipeline execution
CREATE TABLE ExecutionAuditLog (
    -- Primary identifiers
    AuditId UNIQUEIDENTIFIER PRIMARY KEY DEFAULT NEWID(),
    RunId NVARCHAR(100) NOT NULL UNIQUE,
    ExecutionTimestamp DATETIME2 DEFAULT GETUTCDATE(),
    
    -- Pipeline Status and Performance
    PipelineStatus NVARCHAR(20) NOT NULL, -- 'success', 'failed', 'partial'
    ProcessingTimeSeconds DECIMAL(8,2) NULL,
    PipelineStartTime DATETIME2 NULL,
    PipelineEndTime DATETIME2 NULL,
    
    -- Input and Processing Metrics
    InputPredictions INT NULL,
    UniqueTickers INT NULL,
    AlphaSignalsGenerated INT NULL,
    TradesExecuted INT NULL,
    ExecutionMethod NVARCHAR(50) NULL, -- 'primary', 'reduced_positions', 'conservative'
    
    -- Error and Debugging Information
    ErrorMessage NVARCHAR(MAX) NULL,
    ExecutionAttempts NVARCHAR(MAX) NULL, -- JSON string of execution attempts
    
    -- Indexes for common queries
    INDEX IX_ExecutionAuditLog_RunId (RunId),
    INDEX IX_ExecutionAuditLog_ExecutionTimestamp (ExecutionTimestamp),
    INDEX IX_ExecutionAuditLog_PipelineStatus (PipelineStatus)
);

-- Create a view for easy analysis of trade performance
CREATE VIEW TradePerformanceView AS
SELECT 
    tel.RunId,
    tel.ExecutionTimestamp,
    tel.Ticker,
    tel.PredictedReturn,
    tel.AlphaSignal,
    tel.TradeAction,
    tel.SharesTraded,
    tel.ExecutionPrice,
    tel.TradeValue,
    tel.TradeStatus,
    eal.PipelineStatus,
    eal.ProcessingTimeSeconds,
    eal.ExecutionMethod,
    -- Calculate some derived metrics
    CASE 
        WHEN tel.TradeAction IN ('BUY', 'SELL') AND tel.SharesTraded > 0 THEN 1 
        ELSE 0 
    END AS TradeExecuted,
    ABS(tel.PredictedReturn) * 100 AS PredictionStrengthBps,
    ABS(tel.AlphaSignal) * 100 AS AlphaStrengthBps
FROM TradeExecutionLog tel
LEFT JOIN ExecutionAuditLog eal ON tel.RunId = eal.RunId;

-- Create a view for daily trading summary
CREATE VIEW DailyTradingSummary AS
SELECT 
    CAST(ExecutionTimestamp AS DATE) AS TradingDate,
    COUNT(DISTINCT RunId) AS ExecutionRuns,
    COUNT(*) AS TotalRecords,
    SUM(CASE WHEN TradeAction IN ('BUY', 'SELL') AND SharesTraded > 0 THEN 1 ELSE 0 END) AS TradesExecuted,
    SUM(CASE WHEN TradeAction = 'BUY' AND SharesTraded > 0 THEN 1 ELSE 0 END) AS BuyTrades,
    SUM(CASE WHEN TradeAction = 'SELL' AND SharesTraded > 0 THEN 1 ELSE 0 END) AS SellTrades,
    SUM(ABS(TradeValue)) AS TotalTradeValue,
    AVG(CASE WHEN TradeAction IN ('BUY', 'SELL') THEN ABS(PredictedReturn) END) AS AvgPredictionStrength,
    AVG(CASE WHEN TradeAction IN ('BUY', 'SELL') THEN ABS(AlphaSignal) END) AS AvgAlphaStrength,
    COUNT(CASE WHEN ErrorMessage IS NOT NULL THEN 1 END) AS ErrorCount
FROM TradeExecutionLog
GROUP BY CAST(ExecutionTimestamp AS DATE);

-- Create stored procedure for cleanup of old logs (optional)
CREATE PROCEDURE CleanupOldTradeLogs
    @RetentionDays INT = 90
AS
BEGIN
    SET NOCOUNT ON;
    
    DECLARE @CutoffDate DATETIME2 = DATEADD(DAY, -@RetentionDays, GETUTCDATE());
    DECLARE @DeletedTradeRecords INT;
    DECLARE @DeletedAuditRecords INT;
    
    -- Delete old trade execution records
    DELETE FROM TradeExecutionLog 
    WHERE ExecutionTimestamp < @CutoffDate;
    SET @DeletedTradeRecords = @@ROWCOUNT;
    
    -- Delete old audit records
    DELETE FROM ExecutionAuditLog 
    WHERE ExecutionTimestamp < @CutoffDate;
    SET @DeletedAuditRecords = @@ROWCOUNT;
    
    -- Log cleanup results
    PRINT 'Cleanup completed:';
    PRINT 'Deleted ' + CAST(@DeletedTradeRecords AS NVARCHAR(10)) + ' trade execution records';
    PRINT 'Deleted ' + CAST(@DeletedAuditRecords AS NVARCHAR(10)) + ' audit records';
    PRINT 'Records older than ' + CAST(@RetentionDays AS NVARCHAR(10)) + ' days removed';
END;

-- Grant permissions (adjust as needed for your environment)
-- GRANT SELECT, INSERT ON TradeExecutionLog TO [YourApplicationUser];
-- GRANT SELECT, INSERT ON ExecutionAuditLog TO [YourApplicationUser];
-- GRANT SELECT ON TradePerformanceView TO [YourApplicationUser];
-- GRANT SELECT ON DailyTradingSummary TO [YourApplicationUser];

-- Sample queries for testing and analysis
/*
-- Query to check recent trade executions
SELECT TOP 10 * 
FROM TradePerformanceView 
ORDER BY ExecutionTimestamp DESC;

-- Query to get daily trading summary for last 7 days
SELECT * 
FROM DailyTradingSummary 
WHERE TradingDate >= DATEADD(DAY, -7, CAST(GETUTCDATE() AS DATE))
ORDER BY TradingDate DESC;

-- Query to analyze prediction accuracy vs trade outcomes
SELECT 
    CASE 
        WHEN PredictedReturn > 0 AND TradeAction = 'BUY' THEN 'Bullish Prediction + Buy'
        WHEN PredictedReturn < 0 AND TradeAction = 'SELL' THEN 'Bearish Prediction + Sell'
        WHEN PredictedReturn > 0 AND TradeAction = 'SELL' THEN 'Bullish Prediction + Sell'
        WHEN PredictedReturn < 0 AND TradeAction = 'BUY' THEN 'Bearish Prediction + Buy'
        ELSE 'No Trade'
    END AS PredictionTradeAlignment,
    COUNT(*) AS Count,
    AVG(ABS(PredictedReturn)) AS AvgPredictionStrength,
    AVG(ABS(AlphaSignal)) AS AvgAlphaStrength,
    SUM(ABS(TradeValue)) AS TotalTradeValue
FROM TradeExecutionLog
WHERE ExecutionTimestamp >= DATEADD(DAY, -30, GETUTCDATE())
GROUP BY 
    CASE 
        WHEN PredictedReturn > 0 AND TradeAction = 'BUY' THEN 'Bullish Prediction + Buy'
        WHEN PredictedReturn < 0 AND TradeAction = 'SELL' THEN 'Bearish Prediction + Sell'
        WHEN PredictedReturn > 0 AND TradeAction = 'SELL' THEN 'Bullish Prediction + Sell'
        WHEN PredictedReturn < 0 AND TradeAction = 'BUY' THEN 'Bearish Prediction + Buy'
        ELSE 'No Trade'
    END
ORDER BY Count DESC;

-- Query to check for errors and issues
SELECT 
    RunId,
    ExecutionTimestamp,
    COUNT(*) AS RecordCount,
    COUNT(CASE WHEN ErrorMessage IS NOT NULL THEN 1 END) AS ErrorCount,
    STRING_AGG(DISTINCT ErrorMessage, '; ') AS ErrorMessages
FROM TradeExecutionLog
WHERE ExecutionTimestamp >= DATEADD(DAY, -7, GETUTCDATE())
GROUP BY RunId, ExecutionTimestamp
HAVING COUNT(CASE WHEN ErrorMessage IS NOT NULL THEN 1 END) > 0
ORDER BY ExecutionTimestamp DESC;
*/