import logging

import azure.functions as func
import json
import os
import traceback
import hashlib
import pandas as pd
from datetime import datetime
from typing import Dict, Any, Optional, Tuple
from urllib.parse import urlparse

# Import pipeline components
from ml_prediction_processor.blob_storage_manager import BlobStorageManager
from ml_prediction_processor.prediction_processor import PredictionProcessor
from ml_prediction_processor.trade_logger import TradeLogger

# Import structured logging and monitoring
from ml_prediction_processor.structured_logger import get_logger, ErrorCategory, LogLevel, BusinessMetrics
from ml_prediction_processor.monitoring_alerts import AlertManager, AlertSeverity, AlertType

# Make classes available at module level for testing
__all__ = [
    'main', 'BlobStorageManager', 'PredictionProcessor', 'TradeLogger',
    'get_logger', 'ErrorCategory', 'LogLevel', 'BusinessMetrics',
    'AlertManager', 'AlertSeverity', 'AlertType'
]


def main(eventGridEvent: func.EventGridEvent):
    """
    Main entry point for EventGrid-triggered ML Prediction Trading Function
    
    This function processes Azure ML Batch endpoint completion events and executes
    the full trading pipeline: prediction processing -> alpha generation -> 
    portfolio optimization -> trade execution -> audit logging -> cleanup
    
    Args:
        eventGridEvent: EventGrid event containing ML run completion data
        
    Returns:
        None (EventGrid functions should not return values)
    """
    start_time = datetime.utcnow()
    correlation_id = eventGridEvent.id
    
    # Set up structured logging context
    logger = get_logger(
        name="ml_prediction_trading_function",
        correlation_id=correlation_id,
        log_level=LogLevel.INFO
    )
    
    # Initialize alert manager for comprehensive monitoring
    alert_manager = AlertManager(
        correlation_id=correlation_id,
        enable_notifications=True
    )
    
    # Log raw event data for debugging
    logger.info(
        "ML Prediction Trading Function started",
        extra_fields={
            'event_type': getattr(eventGridEvent, 'event_type', 'unknown'),
            'event_time': str(getattr(eventGridEvent, 'event_time', 'unknown')),
            'subject': getattr(eventGridEvent, 'subject', 'unknown'),
            'event_id': getattr(eventGridEvent, 'id', 'unknown'),
            'function_start_time': start_time.isoformat(),
            'raw_event_data': str(eventGridEvent)[:500]  # First 500 chars for debugging
        }
    )
    
    # Track function execution start
    logger.log_business_metric(
        "function_executions_started",
        metric_value=1,
        metric_type="counter",
        tags={"event_type": eventGridEvent.event_type}
    )
    
    # Add performance tracking to alert manager
    alert_manager.add_performance_data(0)  # Initialize tracking
    
    try:
        # Validate environment variables and load configuration
        config = _validate_environment()
        
        # Validate EventGrid event and extract data
        validation_result = _validate_and_extract_event_data(eventGridEvent, logger)
        if not validation_result['is_valid']:
            logger.error(f"[{correlation_id}] Event validation failed: {validation_result['error_message']}")
            
            # For EventGrid functions, we should raise an exception for retryable errors
            # or log and return for non-retryable errors
            if validation_result['status_code'] >= 500:
                # Server error - let EventGrid retry
                raise RuntimeError(f"Event validation failed: {validation_result['error_message']}")
            else:
                # Client error - log and return (don't retry)
                logger.warning(f"[{correlation_id}] Non-retryable validation error, skipping event")
                return
        
        event_data = validation_result['data']
        run_id = event_data['run_id']
        storage_location = event_data['storage_location']
        
        # Check for idempotency - prevent duplicate processing
        idempotency_result = _check_idempotency(run_id, correlation_id, logger)
        if not idempotency_result['should_process']:
            logger.info(f"[{correlation_id}] Skipping duplicate processing for run: {run_id}")
            logger.info(f"[{correlation_id}] Duplicate processing result: {idempotency_result['message']}")
            return  # EventGrid functions should return None for successful completion
        
        logger.info(f"[{correlation_id}] Processing ML run: {run_id}", extra_fields={
            'run_id': run_id,
            'storage_location': storage_location,
            'container_name': event_data['container_name'],
            'blob_path': event_data['blob_path']
        })
        
        # Execute the full ML prediction to trade execution pipeline
        pipeline_result = _execute_full_pipeline(
            run_id=run_id,
            storage_location=storage_location,
            container_name=event_data['container_name'],
            blob_path=event_data['blob_path'],
            correlation_id=correlation_id,
            config=config,
            logger=logger
        )
        
        execution_time = (datetime.utcnow() - start_time).total_seconds()
        
        # Mark processing as complete for idempotency
        _mark_processing_complete(run_id, correlation_id, success=pipeline_result['success'], logger=logger)
        
        if pipeline_result['success']:
            logger.info(f"[{correlation_id}] Function completed successfully in {execution_time:.2f}s")
            
            # Track successful execution metrics
            alert_manager.add_performance_data(execution_time)
            
            # Track business metrics from pipeline results
            if 'summary' in pipeline_result and pipeline_result['summary']:
                summary = pipeline_result['summary']
                
                # Track prediction metrics if available
                if 'predictions_processed' in summary:
                    from .monitoring_alerts import track_prediction_metrics
                    track_prediction_metrics(
                        predictions_count=summary.get('predictions_processed', 0),
                        processing_duration=summary.get('prediction_processing_time', 0),
                        correlation_id=correlation_id,
                        run_id=run_id
                    )
                
                # Track trade execution metrics if available
                if 'trades_executed' in summary:
                    from .monitoring_alerts import track_trade_execution_metrics
                    track_trade_execution_metrics(
                        trades_executed=summary.get('trades_executed', 0),
                        total_trade_value=summary.get('total_trade_value', 0),
                        successful_trades=summary.get('successful_trades', 0),
                        failed_trades=summary.get('failed_trades', 0),
                        correlation_id=correlation_id,
                        run_id=run_id
                    )
                
                # Track alpha generation metrics if available
                if 'alpha_signals_generated' in summary:
                    from .monitoring_alerts import track_alpha_generation_metrics
                    track_alpha_generation_metrics(
                        alpha_signals_generated=summary.get('alpha_signals_generated', 0),
                        alpha_quality_score=summary.get('alpha_quality_score', 0.0),
                        processing_duration=summary.get('alpha_processing_time', 0),
                        correlation_id=correlation_id,
                        run_id=run_id
                    )
            
            # Track overall function success
            logger.log_business_metric(
                "function_executions_completed",
                metric_value=1,
                metric_type="counter",
                tags={
                    "status": "success",
                    "execution_time_bucket": _get_execution_time_bucket(execution_time)
                }
            )
            
            logger.info(f"[{correlation_id}] Function execution completed successfully", extra_fields={
                "execution_time_seconds": execution_time,
                "pipeline_summary": pipeline_result['summary']
            })
            return  # EventGrid functions should return None for successful completion
        else:
            logger.error(f"[{correlation_id}] Pipeline failed: {pipeline_result['error']}")
            
            # Track pipeline failure metrics
            alert_manager.add_performance_data(execution_time)
            
            # Generate alert for pipeline failure
            pipeline_error = Exception(pipeline_result['error'])
            alert_manager.categorize_and_alert_error(
                error=pipeline_error,
                context={
                    "correlation_id": correlation_id,
                    "run_id": run_id,
                    "execution_time_seconds": execution_time,
                    "function_stage": "pipeline_execution",
                    "pipeline_summary": pipeline_result.get('summary', {})
                }
            )
            
            # Track business metrics for failure
            logger.log_business_metric(
                "function_executions_completed",
                metric_value=1,
                metric_type="counter",
                tags={
                    "status": "pipeline_failed",
                    "execution_time_bucket": _get_execution_time_bucket(execution_time),
                    "error_type": "pipeline_failure"
                }
            )
            
            # For pipeline failures, raise an exception so EventGrid can retry if appropriate
            pipeline_error_msg = f"Pipeline execution failed: {pipeline_result['error']}"
            logger.error(f"[{correlation_id}] {pipeline_error_msg}", extra_fields={
                "execution_time_seconds": execution_time,
                "pipeline_summary": pipeline_result.get('summary', {})
            })
            raise RuntimeError(pipeline_error_msg)
        
    except Exception as e:
        execution_time = (datetime.utcnow() - start_time).total_seconds()
        
        # Extract run_id if available for error handling
        run_id_for_error = None
        try:
            # Try to get run_id from local scope if validation succeeded
            run_id_for_error = locals().get('run_id')
        except:
            pass
        
        # Update alert manager with run_id if available
        if run_id_for_error:
            alert_manager.run_id = run_id_for_error
        
        # Track function execution failure
        alert_manager.add_performance_data(execution_time)
        
        logger.log_business_metric(
            "function_executions_failed",
            metric_value=1,
            metric_type="counter",
            tags={
                "error_type": type(e).__name__, 
                "execution_time_bucket": _get_execution_time_bucket(execution_time)
            }
        )
        
        # Generate alert for the error
        alert_manager.categorize_and_alert_error(
            error=e,
            context={
                "correlation_id": correlation_id,
                "run_id": run_id_for_error,
                "execution_time_seconds": execution_time,
                "function_stage": "main_execution"
            }
        )
        
        # Mark processing as failed for idempotency (if we have a run_id)
        if run_id_for_error:
            _mark_processing_complete(run_id_for_error, correlation_id, success=False, logger=logger)
        
        # Use comprehensive error handling for EventGrid functions
        _handle_processing_error(e, correlation_id, run_id_for_error, alert_manager, logger)
        
        # For EventGrid functions, we should raise the exception to trigger retries for server errors
        # or return None for client errors that shouldn't be retried
        if isinstance(e, (ConnectionError, TimeoutError, OSError, IOError)):
            # Server errors - let EventGrid retry
            raise e
        else:
            # Client errors or unknown errors - log and return (don't retry)
            logger.warning(f"[{correlation_id}] Non-retryable error, function will complete without retry")
            return


def _validate_environment(logger=None) -> Dict[str, Any]:
    """
    Comprehensive validation of required environment variables and configuration loading.
    
    This function validates all required environment variables, sets defaults for optional ones,
    and performs additional validation on configuration values to ensure they are valid.
    
    Args:
        logger: Structured logger instance
    
    Returns:
        Dict containing validated configuration values
        
    Raises:
        ValueError: If required environment variables are missing or invalid
        ConnectionError: If connection strings are invalid
    """
    if not logger:
        logger = get_logger("environment_validation")
    
    with logger.operation_context("validate_environment"):
        logger.info("Starting comprehensive environment validation...")
    
    # Define required environment variables with descriptions
    required_vars = {
        'BLOB_NAME': 'Azure Storage account name for blob access',
        'BLOB_KEY': 'Azure Storage account key for authentication',
        'DEEPGREEN_SQL_ODBC': 'SQL database connection string for trade logging',
        'POLYGON_API_KEY': 'Polygon.io API key for market data access',
        'ALPACA_API_KEY': 'Alpaca API key for trade execution',
        'ALPACA_API_SECRET': 'Alpaca API secret for trade execution'
    }
    
    # Define optional environment variables with defaults and descriptions
    optional_vars = {
        'BLOB_CONTAINER': {
            'default': 'ml-outputs',
            'description': 'Container name for ML prediction outputs',
            'validator': lambda x: len(x) > 0 and x.replace('-', '').replace('_', '').isalnum()
        },
        'FUNCTION_TIMEOUT_MINUTES': {
            'default': '10',
            'description': 'Maximum execution time in minutes',
            'validator': lambda x: x.isdigit() and 1 <= int(x) <= 60
        },
        'ALPACA_PAPER_TRADING': {
            'default': 'true',
            'description': 'Whether to use Alpaca paper trading (true/false)',
            'validator': lambda x: x.lower() in ['true', 'false']
        },
        'MAX_POSITIONS': {
            'default': '50',
            'description': 'Maximum number of positions to hold',
            'validator': lambda x: x.isdigit() and 1 <= int(x) <= 200
        },
        'RISK_AVERSION': {
            'default': '0.5',
            'description': 'Risk aversion parameter for portfolio optimization',
            'validator': lambda x: _is_valid_float(x) and 0.0 <= float(x) <= 2.0
        },
        'LOG_LEVEL': {
            'default': 'INFO',
            'description': 'Logging level (DEBUG, INFO, WARNING, ERROR)',
            'validator': lambda x: x.upper() in ['DEBUG', 'INFO', 'WARNING', 'ERROR']
        }
    }
    
    validation_results = {
        'required_vars': {},
        'optional_vars': {},
        'validation_errors': [],
        'validation_warnings': []
    }
    
    # Check required variables
    logger.info("Validating required environment variables...")
    missing_required = []
    
    for var_name, description in required_vars.items():
        var_value = os.environ.get(var_name)
        if not var_value:
            missing_required.append(f"{var_name} ({description})")
            validation_results['validation_errors'].append(f"Missing required variable: {var_name}")
        else:
            # Basic validation for required variables
            if var_name.endswith('_KEY') or var_name.endswith('_SECRET'):
                if len(var_value.strip()) < 10:
                    validation_results['validation_warnings'].append(f"{var_name} appears to be too short (less than 10 characters)")
            elif 'CONNECTION' in var_name or 'ODBC' in var_name:
                if 'DefaultEndpointsProtocol' not in var_value and 'Driver=' not in var_value:
                    validation_results['validation_warnings'].append(f"{var_name} may not be a valid connection string")
            
            validation_results['required_vars'][var_name] = var_value
            logger.debug(f"✓ {var_name}: {'*' * min(len(var_value), 20)}...")  # Mask sensitive values
    
    if missing_required:
        error_msg = f"Missing required environment variables:\n" + "\n".join(f"  - {var}" for var in missing_required)
        logger.error(error_msg)
        raise ValueError(error_msg)
    
    logger.info(f"All {len(required_vars)} required environment variables are present")
    
    # Process optional variables with validation
    logger.info("Processing optional environment variables...")
    
    for var_name, config in optional_vars.items():
        var_value = os.environ.get(var_name)
        default_value = config['default']
        description = config['description']
        validator = config.get('validator')
        
        if not var_value:
            # Use default value
            var_value = default_value
            os.environ[var_name] = var_value
            logger.info(f"Using default value for {var_name}: {var_value}")
        else:
            # Validate provided value
            if validator and not validator(var_value):
                validation_results['validation_warnings'].append(
                    f"{var_name} has invalid value '{var_value}', using default '{default_value}'"
                )
                var_value = default_value
                os.environ[var_name] = var_value
                logger.warning(f"Invalid value for {var_name}, using default: {var_value}")
            else:
                logger.info(f"Using configured value for {var_name}: {var_value}")
        
        validation_results['optional_vars'][var_name] = var_value
    
    # Additional configuration validation
    logger.info("Performing additional configuration validation...")
    
    # Validate SQL connection string format
    sql_conn = validation_results['required_vars']['DEEPGREEN_SQL_ODBC']
    if not _validate_sql_connection_string(sql_conn):
        validation_results['validation_warnings'].append("SQL connection string format may be invalid")
    
    # Set up logging level
    log_level = validation_results['optional_vars']['LOG_LEVEL']
    numeric_level = getattr(logging, log_level.upper(), logging.INFO)
    logging.getLogger().setLevel(numeric_level)
    logger.info(f"Logging level set to: {log_level}")
    
    # Log validation summary
    logger.info("Environment validation completed successfully")
    logger.info(f"Required variables validated: {len(validation_results['required_vars'])}")
    logger.info(f"Optional variables configured: {len(validation_results['optional_vars'])}")
    
    if validation_results['validation_warnings']:
        logger.warning(f"Validation warnings ({len(validation_results['validation_warnings'])}):")
        for warning in validation_results['validation_warnings']:
            logger.warning(f"  - {warning}")
    
    if validation_results['validation_errors']:
        logger.error(f"Validation errors ({len(validation_results['validation_errors'])}):")
        for error in validation_results['validation_errors']:
            logger.error(f"  - {error}")
    
    # Create final configuration object
    final_config = {
        'blob_name': validation_results['required_vars']['BLOB_NAME'],
        'blob_key': validation_results['required_vars']['BLOB_KEY'],
        'sql_connection': validation_results['required_vars']['DEEPGREEN_SQL_ODBC'],
        'polygon_api_key': validation_results['required_vars']['POLYGON_API_KEY'],
        'alpaca_api_key': validation_results['required_vars']['ALPACA_API_KEY'],
        'alpaca_api_secret': validation_results['required_vars']['ALPACA_API_SECRET'],
        'blob_container': validation_results['optional_vars']['BLOB_CONTAINER'],
        'function_timeout_minutes': int(validation_results['optional_vars']['FUNCTION_TIMEOUT_MINUTES']),
        'alpaca_paper_trading': validation_results['optional_vars']['ALPACA_PAPER_TRADING'].lower() == 'true',
        'max_positions': int(validation_results['optional_vars']['MAX_POSITIONS']),
        'risk_aversion': float(validation_results['optional_vars']['RISK_AVERSION']),
        'log_level': validation_results['optional_vars']['LOG_LEVEL'],
        'validation_warnings': validation_results['validation_warnings'],
        'validation_errors': validation_results['validation_errors']
    }
    
    return final_config


def _is_valid_float(value: str) -> bool:
    """Check if a string can be converted to a valid float."""
    try:
        float(value)
        return True
    except (ValueError, TypeError):
        return False


def _validate_sql_connection_string(connection_string: str) -> bool:
    """
    Validate SQL connection string format.
    
    Args:
        connection_string: The connection string to validate
        
    Returns:
        bool: True if format appears valid, False otherwise
    """
    try:
        # Check for common SQL connection string components
        sql_indicators = ['Driver=', 'Server=', 'Database=', 'Data Source=', 'Initial Catalog=']
        
        return any(indicator in connection_string for indicator in sql_indicators)
        
    except Exception:
        return False


def _validate_and_extract_event_data(event: func.EventGridEvent, logger=None) -> Dict[str, Any]:
    """
    Comprehensive validation of EventGrid event schema and extraction of required data
    
    This function validates the event type, required fields, and extracts storage location
    information needed for processing ML predictions.
    
    Args:
        event: EventGrid event from Azure ML
        logger: Structured logger instance (optional)
        
    Returns:
        Dict with validation result:
        {
            'is_valid': bool,
            'data': dict or None,
            'error_message': str,
            'status_code': int
        }
    """
    if not logger:
        logger = get_logger("event_validation")
    try:
        # Validate event type - only process ML run completion events
        if event.event_type != "Microsoft.MachineLearningServices.RunCompleted":
            return {
                'is_valid': False,
                'data': None,
                'error_message': f"Unsupported event type: {event.event_type}. Expected: Microsoft.MachineLearningServices.RunCompleted",
                'status_code': 400
            }
        
        # Parse event data - handle both direct data and nested data structures
        try:
            # First try to get the data directly
            if hasattr(event, 'get_json'):
                event_data = event.get_json()
            else:
                # Fallback to accessing data property directly
                event_data = event.data if hasattr(event, 'data') else {}
            
            # If event_data is a string, try to parse it as JSON
            if isinstance(event_data, str):
                import json
                event_data = json.loads(event_data)
            
            # Check if the actual ML data is nested under a 'data' key
            # This is common with EventGrid events where the payload is in event.data
            if isinstance(event_data, dict) and 'data' in event_data:
                # Check if this looks like an EventGrid wrapper
                if any(key in event_data for key in ['eventType', 'subject', 'eventTime']):
                    logger.info("Detected EventGrid wrapper format, extracting nested data")
                    event_data = event_data['data']
                
        except Exception as e:
            # Log the raw event for debugging
            logger.error(f"Failed to parse event data. Raw event: {event}", extra_fields={
                'event_type': getattr(event, 'event_type', 'unknown'),
                'event_subject': getattr(event, 'subject', 'unknown'),
                'parse_error': str(e),
                'event_dir': dir(event) if hasattr(event, '__dict__') else 'no_dict'
            })
            return {
                'is_valid': False,
                'data': None,
                'error_message': f"Invalid JSON in event data: {str(e)}",
                'status_code': 400
            }
        
        # Log the parsed event data structure for debugging
        logger.info(f"Parsed event data structure", extra_fields={
            'event_data_keys': list(event_data.keys()) if isinstance(event_data, dict) else 'not_dict',
            'event_data_type': type(event_data).__name__,
            'event_data_sample': str(event_data)[:200]
        })
        
        # Validate required fields in event data - try multiple possible field names
        run_id_field = None
        
        # Check for runId variations
        for field in ['runId', 'run_id', 'id', 'runIdentifier']:
            if field in event_data:
                run_id_field = field
                break
        
        if not run_id_field:
            return {
                'is_valid': False,
                'data': None,
                'error_message': f"Missing run ID field in event data. Available fields: {list(event_data.keys())}",
                'status_code': 400
            }
        
        # For Azure ML EventGrid events, the event type "Microsoft.MachineLearningServices.RunCompleted"
        # already indicates the run is completed, so we don't need to check a separate status field
        # However, we can optionally check for status if it exists
        run_status = None
        run_status_field = None
        
        # Check for runStatus variations (optional)
        for field in ['runStatus', 'run_status', 'status', 'state']:
            if field in event_data:
                run_status_field = field
                run_status = event_data.get(field)
                break
        
        # If status field exists, validate it's a completed status
        if run_status is not None:
            completed_statuses = ['Completed', 'completed', 'SUCCESS', 'success', 'SUCCEEDED', 'succeeded']
            
            if run_status not in completed_statuses:
                return {
                    'is_valid': False,
                    'data': None,
                    'error_message': f"Run not completed. Status: {run_status}. Only completed runs are processed.",
                    'status_code': 200  # Non-retryable - this is expected behavior for non-completed runs
                }
        else:
            # No explicit status field - assume completed since event type indicates completion
            run_status = 'Completed'
            logger.info(f"No explicit status field found, assuming 'Completed' based on event type")
        
        # Extract run ID
        run_id = event_data.get(run_id_field)
        if not run_id or not isinstance(run_id, str) or len(run_id.strip()) == 0:
            return {
                'is_valid': False,
                'data': None,
                'error_message': "Invalid or empty runId in event data",
                'status_code': 400
            }
        
        # Extract and validate storage location - try multiple possible field names and nested structures
        storage_location = None
        storage_location_fields = [
            'outputLocation', 'storageLocation', 'outputPath', 'output_location', 
            'storage_location', 'output_path', 'dataPath', 'data_path',
            'artifactLocation', 'artifact_location'
        ]
        
        for field in storage_location_fields:
            if field in event_data:
                storage_location = event_data[field]
                break
        
        # Also check nested structures like outputs.outputLocation
        if not storage_location and 'outputs' in event_data:
            outputs = event_data['outputs']
            if isinstance(outputs, dict):
                for field in storage_location_fields:
                    if field in outputs:
                        storage_location = outputs[field]
                        break
        
        # Check properties nested structure
        if not storage_location and 'properties' in event_data:
            properties = event_data['properties']
            if isinstance(properties, dict):
                for field in storage_location_fields:
                    if field in properties:
                        storage_location = properties[field]
                        break
        
        if not storage_location:
            return {
                'is_valid': False,
                'data': None,
                'error_message': f"Missing storage location in event data. Available fields: {list(event_data.keys())}. Checked fields: {storage_location_fields}",
                'status_code': 400
            }
        
        # Parse storage location URL to extract container and blob path
        try:
            parsed_url = urlparse(storage_location)
            if not parsed_url.netloc or not parsed_url.path:
                raise ValueError("Invalid URL format")
            
            # Extract container name and blob path from URL
            # Expected format: https://storage.blob.core.windows.net/container/path/to/file
            path_parts = parsed_url.path.strip('/').split('/', 1)
            if len(path_parts) < 1:
                raise ValueError("Cannot extract container name from URL")
            
            container_name = path_parts[0]
            blob_path = path_parts[1] if len(path_parts) > 1 else ""
            
        except Exception as e:
            return {
                'is_valid': False,
                'data': None,
                'error_message': f"Invalid storage location URL format: {storage_location}. Error: {str(e)}",
                'status_code': 400
            }
        
        # Validate experiment name and run type if present (optional validation)
        experiment_name = event_data.get('experimentName', 'unknown')
        run_type = event_data.get('runType', 'unknown')
        
        # Log additional event metadata for debugging
        logger.info(f"Event validation successful", extra_fields={
            'run_id': run_id,
            'experiment_name': experiment_name,
            'run_type': run_type,
            'storage_location': storage_location,
            'event_subject': event.subject,
            'event_time': event.event_time
        })
        
        # Return validated and extracted data
        return {
            'is_valid': True,
            'data': {
                'run_id': run_id.strip(),
                'run_status': run_status or 'Completed',  # Default to 'Completed' if no status field
                'storage_location': storage_location,
                'container_name': container_name,
                'blob_path': blob_path,
                'experiment_name': experiment_name,
                'run_type': run_type,
                'event_time': event.event_time,
                'event_subject': event.subject
            },
            'error_message': None,
            'status_code': 200
        }
        
    except Exception as e:
        logger.error(f"Unexpected error during event validation: {str(e)}", extra_fields={
            'error': str(e),
            'traceback': traceback.format_exc()
        })
        return {
            'is_valid': False,
            'data': None,
            'error_message': f"Internal error during event validation: {str(e)}",
            'status_code': 500
        }


def _check_idempotency(run_id: str, correlation_id: str, logger=None) -> Dict[str, Any]:
    """
    Check if this run has already been processed to prevent duplicate processing
    
    This function implements idempotency by checking if a run has already been processed.
    It uses a combination of blob storage markers and in-memory tracking to prevent
    duplicate processing of the same ML run.
    
    Args:
        run_id: The ML run ID to check
        correlation_id: The correlation ID for logging
        logger: Structured logger instance (optional)
        
    Returns:
        Dict with idempotency check result:
        {
            'should_process': bool,
            'message': str,
            'previous_processing_time': datetime or None
        }
    """
    if not logger:
        logger = get_logger("idempotency_check", correlation_id=correlation_id)
    try:
        # Create a unique processing marker based on run_id
        processing_marker = f"processing_{run_id}"
        processing_hash = hashlib.md5(processing_marker.encode()).hexdigest()
        
        # Check if we have a completion marker in blob storage
        # This would indicate the run was successfully processed before
        completion_marker = f"completed_{run_id}"
        completion_hash = hashlib.md5(completion_marker.encode()).hexdigest()
        
        # For now, we'll use a simple in-memory check with environment variables
        # In a production environment, this should use blob storage or a database
        processed_runs_env = os.environ.get('PROCESSED_RUNS', '')
        processed_runs = set(processed_runs_env.split(',')) if processed_runs_env else set()
        
        if run_id in processed_runs:
            logger.info(f"[{correlation_id}] Run {run_id} already processed (found in processed runs list)")
            return {
                'should_process': False,
                'message': f"Run {run_id} has already been processed successfully",
                'previous_processing_time': None
            }
        
        # Check for concurrent processing by looking for processing markers
        # This is a simplified implementation - in production, use blob leases or database locks
        current_processing_env = os.environ.get('CURRENT_PROCESSING', '')
        current_processing = set(current_processing_env.split(',')) if current_processing_env else set()
        
        if run_id in current_processing:
            logger.warning(f"[{correlation_id}] Run {run_id} is currently being processed by another instance")
            return {
                'should_process': False,
                'message': f"Run {run_id} is currently being processed by another function instance",
                'previous_processing_time': None
            }
        
        # Mark this run as currently being processed
        current_processing.add(run_id)
        os.environ['CURRENT_PROCESSING'] = ','.join(current_processing)
        
        logger.info(f"[{correlation_id}] Run {run_id} is new and will be processed")
        return {
            'should_process': True,
            'message': f"Run {run_id} is ready for processing",
            'previous_processing_time': None
        }
        
    except Exception as e:
        logger.error(f"[{correlation_id}] Error during idempotency check: {str(e)}", extra_fields={
            'error': str(e),
            'traceback': traceback.format_exc(),
            'run_id': run_id
        })
        
        # In case of error, allow processing to continue but log the issue
        # This prevents idempotency check failures from blocking legitimate processing
        return {
            'should_process': True,
            'message': f"Idempotency check failed, proceeding with processing: {str(e)}",
            'previous_processing_time': None
        }


def _mark_processing_complete(run_id: str, correlation_id: str, success: bool, logger=None) -> None:
    """
    Mark a run as completed (successfully or with failure) for idempotency tracking
    
    Args:
        run_id: The ML run ID that was processed
        correlation_id: The correlation ID for logging
        success: Whether the processing was successful
        logger: Structured logger instance (optional)
    """
    if not logger:
        logger = get_logger("processing_complete", correlation_id=correlation_id)
    try:
        # Remove from current processing list
        current_processing_env = os.environ.get('CURRENT_PROCESSING', '')
        current_processing = set(current_processing_env.split(',')) if current_processing_env else set()
        current_processing.discard(run_id)
        os.environ['CURRENT_PROCESSING'] = ','.join(current_processing)
        
        if success:
            # Add to processed runs list
            processed_runs_env = os.environ.get('PROCESSED_RUNS', '')
            processed_runs = set(processed_runs_env.split(',')) if processed_runs_env else set()
            processed_runs.add(run_id)
            os.environ['PROCESSED_RUNS'] = ','.join(processed_runs)
            
            logger.info(f"[{correlation_id}] Marked run {run_id} as successfully completed")
        else:
            logger.info(f"[{correlation_id}] Marked run {run_id} as failed (removed from processing list)")
            
    except Exception as e:
        logger.error(f"[{correlation_id}] Error marking processing complete: {str(e)}", extra_fields={
            'error': str(e),
            'run_id': run_id,
            'success': success
        })


def _execute_full_pipeline(
    run_id: str, 
    storage_location: str, 
    container_name: str, 
    blob_path: str, 
    correlation_id: str,
    config: Dict[str, Any],
    logger=None
) -> Dict[str, Any]:
    """
    Execute the complete ML prediction to trade execution pipeline.
    
    This function orchestrates all pipeline components:
    1. Download predictions from blob storage
    2. Process through alpha pipeline
    3. Execute trades via portfolio manager
    4. Log comprehensive audit data to Azure SQL
    5. Cleanup temporary files from blob storage
    
    Args:
        run_id: The ML run ID being processed
        storage_location: Full storage URL for the predictions
        container_name: Blob storage container name
        blob_path: Path to the predictions file within the container
        correlation_id: Correlation ID for logging
        
    Returns:
        Dict containing pipeline execution results:
        {
            'success': bool,
            'summary': dict,
            'error': str (if failed)
        }
    """
    if not logger:
        logger = get_logger("pipeline_execution", correlation_id=correlation_id, run_id=run_id)
    
    pipeline_start = datetime.utcnow()
    pipeline_metrics = {
        'run_id': run_id,
        'correlation_id': correlation_id,
        'pipeline_start': pipeline_start.isoformat(),
        'steps_completed': [],
        'steps_failed': [],
        'timing': {}
    }
    
    try:
        logger.info(f"[{correlation_id}] Starting full pipeline execution for run {run_id}")
        
        # Step 1: Initialize components
        step_start = datetime.utcnow()
        logger.info(f"[{correlation_id}] Step 1: Initializing pipeline components...")
        
        blob_manager = BlobStorageManager(blob_name=config['blob_name'], blob_key=config['blob_key'])
        prediction_processor = PredictionProcessor(
            polygon_api_key=config['polygon_api_key'],
            alpaca_api_key=config['alpaca_api_key'],
            alpaca_api_secret=config['alpaca_api_secret'],
            paper_trading=config['alpaca_paper_trading'],
            risk_aversion=config['risk_aversion'],
            max_positions=config['max_positions']
        )
        trade_logger = TradeLogger(run_id=run_id)
        
        step_duration = (datetime.utcnow() - step_start).total_seconds()
        pipeline_metrics['timing']['component_initialization'] = step_duration
        pipeline_metrics['steps_completed'].append('component_initialization')
        logger.info(f"[{correlation_id}] Components initialized in {step_duration:.2f}s")
        
        # Step 2: Download predictions from blob storage
        step_start = datetime.utcnow()
        logger.info(f"[{correlation_id}] Step 2: Downloading predictions from blob storage...")
        
        try:
            predictions_df = blob_manager.download_predictions(
                run_id=run_id,
                container_name=container_name,
                blob_path=blob_path if blob_path else None
            )
            
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['blob_download'] = step_duration
            pipeline_metrics['steps_completed'].append('blob_download')
            
            logger.info(f"[{correlation_id}] Downloaded {len(predictions_df)} predictions in {step_duration:.2f}s")
            
        except Exception as e:
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['blob_download'] = step_duration
            pipeline_metrics['steps_failed'].append('blob_download')
            error_msg = f"Failed to download predictions: {str(e)}"
            logger.error(f"[{correlation_id}] {error_msg}")
            
            return {
                'success': False,
                'error': error_msg,
                'summary': pipeline_metrics
            }
        
        # Step 3: Process predictions through alpha pipeline and execute trades
        step_start = datetime.utcnow()
        logger.info(f"[{correlation_id}] Step 3: Processing predictions through full pipeline...")
        
        try:
            pipeline_results = prediction_processor.process_predictions(predictions_df)
            
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['prediction_processing'] = step_duration
            
            if pipeline_results.get('status') == 'success':
                pipeline_metrics['steps_completed'].append('prediction_processing')
                logger.info(f"[{correlation_id}] Prediction processing completed in {step_duration:.2f}s")
                
                # Extract results for logging
                alpha_signals = pipeline_results.get('alpha_signals', {})
                enriched_data = pipeline_results.get('enriched_data', pd.DataFrame())
                trade_execution = pipeline_results.get('trade_execution', {})
                
            else:
                pipeline_metrics['steps_failed'].append('prediction_processing')
                error_msg = f"Prediction processing failed: {pipeline_results.get('error', 'Unknown error')}"
                logger.error(f"[{correlation_id}] {error_msg}")
                
                return {
                    'success': False,
                    'error': error_msg,
                    'summary': pipeline_metrics
                }
                
        except Exception as e:
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['prediction_processing'] = step_duration
            pipeline_metrics['steps_failed'].append('prediction_processing')
            error_msg = f"Prediction processing failed with exception: {str(e)}"
            logger.error(f"[{correlation_id}] {error_msg}")
            logger.error(f"[{correlation_id}] Traceback: {traceback.format_exc()}")
            
            return {
                'success': False,
                'error': error_msg,
                'summary': pipeline_metrics
            }
        
        # Step 4: Log comprehensive trade data to Azure SQL
        step_start = datetime.utcnow()
        logger.info(f"[{correlation_id}] Step 4: Logging trade execution data to SQL...")
        
        try:
            # Log detailed trade execution data
            trade_logging_success = trade_logger.log_trade_execution(
                trade_data=trade_execution,
                alpha_data=enriched_data,
                predictions_data=predictions_df
            )
            
            # Create audit summary record
            execution_summary = {
                'status': 'success',
                'processing_time_seconds': pipeline_results.get('processing_time_seconds', 0),
                'input_predictions': len(predictions_df),
                'unique_tickers': pipeline_results.get('unique_tickers', 0),
                'alpha_signals': alpha_signals,
                'trade_execution': trade_execution,
                'pipeline_start': pipeline_start.isoformat(),
                'pipeline_end': datetime.utcnow().isoformat()
            }
            
            audit_logging_success = trade_logger.create_audit_record(execution_summary)
            
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['sql_logging'] = step_duration
            
            if trade_logging_success and audit_logging_success:
                pipeline_metrics['steps_completed'].append('sql_logging')
                logger.info(f"[{correlation_id}] SQL logging completed in {step_duration:.2f}s")
            else:
                pipeline_metrics['steps_failed'].append('sql_logging')
                logger.warning(f"[{correlation_id}] SQL logging partially failed - trade_logging: {trade_logging_success}, audit_logging: {audit_logging_success}")
                # Continue with cleanup even if logging fails
                
        except Exception as e:
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['sql_logging'] = step_duration
            pipeline_metrics['steps_failed'].append('sql_logging')
            logger.error(f"[{correlation_id}] SQL logging failed: {str(e)}")
            logger.error(f"[{correlation_id}] SQL logging traceback: {traceback.format_exc()}")
            # Continue with cleanup even if logging fails
        
        # Step 5: Cleanup temporary files from blob storage
        step_start = datetime.utcnow()
        logger.info(f"[{correlation_id}] Step 5: Cleaning up temporary files...")
        
        try:
            cleanup_results = blob_manager.cleanup_run_files(
                run_id=run_id,
                container_name=container_name
            )
            
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['cleanup'] = step_duration
            
            if cleanup_results['success_count'] > 0 or cleanup_results['total_files'] == 0:
                pipeline_metrics['steps_completed'].append('cleanup')
                logger.info(f"[{correlation_id}] Cleanup completed in {step_duration:.2f}s - "
                           f"{cleanup_results['success_count']} files deleted, "
                           f"{cleanup_results['failure_count']} failed")
            else:
                pipeline_metrics['steps_failed'].append('cleanup')
                logger.warning(f"[{correlation_id}] Cleanup had issues - "
                              f"{cleanup_results['success_count']} files deleted, "
                              f"{cleanup_results['failure_count']} failed")
                
        except Exception as e:
            step_duration = (datetime.utcnow() - step_start).total_seconds()
            pipeline_metrics['timing']['cleanup'] = step_duration
            pipeline_metrics['steps_failed'].append('cleanup')
            logger.error(f"[{correlation_id}] Cleanup failed: {str(e)}")
            # Don't fail the entire pipeline for cleanup issues
        
        # Calculate total pipeline execution time
        pipeline_end = datetime.utcnow()
        total_execution_time = (pipeline_end - pipeline_start).total_seconds()
        pipeline_metrics['pipeline_end'] = pipeline_end.isoformat()
        pipeline_metrics['total_execution_time'] = total_execution_time
        
        # Create final summary
        final_summary = {
            'run_id': run_id,
            'total_execution_time': total_execution_time,
            'predictions_processed': len(predictions_df),
            'unique_tickers': pipeline_results.get('unique_tickers', 0),
            'trades_executed': trade_execution.get('trades_executed', 0),
            'execution_method': trade_execution.get('execution_method', 'unknown'),
            'steps_completed': pipeline_metrics['steps_completed'],
            'steps_failed': pipeline_metrics['steps_failed'],
            'step_timings': pipeline_metrics['timing']
        }
        
        logger.info(f"[{correlation_id}] Pipeline completed successfully in {total_execution_time:.2f}s")
        logger.info(f"[{correlation_id}] Pipeline summary: {len(pipeline_metrics['steps_completed'])} steps completed, "
                   f"{len(pipeline_metrics['steps_failed'])} steps failed")
        
        return {
            'success': True,
            'summary': final_summary
        }
        
    except Exception as e:
        pipeline_end = datetime.utcnow()
        total_execution_time = (pipeline_end - pipeline_start).total_seconds()
        pipeline_metrics['pipeline_end'] = pipeline_end.isoformat()
        pipeline_metrics['total_execution_time'] = total_execution_time
        
        error_msg = f"Pipeline failed with unhandled exception: {str(e)}"
        logger.error(f"[{correlation_id}] {error_msg}")
        logger.error(f"[{correlation_id}] Pipeline traceback: {traceback.format_exc()}")
        
        return {
            'success': False,
            'error': error_msg,
            'summary': pipeline_metrics
        }


def _get_execution_time_bucket(execution_time: float) -> str:
    """
    Categorize execution time into buckets for metrics tracking.
    
    Args:
        execution_time: Execution time in seconds
        
    Returns:
        String representing the time bucket
    """
    if execution_time < 30:
        return "fast"  # < 30 seconds
    elif execution_time < 120:
        return "normal"  # 30s - 2 minutes
    elif execution_time < 300:
        return "slow"  # 2 - 5 minutes
    else:
        return "very_slow"  # > 5 minutes


def _handle_processing_error(error: Exception, correlation_id: str, run_id: str = None,
                             alert_manager: AlertManager = None, logger=None) -> None:
    """
    Comprehensive error handling for EventGrid-triggered functions

    This function categorizes errors and logs them appropriately. For EventGrid functions,
    we don't return HTTP responses but instead raise exceptions for retryable errors
    or log and return for non-retryable errors.

    Args:
        error: The exception that occurred
        correlation_id: The correlation ID for logging
        run_id: The ML run ID if available
        alert_manager: Alert manager instance (optional)
        logger: Structured logger instance (optional)

    Returns:
        None
    """
    if not logger:
        logger = get_logger("error_handler", correlation_id=correlation_id, run_id=run_id)
    error_msg = str(error)
    error_type = type(error).__name__

    client_errors = (ValueError, KeyError, TypeError, AttributeError)
    server_errors = (ConnectionError, TimeoutError, OSError, IOError)

    # Determine retry behavior based on error type
    if isinstance(error, client_errors):
        retry_message = "This error will not be retried by EventGrid (client error)"
        should_retry = False
    elif isinstance(error, server_errors):
        retry_message = "EventGrid will retry this request (server error)"
        should_retry = True
    else:
        # Unknown error type - treat as server error to be safe
        retry_message = "EventGrid will retry this request (unknown error type)"
        should_retry = True

    # Log error with full context
    logger.error(f"[{correlation_id}] Processing failed with {error_type}: {error_msg}", extra_fields={
        'correlation_id': correlation_id,
        'error_type': error_type,
        'error_message': error_msg,
        'should_retry': should_retry,
        'retry_info': retry_message,
        'run_id': run_id,
        'traceback': traceback.format_exc(),
        'timestamp': datetime.utcnow().isoformat()
    })

    # Log business metric for error tracking
    if logger:
        logger.log_business_metric(
            "function_error_handled",
            metric_value=1,
            metric_type="counter",
            tags={
                "error_type": error_type,
                "should_retry": str(should_retry).lower()
            }
        )