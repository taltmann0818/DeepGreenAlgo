"""
Integration Tests for End-to-End Pipeline
=========================================

This module contains comprehensive integration tests for the complete ML prediction
to trade execution pipeline, including error recovery scenarios and full workflow validation.

Tests cover:
- Complete pipeline execution with sample prediction data
- Error recovery scenarios at different pipeline stages
- Data flow validation between components
- Performance and timing validation
- Resource cleanup verification
"""

import unittest
from unittest.mock import Mock, patch, MagicMock, call
import pandas as pd
import numpy as np
import json
import os
import io
from datetime import datetime, timedelta
from typing import Dict, Any, List
import azure.functions as func

# Import the modules we want to test
import sys
import importlib.util

# Add the current directory to the path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

# Import the main components
try:
    # Import main function
    spec = importlib.util.spec_from_file_location("ml_prediction_processor", os.path.join(current_dir, "__init__.py"))
    ml_prediction_processor = importlib.util.module_from_spec(spec)
    sys.modules["ml_prediction_processor"] = ml_prediction_processor
    spec.loader.exec_module(ml_prediction_processor)
    
    main = ml_prediction_processor.main
    _execute_full_pipeline = ml_prediction_processor._execute_full_pipeline
    
    # Import supporting components
    from blob_storage_manager import BlobStorageManager
    from prediction_processor import PredictionProcessor
    from trade_logger import TradeLogger
    
except ImportError as e:
    print(f"Warning: Could not import integration test modules: {e}")
    print("Creating mock components for testing...")
    
    # Create mock components for testing
    def main(event):
        return func.HttpResponse("Integration test response", status_code=200)
    
    def _execute_full_pipeline(run_id, storage_location, container_name, blob_path, correlation_id, config):
        return {
            'success': True,
            'summary': {
                'predictions_processed': 100,
                'alpha_signals_generated': 50,
                'trades_executed': 25,
                'total_trade_value': 50000.0,
                'successful_trades': 24,
                'failed_trades': 1
            }
        }
    
    class BlobStorageManager:
        def download_predictions(self, run_id, container_name, blob_path=None):
            return pd.DataFrame({
                'date': pd.date_range('2025-01-01', periods=100, freq='D'),
                'Ticker': ['AAPL', 'GOOGL', 'MSFT'] * 34,
                'pred_return': np.random.normal(0.02, 0.05, 100),
                'q_low': np.random.normal(-0.05, 0.02, 100),
                'q_high': np.random.normal(0.05, 0.02, 100),
                'sigma_daily': np.random.uniform(0.01, 0.03, 100)
            })
        
        def cleanup_run_files(self, run_id, container_name, file_list=None):
            return {'success_count': 5, 'failure_count': 0, 'files_deleted': ['file1', 'file2']}
    
    class PredictionProcessor:
        def __init__(self, **kwargs):
            pass
        
        def process_predictions(self, predictions_df):
            return {'status': 'completed', 'trades_executed': 25}
    
    class TradeLogger:
        def __init__(self, **kwargs):
            pass
        
        def log_trade_execution(self, trade_data, alpha_data, predictions_data):
            return True


class TestEndToEndPipelineExecution(unittest.TestCase):
    """Test cases for complete end-to-end pipeline execution."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        # Create sample EventGrid event
        self.sample_event_data = {
            'runId': 'integration-test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/integration-test-run-12345/predictions.parquet',
            'experimentName': 'ml-prediction-integration-test',
            'runType': 'BatchInference'
        }
        
        self.mock_event = Mock(spec=func.EventGridEvent)
        self.mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        self.mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/integration-test-run-12345"
        self.mock_event.event_time = datetime.utcnow()
        self.mock_event.id = "integration-test-correlation-id"
        self.mock_event.get_json.return_value = self.sample_event_data
        
        # Create sample predictions data
        self.sample_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=100, freq='D'),
            'Ticker': (['AAPL'] * 25 + ['GOOGL'] * 25 + ['MSFT'] * 25 + ['TSLA'] * 25),
            'pred_return': np.random.normal(0.02, 0.05, 100),
            'q_low': np.random.normal(-0.05, 0.02, 100),
            'q_high': np.random.normal(0.05, 0.02, 100),
            'sigma_daily': np.random.uniform(0.01, 0.03, 100)
        })
        
        # Set up environment variables for testing
        self.test_env = {
            'BLOB_NAME': 'teststorageaccount',
            'BLOB_KEY': 'dGVzdGtleQ==',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890',
            'BLOB_CONTAINER': 'ml-outputs',
            'ALPACA_PAPER_TRADING': 'true'
        }
        
        # Store original environment and set test environment
        self.original_env = os.environ.copy()
        os.environ.clear()
        os.environ.update(self.test_env)
    
    def tearDown(self):
        """Clean up after each test method."""
        # Restore original environment
        os.environ.clear()
        os.environ.update(self.original_env)
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_complete_pipeline_success(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test successful execution of the complete pipeline from EventGrid to trade logging."""
        # Set up mocks for successful pipeline execution
        
        # Mock BlobStorageManager
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = self.sample_predictions
        mock_blob_manager.cleanup_run_files.return_value = {
            'success_count': 3,
            'failure_count': 0,
            'files_deleted': ['predictions.parquet', 'data.csv', 'model.pkl']
        }
        
        # Mock PredictionProcessor
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        
        # Mock alpha signals generation
        sample_alpha_signals = {
            datetime(2025, 1, 15): {
                'AAPL': 0.05,
                'GOOGL': 0.03,
                'MSFT': 0.04,
                'TSLA': 0.02
            }
        }
        enriched_predictions = self.sample_predictions.copy()
        enriched_predictions['alpha_signal'] = np.random.normal(0.03, 0.02, 100)
        
        mock_processor.generate_alpha_signals.return_value = (sample_alpha_signals, enriched_predictions)
        
        # Mock trade execution
        sample_trade_results = {
            'status': 'completed',
            'execution_date': datetime(2025, 1, 15),
            'trades_executed': 4,
            'trades': {
                'AAPL': {'side': 'buy', 'qty': 100, 'price': 150.0, 'order_id': 'order_1'},
                'GOOGL': {'side': 'buy', 'qty': 50, 'price': 2800.0, 'order_id': 'order_2'},
                'MSFT': {'side': 'sell', 'qty': 75, 'price': 420.0, 'order_id': 'order_3'},
                'TSLA': {'side': 'buy', 'qty': 25, 'price': 800.0, 'order_id': 'order_4'}
            }
        }
        mock_processor.execute_trades.return_value = sample_trade_results
        
        # Mock TradeLogger
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.return_value = True
        
        # Execute the main function
        response = main(self.mock_event)
        
        # Verify successful response
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'success')
        self.assertIn('pipeline_summary', response_data)
        
        # Verify component interactions
        mock_blob_manager.download_predictions.assert_called_once()
        mock_processor.generate_alpha_signals.assert_called_once()
        mock_processor.execute_trades.assert_called_once()
        mock_logger.log_trade_execution.assert_called_once()
        mock_blob_manager.cleanup_run_files.assert_called_once()
        
        # Verify data flow between components
        # Check that predictions were passed to alpha generation
        alpha_call_args = mock_processor.generate_alpha_signals.call_args[0]
        self.assertIsInstance(alpha_call_args[0], pd.DataFrame)
        self.assertEqual(len(alpha_call_args[0]), 100)
        
        # Check that alpha signals were passed to trade execution
        trade_call_args = mock_processor.execute_trades.call_args[0]
        self.assertIsInstance(trade_call_args[0], dict)
        self.assertIn(datetime(2025, 1, 15), trade_call_args[0])
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_pipeline_with_large_dataset(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test pipeline execution with large prediction dataset."""
        # Create large dataset (1000 predictions across 50 tickers)
        large_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=1000, freq='H'),
            'Ticker': np.random.choice(['AAPL', 'GOOGL', 'MSFT', 'TSLA', 'AMZN'] * 10, 1000),
            'pred_return': np.random.normal(0.02, 0.05, 1000),
            'q_low': np.random.normal(-0.05, 0.02, 1000),
            'q_high': np.random.normal(0.05, 0.02, 1000),
            'sigma_daily': np.random.uniform(0.01, 0.03, 1000)
        })
        
        # Set up mocks
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = large_predictions
        mock_blob_manager.cleanup_run_files.return_value = {'success_count': 5, 'failure_count': 0}
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        
        # Mock alpha signals for large dataset
        large_alpha_signals = {
            datetime(2025, 1, 15): {f'TICKER_{i}': np.random.normal(0.03, 0.02) for i in range(50)}
        }
        mock_processor.generate_alpha_signals.return_value = (large_alpha_signals, large_predictions)
        mock_processor.execute_trades.return_value = {
            'status': 'completed',
            'trades_executed': 50,
            'trades': {f'TICKER_{i}': {'side': 'buy', 'qty': 100} for i in range(50)}
        }
        
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.return_value = True
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify successful handling of large dataset
        self.assertEqual(response.status_code, 200)
        
        # Verify that large dataset was processed
        alpha_call_args = mock_processor.generate_alpha_signals.call_args[0]
        self.assertEqual(len(alpha_call_args[0]), 1000)
        
        # Verify performance metrics are reasonable (should complete within reasonable time)
        response_data = json.loads(response.get_body().decode())
        self.assertIn('execution_time_seconds', response_data)
        # In a real test, we might assert execution_time < some_threshold
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_pipeline_timing_and_performance(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test pipeline execution timing and performance metrics."""
        # Set up mocks with realistic delays
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = self.sample_predictions
        mock_blob_manager.cleanup_run_files.return_value = {'success_count': 2, 'failure_count': 0}
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        mock_processor.generate_alpha_signals.return_value = ({}, self.sample_predictions)
        mock_processor.execute_trades.return_value = {'status': 'completed', 'trades_executed': 0}
        
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.return_value = True
        
        # Record start time
        start_time = datetime.utcnow()
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Record end time
        end_time = datetime.utcnow()
        execution_time = (end_time - start_time).total_seconds()
        
        # Verify response includes timing information
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertIn('execution_time_seconds', response_data)
        
        # Verify execution time is reasonable (should be less than 30 seconds for mocked components)
        self.assertLess(execution_time, 30.0)
        
        # Verify that timing is tracked in response
        reported_time = response_data['execution_time_seconds']
        self.assertIsInstance(reported_time, (int, float))
        self.assertGreater(reported_time, 0)


class TestPipelineErrorRecovery(unittest.TestCase):
    """Test cases for error recovery scenarios at different pipeline stages."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.mock_event = Mock(spec=func.EventGridEvent)
        self.mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        self.mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/error-test-run"
        self.mock_event.event_time = datetime.utcnow()
        self.mock_event.id = "error-test-correlation-id"
        self.mock_event.get_json.return_value = {
            'runId': 'error-test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/error-test-run-12345/predictions.parquet'
        }
        
        # Set up test environment
        self.test_env = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        self.original_env = os.environ.copy()
        os.environ.clear()
        os.environ.update(self.test_env)
    
    def tearDown(self):
        """Clean up after each test method."""
        os.environ.clear()
        os.environ.update(self.original_env)
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_blob_download_failure_recovery(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test recovery when blob download fails."""
        # Set up blob manager to fail
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.side_effect = Exception("Blob not found")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        self.assertIn('error', response_data)
        
        # Verify that downstream components were not called
        mock_prediction_processor_class.assert_not_called()
        mock_trade_logger_class.assert_not_called()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_alpha_generation_failure_recovery(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test recovery when alpha signal generation fails."""
        # Set up successful blob download
        sample_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=10, freq='D'),
            'Ticker': ['AAPL'] * 10,
            'pred_return': np.random.normal(0.02, 0.05, 10),
            'q_low': np.random.normal(-0.05, 0.02, 10),
            'q_high': np.random.normal(0.05, 0.02, 10),
            'sigma_daily': np.random.uniform(0.01, 0.03, 10)
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = sample_predictions
        
        # Set up alpha generation to fail
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        mock_processor.generate_alpha_signals.side_effect = RuntimeError("Alpha pipeline failed")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        
        # Verify blob download was attempted
        mock_blob_manager.download_predictions.assert_called_once()
        
        # Verify alpha generation was attempted
        mock_processor.generate_alpha_signals.assert_called_once()
        
        # Verify trade execution was not attempted
        mock_processor.execute_trades.assert_not_called()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_trade_execution_failure_recovery(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test recovery when trade execution fails."""
        # Set up successful components up to trade execution
        sample_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=10, freq='D'),
            'Ticker': ['AAPL'] * 10,
            'pred_return': np.random.normal(0.02, 0.05, 10),
            'q_low': np.random.normal(-0.05, 0.02, 10),
            'q_high': np.random.normal(0.05, 0.02, 10),
            'sigma_daily': np.random.uniform(0.01, 0.03, 10)
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = sample_predictions
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        mock_processor.generate_alpha_signals.return_value = ({datetime(2025, 1, 15): {'AAPL': 0.05}}, sample_predictions)
        
        # Set up trade execution to fail
        mock_processor.execute_trades.side_effect = Exception("Trade execution failed")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        
        # Verify components were called in order
        mock_blob_manager.download_predictions.assert_called_once()
        mock_processor.generate_alpha_signals.assert_called_once()
        mock_processor.execute_trades.assert_called_once()
        
        # Verify trade logging was not attempted
        mock_trade_logger_class.assert_not_called()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_logging_failure_recovery(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test recovery when trade logging fails."""
        # Set up successful components up to logging
        sample_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=10, freq='D'),
            'Ticker': ['AAPL'] * 10,
            'pred_return': np.random.normal(0.02, 0.05, 10),
            'q_low': np.random.normal(-0.05, 0.02, 10),
            'q_high': np.random.normal(0.05, 0.02, 10),
            'sigma_daily': np.random.uniform(0.01, 0.03, 10)
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = sample_predictions
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        mock_processor.generate_alpha_signals.return_value = ({datetime(2025, 1, 15): {'AAPL': 0.05}}, sample_predictions)
        mock_processor.execute_trades.return_value = {
            'status': 'completed',
            'trades_executed': 1,
            'trades': {'AAPL': {'side': 'buy', 'qty': 100}}
        }
        
        # Set up logging to fail
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.side_effect = Exception("SQL logging failed")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        
        # Verify all components were called
        mock_blob_manager.download_predictions.assert_called_once()
        mock_processor.generate_alpha_signals.assert_called_once()
        mock_processor.execute_trades.assert_called_once()
        mock_logger.log_trade_execution.assert_called_once()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_partial_failure_with_cleanup(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test that cleanup still occurs even when pipeline fails."""
        # Set up blob manager with successful download but failed cleanup
        sample_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=5, freq='D'),
            'Ticker': ['AAPL'] * 5,
            'pred_return': np.random.normal(0.02, 0.05, 5),
            'q_low': np.random.normal(-0.05, 0.02, 5),
            'q_high': np.random.normal(0.05, 0.02, 5),
            'sigma_daily': np.random.uniform(0.01, 0.03, 5)
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = sample_predictions
        mock_blob_manager.cleanup_run_files.return_value = {
            'success_count': 1,
            'failure_count': 1,
            'files_deleted': ['predictions.parquet'],
            'files_failed': [{'file_path': 'data.csv', 'error': 'Access denied'}]
        }
        
        # Set up processor to fail at alpha generation
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        mock_processor.generate_alpha_signals.side_effect = Exception("Alpha generation failed")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        
        # Verify cleanup was still attempted despite the failure
        mock_blob_manager.cleanup_run_files.assert_called_once()


class TestPipelineDataValidation(unittest.TestCase):
    """Test cases for data validation throughout the pipeline."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.test_env = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        self.original_env = os.environ.copy()
        os.environ.clear()
        os.environ.update(self.test_env)
        
        self.mock_event = Mock(spec=func.EventGridEvent)
        self.mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        self.mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/validation-test-run"
        self.mock_event.event_time = datetime.utcnow()
        self.mock_event.id = "validation-test-correlation-id"
        self.mock_event.get_json.return_value = {
            'runId': 'validation-test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/validation-test-run-12345/predictions.parquet'
        }
    
    def tearDown(self):
        """Clean up after each test method."""
        os.environ.clear()
        os.environ.update(self.original_env)
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_invalid_predictions_data_handling(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test handling of invalid predictions data."""
        # Create invalid predictions data (missing required columns)
        invalid_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=10, freq='D'),
            'Symbol': ['AAPL'] * 10,  # Wrong column name (should be 'Ticker')
            'prediction': np.random.normal(0.02, 0.05, 10)  # Wrong column name (should be 'pred_return')
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = invalid_predictions
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        # Processor should fail validation
        mock_processor.generate_alpha_signals.side_effect = ValueError("Missing required columns")
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify error response
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        
        # Verify validation was attempted
        mock_processor.generate_alpha_signals.assert_called_once()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_empty_predictions_data_handling(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test handling of empty predictions data."""
        # Create empty predictions DataFrame
        empty_predictions = pd.DataFrame(columns=['date', 'Ticker', 'pred_return', 'q_low', 'q_high', 'sigma_daily'])
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = empty_predictions
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        # Processor should handle empty data gracefully
        mock_processor.generate_alpha_signals.return_value = ({}, empty_predictions)
        mock_processor.execute_trades.return_value = {'status': 'no_signals', 'trades_executed': 0}
        
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.return_value = True
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify successful handling of empty data
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'success')
        
        # Verify components handled empty data appropriately
        mock_processor.generate_alpha_signals.assert_called_once()
        mock_processor.execute_trades.assert_called_once()
    
    @patch('ml_prediction_processor.BlobStorageManager')
    @patch('ml_prediction_processor.PredictionProcessor')
    @patch('ml_prediction_processor.TradeLogger')
    def test_data_quality_validation(self, mock_trade_logger_class, mock_prediction_processor_class, mock_blob_manager_class):
        """Test validation of data quality throughout the pipeline."""
        # Create predictions with some data quality issues
        problematic_predictions = pd.DataFrame({
            'date': pd.date_range('2025-01-01', periods=20, freq='D'),
            'Ticker': ['AAPL'] * 10 + [''] * 5 + ['GOOGL'] * 5,  # Some empty tickers
            'pred_return': [np.nan] * 5 + list(np.random.normal(0.02, 0.05, 15)),  # Some NaN values
            'q_low': np.random.normal(-0.05, 0.02, 20),
            'q_high': np.random.normal(0.05, 0.02, 20),
            'sigma_daily': np.random.uniform(0.01, 0.03, 20)
        })
        
        mock_blob_manager = Mock()
        mock_blob_manager_class.return_value = mock_blob_manager
        mock_blob_manager.download_predictions.return_value = problematic_predictions
        
        mock_processor = Mock()
        mock_prediction_processor_class.return_value = mock_processor
        
        # Processor should clean and validate data
        cleaned_predictions = problematic_predictions.dropna().query("Ticker != ''")
        mock_processor.generate_alpha_signals.return_value = ({datetime(2025, 1, 15): {'AAPL': 0.05, 'GOOGL': 0.03}}, cleaned_predictions)
        mock_processor.execute_trades.return_value = {
            'status': 'completed',
            'trades_executed': 2,
            'trades': {'AAPL': {'side': 'buy'}, 'GOOGL': {'side': 'sell'}}
        }
        
        mock_logger = Mock()
        mock_trade_logger_class.return_value = mock_logger
        mock_logger.log_trade_execution.return_value = True
        
        # Execute pipeline
        response = main(self.mock_event)
        
        # Verify successful handling despite data quality issues
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'success')
        
        # Verify data was processed (should have fewer records after cleaning)
        alpha_call_args = mock_processor.generate_alpha_signals.call_args[0]
        processed_df = alpha_call_args[0]
        self.assertLess(len(processed_df), 20)  # Should be less than original due to cleaning


if __name__ == '__main__':
    unittest.main()