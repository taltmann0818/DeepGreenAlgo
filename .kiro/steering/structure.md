# Project Structure

## Root Directory
- `README.md`: Comprehensive setup and deployment guide
- `requirements.txt`: Python dependencies
- `host.json`: Azure Functions host configuration
- `.funcignore`: Files to exclude from function deployment
- `.gitignore`: Git ignore patterns

## Azure Function
- `invocationAML-TFT/`: Main Azure Function directory
  - `__init__.py`: Function entry point and orchestration logic
  - `function.json`: Function binding configuration (timer trigger)

## Core Components (`Components/`)
Modular architecture with separation of concerns:

- `TickerData.py`: Main orchestration class that coordinates all data modules
- `alpha_pipeline.py`: Alpha signal generation with factor neutralization
- `porfolio_manager.py`: Portfolio optimization using quadratic programming
- `MarketRegimes.py`: Hidden Markov Model for market regime detection
- `azureSQL.py`: Database connectivity and operations
- `polygon_client_patch.py`: Polygon API client optimizations

### Data Modules (`Components/DataModules/`)
Specialized data fetching and processing modules:

- `data_fetcher.py`: Core data fetching infrastructure
- `technical_indicators.py`: Technical analysis calculations
- `sector_analysis.py`: Sector classification and indicators
- `calendar_earnings.py`: Earnings calendar and event data
- `market_news.py`: News sentiment analysis
- `fundementals.py`: Fundamental data processing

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
1. **Data Fetching**: `DataModules/` classes fetch raw data from APIs
2. **Processing**: Technical indicators and features added via specialized modules
3. **Signal Generation**: `alpha_pipeline.py` creates risk-adjusted alpha signals
4. **Portfolio Construction**: `porfolio_manager.py` optimizes positions
5. **Execution**: Trades executed via Alpaca API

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