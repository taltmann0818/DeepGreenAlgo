# Environment Variables Documentation

## Required Environment Variables for ML Prediction Trading Function

### Azure Storage Configuration
- **BLOB_NAME**: Azure Storage account name for blob storage where ML predictions are stored
  - Required for downloading prediction files and cleanup operations
  - Example: `mystorageaccount`

- **BLOB_KEY**: Azure Storage account key for authentication
  - Required for accessing blob storage
  - Should be stored securely as a secret

- **BLOB_CONTAINER**: Name of the blob storage container containing ML prediction outputs
  - Default: `ml-outputs`
  - Used to locate prediction files by run ID

### Database Configuration
- **DEEPGREEN_SQL_ODBC**: ODBC connection string for Azure SQL Database
  - Format: `Driver={ODBC Driver 18 for SQL Server};Server=<server>;Database=<db>;Uid=<user>;Pwd=<password>;Encrypt=yes;TrustServerCertificate=no;Connection Timeout=30;`
  - Required for logging trade execution data and audit records

### Trading API Configuration
- **ALPACA_API_KEY**: Alpaca trading API key
  - Required for executing trades through Alpaca API
  - Should be paper trading key for development/testing

- **ALPACA_API_SECRET**: Alpaca trading API secret
  - Required for authenticating with Alpaca API
  - Must correspond to the API key above

- **ALPACA_BASE_URL**: Alpaca API base URL
  - Default: `https://paper-api.alpaca.markets` (paper trading)
  - Production: `https://api.alpaca.markets`

### Market Data Configuration
- **POLYGON_API_KEY**: Polygon.io API key for market data
  - Required for fetching current price data during trade execution
  - Used by existing alpha pipeline and portfolio manager components

### Function Configuration
- **FUNCTION_TIMEOUT_MINUTES**: Maximum execution time for the function in minutes
  - Default: `10`
  - Should be set based on expected processing time for largest prediction datasets

- **MAX_CONCURRENT_EXECUTIONS**: Maximum number of concurrent function executions
  - Default: `5`
  - Prevents resource contention when multiple ML runs complete simultaneously

- **ENABLE_CLEANUP**: Whether to enable automatic cleanup of temporary files
  - Default: `true`
  - Set to `false` for debugging or if manual cleanup is preferred

### Logging and Monitoring Configuration
- **APPINSIGHTS_INSTRUMENTATIONKEY**: Application Insights instrumentation key
  - Required for detailed logging and monitoring
  - Automatically configured by Azure Functions runtime

- **LOG_LEVEL**: Logging level for the function
  - Default: `INFO`
  - Options: `DEBUG`, `INFO`, `WARNING`, `ERROR`, `CRITICAL`

- **ENABLE_PERFORMANCE_LOGGING**: Whether to log detailed performance metrics
  - Default: `true`
  - Includes timing information for each pipeline stage

### Optional Configuration
- **RETRY_MAX_ATTEMPTS**: Maximum number of retry attempts for failed operations
  - Default: `3`
  - Applied to blob storage, SQL operations, and API calls

- **RETRY_BACKOFF_MULTIPLIER**: Exponential backoff multiplier for retries
  - Default: `2`
  - Controls the delay between retry attempts

- **BATCH_SIZE_LIMIT**: Maximum number of records to process in a single batch
  - Default: `1000`
  - Used for SQL insertions and large dataset processing

## Environment Variable Validation

The function validates all required environment variables on startup and will fail with detailed error messages if any are missing or invalid.

### Validation Checks:
1. **Connection String Format**: Validates Azure Storage and SQL connection string formats
2. **API Key Presence**: Ensures all required API keys are non-empty
3. **Numeric Values**: Validates timeout and limit values are positive integers
4. **Boolean Values**: Ensures boolean flags are valid true/false values

## Local Development Setup

For local development, create a `local.settings.json` file in the function app root:

```json
{
  "IsEncrypted": false,
  "Values": {
    "AzureWebJobsStorage": "UseDevelopmentStorage=true",
    "FUNCTIONS_WORKER_RUNTIME": "python",
    "BLOB_NAME": "your-storage-account-name",
    "BLOB_KEY": "your-storage-account-key",
    "BLOB_CONTAINER": "ml-outputs",
    "DEEPGREEN_SQL_ODBC": "your-sql-connection-string",
    "ALPACA_API_KEY": "your-alpaca-api-key",
    "ALPACA_API_SECRET": "your-alpaca-api-secret",
    "ALPACA_BASE_URL": "https://paper-api.alpaca.markets",
    "POLYGON_API_KEY": "your-polygon-api-key",
    "FUNCTION_TIMEOUT_MINUTES": "10",
    "LOG_LEVEL": "DEBUG"
  }
}
```

## Production Deployment

In production, these environment variables should be configured in the Azure Function App settings through:
1. Azure Portal → Function App → Configuration → Application Settings
2. Azure CLI: `az functionapp config appsettings set`
3. ARM templates or Bicep files for infrastructure as code
4. GitHub Actions deployment pipeline with secure variable management

## Security Considerations

- **Never commit secrets to source control**
- **Use Azure Key Vault references for sensitive values in production**
- **Rotate API keys regularly**
- **Use managed identity where possible instead of connection strings**
- **Enable Azure Functions authentication for additional security**