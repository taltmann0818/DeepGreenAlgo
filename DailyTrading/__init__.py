import datetime
import logging
import os
import sys

# Import path_fix module to fix sys.path before importing torch
try:
    from . import path_fix
    path_fix.fix_path()
except Exception as e:
    logging.warning(f"Failed to fix path: {str(e)}")
    # Add fallback path fixing logic
    for path in ['/home/site/wwwroot/.python_packages/lib/site-packages', 
                '/usr/local/lib/python3.11/site-packages']:
        if path not in sys.path and os.path.exists(path):
            sys.path.insert(0, path)
            logging.info(f"Added {path} to sys.path")

# Now try to import torch and other dependencies
try:
    import torch
    logging.info(f"Successfully imported torch {torch.__version__}")
except ImportError as e:
    logging.error(f"Failed to import torch: {str(e)}")
    raise

import pandas as pd
import numpy as np

import azure.functions as func

from Components.Fundamentals import FundementalData
from Components.AgentManager import AgentManager
from Components.TickerData import TickerData
from Components.TrainModel import torchscript_predict
from Agents.portfolio_manager import PortfolioManagerAgent

def main(mytimer: func.TimerRequest) -> None:
    utc_timestamp = datetime.datetime.utcnow().replace(
        tzinfo=datetime.timezone.utc).isoformat()

    if mytimer.past_due:
        logging.info('The timer is past due!')

    logging.info('Python timer trigger function ran at %s', utc_timestamp)

    try:
        # Step 1: Pull list of tickers and their financial statements data
        logging.info("Step 1: Pulling financial data...")
        # Define a list of tickers to analyze (or use a predefined list from a database/file)
        # For demonstration, using a small list of tech stocks
        tickers = ["AAPL", "MSFT", "GOOGL", "AMZN", "META", "NVDA", "TSLA", "AMD", "INTC", "CSCO", 
                  "IBM", "ORCL", "CRM", "ADBE", "PYPL", "NFLX", "AVGO", "TXN", "QCOM", "INTU"]

        # Initialize FundementalData with the list of tickers
        fundamental_data = FundementalData(tickers=tickers, years=5)

        # Fetch financial data
        financial_data = fundamental_data.fetch()

        # Step 2: Analyze data with agents and select the top 10 tickers
        logging.info("Step 2: Analyzing data with agents...")
        # Initialize AgentManager with the financial data
        agent_manager = AgentManager(metrics=financial_data)

        # Run agent analysis
        _, summary_df = agent_manager.agent_analysis()

        # Sort by score and select the top 10 tickers
        top_tickers = summary_df.sort_values('Score', ascending=False).head(10).index.tolist()
        logging.info(f"Top 10 tickers selected: {top_tickers}")

        # Step 3: Pull stock price data for top 10 tickers
        logging.info("Step 3: Pulling stock price data...")
        # Define indicators to use
        indicators = ["ema_20", "ema_50", "ema_100", "ema_200", "macd", "stoch_rsi14", 
                     "b_percent", "z_score", "adx", "williams_r", "atr", 
                     "bullish_engulfing", "bearish_engulfing", "price_momentum", "volume_momentum"]

        # Initialize TickerData with top tickers and indicators
        ticker_data = TickerData(tickers=top_tickers, indicator_list=indicators, years=1)

        # Fetch and process stock data
        processed_data, raw_stock_data = ticker_data.process_all()

        # Step 4: Generate predictions using the model
        logging.info("Step 4: Generating predictions...")
        # Set device for model inference
        device = torch.device("cuda" if torch.cuda.is_available() else "cpu")

        # Path to the model file
        model_path = "Models/stock_prediction_model.pt"

        # Window size for the model
        window_size = 20

        # Generate predictions
        predictions = torchscript_predict(
            model_path=model_path,
            input_df=processed_data,
            device=device,
            window_size=window_size,
            prediction_mode=True
        )

        # Step 5: Generate signals based on predictions
        logging.info("Step 5: Generating signals...")
        # Get the latest prices for each ticker
        latest_prices = {}
        for ticker in top_tickers:
            ticker_data = raw_stock_data[raw_stock_data['Ticker'] == ticker]
            if not ticker_data.empty:
                latest_prices[ticker] = ticker_data['close'].iloc[-1]

        # Generate signals based on predictions
        signals = {}
        for ticker in top_tickers:
            ticker_preds = predictions[predictions['Ticker'] == ticker]
            if not ticker_preds.empty:
                latest_pred = ticker_preds['Predicted'].iloc[-1]
                latest_price = latest_prices.get(ticker, 0)

                # Calculate percentage change
                if latest_price > 0:
                    pct_change = (latest_pred - latest_price) / latest_price

                    # Generate signal based on percentage change
                    if pct_change > 0.0219:  # 2% increase threshold
                        signals[ticker] = 'BUY'
                    elif pct_change < -0.0771:  # 8% decrease threshold
                        signals[ticker] = 'SELL'
                    else:
                        signals[ticker] = 'HOLD'
                else:
                    signals[ticker] = 'HOLD'
            else:
                signals[ticker] = 'HOLD'

        logging.info(f"Generated signals: {signals}")

        # Step 6: Calculate position sizes using Alpaca account data
        logging.info("Step 6: Calculating position sizes...")
        # Initialize PortfolioManagerAgent with Alpaca API credentials
        portfolio_manager = PortfolioManagerAgent(
            # API keys will be read from environment variables
            risk_fraction=0.05,  # Risk 5% of capital per trade
            sharpe_target=1.0,
            reserve_fraction=0.05,  # Keep 5% of capital in reserve
            paper=True  # Use paper trading
        )

        # Get account information
        account_info = portfolio_manager.get_account_info()
        available_cash = account_info['buying_power']

        logging.info(f"Available cash: ${available_cash}")

        # Get current positions
        current_positions = portfolio_manager.get_current_positions()

        # Prepare inputs for position sizing
        var_map = {ticker: 0.02 for ticker in top_tickers}  # Simplified VaR estimate
        price_map = latest_prices
        sharpe_map = {ticker: 1.0 for ticker in top_tickers}  # Simplified Sharpe estimate

        # Calculate trade sizes
        trade_sizes = portfolio_manager.compute_trade_sizes(
            signals=signals,
            var_map=var_map,
            price_map=price_map,
            sharpe_map=sharpe_map,
            holdings_map=current_positions,
            available_cash=available_cash
        )

        logging.info(f"Calculated trade sizes: {trade_sizes}")

        # Step 7: Execute trades
        logging.info("Step 7: Executing trades...")
        execution_results = portfolio_manager.execute_trades(trade_sizes, price_map)

        logging.info(f"Trade execution results: {execution_results}")

        logging.info("Daily trading function completed successfully")

    except Exception as e:
        logging.error(f"Error in daily trading function: {str(e)}")
        raise
