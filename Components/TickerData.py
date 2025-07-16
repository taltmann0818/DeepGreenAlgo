"""
Refactored TickerData class that uses modular components.
This is the main orchestration class that brings together all the separated modules.
"""
from datetime import datetime, timedelta
import os
import numpy as np
import pandas as pd
from polygon import RESTClient
from Components.polygon_client_patch import patch_polygon_client
patch_polygon_client(max_pool_size=50)

from Components.DataModules.data_fetcher import DataFetcher
from Components.DataModules.technical_indicators import TechnicalIndicators
from Components.DataModules.sector_analysis import SectorAnalysis
from Components.DataModules.calendar_earnings import CalendarEarnings
from Components.DataModules.market_news import MarketNews
from Components.MarketRegimes import RegimeDetector

from pathlib import Path
def _find_model(pickle_name: str) -> Path:
    project_root = Path(__file__).resolve().parents[2]   # ../..
    for path in project_root.rglob(pickle_name):
        return path
    raise FileNotFoundError(f"{pickle_name} not found anywhere under {project_root}")
    
class TickerData:
    """
    Refactored TickerData class with modular architecture.

    This class orchestrates data fetching, preprocessing, and indicator calculation
    using separate modules for different responsibilities.
    """

    def __init__(self, indicator_list, days=1, prediction_window=3, **kwargs):
        """
        Initialize the TickerData with a ticker symbol and configuration.

        Parameters:
        -----------
        indicator_list : list
            List of technical indicators to calculate
        years : int, default=1
            Number of years of historical data to fetch
        prediction_window : int, default=5
            Window size for prediction
        **kwargs : dict
            Additional keyword arguments:
            - start_date : str, optional
                Start date for data fetching (format: 'YYYY-MM-DD')
            - end_date : str, optional
                End date for data fetching (format: 'YYYY-MM-DD')
            - prediction_mode : bool, default=False
                Whether to run in prediction mode
            - max_workers : int, default=None
                Maximum number of worker threads for parallel processing
        """
        # Configuration
        if indicator_list is not None:
            self.indicator_list = set(indicator_list)
        self.prediction_window = -abs(prediction_window)
        self.days = days

        self.start_date = kwargs.get('start_date',None)
        self.end_date = kwargs.get('end_date', None)
        self.prediction_mode = kwargs.get('prediction_mode', False)
        self.max_workers = kwargs.get('max_workers', None)
        self.sample_size = kwargs.get('sample_size', None)

        # Initialize data fetcher
        api_key = os.environ['POLYGON_API_KEY']
        self.client = RESTClient(api_key, num_pools=50)
        self.data_fetcher = DataFetcher(
            client=self.client,
            start_date=self.start_date,
            end_date=self.end_date,
            days=days,
            sample_size=self.sample_size,
        )

        # Data storage
        self.dataset_ex_df = None
        self.final_df = None

    def fetch_stock_data(self, workers=20):
        """
        Fetch stock data for the configured tickers.

        Parameters:
        -----------
        workers : int, default=20
            Number of worker threads for parallel processing

        Returns:
        --------
        pd.DataFrame
            Combined DataFrame with all ticker data
        """
        if self.max_workers:
            workers = max(workers, self.max_workers)
            
        return self.data_fetcher.fetch_stock_data(workers)

    def preprocess_data(self):
        """Preprocess the fetched data"""
        self.dataset_ex_df = self.fetch_stock_data()
        print("Finished fetching OHLCV data")

        if self.dataset_ex_df.empty:
            raise ValueError("No data available for processing")

        # Ensure proper column names
        column_mapping = {
            'open': 'Open', 'high': 'High', 'low': 'Low', 
            'close': 'Close', 'volume': 'Volume', 'ticker': 'Ticker'
        }
        self.dataset_ex_df = self.dataset_ex_df.rename(columns=column_mapping)

        self.stock_data = self.dataset_ex_df.copy()

        # Add shifted prices for prediction if not in prediction mode
        if not self.prediction_mode:
            grouped = self.dataset_ex_df.groupby('Ticker')
            self.dataset_ex_df['shifted_prices'] = grouped['Close'].shift(self.prediction_window)

        return self.dataset_ex_df

    def add_features(self, df=None):
        """Add all requested features to the dataset"""
        if self.dataset_ex_df is None and df is None:
            raise ValueError("Data must be preprocessed before adding features")

        # Ensure proper datetime index
        if df is None:
            df = self.dataset_ex_df.copy()

        # Check if we already have a datetime index or need to create one
        if not isinstance(df.index, pd.DatetimeIndex):
            if 'date' in df.columns:
                df["date"] = pd.to_datetime(df["date"])
                # Create a multi-index with Ticker and date to avoid duplicate labels
                df = df.set_index(["Ticker", "date"]).sort_index()
            else:
                # If no date column, assume index is already the date
                df.index = pd.to_datetime(df.index)
                df.index = df.index.tz_localize(None)
        else:
            # If we already have a DatetimeIndex, ensure it's timezone-naive
            if df.index.tz is not None:
                df.index = df.index.tz_localize(None)

        # Group by ticker for indicator calculations
        grouped = df.groupby('Ticker')

        # Add basic technical indicators
        df = TechnicalIndicators.add_technical_indicators(df=df,grouped=grouped,indicator_list=self.indicator_list,nasdaq_data=None)
        print("Finished adding technical indicators")

        # Add cross-asset indicators
        #df = self._add_cross_asset_indicators(df)

        # Add sector indicators
        self.data_fetcher.client.client.clear()
        df = SectorAnalysis.add_sector_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding sector indicators")

        # Add news indicators
        self.data_fetcher.client.client.clear()
        df = MarketNews.add_news_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding news indicators")

        # Add calendar and earnings indicators
        df = CalendarEarnings.add_calendar_earnings_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding calendar indicators")

        # Add Hidden Markov Model market regimes
        if 'hmm_state' in self.indicator_list:
            hmm = _find_model("hmm_v2.pkl")
            _, df['hmm_state']  = RegimeDetector.load(hmm).predict(df, ma=5)

        self.dataset_ex_df = df
        return df

    def _add_cross_asset_indicators(self, df):
        """Add cross-asset indicators like SPY, VIX, sector ETFs"""
        cross_asset_indicators = ['spy_ret_1', 'spy_ret_3', 'sector_etf_ret_1', 'vix_delta_1', 'yc_2y10y_delta']
        needed_cross_asset = [ind for ind in cross_asset_indicators if ind in self.indicator_list]

        if needed_cross_asset:
            # SPY returns
            if 'spy_ret_1' in self.indicator_list or 'spy_ret_3' in self.indicator_list:
                spy_data = self.data_fetcher.get_spy_data()
                if spy_data is not None:
                    spy_returns = TechnicalIndicators.calculate_returns(spy_data['close'], [1, 3])
                    if 'spy_ret_1' in self.indicator_list:
                        spy_ret_1 = spy_returns['ret_1'].rename('spy_ret_1')
                        df = df.merge(spy_ret_1.to_frame(), left_index=True, right_index=True, how='left')
                    if 'spy_ret_3' in self.indicator_list:
                        spy_ret_3 = spy_returns['ret_3'].rename('spy_ret_3')
                        df = df.merge(spy_ret_3.to_frame(), left_index=True, right_index=True, how='left')
                else:
                    # Create placeholder columns if SPY data fetch fails
                    if 'spy_ret_1' in self.indicator_list:
                        df['spy_ret_1'] = np.nan
                    if 'spy_ret_3' in self.indicator_list:
                        df['spy_ret_3'] = np.nan

            # Sector ETF returns (using XLK as representative)
            if 'sector_etf_ret_1' in self.indicator_list:
                sector_data = self.data_fetcher.get_sector_etf_data(['XLK'])
                if 'XLK' in sector_data:
                    xlk_ret_1 = sector_data['XLK']['close'].pct_change().rename('sector_etf_ret_1')
                    df = df.merge(xlk_ret_1.to_frame(), left_index=True, right_index=True, how='left')
                else:
                    df['sector_etf_ret_1'] = np.nan

            # VIX delta
            if 'vix_delta_1' in self.indicator_list:
                vix_data = self.data_fetcher.get_vix_data()
                if vix_data is not None:
                    vix_delta_1 = vix_data['close'].diff().rename('vix_delta_1')
                    df = df.merge(vix_delta_1.to_frame(), left_index=True, right_index=True, how='left')
                else:
                    df['vix_delta_1'] = np.nan

            # Yield curve (2y-10y) - placeholder implementation
            if 'yc_2y10y_delta' in self.indicator_list:
                df['yc_2y10y_delta'] = 0.0  # Placeholder

        return df

    def merge_data(self, df=None):
        """Merge and finalize the data based on prediction mode"""
        if self.dataset_ex_df is None and df is None:
            raise ValueError("No data available for merging")
            
        if df is None:
            df = self.dataset_ex_df.copy()

        cols = ['Ticker']
        if self.prediction_mode:
            cols += list(self.indicator_list)
        else:
            cols += ['shifted_prices'] + list(self.indicator_list)

        # Filter columns that actually exist in the dataframe
        available_cols = [col for col in cols if col in df.columns]

        self.final_df = df[available_cols].replace(
            [float('inf'), float('-inf')], float('nan')
        ).dropna()

        return self.final_df

    def process_all(self):
        """
        Main method to process all data and indicators.

        Returns:
        --------
        pd.DataFrame
            Final processed DataFrame with all indicators
        """
        self.preprocess_data()
        self.add_features()
        return self.merge_data()

    def get_data_summary(self):
        """Get a summary of the processed data"""
        if self.final_df is None:
            return "No data processed yet. Call process_all() first."

        summary = {
            'shape': self.final_df.shape,
            'tickers': self.final_df['Ticker'].unique().tolist() if 'Ticker' in self.final_df.columns else [],
            'date_range': (self.final_df.index.min(), self.final_df.index.max()),
            'indicators': [col for col in self.final_df.columns if col not in ['Ticker', 'shifted_prices']],
            'missing_values': self.final_df.isnull().sum().sum()
        }

        return summary

    def get_ohlc_for_ticker(self, ticker, multiplier=1, timespan="day", limit=50000):
        """
        Fetch daily OHLC bars for `ticker` in one paginated call and
        align to full_dates, filling zeros on missing days.
        """
        if not self.start_date:
            self.start_date = (datetime.now() - timedelta(days=self.days)).strftime("%Y-%m-%d")

        if not self.end_date:
            self.end_date = datetime.now().strftime("%Y-%m-%d")
        
        aggs_iter = self.client.list_aggs(
            ticker=ticker,
            multiplier=multiplier,
            timespan=timespan,
            from_=self.start_date,
            to=self.end_date,
            limit=limit
        )  # returns an iterator over all pages :contentReference[oaicite:4]{index=4}

        aggs = pd.DataFrame(aggs_iter)
        if aggs.empty:
            # No data: return zero-filled template
            df_empty = pd.DataFrame(0, columns=["open", "high", "low", "close", "volume"])
            df_empty.index.name = "date"
            df_empty["ticker"] = ticker
            return df_empty

        # Convert timestamp → NY date
        dt_utc = pd.to_datetime(aggs['timestamp'], unit="ms", utc=True) \
            .dt.tz_convert('America/New_York')  # convert TZ :contentReference[oaicite:5]{index=5}
        aggs['date'] = dt_utc.dt.normalize()  # strip time → midnight
        aggs['Ticker'] = ticker

        daily = (
            aggs
            .loc[:, ["Ticker", "date", "open", "high", "low", "close", "volume"]]
            .set_index("date")
            .sort_index()
        )

        # 8) Reindex to full_dates, filling missing days with zeros
        daily.index.name = "date"
        daily["Ticker"] = ticker
        daily = daily.rename(columns={'ticker': 'Ticker','open':'Open','high':'High','low':'Low','close':'Close','volume':'Volume'})

        return daily

        df = pd.DataFrame(rows, columns=["Ticker", "date", "sentiment"])
        # 3) Pivot daily counts
        daily = (
            df.groupby(["Ticker", "date", "sentiment"])
            .size()
            .unstack(fill_value=0)
            .reset_index()
        )

        for col in ['bearish', 'bullish', 'hold', 'mixed']:
            if col not in daily.columns:
                daily[col] = 0

        daily['date'] = pd.to_datetime(daily['date']).dt.tz_localize('America/New_York')

        return daily.set_index(["date"])

    def get_ohlc_for_ticker(self, ticker, multiplier=1, timespan="day", limit=50000):
        """
        Fetch daily OHLC bars for `ticker` in one paginated call and
        align to full_dates, filling zeros on missing days.
        """
        aggs_iter = self.client.list_aggs(
            ticker=ticker,
            multiplier=multiplier,
            timespan=timespan,
            from_=self.start_date,
            to=self.end_date,
            limit=limit
        )  # returns an iterator over all pages :contentReference[oaicite:4]{index=4}

        aggs = pd.DataFrame(aggs_iter)
        if aggs.empty:
            # No data: return zero-filled template
            df_empty = pd.DataFrame(0, columns=["open", "high", "low", "close", "volume"])
            df_empty.index.name = "date"
            df_empty["ticker"] = ticker
            return df_empty

        # Convert timestamp → NY date
        dt_utc = pd.to_datetime(aggs['timestamp'], unit="ms", utc=True) \
            .dt.tz_convert('America/New_York')  # convert TZ :contentReference[oaicite:5]{index=5}
        aggs['date'] = dt_utc.dt.normalize()  # strip time → midnight
        aggs['Ticker'] = ticker

        daily = (
            aggs
            .loc[:, ["Ticker", "date", "open", "high", "low", "close", "volume"]]
            .set_index("date")
            .sort_index()
        )

        # 8) Reindex to full_dates, filling missing days with zeros
        daily.index.name = "date"
        daily["Ticker"] = ticker

        return daily[["Ticker", "open", "high", "low", "close", "volume"]]

    def get_index_vol(self, period=14, multiplier=1, timespan="day", limit=50000):
        aggs_iter = self.client.list_aggs(
            ticker='I:NDX',
            multiplier=multiplier,
            timespan=timespan,
            from_=self.start_date,
            to=self.end_date,
            limit=limit
        )  # returns an iterator over all pages :contentReference[oaicite:4]{index=4}
        aggs = pd.DataFrame(aggs_iter)
        dt_utc = pd.to_datetime(aggs['timestamp'], unit="ms", utc=True) \
            .dt.tz_convert('America/New_York')  # convert TZ :contentReference[oaicite:5]{index=5}
        aggs['date'] = dt_utc.dt.normalize()
        aggs.set_index("date")

        return self.stochastic_rsi(aggs['close'], rsi_period=period, stoch_period=period)

    def fetch_stock_data(self, workers=20):
        """
        Fetch stock data using the DataFetcher.
        This method ensures proper date calculation and ticker handling.
        """
        # Calculate dates if they weren't provided
        if not self.start_date:
            from datetime import datetime, timedelta
            self.start_date = (datetime.now() - timedelta(days=self.days)).strftime("%Y-%m-%d")
        
        if not self.end_date:
            from datetime import datetime
            self.end_date = datetime.now().strftime("%Y-%m-%d")
        
        # Update DataFetcher with calculated dates
        self.data_fetcher.start_date = self.start_date
        self.data_fetcher.end_date = self.end_date
        
        # Use DataFetcher to get stock data (it handles tickers internally)
        self.stock_data = self.data_fetcher.fetch_stock_data(tickers=[], workers=workers)
        
        # Handle news data if requested
        if 'positive' in self.indicator_list:
            import pandas as pd
            full_dates = pd.date_range(start=self.start_date, end=self.end_date, freq="D", tz="America/New_York")
            tickers = self.stock_data['Ticker'].unique() if not self.stock_data.empty else []
            
            from concurrent.futures import ThreadPoolExecutor
            with ThreadPoolExecutor(max_workers=workers) as ex:
                news_dfs = ex.map(lambda t: self.data_fetcher.get_news_for_ticker(t, self.start_date, self.end_date, full_dates), tickers)
            news_results = [df for df in news_dfs if df is not None and not df.empty]
            self.news_data = pd.concat(news_results, axis=0) if news_results else None
        else:
            self.news_data = None

        return self.stock_data, self.news_data

    def get_fundamentals(self):
        pass

    # ——— Preprocessing (unchanged) ———
    def preprocess_data(self):
        self.dataset_ex_df = (
            self.stock_data
            .rename(columns={"open":"Open","high":"High","low":"Low","close":"Close","volume":"Volume"})
        )
        # Merge in MarketRegimes
        if 'State' in self.indicator_list:
            _, self.dataset_ex_df['State']  = RegimeDetector.load("Models/hmm_v2.pkl").predict(self.dataset_ex_df, ma=5)
        if not self.prediction_mode:
            self.dataset_ex_df['shifted_prices'] = self.dataset_ex_df['Close'].shift(self.prediction_window)

        # Merge in news data if requested
        if self.news_data is not None:
            # bring 'date' back as a column in both
            df_stocks = self.dataset_ex_df.reset_index()  # date→ column
            df_news = self.news_data.reset_index()  # date→ column

            # perform the merge on date + Ticker
            merged = pd.merge(
                df_stocks,
                df_news,
                on=['date', 'Ticker'],
                how='left'
            ).fillna(0)
            # restore date as the index
            self.dataset_ex_df = merged.set_index('date')

        return self.dataset_ex_df

    @staticmethod
    def ema(series, period):
        return series.ewm(span=period, adjust=False).mean()

    def trend(self, series, period1=8, period2=21, period3=55):
        ema_8 = self.ema(series, period1)
        ema_21 = self.ema(series, period2)
        ema_55 = self.ema(series, period3)
        return np.where(ema_8  > ema_21, 1, 0), np.where(ema_21 > ema_55, 1, 0)

    @staticmethod
    def z_score(series, period=50):
        ma_50 = series.rolling(window=period).mean()
        std_50 = series.rolling(window=period).std()
        return (series - ma_50) / std_50

    @staticmethod
    def stochastic_rsi(series, rsi_period=14, stoch_period=14):
        delta = series.diff()
        gain = delta.clip(lower=0)
        loss = -delta.clip(upper=0)
        rs = gain.rolling(rsi_period).mean() / loss.rolling(rsi_period).mean()
        rsi = 100 - (100 / (1 + rs))
        return (rsi - rsi.rolling(stoch_period).min()) / (rsi.rolling(stoch_period).max() - rsi.rolling(stoch_period).min())

    @staticmethod
    def macd(series, fast_period=12, slow_period=26, signal_period=9):
        fast = series.ewm(span=fast_period, adjust=False).mean()
        slow = series.ewm(span=slow_period, adjust=False).mean()
        return fast - slow

    @staticmethod
    def atr(close, high, low, period=14):
        true_range = pd.concat([high - low, abs(high - close.shift()), abs(low - close.shift())], axis=1).max(axis=1)
        return true_range.rolling(period).mean()

    @staticmethod
    def momentum_signals(close, volume):
        returns = close.pct_change()
        mom_1m = returns.rolling(21).sum()
        mom_3m = returns.rolling(63).sum()
        mom_6m = returns.rolling(126).sum()
        price_momentum = (0.4 * mom_1m + 0.3 * mom_3m + 0.3 * mom_6m)
        volume_momentum = volume / volume.rolling(21).mean()

        return price_momentum, volume_momentum

    @staticmethod     
    def bollinger_percent_b(series, period=20, std_dev=2):
        sma = series.rolling(period).mean()
        std = series.rolling(period).std()
        upper = sma + std_dev * std
        lower = sma - std_dev * std
        return (series - lower) / (upper - lower)

    @staticmethod
    def keltner_channel(high, low, close, ema_period=20, atr_period=10, multiplier=2):
        center = close.ewm(span=ema_period).mean()
        atr = (high - low).rolling(atr_period).mean()
        return center + multiplier * atr, center - multiplier * atr

    @staticmethod
    def adx(high, low, close, period=14, smoothing=14):
        tr = pd.concat([
            high - low,
            (high - close.shift()).abs(),
            (low - close.shift()).abs()
        ], axis=1).max(axis=1)
        atr = tr.rolling(smoothing).mean()
        up = high.diff().clip(lower=0)
        down = (-low.diff()).clip(lower=0)
        pos = 100 * up.rolling(smoothing).mean() / atr
        neg = 100 * down.rolling(smoothing).mean() / atr
        dx = 100 * (pos - neg).abs() / (pos + neg)
        return dx.rolling(period).mean()

    @staticmethod
    def engulfing_patterns(open_, close):
        cur_b = close > open_
        prev_b = close.shift() > open_.shift()
        cur_body = (close - open_).abs()
        prev_body = (close.shift() - open_.shift()).abs()
        bull = ( cur_b & ~prev_b & (open_ <= close.shift()) & (close >= open_.shift()) & (cur_body > prev_body) )
        bear = (~cur_b &  prev_b & (open_ >= close.shift()) & (close <= open_.shift()) & (cur_body > prev_body) )
        return bull.astype(int), bear.astype(int)

    @staticmethod
    def williams_r(high, low, close, period=14):
        hh = high.rolling(period).max()
        ll = low.rolling(period).min()
        return (hh - close) / (hh - ll) * -1

    # ——— Core Refactored Indicator Loop ———
    def add_technical_indicators(self):
        df = self.dataset_ex_df.copy()

        # — EMA (single-series via transform) —
        for period in (20, 50, 100, 200):
            name = f'ema_{period}'
            if name in self.indicator_list:
                df[name] = (
                    df
                    .groupby('Ticker')['Close']
                    .transform(lambda s: self.ema(s, period))
                )
        # — Stochastic RSI (single-series via transform) —
        for period in (14, 28):
            name = f'stoch_rsi{period}'
            if name in self.indicator_list:
                df[name] = (
                    df
                    .groupby('Ticker')['Close']
                    .transform(lambda s: self.stochastic_rsi(s, period))
                )

        # — Single-series indicators —
        if 'macd' in self.indicator_list:
            df['macd'] = df.groupby('Ticker')['Close'].transform(self.macd)

        if 'b_percent' in self.indicator_list:
            df['b_percent'] = df.groupby('Ticker')['Close'].transform(self.bollinger_percent_b)

        if 'z_score' in self.indicator_list:
            df['z_score'] = df.groupby('Ticker')['Close'].transform(self.z_score)

        # — Single-series but need multiple of OHLC —
        if 'adx' in self.indicator_list:
            adx_series = (
                df
                .groupby('Ticker')
                .apply(lambda g: self.adx(g['High'], g['Low'], g['Close']))
                .reset_index(level=0, drop=True)
            )
            df['adx'] = adx_series

        if 'williams_r' in self.indicator_list:
            wr_series = (
                df
                .groupby('Ticker')
                .apply(lambda g: self.williams_r(g['High'], g['Low'], g['Close']))
                .reset_index(level=0, drop=True)
            )
            df['williams_r'] = wr_series

        if 'atr' in self.indicator_list:
            atr_series = (
                df
                .groupby('Ticker')
                .apply(lambda g: self.atr(g['Close'], g['High'], g['Low']))
                .reset_index(level=0, drop=True)
            )
            df['atr'] = atr_series

        # — Engulfing patterns (two outputs: bullish & bearish) —
        if {'bullish_engulfing', 'bearish_engulfing'} & set(self.indicator_list):
            eng = (
                df
                .groupby('Ticker')
                .apply(lambda g: pd.DataFrame({
                    'bullish_engulfing': self.engulfing_patterns(g['Open'], g['Close'])[0],
                    'bearish_engulfing': self.engulfing_patterns(g['Open'], g['Close'])[1],
                }, index=g.index))
                .reset_index(level=0, drop=True)
            )
            if 'bullish_engulfing' in self.indicator_list:
                df['bullish_engulfing'] = eng['bullish_engulfing']
            if 'bearish_engulfing' in self.indicator_list:
                df['bearish_engulfing'] = eng['bearish_engulfing']

        # — Keltner Channel (two outputs: upper & lower) —
        if {'keltner_upper', 'keltner_lower'} & set(self.indicator_list):
            kc = (
                df
                .groupby('Ticker')
                .apply(lambda g: pd.DataFrame({
                    'keltner_upper': self.keltner_channel(g['High'], g['Low'], g['Close'])[0],
                    'keltner_lower': self.keltner_channel(g['High'], g['Low'], g['Close'])[1],
                }, index=g.index))
                .reset_index(level=0, drop=True)
            )
            if 'keltner_upper' in self.indicator_list:
                df['keltner_upper'] = kc['keltner_upper']
            if 'keltner_lower' in self.indicator_list:
                df['keltner_lower'] = kc['keltner_lower']

        # — Momentum (two outputs: price & volume) —
        if {'price_momentum', 'volume_momentum'} & set(self.indicator_list):
            momentum = (
                df
                .groupby('Ticker')
                .apply(lambda g: pd.DataFrame({
                    'price_momentum': self.momentum_signals(g['Close'], g['Volume'])[0],
                    'volume_momentum': self.momentum_signals(g['Close'], g['Volume'])[1],
                }, index=g.index))
                .reset_index(level=0, drop=True)
            )
            if 'price_momentum' in self.indicator_list:
                df['price_momentum'] = momentum['price_momentum']
            if 'volume_momentum' in self.indicator_list:
                df['volume_momentum'] = momentum['volume_momentum']

        self.dataset_ex_df = df
        return df

    # ——— Final Merge Based on indicators & mode ———
    def merge_data(self):
        cols = ['Ticker']
        if self.prediction_mode:
            cols += list(self.indicator_list)
        else:
            cols += ['shifted_prices'] + list(self.indicator_list)
        self.final_df = self.dataset_ex_df[cols].dropna()
        return self.final_df

    def process_all(self):
        self.fetch_stock_data()
        self.preprocess_data()
        self.add_technical_indicators()
        return self.merge_data(), self.stock_data