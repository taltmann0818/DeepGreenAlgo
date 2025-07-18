"""
Structured Logger
================
Comprehensive structured logging implementation for the ML Prediction Trading Function.

This module provides:
1. Structured JSON logging with correlation IDs
2. Performance metrics tracking
3. Business metrics logging
4. Error categorization and context
5. Request tracing across pipeline components
"""

import logging
import json
import time
import uuid
from datetime import datetime, timezone, timedelta
from typing import Dict, Any, Optional, List, Union
from contextlib import contextmanager
from functools import wraps
import traceback
import threading
from dataclasses import dataclass, asdict
from enum import Enum


class LogLevel(Enum):
    """Log levels for structured logging"""
    DEBUG = "DEBUG"
    INFO = "INFO"
    WARNING = "WARNING"
    ERROR = "ERROR"
    CRITICAL = "CRITICAL"


class ErrorCategory(Enum):
    """Error categories for better error handling and alerting"""
    VALIDATION_ERROR = "validation_error"
    EXTERNAL_API_ERROR = "external_api_error"
    DATA_PROCESSING_ERROR = "data_processing_error"
    TRADE_EXECUTION_ERROR = "trade_execution_error"
    STORAGE_ERROR = "storage_error"
    CONFIGURATION_ERROR = "configuration_error"
    NETWORK_ERROR = "network_error"
    TIMEOUT_ERROR = "timeout_error"
    BUSINESS_LOGIC_ERROR = "business_logic_error"
    SYSTEM_ERROR = "system_error"


@dataclass
class PerformanceMetrics:
    """Performance metrics for pipeline operations"""
    operation_name: str
    start_time: datetime
    end_time: Optional[datetime] = None
    duration_seconds: Optional[float] = None
    memory_usage_mb: Optional[float] = None
    cpu_usage_percent: Optional[float] = None
    records_processed: Optional[int] = None
    throughput_per_second: Optional[float] = None
    success: bool = True
    error_message: Optional[str] = None


@dataclass
class BusinessMetrics:
    """Business metrics for trading operations"""
    metric_name: str
    metric_value: Union[int, float, str]
    metric_type: str  # 'counter', 'gauge', 'histogram'
    timestamp: datetime
    tags: Dict[str, str]
    run_id: Optional[str] = None
    correlation_id: Optional[str] = None


class StructuredLogger:
    """
    Enhanced structured logger with correlation IDs, performance tracking, and business metrics.
    
    This logger provides comprehensive logging capabilities for the ML prediction trading pipeline,
    including request tracing, performance monitoring, and business metrics collection.
    """
    
    def __init__(
        self,
        name: str,
        correlation_id: Optional[str] = None,
        run_id: Optional[str] = None,
        log_level: LogLevel = LogLevel.INFO
    ):
        """
        Initialize the structured logger.
        
        Args:
            name: Logger name (typically module or component name)
            correlation_id: Correlation ID for request tracing
            run_id: ML run ID for business context
            log_level: Minimum log level to output
        """
        self.name = name
        self.correlation_id = correlation_id or str(uuid.uuid4())
        self.run_id = run_id
        self.log_level = log_level
        
        # Thread-local storage for context
        self._local = threading.local()
        
        # Initialize Python logger
        self.logger = logging.getLogger(name)
        self.logger.setLevel(getattr(logging, log_level.value))
        
        # Configure JSON formatter if not already configured
        if not self.logger.handlers:
            handler = logging.StreamHandler()
            handler.setFormatter(self._get_json_formatter())
            self.logger.addHandler(handler)
        
        # Performance metrics storage
        self._performance_metrics: List[PerformanceMetrics] = []
        self._business_metrics: List[BusinessMetrics] = []
        
        # Context stack for nested operations
        self._context_stack: List[Dict[str, Any]] = []
    
    def _get_json_formatter(self) -> logging.Formatter:
        """Create a JSON formatter for structured logging"""
        class JSONFormatter(logging.Formatter):
            def format(self, record):
                log_entry = {
                    'timestamp': datetime.now(timezone.utc).isoformat(),
                    'level': record.levelname,
                    'logger': record.name,
                    'message': record.getMessage(),
                    'module': record.module,
                    'function': record.funcName,
                    'line': record.lineno
                }
                
                # Add extra fields if present
                if hasattr(record, 'extra_fields'):
                    log_entry.update(record.extra_fields)
                
                return json.dumps(log_entry, default=str)
        
        return JSONFormatter()
    
    def _create_log_entry(
        self,
        level: LogLevel,
        message: str,
        extra_fields: Optional[Dict[str, Any]] = None,
        error_category: Optional[ErrorCategory] = None,
        performance_metrics: Optional[PerformanceMetrics] = None,
        business_metrics: Optional[BusinessMetrics] = None
    ) -> Dict[str, Any]:
        """Create a structured log entry with all context"""
        
        # Base log entry
        log_entry = {
            'timestamp': datetime.now(timezone.utc).isoformat(),
            'level': level.value,
            'message': message,
            'correlation_id': self.correlation_id,
            'run_id': self.run_id,
            'logger_name': self.name
        }
        
        # Add current context from stack
        if self._context_stack:
            log_entry['context'] = self._context_stack[-1].copy()
        
        # Add extra fields
        if extra_fields:
            log_entry.update(extra_fields)
        
        # Add error categorization
        if error_category:
            log_entry['error_category'] = error_category.value
        
        # Add performance metrics
        if performance_metrics:
            log_entry['performance_metrics'] = asdict(performance_metrics)
        
        # Add business metrics
        if business_metrics:
            log_entry['business_metrics'] = asdict(business_metrics)
        
        return log_entry
    
    def _log(
        self,
        level: LogLevel,
        message: str,
        extra_fields: Optional[Dict[str, Any]] = None,
        error_category: Optional[ErrorCategory] = None,
        performance_metrics: Optional[PerformanceMetrics] = None,
        business_metrics: Optional[BusinessMetrics] = None,
        exc_info: bool = False
    ):
        """Internal logging method"""
        
        # Create structured log entry
        log_entry = self._create_log_entry(
            level=level,
            message=message,
            extra_fields=extra_fields,
            error_category=error_category,
            performance_metrics=performance_metrics,
            business_metrics=business_metrics
        )
        
        # Log using Python logger
        python_level = getattr(logging, level.value)
        self.logger.log(
            python_level,
            message,
            extra={'extra_fields': log_entry},
            exc_info=exc_info
        )
        
        # Store metrics for later analysis
        if performance_metrics:
            self._performance_metrics.append(performance_metrics)
        
        if business_metrics:
            self._business_metrics.append(business_metrics)
    
    def debug(self, message: str, **kwargs):
        """Log debug message"""
        self._log(LogLevel.DEBUG, message, **kwargs)
    
    def info(self, message: str, **kwargs):
        """Log info message"""
        self._log(LogLevel.INFO, message, **kwargs)
    
    def warning(self, message: str, **kwargs):
        """Log warning message"""
        self._log(LogLevel.WARNING, message, **kwargs)
    
    def error(
        self,
        message: str,
        error_category: Optional[ErrorCategory] = None,
        exc_info: bool = True,
        **kwargs
    ):
        """Log error message with categorization"""
        self._log(
            LogLevel.ERROR,
            message,
            error_category=error_category,
            exc_info=exc_info,
            **kwargs
        )
    
    def critical(
        self,
        message: str,
        error_category: Optional[ErrorCategory] = None,
        exc_info: bool = True,
        **kwargs
    ):
        """Log critical message with categorization"""
        self._log(
            LogLevel.CRITICAL,
            message,
            error_category=error_category,
            exc_info=exc_info,
            **kwargs
        )
    
    @contextmanager
    def operation_context(self, operation_name: str, **context_fields):
        """
        Context manager for tracking operations with automatic performance metrics.
        
        Args:
            operation_name: Name of the operation being tracked
            **context_fields: Additional context fields to include in logs
        
        Usage:
            with logger.operation_context("download_predictions", ticker_count=100):
                # Operation code here
                pass
        """
        # Create performance metrics tracker
        perf_metrics = PerformanceMetrics(
            operation_name=operation_name,
            start_time=datetime.now(timezone.utc)
        )
        
        # Add context to stack
        context = {
            'operation': operation_name,
            'operation_start': perf_metrics.start_time.isoformat(),
            **context_fields
        }
        self._context_stack.append(context)
        
        # Log operation start
        self.info(
            f"Starting operation: {operation_name}",
            extra_fields={'operation_context': context}
        )
        
        try:
            yield self
            
            # Mark as successful
            perf_metrics.success = True
            
        except Exception as e:
            # Mark as failed and capture error
            perf_metrics.success = False
            perf_metrics.error_message = str(e)
            
            # Log the error with context
            self.error(
                f"Operation failed: {operation_name}",
                error_category=self._categorize_error(e),
                extra_fields={
                    'operation_context': context,
                    'error_details': str(e),
                    'error_type': type(e).__name__
                }
            )
            
            raise
            
        finally:
            # Complete performance metrics
            perf_metrics.end_time = datetime.now(timezone.utc)
            perf_metrics.duration_seconds = (
                perf_metrics.end_time - perf_metrics.start_time
            ).total_seconds()
            
            # Calculate throughput if records were processed
            if perf_metrics.records_processed and perf_metrics.duration_seconds > 0:
                perf_metrics.throughput_per_second = (
                    perf_metrics.records_processed / perf_metrics.duration_seconds
                )
            
            # Log operation completion
            status = "completed successfully" if perf_metrics.success else "failed"
            self.info(
                f"Operation {status}: {operation_name}",
                performance_metrics=perf_metrics,
                extra_fields={
                    'operation_context': context,
                    'duration_seconds': perf_metrics.duration_seconds,
                    'success': perf_metrics.success
                }
            )
            
            # Remove context from stack
            if self._context_stack:
                self._context_stack.pop()
    
    def _categorize_error(self, error: Exception) -> ErrorCategory:
        """Automatically categorize errors based on exception type and message"""
        error_type = type(error).__name__
        error_message = str(error).lower()
        
        # Network and connection errors
        if any(term in error_type.lower() for term in ['connection', 'network', 'timeout', 'http']):
            return ErrorCategory.NETWORK_ERROR
        
        if any(term in error_message for term in ['timeout', 'timed out', 'connection']):
            return ErrorCategory.TIMEOUT_ERROR
        
        # API errors
        if any(term in error_message for term in ['api', 'unauthorized', '401', '403', '429']):
            return ErrorCategory.EXTERNAL_API_ERROR
        
        # Data processing errors
        if any(term in error_type.lower() for term in ['value', 'type', 'key', 'index', 'attribute']):
            return ErrorCategory.DATA_PROCESSING_ERROR
        
        # Storage errors
        if any(term in error_message for term in ['blob', 'storage', 'file not found', 'access denied']):
            return ErrorCategory.STORAGE_ERROR
        
        # Configuration errors
        if any(term in error_message for term in ['environment', 'config', 'missing', 'invalid']):
            return ErrorCategory.CONFIGURATION_ERROR
        
        # Default to system error
        return ErrorCategory.SYSTEM_ERROR
    
    def log_performance_metric(
        self,
        operation_name: str,
        duration_seconds: float,
        records_processed: Optional[int] = None,
        success: bool = True,
        error_message: Optional[str] = None,
        **extra_fields
    ):
        """Log a performance metric"""
        
        perf_metrics = PerformanceMetrics(
            operation_name=operation_name,
            start_time=datetime.now(timezone.utc) - timedelta(seconds=duration_seconds),
            end_time=datetime.now(timezone.utc),
            duration_seconds=duration_seconds,
            records_processed=records_processed,
            success=success,
            error_message=error_message
        )
        
        if records_processed and duration_seconds > 0:
            perf_metrics.throughput_per_second = records_processed / duration_seconds
        
        self.info(
            f"Performance metric: {operation_name}",
            performance_metrics=perf_metrics,
            extra_fields=extra_fields
        )
    
    def log_business_metric(
        self,
        metric_name: str,
        metric_value: Union[int, float, str],
        metric_type: str = 'gauge',
        tags: Optional[Dict[str, str]] = None,
        **extra_fields
    ):
        """Log a business metric"""
        
        business_metrics = BusinessMetrics(
            metric_name=metric_name,
            metric_value=metric_value,
            metric_type=metric_type,
            timestamp=datetime.now(timezone.utc),
            tags=tags or {},
            run_id=self.run_id,
            correlation_id=self.correlation_id
        )
        
        self.info(
            f"Business metric: {metric_name} = {metric_value}",
            business_metrics=business_metrics,
            extra_fields=extra_fields
        )
    
    def get_performance_summary(self) -> Dict[str, Any]:
        """Get summary of all performance metrics collected"""
        if not self._performance_metrics:
            return {}
        
        # Group metrics by operation
        operations = {}
        for metric in self._performance_metrics:
            op_name = metric.operation_name
            if op_name not in operations:
                operations[op_name] = {
                    'count': 0,
                    'total_duration': 0,
                    'success_count': 0,
                    'failure_count': 0,
                    'total_records': 0,
                    'durations': []
                }
            
            op_stats = operations[op_name]
            op_stats['count'] += 1
            op_stats['total_duration'] += metric.duration_seconds or 0
            op_stats['durations'].append(metric.duration_seconds or 0)
            
            if metric.success:
                op_stats['success_count'] += 1
            else:
                op_stats['failure_count'] += 1
            
            if metric.records_processed:
                op_stats['total_records'] += metric.records_processed
        
        # Calculate summary statistics
        summary = {}
        for op_name, stats in operations.items():
            durations = stats['durations']
            summary[op_name] = {
                'total_executions': stats['count'],
                'success_rate': stats['success_count'] / stats['count'] if stats['count'] > 0 else 0,
                'total_duration_seconds': stats['total_duration'],
                'average_duration_seconds': stats['total_duration'] / stats['count'] if stats['count'] > 0 else 0,
                'min_duration_seconds': min(durations) if durations else 0,
                'max_duration_seconds': max(durations) if durations else 0,
                'total_records_processed': stats['total_records']
            }
        
        return {
            'correlation_id': self.correlation_id,
            'run_id': self.run_id,
            'summary_timestamp': datetime.now(timezone.utc).isoformat(),
            'operations': summary,
            'total_operations': len(summary)
        }
    
    def get_business_metrics_summary(self) -> Dict[str, Any]:
        """Get summary of all business metrics collected"""
        if not self._business_metrics:
            return {}
        
        # Group metrics by name and type
        metrics_summary = {}
        for metric in self._business_metrics:
            key = f"{metric.metric_name}_{metric.metric_type}"
            if key not in metrics_summary:
                metrics_summary[key] = {
                    'metric_name': metric.metric_name,
                    'metric_type': metric.metric_type,
                    'values': [],
                    'timestamps': [],
                    'tags': metric.tags
                }
            
            metrics_summary[key]['values'].append(metric.metric_value)
            metrics_summary[key]['timestamps'].append(metric.timestamp.isoformat())
        
        return {
            'correlation_id': self.correlation_id,
            'run_id': self.run_id,
            'summary_timestamp': datetime.now(timezone.utc).isoformat(),
            'metrics': metrics_summary,
            'total_metrics': len(metrics_summary)
        }
    
    def create_child_logger(self, name_suffix: str) -> 'StructuredLogger':
        """Create a child logger with the same correlation context"""
        child_name = f"{self.name}.{name_suffix}"
        return StructuredLogger(
            name=child_name,
            correlation_id=self.correlation_id,
            run_id=self.run_id,
            log_level=self.log_level
        )


def performance_monitor(operation_name: str):
    """
    Decorator for automatic performance monitoring of functions.
    
    Args:
        operation_name: Name of the operation being monitored
    
    Usage:
        @performance_monitor("process_predictions")
        def process_predictions(data):
            # Function implementation
            return result
    """
    def decorator(func):
        @wraps(func)
        def wrapper(*args, **kwargs):
            # Try to find a logger in the arguments
            logger = None
            for arg in args:
                if isinstance(arg, StructuredLogger):
                    logger = arg
                    break
                elif hasattr(arg, 'logger') and isinstance(arg.logger, StructuredLogger):
                    logger = arg.logger
                    break
            
            # If no logger found, create a default one
            if not logger:
                logger = StructuredLogger(func.__module__)
            
            # Use operation context for monitoring
            with logger.operation_context(operation_name):
                return func(*args, **kwargs)
        
        return wrapper
    return decorator


# Global logger factory
def get_logger(
    name: str,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    log_level: LogLevel = LogLevel.INFO
) -> StructuredLogger:
    """
    Factory function to create structured loggers.
    
    Args:
        name: Logger name
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        log_level: Minimum log level
    
    Returns:
        StructuredLogger instance
    """
    return StructuredLogger(
        name=name,
        correlation_id=correlation_id,
        run_id=run_id,
        log_level=log_level
    )


# Example usage and testing
if __name__ == "__main__":
    # Create a logger
    logger = get_logger("test_module", correlation_id="test-123", run_id="ml-run-456")
    
    # Test basic logging
    logger.info("Starting test operations")
    
    # Test operation context
    with logger.operation_context("test_operation", param1="value1"):
        logger.info("Inside operation context")
        
        # Test performance metric
        logger.log_performance_metric(
            "data_processing",
            duration_seconds=1.5,
            records_processed=1000,
            success=True
        )
        
        # Test business metric
        logger.log_business_metric(
            "trades_executed",
            metric_value=5,
            metric_type="counter",
            tags={"strategy": "ml_prediction"}
        )
    
    # Test error logging
    try:
        raise ValueError("Test error for categorization")
    except Exception as e:
        logger.error("Test error occurred", error_category=ErrorCategory.DATA_PROCESSING_ERROR)
    
    # Get summaries
    perf_summary = logger.get_performance_summary()
    business_summary = logger.get_business_metrics_summary()
    
    print("Performance Summary:", json.dumps(perf_summary, indent=2, default=str))
    print("Business Metrics Summary:", json.dumps(business_summary, indent=2, default=str))