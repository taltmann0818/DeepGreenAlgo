from datetime import datetime, timedelta
from zoneinfo import ZoneInfo
import logging
import os
import azure.functions as func
import pandas as pd
import numpy as np
from alpaca.trading.client import TradingClient
from dateutil import parser
import random

from Components.Fundamentals import FundementalData
from Components.AgentManager import AgentManager
from Components.TickerData import TickerData
from Components.ModelInference import onnx_predict
from Components.azureSQL import fetch_sql_data
from Agents.portfolio_manager import PortfolioManagerAgent

def main(mytimer: func.TimerRequest) -> None:
    if mytimer.past_due:
        logging.info('The timer is past due!')

    import pandas as pd

    def is_within_24_hours(iso1: str, iso2: str) -> bool:
        dt1 = parser.isoparse(iso1)
        dt2 = parser.isoparse(iso2)
        return abs(dt1 - dt2) <= timedelta(hours=24)

    esd_now = datetime.now(tz=ZoneInfo("America/New_York")).isoformat()

    alpaca_client = TradingClient(os.environ['ALPACA_API_KEY'], os.environ['ALPACA_API_SECRET'], paper=True)
    raw_clock = pd.DataFrame(alpaca_client.get_clock())
    utc_open = raw_clock[1][2].replace(tzinfo=ZoneInfo("UTC"))
    est_open = utc_open.astimezone(ZoneInfo("America/New_York")).isoformat()

    if not is_within_24_hours(esd_now, est_open):
        print(
            'The markets haven’t opened in the last 24 hours; '
            'it’s probably a holiday. Aborting!'
        )
    else:
        print("Market open timestamp :", est_open)
        print("Current EST           :", esd_now)

    try:

        _INDEX_CONFIG = {
            'NASDAQ': ('https://en.wikipedia.org/wiki/Nasdaq-100', 4, 1),
            'S&P500': ('https://en.wikipedia.org/wiki/List_of_S%26P_500_companies', 0, 0),
            'RUSSELL1000': ('https://en.wikipedia.org/wiki/Russell_1000_Index', 3, 1),
            'DOWJONES': ('https://en.wikipedia.org/wiki/Dow_Jones_Industrial_Average', 2, 2),
        }

        def get_index_tickers(indices, sample_size=10):
            all_tickers = []
            for idx in indices:
                cfg = _INDEX_CONFIG.get(idx)
                if not cfg:
                    continue
                url, table_i, col_i = cfg
                try:
                    df = pd.read_html(url)[table_i]
                    tickers = df.iloc[:, col_i].dropna().astype(str).tolist()
                except Exception as e:
                    logging.warning(f"Warning: could not fetch {idx} → {e}")
                    continue
                all_tickers.extend(tickers)
            all_tickers = list(dict.fromkeys(all_tickers))
            if sample_size >= len(all_tickers):
                raise ValueError(
                    f"Sample size ({sample_size}), cannot be greater than length of list ({len(all_tickers)}) !"
                )
            else:
                sampled_tickers = random.sample(list(all_tickers), sample_size)

            return sampled_tickers

        tickers = get_index_tickers(['NASDAQ', 'S&P500', 'RUSSELL1000', 'DOWJONES'], int(os.environ['STOCK_SAMPLE_SIZE']))

        # Initialize FundementalData and fetch financial data with the list of tickers
        fundamental_data = FundementalData(tickers=tickers, years=5).fetch()

        # Step 2: Analyze data with agents and select the top 10 tickers
        logging.info("Step 2: Analyzing data with agents...")
        # Initialize AgentManager and run agent analysis with the financial data
        _, summary_df = AgentManager(metrics=fundamental_data).agent_analysis()

        # Sort by score and select the top 10 tickers
        top_scored_tickers = summary_df.sort_values('Score', ascending=False).head(10).index.tolist()

        # Get current positions before making price predictions
        logging.info("Getting current positions...")
        # Initialize PortfolioManagerAgent with Alpaca API credentials
        portfolio_manager = PortfolioManagerAgent(
            reserve_fraction=0.05,  # Keep 5% of capital in reserve
            paper=True  # Use paper trading
        )
        current_positions = portfolio_manager.get_current_positions()
        current_position_tickers = list(current_positions.keys())

        # Combine top scored tickers with current position tickers
        selected_tickers = list(set(top_scored_tickers + current_position_tickers))
        logging.info(f"Top tickers selected (including current positions): {selected_tickers}")

        # Step 3: Pull stock price data for the list of tickers
        logging.info("Step 3: Pulling stock price data...")

        # Initialize TickerData with top tickers and indicators
        indicators = ['ema_20', 'ema_50', 'ema_100', 'stoch_rsi14', 'macd', 'State', 'Close']
        ticker_data = TickerData(tickers=selected_tickers, indicator_list=indicators, years=1)

        # Fetch and process stock data
        processed_data, raw_stock_data = ticker_data.process_all()
        processed_data = processed_data[['Ticker', 'ema_20', 'ema_50', 'ema_100', 'stoch_rsi14', 'macd', 'State', 'Close']]

        # Step 4: Generate predictions using the model
        logging.info("Step 4: Generating predictions...")

        # Generate predictions for each ticker
        predictions = []
        for ticker in selected_tickers:
            prediction = onnx_predict(
                model_path="Models/Tempus_v2.onnx",
                input_df=processed_data[processed_data['Ticker']==ticker].copy(),
                window_size=20,
            )
            predictions.append(prediction)
        predictions = pd.concat(predictions, ignore_index=True)

        # Step 5: Generate signals based on predictions
        logging.info("Step 5: Reblancing porfolio and Executing trades...")
        latest_prices = {}
        for ticker in selected_tickers:
            ticker_data = raw_stock_data[raw_stock_data['Ticker'] == ticker]
            if not ticker_data.empty:
                latest_prices[ticker] = ticker_data['close'].iloc[-1]

        # Prepare inputs for position sizing
        backtesting_df = fetch_sql_data('backtesting')
        alpha_series = backtesting_df.set_index('ticker')['Alpha']
        var_series = backtesting_df.set_index('ticker')['dVaR']
        alpha_map = alpha_series.reindex(selected_tickers).fillna(0.5).to_dict()
        var_map = var_series.reindex(selected_tickers).fillna(0.01).to_dict()
        price_history = portfolio_manager.format_price_history(raw_stock_data, date_col='date', ticker_col='Ticker',
                                                               price_col='close')
        cov_matrix = portfolio_manager.compute_covariance_matrix(price_history)

        execution_results = portfolio_manager.rebalance(
            predictions=predictions,
            price_map=latest_prices,
            cov_matrix=cov_matrix,
            alpha_map=alpha_map,
            var_map=var_map
        )

        logging.info(f"Trade execution results: {execution_results}")
        logging.info("Daily trading function completed successfully")

    except Exception as e:
        logging.error(f"Error in daily trading function: {str(e)}")
        raise
