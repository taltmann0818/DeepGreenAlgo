"""
Health Check Endpoint
====================
HTTP-triggered health check endpoint for the ML Prediction Trading Function.

This module provides comprehensive health checks that can be called by monitoring systems
to verify the function's operational status and dependencies.
"""

import azure.functions as func
import json
import os
from datetime import datetime, timezone
from typing import Dict, Any

from ml_prediction_processor.monitoring_alerts import AlertManager
from ml_prediction_processor.structured_logger import get_logger, LogLevel


def main(req: func.HttpRequest) -> func.HttpResponse:
    """
    HTTP-triggered health check endpoint.
    
    This endpoint performs comprehensive health checks on all system components
    and returns a detailed health status report.
    
    Args:
        req: HTTP request object
        
    Returns:
        HTTP response with health check results
    """
    correlation_id = req.headers.get('x-correlation-id', f"health-{int(datetime.now(timezone.utc).timestamp())}")
    
    # Set up logging
    logger = get_logger(
        name="health_check_endpoint",
        correlation_id=correlation_id,
        log_level=LogLevel.INFO
    )
    
    # Initialize alert manager for health checks
    alert_manager = AlertManager(
        correlation_id=correlation_id,
        enable_notifications=False  # Don't send notifications for health checks
    )
    
    logger.info("Health check endpoint called", extra_fields={
        'correlation_id': correlation_id,
        'user_agent': req.headers.get('user-agent', 'unknown'),
        'remote_addr': req.headers.get('x-forwarded-for', 'unknown')
    })
    
    try:
        # Perform comprehensive health checks
        health_results = alert_manager.perform_health_checks()
        
        # Calculate overall health status
        overall_status = _calculate_overall_health_status(health_results)
        
        # Create response payload
        response_payload = {
            'status': overall_status,
            'timestamp': datetime.now(timezone.utc).isoformat(),
            'correlation_id': correlation_id,
            'function_name': 'ml-prediction-trading-function',
            'version': '1.0.0',
            'health_checks': {}
        }
        
        # Add detailed health check results
        for check_name, result in health_results.items():
            response_payload['health_checks'][check_name] = {
                'status': result.status,
                'response_time_ms': result.response_time_ms,
                'details': result.details,
                'error_message': result.error_message,
                'timestamp': result.timestamp.isoformat()
            }
        
        # Add system information
        response_payload['system_info'] = _get_system_info()
        
        # Add monitoring summary
        monitoring_summary = alert_manager.get_monitoring_summary()
        if monitoring_summary:
            response_payload['monitoring_summary'] = monitoring_summary
        
        # Determine HTTP status code based on health
        if overall_status == 'healthy':
            status_code = 200
        elif overall_status == 'degraded':
            status_code = 200  # Still return 200 for degraded but functional
        else:  # unhealthy
            status_code = 503  # Service Unavailable
        
        logger.info(f"Health check completed with status: {overall_status}", extra_fields={
            'overall_status': overall_status,
            'checks_performed': len(health_results),
            'status_code': status_code
        })
        
        return func.HttpResponse(
            json.dumps(response_payload, indent=2, default=str),
            status_code=status_code,
            mimetype="application/json",
            headers={
                'Cache-Control': 'no-cache, no-store, must-revalidate',
                'Pragma': 'no-cache',
                'Expires': '0'
            }
        )
        
    except Exception as e:
        logger.error(f"Health check endpoint failed: {str(e)}", extra_fields={
            'error_type': type(e).__name__,
            'error_message': str(e)
        })
        
        # Return error response
        error_response = {
            'status': 'unhealthy',
            'timestamp': datetime.now(timezone.utc).isoformat(),
            'correlation_id': correlation_id,
            'error': {
                'type': type(e).__name__,
                'message': str(e)
            }
        }
        
        return func.HttpResponse(
            json.dumps(error_response, indent=2, default=str),
            status_code=500,
            mimetype="application/json"
        )


def _calculate_overall_health_status(health_results: Dict[str, Any]) -> str:
    """
    Calculate overall health status based on individual check results.
    
    Args:
        health_results: Dictionary of health check results
        
    Returns:
        Overall health status: 'healthy', 'degraded', or 'unhealthy'
    """
    if not health_results:
        return 'unhealthy'
    
    unhealthy_count = 0
    degraded_count = 0
    healthy_count = 0
    
    for result in health_results.values():
        if result.status == 'unhealthy':
            unhealthy_count += 1
        elif result.status == 'degraded':
            degraded_count += 1
        else:
            healthy_count += 1
    
    total_checks = len(health_results)
    
    # If more than 50% of checks are unhealthy, overall status is unhealthy
    if unhealthy_count > total_checks * 0.5:
        return 'unhealthy'
    
    # If any critical checks are unhealthy, overall status is unhealthy
    critical_checks = ['environment', 'database', 'storage']
    for check_name in critical_checks:
        if check_name in health_results and health_results[check_name].status == 'unhealthy':
            return 'unhealthy'
    
    # If there are any unhealthy or degraded checks, status is degraded
    if unhealthy_count > 0 or degraded_count > 0:
        return 'degraded'
    
    # All checks are healthy
    return 'healthy'


def _get_system_info() -> Dict[str, Any]:
    """
    Get system information for health check response.
    
    Returns:
        Dictionary containing system information
    """
    return {
        'python_version': os.sys.version,
        'platform': os.name,
        'environment_variables_count': len(os.environ),
        'function_app_name': os.environ.get('WEBSITE_SITE_NAME', 'unknown'),
        'resource_group': os.environ.get('WEBSITE_RESOURCE_GROUP', 'unknown'),
        'subscription_id': os.environ.get('WEBSITE_OWNER_NAME', 'unknown'),
        'region': os.environ.get('REGION_NAME', 'unknown'),
        'instance_id': os.environ.get('WEBSITE_INSTANCE_ID', 'unknown')
    }