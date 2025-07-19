# Design Document

## Overview

The Data Caching Optimization feature implements a comprehensive caching layer that stores raw stock data from the initial `invocationAML-TFT` Azure function execution and enables downstream functions to reuse this data instead of making redundant API calls to Polygon.io. This optimization reduces API usage costs, improves performance, and ensures data consistency across the trading pipeline.

The solution integrates seamlessly with the existing DeepGreenAlgo architecture by extending current blob storage patterns and adding intelligent cache-first data retrieval logic to existing modules.

## Architecture

### High-Level Data Flow

```mermaid
graph TD
    A[invocationAML-TFT Function] -->|Fetches Data| B[Polygon.io API]
    A -->|Stores Processed Data| C[Azure Blob Storage - Processed]
    A -->|NEW: Stores Raw Data| D[Azure Blob Storage - Raw Cache]
    
    E[alpha_pipeline.py] -->|Check Cache First| F[Cache Manager]
    F -->|Cache Hit| G[Load Cached Data]
    F -->|Cache Miss| H[Fallback to Polygon.io]
    G --> I[Process Alpha Signals]
    H --> I
    
    J[Other Downstream Functions] -->|Use Cache Manager| F
    
    K[Cleanup Service] -->|Removes Old Data| D
```

### Cache Storage Structure

Raw data will be stored in Azure Blob Storage using a hierarchical structure:

```
raw-data-cache/
├── 2025-01-16/
│   ├── market_data.parquet          # All tickers OHLCV data
│   ├── metadata.json                # Cache metadata and freshness info
│   └── tickers_list.json           # List of available tickers
├── 2025-01-15/
│   ├── market_data.parquet
│   ├── metadata.json
│   └── tickers_list.json
└── ...
```

### Component Integration

The caching system integrates with existing components:

1. **invocationAML-TFT**: Extended to cache raw data alongside processed data
2. **DataFetcher**: Enhanced with cache-first retrieval logic
3. **alpha_pipeline.py**: Modified to use cached data when available
4. **BlobStorageManager**: Extended with cache management capabilities

## Components and Interfaces

### CacheManager

**Purpose**: Central cache management with unified data access interface
**Interface**:
```python
class CacheManager:
    def __init__(self, connection_string: str, container_name: str = "raw-data-cache")
    
    def store_raw_data(self, date: str, market_data: pd.DataFrame, 
                      metadata: Dict[str, Any]) -> bool
    
    def get_cached_data(self, date: str, tickers: List[str] = None) -> Optional[pd.DataFrame]
    
    def is_cache_valid(self, date: str, max_age_hours: int = 24) -> bool
    
    def cleanup_old_cache(self, retention_days: int = 7) -> Dict[str, Any]
    
    def get_cache_stats(self) -> Dict[str, Any]
```

**Key Responsibilities**:
- Store and retrieve raw market data from Azure Blob Storage
- Validate cache freshness and completeness
- Provide unified interface for all cache operations
- Handle cache cleanup and maintenance

### Enhanced DataModule

**Purpose**: Extend existing DataModule (used by invocationAML-TFT) with cache-first logic
**Interface**:
```python
class DataModule:
    def __init__(self, config, days=252, sample_size=100, cache_manager: CacheManager = None, ...)
    
    def prepare_data(self, use_cache=True) -> pd.DataFrame
    
    def _fetch_from_cache_first(self, date: str) -> Optional[pd.DataFrame]
    
    def _merge_cached_and_fresh_data(self, cached_data: pd.DataFrame, 
                                   fresh_data: pd.DataFrame) -> pd.DataFrame
```

**Key Responsibilities**:
- Check cache before making API calls through TickerData components
- Merge cached and fresh data seamlessly
- Maintain existing API compatibility with prepare_data method
- Log cache hit/miss statistics
- Integrate with existing DataModules architecture (technical_indicators, sector_analysis, etc.)

### Enhanced invocationAML-TFT

**Purpose**: Extend main function to cache raw data alongside processed data and add comprehensive health/logging functionality
**Interface**:
```python
def main(mytimer: func.TimerRequest) -> None:
    # NEW: Initialize structured logging and monitoring
    correlation_id = f"batch-{int(datetime.now(timezone.utc).timestamp())}"
    logger = get_logger("invocationAML-TFT", correlation_id=correlation_id)
    alert_manager = AlertManager(correlation_id=correlation_id)
    
    with logger.operation_context("daily_batch_execution"):
        # Existing logic with enhanced error handling...
        
        # NEW: Cache raw data
        cache_manager = CacheManager(connection_string, "raw-data-cache")
        cache_manager.store_raw_data(
            date=t_start.date().isoformat(),
            market_data=raw_market_data,
            metadata=cache_metadata
        )
        
        # NEW: Track business metrics
        logger.log_business_metric("batch_job_executed", 1, "counter")
        logger.log_business_metric("data_records_processed", len(batch_df), "gauge")
```

**Key Responsibilities**:
- Store raw market data after fetching with comprehensive error handling
- Include cache metadata (timestamp, data source, ticker count)
- Continue normal processing if caching fails
- Log cache operations for monitoring
- **NEW**: Implement structured logging with correlation IDs and performance tracking
- **NEW**: Categorize and alert on errors using the same system as ml-prediction-processor
- **NEW**: Track business metrics for batch job execution and data processing
- **NEW**: Provide health check capabilities for monitoring systems

### Cache Metadata Schema

**Purpose**: Track cache freshness and completeness
**Structure**:
```json
{
    "cache_date": "2025-01-16",
    "created_timestamp": "2025-01-16T05:30:00Z",
    "data_source": "polygon.io",
    "ticker_count": 1250,
    "data_quality": {
        "complete_records": 1200,
        "partial_records": 50,
        "missing_records": 0
    },
    "api_calls_saved": 0,
    "cache_version": "1.0"
}
```

## Data Models

### Raw Market Data Schema

Cached raw data will maintain the same structure as current DataFetcher output:

```python
# Cached DataFrame columns
CACHED_DATA_COLUMNS = [
    'Ticker',      # Stock ticker symbol
    'date',        # Trading date (datetime)
    'Open',        # Opening price
    'High',        # High price
    'Low',         # Low price
    'Close',       # Closing price
    'Volume'       # Trading volume
]
```

### Cache Configuration Schema

Environment variables for cache configuration:

```python
CACHE_CONFIG = {
    'CACHE_CONTAINER_NAME': 'raw-data-cache',
    'CACHE_RETENTION_DAYS': '7',
    'CACHE_MAX_AGE_HOURS': '24',
    'CACHE_ENABLED': 'true',
    'CACHE_FALLBACK_TIMEOUT_SECONDS': '30'
}
```

### Cache Statistics Schema

Metrics for monitoring cache effectiveness:

```python
CACHE_STATS = {
    'cache_hits': int,
    'cache_misses': int,
    'cache_hit_rate': float,
    'api_calls_saved': int,
    'storage_used_mb': float,
    'average_retrieval_time_ms': float,
    'last_cleanup_date': str,
    'active_cache_dates': List[str]
}
```

## Error Handling

### Cache Operation Failures

1. **Cache Storage Failures**
   - Log error and continue with normal processing
   - Don't block main trading pipeline
   - Retry with exponential backoff for transient errors

2. **Cache Retrieval Failures**
   - Immediately fall back to API calls
   - Log cache miss and continue processing
   - Don't introduce additional latency

3. **Cache Validation Failures**
   - Treat as cache miss and use API fallback
   - Log validation errors for debugging
   - Update cache with fresh data if possible

4. **Blob Storage Authentication Errors**
   - Fall back to API-only mode
   - Log authentication issues
   - Continue processing without caching

### Fallback Strategy

```python
def get_data_with_fallback(tickers: List[str], date: str) -> pd.DataFrame:
    """
    Robust data retrieval with cache-first strategy and API fallback
    """
    try:
        # 1. Try cache first
        cached_data = cache_manager.get_cached_data(date, tickers)
        if cached_data is not None and validate_cache_completeness(cached_data, tickers):
            log_cache_hit(tickers, date)
            return cached_data
    except Exception as e:
        log_cache_error("retrieval", e)
    
    # 2. Fall back to API
    try:
        api_data = fetch_from_polygon_api(tickers, date)
        
        # 3. Opportunistically cache the fresh data
        try:
            cache_manager.store_raw_data(date, api_data, create_metadata(api_data))
        except Exception as cache_error:
            log_cache_error("storage", cache_error)
        
        return api_data
    except Exception as api_error:
        log_api_error(api_error)
        raise
```

## Testing Strategy

### Unit Testing

1. **CacheManager Testing**
   - Test data storage and retrieval operations
   - Test cache validation logic
   - Test cleanup operations
   - Mock Azure Blob Storage operations

2. **Enhanced DataFetcher Testing**
   - Test cache-first retrieval logic
   - Test fallback to API calls
   - Test data merging functionality
   - Test error handling scenarios

3. **Cache Metadata Testing**
   - Test metadata creation and validation
   - Test cache freshness checks
   - Test data completeness validation

### Integration Testing

1. **End-to-End Cache Flow**
   - Test complete cache storage and retrieval cycle
   - Test integration with existing alpha_pipeline.py
   - Test fallback scenarios with real blob storage
   - Validate data consistency between cached and fresh data

2. **Performance Testing**
   - Measure cache retrieval vs API call performance
   - Test with large datasets (1000+ tickers)
   - Validate memory usage with cached data
   - Test concurrent cache access scenarios

### Cache Effectiveness Testing

1. **Cache Hit Rate Validation**
   - Test cache effectiveness over multiple days
   - Validate API call reduction metrics
   - Test cache performance under different load patterns

2. **Data Consistency Testing**
   - Validate cached data matches API data
   - Test data integrity after storage/retrieval
   - Validate timestamp and metadata accuracy

## Security Considerations

### Data Protection

1. **Access Control**: Use existing Azure Blob Storage authentication
2. **Data Encryption**: Leverage Azure's encryption at rest and in transit
3. **Connection Security**: Use secure connection strings and managed identity
4. **Data Retention**: Implement automatic cleanup to minimize data exposure

### Cache Security

1. **Cache Poisoning Prevention**: Validate data integrity on retrieval
2. **Access Logging**: Log all cache access for audit purposes
3. **Metadata Protection**: Secure cache metadata from tampering
4. **Fallback Security**: Ensure API fallback maintains security standards

## Performance Optimization

### Cache Performance

1. **Parallel Operations**: Use async operations for cache storage/retrieval
2. **Compression**: Store parquet files with compression to reduce storage costs
3. **Selective Caching**: Cache only frequently accessed data patterns
4. **Memory Management**: Efficient DataFrame operations for large datasets

### API Call Reduction

Expected performance improvements:

- **API Calls**: 80-90% reduction in Polygon.io API calls for downstream functions
- **Latency**: 60-70% reduction in data retrieval time for cached data
- **Cost Savings**: Significant reduction in API usage costs
- **Consistency**: Improved data consistency across pipeline components

## Monitoring and Observability

### Cache Metrics

1. **Operational Metrics**
   - Cache hit/miss rates
   - Storage usage and costs
   - Retrieval performance times
   - Cleanup operation success rates

2. **Business Metrics**
   - API calls saved per day
   - Cost savings from reduced API usage
   - Data freshness and quality metrics
   - Pipeline performance improvements

### Logging Strategy

1. **Cache Operations**: Log all cache storage, retrieval, and cleanup operations
2. **Performance Metrics**: Track and log cache performance statistics
3. **Error Tracking**: Comprehensive error logging with context
4. **Usage Analytics**: Track cache usage patterns for optimization

### Alerting

1. **Cache Failures**: Alert on repeated cache operation failures
2. **Storage Limits**: Alert when cache storage approaches limits
3. **Performance Degradation**: Alert on significant cache performance issues
4. **Data Quality**: Alert on cache data validation failures

## Health Monitoring and Logging Integration

### Structured Logging Enhancement

The invocationAML-TFT function will be enhanced with the same structured logging capabilities as ml-prediction-processor:

1. **Correlation ID Tracking**: Each batch execution gets a unique correlation ID for request tracing
2. **Performance Metrics**: Track operation durations, data processing volumes, and throughput
3. **Business Metrics**: Monitor batch job success rates, data quality metrics, and processing volumes
4. **Error Categorization**: Categorize errors using the same ErrorCategory enum as ml-prediction-processor
5. **Context Management**: Use operation contexts for nested operation tracking

### Health Check Integration

```python
# New health check endpoint for invocationAML-TFT
def health_check(req: func.HttpRequest) -> func.HttpResponse:
    """HTTP-triggered health check for batch processing function"""
    alert_manager = AlertManager(enable_notifications=False)
    health_results = alert_manager.perform_health_checks()
    
    # Additional checks specific to batch processing:
    # - Azure ML workspace connectivity
    # - Model availability and version
    # - Blob storage write permissions
    # - Data source API connectivity
    
    return create_health_response(health_results)
```

### Alert Management Integration

The same AlertManager from ml-prediction-processor will be integrated to provide:

1. **Error Rate Monitoring**: Track and alert on batch job failure rates
2. **Performance Degradation**: Alert when batch processing takes longer than expected
3. **Data Quality Issues**: Alert on data validation failures or incomplete data sets
4. **External Service Failures**: Monitor Azure ML, Blob Storage, and API connectivity
5. **Business Metric Thresholds**: Alert when batch jobs fail to process expected data volumes

## Deployment Considerations

### Rollout Strategy

1. **Phase 1**: Deploy health/logging enhancements to invocationAML-TFT
2. **Phase 2**: Deploy cache storage in invocationAML-TFT (write-only)
3. **Phase 3**: Enable cache reading in alpha_pipeline.py with fallback
4. **Phase 4**: Extend caching to other downstream functions
5. **Phase 5**: Enable automatic cleanup and monitoring

### Configuration Management

1. **Environment Variables**: Add cache configuration to existing environment setup
2. **Feature Flags**: Use configuration flags to enable/disable caching and monitoring features
3. **Backward Compatibility**: Ensure existing functionality works without caching
4. **Gradual Rollout**: Enable caching incrementally across functions
5. **Monitoring Configuration**: Standardize monitoring thresholds across both functions

### Resource Requirements

1. **Storage**: Additional blob storage for raw data cache (estimated 100-500MB per day)
2. **Compute**: Minimal additional compute overhead for cache operations and enhanced logging
3. **Network**: Reduced network usage due to fewer API calls
4. **Monitoring**: Additional monitoring for cache operations, health checks, and metrics
5. **Logging**: Increased log volume due to structured logging and performance tracking