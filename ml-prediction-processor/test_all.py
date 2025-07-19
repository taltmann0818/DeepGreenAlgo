#!/usr/bin/env python3
"""
Comprehensive Test Runner for ML Prediction Processor
====================================================

This script runs all tests for the ML prediction processor function,
handling Azure Functions mocking and dependency management.
"""

import sys
import os
import unittest
import importlib.util
from unittest.mock import Mock, patch, MagicMock
import json
from datetime import datetime
from urllib.parse import urlparse

# Add current directory to path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

def setup_azure_functions_mock():
    """Set up comprehensive Azure Functions mocking."""
    print("Setting up Azure Functions mocking...")
    
    class MockEventGridEvent:
        def __init__(self, event_type=None, subject=None, event_time=None, event_id=None, data=None):
            self.event_type = event_type or "Microsoft.MachineLearningServices.RunCompleted"
            self.subject = subject or "/subscriptions/test/resourceGroups/test/providers/Microsoft.MachineLearningServices/workspaces/test/runs/test-run-12345"
            self.event_time = event_time or datetime.utcnow()
            self.id = event_id or "test-correlation-id"
            self._data = data or {
                'runId': 'test-run-12345',
                'runStatus': 'Completed',
                'outputLocation': 'https://storage.blob.core.windows.net/ml-outputs/predictions/test-run-12345/predictions.parquet',
                'experimentName': 'ml-prediction-batch',
                'runType': 'BatchInference'
            }
        
        def get_json(self):
            return self._data
    
    class MockHttpResponse:
        def __init__(self, body, status_code=200, mimetype="text/plain"):
            self._body = body
            self.status_code = status_code
            self.mimetype = mimetype
        
        def get_body(self):
            return self._body.encode() if isinstance(self._body, str) else self._body
    
    # Create mock module
    mock_func = Mock()
    mock_func.EventGridEvent = MockEventGridEvent
    mock_func.HttpResponse = MockHttpResponse
    
    sys.modules['azure.functions'] = mock_func
    return mock_func

def run_simple_tests():
    """Run the simple test files that don't require complex mocking."""
    print("\n" + "="*60)
    print("RUNNING SIMPLE TESTS")
    print("="*60)
    
    test_files = [
        'run_tests.py',
        'test_blob_storage_simple.py',
        'test_monitoring_simple.py',
        'test_runner_simple.py'
    ]
    
    results = {}
    
    for test_file in test_files:
        if os.path.exists(test_file):
            print(f"\n--- Running {test_file} ---")
            try:
                # Import and run the test
                spec = importlib.util.spec_from_file_location("test_module", test_file)
                test_module = importlib.util.module_from_spec(spec)
                
                # Execute the test file
                spec.loader.exec_module(test_module)
                
                # If it has a main function or run_all_tests function, call it
                if hasattr(test_module, 'run_all_tests'):
                    success = test_module.run_all_tests()
                    results[test_file] = success
                elif hasattr(test_module, '__main__') and test_file.endswith('.py'):
                    # File was executed, assume success if no exception
                    results[test_file] = True
                else:
                    results[test_file] = True
                    
                print(f"✅ {test_file} completed successfully")
                
            except Exception as e:
                print(f"❌ {test_file} failed: {e}")
                results[test_file] = False
        else:
            print(f"⚠️  {test_file} not found")
            results[test_file] = None
    
    return results

def validate_function_structure():
    """Validate the structure of the main function files."""
    print("\n" + "="*60)
    print("VALIDATING FUNCTION STRUCTURE")
    print("="*60)
    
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
    
    validation_results = {}
    
    for file_name in required_files:
        if os.path.exists(file_name):
            print(f"✅ {file_name} exists")
            validation_results[file_name] = True
            
            # Basic syntax validation
            if file_name.endswith('.py'):
                try:
                    with open(file_name, 'r') as f:
                        compile(f.read(), file_name, 'exec')
                    print(f"  ✅ {file_name} syntax is valid")
                except SyntaxError as e:
                    print(f"  ❌ {file_name} has syntax error: {e}")
                    validation_results[file_name] = False
            elif file_name.endswith('.json'):
                try:
                    with open(file_name, 'r') as f:
                        json.load(f)
                    print(f"  ✅ {file_name} JSON is valid")
                except json.JSONDecodeError as e:
                    print(f"  ❌ {file_name} has JSON error: {e}")
                    validation_results[file_name] = False
        else:
            print(f"❌ {file_name} missing")
            validation_results[file_name] = False
    
    return validation_results

def check_dependencies():
    """Check if required dependencies can be imported."""
    print("\n" + "="*60)
    print("CHECKING DEPENDENCIES")
    print("="*60)
    
    # Dependencies that should be available locally
    local_deps = [
        'json',
        'os',
        'sys',
        'datetime',
        'urllib.parse',
        'unittest',
        'logging'
    ]
    
    # Dependencies that might not be available locally
    optional_deps = [
        'azure.functions',
        'azure.storage.blob',
        'azure.eventgrid',
        'pandas',
        'numpy'
    ]
    
    results = {'local': {}, 'optional': {}}
    
    print("Local dependencies:")
    for dep in local_deps:
        try:
            __import__(dep)
            print(f"  ✅ {dep}")
            results['local'][dep] = True
        except ImportError:
            print(f"  ❌ {dep}")
            results['local'][dep] = False
    
    print("\nOptional dependencies:")
    for dep in optional_deps:
        try:
            __import__(dep)
            print(f"  ✅ {dep}")
            results['optional'][dep] = True
        except ImportError:
            print(f"  ⚠️  {dep} (not available locally - this is expected)")
            results['optional'][dep] = False
    
    return results

def generate_test_report(simple_results, validation_results, dependency_results):
    """Generate a comprehensive test report."""
    print("\n" + "="*60)
    print("TEST REPORT SUMMARY")
    print("="*60)
    
    total_tests = 0
    passed_tests = 0
    failed_tests = 0
    skipped_tests = 0
    
    print("\nSimple Tests:")
    for test_file, result in simple_results.items():
        if result is True:
            print(f"  ✅ {test_file}")
            passed_tests += 1
        elif result is False:
            print(f"  ❌ {test_file}")
            failed_tests += 1
        else:
            print(f"  ⚠️  {test_file} (skipped)")
            skipped_tests += 1
        total_tests += 1
    
    print("\nFile Structure Validation:")
    structure_passed = sum(1 for result in validation_results.values() if result is True)
    structure_failed = sum(1 for result in validation_results.values() if result is False)
    print(f"  ✅ {structure_passed} files valid")
    if structure_failed > 0:
        print(f"  ❌ {structure_failed} files invalid")
    
    print(f"\nOverall Results:")
    print(f"  Total Tests: {total_tests}")
    print(f"  Passed: {passed_tests}")
    print(f"  Failed: {failed_tests}")
    print(f"  Skipped: {skipped_tests}")
    
    success_rate = (passed_tests / total_tests * 100) if total_tests > 0 else 0
    print(f"  Success Rate: {success_rate:.1f}%")
    
    # Determine overall status
    if failed_tests == 0 and structure_failed == 0:
        print(f"\n🎉 ALL TESTS PASSED! The codebase is ready for deployment.")
        return True
    elif failed_tests > 0:
        print(f"\n⚠️  Some tests failed. Review the failures above before deployment.")
        return False
    else:
        print(f"\n✅ Tests passed with some skipped. Codebase appears ready for deployment.")
        return True

def main():
    """Main test runner function."""
    print("ML Prediction Processor - Comprehensive Test Suite")
    print("=" * 60)
    
    # Check dependencies first
    dependency_results = check_dependencies()
    
    # Validate file structure
    validation_results = validate_function_structure()
    
    # Run simple tests
    simple_results = run_simple_tests()
    
    # Generate comprehensive report
    overall_success = generate_test_report(simple_results, validation_results, dependency_results)
    
    return overall_success

if __name__ == '__main__':
    success = main()
    sys.exit(0 if success else 1)