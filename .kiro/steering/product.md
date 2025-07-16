# DeepGreenAlgo Product Overview

DeepGreenAlgo is an automated trading system built as an Azure Function app that executes daily trading operations using financial data analysis, machine learning predictions, and automated trading.

## Core Functionality

The system runs daily at 5:00 AM (EST) and performs:

1. **Data Collection**: Pulls financial data for a list of tickers using Polygon API
2. **Analysis**: Analyzes data with various agent models to select top 10 tickers
3. **Prediction**: Generates predictions using pre-trained machine learning models (TFT/HMM)
4. **Signal Generation**: Creates trading signals based on predictions and alpha pipeline
5. **Portfolio Management**: Calculates position sizes and executes trades via Alpaca Paper trading API

## Key Components

- **Financial Data Pipeline**: Modular data fetching with technical indicators, sector analysis, news sentiment, and market regime detection
- **Alpha Generation**: Sophisticated alpha vector pipeline with factor neutralization and risk scaling
- **Portfolio Optimization**: Quadratic programming-based portfolio manager with risk controls
- **Machine Learning**: Hidden Markov Models for market regime detection and TFT models for predictions

## APIs & Data Sources

- **Polygon.io**: Primary source for OHLCV data, news, and fundamentals
- **Alpaca**: Paper trading execution and account management
- **Azure Storage**: Data persistence and model storage
- **Azure ML**: Model training and deployment infrastructure