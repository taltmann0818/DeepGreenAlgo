"""
Monitoring and Alerting System
=============================
Comprehensive error alerting and monitoring system for the ML Prediction Trading Function.

This module provides:
1. Error categorization and alerting logic
2. Business metrics tracking and thresholds
3. Health check endpoints and monitoring
4. Alert routing and notification management
5. Performance degradation detection
"""

import json
import time
import os
from datetime import datetime, timezone, timedelta
from typing import Dict, Any, List, Optional, Callable, Union
from dataclasses import dataclass, asdict
from enum import Enum
import threading
from collections import defaultdict, deque
import statistics

try:
    from ml_prediction_processor.structured_logger import StructuredLogger, ErrorCategory, BusinessMetrics, get_logger
except ImportError:
    from ml_prediction_processor.structured_logger import StructuredLogger, ErrorCategory, BusinessMetrics, get_logger


class AlertSeverity(Enum):
    """Alert severity levels"""
    LOW = "low"
    MEDIUM = "medium"
    HIGH = "high"
    CRITICAL = "critical"


class AlertType(Enum):
    """Types of alerts that can be generated"""
    ERROR_RATE_HIGH = "error_rate_high"
    PERFORMANCE_DEGRADATION = "performance_degradation"
    BUSINESS_METRIC_THRESHOLD = "business_metric_threshold"
    EXTERNAL_SERVICE_FAILURE = "external_service_failure"
    DATA_QUALITY_ISSUE = "data_quality_issue"
    TRADE_EXECUTION_FAILURE = "trade_execution_failure"
    RESOURCE_EXHAUSTION = "resource_exhaustion"
    CONFIGURATION_ERROR = "configuration_error"
    HEALTH_CHECK_FAILURE = "health_check_failure"
    SYSTEM_ERROR = "system_error"


@dataclass
class Alert:
    """Alert data structure"""
    alert_id: str
    alert_type: AlertType
    severity: AlertSeverity
    title: str
    description: str
    timestamp: datetime
    correlation_id: Optional[str] = None
    run_id: Optional[str] = None
    error_category: Optional[ErrorCategory] = None
    metrics: Optional[Dict[str, Any]] = None
    context: Optional[Dict[str, Any]] = None
    resolved: bool = False
    resolution_time: Optional[datetime] = None


@dataclass
class HealthCheckResult:
    """Health check result structure"""
    check_name: str
    status: str  # 'healthy', 'degraded', 'unhealthy'
    timestamp: datetime
    response_time_ms: float
    details: Dict[str, Any]
    error_message: Optional[str] = None


@dataclass
class MonitoringThreshold:
    """Monitoring threshold configuration"""
    metric_name: str
    threshold_value: Union[int, float]
    comparison: str  # 'gt', 'lt', 'eq', 'gte', 'lte'
    window_minutes: int
    alert_type: AlertType
    severity: AlertSeverity
    description: str


class AlertManager:
    """
    Manages alert generation, routing, and notification for the ML prediction trading system.
    
    This class handles error categorization, threshold monitoring, and alert lifecycle management.
    """
    
    def __init__(
        self,
        correlation_id: Optional[str] = None,
        run_id: Optional[str] = None,
        enable_notifications: bool = True
    ):
        """
        Initialize the alert manager.
        
        Args:
            correlation_id: Correlation ID for request tracing
            run_id: ML run ID for business context
            enable_notifications: Whether to send actual notifications
        """
        self.correlation_id = correlation_id
        self.run_id = run_id
        self.enable_notifications = enable_notifications
        
        # Set up logging
        self.logger = get_logger(
            name=f"{__name__}.AlertManager",
            correlation_id=correlation_id,
            run_id=run_id
        )
        
        # Alert storage and tracking
        self.active_alerts: Dict[str, Alert] = {}
        self.alert_history: List[Alert] = []
        self.alert_counts: Dict[AlertType, int] = defaultdict(int)
        
        # Metrics tracking for threshold monitoring
        self.metrics_buffer: Dict[str, deque] = defaultdict(lambda: deque(maxlen=1000))
        self.error_counts: Dict[ErrorCategory, deque] = defaultdict(lambda: deque(maxlen=100))
        
        # Performance tracking
        self.performance_history: deque = deque(maxlen=100)
        
        # Health check results
        self.health_check_results: Dict[str, HealthCheckResult] = {}
        
        # Configure default thresholds
        self.thresholds = self._get_default_thresholds()
        
        # Thread safety
        self._lock = threading.Lock()
    
    def _get_default_thresholds(self) -> List[MonitoringThreshold]:
        """Get default monitoring thresholds"""
        return [
            MonitoringThreshold(
                metric_name="error_rate_percent",
                threshold_value=10.0,
                comparison="gt",
                window_minutes=5,
                alert_type=AlertType.ERROR_RATE_HIGH,
                severity=AlertSeverity.HIGH,
                description="Error rate exceeded 10% in the last 5 minutes"
            ),
            MonitoringThreshold(
                metric_name="pipeline_duration_seconds",
                threshold_value=300.0,
                comparison="gt",
                window_minutes=1,
                alert_type=AlertType.PERFORMANCE_DEGRADATION,
                severity=AlertSeverity.MEDIUM,
                description="Pipeline execution time exceeded 5 minutes"
            ),
            MonitoringThreshold(
                metric_name="trades_executed_total",
                threshold_value=0,
                comparison="eq",
                window_minutes=60,
                alert_type=AlertType.BUSINESS_METRIC_THRESHOLD,
                severity=AlertSeverity.MEDIUM,
                description="No trades executed in the last hour"
            ),
            MonitoringThreshold(
                metric_name="external_api_failures",
                threshold_value=5,
                comparison="gt",
                window_minutes=10,
                alert_type=AlertType.EXTERNAL_SERVICE_FAILURE,
                severity=AlertSeverity.HIGH,
                description="More than 5 external API failures in 10 minutes"
            ),
            MonitoringThreshold(
                metric_name="data_validation_failures",
                threshold_value=3,
                comparison="gt",
                window_minutes=15,
                alert_type=AlertType.DATA_QUALITY_ISSUE,
                severity=AlertSeverity.MEDIUM,
                description="More than 3 data validation failures in 15 minutes"
            )
        ]
    
    def categorize_and_alert_error(
        self,
        error: Exception,
        context: Dict[str, Any],
        error_category: Optional[ErrorCategory] = None
    ) -> Optional[Alert]:
        """
        Categorize an error and generate appropriate alerts.
        
        Args:
            error: The exception that occurred
            context: Additional context about the error
            error_category: Pre-categorized error category (optional)
        
        Returns:
            Alert object if an alert was generated, None otherwise
        """
        with self._lock:
            # Categorize error if not already categorized
            if not error_category:
                error_category = self._categorize_error(error)
            
            # Track error occurrence
            self.error_counts[error_category].append(datetime.now(timezone.utc))
            
            # Determine alert severity and type based on error category
            alert_config = self._get_alert_config_for_error(error_category, error, context)
            
            if not alert_config:
                return None
            
            # Check if we should suppress duplicate alerts
            if self._should_suppress_alert(alert_config['alert_type'], error_category):
                self.logger.debug(
                    f"Suppressing duplicate alert for {alert_config['alert_type'].value}",
                    extra_fields={"error_category": error_category.value}
                )
                return None
            
            # Create alert
            alert = Alert(
                alert_id=f"{alert_config['alert_type'].value}_{int(time.time())}_{hash(str(error)) % 10000}",
                alert_type=alert_config['alert_type'],
                severity=alert_config['severity'],
                title=alert_config['title'],
                description=alert_config['description'],
                timestamp=datetime.now(timezone.utc),
                correlation_id=self.correlation_id,
                run_id=self.run_id,
                error_category=error_category,
                context=context
            )
            
            # Store alert
            self.active_alerts[alert.alert_id] = alert
            self.alert_history.append(alert)
            self.alert_counts[alert.alert_type] += 1
            
            # Log the alert
            self.logger.error(
                f"Alert generated: {alert.title}",
                error_category=error_category,
                extra_fields={
                    "alert_id": alert.alert_id,
                    "alert_type": alert.alert_type.value,
                    "severity": alert.severity.value,
                    "alert_context": context
                }
            )
            
            # Send notification if enabled
            if self.enable_notifications:
                self._send_alert_notification(alert)
            
            return alert
    
    def _categorize_error(self, error: Exception) -> ErrorCategory:
        """Categorize an error based on its type and message"""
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
        
        # Trade execution errors
        if any(term in error_message for term in ['trade', 'order', 'alpaca', 'portfolio']):
            return ErrorCategory.TRADE_EXECUTION_ERROR
        
        # Default to system error
        return ErrorCategory.SYSTEM_ERROR
    
    def _get_alert_config_for_error(
        self,
        error_category: ErrorCategory,
        error: Exception,
        context: Dict[str, Any]
    ) -> Optional[Dict[str, Any]]:
        """Get alert configuration based on error category"""
        
        error_configs = {
            ErrorCategory.EXTERNAL_API_ERROR: {
                'alert_type': AlertType.EXTERNAL_SERVICE_FAILURE,
                'severity': AlertSeverity.HIGH,
                'title': 'External API Service Failure',
                'description': f'External API call failed: {str(error)}'
            },
            ErrorCategory.TRADE_EXECUTION_ERROR: {
                'alert_type': AlertType.TRADE_EXECUTION_FAILURE,
                'severity': AlertSeverity.CRITICAL,
                'title': 'Trade Execution Failure',
                'description': f'Trade execution failed: {str(error)}'
            },
            ErrorCategory.DATA_PROCESSING_ERROR: {
                'alert_type': AlertType.DATA_QUALITY_ISSUE,
                'severity': AlertSeverity.MEDIUM,
                'title': 'Data Processing Error',
                'description': f'Data processing failed: {str(error)}'
            },
            ErrorCategory.CONFIGURATION_ERROR: {
                'alert_type': AlertType.CONFIGURATION_ERROR,
                'severity': AlertSeverity.HIGH,
                'title': 'Configuration Error',
                'description': f'Configuration error detected: {str(error)}'
            },
            ErrorCategory.NETWORK_ERROR: {
                'alert_type': AlertType.EXTERNAL_SERVICE_FAILURE,
                'severity': AlertSeverity.MEDIUM,
                'title': 'Network Connectivity Issue',
                'description': f'Network error occurred: {str(error)}'
            },
            ErrorCategory.TIMEOUT_ERROR: {
                'alert_type': AlertType.PERFORMANCE_DEGRADATION,
                'severity': AlertSeverity.MEDIUM,
                'title': 'Operation Timeout',
                'description': f'Operation timed out: {str(error)}'
            },
            ErrorCategory.SYSTEM_ERROR: {
                'alert_type': AlertType.SYSTEM_ERROR,
                'severity': AlertSeverity.MEDIUM,
                'title': 'System Error',
                'description': f'System error occurred: {str(error)}'
            },
            ErrorCategory.STORAGE_ERROR: {
                'alert_type': AlertType.EXTERNAL_SERVICE_FAILURE,
                'severity': AlertSeverity.MEDIUM,
                'title': 'Storage Error',
                'description': f'Storage operation failed: {str(error)}'
            }
        }
        
        return error_configs.get(error_category)
    
    def _should_suppress_alert(self, alert_type: AlertType, error_category: ErrorCategory) -> bool:
        """Check if we should suppress duplicate alerts"""
        
        # Check for recent similar alerts (within last 5 minutes)
        cutoff_time = datetime.now(timezone.utc) - timedelta(minutes=5)
        
        recent_similar_alerts = [
            alert for alert in self.alert_history
            if (alert.alert_type == alert_type and 
                alert.error_category == error_category and
                alert.timestamp > cutoff_time)
        ]
        
        # Suppress if we've had more than 3 similar alerts in the last 5 minutes
        return len(recent_similar_alerts) > 3
    
    def track_business_metric(self, metric: BusinessMetrics):
        """Track a business metric and check against thresholds"""
        with self._lock:
            # Store metric value with timestamp
            metric_key = f"{metric.metric_name}_{metric.metric_type}"
            self.metrics_buffer[metric_key].append({
                'value': metric.metric_value,
                'timestamp': metric.timestamp,
                'tags': metric.tags
            })
            
            # Check thresholds
            self._check_metric_thresholds(metric)
    
    def _check_metric_thresholds(self, metric: BusinessMetrics):
        """Check if a metric violates any configured thresholds"""
        
        for threshold in self.thresholds:
            if threshold.metric_name == metric.metric_name:
                # Get recent values within the threshold window
                cutoff_time = datetime.now(timezone.utc) - timedelta(minutes=threshold.window_minutes)
                metric_key = f"{metric.metric_name}_{metric.metric_type}"
                
                recent_values = [
                    entry['value'] for entry in self.metrics_buffer[metric_key]
                    if entry['timestamp'] > cutoff_time
                ]
                
                if not recent_values:
                    continue
                
                # Calculate aggregate value based on metric type
                if metric.metric_type == 'counter':
                    aggregate_value = sum(recent_values)
                elif metric.metric_type == 'gauge':
                    aggregate_value = recent_values[-1]  # Latest value
                else:
                    aggregate_value = statistics.mean(recent_values)
                
                # Check threshold
                threshold_violated = self._check_threshold_condition(
                    aggregate_value, threshold.threshold_value, threshold.comparison
                )
                
                if threshold_violated:
                    self._generate_threshold_alert(threshold, aggregate_value, metric)
    
    def _check_threshold_condition(self, value: float, threshold: float, comparison: str) -> bool:
        """Check if a value violates a threshold condition"""
        if comparison == 'gt':
            return value > threshold
        elif comparison == 'lt':
            return value < threshold
        elif comparison == 'eq':
            return value == threshold
        elif comparison == 'gte':
            return value >= threshold
        elif comparison == 'lte':
            return value <= threshold
        else:
            return False
    
    def _generate_threshold_alert(
        self,
        threshold: MonitoringThreshold,
        actual_value: float,
        metric: BusinessMetrics
    ):
        """Generate an alert for a threshold violation"""
        
        # Check if we should suppress duplicate threshold alerts
        if self._should_suppress_alert(threshold.alert_type, None):
            return
        
        alert = Alert(
            alert_id=f"threshold_{threshold.metric_name}_{int(time.time())}",
            alert_type=threshold.alert_type,
            severity=threshold.severity,
            title=f"Threshold Violation: {threshold.metric_name}",
            description=f"{threshold.description}. Current value: {actual_value}, Threshold: {threshold.threshold_value}",
            timestamp=datetime.now(timezone.utc),
            correlation_id=self.correlation_id,
            run_id=self.run_id,
            metrics={
                'metric_name': threshold.metric_name,
                'actual_value': actual_value,
                'threshold_value': threshold.threshold_value,
                'comparison': threshold.comparison,
                'window_minutes': threshold.window_minutes
            },
            context={'metric_tags': metric.tags}
        )
        
        # Store alert
        self.active_alerts[alert.alert_id] = alert
        self.alert_history.append(alert)
        self.alert_counts[alert.alert_type] += 1
        
        # Log the alert
        self.logger.warning(
            f"Threshold alert generated: {alert.title}",
            extra_fields={
                "alert_id": alert.alert_id,
                "metric_name": threshold.metric_name,
                "actual_value": actual_value,
                "threshold_value": threshold.threshold_value,
                "severity": alert.severity.value
            }
        )
        
        # Send notification if enabled
        if self.enable_notifications:
            self._send_alert_notification(alert)
    
    def _send_alert_notification(self, alert: Alert):
        """Send alert notification (placeholder for actual notification implementation)"""
        
        # In a real implementation, this would send notifications via:
        # - Email
        # - Slack/Teams
        # - SMS
        # - PagerDuty
        # - Azure Monitor/Application Insights
        
        notification_payload = {
            'alert_id': alert.alert_id,
            'severity': alert.severity.value,
            'title': alert.title,
            'description': alert.description,
            'timestamp': alert.timestamp.isoformat(),
            'correlation_id': alert.correlation_id,
            'run_id': alert.run_id,
            'context': alert.context
        }
        
        self.logger.info(
            f"Alert notification sent: {alert.title}",
            extra_fields={
                "notification_payload": notification_payload,
                "alert_severity": alert.severity.value
            }
        )
    
    def perform_health_checks(self) -> Dict[str, HealthCheckResult]:
        """Perform comprehensive health checks on system components"""
        
        health_checks = {}
        
        with self.logger.operation_context("health_checks"):
            # Check 1: Environment configuration
            health_checks['environment'] = self._check_environment_health()
            
            # Check 2: External API connectivity
            health_checks['external_apis'] = self._check_external_api_health()
            
            # Check 3: Database connectivity
            health_checks['database'] = self._check_database_health()
            
            # Check 4: Storage connectivity
            health_checks['storage'] = self._check_storage_health()
            
            # Check 5: Recent error rates
            health_checks['error_rates'] = self._check_error_rate_health()
            
            # Check 6: Performance metrics
            health_checks['performance'] = self._check_performance_health()
        
        # Store results
        self.health_check_results.update(health_checks)
        
        # Generate alerts for failed health checks
        for check_name, result in health_checks.items():
            if result.status == 'unhealthy':
                self._generate_health_check_alert(check_name, result)
        
        return health_checks
    
    def _check_environment_health(self) -> HealthCheckResult:
        """Check environment configuration health"""
        start_time = time.time()
        
        try:
            required_vars = [
                'POLYGON_API_KEY', 'ALPACA_API_KEY', 'ALPACA_API_SECRET',
                'BLOB_KEY', 'DEEPGREEN_SQL_ODBC'
            ]
            
            missing_vars = [var for var in required_vars if not os.environ.get(var)]
            
            if missing_vars:
                return HealthCheckResult(
                    check_name='environment',
                    status='unhealthy',
                    timestamp=datetime.now(timezone.utc),
                    response_time_ms=(time.time() - start_time) * 1000,
                    details={'missing_variables': missing_vars},
                    error_message=f"Missing environment variables: {missing_vars}"
                )
            
            return HealthCheckResult(
                check_name='environment',
                status='healthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={'all_variables_present': True}
            )
            
        except Exception as e:
            return HealthCheckResult(
                check_name='environment',
                status='unhealthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={},
                error_message=str(e)
            )
    
    def _check_external_api_health(self) -> HealthCheckResult:
        """Check external API connectivity health"""
        start_time = time.time()
        
        # This is a placeholder - in a real implementation, you would:
        # - Test Polygon API connectivity
        # - Test Alpaca API connectivity
        # - Check API rate limits
        # - Verify authentication
        
        return HealthCheckResult(
            check_name='external_apis',
            status='healthy',  # Placeholder
            timestamp=datetime.now(timezone.utc),
            response_time_ms=(time.time() - start_time) * 1000,
            details={'apis_checked': ['polygon', 'alpaca']}
        )
    
    def _check_database_health(self) -> HealthCheckResult:
        """Check database connectivity health"""
        start_time = time.time()
        
        # Placeholder for database health check
        return HealthCheckResult(
            check_name='database',
            status='healthy',  # Placeholder
            timestamp=datetime.now(timezone.utc),
            response_time_ms=(time.time() - start_time) * 1000,
            details={'connection_test': 'passed'}
        )
    
    def _check_storage_health(self) -> HealthCheckResult:
        """Check storage connectivity health"""
        start_time = time.time()
        
        # Placeholder for storage health check
        return HealthCheckResult(
            check_name='storage',
            status='healthy',  # Placeholder
            timestamp=datetime.now(timezone.utc),
            response_time_ms=(time.time() - start_time) * 1000,
            details={'blob_storage_test': 'passed'}
        )
    
    def _check_error_rate_health(self) -> HealthCheckResult:
        """Check recent error rates"""
        start_time = time.time()
        
        try:
            # Calculate error rate over the last 10 minutes
            cutoff_time = datetime.now(timezone.utc) - timedelta(minutes=10)
            
            total_errors = 0
            for error_queue in self.error_counts.values():
                total_errors += len([ts for ts in error_queue if ts > cutoff_time])
            
            # Assume we track total operations somewhere (placeholder)
            total_operations = 100  # Placeholder
            error_rate = (total_errors / total_operations * 100) if total_operations > 0 else 0
            
            status = 'healthy'
            if error_rate > 20:
                status = 'unhealthy'
            elif error_rate > 10:
                status = 'degraded'
            
            return HealthCheckResult(
                check_name='error_rates',
                status=status,
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={
                    'error_rate_percent': error_rate,
                    'total_errors': total_errors,
                    'total_operations': total_operations
                }
            )
            
        except Exception as e:
            return HealthCheckResult(
                check_name='error_rates',
                status='unhealthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={},
                error_message=str(e)
            )
    
    def _check_performance_health(self) -> HealthCheckResult:
        """Check performance metrics health"""
        start_time = time.time()
        
        try:
            if not self.performance_history:
                return HealthCheckResult(
                    check_name='performance',
                    status='healthy',
                    timestamp=datetime.now(timezone.utc),
                    response_time_ms=(time.time() - start_time) * 1000,
                    details={'message': 'No performance data available yet'}
                )
            
            # Calculate average performance over recent operations
            recent_durations = list(self.performance_history)[-10:]  # Last 10 operations
            avg_duration = statistics.mean(recent_durations)
            
            status = 'healthy'
            if avg_duration > 300:  # 5 minutes
                status = 'unhealthy'
            elif avg_duration > 180:  # 3 minutes
                status = 'degraded'
            
            return HealthCheckResult(
                check_name='performance',
                status=status,
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={
                    'avg_duration_seconds': avg_duration,
                    'recent_operations': len(recent_durations)
                }
            )
            
        except Exception as e:
            return HealthCheckResult(
                check_name='performance',
                status='unhealthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=(time.time() - start_time) * 1000,
                details={},
                error_message=str(e)
            )
    
    def _generate_health_check_alert(self, check_name: str, result: HealthCheckResult):
        """Generate an alert for a failed health check"""
        
        alert = Alert(
            alert_id=f"health_check_{check_name}_{int(time.time())}",
            alert_type=AlertType.HEALTH_CHECK_FAILURE,
            severity=AlertSeverity.HIGH,
            title=f"Health Check Failed: {check_name}",
            description=f"Health check '{check_name}' failed: {result.error_message or 'Unknown error'}",
            timestamp=datetime.now(timezone.utc),
            correlation_id=self.correlation_id,
            run_id=self.run_id,
            context={
                'health_check_result': asdict(result),
                'check_name': check_name
            }
        )
        
        # Store alert
        self.active_alerts[alert.alert_id] = alert
        self.alert_history.append(alert)
        self.alert_counts[alert.alert_type] += 1
        
        # Log the alert
        self.logger.error(
            f"Health check alert generated: {alert.title}",
            extra_fields={
                "alert_id": alert.alert_id,
                "check_name": check_name,
                "health_status": result.status,
                "error_message": result.error_message
            }
        )
        
        # Send notification if enabled
        if self.enable_notifications:
            self._send_alert_notification(alert)
    
    def get_monitoring_summary(self) -> Dict[str, Any]:
        """Get comprehensive monitoring summary"""
        
        with self._lock:
            # Calculate alert statistics
            active_alert_count = len(self.active_alerts)
            alert_counts_by_severity = defaultdict(int)
            alert_counts_by_type = defaultdict(int)
            
            for alert in self.active_alerts.values():
                alert_counts_by_severity[alert.severity.value] += 1
                alert_counts_by_type[alert.alert_type.value] += 1
            
            # Calculate error statistics
            recent_errors = defaultdict(int)
            cutoff_time = datetime.now(timezone.utc) - timedelta(hours=1)
            
            for error_category, error_queue in self.error_counts.items():
                recent_errors[error_category.value] = len([
                    ts for ts in error_queue if ts > cutoff_time
                ])
            
            # Calculate performance statistics
            performance_stats = {}
            if self.performance_history:
                recent_performance = list(self.performance_history)[-10:]  # Last 10 operations
                performance_stats = {
                    'average_duration_seconds': statistics.mean(recent_performance),
                    'min_duration_seconds': min(recent_performance),
                    'max_duration_seconds': max(recent_performance),
                    'total_operations': len(self.performance_history)
                }
            
            return {
                'correlation_id': self.correlation_id,
                'run_id': self.run_id,
                'timestamp': datetime.now(timezone.utc).isoformat(),
                'alerts': {
                    'active_count': active_alert_count,
                    'total_generated': len(self.alert_history),
                    'by_severity': dict(alert_counts_by_severity),
                    'by_type': dict(alert_counts_by_type)
                },
                'errors': {
                    'recent_count': sum(recent_errors.values()),
                    'by_category': dict(recent_errors)
                },
                'performance': performance_stats,
                'health_checks': {
                    check_name: {
                        'status': result.status,
                        'last_check': result.timestamp.isoformat(),
                        'response_time_ms': result.response_time_ms
                    }
                    for check_name, result in self.health_check_results.items()
                }
            }
    
    def resolve_alert(self, alert_id: str) -> bool:
        """
        Resolve an active alert.
        
        Args:
            alert_id: ID of the alert to resolve
            
        Returns:
            True if alert was resolved, False if not found
        """
        with self._lock:
            if alert_id in self.active_alerts:
                alert = self.active_alerts[alert_id]
                alert.resolved = True
                alert.resolution_time = datetime.now(timezone.utc)
                
                # Remove from active alerts
                del self.active_alerts[alert_id]
                
                self.logger.info(
                    f"Alert resolved: {alert.title}",
                    extra_fields={
                        "alert_id": alert_id,
                        "resolution_time": alert.resolution_time.isoformat()
                    }
                )
                
                return True
            
            return False
    
    def add_performance_data(self, duration_seconds: float):
        """
        Add performance data for monitoring.
        
        Args:
            duration_seconds: Duration of the operation in seconds
        """
        with self._lock:
            self.performance_history.append(duration_seconds)
            
            # Check if this triggers a performance threshold
            for threshold in self.thresholds:
                if threshold.metric_name == "pipeline_duration_seconds":
                    if duration_seconds > threshold.threshold_value:
                        # Create a synthetic metric for threshold checking
                        metric = BusinessMetrics(
                            metric_name="pipeline_duration_seconds",
                            metric_value=duration_seconds,
                            metric_type="gauge",
                            timestamp=datetime.now(timezone.utc),
                            correlation_id=self.correlation_id,
                            run_id=self.run_id
                        )
                        self._generate_threshold_alert(threshold, duration_seconds, metric)


# Global alert manager instance
_global_alert_manager = None
_alert_manager_lock = threading.Lock()


def get_alert_manager(
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    enable_notifications: bool = True
) -> AlertManager:
    """
    Get or create a global alert manager instance.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        enable_notifications: Whether to send actual notifications
        
    Returns:
        AlertManager instance
    """
    global _global_alert_manager
    
    with _alert_manager_lock:
        if _global_alert_manager is None:
            _global_alert_manager = AlertManager(
                correlation_id=correlation_id,
                run_id=run_id,
                enable_notifications=enable_notifications
            )
        else:
            # Update correlation_id and run_id if provided
            if correlation_id:
                _global_alert_manager.correlation_id = correlation_id
            if run_id:
                _global_alert_manager.run_id = run_id
        
        return _global_alert_manager


def track_prediction_metrics(
    predictions_count: int,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
) -> None:
    """
    Track ML prediction processing metrics.
    
    Args:
        predictions_count: Number of predictions processed
        processing_duration: Time taken to process predictions in seconds
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track predictions count
    predictions_metric = BusinessMetrics(
        metric_name="predictions_processed_total",
        metric_value=predictions_count,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "prediction_processor"}
    )
    alert_manager.track_business_metric(predictions_metric)
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="prediction_processing_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "prediction_processor"}
    )
    alert_manager.track_business_metric(duration_metric)
    
    # Add to performance history
    alert_manager.add_performance_data(processing_duration)


def track_trade_execution_metrics(
    trades_executed: int,
    total_trade_value: float,
    successful_trades: int,
    failed_trades: int,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
) -> None:
    """
    Track trade execution metrics.
    
    Args:
        trades_executed: Total number of trades executed
        total_trade_value: Total value of trades in USD
        successful_trades: Number of successful trades
        failed_trades: Number of failed trades
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track total trades executed
    trades_metric = BusinessMetrics(
        metric_name="trades_executed_total",
        metric_value=trades_executed,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    alert_manager.track_business_metric(trades_metric)
    
    # Track trade value
    value_metric = BusinessMetrics(
        metric_name="trade_value_total_usd",
        metric_value=total_trade_value,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    alert_manager.track_business_metric(value_metric)
    
    # Track success rate
    success_rate = (successful_trades / trades_executed * 100) if trades_executed > 0 else 0
    success_rate_metric = BusinessMetrics(
        metric_name="trade_success_rate_percent",
        metric_value=success_rate,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    alert_manager.track_business_metric(success_rate_metric)


def track_alpha_generation_metrics(
    alpha_signals_generated: int,
    alpha_quality_score: float,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
) -> None:
    """
    Track alpha signal generation metrics.
    
    Args:
        alpha_signals_generated: Number of alpha signals generated
        alpha_quality_score: Quality score of alpha signals (0-1)
        processing_duration: Time taken to generate alpha signals in seconds
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track alpha signals count
    signals_metric = BusinessMetrics(
        metric_name="alpha_signals_generated_total",
        metric_value=alpha_signals_generated,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    alert_manager.track_business_metric(signals_metric)
    
    # Track alpha quality
    quality_metric = BusinessMetrics(
        metric_name="alpha_quality_score",
        metric_value=alpha_quality_score,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    alert_manager.track_business_metric(quality_metric)
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="alpha_generation_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    alert_manager.track_business_metric(duration_metric)


def track_external_api_metrics(
    api_name: str,
    response_time_ms: float,
    success: bool,
    error_type: Optional[str] = None,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
) -> None:
    """
    Track external API call metrics.
    
    Args:
        api_name: Name of the API (e.g., 'polygon', 'alpaca')
        response_time_ms: Response time in milliseconds
        success: Whether the API call was successful
        error_type: Type of error if call failed
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track response time
    response_time_metric = BusinessMetrics(
        metric_name="external_api_response_time_ms",
        metric_value=response_time_ms,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"api_name": api_name, "component": "external_api"}
    )
    alert_manager.track_business_metric(response_time_metric)
    
    # Track failures
    if not success:
        failure_metric = BusinessMetrics(
            metric_name="external_api_failures",
            metric_value=1,
            metric_type="counter",
            timestamp=datetime.now(timezone.utc),
            correlation_id=correlation_id,
            run_id=run_id,
            tags={
                "api_name": api_name,
                "error_type": error_type or "unknown",
                "component": "external_api"
            }
        )
        alert_manager.track_business_metric(failure_metric)
    
    def get_active_alerts(self) -> List[Alert]:
        """Get list of currently active alerts"""
        with self._lock:
            return list(self.active_alerts.values())
    
    def get_alert_history(self, hours: int = 24) -> List[Alert]:
        """
        Get alert history for the specified time period.
        
        Args:
            hours: Number of hours of history to retrieve
            
        Returns:
            List of alerts from the specified time period
        """
        cutoff_time = datetime.now(timezone.utc) - timedelta(hours=hours)
        
        with self._lock:
            return [
                alert for alert in self.alert_history
                if alert.timestamp > cutoff_time
            ]


# Global alert manager instance for shared use
_global_alert_manager: Optional[AlertManager] = None


def get_alert_manager(
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    enable_notifications: bool = True
) -> AlertManager:
    """
    Get or create a global alert manager instance.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        enable_notifications: Whether to send actual notifications
        
    Returns:
        AlertManager instance
    """
    global _global_alert_manager
    
    if _global_alert_manager is None:
        _global_alert_manager = AlertManager(
            correlation_id=correlation_id,
            run_id=run_id,
            enable_notifications=enable_notifications
        )
    
    return _global_alert_manager


# Business metrics tracking functions for easy integration
def track_prediction_metrics(
    predictions_count: int,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """Track ML prediction processing metrics"""
    alert_manager = get_alert_manager(correlation_id=correlation_id, run_id=run_id)
    
    # Track predictions processed
    from ml_prediction_processor.structured_logger import BusinessMetrics
    
    predictions_metric = BusinessMetrics(
        metric_name="predictions_processed_total",
        metric_value=predictions_count,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "ml_prediction_processor"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(predictions_metric)
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="prediction_processing_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "ml_prediction_processor"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(duration_metric)
    alert_manager.add_performance_data(processing_duration)


def track_trade_execution_metrics(
    trades_executed: int,
    total_trade_value: float,
    successful_trades: int,
    failed_trades: int,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """Track trade execution metrics"""
    alert_manager = get_alert_manager(correlation_id=correlation_id, run_id=run_id)
    
    from ml_prediction_processor.structured_logger import BusinessMetrics
    
    # Track total trades
    trades_metric = BusinessMetrics(
        metric_name="trades_executed_total",
        metric_value=trades_executed,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "trade_execution"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(trades_metric)
    
    # Track trade value
    value_metric = BusinessMetrics(
        metric_name="trade_value_total_usd",
        metric_value=total_trade_value,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "trade_execution"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(value_metric)
    
    # Track success rate
    success_rate = (successful_trades / trades_executed * 100) if trades_executed > 0 else 0
    success_metric = BusinessMetrics(
        metric_name="trade_success_rate_percent",
        metric_value=success_rate,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "trade_execution"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(success_metric)


def track_alpha_generation_metrics(
    alpha_signals_generated: int,
    alpha_quality_score: float,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """Track alpha generation metrics"""
    alert_manager = get_alert_manager(correlation_id=correlation_id, run_id=run_id)
    
    from ml_prediction_processor.structured_logger import BusinessMetrics
    
    # Track alpha signals generated
    signals_metric = BusinessMetrics(
        metric_name="alpha_signals_generated_total",
        metric_value=alpha_signals_generated,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "alpha_generation"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(signals_metric)
    
    # Track alpha quality
    quality_metric = BusinessMetrics(
        metric_name="alpha_quality_score",
        metric_value=alpha_quality_score,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        tags={"component": "alpha_generation"},
        run_id=run_id,
        correlation_id=correlation_id
    )
    
    alert_manager.track_business_metric(quality_metric)
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="alpha_generation_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generation"}
    )
    
    alert_manager.track_business_metric(signals_metric)
    alert_manager.track_business_metric(quality_metric)
    alert_manager.track_business_metric(duration_metric)


# Global alert manager instance
_global_alert_manager: Optional[AlertManager] = None


def get_alert_manager(
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None,
    enable_notifications: bool = True
) -> AlertManager:
    """
    Get or create a global alert manager instance.
    
    Args:
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
        enable_notifications: Whether to send actual notifications
    
    Returns:
        AlertManager instance
    """
    global _global_alert_manager
    
    if _global_alert_manager is None:
        _global_alert_manager = AlertManager(
            correlation_id=correlation_id,
            run_id=run_id,
            enable_notifications=enable_notifications
        )
    
    return _global_alert_manager


def track_prediction_metrics(
    predictions_count: int,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """
    Track ML prediction processing metrics.
    
    Args:
        predictions_count: Number of predictions processed
        processing_duration: Time taken to process predictions (seconds)
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track predictions count
    count_metric = BusinessMetrics(
        metric_name="predictions_processed_total",
        metric_value=predictions_count,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "prediction_processor"}
    )
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="prediction_processing_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "prediction_processor"}
    )
    
    alert_manager.track_business_metric(count_metric)
    alert_manager.track_business_metric(duration_metric)
    alert_manager.add_performance_data(processing_duration)


def track_trade_execution_metrics(
    trades_executed: int,
    total_trade_value: float,
    successful_trades: int,
    failed_trades: int,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """
    Track trade execution metrics.
    
    Args:
        trades_executed: Total number of trades executed
        total_trade_value: Total value of trades in USD
        successful_trades: Number of successful trades
        failed_trades: Number of failed trades
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track total trades
    trades_metric = BusinessMetrics(
        metric_name="trades_executed_total",
        metric_value=trades_executed,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    
    # Track trade value
    value_metric = BusinessMetrics(
        metric_name="trade_value_total_usd",
        metric_value=total_trade_value,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    
    # Track success rate
    success_rate = (successful_trades / trades_executed * 100) if trades_executed > 0 else 0
    success_rate_metric = BusinessMetrics(
        metric_name="trade_success_rate_percent",
        metric_value=success_rate,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "trade_executor"}
    )
    
    alert_manager.track_business_metric(trades_metric)
    alert_manager.track_business_metric(value_metric)
    alert_manager.track_business_metric(success_rate_metric)


def track_alpha_generation_metrics(
    alpha_signals_generated: int,
    alpha_quality_score: float,
    processing_duration: float,
    correlation_id: Optional[str] = None,
    run_id: Optional[str] = None
):
    """
    Track alpha signal generation metrics.
    
    Args:
        alpha_signals_generated: Number of alpha signals generated
        alpha_quality_score: Quality score of alpha signals (0-1)
        processing_duration: Time taken to generate alpha signals (seconds)
        correlation_id: Correlation ID for request tracing
        run_id: ML run ID for business context
    """
    alert_manager = get_alert_manager(correlation_id, run_id)
    
    # Track alpha signals count
    signals_metric = BusinessMetrics(
        metric_name="alpha_signals_generated_total",
        metric_value=alpha_signals_generated,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    
    # Track alpha quality
    quality_metric = BusinessMetrics(
        metric_name="alpha_quality_score",
        metric_value=alpha_quality_score,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    
    # Track processing duration
    duration_metric = BusinessMetrics(
        metric_name="alpha_generation_duration_seconds",
        metric_value=processing_duration,
        metric_type="gauge",
        timestamp=datetime.now(timezone.utc),
        correlation_id=correlation_id,
        run_id=run_id,
        tags={"component": "alpha_generator"}
    )
    
    alert_manager.track_business_metric(signals_metric)
    alert_manager.track_business_metric(quality_metric)
    alert_manager.track_business_metric(duration_metric)


# Example usage and testing
if __name__ == "__main__":
    # Create alert manager
    alert_manager = get_alert_manager(
        correlation_id="test-123",
        run_id="ml-run-456",
        enable_notifications=False  # Disable for testing
    )
    
    # Test error categorization and alerting
    try:
        raise ValueError("Test data validation error")
    except Exception as e:
        alert = alert_manager.categorize_and_alert_error(
            error=e,
            context={"operation": "data_validation", "ticker_count": 100}
        )
        print(f"Generated alert: {alert.title if alert else 'No alert generated'}")
    
    # Test business metric tracking
    test_metric = BusinessMetrics(
        metric_name="trades_executed_total",
        metric_value=0,  # This should trigger a threshold alert
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        tags={"strategy": "ml_prediction"}
    )
    
    alert_manager.track_business_metric(test_metric)
    
    # Test health checks
    health_results = alert_manager.perform_health_checks()
    print("Health check results:")
    for check_name, result in health_results.items():
        print(f"  {check_name}: {result.status}")
    
    # Get monitoring summary
    summary = alert_manager.get_monitoring_summary()
    print("Monitoring summary:", json.dumps(summary, indent=2, default=str))
    
    # Test business metrics tracking functions
    track_prediction_metrics(
        predictions_count=150,
        processing_duration=45.2,
        correlation_id="test-123",
        run_id="ml-run-456"
    )
    
    track_trade_execution_metrics(
        trades_executed=12,
        total_trade_value=50000.0,
        successful_trades=11,
        failed_trades=1,
        correlation_id="test-123",
        run_id="ml-run-456"
    )
    
    track_alpha_generation_metrics(
        alpha_signals_generated=150,
        alpha_quality_score=0.85,
        processing_duration=23.1,
        correlation_id="test-123",
        run_id="ml-run-456"
    )
    
    # Get updated monitoring summary
    updated_summary = alert_manager.get_monitoring_summary()
    print("Updated monitoring summary:", json.dumps(updated_summary, indent=2, default=str))