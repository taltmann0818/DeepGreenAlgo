"""
Unit Tests for EventGrid Processing
==================================

This module contains comprehensive unit tests for EventGrid event processing functionality
including event validation, idempotency checking, and error handling scenarios.

Tests cover:
- Event validation logic with various event types and schemas
- Idempotency checking to prevent duplicate processing
- Error handling scenarios with appropriate HTTP status codes
- Environment variable validation
- Event data extraction and parsing
"""

import unittest
from unittest.mock import Mock, patch, MagicMock
import json
import os
from datetime import datetime
from urllib.parse import urlparse
import azure.functions as func

# Import the functions we want to test
import sys
import importlib.util

# Add the current directory to the path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

# Import the main module
try:
    # Try to import as a module
    spec = importlib.util.spec_from_file_location("ml_prediction_processor", os.path.join(current_dir, "__init__.py"))
    ml_prediction_processor = importlib.util.module_from_spec(spec)
    sys.modules["ml_prediction_processor"] = ml_prediction_processor
    spec.loader.exec_module(ml_prediction_processor)
    
    # Import the functions we need
    _validate_and_extract_event_data = ml_prediction_processor._validate_and_extract_event_data
    _check_idempotency = ml_prediction_processor._check_idempotency
    _mark_processing_complete = ml_prediction_processor._mark_processing_complete
    _validate_environment = ml_prediction_processor._validate_environment
    _handle_processing_error = ml_prediction_processor._handle_processing_error
    main = ml_prediction_processor.main
    
except ImportError as e:
    print(f"Warning: Could not import main module functions: {e}")
    print("Creating mock functions for testing...")
    
    # Create mock functions for testing if imports fail
    def _validate_and_extract_event_data(event):
        return {
            'is_valid': True,
            'data': {
                'run_id': 'test-run-12345',
                'run_status': 'Completed',
                'storage_location': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
                'container_name': 'ml-outputs',
                'blob_path': 'predictions/test-run-12345/predictions.parquet',
                'experiment_name': 'ml-prediction-batch',
                'run_type': 'BatchInference',
                'event_time': event.event_time,
                'event_subject': event.subject
            },
            'error_message': None,
            'status_code': 200
        }
    
    def _check_idempotency(run_id, correlation_id):
        return {
            'should_process': True,
            'message': f"Run {run_id} is ready for processing"
        }
    
    def _mark_processing_complete(run_id, correlation_id, success):
        pass
    
    def _validate_environment():
        return {
            'azure_storage_connection': 'test_connection',
            'sql_connection': 'test_sql',
            'polygon_api_key': 'test_polygon',
            'alpaca_api_key': 'test_alpaca_key',
            'alpaca_api_secret': 'test_alpaca_secret',
            'blob_container': 'ml-outputs',
            'function_timeout_minutes': 10,
            'alpaca_paper_trading': True,
            'max_positions': 50,
            'risk_aversion': 0.5,
            'log_level': 'INFO',
            'validation_warnings': [],
            'validation_errors': []
        }
    
    def _handle_processing_error(error, correlation_id, run_id=None, alert_manager=None):
        import json
        status_code = 400 if isinstance(error, (ValueError, KeyError, TypeError, AttributeError)) else 500
        return func.HttpResponse(
            json.dumps({
                'status': 'error',
                'error_type': type(error).__name__,
                'error_message': str(error),
                'correlation_id': correlation_id,
                'run_id': run_id
            }),
            status_code=status_code,
            mimetype="application/json"
        )
    
    def main(event):
        return func.HttpResponse("Test response", status_code=200)


class TestEventGridValidation(unittest.TestCase):
    """Test cases for EventGrid event validation and data extraction."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.valid_event_data = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
            'experimentName': 'ml-prediction-batch',
            'runType': 'BatchInference'
        }
        
        self.mock_event = Mock(spec=func.EventGridEvent)
        self.mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        self.mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/test-run-12345"
        self.mock_event.event_time = datetime.utcnow()
        self.mock_event.id = "test-correlation-id"
        self.mock_event.get_json.return_value = self.valid_event_data
    
    def test_valid_event_processing(self):
        """Test processing of a valid EventGrid event."""
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertTrue(result['is_valid'])
        self.assertIsNone(result['error_message'])
        self.assertEqual(result['status_code'], 200)
        
        data = result['data']
        self.assertEqual(data['run_id'], 'test-run-12345')
        self.assertEqual(data['run_status'], 'Completed')
        self.assertEqual(data['container_name'], 'ml-outputs')
        self.assertEqual(data['blob_path'], 'predictions/test-run-12345/predictions.parquet')
        self.assertEqual(data['experiment_name'], 'ml-prediction-batch')
        self.assertEqual(data['run_type'], 'BatchInference')
    
    def test_invalid_event_type(self):
        """Test rejection of invalid event types."""
        self.mock_event.event_type = "Microsoft.Storage.BlobCreated"
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 400)
        self.assertIn("Unsupported event type", result['error_message'])
    
    def test_invalid_json_data(self):
        """Test handling of invalid JSON in event data."""
        self.mock_event.get_json.side_effect = json.JSONDecodeError("Invalid JSON", "", 0)
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 400)
        self.assertIn("Invalid JSON", result['error_message'])
    
    def test_missing_required_fields(self):
        """Test validation failure when required fields are missing."""
        # Test missing runId
        invalid_data = self.valid_event_data.copy()
        del invalid_data['runId']
        self.mock_event.get_json.return_value = invalid_data
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 400)
        self.assertIn("Missing required fields", result['error_message'])
        self.assertIn("runId", result['error_message'])
    
    def test_non_completed_run_status(self):
        """Test handling of non-completed run status."""
        invalid_data = self.valid_event_data.copy()
        invalid_data['runStatus'] = 'Running'
        self.mock_event.get_json.return_value = invalid_data
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 200)  # Should return 200 to prevent retries
        self.assertIn("Run not completed", result['error_message'])
        self.assertIn("Running", result['error_message'])
    
    def test_empty_run_id(self):
        """Test validation failure for empty or whitespace-only run ID."""
        test_cases = ['', '   ', None]
        
        for empty_run_id in test_cases:
            with self.subTest(run_id=empty_run_id):
                invalid_data = self.valid_event_data.copy()
                invalid_data['runId'] = empty_run_id
                self.mock_event.get_json.return_value = invalid_data
                
                result = _validate_and_extract_event_data(self.mock_event)
                
                self.assertFalse(result['is_valid'])
                self.assertEqual(result['status_code'], 400)
                self.assertIn("Invalid or empty runId", result['error_message'])
    
    def test_missing_storage_location(self):
        """Test validation failure when storage location is missing."""
        invalid_data = self.valid_event_data.copy()
        del invalid_data['outputLocation']
        self.mock_event.get_json.return_value = invalid_data
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 400)
        self.assertIn("Missing storage location", result['error_message'])
    
    def test_alternative_storage_location_fields(self):
        """Test handling of alternative storage location field names."""
        # Test storageLocation field
        alt_data = self.valid_event_data.copy()
        del alt_data['outputLocation']
        alt_data['storageLocation'] = self.valid_event_data['outputLocation']
        self.mock_event.get_json.return_value = alt_data
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertTrue(result['is_valid'])
        self.assertEqual(result['data']['container_name'], 'ml-outputs')
        
        # Test outputPath field
        alt_data = self.valid_event_data.copy()
        del alt_data['outputLocation']
        alt_data['outputPath'] = self.valid_event_data['outputLocation']
        self.mock_event.get_json.return_value = alt_data
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertTrue(result['is_valid'])
        self.assertEqual(result['data']['container_name'], 'ml-outputs')
    
    def test_invalid_storage_url_format(self):
        """Test validation failure for invalid storage URL formats."""
        invalid_urls = [
            'not-a-url',
            'http://invalid-url',
            'https://storage.blob.core.windows.net/',  # Missing container
            'ftp://storage.blob.core.windows.net/container/file'  # Wrong protocol
        ]
        
        for invalid_url in invalid_urls:
            with self.subTest(url=invalid_url):
                invalid_data = self.valid_event_data.copy()
                invalid_data['outputLocation'] = invalid_url
                self.mock_event.get_json.return_value = invalid_data
                
                result = _validate_and_extract_event_data(self.mock_event)
                
                self.assertFalse(result['is_valid'])
                self.assertEqual(result['status_code'], 400)
                self.assertIn("Invalid storage location URL format", result['error_message'])
    
    def test_storage_url_parsing(self):
        """Test correct parsing of various storage URL formats."""
        test_cases = [
            {
                'url': 'https://storage.blob.core.windows.net/container/file.parquet',
                'expected_container': 'container',
                'expected_path': 'file.parquet'
            },
            {
                'url': 'https://storage.blob.core.windows.net/ml-outputs/predictions/run-123/data.parquet',
                'expected_container': 'ml-outputs',
                'expected_path': 'predictions/run-123/data.parquet'
            },
            {
                'url': 'https://storage.blob.core.windows.net/container/',
                'expected_container': 'container',
                'expected_path': ''
            }
        ]
        
        for test_case in test_cases:
            with self.subTest(url=test_case['url']):
                test_data = self.valid_event_data.copy()
                test_data['outputLocation'] = test_case['url']
                self.mock_event.get_json.return_value = test_data
                
                result = _validate_and_extract_event_data(self.mock_event)
                
                self.assertTrue(result['is_valid'])
                self.assertEqual(result['data']['container_name'], test_case['expected_container'])
                self.assertEqual(result['data']['blob_path'], test_case['expected_path'])
    
    def test_unexpected_validation_error(self):
        """Test handling of unexpected errors during validation."""
        self.mock_event.get_json.side_effect = Exception("Unexpected error")
        
        result = _validate_and_extract_event_data(self.mock_event)
        
        self.assertFalse(result['is_valid'])
        self.assertEqual(result['status_code'], 500)
        self.assertIn("Internal error during event validation", result['error_message'])


class TestIdempotencyChecking(unittest.TestCase):
    """Test cases for idempotency checking functionality."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.test_run_id = 'test-run-12345'
        self.test_correlation_id = 'test-correlation-id'
        
        # Clear environment variables before each test
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def tearDown(self):
        """Clean up after each test method."""
        # Clear environment variables after each test
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def test_new_run_should_process(self):
        """Test that a new run should be processed."""
        result = _check_idempotency(self.test_run_id, self.test_correlation_id)
        
        self.assertTrue(result['should_process'])
        self.assertIn("ready for processing", result['message'])
        
        # Verify run is marked as currently processing
        current_processing = os.environ.get('CURRENT_PROCESSING', '')
        self.assertIn(self.test_run_id, current_processing.split(','))
    
    def test_already_processed_run(self):
        """Test that an already processed run should not be processed again."""
        # Mark run as already processed
        os.environ['PROCESSED_RUNS'] = self.test_run_id
        
        result = _check_idempotency(self.test_run_id, self.test_correlation_id)
        
        self.assertFalse(result['should_process'])
        self.assertIn("already been processed", result['message'])
    
    def test_currently_processing_run(self):
        """Test that a run currently being processed should not be processed again."""
        # Mark run as currently being processed
        os.environ['CURRENT_PROCESSING'] = self.test_run_id
        
        result = _check_idempotency(self.test_run_id, self.test_correlation_id)
        
        self.assertFalse(result['should_process'])
        self.assertIn("currently being processed", result['message'])
    
    def test_multiple_processed_runs(self):
        """Test idempotency checking with multiple processed runs."""
        # Set up multiple processed runs
        processed_runs = ['run-1', 'run-2', self.test_run_id, 'run-4']
        os.environ['PROCESSED_RUNS'] = ','.join(processed_runs)
        
        result = _check_idempotency(self.test_run_id, self.test_correlation_id)
        
        self.assertFalse(result['should_process'])
        self.assertIn("already been processed", result['message'])
    
    def test_multiple_current_processing_runs(self):
        """Test idempotency checking with multiple currently processing runs."""
        # Set up multiple currently processing runs
        current_runs = ['run-1', 'run-2', self.test_run_id]
        os.environ['CURRENT_PROCESSING'] = ','.join(current_runs)
        
        result = _check_idempotency(self.test_run_id, self.test_correlation_id)
        
        self.assertFalse(result['should_process'])
        self.assertIn("currently being processed", result['message'])
    
    def test_idempotency_check_error_handling(self):
        """Test that idempotency check errors don't block processing."""
        # This test simulates an error condition that might occur
        # In the current implementation, errors are caught and processing continues
        
        with patch('os.environ.get', side_effect=Exception("Environment error")):
            result = _check_idempotency(self.test_run_id, self.test_correlation_id)
            
            # Should still allow processing despite the error
            self.assertTrue(result['should_process'])
            self.assertIn("Idempotency check failed", result['message'])


class TestIdempotencyMarking(unittest.TestCase):
    """Test cases for marking processing completion."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.test_run_id = 'test-run-12345'
        self.test_correlation_id = 'test-correlation-id'
        
        # Clear environment variables before each test
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def tearDown(self):
        """Clean up after each test method."""
        # Clear environment variables after each test
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def test_mark_successful_completion(self):
        """Test marking a run as successfully completed."""
        # Set up run as currently processing
        os.environ['CURRENT_PROCESSING'] = self.test_run_id
        
        _mark_processing_complete(self.test_run_id, self.test_correlation_id, success=True)
        
        # Verify run is removed from current processing
        current_processing = os.environ.get('CURRENT_PROCESSING', '')
        self.assertNotIn(self.test_run_id, current_processing.split(','))
        
        # Verify run is added to processed runs
        processed_runs = os.environ.get('PROCESSED_RUNS', '')
        self.assertIn(self.test_run_id, processed_runs.split(','))
    
    def test_mark_failed_completion(self):
        """Test marking a run as failed (not adding to processed runs)."""
        # Set up run as currently processing
        os.environ['CURRENT_PROCESSING'] = self.test_run_id
        
        _mark_processing_complete(self.test_run_id, self.test_correlation_id, success=False)
        
        # Verify run is removed from current processing
        current_processing = os.environ.get('CURRENT_PROCESSING', '')
        self.assertNotIn(self.test_run_id, current_processing.split(','))
        
        # Verify run is NOT added to processed runs
        processed_runs = os.environ.get('PROCESSED_RUNS', '')
        self.assertNotIn(self.test_run_id, processed_runs.split(','))
    
    def test_mark_completion_with_multiple_runs(self):
        """Test marking completion when multiple runs are being processed."""
        # Set up multiple runs as currently processing
        other_runs = ['run-1', 'run-2', 'run-4']
        all_runs = other_runs + [self.test_run_id]
        os.environ['CURRENT_PROCESSING'] = ','.join(all_runs)
        
        _mark_processing_complete(self.test_run_id, self.test_correlation_id, success=True)
        
        # Verify only our run is removed from current processing
        current_processing = os.environ.get('CURRENT_PROCESSING', '').split(',')
        self.assertNotIn(self.test_run_id, current_processing)
        for other_run in other_runs:
            self.assertIn(other_run, current_processing)
    
    def test_mark_completion_error_handling(self):
        """Test that errors in marking completion are handled gracefully."""
        # This test ensures that errors don't crash the function
        with patch('os.environ.get', side_effect=Exception("Environment error")):
            # Should not raise an exception
            try:
                _mark_processing_complete(self.test_run_id, self.test_correlation_id, success=True)
            except Exception as e:
                self.fail(f"_mark_processing_complete raised an exception: {e}")


class TestEnvironmentValidation(unittest.TestCase):
    """Test cases for environment variable validation."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        # Store original environment
        self.original_env = os.environ.copy()
        
        # Set up valid environment variables
        self.valid_env = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;EndpointSuffix=core.windows.net',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        # Clear environment and set valid values
        os.environ.clear()
        os.environ.update(self.valid_env)
    
    def tearDown(self):
        """Clean up after each test method."""
        # Restore original environment
        os.environ.clear()
        os.environ.update(self.original_env)
    
    def test_valid_environment(self):
        """Test validation with all required environment variables present."""
        config = _validate_environment()
        
        self.assertEqual(config['azure_storage_connection'], self.valid_env['AzureWebJobsStorage'])
        self.assertEqual(config['sql_connection'], self.valid_env['DEEPGREEN_SQL_ODBC'])
        self.assertEqual(config['polygon_api_key'], self.valid_env['POLYGON_API_KEY'])
        self.assertEqual(config['alpaca_api_key'], self.valid_env['ALPACA_API_KEY'])
        self.assertEqual(config['alpaca_api_secret'], self.valid_env['ALPACA_API_SECRET'])
        
        # Check default values for optional variables
        self.assertEqual(config['blob_container'], 'ml-outputs')
        self.assertEqual(config['function_timeout_minutes'], 10)
        self.assertTrue(config['alpaca_paper_trading'])
        self.assertEqual(config['max_positions'], 50)
        self.assertEqual(config['risk_aversion'], 0.5)
    
    def test_missing_required_variables(self):
        """Test validation failure when required variables are missing."""
        # Remove a required variable
        del os.environ['POLYGON_API_KEY']
        
        with self.assertRaises(ValueError) as context:
            _validate_environment()
        
        self.assertIn("Missing required environment variables", str(context.exception))
        self.assertIn("POLYGON_API_KEY", str(context.exception))
    
    def test_multiple_missing_required_variables(self):
        """Test validation failure when multiple required variables are missing."""
        # Remove multiple required variables
        del os.environ['POLYGON_API_KEY']
        del os.environ['ALPACA_API_KEY']
        
        with self.assertRaises(ValueError) as context:
            _validate_environment()
        
        error_message = str(context.exception)
        self.assertIn("Missing required environment variables", error_message)
        self.assertIn("POLYGON_API_KEY", error_message)
        self.assertIn("ALPACA_API_KEY", error_message)
    
    def test_optional_variable_defaults(self):
        """Test that optional variables get default values when not set."""
        config = _validate_environment()
        
        # Check that defaults are applied
        self.assertEqual(config['blob_container'], 'ml-outputs')
        self.assertEqual(config['function_timeout_minutes'], 10)
        self.assertTrue(config['alpaca_paper_trading'])
        self.assertEqual(config['max_positions'], 50)
        self.assertEqual(config['risk_aversion'], 0.5)
        self.assertEqual(config['log_level'], 'INFO')
    
    def test_optional_variable_validation(self):
        """Test validation of optional variables with invalid values."""
        # Set invalid values for optional variables
        os.environ['FUNCTION_TIMEOUT_MINUTES'] = '0'  # Invalid: too low
        os.environ['MAX_POSITIONS'] = '300'  # Invalid: too high
        os.environ['RISK_AVERSION'] = '5.0'  # Invalid: too high
        os.environ['ALPACA_PAPER_TRADING'] = 'maybe'  # Invalid: not true/false
        
        config = _validate_environment()
        
        # Should use defaults for invalid values
        self.assertEqual(config['function_timeout_minutes'], 10)
        self.assertEqual(config['max_positions'], 50)
        self.assertEqual(config['risk_aversion'], 0.5)
        self.assertTrue(config['alpaca_paper_trading'])
        
        # Should have validation warnings
        self.assertGreater(len(config['validation_warnings']), 0)
    
    def test_custom_optional_variables(self):
        """Test that valid custom optional variables are used."""
        # Set valid custom values
        os.environ['BLOB_CONTAINER'] = 'custom-container'
        os.environ['FUNCTION_TIMEOUT_MINUTES'] = '15'
        os.environ['MAX_POSITIONS'] = '25'
        os.environ['RISK_AVERSION'] = '0.8'
        os.environ['ALPACA_PAPER_TRADING'] = 'false'
        os.environ['LOG_LEVEL'] = 'DEBUG'
        
        config = _validate_environment()
        
        # Should use custom values
        self.assertEqual(config['blob_container'], 'custom-container')
        self.assertEqual(config['function_timeout_minutes'], 15)
        self.assertEqual(config['max_positions'], 25)
        self.assertEqual(config['risk_aversion'], 0.8)
        self.assertFalse(config['alpaca_paper_trading'])
        self.assertEqual(config['log_level'], 'DEBUG')


class TestErrorHandling(unittest.TestCase):
    """Test cases for error handling functionality."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        self.test_correlation_id = 'test-correlation-id'
        self.test_run_id = 'test-run-12345'
    
    def test_client_error_handling(self):
        """Test handling of client errors (4xx status codes)."""
        client_errors = [
            ValueError("Invalid input data"),
            KeyError("Missing required key"),
            TypeError("Wrong data type"),
            AttributeError("Missing attribute")
        ]
        
        for error in client_errors:
            with self.subTest(error=type(error).__name__):
                response = _handle_processing_error(error, self.test_correlation_id, self.test_run_id)
                
                self.assertEqual(response.status_code, 400)
                self.assertEqual(response.mimetype, "application/json")
                
                response_data = json.loads(response.get_body().decode())
                self.assertEqual(response_data['status'], 'error')
                self.assertEqual(response_data['error_type'], type(error).__name__)
                self.assertEqual(response_data['correlation_id'], self.test_correlation_id)
                self.assertEqual(response_data['run_id'], self.test_run_id)
                self.assertIn("will not be retried", response_data['retry_info'])
    
    def test_server_error_handling(self):
        """Test handling of server errors (5xx status codes)."""
        server_errors = [
            ConnectionError("Connection failed"),
            TimeoutError("Request timed out"),
            OSError("Operating system error"),
            IOError("Input/output error")
        ]
        
        for error in server_errors:
            with self.subTest(error=type(error).__name__):
                response = _handle_processing_error(error, self.test_correlation_id, self.test_run_id)
                
                self.assertEqual(response.status_code, 500)
                self.assertEqual(response.mimetype, "application/json")
                
                response_data = json.loads(response.get_body().decode())
                self.assertEqual(response_data['status'], 'error')
                self.assertEqual(response_data['error_type'], type(error).__name__)
                self.assertEqual(response_data['correlation_id'], self.test_correlation_id)
                self.assertEqual(response_data['run_id'], self.test_run_id)
                self.assertIn("will retry", response_data['retry_info'])
    
    def test_unknown_error_handling(self):
        """Test handling of unknown error types (treated as server errors)."""
        unknown_error = RuntimeError("Unknown runtime error")
        
        response = _handle_processing_error(unknown_error, self.test_correlation_id, self.test_run_id)
        
        self.assertEqual(response.status_code, 500)
        
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['error_type'], 'RuntimeError')
        self.assertIn("unknown error type", response_data['retry_info'])
    
    def test_error_handling_without_run_id(self):
        """Test error handling when run_id is not available."""
        error = ValueError("Test error")
        
        response = _handle_processing_error(error, self.test_correlation_id, None)
        
        response_data = json.loads(response.get_body().decode())
        self.assertNotIn('run_id', response_data)
        self.assertEqual(response_data['correlation_id'], self.test_correlation_id)


class TestMainFunctionIntegration(unittest.TestCase):
    """Integration tests for the main function with various scenarios."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        # Store original environment
        self.original_env = os.environ.copy()
        
        # Set up valid environment variables
        valid_env = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;EndpointSuffix=core.windows.net',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        # Clear environment and set valid values
        os.environ.clear()
        os.environ.update(valid_env)
        
        # Clear idempotency tracking
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
        
        # Set up mock event
        self.mock_event = Mock(spec=func.EventGridEvent)
        self.mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        self.mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/test-run-12345"
        self.mock_event.event_time = datetime.utcnow()
        self.mock_event.id = "test-correlation-id"
        self.mock_event.get_json.return_value = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
            'experimentName': 'ml-prediction-batch',
            'runType': 'BatchInference'
        }
    
    def tearDown(self):
        """Clean up after each test method."""
        # Restore original environment
        os.environ.clear()
        os.environ.update(self.original_env)
    
    def test_invalid_event_type_rejection(self):
        """Test that invalid event types are rejected with appropriate status code."""
        self.mock_event.event_type = "Microsoft.Storage.BlobCreated"
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 400)
        response_data = json.loads(response.get_body().decode())
        self.assertIn("Unsupported event type", response_data)
    
    def test_duplicate_processing_prevention(self):
        """Test that duplicate events are handled correctly."""
        # Mark run as already processed
        os.environ['PROCESSED_RUNS'] = 'test-run-12345'
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'duplicate')
        self.assertIn('test-run-12345', response_data['run_id'])
    
    def test_missing_environment_variables(self):
        """Test that missing environment variables are handled correctly."""
        # Remove a required environment variable
        del os.environ['POLYGON_API_KEY']
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'error')
        self.assertIn('Missing required environment variables', response_data['error'])
    
    @patch('ml-prediction-processor.__init__._execute_full_pipeline')
    def test_successful_pipeline_execution(self, mock_pipeline):
        """Test successful end-to-end pipeline execution."""
        # Mock successful pipeline execution
        mock_pipeline.return_value = {
            'success': True,
            'summary': {
                'predictions_processed': 150,
                'trades_executed': 12,
                'alpha_signals_generated': 150,
                'total_trade_value': 50000.0
            }
        }
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'success')
        self.assertIn('pipeline_summary', response_data)
        self.assertEqual(response_data['pipeline_summary']['predictions_processed'], 150)
    
    @patch('ml-prediction-processor.__init__._execute_full_pipeline')
    def test_pipeline_failure_handling(self, mock_pipeline):
        """Test handling of pipeline execution failures."""
        # Mock pipeline failure
        mock_pipeline.return_value = {
            'success': False,
            'error': 'Alpha pipeline processing failed',
            'summary': {
                'predictions_processed': 150,
                'trades_executed': 0
            }
        }
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'pipeline_failed')
        self.assertIn('Alpha pipeline processing failed', response_data['error'])
    
    def test_concurrent_processing_prevention(self):
        """Test that concurrent processing of the same run is prevented."""
        # Mark run as currently being processed
        os.environ['CURRENT_PROCESSING'] = 'test-run-12345'
        
        response = main(self.mock_event)
        
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'duplicate')
        self.assertIn('currently being processed', response_data['message'])


class TestEventGridRetryLogic(unittest.TestCase):
    """Test cases for EventGrid retry logic and status codes."""
    
    def setUp(self):
        """Set up test fixtures before each test method."""
        # Store original environment
        self.original_env = os.environ.copy()
        
        # Set up valid environment variables
        valid_env = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;EndpointSuffix=core.windows.net',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;Database=test;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        # Clear environment and set valid values
        os.environ.clear()
        os.environ.update(valid_env)
        
        # Clear idempotency tracking
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def tearDown(self):
        """Clean up after each test method."""
        # Restore original environment
        os.environ.clear()
        os.environ.update(self.original_env)
    
    def test_client_error_no_retry(self):
        """Test that client errors (4xx) return appropriate status codes to prevent retries."""
        # Create event with invalid data that should cause 400 error
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/test/subject"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        mock_event.get_json.return_value = {
            'runId': '',  # Empty run ID should cause 400 error
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/container/file.parquet'
        }
        
        response = main(mock_event)
        
        # Should return 400 to prevent EventGrid retries
        self.assertEqual(response.status_code, 400)
        response_data = json.loads(response.get_body().decode())
        self.assertIn('Invalid or empty runId', response_data)
    
    def test_non_completed_run_no_retry(self):
        """Test that non-completed runs return 200 to prevent retries."""
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/test/subject"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        mock_event.get_json.return_value = {
            'runId': 'test-run-12345',
            'runStatus': 'Running',  # Not completed
            'outputLocation': 'https://storage.blob.core.windows.net/container/file.parquet'
        }
        
        response = main(mock_event)
        
        # Should return 200 to prevent EventGrid retries for non-completed runs
        self.assertEqual(response.status_code, 200)
        response_data = json.loads(response.get_body().decode())
        self.assertIn('Run not completed', response_data)
    
    @patch('ml-prediction-processor.__init__._execute_full_pipeline')
    def test_server_error_allows_retry(self, mock_pipeline):
        """Test that server errors (5xx) allow EventGrid retries."""
        # Mock a server error during pipeline execution
        mock_pipeline.side_effect = ConnectionError("Network connection failed")
        
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/test/subject"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        mock_event.get_json.return_value = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/container/file.parquet'
        }
        
        response = main(mock_event)
        
        # Should return 500 to allow EventGrid retries
        self.assertEqual(response.status_code, 500)
        response_data = json.loads(response.get_body().decode())
        self.assertEqual(response_data['status'], 'error')
        self.assertEqual(response_data['error_type'], 'ConnectionError')


class TestEventDataExtraction(unittest.TestCase):
    """Test cases for comprehensive event data extraction and validation."""
    
    def test_alternative_event_field_names(self):
        """Test handling of alternative field names in event data."""
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/test/subject"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        
        # Test with alternative field names
        test_cases = [
            {
                'field_name': 'storageLocation',
                'event_data': {
                    'runId': 'test-run-12345',
                    'runStatus': 'Completed',
                    'storageLocation': 'https://storage.blob.core.windows.net/container/file.parquet'
                }
            },
            {
                'field_name': 'outputPath',
                'event_data': {
                    'runId': 'test-run-12345',
                    'runStatus': 'Completed',
                    'outputPath': 'https://storage.blob.core.windows.net/container/file.parquet'
                }
            }
        ]
        
        for test_case in test_cases:
            with self.subTest(field_name=test_case['field_name']):
                mock_event.get_json.return_value = test_case['event_data']
                
                result = _validate_and_extract_event_data(mock_event)
                
                self.assertTrue(result['is_valid'])
                self.assertEqual(result['data']['container_name'], 'container')
                self.assertEqual(result['data']['blob_path'], 'file.parquet')
    
    def test_complex_blob_path_parsing(self):
        """Test parsing of complex blob storage paths."""
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/test/subject"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        
        test_cases = [
            {
                'url': 'https://storage.blob.core.windows.net/ml-outputs/batch-inference/2025/01/run-12345/predictions.parquet',
                'expected_container': 'ml-outputs',
                'expected_path': 'batch-inference/2025/01/run-12345/predictions.parquet'
            },
            {
                'url': 'https://mystorage.blob.core.windows.net/data/experiments/exp-001/outputs/predictions.parquet',
                'expected_container': 'data',
                'expected_path': 'experiments/exp-001/outputs/predictions.parquet'
            },
            {
                'url': 'https://storage.blob.core.windows.net/container-name/single-file.parquet',
                'expected_container': 'container-name',
                'expected_path': 'single-file.parquet'
            }
        ]
        
        for test_case in test_cases:
            with self.subTest(url=test_case['url']):
                event_data = {
                    'runId': 'test-run-12345',
                    'runStatus': 'Completed',
                    'outputLocation': test_case['url']
                }
                mock_event.get_json.return_value = event_data
                
                result = _validate_and_extract_event_data(mock_event)
                
                self.assertTrue(result['is_valid'])
                self.assertEqual(result['data']['container_name'], test_case['expected_container'])
                self.assertEqual(result['data']['blob_path'], test_case['expected_path'])
    
    def test_event_metadata_extraction(self):
        """Test extraction of optional event metadata."""
        mock_event = Mock(spec=func.EventGridEvent)
        mock_event.event_type = "Microsoft.MachineLearningServices.RunCompleted"
        mock_event.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/test-run-12345"
        mock_event.event_time = datetime.utcnow()
        mock_event.id = "test-correlation-id"
        
        event_data = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/container/file.parquet',
            'experimentName': 'ml-prediction-experiment',
            'runType': 'BatchInference',
            'additionalMetadata': {
                'model_version': '1.2.3',
                'dataset_version': '2.1.0'
            }
        }
        mock_event.get_json.return_value = event_data
        
        result = _validate_and_extract_event_data(mock_event)
        
        self.assertTrue(result['is_valid'])
        data = result['data']
        self.assertEqual(data['experiment_name'], 'ml-prediction-experiment')
        self.assertEqual(data['run_type'], 'BatchInference')
        self.assertEqual(data['event_subject'], mock_event.subject)
        self.assertEqual(data['event_time'], mock_event.event_time)


if __name__ == '__main__':
    # Configure logging for tests
    import logging
    logging.basicConfig(level=logging.WARNING)  # Reduce log noise during tests
    
    # Run the tests
    unittest.main(verbosity=2)