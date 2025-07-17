# Design Document

## Overview

The ML Prediction Trading Function is a new Azure Function that creates an automated pipeline from ML predictions to trade execution. It responds to Azure ML Batch endpoint completion events via EventGrid, processes predictions through the existing alpha pipeline, executes trades via the portfolio manager, and logs comprehensive audit data to Azure SQL.

The function integrates seamlessly with the existing DeepGreenAlgo architecture while adding event-driven capabilities for real-time ML prediction processing.

## Architecture

### High-Level Flow

```mermaid
graph TD
    A[Azure ML Batch Endpoint] -->|Completes| B[EventGrid]
    B -->|Triggers| C[ML Prediction Trading Function]
    C -->|Downloads| D[predictions.parquet from Blob Storage]
    C -->|Processes| E[Alpha Pipeline]
    E -->|Generates| F[Alpha Signals]
    F -->|Optimizes| G[Portfolio Manager]
    G -->|Executes| H[Alpaca Trades]
    C -->|Logs| I[Azure SQL Database]
    C -->|Cleans up| J[Blob Storage Cleanup]
```

### Function Structure

The function will be implemented as a new Azure Function with EventGrid trigger, following the existing project structure:

```
ml-prediction-processor/
├── __init__.py          # Main function entry point
├── function.json        # EventGrid trigger configuration
└── requirements.txt     # Additional dependencies if needed
```

### Event Processing Architecture

1. **EventGrid Trigger**: Receives Azure ML completion events
2. **Event Validation**: Validates event schema and extracts run metadata
3. **Blob Retrieval**: Downloads prediction files using run ID
4. **Alpha Processing**: Applies existing alpha_pipeline.py
5. **Trade Execution**: Uses existing porfolio_manager.py
6. **Audit Logging**: Combines data and logs to Azure SQL
7. **Cleanup**: Removes temporary files from blob storage

## Components and Interfaces

### EventGrid Event Handler

**Purpose**: Process incoming EventGrid events from Azure ML
**Interface**:
```python
def main(event: func.EventGridEvent) -> func.HttpResponse:
    """
    Main entry point for EventGrid-triggered function
    
    Args:
        event: EventGrid event containing ML run completion data
        
    Returns:
        HTTP response indicating success/failure
    """
```

**Key Responsibilities**:
- Validate EventGrid event schema
- Extract run ID and storage location
- Implement idempotency checking
- Handle event processing errors gracefully

### Blob Storage Manager

**Purpose**: Handle downloading and cleanup of ML prediction files
**Interface**:
```python
class BlobStorageManager:
    def download_predictions(self, run_id: str, container_name: str) -> pd.DataFrame
    def cleanup_run_files(self, run_id: str, container_name: str) -> bool
    def list_run_files(self, run_id: str, container_name: str) -> List[str]
```

**Key Responsibilities**:
- Download predictions.parquet using Azure Blob SDK
- Identify and delete temporary files for cleanup
- Handle blob storage authentication and errors
- Support different blob naming conventions

### Prediction Processor

**Purpose**: Orchestrate the ML prediction to trade execution pipeline
**Interface**:
```python
class PredictionProcessor:
    def process_predictions(self, predictions_df: pd.DataFrame) -> Dict[str, Any]
    def generate_alpha_signals(self, predictions_df: pd.DataFrame) -> Tuple[Dict, pd.DataFrame]
    def execute_trades(self, alpha_signals: Dict, price_data: Dict) -> Dict[str, Any]
```

**Key Responsibilities**:
- Coordinate alpha pipeline processing
- Manage portfolio optimization and trade execution
- Combine results for audit logging
- Handle processing errors and fallbacks

### Trade Logger

**Purpose**: Log comprehensive trade and prediction data to Azure SQL
**Interface**:
```python
class TradeLogger:
    def log_trade_execution(self, trade_data: Dict, alpha_data: pd.DataFrame, 
                           predictions_data: pd.DataFrame) -> bool
    def create_audit_record(self, run_id: str, execution_summary: Dict) -> bool
```

**Key Responsibilities**:
- Combine trade, alpha, and prediction data
- Format data for SQL insertion
- Handle SQL connection and retry logic
- Create comprehensive audit trails

## Data Models

### EventGrid Event Schema

Expected EventGrid event structure from Azure ML:
```json
{
    "id": "unique-event-id",
    "eventType": "Microsoft.MachineLearningServices.RunCompleted",
    "subject": "/subscriptions/{sub}/resourceGroups/{rg}/providers/Microsoft.MachineLearningServices/workspaces/{ws}/runs/{run-id}",
    "eventTime": "2025-01-16T10:30:00Z",
    "data": {
        "runId": "batch-endpoint-run-12345",
        "runStatus": "Completed",
        "outputLocation": "https://storage.blob.core.windows.net/container/path/to/outputs",
        "experimentName": "ml-prediction-batch",
        "runType": "BatchInference"
    }
}
```

### Trade Audit Log Schema

SQL table structure for comprehensive trade logging:
```sql
CREATE TABLE TradeExecutionLog (
    LogId UNIQUEIDENTIFIER PRIMARY KEY DEFAULT NEWID(),
    RunId NVARCHAR(100) NOT NULL,
    ExecutionTimestamp DATETIME2 DEFAULT GETUTCDATE(),
    Ticker NVARCHAR(10) NOT NULL,
    
    -- Prediction Data
    PredictedReturn DECIMAL(10,6),
    PredictionConfidenceLow DECIMAL(10,6),
    PredictionConfidenceHigh DECIMAL(10,6),
    PredictionSigma DECIMAL(10,6),
    
    -- Alpha Data
    AlphaSignal DECIMAL(10,6),
    AlphaPure DECIMAL(10,6),
    AlphaShrunk DECIMAL(10,6),
    MarketBeta DECIMAL(8,4),
    SectorExposure NVARCHAR(50),
    SMBExposure DECIMAL(8,4),
    
    -- Portfolio Data
    TargetWeight DECIMAL(8,6),
    CurrentWeight DECIMAL(8,6),
    WeightChange DECIMAL(8,6),
    
    -- Trade Execution Data
    TradeAction NVARCHAR(10), -- 'BUY', 'SELL', 'HOLD'
    SharesTraded DECIMAL(12,2),
    ExecutionPrice DECIMAL(10,4),
    TradeValue DECIMAL(15,2),
    AlpacaOrderId NVARCHAR(50),
    TradeStatus NVARCHAR(20),
    
    -- Metadata
    ProcessingDurationMs INT,
    ErrorMessage NVARCHAR(MAX)
);
```

### Configuration Schema

Environment variables and configuration required:
```python
REQUIRED_ENV_VARS = {
    'AZURE_STORAGE_CONNECTION_STRING': 'Blob storage access',
    'DEEPGREEN_SQL_ODBC': 'SQL database connection',
    'POLYGON_API_KEY': 'Market data access',
    'ALPACA_API_KEY': 'Trading API access',
    'ALPACA_API_SECRET': 'Trading API secret',
    'ML_STORAGE_CONTAINER': 'ML output container name',
    'FUNCTION_TIMEOUT_MINUTES': 'Maximum execution time'
}
```

## Error Handling

### Error Categories and Responses

1. **EventGrid Event Errors**
   - Invalid event schema → Return 400 Bad Request
   - Missing required fields → Return 400 Bad Request
   - Duplicate event processing → Return 200 OK (idempotent)

2. **Blob Storage Errors**
   - File not found → Log error, return 404
   - Access denied → Log error, return 403
   - Network timeout → Retry with exponential backoff

3. **Processing Errors**
   - Alpha pipeline failure → Log error, attempt fallback processing
   - Portfolio optimization failure → Log error, skip trade execution
   - Invalid prediction data → Log error, return 422

4. **Trade Execution Errors**
   - Alpaca API errors → Log error, retry individual trades
   - Insufficient funds → Log warning, execute partial trades
   - Market closed → Log info, queue for next market open

5. **SQL Logging Errors**
   - Connection failure → Retry with exponential backoff
   - Data validation errors → Log error, continue processing
   - Timeout → Retry with smaller batch sizes

### Retry Logic

```python
@retry(
    stop=stop_after_attempt(3),
    wait=wait_exponential(multiplier=1, min=4, max=10),
    retry=retry_if_exception_type((ConnectionError, TimeoutError))
)
def execute_with_retry(operation):
    return operation()
```

## Testing Strategy

### Unit Testing

1. **EventGrid Event Processing**
   - Test valid event schema parsing
   - Test invalid event handling
   - Test idempotency logic
   - Mock EventGrid event structures

2. **Blob Storage Operations**
   - Test file download with mocked blob client
   - Test cleanup operations
   - Test error handling for missing files
   - Test authentication failures

3. **Alpha Pipeline Integration**
   - Test prediction data processing
   - Test alpha signal generation
   - Test error handling for invalid data
   - Mock external API dependencies

4. **Trade Execution Testing**
   - Test portfolio optimization calls
   - Test Alpaca API integration
   - Test trade logging functionality
   - Mock trading API responses

### Integration Testing

1. **End-to-End Pipeline**
   - Test complete flow with sample data
   - Test error recovery scenarios
   - Test cleanup operations
   - Validate SQL logging accuracy

2. **Azure Services Integration**
   - Test EventGrid trigger functionality
   - Test blob storage authentication
   - Test SQL database connectivity
   - Test function timeout handling

### Performance Testing

1. **Load Testing**
   - Test with large prediction datasets
   - Test concurrent event processing
   - Test memory usage optimization
   - Test execution time limits

2. **Reliability Testing**
   - Test network failure scenarios
   - Test partial failure recovery
   - Test data consistency validation
   - Test cleanup operation reliability

## Security Considerations

### Authentication and Authorization

1. **Managed Identity**: Use Azure Managed Identity for blob storage and SQL access
2. **API Key Management**: Store sensitive keys in Azure Key Vault
3. **EventGrid Security**: Validate event signatures and sources
4. **SQL Injection Prevention**: Use parameterized queries exclusively

### Data Protection

1. **Encryption**: Ensure data encryption in transit and at rest
2. **Access Logging**: Log all data access for audit purposes
3. **Data Retention**: Implement appropriate data retention policies
4. **PII Handling**: Ensure no personally identifiable information in logs

## Monitoring and Observability

### Logging Strategy

1. **Structured Logging**: Use JSON format for all log entries
2. **Correlation IDs**: Track requests across all components
3. **Performance Metrics**: Log execution times for each pipeline stage
4. **Error Context**: Include full context in error logs

### Metrics and Alerts

1. **Function Execution Metrics**
   - Success/failure rates
   - Execution duration
   - Memory usage
   - Error frequency

2. **Business Metrics**
   - Predictions processed per day
   - Trades executed successfully
   - Alpha signal quality metrics
   - Portfolio performance tracking

3. **Alert Conditions**
   - Function execution failures
   - Trade execution errors
   - SQL logging failures
   - Unusual prediction patterns

## Deployment Considerations

### Function Configuration

```json
{
  "bindings": [
    {
      "type": "eventGridTrigger",
      "name": "eventGridEvent",
      "direction": "in",
      "source": "EventGrid",
      "eventTypeFilter": ["Microsoft.MachineLearningServices.RunCompleted"]
    }
  ],
  "scriptFile": "__init__.py",
  "entryPoint": "main"
}
```

### Resource Requirements

1. **Compute**: Premium plan for consistent performance
2. **Memory**: 1GB minimum for large prediction datasets
3. **Timeout**: 10 minutes maximum execution time
4. **Concurrency**: Limit concurrent executions to prevent resource contention

### Environment Setup

1. **Development**: Local testing with Azurite and SQL LocalDB
2. **Staging**: Separate Azure resources for testing
3. **Production**: Full Azure environment with monitoring
4. **CI/CD**: GitHub Actions integration for automated deployment