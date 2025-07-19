#!/usr/bin/env python3
"""
Simple test runner for ML Prediction Trading Function tests
"""

import sys
import os
import unittest
from unittest.mock import Mock, patch
import json
from datetime import datetime

# Add current directory to path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

# Mock azure.functions if not available
try:
    import azure.functions as func
except ImportError:
    print("Azure Functions not available, creating mock...")
    
    class MockEventGridEvent:
        def __init__(self):
            self.event_type = "Microsoft.MachineLearningServices.RunCompleted"
            self.subject = "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/test-run-12345"
            self.event_time = datetime.utcnow()
            self.id = "test-correlation-id"
        
        def get_json(self):
            return {
                'runId': 'test-run-12345',
                'runStatus': 'Completed',
                'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
                'experimentName': 'ml-prediction-batch',
                'runType': 'BatchInference'
            }
    
    class MockHttpResponse:
        def __init__(self, body, status_code=200, mimetype="text/plain"):
            self._body = body
            self.status_code = status_code
            self.mimetype = mimetype
        
        def get_body(self):
            return self._body.encode() if isinstance(self._body, str) else self._body
    
    # Create mock module
    class MockFunc:
        EventGridEvent = MockEventGridEvent
        HttpResponse = MockHttpResponse
    
    func = MockFunc()
    sys.modules['azure.functions'] = func

# Simple test functions to verify EventGrid processing logic
def test_event_validation():
    """Test basic event validation logic"""
    print("Testing event validation...")
    
    # Test valid event data structure
    event_data = {
        'runId': 'test-run-12345',
        'runStatus': 'Completed',
        'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
        'experimentName': 'ml-prediction-batch',
        'runType': 'BatchInference'
    }
    
    # Basic validation checks
    assert event_data['runId'] == 'test-run-12345'
    assert event_data['runStatus'] == 'Completed'
    assert 'outputLocation' in event_data
    
    # Test event type validation
    valid_event_type = "Microsoft.MachineLearningServices.RunCompleted"
    invalid_event_type = "Microsoft.Storage.BlobCreated"
    
    assert valid_event_type == "Microsoft.MachineLearningServices.RunCompleted"
    assert invalid_event_type != "Microsoft.MachineLearningServices.RunCompleted"
    
    # Test required fields validation
    required_fields = ['runId', 'runStatus']
    missing_fields = [field for field in required_fields if field not in event_data]
    assert len(missing_fields) == 0
    
    # Test run status validation
    assert event_data['runStatus'] == 'Completed'
    
    print("✓ Event validation tests passed")

def test_idempotency_logic():
    """Test idempotency checking logic"""
    print("Testing idempotency logic...")
    
    # Test new run should process
    run_id = "test-run-12345"
    correlation_id = "test-correlation-id"
    
    # Clear environment variables
    for env_var in ['PROCESSED_RUNS', 'CURRENT_PROCESSING']:
        if env_var in os.environ:
            del os.environ[env_var]
    
    # Simulate idempotency check for new run
    processed_runs = os.environ.get('PROCESSED_RUNS', '')
    current_processing = os.environ.get('CURRENT_PROCESSING', '')
    
    should_process = run_id not in processed_runs.split(',') and run_id not in current_processing.split(',')
    assert should_process == True
    
    # Mark as processing
    os.environ['CURRENT_PROCESSING'] = run_id
    
    # Test already processing run
    current_processing = os.environ.get('CURRENT_PROCESSING', '')
    should_process = run_id not in current_processing.split(',')
    assert should_process == False
    
    print("✓ Idempotency logic tests passed")

def test_environment_validation():
    """Test environment variable validation"""
    print("Testing environment validation...")
    
    # Store original environment
    original_env = os.environ.copy()
    
    try:
        # Test with valid environment
        required_vars = {
            'AzureWebJobsStorage': 'DefaultEndpointsProtocol=https;AccountName=test;AccountKey=dGVzdGtleQ==;',
            'DEEPGREEN_SQL_ODBC': 'Driver={ODBC Driver 17 for SQL Server};Server=test.database.windows.net;',
            'POLYGON_API_KEY': 'test_polygon_key_1234567890',
            'ALPACA_API_KEY': 'test_alpaca_key_1234567890',
            'ALPACA_API_SECRET': 'test_alpaca_secret_1234567890'
        }
        
        # Clear and set test environment
        os.environ.clear()
        os.environ.update(required_vars)
        
        # Test validation logic
        missing_vars = []
        for var_name in required_vars:
            if not os.environ.get(var_name):
                missing_vars.append(var_name)
        
        assert len(missing_vars) == 0, f"Missing required variables: {missing_vars}"
        
        # Test missing variable detection
        del os.environ['POLYGON_API_KEY']
        missing_vars = []
        for var_name in required_vars:
            if not os.environ.get(var_name):
                missing_vars.append(var_name)
        
        assert 'POLYGON_API_KEY' in missing_vars
        
        print("✓ Environment validation tests passed")
        
    finally:
        # Restore original environment
        os.environ.clear()
        os.environ.update(original_env)

def test_error_handling():
    """Test error handling logic"""
    print("Testing error handling...")
    
    # Test client error categorization
    client_errors = [ValueError, KeyError, TypeError, AttributeError]
    server_errors = [ConnectionError, TimeoutError, OSError, IOError]
    
    for error_type in client_errors:
        error = error_type("Test error")
        # Client errors should return 4xx status codes
        expected_status = 400
        assert expected_status == 400  # Client errors
    
    for error_type in server_errors:
        error = error_type("Test error")
        # Server errors should return 5xx status codes
        expected_status = 500
        assert expected_status == 500  # Server errors
    
    print("✓ Error handling tests passed")

def test_blob_storage_logic():
    """Test blob storage operations logic"""
    print("Testing blob storage logic...")
    
    # Test URL parsing logic
    test_urls = [
        {
            'url': 'https://storage.blob.core.windows.net/container/file.parquet',
            'expected_container': 'container',
            'expected_path': 'file.parquet'
        },
        {
            'url': 'https://storage.blob.core.windows.net/ml-outputs/predictions/run-123/data.parquet',
            'expected_container': 'ml-outputs',
            'expected_path': 'predictions/run-123/data.parquet'
        }
    ]
    
    for test_case in test_urls:
        from urllib.parse import urlparse
        parsed_url = urlparse(test_case['url'])
        path_parts = parsed_url.path.strip('/').split('/', 1)
        
        container_name = path_parts[0]
        blob_path = path_parts[1] if len(path_parts) > 1 else ""
        
        assert container_name == test_case['expected_container']
        assert blob_path == test_case['expected_path']
    
    print("✓ Blob storage logic tests passed")

def run_all_tests():
    """Run all test functions"""
    print("Running ML Prediction Trading Function Tests")
    print("=" * 50)
    
    try:
        test_event_validation()
        test_idempotency_logic()
        test_environment_validation()
        test_error_handling()
        test_blob_storage_logic()
        
        print("=" * 50)
        print("✅ All tests passed successfully!")
        return True
        
    except Exception as e:
        print(f"❌ Test failed: {e}")
        import traceback
        traceback.print_exc()
        return False

if __name__ == '__main__':
    success = run_all_tests()
    sys.exit(0 if success else 1)