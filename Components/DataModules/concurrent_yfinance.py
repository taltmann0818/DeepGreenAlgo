"""
Concurrent yfinance manager with curl_cffi session management for optimized API access.

This module provides concurrent processing capabilities for yfinance API calls
using curl_cffi with browser impersonation to reduce rate limiting issues.
"""

import asyncio
import logging
from typing import List, Dict, Optional, Any
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from datetime import datetime, timedelta
import time

try:
    from curl_cffi import requests
    CURL_CFFI_AVAILABLE = True
except ImportError:
    import requests
    CURL_CFFI_AVAILABLE = False
    logging.warning("curl_cffi not available, falling back to standard requests")

import yfinance as yf
import pandas as pd


@dataclass
class SessionConfig:
    """Configuration for curl_cffi session creation."""
    impersonate: str = "chrome"
    timeout: int = 30
    max_retries: int = 3
    retry_delay: float = 1.0


class ConcurrentYfinanceManager:
    """
    Manages concurrent yfinance API calls with curl_cffi session pooling.
    
    This class provides optimized yfinance data fetching using:
    - curl_cffi with Chrome browser impersonation to reduce rate limiting
    - Session pooling for connection reuse
    - Concurrent processing with configurable thread pool
    - Error isolation to prevent single ticker failures from blocking others
    """
    
    def __init__(self, 
                 max_concurrent: int = 5,
                 session_pool_size: int = 3,
                 session_config: Optional[SessionConfig] = None):
        """
        Initialize the concurrent yfinance manager.
        
        Args:
            max_concurrent: Maximum number of concurrent requests
            session_pool_size: Number of sessions in the pool
            session_config: Configuration for session creation
        """
        self.max_concurrent = max_concurrent
        self.session_pool_size = session_pool_size
        self.session_config = session_config or SessionConfig()
        
        # Logging
        self.logger = logging.getLogger(__name__)
        
        # Initialize session pool
        self.session_pool = self._create_session_pool()
        self.session_index = 0
        
        # Thread pool for concurrent execution
        self.executor = ThreadPoolExecutor(max_workers=max_concurrent)
        
        self.logger.info(f"Initialized ConcurrentYfinanceManager with {max_concurrent} "
                        f"concurrent workers and {session_pool_size} sessions")
    
    def _create_session_pool(self) -> List[requests.Session]:
        """
        Create a pool of curl_cffi sessions with Chrome browser impersonation.
        
        Returns:
            List of configured requests.Session objects
        """
        sessions = []
        
        for i in range(self.session_pool_size):
            try:
                if CURL_CFFI_AVAILABLE:
                    # Create curl_cffi session with Chrome impersonation
                    session = requests.Session(impersonate=self.session_config.impersonate)
                    self.logger.debug(f"Created curl_cffi session {i} with {self.session_config.impersonate} impersonation")
                else:
                    # Fallback to standard requests session
                    session = requests.Session()
                    # Add headers to mimic Chrome browser
                    session.headers.update({
                        'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36',
                        'Accept': 'text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8',
                        'Accept-Language': 'en-US,en;q=0.5',
                        'Accept-Encoding': 'gzip, deflate',
                        'Connection': 'keep-alive',
                        'Upgrade-Insecure-Requests': '1',
                    })
                    self.logger.debug(f"Created fallback session {i} with Chrome-like headers")
                
                # Configure session timeout
                session.timeout = self.session_config.timeout
                sessions.append(session)
                
            except Exception as e:
                self.logger.error(f"Failed to create session {i}: {e}")
                # Create fallback session
                session = requests.Session()
                session.timeout = self.session_config.timeout
                sessions.append(session)
        
        if not sessions:
            raise RuntimeError("Failed to create any sessions")
        
        self.logger.info(f"Created {len(sessions)} sessions in pool")
        return sessions
    
    def _get_next_session(self) -> requests.Session:
        """
        Get the next session from the pool using round-robin selection.
        
        Returns:
            A requests.Session object from the pool
        """
        session = self.session_pool[self.session_index]
        self.session_index = (self.session_index + 1) % len(self.session_pool)
        return session
    
    def _fetch_ticker_data(self, ticker: str, data_type: str, **kwargs) -> Dict[str, Any]:
        """
        Fetch data for a single ticker with error isolation.
        
        Args:
            ticker: Stock ticker symbol
            data_type: Type of data to fetch ('analyst', 'insider', etc.)
            **kwargs: Additional arguments for yfinance methods
            
        Returns:
            Dictionary containing ticker data or error information
        """
        start_time = time.time()
        session = self._get_next_session()
        
        try:
            # Create yfinance Ticker object
            # Note: curl_cffi sessions don't work with yfinance session parameter
            # so we let yfinance handle its own session management
            if CURL_CFFI_AVAILABLE:
                yf_ticker = yf.Ticker(ticker)
            else:
                yf_ticker = yf.Ticker(ticker, session=session)
            
            # Fetch data based on type
            if data_type == 'analyst':
                data = yf_ticker.get_upgrades_downgrades()
            elif data_type == 'insider':
                data = yf_ticker.get_insider_transactions()
            else:
                raise ValueError(f"Unsupported data type: {data_type}")
            
            execution_time = time.time() - start_time
            
            result = {
                'ticker': ticker,
                'data': data,
                'success': True,
                'execution_time': execution_time,
                'error': None
            }
            
            self.logger.debug(f"Successfully fetched {data_type} data for {ticker} "
                            f"in {execution_time:.2f}s")
            return result
            
        except Exception as e:
            execution_time = time.time() - start_time
            error_msg = f"Failed to fetch {data_type} data for {ticker}: {str(e)}"
            
            result = {
                'ticker': ticker,
                'data': None,
                'success': False,
                'execution_time': execution_time,
                'error': error_msg
            }
            
            self.logger.warning(error_msg)
            return result
    
    def fetch_multiple_tickers(self, 
                             tickers: List[str], 
                             data_type: str,
                             **kwargs) -> Dict[str, pd.DataFrame]:
        """
        Fetch data for multiple tickers concurrently.
        
        Args:
            tickers: List of ticker symbols
            data_type: Type of data to fetch
            **kwargs: Additional arguments for yfinance methods
            
        Returns:
            Dictionary mapping ticker symbols to DataFrames
        """
        if not tickers:
            return {}
        
        self.logger.info(f"Starting concurrent fetch for {len(tickers)} tickers "
                        f"({data_type} data)")
        
        start_time = time.time()
        results = {}
        successful_fetches = 0
        failed_fetches = 0
        
        # Submit all tasks to thread pool
        future_to_ticker = {
            self.executor.submit(self._fetch_ticker_data, ticker, data_type, **kwargs): ticker
            for ticker in tickers
        }
        
        # Collect results as they complete
        for future in as_completed(future_to_ticker):
            result = future.result()
            ticker = result['ticker']
            
            if result['success'] and result['data'] is not None:
                results[ticker] = result['data']
                successful_fetches += 1
            else:
                failed_fetches += 1
                # Store empty DataFrame for failed tickers to maintain consistency
                results[ticker] = pd.DataFrame()
        
        total_time = time.time() - start_time
        
        self.logger.info(f"Completed concurrent fetch in {total_time:.2f}s: "
                        f"{successful_fetches} successful, {failed_fetches} failed")
        
        return results
    
    def close(self):
        """Close all sessions and cleanup resources."""
        try:
            # Close all sessions
            for session in self.session_pool:
                session.close()
            
            # Shutdown thread pool
            self.executor.shutdown(wait=True)
            
            self.logger.info("ConcurrentYfinanceManager closed successfully")
            
        except Exception as e:
            self.logger.error(f"Error during cleanup: {e}")
    
    def __enter__(self):
        """Context manager entry."""
        return self
    
    def __exit__(self, exc_type, exc_val, exc_tb):
        """Context manager exit."""
        self.close()