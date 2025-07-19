#!/usr/bin/env python3
"""
Import Validation Tests
======================

Test that all modules can be imported without critical errors.
This helps identify dependency issues before deployment.
"""

import sys
import os
import importlib.util
from unittest.mock import Mock, patch

# Add current directory to path
current_dir = os.path.dirname(__file__)
sys.path.insert(0, current_dir)

def mock_missing_dependencies():
    """Mock commonly missing dependencies for local testing."""
    
    # Mock Azure Functions
    if 'azure.functions' not in sys.modules:
        mock_func = Mock()
        mock_func.EventGridEvent = Mock
        mock_func.HttpResponse = Mock
        sys.modules['azure.functions'] = mock_func
    
    # Mock Azure Storage
    if 'azure.storage.blob' not in sys.modules:
        mock_storage = Mock()
        sys.modules['azure.storage.blob'] = mock_storage
    
    # Mock Azure EventGrid
    if 'azure.eventgrid' not in sys.modules:
        mock_eventgrid = Mock()
        sys.modules['azure.eventgrid'] = mock_eventgrid
    
    # Mock pyodbc
    if 'pyodbc' not in sys.modules:
        mock_pyodbc = Mock()
        sys.modules['pyodbc'] = mock_pyodbc
    
    # Mock Components modules that might not be available
    if 'Components' not in sys.modules:
        mock_components = Mock()
        mock_components.azureSQL = Mock()
        mock_components.azureSQL.upload_data_sql = Mock()
        mock_components.alpha_pipeline = Mock()
        mock_components.alpha_pipeline.AlphaVectorPipeline = Mock()
        mock_components.porfolio_manager = Mock()
        mock_components.porfolio_manager.PortfolioManagerAgent = Mock()
        mock_components.TickerData = Mock()
        mock_components.TickerData.TickerData = Mock()
        
        sys.modules['Components'] = mock_components
        sys.modules['Components.azureSQL'] = mock_components.azureSQL
        sys.modules['Components.alpha_pipeline'] = mock_components.alpha_pipeline
        sys.modules['Components.porfolio_manager'] = mock_components.porfolio_manager
        sys.modules['Components.TickerData'] = mock_components.TickerData

def test_module_imports():
    """Test that all modules can be imported."""
    
    print("Testing module imports...")
    
    # Set up mocking
    mock_missing_dependencies()
    
    modules_to_test = [
        'blob_storage_manager',
        'structured_logger',
        'monitoring_alerts',
        'health_check'
    ]
    
    results = {}
    
    for module_name in modules_to_test:
        print(f"  Testing {module_name}...")
        try:
            if os.path.exists(f"{module_name}.py"):
                spec = importlib.util.spec_from_file_location(module_name, f"{module_name}.py")
                module = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(module)
                results[module_name] = True
                print(f"    ✅ {module_name} imported successfully")
            else:
                results[module_name] = None
                print(f"    ⚠️  {module_name}.py not found")
        except Exception as e:
            results[module_name] = False
            print(f"    ❌ {module_name} failed to import: {e}")
    
    # Test modules that require more complex mocking
    complex_modules = [
        'prediction_processor',
        'trade_logger'
    ]
    
    for module_name in complex_modules:
        print(f"  Testing {module_name} (with mocking)...")
        try:
            if os.path.exists(f"{module_name}.py"):
                # Additional mocking for complex modules
                with patch('sys.path', [current_dir, '../'] + sys.path):
                    spec = importlib.util.spec_from_file_location(module_name, f"{module_name}.py")
                    module = importlib.util.module_from_spec(spec)
                    spec.loader.exec_module(module)
                results[module_name] = True
                print(f"    ✅ {module_name} imported successfully")
            else:
                results[module_name] = None
                print(f"    ⚠️  {module_name}.py not found")
        except Exception as e:
            results[module_name] = False
            print(f"    ❌ {module_name} failed to import: {e}")
    
    return results

def test_main_function_structure():
    """Test that the main function file has the expected structure."""
    
    print("\nTesting main function structure...")
    
    if not os.path.exists('__init__.py'):
        print("  ❌ __init__.py not found")
        return False
    
    try:
        with open('__init__.py', 'r') as f:
            content = f.read()
        
        # Check for essential function definitions
        essential_functions = [
            'def main(',
            'def _validate_and_extract_event_data(',
            'def _check_idempotency(',
            'def _mark_processing_complete('
        ]
        
        missing_functions = []
        for func_def in essential_functions:
            if func_def not in content:
                missing_functions.append(func_def)
        
        if missing_functions:
            print(f"  ❌ Missing essential functions: {missing_functions}")
            return False
        else:
            print("  ✅ All essential functions found")
            return True
            
    except Exception as e:
        print(f"  ❌ Error reading __init__.py: {e}")
        return False

def test_function_json_structure():
    """Test that function.json has the correct structure."""
    
    print("\nTesting function.json structure...")
    
    if not os.path.exists('function.json'):
        print("  ❌ function.json not found")
        return False
    
    try:
        import json
        with open('function.json', 'r') as f:
            config = json.load(f)
        
        # Check for essential configuration
        if 'bindings' not in config:
            print("  ❌ Missing 'bindings' in function.json")
            return False
        
        bindings = config['bindings']
        if not isinstance(bindings, list) or len(bindings) == 0:
            print("  ❌ Invalid or empty 'bindings' in function.json")
            return False
        
        # Check for EventGrid trigger
        has_eventgrid_trigger = False
        for binding in bindings:
            if binding.get('type') == 'eventGridTrigger':
                has_eventgrid_trigger = True
                break
        
        if not has_eventgrid_trigger:
            print("  ❌ Missing EventGrid trigger in function.json")
            return False
        
        print("  ✅ function.json structure is valid")
        return True
        
    except Exception as e:
        print(f"  ❌ Error reading function.json: {e}")
        return False

def main():
    """Run all import validation tests."""
    
    print("ML Prediction Processor - Import Validation Tests")
    print("=" * 60)
    
    # Test module imports
    import_results = test_module_imports()
    
    # Test main function structure
    main_structure_ok = test_main_function_structure()
    
    # Test function.json structure
    function_json_ok = test_function_json_structure()
    
    # Generate summary
    print("\n" + "=" * 60)
    print("IMPORT VALIDATION SUMMARY")
    print("=" * 60)
    
    total_modules = len(import_results)
    successful_imports = sum(1 for result in import_results.values() if result is True)
    failed_imports = sum(1 for result in import_results.values() if result is False)
    missing_modules = sum(1 for result in import_results.values() if result is None)
    
    print(f"Module Imports:")
    print(f"  Total modules tested: {total_modules}")
    print(f"  Successful imports: {successful_imports}")
    print(f"  Failed imports: {failed_imports}")
    print(f"  Missing modules: {missing_modules}")
    
    print(f"\nStructure Validation:")
    print(f"  Main function structure: {'✅ Valid' if main_structure_ok else '❌ Invalid'}")
    print(f"  Function.json structure: {'✅ Valid' if function_json_ok else '❌ Invalid'}")
    
    # Determine overall status
    critical_failures = failed_imports > 0 or not main_structure_ok or not function_json_ok
    
    if not critical_failures:
        print(f"\n🎉 All import validation tests passed!")
        print(f"The codebase appears ready for deployment.")
        return True
    else:
        print(f"\n⚠️  Some import validation tests failed.")
        print(f"Review the failures above before deployment.")
        return False

if __name__ == '__main__':
    success = main()
    sys.exit(0 if success else 1)