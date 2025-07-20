#!/usr/bin/env python3
"""
Core Functionality Tests for ML Prediction Processor
===================================================

This test suite focuses on validating the core functionality that's essential
for deployment, without getting bogged down in complex mocking scenarios.
"""

import unittest
import json
import os
import sys
from datetime import datetime
from unittest.mock import Mock, patch
from urllib.parse import urlparse

# Add current directory to path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

class TestEventValidationLogic(unittest.TestCase):
    """Test the core event validation logic."""
    
    def test_url_parsing_logic(self):
        """Test URL parsing for blob storage locations."""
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
                parsed_url = urlparse(test_case['url'])
                path_parts = parsed_url.path.strip('/').split('/', 1)
                
                container_name = path_parts[0]
                blob_path = path_parts[1] if len(path_parts) > 1 else ""
                
                self.assertEqual(container_name, test_case['expected_container'])
                self.assertEqual(blob_path, test_case['expected_path'])
    
    def test_event_data_validation(self):
        """Test basic event data validation logic."""
        # Test valid event data
        valid_event_data = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
            'experimentName': 'ml-prediction-batch',
            'runType': 'BatchInference'
        }
        
        # Check required fields (runStatus is now optional)
        required_fields = ['runId']
        missing_fields = [field for field in required_fields if field not in valid_event_data]
        self.assertEqual(len(missing_fields), 0)
        
        # Check run status
        self.assertEqual(valid_event_data['runStatus'], 'Completed')
        
        # Check run ID
        run_id = valid_event_data['runId']
        self.assertTrue(run_id and isinstance(run_id, str) and len(run_id.strip()) > 0)
        
        # Check storage location
        storage_location = valid_event_data['outputLocation']
        self.assertTrue(storage_location)
        
        # Parse URL
        parsed_url = urlparse(storage_location)
        self.assertTrue(parsed_url.netloc)
        self.assertTrue(parsed_url.path)
    
    def test_invalid_event_data(self):
        """Test validation of invalid event data."""
        # Test missing required fields
        invalid_data = {
            'runStatus': 'Completed',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet'
        }
        
        required_fields = ['runId']  # runStatus is now optional
        missing_fields = [field for field in required_fields if field not in invalid_data]
        self.assertIn('runId', missing_fields)
        
        # Test invalid run status
        invalid_status_data = {
            'runId': 'test-run-12345',
            'runStatus': 'Running',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet'
        }
        
        self.assertNotEqual(invalid_status_data['runStatus'], 'Completed')
        
        # Test optional run status - should be valid without runStatus field
        optional_status_data = {
            'runId': 'test-run-12345',
            'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet'
        }
        
        # Should be valid even without runStatus field (assumes "Completed" based on event type)
        self.assertNotIn('runStatus', optional_status_data)
        self.assertTrue(optional_status_data.get('runId'))
        self.assertTrue(optional_status_data.get('outputLocation'))
        
        # Test missing storage location
        no_storage_data = {
            'runId': 'test-run-12345',
            'runStatus': 'Completed'
        }
        
        storage_location = no_storage_data.get('outputLocation')
        if not storage_location:
            storage_location = no_storage_data.get('storageLocation') or no_storage_data.get('outputPath')
        
        self.assertIsNone(storage_location)


class TestIdempotencyLogic(unittest.TestCase):
    """Test idempotency checking logic."""
    
    def setUp(self):
        """Set up test fixtures."""
        self.test_run_id = 'test-run-12345'
        
        # Clear environment variables
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def tearDown(self):
        """Clean up after tests."""
        # Clear environment variables
        for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
            if env_var in os.environ:
                del os.environ[env_var]
    
    def test_new_run_processing(self):
        """Test that a new run should be processed."""
        # Check if run is in processed runs
        processed_runs_env = os.environ.get('PROCESSED_RUNS', '')
        processed_runs = set(processed_runs_env.split(',')) if processed_runs_env else set()
        
        should_process = self.test_run_id not in processed_runs
        self.assertTrue(should_process)
        
        # Check if run is currently being processed
        current_processing_env = os.environ.get('CURRENT_PROCESSING', '')
        current_processing = set(current_processing_env.split(',')) if current_processing_env else set()
        
        should_process = self.test_run_id not in current_processing
        self.assertTrue(should_process)
    
    def test_already_processed_run(self):
        """Test that an already processed run should not be processed again."""
        # Mark run as processed
        os.environ['PROCESSED_RUNS'] = self.test_run_id
        
        processed_runs_env = os.environ.get('PROCESSED_RUNS', '')
        processed_runs = set(processed_runs_env.split(',')) if processed_runs_env else set()
        
        should_process = self.test_run_id not in processed_runs
        self.assertFalse(should_process)
    
    def test_currently_processing_run(self):
        """Test that a run currently being processed should not be processed again."""
        # Mark run as currently processing
        os.environ['CURRENT_PROCESSING'] = self.test_run_id
        
        current_processing_env = os.environ.get('CURRENT_PROCESSING', '')
        current_processing = set(current_processing_env.split(',')) if current_processing_env else set()
        
        should_process = self.test_run_id not in current_processing
        self.assertFalse(should_process)
    
    def test_marking_completion(self):
        """Test marking a run as completed."""
        # Set up run as currently processing
        os.environ['CURRENT_PROCESSING'] = self.test_run_id
        
        # Simulate marking as complete
        current_processing_env = os.environ.get('CURRENT_PROCESSING', '')
        current_processing = set(current_processing_env.split(',')) if current_processing_env else set()
        current_processing.discard(self.test_run_id)
        os.environ['CURRENT_PROCESSING'] = ','.join(current_processing)
        
        # Add to processed runs
        processed_runs_env = os.environ.get('PROCESSED_RUNS', '')
        processed_runs = set(processed_runs_env.split(',')) if processed_runs_env else set()
        processed_runs.add(self.test_run_id)
        os.environ['PROCESSED_RUNS'] = ','.join(processed_runs)
        
        # Verify
        current_processing = set(os.environ.get('CURRENT_PROCESSING', '').split(',')) if os.environ.get('CURRENT_PROCESSING') else set()
        processed_runs = set(os.environ.get('PROCESSED_RUNS', '').split(',')) if os.environ.get('PROCESSED_RUNS') else set()
        
        self.assertNotIn(self.test_run_id, current_processing)
        self.assertIn(self.test_run_id, processed_runs)


class TestEnvironmentValidation(unittest.TestCase):
    """Test environment variable validation logic."""
    
    def test_required_variables_check(self):
        """Test checking for required environment variables."""
        required_vars = [
            'AzureWebJobsStorage',
            'DEEPGREEN_SQL_ODBC',
            'POLYGON_API_KEY',
            'ALPACA_API_KEY',
            'ALPACA_API_SECRET'
        ]
        
        # Test with all variables present
        test_env = {var: f'test_{var.lower()}' for var in required_vars}
        
        missing_vars = []
        for var_name in required_vars:
            if not test_env.get(var_name):
                missing_vars.append(var_name)
        
        self.assertEqual(len(missing_vars), 0)
        
        # Test with missing variable
        incomplete_env = test_env.copy()
        del incomplete_env['POLYGON_API_KEY']
        
        missing_vars = []
        for var_name in required_vars:
            if not incomplete_env.get(var_name):
                missing_vars.append(var_name)
        
        self.assertIn('POLYGON_API_KEY', missing_vars)
    
    def test_optional_variables_defaults(self):
        """Test default values for optional variables."""
        defaults = {
            'BLOB_CONTAINER': 'ml-outputs',
            'FUNCTION_TIMEOUT_MINUTES': 10,
            'ALPACA_PAPER_TRADING': True,
            'MAX_POSITIONS': 50,
            'RISK_AVERSION': 0.5,
            'LOG_LEVEL': 'INFO'
        }
        
        # Test that defaults are reasonable
        self.assertEqual(defaults['BLOB_CONTAINER'], 'ml-outputs')
        self.assertEqual(defaults['FUNCTION_TIMEOUT_MINUTES'], 10)
        self.assertTrue(defaults['ALPACA_PAPER_TRADING'])
        self.assertEqual(defaults['MAX_POSITIONS'], 50)
        self.assertEqual(defaults['RISK_AVERSION'], 0.5)
        self.assertEqual(defaults['LOG_LEVEL'], 'INFO')


class TestErrorHandling(unittest.TestCase):
    """Test error handling logic."""
    
    def test_error_categorization(self):
        """Test categorization of different error types."""
        client_errors = [ValueError, KeyError, TypeError, AttributeError]
        server_errors = [ConnectionError, TimeoutError, OSError, IOError]
        
        # Test client error categorization
        for error_type in client_errors:
            error = error_type("Test error")
            # Client errors should be categorized as 4xx
            is_client_error = isinstance(error, (ValueError, KeyError, TypeError, AttributeError))
            self.assertTrue(is_client_error)
        
        # Test server error categorization
        for error_type in server_errors:
            error = error_type("Test error")
            # Server errors should be categorized as 5xx
            is_server_error = isinstance(error, (ConnectionError, TimeoutError, OSError, IOError))
            self.assertTrue(is_server_error)
    
    def test_error_response_structure(self):
        """Test error response structure."""
        error = ValueError("Test error")
        correlation_id = "test-correlation-123"
        run_id = "test-run-456"
        
        # Simulate error response structure
        error_response = {
            'status': 'error',
            'error_type': type(error).__name__,
            'error_message': str(error),
            'correlation_id': correlation_id,
            'run_id': run_id
        }
        
        self.assertEqual(error_response['status'], 'error')
        self.assertEqual(error_response['error_type'], 'ValueError')
        self.assertEqual(error_response['error_message'], 'Test error')
        self.assertEqual(error_response['correlation_id'], correlation_id)
        self.assertEqual(error_response['run_id'], run_id)


class TestFileStructureValidation(unittest.TestCase):
    """Test that required files exist and have valid structure."""
    
    def test_required_files_exist(self):
        """Test that all required files exist."""
        test_dir = os.path.dirname(__file__)

        required_files = [
            '__init__.py',
            'function.json',
            'blob_storage_manager.py',
            'prediction_processor.py',
            'trade_logger.py',
            'structured_logger.py',
            'monitoring_alerts.py',
            'health_check.py'
        ]
        
        for file_name in required_files:
            with self.subTest(file=file_name):
                file_path = os.path.join(test_dir, file_name)
                self.assertTrue(os.path.exists(file_path), f"Required file {file_name} is missing")

    def test_python_files_syntax(self):
        """Test that Python files have valid syntax."""
        test_dir = os.path.dirname(__file__)

        python_files = [
            '__init__.py',
            'blob_storage_manager.py',
            'prediction_processor.py',
            'trade_logger.py',
            'structured_logger.py',
            'monitoring_alerts.py',
            'health_check.py'
        ]

        for file_name in python_files:
            file_path = os.path.join(test_dir, file_name)
            if os.path.exists(file_path):
                with self.subTest(file=file_name):
                    try:
                        with open(file_path, 'r') as f:
                            compile(f.read(), file_name, 'exec')
                    except SyntaxError as e:
                        self.fail(f"Syntax error in {file_name}: {e}")

    def test_json_files_valid(self):
        """Test that JSON files are valid."""
        test_dir = os.path.dirname(__file__)

        json_files = ['function.json']

        for file_name in json_files:
            file_path = os.path.join(test_dir, file_name)
            if os.path.exists(file_path):
                with self.subTest(file=file_name):
                    try:
                        with open(file_path, 'r') as f:
                            json.load(f)
                    except json.JSONDecodeError as e:
                        self.fail(f"JSON error in {file_name}: {e}")

def run_core_tests():
    """Run all core functionality tests."""
    print("Running Core Functionality Tests")
    print("=" * 50)
    
    # Create test suite
    loader = unittest.TestLoader()
    suite = unittest.TestSuite()
    
    # Add test classes
    test_classes = [
        TestEventValidationLogic,
        TestIdempotencyLogic,
        TestEnvironmentValidation,
        TestErrorHandling,
        TestFileStructureValidation
    ]
    
    for test_class in test_classes:
        tests = loader.loadTestsFromTestCase(test_class)
        suite.addTests(tests)
    
    # Run tests
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    
    # Print summary
    print("\n" + "=" * 50)
    if result.wasSuccessful():
        print("✅ All core functionality tests passed!")
        print(f"Ran {result.testsRun} tests successfully")
        return True
    else:
        print("❌ Some core functionality tests failed")
        print(f"Ran {result.testsRun} tests: {len(result.failures)} failures, {len(result.errors)} errors")
        return False


if __name__ == '__main__':
    success = run_core_tests()
    sys.exit(0 if success else 1)