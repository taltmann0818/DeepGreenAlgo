# Function App Configuration Documentation

## Overview

This document describes the configuration settings for the ML Prediction Trading Function, including host.json settings, function-specific configurations, and deployment considerations.

## Host Configuration (host.json)

### Core Settings

- **version**: `"2.0"` - Uses Azure Functions runtime version 2.0
- **functionTimeout**: `"00:10:00"` - Maximum execution time of 10 minutes
  - Allows sufficient time for large prediction dataset processing
  - Prevents timeout during market data fetching and trade execution
- **maxConcurrentRequests**: `5` - Limits concurrent function executions
  - Prevents resource contention when multiple ML runs complete simultaneously
  - Balances throughput with resource availability

### EventGrid Configuration

```json
"eventGrid": {
  "maxEventsPerBatch": 1,
  "preferredBatchSizeInKilobytes": 64,
  "maxBatchWaitTime": "00:00:30"
}
```

- **maxEventsPerBatch**: `1` - Process one ML completion event at a time
  - Ensures each prediction run is processed independently
  - Prevents mixing of different ML run data
- **preferredBatchSizeInKilobytes**: `64` - Optimal batch size for EventGrid events
- **maxBatchWaitTime**: `"00:00:30"` - Maximum wait time before processing incomplete batches

### Retry Configuration

```json
"retry": {
  "strategy": "exponentialBackoff",
  "maxRetryCount": 3,
  "minimumInterval": "00:00:04",
  "maximumInterval": "00:00:15"
}
```

- **strategy**: `"exponentialBackoff"` - Exponential backoff for failed executions
- **maxRetryCount**: `3` - Maximum of 3 retry attempts
- **minimumInterval**: `"00:00:04"` - Minimum 4-second delay between retries
- **maximumInterval**: `"00:00:15"` - Maximum 15-second delay between retries

### Logging Configuration

```json
"logging": {
  "applicationInsights": {
    "samplingSettings": {
      "isEnabled": true,
      "excludedTypes": "Request"
    }
  },
  "logLevel": {
    "default": "Information",
    "Host.Results": "Information",
    "Function": "Information",
    "Host.Aggregator": "Information"
  }
}
```

- **applicationInsights**: Enables Application Insights telemetry
- **samplingSettings**: Reduces telemetry volume by excluding request logs
- **logLevel**: Sets appropriate logging levels for debugging and monitoring

### Performance Configuration

```json
"concurrency": {
  "dynamicConcurrencyEnabled": true,
  "snapshotPersistenceEnabled": true
}
```

- **dynamicConcurrencyEnabled**: Allows Azure Functions to adjust concurrency based on load
- **snapshotPersistenceEnabled**: Persists concurrency snapshots for better performance tuning

### Health Monitoring

```json
"healthMonitor": {
  "enabled": true,
  "healthCheckInterval": "00:00:10",
  "healthCheckWindow": "00:02:00",
  "healthCheckThreshold": 6,
  "counterThreshold": 0.80
}
```

- **enabled**: `true` - Enables health monitoring for the function app
- **healthCheckInterval**: `"00:00:10"` - Health checks every 10 seconds
- **healthCheckWindow**: `"00:02:00"` - 2-minute window for health assessment
- **healthCheckThreshold**: `6` - Number of failures before marking unhealthy
- **counterThreshold**: `0.80` - 80% success rate threshold

## Function-Specific Configuration (function.json)

```json
{
  "scriptFile": "__init__.py",
  "entryPoint": "main",
  "disabled": false,
  "bindings": [
    {
      "type": "eventGridTrigger",
      "name": "eventGridEvent",
      "direction": "in",
      "source": "EventGrid",
      "eventTypeFilter": ["Microsoft.MachineLearningServices.RunCompleted"]
    }
  ]
}
```

### Binding Configuration

- **type**: `"eventGridTrigger"` - Triggers on EventGrid events
- **name**: `"eventGridEvent"` - Parameter name in the function
- **direction**: `"in"` - Input binding
- **source**: `"EventGrid"` - Event source type
- **eventTypeFilter**: Filters for ML service completion events only

## Resource Requirements

### Compute Resources

- **App Service Plan**: Premium (P1V2 or higher recommended)
  - Provides consistent performance for ML data processing
  - Supports advanced networking features if needed
- **Memory**: 3.5 GB minimum (Premium P1V2)
  - Handles large prediction datasets in memory
  - Supports concurrent processing of multiple tickers
- **CPU**: 1 vCPU minimum
  - Sufficient for data processing and API calls
  - Can scale up for larger workloads

### Storage Requirements

- **Temporary Storage**: 250 GB (Premium plan default)
  - Stores downloaded prediction files temporarily
  - Handles intermediate processing data
- **Application Insights**: Standard tier
  - Comprehensive logging and monitoring
  - Performance metrics and error tracking

## Timeout Configuration

### Function Timeout Hierarchy

1. **Host Configuration**: 10 minutes (host.json)
2. **Environment Variable**: `FUNCTION_TIMEOUT_MINUTES` (default: 10)
3. **Azure Function App Setting**: Can override host.json setting

### Timeout Considerations

- **Data Download**: 1-2 minutes for large prediction files
- **Alpha Processing**: 2-3 minutes for complex calculations
- **Trade Execution**: 1-2 minutes for portfolio optimization and trades
- **SQL Logging**: 30 seconds for database operations
- **Cleanup**: 30 seconds for file deletion
- **Buffer**: 3-4 minutes for network delays and retries

## Scaling Configuration

### Automatic Scaling

- **Scale Out**: Up to 200 instances (Premium plan)
- **Scale Trigger**: Based on EventGrid queue length
- **Scale Rules**: 
  - Scale out when events are queued
  - Scale in when no events for 5 minutes

### Manual Scaling Limits

```json
{
  "functionAppScaleLimit": 10,
  "maximumElasticWorkerCount": 20
}
```

- **functionAppScaleLimit**: Maximum 10 concurrent instances
- **maximumElasticWorkerCount**: Maximum 20 elastic workers

## Security Configuration

### Authentication

- **Managed Identity**: Enabled for Azure resource access
- **Function Keys**: Disabled (EventGrid uses system authentication)
- **CORS**: Disabled (not needed for EventGrid triggers)

### Network Security

- **HTTPS Only**: Enabled
- **TLS Version**: 1.2 minimum
- **IP Restrictions**: Configure based on security requirements

## Monitoring and Alerting

### Application Insights Configuration

```json
{
  "APPINSIGHTS_INSTRUMENTATIONKEY": "your-instrumentation-key",
  "APPLICATIONINSIGHTS_CONNECTION_STRING": "your-connection-string"
}
```

### Custom Metrics

- **Function Execution Duration**: Track processing time per run
- **Prediction Processing Rate**: Number of predictions processed per minute
- **Trade Execution Success Rate**: Percentage of successful trades
- **Error Rate**: Function failures per hour

### Alert Rules

1. **Function Failures**: Alert when failure rate > 5% in 15 minutes
2. **Long Execution Time**: Alert when execution > 8 minutes
3. **High Error Rate**: Alert when errors > 10 in 5 minutes
4. **Resource Usage**: Alert when memory usage > 80%

## Development vs Production Configuration

### Development Environment

```json
{
  "functionTimeout": "00:05:00",
  "maxConcurrentRequests": 1,
  "logging": {
    "logLevel": {
      "default": "Debug"
    }
  }
}
```

### Production Environment

```json
{
  "functionTimeout": "00:10:00",
  "maxConcurrentRequests": 5,
  "logging": {
    "logLevel": {
      "default": "Information"
    }
  }
}
```

## Troubleshooting Configuration Issues

### Common Issues

1. **Timeout Errors**: Increase `functionTimeout` or optimize processing
2. **Memory Issues**: Upgrade to higher tier App Service Plan
3. **Concurrency Issues**: Adjust `maxConcurrentRequests`
4. **EventGrid Delivery**: Check `eventTypeFilter` configuration

### Diagnostic Settings

- **Enable detailed logging** for troubleshooting
- **Monitor Application Insights** for performance metrics
- **Check Function App logs** for configuration errors
- **Validate environment variables** on startup

## Configuration Validation

The function validates configuration on startup:

1. **Required Environment Variables**: Checks all required variables are present
2. **Connection Strings**: Validates format and connectivity
3. **API Keys**: Ensures keys are non-empty and valid format
4. **Timeout Values**: Validates numeric values are within acceptable ranges
5. **Boolean Flags**: Ensures boolean values are properly formatted

## Best Practices

1. **Use Application Settings**: Store configuration in Azure Function App settings
2. **Environment-Specific Config**: Use different settings for dev/staging/prod
3. **Secret Management**: Use Azure Key Vault for sensitive values
4. **Configuration as Code**: Include configuration in ARM templates or Bicep
5. **Regular Review**: Periodically review and optimize configuration settings
6. **Performance Testing**: Test configuration under expected load conditions