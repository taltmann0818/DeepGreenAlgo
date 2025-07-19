"""
Prediction Processor
===================
Orchestrates the ML prediction to trade execution pipeline.

This module coordinates:
1. Processing ML predictions through the alpha pipeline
2. Generating alpha signals with market data enrichment
3. Executing trades via the portfolio manager
4. Data validation and error handling throughout the pipeline
"""

import pandas as pd
import numpy as np
from typing import Dict, Tuple, Any, Optional
from datetime import datetime
import traceback

# Import existing components
import sys
import os
sys.path.append(os.path.join(os.path.dirname(__file__), '..'))

from Components.alpha_pipeline import AlphaVectorPipeline
from Components.porfolio_manager import PortfolioManagerAgent
from Components.TickerData import TickerData

# Import structured logging and monitoring
from ml_prediction_processor.structured_logger import StructuredLogger, ErrorCategory, get_logger
from ml_prediction_processor.monitoring_alerts import get_alert_manager, AlertManager


class PredictionProcessor:
    """
    Orchestrates the full ML prediction to trade execution pipeline.
    
    This class coordinates the transformation of raw ML predictions into
    executed trades through alpha signal generation and portfolio optimization.
    """
    
    def __init__(
        self,
        polygon_api_key: str = None,
        alpaca_api_key: str = None,
        alpaca_api_secret: str = None,
        paper_trading: bool = True,
        risk_aversion: float = 0.5,
        max_positions: int = 50,
        correlation_id: str = None,
        run_id: str = None
    ):
        """
        Initialize the prediction processor with required API credentials.
        
        Args:
            polygon_api_key: Polygon.io API key for market data
            alpaca_api_key: Alpaca API key for trading
            alpaca_api_secret: Alpaca API secret for trading
            paper_trading: Whether to use paper trading (default: True)
            risk_aversion: Risk aversion parameter for portfolio optimization
            max_positions: Maximum number of long positions to hold
            correlation_id: Correlation ID for request tracing
            run_id: ML run ID for business context
        """
        self.polygon_api_key = polygon_api_key or os.environ.get('POLYGON_API_KEY')
        self.alpaca_api_key = alpaca_api_key or os.environ.get('ALPACA_API_KEY')
        self.alpaca_api_secret = alpaca_api_secret or os.environ.get('ALPACA_API_SECRET')
        self.paper_trading = paper_trading
        self.risk_aversion = risk_aversion
        self.max_positions = max_positions
        
        # Initialize components
        self.alpha_pipeline = None
        self.portfolio_manager = None
        self.data_retriever = None
        
        # Setup structured logging
        self.logger = get_logger(
            name=f"{__name__}.PredictionProcessor",
            correlation_id=correlation_id,
            run_id=run_id
        )
        
        # Setup alert manager
        self.alert_manager = get_alert_manager(
            correlation_id=correlation_id,
            run_id=run_id,
            enable_notifications=True
        )
        
    def _initialize_components(self):
        """Initialize alpha pipeline and portfolio manager if not already done."""
        if not self.alpha_pipeline:
            self.alpha_pipeline = AlphaVectorPipeline(
                polygon_api_key=self.polygon_api_key,
                volume_threshold=1_000_000.0
            )
            
        if not self.portfolio_manager:
            self.portfolio_manager = PortfolioManagerAgent(
                alpaca_api_key=self.alpaca_api_key,
                alpaca_api_secret=self.alpaca_api_secret,
                paper=self.paper_trading,
                risk_aversion=self.risk_aversion
            )
            
        if not self.data_retriever:
            self.data_retriever = TickerData(
                indicator_list=None,
                days=252,
                prediction_mode=True
            )
    
    def _validate_predictions_data(self, predictions_df: pd.DataFrame) -> bool:
        """
        Validate that the predictions DataFrame has required columns and data quality.
        
        Args:
            predictions_df: DataFrame containing ML predictions
            
        Returns:
            bool: True if validation passes, False otherwise
        """
        required_columns = [
            'date', 'Ticker', 'pred_return', 'q_low', 'q_high', 'sigma_daily'
        ]
        
        # Check required columns exist
        missing_cols = [col for col in required_columns if col not in predictions_df.columns]
        if missing_cols:
            self.logger.error(f"Missing required columns in predictions: {missing_cols}")
            return False
            
        # Check for empty DataFrame
        if len(predictions_df) == 0:
            self.logger.error("Predictions DataFrame is empty")
            return False
            
        # Check for null values in critical columns
        critical_nulls = predictions_df[required_columns].isnull().sum()
        if critical_nulls.any():
            self.logger.warning(f"Null values found in predictions: {critical_nulls[critical_nulls > 0].to_dict()}")
            
        # Check data types and ranges
        if not pd.api.types.is_datetime64_any_dtype(predictions_df['date']):
            try:
                predictions_df['date'] = pd.to_datetime(predictions_df['date'])
            except Exception as e:
                self.logger.error(f"Cannot convert date column to datetime: {e}")
                return False
                
        # Check for reasonable prediction ranges
        pred_stats = predictions_df['pred_return'].describe()
        if abs(pred_stats['mean']) > 0.5 or pred_stats['std'] > 1.0:
            self.logger.warning(f"Unusual prediction statistics: mean={pred_stats['mean']:.4f}, std={pred_stats['std']:.4f}")
            
        # Check confidence intervals make sense
        invalid_intervals = (predictions_df['q_high'] <= predictions_df['q_low']).sum()
        if invalid_intervals > 0:
            self.logger.warning(f"Found {invalid_intervals} invalid confidence intervals (q_high <= q_low)")
            
        self.logger.info(f"Predictions validation passed: {len(predictions_df)} records, {predictions_df['Ticker'].nunique()} unique tickers")
        return True
    
    def generate_alpha_signals(self, predictions_df: pd.DataFrame) -> Tuple[Dict, pd.DataFrame]:
        """
        Generate alpha signals from ML predictions using the alpha pipeline.
        
        Args:
            predictions_df: DataFrame containing ML predictions with required columns
            
        Returns:
            Tuple containing:
            - Dict: Alpha signals in format {date: {ticker: alpha_value}}
            - DataFrame: Enriched predictions with alpha signals and factors
            
        Raises:
            ValueError: If predictions data validation fails
            RuntimeError: If alpha signal generation fails
        """
        with self.logger.operation_context(
            "generate_alpha_signals",
            input_records=len(predictions_df),
            unique_tickers=predictions_df['Ticker'].nunique() if 'Ticker' in predictions_df.columns else 0
        ):
            # Validate input data
            if not self._validate_predictions_data(predictions_df):
                self.logger.error(
                    "Predictions data validation failed",
                    error_category=ErrorCategory.VALIDATION_ERROR
                )
                raise ValueError("Predictions data validation failed")
                
            # Initialize components
            self._initialize_components()
            
            try:
                # Generate alpha signals using the alpha pipeline
                alpha_signals, enriched_df = self.alpha_pipeline.run(predictions_df)
                
                # Validate alpha signals output
                if not alpha_signals:
                    self.logger.error(
                        "Alpha pipeline returned empty signals",
                        error_category=ErrorCategory.BUSINESS_LOGIC_ERROR
                    )
                    raise RuntimeError("Alpha pipeline returned empty signals")
                    
                # Log summary statistics and business metrics
                total_signals = sum(len(signals) for signals in alpha_signals.values())
                dates = list(alpha_signals.keys())
                
                # Log business metrics
                self.logger.log_business_metric(
                    "alpha_signals_generated",
                    metric_value=total_signals,
                    metric_type="counter",
                    tags={"pipeline_stage": "alpha_generation"}
                )
                
                self.logger.log_business_metric(
                    "trading_dates_covered",
                    metric_value=len(dates),
                    metric_type="gauge",
                    tags={"pipeline_stage": "alpha_generation"}
                )
                
                self.logger.info(
                    f"Generated {total_signals} alpha signals across {len(dates)} dates",
                    extra_fields={
                        "total_signals": total_signals,
                        "date_count": len(dates),
                        "date_range_start": min(dates) if dates else None,
                        "date_range_end": max(dates) if dates else None
                    }
                )
                
                # Log alpha signal statistics for latest date
                if dates:
                    latest_signals = alpha_signals[max(dates)]
                    signal_values = list(latest_signals.values())
                    if signal_values:
                        signal_stats = {
                            "mean": np.mean(signal_values),
                            "std": np.std(signal_values),
                            "min": min(signal_values),
                            "max": max(signal_values),
                            "count": len(signal_values)
                        }
                        
                        self.logger.info(
                            f"Latest alpha signals statistics",
                            extra_fields={"alpha_signal_stats": signal_stats}
                        )
                        
                        # Log business metric for signal quality
                        self.logger.log_business_metric(
                            "alpha_signal_strength_avg",
                            metric_value=abs(signal_stats["mean"]),
                            metric_type="gauge",
                            tags={"date": str(max(dates))}
                        )
                
                return alpha_signals, enriched_df
                
            except Exception as e:
                # Generate alert for alpha signal generation failure
                self.alert_manager.categorize_and_alert_error(
                    error=e,
                    context={
                        "operation": "generate_alpha_signals",
                        "input_records": len(predictions_df),
                        "unique_tickers": predictions_df['Ticker'].nunique() if 'Ticker' in predictions_df.columns else 0
                    },
                    error_category=ErrorCategory.DATA_PROCESSING_ERROR
                )
                
                self.logger.error(
                    f"Alpha signal generation failed: {str(e)}",
                    error_category=ErrorCategory.DATA_PROCESSING_ERROR,
                    extra_fields={
                        "error_type": type(e).__name__,
                        "traceback": traceback.format_exc()
                    }
                )
                raise RuntimeError(f"Alpha signal generation failed: {str(e)}")
    
    def _get_price_data(self, tickers: list, lookback_days: int = 252) -> Tuple[Dict[str, float], pd.DataFrame]:
        """
        Retrieve current prices and historical price data for given tickers.
        
        Args:
            tickers: List of ticker symbols
            lookback_days: Number of days of historical data to retrieve
            
        Returns:
            Tuple containing:
            - Dict: Current prices {ticker: price}
            - DataFrame: Historical price data for covariance estimation
        """
        self.logger.info(f"Retrieving price data for {len(tickers)} tickers...")
        
        try:
            # Get historical data for all tickers
            price_history_list = []
            current_prices = {}
            
            for ticker in tickers:
                try:
                    # Get OHLC data for this ticker
                    ticker_data = self.data_retriever.get_ohlc_for_ticker(ticker)
                    
                    if ticker_data is not None and len(ticker_data) > 0:
                        # Get current price (most recent close)
                        current_prices[ticker] = float(ticker_data['Close'].iloc[-1])
                        
                        # Add to price history
                        price_series = ticker_data['Close'].copy()
                        price_series.name = ticker
                        price_history_list.append(price_series)
                        
                except Exception as e:
                    self.logger.warning(f"Failed to get price data for {ticker}: {e}")
                    continue
            
            # Combine price history into DataFrame
            if price_history_list:
                price_history = pd.concat(price_history_list, axis=1)
                price_history = price_history.dropna()
            else:
                price_history = pd.DataFrame()
            
            self.logger.info(f"Retrieved price data for {len(current_prices)} tickers")
            self.logger.info(f"Price history shape: {price_history.shape}")
            
            return current_prices, price_history
            
        except Exception as e:
            self.logger.error(f"Price data retrieval failed: {str(e)}")
            raise RuntimeError(f"Price data retrieval failed: {str(e)}")
    
    def _validate_portfolio_manager_connection(self) -> bool:
        """
        Validate that the portfolio manager can connect to required services.
        
        Returns:
            bool: True if connection is valid, False otherwise
        """
        try:
            if not self.portfolio_manager:
                self.logger.error("Portfolio manager not initialized")
                return False
                
            # Test account connection
            account_info = self.portfolio_manager.get_account_info()
            if not account_info or 'portfolio_value' not in account_info:
                self.logger.error("Cannot retrieve account information from portfolio manager")
                return False
                
            self.logger.info(f"Portfolio manager connected - Portfolio value: ${account_info['portfolio_value']:,.2f}")
            return True
            
        except Exception as e:
            self.logger.error(f"Portfolio manager connection validation failed: {str(e)}")
            return False
    
    def _apply_risk_controls(self, alpha_signals: Dict[str, float], price_data: Dict[str, float]) -> Dict[str, float]:
        """
        Apply additional risk controls to alpha signals before trade execution.
        
        Args:
            alpha_signals: Raw alpha signals
            price_data: Current price data
            
        Returns:
            Dict: Risk-adjusted alpha signals
        """
        try:
            # Filter out signals for tickers without valid prices
            valid_signals = {
                ticker: signal for ticker, signal in alpha_signals.items()
                if ticker in price_data and price_data[ticker] > 0
            }
            
            if not valid_signals:
                self.logger.warning("No valid signals after price filtering")
                return {}
            
            # Apply signal strength threshold (only trade strong signals)
            signal_threshold = 0.1  # Minimum absolute signal strength
            strong_signals = {
                ticker: signal for ticker, signal in valid_signals.items()
                if abs(signal) >= signal_threshold
            }
            
            # Limit to top signals by absolute strength
            max_signals = min(self.max_positions, len(strong_signals))
            if max_signals < len(strong_signals):
                sorted_signals = sorted(strong_signals.items(), key=lambda x: abs(x[1]), reverse=True)
                strong_signals = dict(sorted_signals[:max_signals])
            
            self.logger.info(f"Risk controls applied: {len(alpha_signals)} -> {len(valid_signals)} -> {len(strong_signals)} signals")
            return strong_signals
            
        except Exception as e:
            self.logger.error(f"Risk control application failed: {str(e)}")
            return alpha_signals  # Return original signals as fallback
    
    def _execute_trades_with_fallback(self, alpha_signals: Dict[str, float], price_data: Dict[str, float], 
                                    price_history: pd.DataFrame) -> Dict[str, Any]:
        """
        Execute trades with multiple fallback strategies for robustness.
        
        Args:
            alpha_signals: Alpha signals for trading
            price_data: Current price data
            price_history: Historical price data
            
        Returns:
            Dict: Trade execution results with fallback information
        """
        execution_attempts = []
        
        try:
            # Primary execution attempt
            self.logger.info("Attempting primary trade execution...")
            trade_results = self.portfolio_manager.rebalance(
                alpha_signals=alpha_signals,
                price_map=price_data,
                price_history=price_history,
                max_long_positions=self.max_positions
            )
            
            if trade_results:
                execution_attempts.append({
                    'method': 'primary',
                    'status': 'success',
                    'trades': len(trade_results)
                })
                return {
                    'status': 'completed',
                    'method': 'primary',
                    'trades': trade_results,
                    'execution_attempts': execution_attempts
                }
            else:
                execution_attempts.append({
                    'method': 'primary',
                    'status': 'no_trades',
                    'trades': 0
                })
                
        except Exception as e:
            execution_attempts.append({
                'method': 'primary',
                'status': 'failed',
                'error': str(e)
            })
            self.logger.warning(f"Primary trade execution failed: {str(e)}")
        
        # Fallback 1: Reduce position count and try again
        try:
            self.logger.info("Attempting fallback execution with reduced positions...")
            reduced_positions = min(10, len(alpha_signals) // 2)
            if reduced_positions > 0:
                # Take top signals only
                sorted_signals = sorted(alpha_signals.items(), key=lambda x: abs(x[1]), reverse=True)
                reduced_signals = dict(sorted_signals[:reduced_positions])
                
                trade_results = self.portfolio_manager.rebalance(
                    alpha_signals=reduced_signals,
                    price_map=price_data,
                    price_history=price_history,
                    max_long_positions=reduced_positions
                )
                
                if trade_results:
                    execution_attempts.append({
                        'method': 'reduced_positions',
                        'status': 'success',
                        'trades': len(trade_results)
                    })
                    return {
                        'status': 'completed',
                        'method': 'reduced_positions',
                        'trades': trade_results,
                        'execution_attempts': execution_attempts
                    }
                else:
                    execution_attempts.append({
                        'method': 'reduced_positions',
                        'status': 'no_trades',
                        'trades': 0
                    })
                    
        except Exception as e:
            execution_attempts.append({
                'method': 'reduced_positions',
                'status': 'failed',
                'error': str(e)
            })
            self.logger.warning(f"Reduced position fallback failed: {str(e)}")
        
        # Fallback 2: Conservative execution (top 5 signals only)
        try:
            self.logger.info("Attempting conservative fallback execution...")
            if len(alpha_signals) >= 1:
                # Take only top 5 strongest signals
                sorted_signals = sorted(alpha_signals.items(), key=lambda x: abs(x[1]), reverse=True)
                conservative_signals = dict(sorted_signals[:5])
                
                trade_results = self.portfolio_manager.rebalance(
                    alpha_signals=conservative_signals,
                    price_map=price_data,
                    price_history=price_history,
                    max_long_positions=5
                )
                
                if trade_results:
                    execution_attempts.append({
                        'method': 'conservative',
                        'status': 'success',
                        'trades': len(trade_results)
                    })
                    return {
                        'status': 'completed',
                        'method': 'conservative',
                        'trades': trade_results,
                        'execution_attempts': execution_attempts
                    }
                else:
                    execution_attempts.append({
                        'method': 'conservative',
                        'status': 'no_trades',
                        'trades': 0
                    })
                    
        except Exception as e:
            execution_attempts.append({
                'method': 'conservative',
                'status': 'failed',
                'error': str(e)
            })
            self.logger.warning(f"Conservative fallback failed: {str(e)}")
        
        # All execution methods failed
        self.logger.error("All trade execution methods failed")
        return {
            'status': 'failed',
            'error': 'All execution methods failed',
            'trades': {},
            'execution_attempts': execution_attempts
        }
    
    def execute_trades(self, alpha_signals: Dict, price_data: Dict, price_history: pd.DataFrame) -> Dict[str, Any]:
        """
        Execute trades based on alpha signals using the portfolio manager with comprehensive error handling.
        
        Args:
            alpha_signals: Alpha signals from generate_alpha_signals
            price_data: Current price data {ticker: price}
            price_history: Historical price data for risk modeling
            
        Returns:
            Dict containing trade execution results and summary statistics
        """
        with self.logger.operation_context(
            "execute_trades",
            alpha_signal_dates=len(alpha_signals) if alpha_signals else 0,
            price_data_tickers=len(price_data) if price_data else 0
        ):
            # Initialize components
            self._initialize_components()
            
            try:
                # Validate inputs
                if not alpha_signals:
                    self.logger.warning(
                        "No alpha signals provided for trade execution",
                        extra_fields={"validation_result": "no_signals"}
                    )
                    return {'status': 'no_signals', 'trades': {}}
                
                # Get the most recent alpha signals
                latest_date = max(alpha_signals.keys())
                latest_signals = alpha_signals[latest_date]
                
                self.logger.info(
                    f"Using alpha signals from {latest_date} with {len(latest_signals)} tickers",
                    extra_fields={
                        "execution_date": str(latest_date),
                        "signal_count": len(latest_signals),
                        "available_dates": len(alpha_signals)
                    }
                )
                
                # Validate portfolio manager connection
                if not self._validate_portfolio_manager_connection():
                    self.logger.error(
                        "Portfolio manager connection validation failed",
                        error_category=ErrorCategory.EXTERNAL_API_ERROR
                    )
                    return {
                        'status': 'connection_failed',
                        'error': 'Portfolio manager connection validation failed',
                        'trades': {}
                    }
                
                # Apply risk controls
                risk_adjusted_signals = self._apply_risk_controls(latest_signals, price_data)
                
                if not risk_adjusted_signals:
                    self.logger.warning(
                        "No signals passed risk controls",
                        extra_fields={"risk_control_result": "no_tradeable_signals"}
                    )
                    return {'status': 'no_tradeable_signals', 'trades': {}}
                
                self.logger.info(
                    f"Proceeding with {len(risk_adjusted_signals)} risk-adjusted signals",
                    extra_fields={
                        "original_signals": len(latest_signals),
                        "risk_adjusted_signals": len(risk_adjusted_signals),
                        "filter_ratio": len(risk_adjusted_signals) / len(latest_signals) if latest_signals else 0
                    }
                )
                
                # Execute trades with fallback logic
                execution_result = self._execute_trades_with_fallback(
                    risk_adjusted_signals, price_data, price_history
                )
                
                # Enhance execution summary
                execution_summary = {
                    'status': execution_result['status'],
                    'execution_date': latest_date,
                    'total_signals': len(latest_signals),
                    'risk_adjusted_signals': len(risk_adjusted_signals),
                    'execution_method': execution_result.get('method', 'unknown'),
                    'trades_executed': len(execution_result.get('trades', {})),
                    'trades': execution_result.get('trades', {}),
                    'execution_attempts': execution_result.get('execution_attempts', [])
                }
                
                # Log business metrics for trade execution
                if execution_result.get('trades'):
                    trade_results = execution_result['trades']
                    buy_trades = sum(1 for t in trade_results.values() if t.get('side') == 'buy')
                    sell_trades = sum(1 for t in trade_results.values() if t.get('side') == 'sell')
                    
                    # Log business metrics
                    self.logger.log_business_metric(
                        "trades_executed_total",
                        metric_value=len(trade_results),
                        metric_type="counter",
                        tags={"execution_method": execution_result.get('method', 'unknown')}
                    )
                    
                    self.logger.log_business_metric(
                        "buy_trades_executed",
                        metric_value=buy_trades,
                        metric_type="counter",
                        tags={"execution_method": execution_result.get('method', 'unknown')}
                    )
                    
                    self.logger.log_business_metric(
                        "sell_trades_executed",
                        metric_value=sell_trades,
                        metric_type="counter",
                        tags={"execution_method": execution_result.get('method', 'unknown')}
                    )
                    
                    self.logger.info(
                        f"Trade execution completed via {execution_result.get('method', 'unknown')} method",
                        extra_fields={
                            "buy_trades": buy_trades,
                            "sell_trades": sell_trades,
                            "total_trades": len(trade_results),
                            "execution_method": execution_result.get('method', 'unknown')
                        }
                    )
                else:
                    self.logger.info(
                        "No trades executed despite successful processing",
                        extra_fields={"execution_result": "no_trades_generated"}
                    )
                
                return execution_summary
                
            except Exception as e:
                self.logger.error(
                    f"Trade execution failed with unhandled exception: {str(e)}",
                    error_category=ErrorCategory.TRADE_EXECUTION_ERROR,
                    extra_fields={
                        "error_type": type(e).__name__,
                        "traceback": traceback.format_exc()
                    }
                )
                return {
                    'status': 'failed',
                    'error': str(e),
                    'trades': {},
                    'traceback': traceback.format_exc()
                }
    
    def process_predictions(self, predictions_df: pd.DataFrame) -> Dict[str, Any]:
        """
        Execute the complete pipeline from ML predictions to trade execution.
        
        This is the main orchestration method that coordinates:
        1. Alpha signal generation from predictions
        2. Price data retrieval
        3. Trade execution via portfolio optimization
        
        Args:
            predictions_df: DataFrame containing ML predictions
            
        Returns:
            Dict containing complete pipeline results including:
            - Alpha signals generated
            - Trade execution results
            - Pipeline performance metrics
            - Error information if any step fails
        """
        with self.logger.operation_context(
            "process_predictions_pipeline",
            input_predictions=len(predictions_df),
            unique_input_tickers=predictions_df['Ticker'].nunique() if 'Ticker' in predictions_df.columns else 0
        ) as pipeline_logger:
            
            try:
                # Step 1: Generate alpha signals
                pipeline_logger.info("Step 1: Generating alpha signals...")
                alpha_signals, enriched_df = self.generate_alpha_signals(predictions_df)
                
                # Step 2: Get unique tickers from alpha signals
                all_tickers = set()
                for date_signals in alpha_signals.values():
                    all_tickers.update(date_signals.keys())
                all_tickers = list(all_tickers)
                
                pipeline_logger.info(
                    f"Extracted {len(all_tickers)} unique tickers from alpha signals",
                    extra_fields={"unique_tickers_count": len(all_tickers)}
                )
                
                # Step 3: Retrieve price data
                pipeline_logger.info("Step 2: Retrieving price data...")
                with pipeline_logger.operation_context("retrieve_price_data", ticker_count=len(all_tickers)):
                    price_data, price_history = self._get_price_data(all_tickers)
                
                # Log business metrics for price data retrieval
                pipeline_logger.log_business_metric(
                    "price_data_retrieved_tickers",
                    metric_value=len(price_data),
                    metric_type="gauge",
                    tags={"pipeline_stage": "price_retrieval"}
                )
                
                # Step 4: Execute trades
                pipeline_logger.info("Step 3: Executing trades...")
                trade_results = self.execute_trades(alpha_signals, price_data, price_history)
                
                # Compile complete results with enhanced metrics
                complete_results = {
                    'status': 'success',
                    'input_predictions': len(predictions_df),
                    'unique_tickers': len(all_tickers),
                    'price_data_tickers': len(price_data),
                    'alpha_signals': alpha_signals,
                    'enriched_data': enriched_df,
                    'price_data': price_data,
                    'trade_execution': trade_results,
                    'pipeline_metrics': {
                        'total_alpha_signals': sum(len(signals) for signals in alpha_signals.values()),
                        'trading_dates': len(alpha_signals),
                        'successful_price_retrieval_rate': len(price_data) / len(all_tickers) if all_tickers else 0,
                        'trades_executed': trade_results.get('trades_executed', 0)
                    }
                }
                
                # Log final business metrics
                pipeline_logger.log_business_metric(
                    "pipeline_execution_success",
                    metric_value=1,
                    metric_type="counter",
                    tags={"pipeline_status": "success"}
                )
                
                pipeline_logger.log_business_metric(
                    "total_pipeline_predictions_processed",
                    metric_value=len(predictions_df),
                    metric_type="counter",
                    tags={"pipeline_status": "success"}
                )
                
                pipeline_logger.info(
                    "Pipeline completed successfully",
                    extra_fields={
                        "pipeline_summary": complete_results['pipeline_metrics'],
                        "final_status": "success"
                    }
                )
                
                return complete_results
                
            except Exception as e:
                # Log business metrics for pipeline failure
                pipeline_logger.log_business_metric(
                    "pipeline_execution_failure",
                    metric_value=1,
                    metric_type="counter",
                    tags={"pipeline_status": "failed", "error_type": type(e).__name__}
                )
                
                error_results = {
                    'status': 'failed',
                    'error': str(e),
                    'error_type': type(e).__name__,
                    'input_predictions': len(predictions_df),
                    'traceback': traceback.format_exc()
                }
                
                pipeline_logger.error(
                    f"Pipeline failed: {str(e)}",
                    error_category=ErrorCategory.SYSTEM_ERROR,
                    extra_fields={
                        "error_type": type(e).__name__,
                        "input_predictions": len(predictions_df),
                        "pipeline_stage": "unknown"
                    }
                )
                
                return error_results


# Example usage and testing
if __name__ == "__main__":
    # Create sample prediction data for testing
    sample_predictions = pd.DataFrame({
        'date': pd.to_datetime(['2025-01-16'] * 3),
        'Ticker': ['AAPL', 'MSFT', 'GOOGL'],
        'pred_return': [0.012, 0.008, 0.015],
        'q_low': [0.005, 0.003, 0.008],
        'q_high': [0.020, 0.015, 0.025],
        'sigma_daily': [0.018, 0.016, 0.022],
        'Close': [150.0, 280.0, 2800.0]  # Sample closing prices
    })
    
    # Initialize processor
    processor = PredictionProcessor(paper_trading=True)
    
    # Run pipeline
    results = processor.process_predictions(sample_predictions)
    
    print("Pipeline Results:")
    print(f"Status: {results['status']}")
    print(f"Processing Time: {results.get('processing_time_seconds', 0):.2f} seconds")
    if results['status'] == 'success':
        print(f"Trades Executed: {results['trade_execution'].get('trades_executed', 0)}")
    else:
        print(f"Error: {results.get('error', 'Unknown error')}")