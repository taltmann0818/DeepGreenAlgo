# DeepGreenAlgo

An Azure Function app that runs daily trading operations using financial data analysis, machine learning predictions, and automated trading via Alpaca API.

## Overview

This application consists of two main Azure Functions:

### Daily Trading Function (Timer-triggered)
Performs the following operations every day at 5:00 AM:

1. Pulls financial data for a list of tickers using Polygon API
2. Analyzes the data with various agent models to select the top 10 tickers
3. Pulls stock price data for these tickers
4. Generates predictions using a pre-trained machine learning model
5. Generates trading signals based on the predictions
6. Calculates position sizes using account data from Alpaca Paper trading API
7. Executes trades via Alpaca Paper trading API

### ML Prediction Trading Function (EventGrid-triggered)
A fully implemented event-driven trading system that responds to Azure ML Batch endpoint completion events and executes the complete ML-to-trade pipeline:

#### Core Pipeline Stages
1. **Event Validation & Processing**: 
   - Validates EventGrid events from Azure ML batch endpoints
   - Extracts run metadata and storage locations
   - Implements comprehensive event schema validation

2. **Idempotency & Concurrency Control**: 
   - Prevents duplicate processing of the same ML run
   - Tracks processing state to avoid concurrent execution
   - Uses correlation IDs for request tracking

3. **Blob Storage Management**: 
   - Downloads ML prediction files (parquet format) from Azure Blob Storage
   - Validates prediction data structure and quality
   - Implements cleanup operations for temporary files

4. **Alpha Pipeline Processing**: 
   - Processes predictions through the existing alpha pipeline
   - Generates risk-adjusted alpha signals with factor neutralization
   - Enriches data with market factors and sector exposures

5. **Trade Execution with Fallback Strategies**: 
   - Primary execution via portfolio manager
   - Reduced position fallback for resource constraints
   - Conservative execution (top 5 signals) as final fallback
   - Comprehensive error handling and retry logic

6. **Comprehensive Audit Logging**: 
   - **TradeExecutionLog**: Detailed per-trade records combining:
     - Trade execution details (shares, prices, order IDs, status)
     - Alpha signals and factor exposures (market beta, sector exposure, SMB exposure)
     - Original ML predictions (returns, confidence intervals, volatility)
     - Portfolio optimization results (target weights, weight changes)
   - **ExecutionAuditLog**: High-level pipeline execution summaries
   - Data integrity validation and retry logic for database operations

7. **Performance Monitoring & Metrics**: 
   - Step-by-step timing measurements
   - Pipeline success/failure tracking
   - Detailed error categorization and logging
   - Business metrics (predictions processed, trades executed)

#### Enhanced Error Handling
- **Categorized Error Responses**: Client errors (4xx) vs server errors (5xx) for EventGrid retry control
- **Graceful Degradation**: Pipeline continues even if non-critical steps fail
- **Comprehensive Logging**: Structured logging with correlation IDs and full context
- **Fallback Execution**: Multiple execution strategies ensure trades can complete under various conditions

This function provides a production-ready, event-driven trading system with enterprise-grade reliability, comprehensive audit trails, and intelligent error handling for regulatory compliance and operational monitoring.

## Setup

### Prerequisites

- Python 3.11.0
- Azure Functions Core Tools
- Polygon API key
- Alpaca Paper trading API key and secret

### Local Development

1. Clone the repository
2. Create a virtual environment and install dependencies:
   ```bash
   python -m venv .venv
   source .venv/bin/activate  # On Windows: .venv\Scripts\activate
   pip install -r requirements.txt
   ```
3. **Run Tests** (recommended before development):
   ```bash
   # Test ML Prediction Trading Function
   cd ml-prediction-processor
   python3 run_tests.py
   python3 test_blob_storage_simple.py
   ```
4. Create a `local.settings.json` file with the following content:
   ```json
   {
     "IsEncrypted": false,
     "Values": {
       "AzureWebJobsStorage": "DefaultEndpointsProtocol=https;AccountName=yourstorageaccount;AccountKey=yourstoragekey;EndpointSuffix=core.windows.net",
       "AzureWebJobsStorage__accountName": "devstoreaccount1",
       "WEBSITE_CONTENTAZUREFILECONNECTIONSTRING": "DefaultEndpointsProtocol=https;AccountName=yourstorageaccount;AccountKey=yourstoragekey;EndpointSuffix=core.windows.net",
       "FUNCTIONS_EXTENSION_VERSION": "~4",
       "AzureWebJobsDisableHomepage": "true",
       "FUNCTIONS_WORKER_RUNTIME": "python",
       "POLYGON_API_KEY": "your_polygon_api_key",
       "ALPACA_API_KEY": "your_alpaca_api_key",
       "ALPACA_API_SECRET": "your_alpaca_api_secret"
     }
   }
   ```
   
   **Note:** For the storage settings, you have two options:
   
   1. **Use a real Azure Storage account (recommended):**
      - Replace `yourstorageaccount` and `yourstoragekey` with your actual Azure Storage account details
   
   2. **Use Azurite (local storage emulator):**
      - Install Azurite: `npm install -g azurite`
      - Start Azurite: `azurite --silent --location c:\azurite --debug c:\azurite\debug.log`
      - Change the storage settings back to:
        ```
        "AzureWebJobsStorage": "UseDevelopmentStorage=true",
        "WEBSITE_CONTENTAZUREFILECONNECTIONSTRING": "UseDevelopmentStorage=true",
        ```

5. Run the function locally:
   ```bash
   func start
   ```

### Deployment to Azure

1. Create an Azure Function App in the Azure portal
2. Configure the following application settings in the Azure portal:
   - POLYGON_API_KEY
   - ALPACA_API_KEY
   - ALPACA_API_SECRET
   - DEEPGREEN_SQL_ODBC (for ML Prediction Trading Function)
3. **Pre-deployment Testing** (recommended):
   ```bash
   # Validate ML Prediction Trading Function
   cd ml-prediction-processor
   python3 run_tests.py
   ```
4. Deploy the function app using GitHub Actions (already configured in `.github/workflows/main_deepgreenalgo.yml`)

#### CI/CD Integration

The testing infrastructure is designed for seamless CI/CD integration:

**GitHub Actions Compatibility**:
- Tests run without external Azure dependencies
- Simple test runners provide quick validation
- Comprehensive tests validate full functionality
- Test results are clearly reported for build status

**Deployment Validation**:
- Run tests before deployment to catch issues early
- Validate environment configuration
- Ensure all components are properly integrated
- Test both timer-triggered and EventGrid-triggered functions

### Docker Deployment

The project includes a Dockerfile for easy containerization and deployment:

1. Build the Docker image:
   ```
   docker build -t deepgreenalgo .
   ```

2. Run the container locally:
   ```
   docker run -p 8080:80 \
     -e POLYGON_API_KEY="your_polygon_api_key" \
     -e ALPACA_API_KEY="your_alpaca_api_key" \
     -e ALPACA_API_SECRET="your_alpaca_api_secret" \
     -e AzureWebJobsStorage="your_storage_connection_string" \
     deepgreenalgo
   ```

   Or use Docker Compose for a simpler setup:
   ```
   # Edit docker-compose.yml to set your API keys
   docker-compose up
   ```

3. Deploy to Azure Container Registry:
   ```
   az acr build --registry <your-registry-name> --image deepgreenalgo:latest .
   ```

4. Deploy to Azure Container Instances:
   ```
   az container create \
     --resource-group <your-resource-group> \
     --name deepgreenalgo \
     --image <your-registry-name>.azurecr.io/deepgreenalgo:latest \
     --dns-name-label deepgreenalgo \
     --ports 80 \
     --environment-variables \
       POLYGON_API_KEY="your_polygon_api_key" \
       ALPACA_API_KEY="your_alpaca_api_key" \
       ALPACA_API_SECRET="your_alpaca_api_secret" \
       AzureWebJobsStorage="your_storage_connection_string"
   ```

## Components

- **invocationAML-TFT**: The main timer-triggered Azure Function that runs at 5:00 AM
- **ml-prediction-processor**: EventGrid-triggered Azure Function for processing ML batch predictions
  - **__init__.py**: Main function entry point with EventGrid trigger
  - **function.json**: EventGrid trigger configuration for Azure ML events
  - **blob_storage_manager.py**: Handles downloading and cleanup of ML prediction files
  - **prediction_processor.py**: Orchestrates the ML prediction to trade execution pipeline
    - Validates prediction data and generates alpha signals
    - Retrieves price data and applies risk controls
    - Executes trades with multiple fallback strategies (primary, reduced positions, conservative)
    - Provides comprehensive error handling and performance metrics
  - **trade_logger.py**: Comprehensive audit logging system
    - Combines trade execution data with alpha signals and ML predictions
    - Creates detailed SQL audit records for compliance and analysis
    - Implements retry logic for database operations
    - Validates data integrity before logging
  - **sql_schema.sql**: Database schema for trade execution and audit logging tables
  - **requirements.txt**: Additional dependencies for the ML prediction function
  - **Testing Infrastructure**: Comprehensive unit tests for production reliability
    - **test_eventgrid_processing.py**: Complete EventGrid event processing tests with Azure Functions mocking
    - **test_blob_storage.py**: Comprehensive blob storage operations tests with Azure SDK mocking
    - **run_tests.py**: Simplified EventGrid test runner for CI/CD environments
    - **test_blob_storage_simple.py**: Simplified blob storage tests without external dependencies
    - **TEST_SUMMARY.md**: Detailed test coverage documentation and results
- **Components**: Core functionality modules
  - **TickerData.py**: Main orchestration class with streamlined architecture
    - Coordinates data fetching through specialized DataModules
    - Delegates technical indicator calculation to TechnicalIndicators class
    - Provides data validation and preprocessing pipeline
    - Supports both prediction and training modes
    - Implements robust error handling with detailed logging
  - **alpha_pipeline.py**: Alpha signal generation with factor neutralization
  - **porfolio_manager.py**: Portfolio optimization using quadratic programming
  - **MarketRegimes.py**: Hidden Markov Model for market regime detection
  - **azureSQL.py**: Database connectivity and operations
  - **DataModules/**: Specialized data fetching and processing modules
    - **data_fetcher.py**: Core data fetching infrastructure with parallel processing
    - **technical_indicators.py**: Comprehensive technical analysis library with 30+ indicators
      - Basic indicators: SMA, EMA, RSI, MACD, Bollinger Bands, ATR
      - Advanced indicators: Stochastic RSI, ADX, Williams %R, Parabolic SAR
      - Volume indicators: OBV, MFI, CMF, Dollar Volume Z-Score
      - Pattern recognition: Engulfing patterns, trend analysis
      - Custom indicators: Realized volatility, Keltner channels, momentum signals
      - Enhanced data indexing: Improved multi-column indicator processing with robust index mapping
    - **sector_analysis.py**: Sector classification and relative performance indicators
    - **calendar_earnings.py**: Earnings calendar and corporate event data
    - **market_news.py**: News sentiment analysis and market impact scoring
    - **fundementals.py**: Fundamental data processing and financial metrics
- **Models**: Machine learning model components
  - **Tempus_tft/**: Temporal Fusion Transformer model directory
    - **datamodule.py**: Enhanced TFT data preparation with robust configuration handling
      - Flexible configuration system with intelligent fallbacks
      - Pre-defined feature sets for technical, sentiment, and fundamental indicators
      - Automatic data validation and ticker filtering
      - Support for both training and inference modes

## Architecture

```mermaid
graph TB
    %% External Services
    subgraph "External APIs"
        POLY[Polygon.io API<br/>Market Data]
        ALPACA[Alpaca API<br/>Trading Execution]
        AZURE_ML[Azure ML<br/>Batch Endpoints]
    end

    %% Azure Infrastructure
    subgraph "Azure Infrastructure"
        TIMER[Timer Trigger<br/>5:00 AM EST]
        EVENTGRID[EventGrid Trigger<br/>ML Completion Events]
        BLOB[Azure Blob Storage<br/>ML Predictions & Models]
        SQL[Azure SQL Database<br/>Audit Logging]
        FUNC_APP[Azure Function App<br/>DeepGreenAlgo]
    end

    %% Main Functions
    subgraph "Azure Functions"
        DAILY_FUNC[Daily Trading Function<br/>invocationAML-TFT]
        ML_FUNC[ML Prediction Processor<br/>ml-prediction-processor]
    end

    %% Core Components
    subgraph "Core Components"
        TICKER[TickerData<br/>Main Orchestrator]
        ALPHA[Alpha Pipeline<br/>Signal Generation]
        PORTFOLIO[Portfolio Manager<br/>Optimization]
        REGIME[Market Regimes<br/>HMM Detection]
    end

    %% Data Modules
    subgraph "Data Processing Modules"
        DATA_FETCH[Data Fetcher<br/>Parallel Processing]
        TECH_IND[Technical Indicators<br/>30+ Indicators]
        SECTOR[Sector Analysis<br/>Classification]
        NEWS[Market News<br/>Sentiment Analysis]
        EARNINGS[Calendar Earnings<br/>Event Data]
        FUNDAMENTALS[Fundamentals<br/>Financial Metrics]
    end

    %% ML Components
    subgraph "Machine Learning"
        HMM_MODEL[HMM Model<br/>hmm_v2.pkl]
        TFT_MODEL[Temporal Fusion Transformer<br/>Tempus_tft]
        TFT_DATA[TFT DataModule<br/>Feature Engineering]
    end

    %% ML Prediction Processing Pipeline
    subgraph "ML Processing Pipeline"
        EVENT_VAL[Event Validation<br/>& Processing]
        BLOB_MGR[Blob Storage Manager<br/>Download & Cleanup]
        PRED_PROC[Prediction Processor<br/>Pipeline Orchestration]
        TRADE_LOG[Trade Logger<br/>Audit System]
    end

    %% Data Flow - Daily Trading Function
    TIMER --> DAILY_FUNC
    DAILY_FUNC --> TICKER
    TICKER --> DATA_FETCH
    DATA_FETCH --> POLY
    
    %% Data Module Processing
    DATA_FETCH --> TECH_IND
    DATA_FETCH --> SECTOR
    DATA_FETCH --> NEWS
    DATA_FETCH --> EARNINGS
    DATA_FETCH --> FUNDAMENTALS
    
    %% Signal Generation Flow
    TECH_IND --> ALPHA
    SECTOR --> ALPHA
    NEWS --> ALPHA
    EARNINGS --> ALPHA
    FUNDAMENTALS --> ALPHA
    
    %% Portfolio & Execution
    ALPHA --> PORTFOLIO
    REGIME --> PORTFOLIO
    HMM_MODEL --> REGIME
    PORTFOLIO --> ALPACA
    
    %% ML Prediction Flow
    AZURE_ML --> EVENTGRID
    EVENTGRID --> ML_FUNC
    ML_FUNC --> EVENT_VAL
    EVENT_VAL --> BLOB_MGR
    BLOB_MGR --> BLOB
    BLOB_MGR --> PRED_PROC
    
    %% ML Processing Pipeline
    PRED_PROC --> ALPHA
    PRED_PROC --> PORTFOLIO
    PRED_PROC --> TRADE_LOG
    TRADE_LOG --> SQL
    
    %% TFT Model Integration
    TFT_MODEL --> TFT_DATA
    TFT_DATA --> TICKER
    
    %% Styling
    classDef external fill:#e1f5fe,stroke:#01579b,stroke-width:2px
    classDef azure fill:#fff3e0,stroke:#e65100,stroke-width:2px
    classDef function fill:#f3e5f5,stroke:#4a148c,stroke-width:2px
    classDef component fill:#e8f5e8,stroke:#1b5e20,stroke-width:2px
    classDef ml fill:#fff8e1,stroke:#f57f17,stroke-width:2px
    classDef pipeline fill:#fce4ec,stroke:#880e4f,stroke-width:2px
    
    class POLY,ALPACA,AZURE_ML external
    class TIMER,EVENTGRID,BLOB,SQL,FUNC_APP azure
    class DAILY_FUNC,ML_FUNC function
    class TICKER,ALPHA,PORTFOLIO,REGIME,DATA_FETCH,TECH_IND,SECTOR,NEWS,EARNINGS,FUNDAMENTALS component
    class HMM_MODEL,TFT_MODEL,TFT_DATA ml
    class EVENT_VAL,BLOB_MGR,PRED_PROC,TRADE_LOG pipeline
```

### Modular Design

The system has been refactored to use a modular architecture with clear separation of concerns:

#### Data Pipeline Flow
1. **TickerData** orchestrates the entire data processing pipeline
2. **DataFetcher** handles parallel data retrieval from Polygon API
3. **DataModules** process specialized data types (technical, news, sector, earnings)
4. **Feature Engineering** combines all indicators into a unified dataset
5. **Data Validation** ensures data quality before model consumption

#### Key API Changes
- **Simplified Initialization**: `TickerData(indicator_list, days=1, prediction_window=3)`
- **Streamlined Processing**: Single `process_all()` method handles the entire pipeline
- **Modular Indicators**: Each data type is processed by specialized modules
- **Parallel Processing**: Configurable worker threads for data fetching
- **Error Resilience**: Graceful handling of missing data and API failures
- **Simplified Data Indexing**: Uses single date index with Ticker as column for improved grouping operations

#### Usage Example
```python
from Components.TickerData import TickerData

# Initialize with desired indicators
indicators = ['ema_20', 'rsi_14', 'macd', 'sector_momentum', 'news_sentiment']
ticker_data = TickerData(
    indicator_list=indicators,
    days=252,  # 1 year of data
    prediction_window=5,
    prediction_mode=False
)

# Process all data and features
final_df = ticker_data.process_all()

# Get data summary
summary = ticker_data.get_data_summary()
```

## Configuration

### Environment Variables

#### Required Environment Variables

The following environment variables are required for both functions:

- **AzureWebJobsStorage**: Azure Storage connection string (used for function storage and blob operations)
- **POLYGON_API_KEY**: API key for Polygon.io
- **ALPACA_API_KEY**: API key for Alpaca Paper trading
- **ALPACA_API_SECRET**: API secret for Alpaca Paper trading

#### Additional Variables for ML Prediction Trading Function

The ML Prediction Trading Function requires these additional variables:

- **DEEPGREEN_SQL_ODBC**: SQL database connection string for audit logging

#### Optional Environment Variables

The following variables have default values but can be customized:

- **BLOB_CONTAINER**: Container name for ML outputs (default: "ml-outputs")
- **FUNCTION_TIMEOUT_MINUTES**: Maximum execution time in minutes (default: "10")
- **ALPACA_PAPER_TRADING**: Whether to use Alpaca paper trading (default: "true")
- **MAX_POSITIONS**: Maximum number of positions to hold (default: "50")
- **RISK_AVERSION**: Risk aversion parameter for portfolio optimization (default: "0.5")
- **LOG_LEVEL**: Logging level - DEBUG, INFO, WARNING, ERROR (default: "INFO")

#### Environment Variable Validation

The ML Prediction Trading Function includes comprehensive environment variable validation:

- **Required Variable Checking**: Validates all required variables are present and non-empty
- **Format Validation**: Validates connection string formats for Azure Storage and SQL
- **Range Validation**: Ensures numeric parameters are within acceptable ranges
- **Default Value Assignment**: Automatically assigns default values for optional variables
- **Security Validation**: Checks API keys meet minimum length requirements
- **Startup Validation**: All validation occurs at function startup with detailed error messages

### TFT Model Configuration

The Temporal Fusion Transformer (TFT) model uses a flexible configuration system with intelligent fallbacks:

#### Default Configuration Parameters
```python
{
    "BATCH_SIZE": 256,
    "DECODER_LEN": 3,      # Prediction horizon
    "ENCODER_LEN": 30,     # Historical lookback window
    "ONNX_MODEL_PATH": ""  # Path to trained ONNX model
}
```

#### Feature Categories

The TFT datamodule automatically configures three types of features:

**Static Categorical Features** (ticker-level attributes):
- `sic_sector`: SIC sector classification

**Time-Varying Known Reals** (future-known features):
- `day_of_week`: Day of week encoding

**Time-Varying Unknown Reals** (technical and sentiment indicators):
- **Technical Indicators**: `obv`, `ema_fast5_slow10`, `sma_5_close`, `atr_5`, `williams_r_7`, `adx_7`, `mfi_5`, `rsi_3`, `rsi_7`, `bb_width_10`, `stoch_d_5`, `stoch_k_5`, `real_vol_5`, `macd_fast5_slow13`
- **Return Features**: `log_ret_1`, `log_ret_2`, `log_ret_3`
- **Volume Features**: `dollar_vol_z`
- **Sentiment Features**: `sent_mean_T0`, `sent_sum_3d`, `sent_vol_T0`, `neg_ratio_T0`, `sent_count_T0`, `buzz_score_T0`, `pos_ratio_T0`

#### Data Validation
The TFT datamodule includes automatic data validation:
- Filters tickers with insufficient historical data (minimum: encoder_length + prediction_length)
- Handles missing values and infinite values
- Validates feature availability before model training/inference

### SQL Database Schema

The ML Prediction Trading Function uses Azure SQL Database for comprehensive audit logging. The system creates two main tables:

#### TradeExecutionLog Table
Stores detailed records for each trade execution, combining:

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

#### ExecutionAuditLog Table
Stores high-level execution summaries for each ML prediction run:

```sql
CREATE TABLE ExecutionAuditLog (
    AuditId UNIQUEIDENTIFIER PRIMARY KEY DEFAULT NEWID(),
    RunId NVARCHAR(100) NOT NULL,
    ExecutionTimestamp DATETIME2 DEFAULT GETUTCDATE(),
    PipelineStatus NVARCHAR(20),
    ProcessingTimeSeconds DECIMAL(8,2),
    InputPredictions INT,
    UniqueTickers INT,
    AlphaSignalsGenerated INT,
    TradesExecuted INT,
    ExecutionMethod NVARCHAR(50),
    ErrorMessage NVARCHAR(MAX),
    ExecutionAttempts NVARCHAR(MAX), -- JSON array of execution attempts
    PipelineStartTime DATETIME2,
    PipelineEndTime DATETIME2
);
```

#### Audit Logging Features
- **Data Integrity Validation**: Validates all input data before logging
- **Retry Logic**: Implements exponential backoff for database operations
- **Error Handling**: Captures and logs detailed error information
- **Performance Metrics**: Tracks processing times and execution statistics
- **Compliance Ready**: Comprehensive audit trail for regulatory requirements

## Testing

### Unit Tests for ML Prediction Trading Function

The ML Prediction Trading Function includes comprehensive unit tests covering all core functionality:

#### Test Coverage Areas

**EventGrid Processing Tests** (`test_eventgrid_processing.py`):
- Event validation logic with various event types and schemas
- Idempotency checking to prevent duplicate processing
- Error handling scenarios with appropriate HTTP status codes
- Environment variable validation and configuration
- Event data extraction and parsing

**Blob Storage Operations Tests** (`test_blob_storage.py`):
- File download functionality with various blob path patterns
- Cleanup operations for temporary files
- Error handling for missing files and authentication failures
- Blob metadata retrieval and validation
- URL parsing and storage location handling

#### Running Tests

**Simple Test Runners** (no external dependencies):
```bash
# EventGrid processing tests
cd ml-prediction-processor
python3 run_tests.py

# Blob storage tests
python3 test_blob_storage_simple.py
```

**Comprehensive Test Suite** (with full mocking):
```bash
# Run all tests with unittest
cd ml-prediction-processor
python3 -m unittest test_eventgrid_processing.py
python3 -m unittest test_blob_storage.py
```

#### Test Architecture Features

**Robust Import Handling**: Tests include intelligent import fallback mechanisms:
- Attempts to import actual function modules for integration testing
- Falls back to mock implementations if imports fail
- Ensures tests can run in various environments (CI/CD, local development)
- Provides meaningful error messages for debugging import issues

**Flexible Test Execution**: Multiple test execution options:
- **Simple runners**: Basic logic testing without external dependencies
- **Comprehensive suites**: Full mocking with Azure SDK integration
- **CI/CD compatible**: Tests run reliably in automated environments
- **Local development**: Easy debugging with detailed output

#### Test Results
All tests pass successfully and provide robust coverage of:
- ✅ EventGrid event processing and validation
- ✅ Blob storage operations and error handling
- ✅ Idempotency and concurrency control
- ✅ Environment variable validation
- ✅ Error categorization and HTTP response codes
- ✅ End-to-end workflow simulation
- ✅ Import fallback and environment compatibility

See `ml-prediction-processor/TEST_SUMMARY.md` for detailed test documentation and results.

## Troubleshooting

### Storage Connection Issues
If you encounter a connection error to 127.0.0.1:10000 when running locally, it means the Azure Storage Emulator is not running or not properly configured. You have two options:

1. Use a real Azure Storage account (recommended)
2. Install and run Azurite (a newer alternative to the Azure Storage Emulator)

See the Local Development section for details on both approaches.

### Data Processing Debug Information
The system includes comprehensive logging for data processing pipeline debugging:

- **Technical Indicator Processing**: Logs column names before/after indicator calculation, DataFrame shape, and requested indicators
- **Module Processing**: Status messages for each data module (technical, sector, news, calendar indicators)
- **Data Validation**: Warnings for missing columns and data quality issues

To enable detailed logging during development, check the console output when running the function locally. This information helps identify issues with:
- Missing or incorrectly named columns
- Data shape mismatches
- Indicator calculation failures
- API data fetching problems

### ML Prediction Trading Function Debugging

The ML Prediction Trading Function includes structured logging and error handling:

**EventGrid Event Issues**:
- Check event type matches `Microsoft.MachineLearningServices.RunCompleted`
- Verify event contains required fields: `runId`, `runStatus`, `outputLocation`
- Ensure run status is `Completed` before processing

**Blob Storage Issues**:
- Verify Azure Storage connection string is valid
- Check blob container and path exist in storage account
- Ensure predictions.parquet file is valid and not empty

**Environment Configuration Issues**:
- Run environment validation to check all required variables
- Verify SQL connection string format for audit logging
- Check API keys meet minimum length requirements

**Testing Issues**:
- Use simple test runners (`run_tests.py`) for basic validation
- Run comprehensive tests for full coverage validation
- Check test output for specific failure details

## License

This project is licensed under the MIT License - see the LICENSE file for details.