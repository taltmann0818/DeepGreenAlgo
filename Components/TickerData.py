"""
Refactored TickerData class that uses modular components.
This is the main orchestration class that brings together all the separated modules.
"""
from datetime import datetime, timedelta
import os, logging, gc, time
import numpy as np
import pandas as pd
from typing import Iterator, Optional, Dict, Any
from polygon import RESTClient
from Components.polygon_client_patch import patch_polygon_client
patch_polygon_client(max_pool_size=50)

from Components.DataModules.data_fetcher import DataFetcher
from Components.DataModules.technical_indicators import TechnicalIndicators
from Components.DataModules.sector_analysis import SectorAnalysis
from Components.DataModules.calendar_earnings import CalendarEarnings
from Components.DataModules.market_news import MarketNews
from Components.MarketRegimes import RegimeDetector
from Components.DataModules.insider_transactions import InsiderTransactions
from Components.DataModules.analyst_updates import AnalystUpdates
from Components.DataModules.short_sale import ShortSales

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

        # Kwarg for handling adding current positions to ticker list
        self.extra_tickers = kwargs.get('extra_tickers', None)

        # Initialize data fetcher with optimization parameters
        api_key = os.environ.get('POLYGON_API_KEY', 'XizU4KyrwjCA6bxHrR5_eQnUxwFFUnI2')
        self.client = RESTClient(api_key, num_pools=50)
        
        # Extract optimization parameters from kwargs
        enable_optimizations = kwargs.get('enable_optimizations', True)
        enable_rate_limiting = kwargs.get('enable_rate_limiting', True)
        max_concurrent_requests = kwargs.get('max_concurrent_requests', 5)
        rate_limit_per_minute = kwargs.get('rate_limit_per_minute', 20)
        
        self.data_fetcher = DataFetcher(
            client=self.client,
            start_date=self.start_date,
            end_date=self.end_date,
            days=days,
            sample_size=self.sample_size,
            max_concurrent_requests=max_concurrent_requests,
            enable_optimizations=enable_optimizations,
            enable_rate_limiting=enable_rate_limiting,
            rate_limit_per_minute=rate_limit_per_minute,
            **{k: v for k, v in kwargs.items() if k.startswith(('session_', 'burst_', 'adaptive_'))}
        )

        # Data storage
        self.dataset_ex_df = None
        self.final_df = None
        
        # Memory optimization settings
        self.chunk_size = kwargs.get('chunk_size', 1000)  # Process data in chunks
        self.enable_streaming = kwargs.get('enable_streaming', True)
        self.memory_threshold_mb = kwargs.get('memory_threshold_mb', 500)  # Trigger cleanup at 500MB

    def _optimize_dataframe_memory(self, df: pd.DataFrame) -> pd.DataFrame:
        """
        Optimize DataFrame memory usage by converting to efficient dtypes.
        
        Parameters:
        -----------
        df : pd.DataFrame
            DataFrame to optimize
            
        Returns:
        --------
        pd.DataFrame
            Memory-optimized DataFrame
        """
        if df.empty:
            return df
            
        # Create a view to avoid copying
        optimized_df = df.copy()
        
        for col in optimized_df.columns:
            col_type = optimized_df[col].dtype
            
            # Optimize numeric columns
            if col_type in ['int64', 'int32']:
                # Check if we can downcast integers
                col_min = optimized_df[col].min()
                col_max = optimized_df[col].max()
                
                if col_min >= np.iinfo(np.int8).min and col_max <= np.iinfo(np.int8).max:
                    optimized_df[col] = optimized_df[col].astype(np.int8)
                elif col_min >= np.iinfo(np.int16).min and col_max <= np.iinfo(np.int16).max:
                    optimized_df[col] = optimized_df[col].astype(np.int16)
                elif col_min >= np.iinfo(np.int32).min and col_max <= np.iinfo(np.int32).max:
                    optimized_df[col] = optimized_df[col].astype(np.int32)
                    
            elif col_type in ['float64']:
                # Check if we can use float32 without losing precision
                if optimized_df[col].notna().any():
                    col_min = optimized_df[col].min()
                    col_max = optimized_df[col].max()
                    
                    # Only downcast if values fit in float32 range
                    if (col_min >= np.finfo(np.float32).min and 
                        col_max <= np.finfo(np.float32).max):
                        # Test conversion to ensure no precision loss
                        test_series = optimized_df[col].astype(np.float32)
                        if np.allclose(optimized_df[col].dropna(), test_series.dropna(), rtol=1e-6):
                            optimized_df[col] = test_series
                            
            elif col_type == 'object':
                # Try to convert object columns to category if they have repeated values
                unique_ratio = optimized_df[col].nunique() / len(optimized_df[col])
                if unique_ratio < 0.5:  # If less than 50% unique values
                    optimized_df[col] = optimized_df[col].astype('category')
        
        return optimized_df
    
    def _get_memory_usage_mb(self) -> float:
        """Get current memory usage of stored DataFrames in MB."""
        total_memory = 0
        
        if self.dataset_ex_df is not None:
            total_memory += self.dataset_ex_df.memory_usage(deep=True).sum()
        if self.final_df is not None:
            total_memory += self.final_df.memory_usage(deep=True).sum()
            
        return total_memory / (1024 * 1024)  # Convert to MB
    
    def _explicit_cleanup(self):
        """Force garbage collection and clear temporary data."""
        # Clear polygon client cache
        if hasattr(self.data_fetcher, 'client') and hasattr(self.data_fetcher.client, 'client'):
            self.data_fetcher.client.client.clear()
        
        # Force garbage collection
        gc.collect()
        
        logging.info(f"Memory cleanup completed. Current usage: {self._get_memory_usage_mb():.2f} MB")
    
    def _process_data_streaming(self, df: pd.DataFrame, processing_func, *args, **kwargs) -> pd.DataFrame:
        """
        Process data in streaming chunks to reduce memory usage.
        
        Parameters:
        -----------
        df : pd.DataFrame
            DataFrame to process
        processing_func : callable
            Function to apply to each chunk
        *args, **kwargs
            Arguments to pass to processing_func
            
        Returns:
        --------
        pd.DataFrame
            Processed DataFrame
        """
        if not self.enable_streaming or len(df) <= self.chunk_size:
            return processing_func(df, *args, **kwargs)
        
        # Get unique tickers for chunking
        tickers = df['Ticker'].unique() if 'Ticker' in df.columns else [None]
        
        processed_chunks = []
        
        for i in range(0, len(tickers), self.chunk_size):
            chunk_tickers = tickers[i:i + self.chunk_size]
            
            if chunk_tickers[0] is not None:
                chunk_df = df[df['Ticker'].isin(chunk_tickers)]
            else:
                chunk_df = df.iloc[i:i + self.chunk_size]
            
            # Process chunk
            processed_chunk = processing_func(chunk_df, *args, **kwargs)
            processed_chunks.append(processed_chunk)
            
            # Check memory usage and cleanup if needed
            if self._get_memory_usage_mb() > self.memory_threshold_mb:
                self._explicit_cleanup()
        
        # Combine all chunks
        result_df = pd.concat(processed_chunks, ignore_index=True)
        
        # Final cleanup
        del processed_chunks
        self._explicit_cleanup()
        
        return result_df

    def fetch_stock_data(self, workers=20):
        """
        Fetch stock data for the configured tickers with memory optimization.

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
        
        # Fetch data
        raw_data = self.data_fetcher.fetch_stock_data(tickers=[], workers=workers, extra_tickers=self.extra_tickers)
        
        # Optimize memory usage
        optimized_data = self._optimize_dataframe_memory(raw_data)
        
        # Cleanup after optimization
        del raw_data
        self._explicit_cleanup()
        
        return optimized_data

    def preprocess_data(self):
        """Preprocess the fetched data with memory optimization"""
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

        # Use view instead of copy for stock_data to save memory
        self.stock_data = self.dataset_ex_df[['Open', 'High', 'Low', 'Close', 'Volume', 'Ticker']].copy()

        # Add shifted prices for prediction if not in prediction mode
        if not self.prediction_mode:
            grouped = self.dataset_ex_df.groupby('Ticker')
            self.dataset_ex_df['shifted_prices'] = grouped['Close'].shift(self.prediction_window)

        # Optimize memory after preprocessing
        self.dataset_ex_df = self._optimize_dataframe_memory(self.dataset_ex_df)
        self.stock_data = self._optimize_dataframe_memory(self.stock_data)
        
        # Cleanup after preprocessing
        self._explicit_cleanup()

        return self.dataset_ex_df

    def _add_features_chunk(self, df_chunk: pd.DataFrame) -> pd.DataFrame:
        """Add features to a chunk of data for streaming processing."""
        # Ensure proper datetime index
        if not isinstance(df_chunk.index, pd.DatetimeIndex):
            if 'date' in df_chunk.columns:
                df_chunk["date"] = pd.to_datetime(df_chunk["date"])
                df_chunk = df_chunk.set_index("date").sort_index()
            else:
                df_chunk.index = pd.to_datetime(df_chunk.index)
                if df_chunk.index.tz is not None:
                    df_chunk.index = df_chunk.index.tz_localize(None)
        else:
            if df_chunk.index.tz is not None:
                df_chunk.index = df_chunk.index.tz_localize(None)

        # Add sector analysis indicators
        df_chunk = SectorAnalysis.add_detail_indicators(df_chunk, self.data_fetcher, self.indicator_list)
        
        # Add basic technical indicators
        grouped = df_chunk.groupby('Ticker')
        df_chunk = TechnicalIndicators.add_technical_indicators(
            df=df_chunk, grouped=grouped, indicator_list=self.indicator_list, nasdaq_data=None
        )
        
        # Optimize memory after technical indicators
        df_chunk = self._optimize_dataframe_memory(df_chunk)
        
        return df_chunk

    def add_features(self, df=None):
        """Add all requested features to the dataset with memory optimization"""
        if self.dataset_ex_df is None and df is None:
            raise ValueError("Data must be preprocessed before adding features")

        # Use view instead of copy when possible
        if df is None:
            df = self.dataset_ex_df

        # Ensure proper datetime index
        if not isinstance(df.index, pd.DatetimeIndex):
            if 'date' in df.columns:
                df["date"] = pd.to_datetime(df["date"])
                df = df.set_index("date").sort_index()
            else:
                df.index = pd.to_datetime(df.index)
                if df.index.tz is not None:
                    df.index = df.index.tz_localize(None)
        else:
            if df.index.tz is not None:
                df.index = df.index.tz_localize(None)

        # Clear client cache before processing
        self.data_fetcher.client.client.clear()
        
        # Process sector analysis with streaming if enabled
        if self.enable_streaming and len(df) > self.chunk_size:
            df = self._process_data_streaming(df, self._add_features_chunk)
        else:
            df = self._add_features_chunk(df)
        
        print("Finished adding ticker detail and technical indicators")

        # Sample tickers if needed
        if self.sample_size is not None and self.sample_size <= len(df['Ticker'].unique()):
            tickers = np.random.choice(df['Ticker'].unique(), self.sample_size)
            if self.extra_tickers is not None:
                tickers = list(np.unique(np.concatenate([tickers, self.extra_tickers])))
            df = df[df['Ticker'].isin(tickers)]

        # Clear client cache and add remaining indicators
        self.data_fetcher.client.client.clear()
        
        # Add news indicators
        df = MarketNews.add_news_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding news indicators")
        self._explicit_cleanup()

        # Add calendar and earnings indicators
        df = CalendarEarnings.add_calendar_earnings_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding calendar indicators")
        self._explicit_cleanup()

        # Add insider transactions indicators using optimized concurrent method
        df = InsiderTransactions.add_insider_indicators_optimized(df, self.data_fetcher, self.indicator_list)
        print("Finished adding insider transactions indicators")
        self._explicit_cleanup()

        # Add analyst upgrades/downgrades indicators using optimized concurrent method
        df = AnalystUpdates.add_analyst_indicators_optimized(df, self.data_fetcher, self.indicator_list)
        print("Finished adding analyst indicators")
        self._explicit_cleanup()

        # Add short sales indicators
        df = ShortSales.add_shorts_indicators(df, self.data_fetcher, self.indicator_list)
        print("Finished adding short sales indicators")
        self._explicit_cleanup()

        # Add Hidden Markov Model market regimes
        if 'hmm_state' in self.indicator_list:
            hmm = _find_model("hmm_v2.pkl")
            _, df['hmm_state'] = RegimeDetector.load(hmm).predict(df, ma=5)

        # Final memory optimization
        df = self._optimize_dataframe_memory(df)
        self.dataset_ex_df = df
        
        # Final cleanup
        self._explicit_cleanup()
        
        return df

    def merge_data(self, df=None):
        """Merge and finalize the data based on prediction mode with memory optimization"""
        if self.dataset_ex_df is None and df is None:
            raise ValueError("No data available for merging")
            
        # Use view instead of copy when possible
        if df is None:
            df = self.dataset_ex_df

        cols = ['Ticker']
        if self.prediction_mode:
            cols += list(self.indicator_list)
        else:
            cols += ['shifted_prices'] + list(self.indicator_list)

        # Filter columns that actually exist in the dataframe
        available_cols = [col for col in cols if col in df.columns]
        missing_cols = [col for col in cols if col not in df.columns]
        
        if missing_cols:
            print(f"Warning: Missing columns: {missing_cols}")
            print(f"Available columns: {list(df.columns)}")
            print(f"Requested columns: {cols}")

        # Only proceed if we have at least Ticker and some indicators
        if len(available_cols) <= 1:  # Only Ticker column
            raise ValueError(f"No indicator columns found. Missing: {missing_cols}")

        # Create a view of the required columns first
        df_subset = df[available_cols]
        
        # Replace infinite values and drop NaN rows
        self.final_df = df_subset.replace(
            [float('inf'), float('-inf')], float('nan')
        ).dropna()
        
        # Optimize final DataFrame memory
        self.final_df = self._optimize_dataframe_memory(self.final_df)
        
        # Cleanup after merging
        self._explicit_cleanup()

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
        return self.merge_data(), self.stock_data

    def process_all_optimized(self):
        """
        Optimized main method to process all data and indicators with improved workflow.
        
        This method coordinates the entire data processing pipeline to minimize execution time
        by optimizing the order of operations and using concurrent processing where possible.

        Returns:
        --------
        tuple
            (final_df, stock_data) - Final processed DataFrame with all indicators and stock data
        """
        start_time = time.time()
        
        # Step 1: Preprocess data with memory optimization
        logging.info("Starting optimized data preprocessing...")
        self.preprocess_data()
        preprocess_time = time.time() - start_time
        logging.info(f"Data preprocessing completed in {preprocess_time:.2f} seconds")
        
        # Step 2: Add features using optimized methods
        logging.info("Starting optimized feature engineering...")
        feature_start = time.time()
        self.add_features()
        feature_time = time.time() - feature_start
        logging.info(f"Feature engineering completed in {feature_time:.2f} seconds")
        
        # Step 3: Merge and finalize data
        logging.info("Starting data merging and finalization...")
        merge_start = time.time()
        final_df, stock_data = self.merge_data(), self.stock_data
        merge_time = time.time() - merge_start
        logging.info(f"Data merging completed in {merge_time:.2f} seconds")
        
        # Final cleanup and optimization
        self._explicit_cleanup()
        
        total_time = time.time() - start_time
        logging.info(f"Total optimized processing completed in {total_time:.2f} seconds")
        
        # Log optimization status
        if hasattr(self.data_fetcher, 'get_optimization_status'):
            status = self.data_fetcher.get_optimization_status()
            logging.info(f"Optimization status: {status}")
        
        return final_df, stock_data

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
        daily = daily.rename(
            columns={'ticker': 'Ticker', 'open': 'Open', 'high': 'High', 'low': 'Low', 'close': 'Close',
                     'volume': 'Volume'})

        return daily





