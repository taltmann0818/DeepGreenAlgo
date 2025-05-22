import datetime
import logging
import os
import sys
import azure.functions as func
import pandas as pd
import numpy as np
from alpaca.trading.client import TradingClient
from dateutil import parser

from Components.Fundamentals import FundementalData
from Components.AgentManager import AgentManager
from Components.TickerData import TickerData
from Components.ModelInference import onnx_predict
from Agents.portfolio_manager import PortfolioManagerAgent

def main(mytimer: func.TimerRequest) -> None:
    if mytimer.past_due:
        logging.info('The timer is past due!')

    def is_same_day(iso1: str, iso2: str) -> bool:
        dt1 = parser.isoparse(iso1).date()
        dt2 = parser.isoparse(iso2).date()
        return dt1 != dt2

    utc_timestamp = datetime.datetime.utcnow().replace(
        tzinfo=datetime.timezone.utc).isoformat()

    logging.info('Python timer trigger function ran at %s', utc_timestamp)

    alpaca_client = TradingClient(os.environ['ALPACA_API_KEY'], os.environ['ALPACA_API_SECRET'], paper=True)
    markets_open_timestamp = pd.DataFrame(alpaca_client.get_clock())[1][2].replace(
        tzinfo=datetime.timezone.utc).isoformat()

    if is_same_day(markets_open_timestamp, utc_timestamp):
        logging.error('The markets are not open today! It is probably a holiday.')
        raise ValueError

    try:
        # Step 1: Pull a list of tickers and their financial statements data
        logging.info("Step 1: Pulling financial statement data...")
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
        top_scored_tickers = summary_df.sort_values('Score', ascending=False).head(10).index.tolist()

        # Get current positions before making price predictions
        logging.info("Getting current positions...")
        # Initialize PortfolioManagerAgent with Alpaca API credentials
        portfolio_manager = PortfolioManagerAgent(
            risk_fraction=0.05,  # Risk 5% of capital per trade
            sharpe_target=1.0,
            reserve_fraction=0.05,  # Keep 5% of capital in reserve
            paper=True  # Use paper trading
        )
        current_positions = portfolio_manager.get_current_positions()
        current_position_tickers = list(current_positions.keys())

        # Combine top scored tickers with current position tickers
        top_tickers = list(set(top_scored_tickers + current_position_tickers))
        logging.info(f"Top tickers selected (including current positions): {top_tickers}")

        # Step 3: Pull stock price data for top 10 tickers
        logging.info("Step 3: Pulling stock price data...")

        # Initialize TickerData with top tickers and indicators
        indicators = ['ema_20', 'ema_50', 'ema_100', 'stoch_rsi14', 'macd', 'State', 'Close']
        ticker_data = TickerData(tickers=top_tickers, indicator_list=indicators, years=1)

        # Fetch and process stock data
        processed_data, raw_stock_data = ticker_data.process_all()
        processed_data = processed_data[['Ticker', 'ema_20', 'ema_50', 'ema_100', 'stoch_rsi14', 'macd', 'State', 'Close']]

        # Step 4: Generate predictions using the model
        logging.info("Step 4: Generating predictions...")

        # Generate predictions for each ticker
        predictions = []
        for ticker in top_tickers:
            prediction = onnx_predict(
                model_path="Models/Tempus_v2.onnx",
                input_df=processed_data[processed_data['Ticker']==ticker].copy(),
                window_size=20,
            )
            predictions.append(prediction)
        predictions = pd.concat(predictions, ignore_index=True)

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

        # Get account information
        account_info = portfolio_manager.get_account_info()
        available_cash = account_info['buying_power']
        logging.info(f"Available cash: ${available_cash}")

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
