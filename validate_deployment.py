#!/usr/bin/env python3
"""
Deployment validation script for DeepGreenAlgo Function App.
This script validates the function app structure and configuration before deployment.
"""

import json
import os
import sys
from pathlib import Path


def validate_function_structure():
    """Validate that all required function files and directories exist."""
    print("Validating function structure...")
    
    required_files = [
        "host.json",
        "requirements.txt",
        "invocationAML-TFT/__init__.py",
        "invocationAML-TFT/function.json",
        "ml-prediction-processor/__init__.py",
        "ml-prediction-processor/function.json",
    ]
    
    missing_files = []
    for file_path in required_files:
        if not Path(file_path).exists():
            missing_files.append(file_path)
    
    if missing_files:
        print(f"ERROR: Missing required files: {missing_files}")
        return False
    
    print("✓ All required files present")
    return True


def validate_json_files():
    """Validate that all JSON configuration files are valid."""
    print("Validating JSON configuration files...")
    
    json_files = [
        "host.json",
        "invocationAML-TFT/function.json",
        "ml-prediction-processor/function.json",
    ]
    
    for json_file in json_files:
        try:
            with open(json_file, 'r') as f:
                json.load(f)
            print(f"✓ {json_file} is valid JSON")
        except json.JSONDecodeError as e:
            print(f"ERROR: {json_file} contains invalid JSON: {e}")
            return False
        except FileNotFoundError:
            print(f"ERROR: {json_file} not found")
            return False
    
    return True


def validate_host_configuration():
    """Validate host.json configuration."""
    print("Validating host.json configuration...")
    
    try:
        with open("host.json", 'r') as f:
            host_config = json.load(f)
        
        # Check required fields
        required_fields = ["version", "extensionBundle", "functionTimeout"]
        for field in required_fields:
            if field not in host_config:
                print(f"ERROR: Missing required field '{field}' in host.json")
                return False
        
        # Validate version
        if host_config["version"] != "2.0":
            print(f"WARNING: host.json version is {host_config['version']}, expected '2.0'")
        
        # Validate timeout format
        timeout = host_config["functionTimeout"]
        if not timeout.startswith("00:") or not timeout.endswith(":00"):
            print(f"WARNING: Unusual timeout format: {timeout}")
        
        print("✓ host.json configuration is valid")
        return True
        
    except Exception as e:
        print(f"ERROR: Failed to validate host.json: {e}")
        return False


def validate_function_bindings():
    """Validate function binding configurations."""
    print("Validating function bindings...")
    
    # Validate timer function
    try:
        with open("invocationAML-TFT/function.json", 'r') as f:
            timer_config = json.load(f)
        
        bindings = timer_config.get("bindings", [])
        if not bindings:
            print("ERROR: No bindings found in timer function")
            return False
        
        timer_binding = bindings[0]
        if timer_binding.get("type") != "timerTrigger":
            print("ERROR: Timer function should have timerTrigger binding")
            return False
        
        print("✓ Timer function binding is valid")
        
    except Exception as e:
        print(f"ERROR: Failed to validate timer function: {e}")
        return False
    
    # Validate EventGrid function
    try:
        with open("ml-prediction-processor/function.json", 'r') as f:
            eventgrid_config = json.load(f)
        
        bindings = eventgrid_config.get("bindings", [])
        if not bindings:
            print("ERROR: No bindings found in EventGrid function")
            return False
        
        eventgrid_binding = bindings[0]
        if eventgrid_binding.get("type") != "eventGridTrigger":
            print("ERROR: EventGrid function should have eventGridTrigger binding")
            return False
        
        # Check event type filter
        event_filter = eventgrid_binding.get("eventTypeFilter", [])
        if "Microsoft.MachineLearningServices.RunCompleted" not in event_filter:
            print("WARNING: EventGrid function may not filter for ML completion events")
        
        print("✓ EventGrid function binding is valid")
        return True
        
    except Exception as e:
        print(f"ERROR: Failed to validate EventGrid function: {e}")
        return False


def validate_python_imports():
    """Validate that critical Python imports work."""
    print("Validating Python imports...")
    
    critical_imports = [
        "azure.functions",
        "azure.storage.blob",
        "azure.eventgrid",
        "pandas",
        "numpy",
        "sqlalchemy",
        "alpaca",
        "polygon",
    ]
    
    failed_imports = []
    for module in critical_imports:
        try:
            __import__(module)
            print(f"✓ {module} import successful")
        except ImportError as e:
            print(f"WARNING: Failed to import {module}: {e}")
            failed_imports.append(module)
    
    if failed_imports:
        print(f"WARNING: Some imports failed: {failed_imports}")
        print("This may be expected in CI environment without all dependencies")
    
    return True


def validate_environment_documentation():
    """Validate that environment variables are documented."""
    print("Validating environment documentation...")
    
    env_doc_file = "ml-prediction-processor/ENVIRONMENT_VARIABLES.md"
    if not Path(env_doc_file).exists():
        print(f"ERROR: Environment variables documentation missing: {env_doc_file}")
        return False
    
    # Check if documentation contains required variables
    with open(env_doc_file, 'r') as f:
        content = f.read()
    
    required_vars = [
        "AZURE_STORAGE_CONNECTION_STRING",
        "DEEPGREEN_SQL_ODBC",
        "ALPACA_API_KEY",
        "ALPACA_API_SECRET",
        "POLYGON_API_KEY",
    ]
    
    missing_vars = []
    for var in required_vars:
        if var not in content:
            missing_vars.append(var)
    
    if missing_vars:
        print(f"WARNING: Environment variables not documented: {missing_vars}")
    
    print("✓ Environment documentation exists")
    return True


def main():
    """Run all validation checks."""
    print("Starting deployment validation...")
    print("=" * 50)
    
    validations = [
        validate_function_structure,
        validate_json_files,
        validate_host_configuration,
        validate_function_bindings,
        validate_python_imports,
        validate_environment_documentation,
    ]
    
    all_passed = True
    for validation in validations:
        try:
            result = validation()
            if not result:
                all_passed = False
            print()
        except Exception as e:
            print(f"ERROR: Validation failed with exception: {e}")
            all_passed = False
            print()
    
    print("=" * 50)
    if all_passed:
        print("✅ All validations passed! Deployment can proceed.")
        sys.exit(0)
    else:
        print("❌ Some validations failed. Please fix issues before deployment.")
        sys.exit(1)


if __name__ == "__main__":
    main()