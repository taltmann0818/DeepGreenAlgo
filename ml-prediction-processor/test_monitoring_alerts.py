"""
Test Suite for Monitoring and Alerting System
============================================
Comprehensive tests for the monitoring alerts, business metrics tracking,
and health check functionality.
"""

import unittest
import json
import time
from datetime import datetime, timezone, timedelta
from unittest.mock import Mock, patch, MagicMock

# Import the modules to test
import sys
import os
sys.path.insert(0, os.path.dirname(__file__))

from monitoring_alerts import (
    AlertManager, Alert, AlertSeverity, AlertType, HealthCheckResult,
    MonitoringThreshold, get_alert_manager,
    track_prediction_metrics, track_trade_execution_metrics, track_alpha_generation_metrics
)
from structured_logger import (
    StructuredLogger, ErrorCategory, BusinessMetrics, LogLevel, get_logger
)


class TestAlertManager(unittest.TestCase):
    """Test cases for AlertManager class"""
    
    def setUp(self):
        """Set up test fixtures"""
        self.correlation_id = "test-correlation-123"
        self.run_id = "test-run-456"
        self.alert_manager = AlertManager(
            correlation_id=self.correlation_id,
            run_id=self.run_id,
            enable_notifications=False  # Disable notifications for testing
        )
    
    def test_alert_manager_initialization(self):
        """Test AlertManager initialization"""
        self.assertEqual(self.alert_manager.correlation_id, self.correlation_id)
        self.assertEqual(self.alert_manager.run_id, self.run_id)
        self.assertFalse(self.alert_manager.enable_notifications)
        self.assertEqual(len(self.alert_manager.active_alerts), 0)
        self.assertEqual(len(self.alert_manager.alert_history), 0)
    
    def test_error_categorization(self):
        """Test automatic error categorization"""
        # Test network error
        network_error = ConnectionError("Connection timeout")
        category = self.alert_manager._categorize_error(network_error)
        self.assertEqual(category, ErrorCategory.NETWORK_ERROR)
        
        # Test API error
        api_error = Exception("API unauthorized 401")
        category = self.alert_manager._categorize_error(api_error)
        self.assertEqual(category, ErrorCategory.EXTERNAL_API_ERROR)
        
        # Test data processing error
        data_error = ValueError("Invalid data type")
        category = self.alert_manager._categorize_error(data_error)
        self.assertEqual(category, ErrorCategory.DATA_PROCESSING_ERROR)
        
        # Test storage error
        storage_error = Exception("Blob storage access denied")
        category = self.alert_manager._categorize_error(storage_error)
        self.assertEqual(category, ErrorCategory.STORAGE_ERROR)
    
    def test_alert_generation(self):
        """Test alert generation from errors"""
        test_error = ValueError("Test validation error")
        context = {"operation": "data_validation", "ticker_count": 100}
        
        alert = self.alert_manager.categorize_and_alert_error(
            error=test_error,
            context=context
        )
        
        self.assertIsNotNone(alert)
        self.assertEqual(alert.alert_type, AlertType.DATA_QUALITY_ISSUE)
        self.assertEqual(alert.correlation_id, self.correlation_id)
        self.assertEqual(alert.run_id, self.run_id)
        self.assertEqual(alert.context, context)
        self.assertFalse(alert.resolved)
        
        # Check that alert was stored
        self.assertEqual(len(self.alert_manager.active_alerts), 1)
        self.assertEqual(len(self.alert_manager.alert_history), 1)
    
    def test_alert_suppression(self):
        """Test duplicate alert suppression"""
        test_error = ValueError("Repeated error")
        context = {"operation": "test"}
        
        # Generate multiple similar alerts quickly
        alerts = []
        for i in range(5):
            alert = self.alert_manager.categorize_and_alert_error(
                error=test_error,
                context=context
            )
            alerts.append(alert)
            time.sleep(0.1)  # Small delay to avoid exact timestamp collision
        
        # Should have some alerts, but not all due to suppression
        non_none_alerts = [a for a in alerts if a is not None]
        self.assertGreater(len(non_none_alerts), 0)
        self.assertLess(len(non_none_alerts), 5)  # Some should be suppressed
    
    def test_business_metrics_tracking(self):
        """Test business metrics tracking and threshold monitoring"""
        # Create a metric that should trigger a threshold alert
        metric = BusinessMetrics(
            metric_name="trades_executed_total",
            metric_value=0,  # This should trigger the threshold (no trades)
            metric_type="counter",
            timestamp=datetime.now(timezone.utc),
            tags={"strategy": "test"}
        )
        
        initial_alert_count = len(self.alert_manager.active_alerts)
        
        # Track the metric
        self.alert_manager.track_business_metric(metric)
        
        # Should have generated a threshold alert
        self.assertGreater(len(self.alert_manager.active_alerts), initial_alert_count)
        
        # Check that the metric was stored
        metric_key = f"{metric.metric_name}_{metric.metric_type}"
        self.assertIn(metric_key, self.alert_manager.metrics_buffer)
        self.assertEqual(len(self.alert_manager.metrics_buffer[metric_key]), 1)
    
    def test_threshold_checking(self):
        """Test threshold condition checking"""
        # Test greater than
        self.assertTrue(self.alert_manager._check_threshold_condition(15, 10, 'gt'))
        self.assertFalse(self.alert_manager._check_threshold_condition(5, 10, 'gt'))
        
        # Test less than
        self.assertTrue(self.alert_manager._check_threshold_condition(5, 10, 'lt'))
        self.assertFalse(self.alert_manager._check_threshold_condition(15, 10, 'lt'))
        
        # Test equal
        self.assertTrue(self.alert_manager._check_threshold_condition(10, 10, 'eq'))
        self.assertFalse(self.alert_manager._check_threshold_condition(5, 10, 'eq'))
    
    def test_health_checks(self):
        """Test health check functionality"""
        health_results = self.alert_manager.perform_health_checks()
        
        # Should have multiple health checks
        self.assertGreater(len(health_results), 0)
        
        # Each result should be a HealthCheckResult
        for check_name, result in health_results.items():
            self.assertIsInstance(result, HealthCheckResult)
            self.assertIn(result.status, ['healthy', 'degraded', 'unhealthy'])
            self.assertIsInstance(result.response_time_ms, float)
            self.assertIsInstance(result.timestamp, datetime)
    
    def test_monitoring_summary(self):
        """Test monitoring summary generation"""
        # Generate some test data
        test_error = Exception("Test error")
        self.alert_manager.categorize_and_alert_error(test_error, {"test": True})
        self.alert_manager.add_performance_data(45.2)
        
        summary = self.alert_manager.get_monitoring_summary()
        
        self.assertIn('correlation_id', summary)
        self.assertIn('run_id', summary)
        self.assertIn('alerts', summary)
        self.assertIn('errors', summary)
        self.assertIn('performance', summary)
        
        # Check alert summary
        self.assertEqual(summary['alerts']['active_count'], 1)
        self.assertEqual(summary['alerts']['total_generated'], 1)
    
    def test_alert_resolution(self):
        """Test alert resolution functionality"""
        # Generate an alert
        test_error = Exception("Test error for resolution")
        alert = self.alert_manager.categorize_and_alert_error(test_error, {})
        
        self.assertIsNotNone(alert)
        alert_id = alert.alert_id
        
        # Resolve the alert
        resolved = self.alert_manager.resolve_alert(alert_id)
        self.assertTrue(resolved)
        
        # Check that alert is no longer active
        self.assertNotIn(alert_id, self.alert_manager.active_alerts)
        
        # Check that alert is marked as resolved
        self.assertTrue(alert.resolved)
        self.assertIsNotNone(alert.resolution_time)
    
    def test_performance_tracking(self):
        """Test performance data tracking"""
        durations = [30.5, 45.2, 60.1, 25.8, 90.3]
        
        for duration in durations:
            self.alert_manager.add_performance_data(duration)
        
        self.assertEqual(len(self.alert_manager.performance_history), len(durations))
        
        # Test monitoring summary includes performance data
        summary = self.alert_manager.get_monitoring_summary()
        self.assertIn('performance', summary)
        self.assertIn('average_duration_seconds', summary['performance'])


class TestBusinessMetricsTracking(unittest.TestCase):
    """Test cases for business metrics tracking functions"""
    
    def setUp(self):
        """Set up test fixtures"""
        self.correlation_id = "test-correlation-789"
        self.run_id = "test-run-012"
    
    @patch('monitoring_alerts.get_alert_manager')
    def test_track_prediction_metrics(self, mock_get_alert_manager):
        """Test prediction metrics tracking"""
        mock_alert_manager = Mock()
        mock_get_alert_manager.return_value = mock_alert_manager
        
        track_prediction_metrics(
            predictions_count=150,
            processing_duration=45.2,
            correlation_id=self.correlation_id,
            run_id=self.run_id
        )
        
        # Should have called track_business_metric twice (count and duration)
        self.assertEqual(mock_alert_manager.track_business_metric.call_count, 2)
        
        # Should have called add_performance_data once
        mock_alert_manager.add_performance_data.assert_called_once_with(45.2)
    
    @patch('monitoring_alerts.get_alert_manager')
    def test_track_trade_execution_metrics(self, mock_get_alert_manager):
        """Test trade execution metrics tracking"""
        mock_alert_manager = Mock()
        mock_get_alert_manager.return_value = mock_alert_manager
        
        track_trade_execution_metrics(
            trades_executed=12,
            total_trade_value=50000.0,
            successful_trades=11,
            failed_trades=1,
            correlation_id=self.correlation_id,
            run_id=self.run_id
        )
        
        # Should have called track_business_metric three times
        self.assertEqual(mock_alert_manager.track_business_metric.call_count, 3)
    
    @patch('monitoring_alerts.get_alert_manager')
    def test_track_alpha_generation_metrics(self, mock_get_alert_manager):
        """Test alpha generation metrics tracking"""
        mock_alert_manager = Mock()
        mock_get_alert_manager.return_value = mock_alert_manager
        
        track_alpha_generation_metrics(
            alpha_signals_generated=150,
            alpha_quality_score=0.85,
            processing_duration=23.1,
            correlation_id=self.correlation_id,
            run_id=self.run_id
        )
        
        # Should have called track_business_metric three times
        self.assertEqual(mock_alert_manager.track_business_metric.call_count, 3)


class TestStructuredLogger(unittest.TestCase):
    """Test cases for StructuredLogger class"""
    
    def setUp(self):
        """Set up test fixtures"""
        self.correlation_id = "test-logger-123"
        self.run_id = "test-run-456"
        self.logger = StructuredLogger(
            name="test_logger",
            correlation_id=self.correlation_id,
            run_id=self.run_id,
            log_level=LogLevel.DEBUG
        )
    
    def test_logger_initialization(self):
        """Test logger initialization"""
        self.assertEqual(self.logger.name, "test_logger")
        self.assertEqual(self.logger.correlation_id, self.correlation_id)
        self.assertEqual(self.logger.run_id, self.run_id)
        self.assertEqual(self.logger.log_level, LogLevel.DEBUG)
    
    def test_business_metrics_logging(self):
        """Test business metrics logging"""
        self.logger.log_business_metric(
            metric_name="test_metric",
            metric_value=42,
            metric_type="gauge",
            tags={"component": "test"}
        )
        
        # Check that metric was stored
        self.assertEqual(len(self.logger._business_metrics), 1)
        metric = self.logger._business_metrics[0]
        self.assertEqual(metric.metric_name, "test_metric")
        self.assertEqual(metric.metric_value, 42)
        self.assertEqual(metric.correlation_id, self.correlation_id)
    
    def test_performance_metrics_logging(self):
        """Test performance metrics logging"""
        self.logger.log_performance_metric(
            operation_name="test_operation",
            duration_seconds=30.5,
            records_processed=100,
            success=True
        )
        
        # Check that metric was stored
        self.assertEqual(len(self.logger._performance_metrics), 1)
        metric = self.logger._performance_metrics[0]
        self.assertEqual(metric.operation_name, "test_operation")
        self.assertEqual(metric.duration_seconds, 30.5)
        self.assertEqual(metric.records_processed, 100)
        self.assertTrue(metric.success)
    
    def test_operation_context(self):
        """Test operation context manager"""
        with self.logger.operation_context("test_operation", test_param="value"):
            # Should have context in stack
            self.assertEqual(len(self.logger._context_stack), 1)
            context = self.logger._context_stack[0]
            self.assertEqual(context['operation'], "test_operation")
            self.assertEqual(context['test_param'], "value")
        
        # Context should be removed after exiting
        self.assertEqual(len(self.logger._context_stack), 0)
        
        # Should have performance metric recorded
        self.assertEqual(len(self.logger._performance_metrics), 1)
    
    def test_error_categorization(self):
        """Test automatic error categorization"""
        # Test different error types
        network_error = ConnectionError("Network timeout")
        category = self.logger._categorize_error(network_error)
        self.assertEqual(category, ErrorCategory.NETWORK_ERROR)
        
        api_error = Exception("API key invalid")
        category = self.logger._categorize_error(api_error)
        self.assertEqual(category, ErrorCategory.EXTERNAL_API_ERROR)
    
    def test_child_logger_creation(self):
        """Test child logger creation"""
        child_logger = self.logger.create_child_logger("child")
        
        self.assertEqual(child_logger.name, "test_logger.child")
        self.assertEqual(child_logger.correlation_id, self.correlation_id)
        self.assertEqual(child_logger.run_id, self.run_id)
        self.assertEqual(child_logger.log_level, self.logger.log_level)
    
    def test_metrics_summaries(self):
        """Test metrics summary generation"""
        # Add some test data
        self.logger.log_business_metric("test_metric", 42, "gauge")
        self.logger.log_performance_metric("test_op", 30.5, 100, True)
        
        # Test business metrics summary
        business_summary = self.logger.get_business_metrics_summary()
        self.assertIn('metrics', business_summary)
        self.assertEqual(business_summary['total_metrics'], 1)
        
        # Test performance summary
        perf_summary = self.logger.get_performance_summary()
        self.assertIn('operations', perf_summary)
        self.assertEqual(perf_summary['total_operations'], 1)


class TestHealthCheckEndpoint(unittest.TestCase):
    """Test cases for health check endpoint functionality"""
    
    @patch('ml-prediction-processor-health.__init__.AlertManager')
    def test_health_check_endpoint_success(self, mock_alert_manager_class):
        """Test successful health check endpoint execution"""
        # Mock the AlertManager
        mock_alert_manager = Mock()
        mock_alert_manager_class.return_value = mock_alert_manager
        
        # Mock health check results
        mock_health_results = {
            'environment': HealthCheckResult(
                check_name='environment',
                status='healthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=10.5,
                details={'all_variables_present': True}
            ),
            'system': HealthCheckResult(
                check_name='system',
                status='healthy',
                timestamp=datetime.now(timezone.utc),
                response_time_ms=5.2,
                details={'python_version': '3.11.0'}
            )
        }
        
        mock_alert_manager.perform_health_checks.return_value = mock_health_results
        mock_alert_manager.get_monitoring_summary.return_value = {
            'alerts': {'active_count': 0}
        }
        
        # This would require importing and testing the actual health check function
        # For now, we'll test the helper functions
        
        # Test the overall health status calculation
        from ml_prediction_processor_health import _calculate_overall_health_status
        
        overall_status = _calculate_overall_health_status(mock_health_results)
        self.assertEqual(overall_status, 'healthy')
    
    def test_basic_health_checks(self):
        """Test basic health checks when full monitoring is not available"""
        # This would test the fallback health checks
        pass


def run_integration_tests():
    """Run integration tests with real components"""
    print("Running integration tests...")
    
    # Test full alert manager workflow
    alert_manager = AlertManager(
        correlation_id="integration-test-123",
        run_id="integration-run-456",
        enable_notifications=False
    )
    
    # Test error handling and alerting
    try:
        raise ValueError("Integration test error")
    except Exception as e:
        alert = alert_manager.categorize_and_alert_error(
            error=e,
            context={"test_type": "integration", "component": "test_suite"}
        )
        print(f"Generated alert: {alert.title if alert else 'No alert'}")
    
    # Test business metrics tracking
    metric = BusinessMetrics(
        metric_name="integration_test_metric",
        metric_value=100,
        metric_type="counter",
        timestamp=datetime.now(timezone.utc),
        tags={"test": "integration"}
    )
    
    alert_manager.track_business_metric(metric)
    
    # Test health checks
    health_results = alert_manager.perform_health_checks()
    print(f"Health checks completed: {len(health_results)} checks")
    
    for check_name, result in health_results.items():
        print(f"  {check_name}: {result.status}")
    
    # Test monitoring summary
    summary = alert_manager.get_monitoring_summary()
    print(f"Monitoring summary generated with {len(summary)} sections")
    
    # Test business metrics tracking functions
    track_prediction_metrics(
        predictions_count=50,
        processing_duration=15.3,
        correlation_id="integration-test-123",
        run_id="integration-run-456"
    )
    
    print("Integration tests completed successfully!")


if __name__ == '__main__':
    # Run unit tests
    print("Running unit tests...")
    unittest.main(argv=[''], exit=False, verbosity=2)
    
    # Run integration tests
    print("\n" + "="*50)
    run_integration_tests()