"""
Monitoring Integration Utilities
===============================
Integration utilities for incorporating monitoring and alerting into the main ML prediction function.

This module provides easy-to-use functions for integrating the monitoring system
into the main prediction processing pipeline.
"""

import time
from datetime import datetime, timezone
from typing import Dict, Any, Optional, Callable
from contextlib import contextmanager

try:
    from ml_prediction_processor.monitoring_alerts import (
        get_alert_manager, track_prediction_metrics, track_trade_execution_metrics,
        track_alpha_generation_metrics, AlertManager
    )
    from ml_prediction_processor.structured_logger import get_logger, LogLevel, ErrorCategory
except ImportError:
    from ml_prediction_processor.monitoring_alerts import (
        get_alert_manager, track_prediction_metrics, track_trade_execution_metrics,
        track_alpha_generation_metrics, AlertManager
    )
    from ml_prediction_processor.structured_logger import get_logger, LogLevel, ErrorCategory


class MonitoringContext:
    """
    Context manager for monitoring function execution with automatic metrics tracking.
    
    This class provides a convenient way to wrap function execution with comprehensive
    monitoring, error handling, and metrics tracking.
    """
    
    def __init__(
        self,
        operation_name: str,
        correlation_id: Optional[str] = None,
        run_id: Optional[str] = None,
        enable_notifications: bool = True
    ):
        """
        Initialize monitoring context.
        
        Args:
            operation_name: Name of the operation being monitored
            correlation_id: Correlation ID for request tracing
            run_id: ML run ID for business context
            enable_notifications: Whether to send alert notifications
        """
        self.operation_name = operation_name
        self.correlation_id = correlation_id
        self.run_id = run_id
        self.enable_notifications = enable_notifications
        
        # Initialize monitoring components
        self.alert_manager = get_alert_manager(
            correlation_id=correlation_id,
            run_id=run_id,
            enable_notifications=enable_notifications
        )
        
        self.logger = get_logger(
            name=f"monitoring.{operation_name}",
            correlation_id=correlation_id,
            run_id=run_id,
            log_level=LogLevel.INFO
        )
        
        # Timing and metrics
        self.start_time = None
        self.end_time = None
        self.success = False
        self.error_occurred = None
        self.metrics = {}
    
    def __enter__(self):
        """Enter the monitoring context"""
        self.start_time = time.time()
        
        self.logger.info(
            f"Starting operation: {self.operation_name}",
            extra_fields={
                "operation": self.operation_name,
                "start_time": datetime.now(timezone.utc).isoformat()
            }
        )
        
        return self
    
    def __exit__(self, exc_type, exc_val, exc_tb):
        """Exit the monitoring context with automatic metrics tracking"""
        self.end_time = time.time()
        duration = self.end_time - self.start_time
        
        # Determine success status
        self.success = exc_type is None
        self.error_occurred = exc_val
        
        # Log completion
        if self.success:
            self.logger.info(
                f"Operation completed successfully: {self.operation_name}",
                extra_fields={
                    "operation": self.operation_name,
                    "duration_seconds": duration,
                    "success": True
                }
            )
        else:
            self.logger.error(
                f"Operation failed: {self.operation_name}",
                error_category=ErrorCategory.SYSTEM_ERROR,
                extra_fields={
                    "operation": self.operation_name,
                    "duration_seconds": duration,
                    "success": False,
                    "error_type": type(exc_val).__name__ if exc_val else "Unknown",
                    "error_message": str(exc_val) if exc_val else "Unknown error"
                }
            )
            
            # Generate alert for the error
            if exc_val:
                self.alert_manager.categorize_and_alert_error(
                    error=exc_val,
                    context={
                        "operation": self.operation_name,
                        "duration_seconds": duration,
                        "correlation_id": self.correlation_id,
                        "run_id": self.run_id
                    }
                )
        
        # Track performance data
        self.alert_manager.add_performance_data(duration)
        
        # Log performance metric
        self.logger.log_performance_metric(
            operation_name=self.operation_name,
            duration_seconds=duration,
            records_processed=self.metrics.get('records_processed', 0),
            success=self.success
        )
    
    def add_metric(self, key: str, value: Any):
        """Add a custom metric to track"""
        self.metrics[key] = value
    
    def track_records_processed(self, count: int):
        """Track the number of records processed"""
        self.add_metric('records_processed', count)
    
    def get_duration(self) -> Optional[float]:
        """Get the current or final duration of the operation"""
        if self.start_time is None:
            return None
        
        end_time = self.end_time or time.time()
        return end_time - self.start_time


@contextmanager
def monitor_operation(
    operation_name: str,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    enable_notifications: bool = True
):
    """
    Context manager for monitoring operations.
    
    Args:
        operation_name: Name of the operation being monitored
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        enable_notifications: Whether to send alert notifications
    
    Yields:
        MonitoringContext: Context object for tracking metrics
    """
    with MonitoringContext(
        operation_name=operation_name,
        correlation_id=correlation_id,
        run_id=run_id,
        enable_notifications=enable_notifications
    ) as context:
        yield context


def monitor_function_execution(
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    enable_notifications: bool = True
):
    """
    Decorator for monitoring function execution.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        enable_notifications: Whether to send alert notifications
    
    Returns:
        Decorator function
    """
    def decorator(func: Callable):
        def wrapper(*args, **kwargs):
            operation_name = f"{func.__module__}.{func.__name__}"
            
            with monitor_operation(
                operation_name=operation_name,
                correlation_id=correlation_id,
                run_id=run_id,
                enable_notifications=enable_notifications
            ) as context:
                result = func(*args, **kwargs)
                
                # Try to extract metrics from result if it's a dict
                if isinstance(result, dict):
                    if 'records_processed' in result:
                        context.track_records_processed(result['records_processed'])
                
                return result
        
        return wrapper
    return decorator


def track_pipeline_metrics(
    pipeline_stage: str,
    records_processed: int,
    processing_duration: float,
    success: bool = True,
    additional_metrics: Optional[Dict[str, Any]] = None,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """
    Track metrics for a specific pipeline stage.
    
    Args:
        pipeline_stage: Name of the pipeline stage
        records_processed: Number of records processed
        processing_duration: Time taken to process (seconds)
        success: Whether the processing was successful
        additional_metrics: Additional metrics to track
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    logger = get_logger(
        name=f"pipeline_metrics.{pipeline_stage}",
        correlation_id=correlation_id,
        run_id=run_id
    )
    
    # Log the pipeline stage completion
    logger.info(
        f"Pipeline stage completed: {pipeline_stage}",
        extra_fields={
            "pipeline_stage": pipeline_stage,
            "records_processed": records_processed,
            "processing_duration": processing_duration,
            "success": success,
            "additional_metrics": additional_metrics or {}
        }
    )
    
    # Track business metrics based on pipeline stage
    if pipeline_stage == "prediction_processing":
        track_prediction_metrics(
            predictions_count=records_processed,
            processing_duration=processing_duration,
            correlation_id=correlation_id,
            run_id=run_id
        )
    elif pipeline_stage == "alpha_generation":
        alpha_quality = additional_metrics.get('alpha_quality_score', 0.0) if additional_metrics else 0.0
        track_alpha_generation_metrics(
            alpha_signals_generated=records_processed,
            alpha_quality_score=alpha_quality,
            processing_duration=processing_duration,
            correlation_id=correlation_id,
            run_id=run_id
        )
    elif pipeline_stage == "trade_execution":
        successful_trades = additional_metrics.get('successful_trades', 0) if additional_metrics else 0
        failed_trades = additional_metrics.get('failed_trades', 0) if additional_metrics else 0
        total_value = additional_metrics.get('total_trade_value', 0.0) if additional_metrics else 0.0
        
        track_trade_execution_metrics(
            trades_executed=records_processed,
            total_trade_value=total_value,
            successful_trades=successful_trades,
            failed_trades=failed_trades,
            correlation_id=correlation_id,
            run_id=run_id
        )


def perform_health_check_and_alert(
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
) -> Dict[str, Any]:
    """
    Perform comprehensive health checks and generate alerts if needed.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    
    Returns:
        Dictionary containing health check results
    """
    alert_manager = get_alert_manager(
        correlation_id=correlation_id,
        run_id=run_id,
        enable_notifications=True
    )
    
    # Perform health checks
    health_results = alert_manager.perform_health_checks()
    
    # Get monitoring summary
    monitoring_summary = alert_manager.get_monitoring_summary()
    
    return {
        'health_checks': health_results,
        'monitoring_summary': monitoring_summary,
        'overall_status': _calculate_overall_health_status(health_results)
    }


def _calculate_overall_health_status(health_results: Dict[str, Any]) -> str:
    """Calculate overall health status from individual check results"""
    if not health_results:
        return 'unhealthy'
    
    unhealthy_count = 0
    degraded_count = 0
    
    for result in health_results.values():
        status = result.status if hasattr(result, 'status') else result.get('status', 'unknown')
        
        if status == 'unhealthy':
            unhealthy_count += 1
        elif status == 'degraded':
            degraded_count += 1
    
    total_checks = len(health_results)
    
    # If more than 50% of checks are unhealthy, overall status is unhealthy
    if unhealthy_count > total_checks * 0.5:
        return 'unhealthy'
    
    # If any critical checks are unhealthy, overall status is unhealthy
    critical_checks = ['environment', 'database', 'storage']
    for check_name in critical_checks:
        if check_name in health_results:
            result = health_results[check_name]
            status = result.status if hasattr(result, 'status') else result.get('status', 'unknown')
            if status == 'unhealthy':
                return 'unhealthy'
    
    # If there are any unhealthy or degraded checks, status is degraded
    if unhealthy_count > 0 or degraded_count > 0:
        return 'degraded'
    
    # All checks are healthy
    return 'healthy'


# Example usage functions for integration with main function
def initialize_monitoring(correlation_id: str, run_id: str) -> AlertManager:
    """
    Initialize monitoring for the main function execution.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    
    Returns:
        AlertManager instance for the execution
    """
    return get_alert_manager(
        correlation_id=correlation_id,
        run_id=run_id,
        enable_notifications=True
    )


def finalize_monitoring(
    alert_manager: AlertManager,
    execution_success: bool,
    total_duration: float,
    summary_metrics: Dict[str, Any]
):
    """
    Finalize monitoring at the end of function execution.
    
    Args:
        alert_manager: AlertManager instance
        execution_success: Whether the overall execution was successful
        total_duration: Total execution time in seconds
        summary_metrics: Summary metrics from the execution
    """
    logger = get_logger(
        name="monitoring.finalization",
        correlation_id=alert_manager.correlation_id,
        run_id=alert_manager.run_id
    )
    
    # Log final execution summary
    logger.info(
        "Function execution completed",
        extra_fields={
            "execution_success": execution_success,
            "total_duration_seconds": total_duration,
            "summary_metrics": summary_metrics
        }
    )
    
    # Track final performance data
    alert_manager.add_performance_data(total_duration)
    
    # Get final monitoring summary
    final_summary = alert_manager.get_monitoring_summary()
    
    logger.info(
        "Final monitoring summary",
        extra_fields={"monitoring_summary": final_summary}
    )