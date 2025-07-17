# DeepGreenAlgo

An Azure Function app that runs daily trading operations using financial data analysis, machine learning predictions, and automated trading via Alpaca API.

## Overview

This application performs the following operations every day at 5:00 AM:

1. Pulls financial data for a list of tickers using Polygon API
2. Analyzes the data with various agent models to select the top 10 tickers
3. Pulls stock price data for these tickers
4. Generates predictions using a pre-trained machine learning model
5. Generates trading signals based on the predictions
6. Calculates position sizes using account data from Alpaca Paper trading API
7. Executes trades via Alpaca Paper trading API

## Setup

### Prerequisites

- Python 3.11.0
- Azure Functions Core Tools
- Polygon API key
- Alpaca Paper trading API key and secret

### Local Development

1. Clone the repository
2. Create a virtual environment and install dependencies:
   ```
   python -m venv .venv
   source .venv/bin/activate  # On Windows: .venv\Scripts\activate
   pip install -r requirements.txt
   ```
3. Create a `local.settings.json` file with the following content:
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

4. Run the function locally:
   ```
   func start
   ```

### Deployment to Azure

1. Create an Azure Function App in the Azure portal
2. Configure the following application settings in the Azure portal:
   - POLYGON_API_KEY
   - ALPACA_API_KEY
   - ALPACA_API_SECRET
3. Deploy the function app using GitHub Actions (already configured in `.github/workflows/main_deepgreenalgo.yml`)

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

- **DailyTrading**: The main Azure Function that runs at 5:00 AM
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

The following environment variables are required:

- **POLYGON_API_KEY**: API key for Polygon.io
- **ALPACA_API_KEY**: API key for Alpaca Paper trading
- **ALPACA_API_SECRET**: API secret for Alpaca Paper trading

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

## License

This project is licensed under the MIT License - see the LICENSE file for details.