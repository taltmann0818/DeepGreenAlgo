"""
Data fetching module for TickerData.
Handles all API interactions with Polygon for fetching stock data, news, and market data.
"""

from concurrent.futures import ThreadPoolExecutor, as_completed
import pandas as pd
import numpy as np
from datetime import datetime, timedelta
import time
from pandas.tseries.holiday import USFederalHolidayCalendar
from dateutil.easter import easter
import logging
import yfinance as yf
import asyncio
from typing import List, Dict, Optional
import random

class DataFetcher:
    """Handles all data fetching operations from Polygon API"""

    def __init__(self, client, start_date=None, end_date=None, sample_size=None, days=1, 
                 max_concurrent_requests=5, enable_optimizations=True, enable_rate_limiting=True,
                 rate_limit_per_minute=20, **kwargs):
        """
        Initialize the DataFetcher with API credentials and date range.

        Parameters:
        -----------
        client : object
            Polygon API client
        start_date : str, optional
            Start date for data fetching (format: 'YYYY-MM-DD')
        end_date : str, optional
            End date for data fetching (format: 'YYYY-MM-DD')
        sample_size : int, optional
            Sample size for data fetching
        days : int, default=1
            Number of days of historical data to fetch if dates not provided
        max_concurrent_requests : int, default=5
            Maximum number of concurrent requests for yfinance operations
        enable_optimizations : bool, default=True
            Enable concurrent processing and other optimizations
        enable_rate_limiting : bool, default=True
            Enable rate limiting for API calls
        rate_limit_per_minute : int, default=20
            Maximum requests per minute for yfinance API
        **kwargs : dict
            Additional configuration parameters
        """
        self.client = client
        self.days = days
        self.sample_size = sample_size
        self.max_concurrent_requests = max_concurrent_requests
        self.enable_optimizations = enable_optimizations
        self.enable_rate_limiting = enable_rate_limiting
        
        if not start_date:
            self.start_date = (datetime.now() - timedelta(days=self.days)).strftime("%Y-%m-%d")
        else:
            self.start_date = start_date

        if not end_date:
            self.end_date = datetime.now().strftime("%Y-%m-%d")
        else:
            self.end_date = end_date

        self.last_api_call_time = 0
        self.api_call_delay = 0.2  # 200ms delay between API calls to avoid rate limiting
        
        # Initialize rate limiter if enabled
        self.rate_limiter = None
        if self.enable_rate_limiting:
            try:
                from Components.DataModules.rate_limiter import RateLimiter
                self.rate_limiter = RateLimiter(
                    requests_per_minute=rate_limit_per_minute,
                    burst_limit=kwargs.get('burst_limit', 10),
                    adaptive_throttling=kwargs.get('adaptive_throttling', True)
                )
                logging.info(f"Initialized rate limiter with {rate_limit_per_minute} requests/minute")
            except ImportError as e:
                logging.warning(f"Could not initialize rate limiter: {e}")
                self.rate_limiter = None
                self.enable_rate_limiting = False
        
        # Initialize concurrent yfinance manager if optimizations are enabled
        self.concurrent_manager = None
        self.concurrent_enabled = False
        if self.enable_optimizations:
            try:
                from Components.DataModules.concurrent_yfinance import ConcurrentYfinanceManager
                self.concurrent_manager = ConcurrentYfinanceManager(
                    max_concurrent=max_concurrent_requests,
                    session_pool_size=kwargs.get('session_pool_size', 5)
                )
                self.concurrent_enabled = True
                logging.info(f"Initialized concurrent yfinance manager with {max_concurrent_requests} workers")
            except ImportError as e:
                logging.warning(f"Could not initialize concurrent yfinance manager: {e}")
                self.concurrent_manager = None
                self.concurrent_enabled = False

    def get_news_for_ticker(self, ticker, start_date, end_date, full_dates, limit=1000):
        """
        Fetch news sentiment data for a ticker.

        Parameters:
        -----------
        ticker : str
            Stock ticker symbol
        start_date : str
            Start date for news data
        end_date : str
            End date for news data
        full_dates : list
            List of all dates to include in output
        limit : int, default=1000
            Maximum number of articles to fetch

        Returns:
        --------
        pd.DataFrame
            DataFrame with news sentiment data indexed by date
        """
        # 1) Fetch all articles in one paginated iterator
        articles = self.client.list_ticker_news(
            ticker=ticker,
            published_utc_gte=start_date,
            published_utc_lte=end_date,
            limit=limit,
            sort="published_utc",
            order="asc"
        )
        # 2) Flatten into rows of (ticker, date, sentiment)
        rows = [
            (ticker, art.published_utc.split("T")[0], ins.sentiment)
            for art in articles
            for ins in (art.insights or [])
        ]
        # If no news at all, return zeros for every date
        if not rows:
            df_empty = pd.DataFrame(0,
                                    index=full_dates,
                                    columns=["positive", "neutral", "negative"]
                                    )
            df_empty.index.name = "date"
            df_empty["Ticker"] = ticker
            return df_empty

        df = pd.DataFrame(rows, columns=["Ticker", "date", "sentiment"])
        # 3) Pivot daily counts
        daily = (
            df.groupby(["Ticker", "date", "sentiment"])
            .size()
            .unstack(fill_value=0)
            .reset_index()
        )

        for col in ['bearish', 'bullish', 'hold', 'mixed', 'negative', 'positive','neutral']:
            if col not in daily.columns:
                daily[col] = 0

        daily['date'] = pd.to_datetime(daily['date']).dt.tz_localize('America/New_York')

        return daily.set_index(["date"])

    def get_dail_aggs(self, date):
        return pd.DataFrame(
            self.client.get_grouped_daily_aggs(
                date,
                adjusted="true",
            )
        )

    def get_spy_data(self):
        """Get SPY data for cross-asset indicators"""
        try:
            # Use the same data fetching mechanism as for other tickers
            spy_data = self.get_ohlc_for_ticker('SPY', multiplier=1, timespan="day", limit=50000)
            if spy_data is not None and not spy_data.empty:
                spy_data.index = pd.to_datetime(spy_data.index).tz_localize(None)
                return spy_data
        except Exception as e:
            print(f"Warning: Could not fetch SPY data: {e}")
        return None

    def get_vix_data(self):
        """Get VIX data for volatility indicators"""
        try:
            # VIX data from Polygon
            vix_data = self.get_ohlc_for_ticker('VIX', multiplier=1, timespan="day", limit=50000)
            if vix_data is not None and not vix_data.empty:
                vix_data.index = pd.to_datetime(vix_data.index).tz_localize(None)
                return vix_data
        except Exception as e:
            print(f"Warning: Could not fetch VIX data: {e}")
        return None

    def get_sector_etf_data(self, sector_etfs=['XLK', 'XLE', 'XLF', 'XLV', 'XLI', 'XLY', 'XLP', 'XLB', 'XLU']):
        """Get sector ETF data"""
        sector_data = {}
        for etf in sector_etfs:
            try:
                etf_data = self.get_ohlc_for_ticker(etf, multiplier=1, timespan="day", limit=50000)
                if etf_data is not None and not etf_data.empty:
                    etf_data.index = pd.to_datetime(etf_data.index).tz_localize(None)
                    sector_data[etf] = etf_data
            except Exception as e:
                print(f"Warning: Could not fetch {etf} data: {e}")
        return sector_data

    def _get_details_for_ticker(self, ticker):
        try:
            details = self.client.get_ticker_details(ticker)
            ticker_details = {'asset_type': getattr(details, 'type', 'Unknown'),
                            'sic_code': int(getattr(details, 'sic_code', np.nan)),
                            'employees': getattr(details, 'total_employees', 0),
                            'share_count': getattr(details, 'weighted_shares_outstanding', 0)
                            }
            return ticker_details

        except Exception as e:
            #print(f"Warning: Could not fetch details for {ticker}: {e}")
            error_str = str(e).lower()
            return None

    def generate_us_market_holidays(self, start_year: int, end_year: int) -> np.ndarray:
        # 1) federal holidays
        cal = USFederalHolidayCalendar()
        fed = cal.holidays(
            start=f"{start_year}-01-01",
            end=f"{end_year}-12-31"
        )
        # 2) Good Fridays by computing Easter Sunday then subtracting 2 days
        good_fridays = [
            easter(yr) - timedelta(days=2)
            for yr in range(start_year, end_year + 1)
        ]
        # combine and return as np.datetime64[D]
        all_hols = pd.DatetimeIndex(fed).union(pd.DatetimeIndex(good_fridays))
        return all_hols.values.astype("datetime64[D]")

    def _fetch_analyst_data_with_retry(self, ticker: str, max_retries: int = 3) -> pd.DataFrame:
        """
        Fetch analyst data for a single ticker with exponential backoff retry logic.
        Integrates with rate limiter if enabled.
        
        Args:
            ticker: Stock ticker symbol
            max_retries: Maximum number of retry attempts
            
        Returns:
            DataFrame with analyst data or empty DataFrame on failure
        """
        for attempt in range(max_retries + 1):
            try:
                # Apply rate limiting if enabled
                if self.enable_rate_limiting and self.rate_limiter:
                    delay = self.rate_limiter.acquire()
                    if delay > 0:
                        logging.debug(f"Rate limiter applied {delay:.2f}s delay for {ticker}")
                
                # Add jitter to prevent thundering herd on retries
                if attempt > 0:
                    base_delay = 2 ** (attempt - 1)  # Exponential backoff: 1s, 2s, 4s
                    jitter = random.uniform(0, 0.5)  # Add up to 500ms jitter
                    delay = base_delay + jitter
                    time.sleep(delay)
                    logging.debug(f"Retrying analyst data fetch for {ticker} (attempt {attempt + 1}/{max_retries + 1}) after {delay:.2f}s delay")
                
                # Fetch analyst upgrades/downgrades data
                request_start = time.time()
                df = yf.Ticker(ticker).get_upgrades_downgrades()
                response_time = time.time() - request_start
                
                # Record response time for rate limiter
                if self.enable_rate_limiting and self.rate_limiter:
                    self.rate_limiter.record_response(response_time, 200)
                
                if df is not None and not df.empty:
                    df['Ticker'] = ticker
                    logging.debug(f"Successfully fetched analyst data for {ticker} with {len(df)} records in {response_time:.2f}s")
                    return df
                else:
                    logging.warning(f"Empty analyst data returned for {ticker}")
                    return pd.DataFrame({'Ticker': [ticker]})  # Return minimal DataFrame
                    
            except Exception as e:
                # Record error response time for rate limiter
                if self.enable_rate_limiting and self.rate_limiter:
                    error_response_time = time.time() - request_start if 'request_start' in locals() else 1.0
                    # Assume rate limit error if specific patterns are found
                    status_code = 429 if "rate limit" in str(e).lower() or "too many requests" in str(e).lower() else 500
                    self.rate_limiter.record_response(error_response_time, status_code)
                
                error_msg = f"Attempt {attempt + 1} failed for {ticker}: {str(e)}"
                if attempt < max_retries:
                    logging.warning(error_msg + " - will retry")
                else:
                    logging.error(error_msg + " - max retries exceeded")
        
        # Return empty DataFrame with ticker column for failed requests
        return pd.DataFrame({'Ticker': [ticker]})

    def get_analyst_data_concurrent(self, tickers: List[str]) -> pd.DataFrame:
        """
        Fetch analyst data for multiple tickers concurrently with error isolation.
        
        This method replaces sequential yf.Ticker(t).get_upgrades_downgrades() calls
        with concurrent processing, ensuring individual ticker failures don't block
        other tickers from being processed. Integrates with rate limiter to respect
        API limits.
        
        Args:
            tickers: List of ticker symbols
            
        Returns:
            Combined DataFrame with analyst data for all tickers
        """
        if tickers is None:
            return pd.DataFrame()
        
        logging.info(f"Starting concurrent analyst data fetch for {len(tickers)} tickers "
                    f"(optimizations: {self.enable_optimizations}, rate limiting: {self.enable_rate_limiting})")
        start_time = time.time()
        
        # Use concurrent manager if available and optimizations are enabled
        if self.enable_optimizations and self.concurrent_enabled and self.concurrent_manager:
            try:
                # Pass rate limiter to concurrent manager if available
                if hasattr(self.concurrent_manager, 'set_rate_limiter') and self.rate_limiter:
                    self.concurrent_manager.set_rate_limiter(self.rate_limiter)
                
                # Use the concurrent yfinance manager
                results = self.concurrent_manager.fetch_multiple_tickers(tickers, 'analyst')
                
                # Convert results to list of DataFrames
                dfs = []
                successful_fetches = 0
                failed_fetches = 0
                
                for ticker in tickers:
                    if ticker in results and not results[ticker].empty:
                        df = results[ticker].copy()
                        df['Ticker'] = ticker
                        dfs.append(df)
                        successful_fetches += 1
                    else:
                        # Add empty DataFrame for failed ticker
                        dfs.append(pd.DataFrame({'Ticker': [ticker]}))
                        failed_fetches += 1
                
                logging.info(f"Concurrent manager: {successful_fetches} successful, {failed_fetches} failed")
                
            except Exception as e:
                logging.error(f"Concurrent manager failed: {e}, falling back to ThreadPoolExecutor")
                # Fall back to ThreadPoolExecutor
                dfs = self._fetch_analyst_data_with_threadpool(tickers)
        else:
            # Use ThreadPoolExecutor as fallback or when optimizations are disabled
            dfs = self._fetch_analyst_data_with_threadpool(tickers)
        
        # Combine all DataFrames
        if dfs:
            try:
                combined_df = pd.concat(dfs, ignore_index=True)
                
                # Process the combined DataFrame
                if 'date' not in combined_df.columns and combined_df.index.name is not None:
                    combined_df = combined_df.reset_index().rename(columns={'index': 'date'})
                
                if 'date' in combined_df.columns:
                    combined_df['date'] = pd.to_datetime(combined_df['date']).dt.date
                
                execution_time = time.time() - start_time
                logging.info(f"Completed concurrent analyst data fetch in {execution_time:.2f}s for {len(tickers)} tickers")
                
                return combined_df
                
            except Exception as e:
                logging.error(f"Error combining analyst data: {e}")
                return pd.DataFrame()
        else:
            logging.warning("No analyst data retrieved for any ticker")
            return pd.DataFrame()

    def _fetch_analyst_data_with_threadpool(self, tickers: List[str]) -> List[pd.DataFrame]:
        """
        Fetch analyst data using ThreadPoolExecutor as fallback.
        
        Args:
            tickers: List of ticker symbols
            
        Returns:
            List of DataFrames with analyst data
        """
        dfs = []
        successful_fetches = 0
        failed_fetches = 0
        
        with ThreadPoolExecutor(max_workers=self.max_concurrent_requests) as executor:
            # Submit all tasks
            future_to_ticker = {
                executor.submit(self._fetch_analyst_data_with_retry, ticker): ticker
                for ticker in tickers
            }
            
            # Collect results as they complete
            for future in as_completed(future_to_ticker):
                ticker = future_to_ticker[future]
                try:
                    df = future.result()
                    dfs.append(df)
                    
                    if not df.empty and len(df.columns) > 1:  # More than just Ticker column
                        successful_fetches += 1
                    else:
                        failed_fetches += 1
                        
                except Exception as e:
                    logging.error(f"Unexpected error processing {ticker}: {e}")
                    # Add empty DataFrame for completely failed ticker
                    dfs.append(pd.DataFrame({'Ticker': [ticker]}))
                    failed_fetches += 1
        
        logging.info(f"ThreadPool executor: {successful_fetches} successful, {failed_fetches} failed")
        return dfs

    def get_analyst_data(self, tickers):
        """
        Legacy method for backward compatibility.
        Now uses concurrent implementation by default.
        """
        if isinstance(tickers, str):
            tickers = [tickers]
        
        return self.get_analyst_data_concurrent(tickers)

    def _fetch_insider_transactions_with_retry(self, ticker: str, max_retries: int = 3) -> pd.DataFrame:
        """
        Fetch insider transactions data for a single ticker with exponential backoff retry logic.
        Integrates with rate limiter if enabled.
        
        Args:
            ticker: Stock ticker symbol
            max_retries: Maximum number of retry attempts
            
        Returns:
            DataFrame with insider transactions data or empty DataFrame on failure
        """
        for attempt in range(max_retries + 1):
            try:
                # Apply rate limiting if enabled
                if self.enable_rate_limiting and self.rate_limiter:
                    delay = self.rate_limiter.acquire()
                    if delay > 0:
                        logging.debug(f"Rate limiter applied {delay:.2f}s delay for {ticker}")
                
                # Add jitter to prevent thundering herd on retries
                if attempt > 0:
                    base_delay = 2 ** (attempt - 1)  # Exponential backoff: 1s, 2s, 4s
                    jitter = random.uniform(0, 0.5)  # Add up to 500ms jitter
                    delay = base_delay + jitter
                    time.sleep(delay)
                    logging.debug(f"Retrying insider transactions fetch for {ticker} (attempt {attempt + 1}/{max_retries + 1}) after {delay:.2f}s delay")
                
                # Fetch insider transactions data
                request_start = time.time()
                df = yf.Ticker(ticker).get_insider_transactions()
                response_time = time.time() - request_start
                
                # Record response time for rate limiter
                if self.enable_rate_limiting and self.rate_limiter:
                    self.rate_limiter.record_response(response_time, 200)
                
                if df is not None and not df.empty:
                    df['Ticker'] = ticker
                    logging.debug(f"Successfully fetched insider transactions for {ticker} with {len(df)} records in {response_time:.2f}s")
                    return df
                else:
                    logging.warning(f"Empty insider transactions data returned for {ticker}")
                    return pd.DataFrame({'Ticker': [ticker]})  # Return minimal DataFrame
                    
            except Exception as e:
                # Record error response time for rate limiter
                if self.enable_rate_limiting and self.rate_limiter:
                    error_response_time = time.time() - request_start if 'request_start' in locals() else 1.0
                    # Assume rate limit error if specific patterns are found
                    status_code = 429 if "rate limit" in str(e).lower() or "too many requests" in str(e).lower() else 500
                    self.rate_limiter.record_response(error_response_time, status_code)
                
                error_msg = f"Attempt {attempt + 1} failed for {ticker}: {str(e)}"
                if attempt < max_retries:
                    logging.warning(error_msg + " - will retry")
                else:
                    logging.error(error_msg + " - max retries exceeded")
        
        # Return empty DataFrame with ticker column for failed requests
        return pd.DataFrame({'Ticker': [ticker]})

    def get_insider_transactions_concurrent(self, tickers: List[str]) -> pd.DataFrame:
        """
        Fetch insider transactions data for multiple tickers concurrently with error isolation.
        
        This method replaces sequential yf.Ticker(t).get_insider_transactions() calls
        with concurrent processing, ensuring individual ticker failures don't block
        other tickers from being processed. Integrates with rate limiter to respect
        API limits across both analyst and insider data fetching.
        
        Args:
            tickers: List of ticker symbols
            
        Returns:
            Combined DataFrame with insider transactions data for all tickers
        """
        if tickers is None:
            return pd.DataFrame()
        
        logging.info(f"Starting concurrent insider transactions fetch for {len(tickers)} tickers "
                    f"(optimizations: {self.enable_optimizations}, rate limiting: {self.enable_rate_limiting})")
        start_time = time.time()
        
        # Use concurrent manager if available and optimizations are enabled
        if self.enable_optimizations and self.concurrent_enabled and self.concurrent_manager:
            try:
                # Pass rate limiter to concurrent manager if available
                if hasattr(self.concurrent_manager, 'set_rate_limiter') and self.rate_limiter:
                    self.concurrent_manager.set_rate_limiter(self.rate_limiter)
                
                # Use the concurrent yfinance manager
                results = self.concurrent_manager.fetch_multiple_tickers(tickers, 'insider')
                
                # Convert results to list of DataFrames
                dfs = []
                successful_fetches = 0
                failed_fetches = 0
                
                for ticker in tickers:
                    if ticker in results and not results[ticker].empty:
                        df = results[ticker].copy()
                        df['Ticker'] = ticker
                        dfs.append(df)
                        successful_fetches += 1
                    else:
                        # Add empty DataFrame for failed ticker
                        dfs.append(pd.DataFrame({'Ticker': [ticker]}))
                        failed_fetches += 1
                
                logging.info(f"Concurrent manager: {successful_fetches} successful, {failed_fetches} failed")
                
            except Exception as e:
                logging.error(f"Concurrent manager failed: {e}, falling back to ThreadPoolExecutor")
                # Fall back to ThreadPoolExecutor
                dfs = self._fetch_insider_transactions_with_threadpool(tickers)
        else:
            # Use ThreadPoolExecutor as fallback or when optimizations are disabled
            dfs = self._fetch_insider_transactions_with_threadpool(tickers)
        
        # Combine all DataFrames
        if dfs:
            try:
                combined_df = pd.concat(dfs, ignore_index=True)
                
                # Process the combined DataFrame - handle different possible column names
                # yfinance insider transactions may have different column structures
                if 'Start Date' in combined_df.columns:
                    combined_df = combined_df.rename(columns={"Start Date": "date"})
                elif combined_df.index.name is not None and 'date' not in combined_df.columns:
                    combined_df = combined_df.reset_index().rename(columns={'index': 'date'})
                
                if 'date' in combined_df.columns:
                    combined_df['date'] = pd.to_datetime(combined_df['date']).dt.date
                
                execution_time = time.time() - start_time
                logging.info(f"Completed concurrent insider transactions fetch in {execution_time:.2f}s for {len(tickers)} tickers")
                
                return combined_df
                
            except Exception as e:
                logging.error(f"Error combining insider transactions data: {e}")
                return pd.DataFrame()
        else:
            logging.warning("No insider transactions data retrieved for any ticker")
            return pd.DataFrame()

    def _fetch_insider_transactions_with_threadpool(self, tickers: List[str]) -> List[pd.DataFrame]:
        """
        Fetch insider transactions data using ThreadPoolExecutor as fallback.
        
        Args:
            tickers: List of ticker symbols
            
        Returns:
            List of DataFrames with insider transactions data
        """
        dfs = []
        successful_fetches = 0
        failed_fetches = 0
        
        with ThreadPoolExecutor(max_workers=self.max_concurrent_requests) as executor:
            # Submit all tasks
            future_to_ticker = {
                executor.submit(self._fetch_insider_transactions_with_retry, ticker): ticker
                for ticker in tickers
            }
            
            # Collect results as they complete
            for future in as_completed(future_to_ticker):
                ticker = future_to_ticker[future]
                try:
                    df = future.result()
                    dfs.append(df)
                    
                    if not df.empty and len(df.columns) > 1:  # More than just Ticker column
                        successful_fetches += 1
                    else:
                        failed_fetches += 1
                        
                except Exception as e:
                    logging.error(f"Unexpected error processing {ticker}: {e}")
                    # Add empty DataFrame for completely failed ticker
                    dfs.append(pd.DataFrame({'Ticker': [ticker]}))
                    failed_fetches += 1
        
        logging.info(f"ThreadPool executor: {successful_fetches} successful, {failed_fetches} failed")
        return dfs

    def get_insider_transactions_data(self, tickers):
        """
        Legacy method for backward compatibility.
        Now uses concurrent implementation by default.
        """
        if isinstance(tickers, str):
            tickers = [tickers]
        
        return self.get_insider_transactions_concurrent(tickers)

    def get_shorts_for_ticker(self, ticker, start_date, end_date, limit=1000):
        shorts = self.client.list_short_volume(
            ticker=ticker,
            date_lte=end_date,
            date_gte=start_date,
            limit=limit,
            sort="ticker.asc"
        )

        short_df = pd.DataFrame(shorts).rename(columns={"ticker": "Ticker"})

        return short_df

    def fetch_stock_data(self, tickers, workers=20, extra_tickers=None):
        """
        Fetch stock data for multiple tickers in parallel.

        Parameters:
        -----------
        tickers : list
            List of ticker symbols
        workers : int, default=20
            Number of worker threads for parallel processing

        Returns:
        --------
        pd.DataFrame
            Combined DataFrame with all ticker data
        """
        if isinstance(tickers, str):
            tickers = [tickers]

        logging.info(f"Fetching stock data from date range: {self.start_date} to {self.end_date}")

        full_dates = np.array(
            pd.date_range(start=self.start_date, end=self.end_date, freq="D", tz="America/New_York")
            .strftime("%Y-%m-%d")
        ).astype("datetime64[D]")

        holidays = self.generate_us_market_holidays(
            start_year=int(self.start_date[:4]),
            end_year=int(self.end_date[:4])
        )
        extra = np.array(['2025-01-09'], dtype='datetime64[D]')
        holidays = np.union1d(holidays, extra)
        business_mask = np.is_busday(full_dates, holidays=holidays)
        business_days = full_dates[business_mask].astype("datetime64[D]")
        business_days = business_days.astype(str)

        with ThreadPoolExecutor(max_workers=workers) as ex:
            all_results = ex.map(lambda d: self.get_dail_aggs(d), business_days)
        dfs = [df for df in all_results if df is not None]
        all_data = pd.concat(dfs, axis=0, ignore_index=True)

        dt_utc = pd.to_datetime(all_data['timestamp'], unit="ms", utc=True).dt.tz_convert('America/New_York')
        all_data['date'] = dt_utc.dt.normalize()  # strip time → midnight
        all_data['date'] = all_data['date'].dt.tz_localize(None)
        # Keep date as a column instead of setting it as index to avoid duplicate labels
        all_data = all_data.loc[:, ["ticker", "date", "open", "high", "low", "close", "volume"]].sort_values(['date', 'ticker'])

        # Remove duplicate rows (same ticker and date) to avoid duplicate index issues
        all_data = all_data.drop_duplicates(subset=['ticker', 'date'], keep='last')

        stock_data = all_data.rename(columns={'ticker': 'Ticker','open':'Open','high':'High','low':'Low','close':'Close','volume':'Volume'})
  
        filtered_data = stock_data[stock_data['Close'] >= 3.0]
        filtered_data = filtered_data[filtered_data.groupby('Ticker')['Volume'].transform('mean') >= 350_000]
        tickers = filtered_data['Ticker'].unique()

        if extra_tickers is not None:
            tickers = list(np.unique(np.concatenate([tickers, extra_tickers])))

        stock_data = stock_data[stock_data['Ticker'].isin(tickers)]

        return stock_data
    
    def get_optimization_status(self) -> Dict[str, any]:
        """
        Get current optimization configuration status.
        
        Returns:
            Dictionary with optimization status information
        """
        status = {
            'optimizations_enabled': self.enable_optimizations,
            'rate_limiting_enabled': self.enable_rate_limiting,
            'concurrent_enabled': self.concurrent_enabled,
            'max_concurrent_requests': self.max_concurrent_requests,
            'concurrent_manager_available': self.concurrent_manager is not None,
            'rate_limiter_available': self.rate_limiter is not None
        }
        
        # Add rate limiter status if available
        if self.rate_limiter:
            rate_status = self.rate_limiter.get_status()
            status.update({
                'rate_limit_status': {
                    'requests_remaining': rate_status.requests_remaining,
                    'current_rate': rate_status.current_rate,
                    'throttle_active': rate_status.throttle_active
                }
            })
        
        return status
    
    def enable_optimization_features(self, 
                                   enable_optimizations: bool = True,
                                   enable_rate_limiting: bool = True):
        """
        Enable or disable optimization features at runtime.
        
        Args:
            enable_optimizations: Enable concurrent processing optimizations
            enable_rate_limiting: Enable rate limiting
        """
        self.enable_optimizations = enable_optimizations
        self.enable_rate_limiting = enable_rate_limiting
        
        logging.info(f"Updated optimization settings: optimizations={enable_optimizations}, "
                    f"rate_limiting={enable_rate_limiting}")
    
    def cleanup(self):
        """
        Cleanup resources used by the DataFetcher.
        Should be called when the DataFetcher is no longer needed.
        """
        try:
            # Close concurrent manager if available
            if self.concurrent_manager:
                self.concurrent_manager.close()
                logging.info("Closed concurrent yfinance manager")
            
            # Reset rate limiter if available
            if self.rate_limiter:
                self.rate_limiter.reset()
                logging.info("Reset rate limiter")
                
        except Exception as e:
            logging.error(f"Error during DataFetcher cleanup: {e}")
    
    def __enter__(self):
        """Context manager entry."""
        return self
    
    def __exit__(self, exc_type, exc_val, exc_tb):
        """Context manager exit."""
        self.cleanup()