# Technology Stack

## Runtime & Platform
- **Python 3.11.0**: Primary runtime environment
- **Azure Functions**: Serverless compute platform with timer triggers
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
1. Checkout code from repository
2. Setup Python 3.11 environment
3. Install dependencies to `.python_packages/lib/site-packages`
4. Login to Azure using service principal
5. Deploy to Azure Function App with remote build enabled

### Manual Azure Deployment
```bash
# Alternative manual deployment
func azure functionapp publish DeepGreenAlgo --python
```

## Configuration

### Required Environment Variables
- `POLYGON_API_KEY`: Polygon.io API access
- `ALPACA_API_KEY`: Alpaca trading API key
- `ALPACA_API_SECRET`: Alpaca trading API secret
- `AzureWebJobsStorage`: Azure Storage connection string

### Function Configuration
- **Schedule**: `0 0 1 * * 1-5` (1:00 AM EST, weekdays)
- **Timezone**: America/New_York
- **Runtime**: Python 3.11