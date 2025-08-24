# DeepGreenAlgo Product Overview

DeepGreenAlgo is an automated trading system built as an Azure Function app that executes event-driven trading operations using machine learning predictions, financial data analysis, and automated trading.

## Core Functionality

The system operates through two main functions:

### Daily ML Execution (Timer-Triggered)
Runs daily at 1:00 AM EST and performs:
1. **Data Collection**: Pulls financial data for selected tickers using Polygon API
2. **Feature Engineering**: Processes data through specialized modules (technical, fundamental, news)
3. **ML Model Execution**: Runs TFT (Temporal Fusion Transformer) models via Azure ML batch endpoints
4. **Prediction Storage**: Stores predictions in Azure Blob Storage for processing

### Event-Driven Trading (EventGrid-Triggered)
Automatically triggered when ML batch jobs complete:
1. **Prediction Processing**: Downloads and validates ML predictions from blob storage
2. **Alpha Generation**: Processes predictions through sophisticated alpha pipeline with factor neutralization
3. **Portfolio Optimization**: Uses Black-Litterman model with constrained mean-variance optimization for risk-adjusted position sizing
4. **Trade Execution**: Executes trades via robin-stocks API with comprehensive error handling and fallbacks
5. **Audit Logging**: Logs complete trade execution data to Azure SQL Database
6. **Cleanup**: Removes temporary files to optimize storage costs

## Key Components

- **Event-Driven Architecture**: EventGrid integration for real-time ML prediction processing
- **Financial Data Pipeline**: Modular data fetching with technical indicators, sector analysis, news sentiment, analyst updates, insider transactions, macroeconomic data, and market regime detection
- **Alpha Generation**: Sophisticated alpha vector pipeline with factor neutralization and risk scaling
- **Portfolio Optimization**: Black-Litterman + constrained MVO portfolio manager featuring:
  - Transaction cost modeling with market impact
  - Turnover penalties and L1 regularization
  - Sector and position size constraints
  - Risk budgeting and factor exposure limits
  - Market-cap weighted equilibrium priors
  - Configurable view confidence and risk aversion parameters
- **Machine Learning**: Hidden Markov Models for market regime detection and TFT models for predictions
- **Comprehensive Monitoring**: Structured logging, business metrics tracking, and automated alerting
- **Robust Error Handling**: Multi-level fallback strategies and comprehensive error categorization
- **Audit Trail**: Complete trade execution logging with prediction, alpha, and portfolio data
- **Data Caching Optimization**: (In Development) Intelligent caching layer to reduce API calls and improve performance

## APIs & Data Sources

- **Polygon.io**: Primary source for OHLCV data, news, and fundamentals
- **robin-stocks**: Live trading execution with account management
- **Azure Blob Storage**: ML prediction file storage and temporary data management
- **Azure SQL Database**: Comprehensive trade execution and audit logging
- **Azure ML**: Batch endpoint execution for TFT model predictions
- **Azure EventGrid**: Event-driven triggers for ML completion processing