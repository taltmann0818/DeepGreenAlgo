# Project Structure

## Root Directory
- `README.md`: Comprehensive setup and deployment guide
- `requirements.txt`: Python dependencies
- `host.json`: Azure Functions host configuration
- `.funcignore`: Files to exclude from function deployment
- `.gitignore`: Git ignore patterns

## Azure Functions
- `invocationAML-TFT/`: Timer-triggered function for daily ML execution
  - `__init__.py`: Function entry point and orchestration logic
  - `function.json`: Function binding configuration (timer trigger)

- `ml-prediction-processor/`: EventGrid-triggered function for ML prediction processing
  - `__init__.py`: Main function entry point with comprehensive error handling (uses default `main` function)
  - `function.json`: EventGrid trigger configuration for ML completion events (simplified configuration)
  - `blob_storage_manager.py`: Azure Blob Storage operations for prediction files
  - `prediction_processor.py`: Orchestrates ML predictions through alpha pipeline
  - `trade_logger.py`: Comprehensive trade and audit logging to Azure SQL
  - `structured_logger.py`: Structured logging with correlation IDs and business metrics
  - `monitoring_alerts.py`: Error categorization and alerting system
  - `health_check.py`: Function health monitoring and diagnostics
  - `requirements.txt`: Additional dependencies for ML prediction processing
  - `ENVIRONMENT_VARIABLES.md`: Comprehensive environment variable documentation
  - `FUNCTION_CONFIGURATION.md`: Function configuration and deployment guide

## Core Components (`Components/`)
Modular architecture with separation of concerns:

- `TickerData.py`: Main orchestration class that coordinates all data modules
- `alpha_pipeline.py`: Alpha signal generation with factor neutralization
- `porfolio_manager.py`: Portfolio optimization using Black-Litterman and constrained MVO with transaction costs
- `MarketRegimes.py`: Hidden Markov Model for market regime detection
- `azureSQL.py`: Database connectivity and operations
- `polygon_client_patch.py`: Polygon API client optimizations

### Optimization (`Components/Optimization/`)
Advanced optimization modules for portfolio construction and risk management.

### Data Modules (`Components/DataModules/`)
Specialized data fetching and processing modules:

- `data_fetcher.py`: Core data fetching infrastructure
- `technical_indicators.py`: Technical analysis calculations
- `sector_analysis.py`: Sector classification and indicators
- `calendar_earnings.py`: Earnings calendar and event data
- `market_news.py`: News sentiment analysis
- `fundementals.py`: Fundamental data processing
- `analyst_updates.py`: Analyst recommendation and rating data
- `insider_transactions.py`: Corporate insider trading activity
- `macros.py`: Macroeconomic indicators and data
- `short_sale.py`: Short interest and borrowing data

## Models (`Models/`)
- `hmm_v2.pkl`: Pre-trained Hidden Markov Model for regime detection
- `Tempus_tft/`: Temporal Fusion Transformer model directory
  - `datamodule.py`: TFT data preparation module

## Architecture Patterns

### Modular Design
- Each data module handles a specific domain (technical, fundamental, news, etc.)
- Clear separation between data fetching, processing, and signal generation
- Orchestration through main `TickerData` class

### Data Flow

#### Timer-Triggered Daily Flow
1. **Data Fetching**: `DataModules/` classes fetch raw data from APIs
2. **Processing**: Technical indicators and features added via specialized modules
3. **ML Model Execution**: TFT model generates predictions via Azure ML batch endpoint
4. **Blob Storage**: Predictions stored in Azure Blob Storage

#### EventGrid-Triggered Processing Flow
1. **Event Reception**: EventGrid triggers on ML batch completion
2. **Prediction Download**: Blob storage manager retrieves prediction files
3. **Alpha Processing**: Predictions processed through existing alpha pipeline
4. **Signal Generation**: `alpha_pipeline.py` creates risk-adjusted alpha signals
5. **Portfolio Construction**: `porfolio_manager.py` optimizes positions using Black-Litterman posterior estimation and constrained quadratic programming
6. **Trade Execution**: Trades executed via robin-stocks API
7. **Audit Logging**: Comprehensive logging to Azure SQL Database
8. **Cleanup**: Temporary files removed from blob storage

### Configuration Management
- Environment variables for API keys and secrets
- Centralized configuration in Azure Function settings
- Local development support via `local.settings.json`

## Code Conventions

### Naming
- Classes use PascalCase (e.g., `TickerData`, `AlphaVectorPipeline`)
- Functions and variables use snake_case
- Constants use UPPER_SNAKE_CASE
- File names use snake_case

### Data Handling
- Pandas DataFrames for structured data
- Consistent column naming (Open, High, Low, Close, Volume, Ticker)
- Timezone-aware datetime handling (America/New_York)
- Graceful handling of missing data with `.fillna()` and `.dropna()`

### Error Handling
- Try-catch blocks around API calls
- Logging for debugging and monitoring
- Fallback values for missing data
- Validation of required columns and data types