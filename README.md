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
  - **Fundamentals.py**: Fetches financial data from Polygon API
  - **AgentManager.py**: Analyzes financial data using various agent models
  - **TickerData.py**: Fetches and processes stock price data
  - **TrainModel.py**: Contains the machine learning model for predictions
- **Agents**: Various agent models for financial analysis
  - **portfolio_manager.py**: Manages portfolio and executes trades via Alpaca API

## Configuration

The following environment variables are required:

- **POLYGON_API_KEY**: API key for Polygon.io
- **ALPACA_API_KEY**: API key for Alpaca Paper trading
- **ALPACA_API_SECRET**: API secret for Alpaca Paper trading

## Troubleshooting

If you encounter a connection error to 127.0.0.1:10000 when running locally, it means the Azure Storage Emulator is not running or not properly configured. You have two options:

1. Use a real Azure Storage account (recommended)
2. Install and run Azurite (a newer alternative to the Azure Storage Emulator)

See the Local Development section for details on both approaches.

## License

This project is licensed under the MIT License - see the LICENSE file for details.