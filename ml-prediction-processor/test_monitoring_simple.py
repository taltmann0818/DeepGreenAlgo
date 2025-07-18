#!/usr/bin/env python3
"""
Simple test script to verify monitoring and alerting functionality
"""

import sys
import os
from datetime import datetime, timezone

# Add current directory to path
sys.path.insert(0, os.path.dirname(__file__))

def test_basic_functionality():
    """Test basic monitoring functionality"""
    print("Testing basic monitoring functionality...")
    
    try:
        from monitoring_alerts import AlertManager, get_alert_manager
        from structured_logger import BusinessMetrics, ErrorCategory
        
        # Test AlertManager initialization
        alert_manager = AlertManager(
            correlation_id="test-123",
            run_id="test-run-456",
            enable_notifications=False
        )
        print("✓ AlertManager initialized successfully")
        
        # Test error categorization and alerting
        try:
            raise ValueError("Test error for monitoring")
        except Exception as e:
            alert = alert_manager.categorize_and_alert_error(
                error=e,
                context={"test": True, "operation": "test_monitoring"}
            )
            if alert:
                print(f"✓ Alert generated: {alert.title}")
            else:
                print("✓ Alert suppressed (expected behavior)")
        
        # Test business metrics tracking
        metric = BusinessMetrics(
            metric_name="test_metric",
            metric_value=42,
            metric_type="gauge",
            timestamp=datetime.now(timezone.utc),
            tags={"test": True}
        )
        
        alert_manager.track_business_metric(metric)
        print("✓ Business metric tracked successfully")
        
        # Test health checks
        health_results = alert_manager.perform_health_checks()
        print(f"✓ Health checks completed: {len(health_results)} checks")
        
        for check_name, result in health_results.items():
            print(f"  - {check_name}: {result.status}")
        
        # Test monitoring summary
        summary = alert_manager.get_monitoring_summary()
        print(f"✓ Monitoring summary generated with {len(summary)} sections")
        
        # Test business metrics tracking functions
        from monitoring_alerts import (
            track_prediction_metrics, track_trade_execution_metrics, 
            track_alpha_generation_metrics
        )
        
        track_prediction_metrics(
            predictions_count=100,
            processing_duration=30.5,
            correlation_id="test-123",
            run_id="test-run-456"
        )
        print("✓ Prediction metrics tracked")
        
        track_trade_execution_metrics(
            trades_executed=5,
            total_trade_value=10000.0,
            successful_trades=4,
            failed_trades=1,
            correlation_id="test-123",
            run_id="test-run-456"
        )
        print("✓ Trade execution metrics tracked")
        
        track_alpha_generation_metrics(
            alpha_signals_generated=100,
            alpha_quality_score=0.85,
            processing_duration=15.2,
            correlation_id="test-123",
            run_id="test-run-456"
        )
        print("✓ Alpha generation metrics tracked")
        
        print("\n✅ All basic monitoring tests passed!")
        return True
        
    except Exception as e:
        print(f"❌ Test failed: {e}")
        import traceback
        traceback.print_exc()
        return False


def test_monitoring_integration():
    """Test monitoring integration utilities"""
    print("\nTesting monitoring integration utilities...")
    
    try:
        from monitoring_integration import (
            MonitoringContext, monitor_operation, track_pipeline_metrics,
            perform_health_check_and_alert
        )
        
        # Test monitoring context
        with MonitoringContext(
            operation_name="test_operation",
            correlation_id="test-123",
            run_id="test-run-456",
            enable_notifications=False
        ) as context:
            context.track_records_processed(50)
            context.add_metric("custom_metric", 123)
            # Simulate some work
            import time
            time.sleep(0.1)
        
        print("✓ MonitoringContext worked successfully")
        
        # Test pipeline metrics tracking
        track_pipeline_metrics(
            pipeline_stage="prediction_processing",
            records_processed=100,
            processing_duration=25.3,
            success=True,
            additional_metrics={"quality_score": 0.9},
            correlation_id="test-123",
            run_id="test-run-456"
        )
        print("✓ Pipeline metrics tracked")
        
        # Test health check and alert
        health_summary = perform_health_check_and_alert(
            correlation_id="test-123",
            run_id="test-run-456"
        )
        print(f"✓ Health check performed: {health_summary['overall_status']}")
        
        print("\n✅ All monitoring integration tests passed!")
        return True
        
    except Exception as e:
        print(f"❌ Integration test failed: {e}")
        import traceback
        traceback.print_exc()
        return False


if __name__ == "__main__":
    print("=" * 60)
    print("ML Prediction Trading Function - Monitoring System Test")
    print("=" * 60)
    
    success = True
    
    # Run basic functionality tests
    success &= test_basic_functionality()
    
    # Run integration tests
    success &= test_monitoring_integration()
    
    print("\n" + "=" * 60)
    if success:
        print("🎉 ALL TESTS PASSED! Monitoring system is working correctly.")
    else:
        print("❌ SOME TESTS FAILED! Please check the errors above.")
    print("=" * 60)
    
    sys.exit(0 if success else 1)