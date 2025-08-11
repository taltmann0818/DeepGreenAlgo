# Technology Stack

## Runtime & Platform
- **Python 3.11.0**: Primary runtime environment
- **Azure Functions**: Serverless compute platform with timer and EventGrid triggers
- **Azure Functions Core Tools**: Local development and deployment

## Core Libraries

### Financial Data & Trading
- **polygon-api-client**: Market data from Polygon.io
- **alpaca-py**: Trading execution via Alpaca API
- **yfinance**: Supplementary market data

### Data Processing & Analysis
- **pandas**: Data manipulation and analysis
- **numpy**: Numerical computing
- **scipy**: Scientific computing functions
- **statsmodels**: Statistical modeling and econometrics

### Machine Learning
- **hmmlearn**: Hidden Markov Models for regime detection
- **azure-ai-ml**: Azure ML integration for model training/deployment

### Optimization & Risk Management
- **cvxpy**: Convex optimization for portfolio construction
- **SQLAlchemy**: Database ORM for data persistence
- **pyodbc**: SQL Server connectivity

### Azure SDK
- **azure-functions**: Function app runtime
- **azure-storage-blob**: Blob storage for data/models
- **azure-core**: Common Azure functionality
- **azure-identity**: Authentication
- **azure-eventgrid**: Event-driven processing integration

### Additional Dependencies
- **pyarrow**: Efficient data serialization and columnar storage
- **lxml**: XML/HTML processing for data parsing
- **typing-extensions**: Enhanced type hints for Python
- **python-dateutil**: Advanced date/time parsing and manipulation
- **cryptography**: Cryptographic operations and security
- **pyOpenSSL**: SSL/TLS support
- **bcrypt**: Password hashing and authentication

## Development Commands

### Local Development
```bash
# Setup virtual environment
python -m venv .venv
source .venv/bin/activate  # macOS/Linux
pip install -r requirements.txt

# Run locally
func start

# With Azurite (local storage emulator)
azurite --silent --location c:\azurite --debug c:\azurite\debug.log
```

### GitHub Actions Deployment
Automated deployment via `.github/workflows/main_deepgreenalgo.yml`:

```yaml
# Triggers on every push to repository
# Deploys to Azure Function App: 'DeepGreenAlgo'
# Uses Python 3.11 runtime
```

**Required GitHub Secrets:**
- `AZURE_FUNCTIONAPP_PUBLISH_PROFILE`: Azure Function App publish profile
- `AZUREAPPSERVICE_CLIENTID_*`: Azure service principal client ID
- `AZUREAPPSERVICE_TENANTID_*`: Azure tenant ID  
- `AZUREAPPSERVICE_SUBSCRIPTIONID_*`: Azure subscription ID

**Deployment Process:**
1. **Test Stage**: Validates function configurations and runs comprehensive unit tests
2. **Build Stage**: Checkout code and setup Python 3.11 environment
3. **Package Preparation**: Install dependencies and validate function.json files
4. **Azure Deployment**: Login using service principal and deploy with remote build
5. **Post-Deployment Validation**: Health checks and function listing
6. **Deployment Summary**: Automated reporting of deployment status

**Testing Infrastructure:**
- Unit tests for EventGrid processing, blob storage operations, and prediction processing
- Integration tests for end-to-end pipeline execution
- External service integration tests for alpha pipeline and portfolio manager
- Comprehensive test coverage for error handling and monitoring systems

### Manual Azure Deployment
```bash
# Alternative manual deployment
func azure functionapp publish DeepGreenAlgo --python
```

## Configuration

### Required Environment Variables

#### Core Trading APIs
- `POLYGON_API_KEY`: Polygon.io API access for market data
- `ALPACA_API_KEY`: Alpaca trading API key
- `ALPACA_API_SECRET`: Alpaca trading API secret

#### Azure Storage & Database
- `BLOB_NAME`: Azure Storage account name for ML predictions
- `BLOB_KEY`: Azure Storage account key for authentication
- `DEEPGREEN_SQL_ODBC`: SQL database connection string for trade logging
- `AzureWebJobsStorage`: Azure Functions storage connection string

#### Optional Configuration
- `BLOB_CONTAINER`: Container name for ML outputs (default: `ml-outputs`)
- `FUNCTION_TIMEOUT_MINUTES`: Maximum execution time (default: `10`)
- `ALPACA_PAPER_TRADING`: Use paper trading (default: `true`)
- `MAX_POSITIONS`: Maximum positions to hold (default: `50`)
- `RISK_AVERSION`: Portfolio optimization risk parameter (default: `0.5`)
- `LOG_LEVEL`: Logging level (default: `INFO`)

### Function Configuration

#### Timer-Triggered Function (invocationAML-TFT)
- **Schedule**: `0 0 1 * * 1-5` (1:00 AM EST, weekdays)
- **Timezone**: America/New_York
- **Purpose**: Daily ML model execution and batch prediction generation

#### EventGrid-Triggered Function (ml-prediction-processor)
- **Trigger**: Azure ML Batch endpoint completion events
- **Event Type**: `Microsoft.MachineLearningServices.RunCompleted`
- **Purpose**: Process ML predictions into trades automatically
- **Runtime**: Python 3.11
- **Entry Point**: Uses default `main` function (no explicit entryPoint configuration needed)

#### Function Configuration Best Practices
- Use minimal `function.json` configurations - Azure Functions automatically detects entry points
- Avoid explicit `entryPoint` declarations unless using non-standard function names
- Keep function configurations simple and rely on Azure Functions conventions