# DeepGreenAlgo Deployment Guide

## Overview

This guide covers the deployment process for the DeepGreenAlgo Function App, including both the original timer-triggered function and the new ML Prediction Trading Function (EventGrid-triggered).

## Architecture Overview

The DeepGreenAlgo Function App contains two main functions:

1. **invocationAML-TFT**: Timer-triggered function that runs daily trading operations
2. **ml-prediction-processor**: EventGrid-triggered function that processes ML predictions

## CI/CD Pipeline

### GitHub Actions Workflow

The deployment is automated through GitHub Actions (`.github/workflows/main_deepgreenalgo.yml`):

#### Trigger Conditions
- **Push to main branch**: Triggers full deployment to production
- **Push to develop branch**: Triggers deployment to staging environment
- **Pull requests to main**: Runs tests and validation only

#### Pipeline Stages

1. **Test Stage**
   - Validates function configurations
   - Runs unit tests for both functions
   - Checks required files and dependencies

2. **Build and Deploy Stage**
   - Installs Python dependencies
   - Prepares function package
   - Deploys to Azure Function App
   - Performs post-deployment validation

### Required GitHub Secrets

Configure the following secrets in your GitHub repository:

```
AZURE_FUNCTIONAPP_PUBLISH_PROFILE
AZUREAPPSERVICE_CLIENTID_8BA6553A6A2E4A1E8EF0F7E6E1EFEF28
AZUREAPPSERVICE_TENANTID_0C266AEC3A65410099625F6011622379
AZUREAPPSERVICE_SUBSCRIPTIONID_3DB04BB5DF964F6ABF207BAEC84BB889
```

### Pipeline Configuration

```yaml
env:
  AZURE_FUNCTIONAPP_NAME: 'DeepGreenAlgo'
  AZURE_FUNCTIONAPP_PACKAGE_PATH: '.'
  PYTHON_VERSION: '3.11'
```

## Manual Deployment

### Prerequisites

1. **Azure CLI**: Install and configure Azure CLI
2. **Azure Functions Core Tools**: Install version 4.x
3. **Python 3.11**: Ensure correct Python version
4. **Dependencies**: Install all required packages

### Local Development Setup

```bash
# Clone repository
git clone <repository-url>
cd DeepGreenAlgo

# Create virtual environment
python -m venv .venv
source .venv/bin/activate  # On Windows: .venv\Scripts\activate

# Install dependencies
pip install -r requirements.txt

# Install Azure Functions Core Tools (if not already installed)
npm install -g azure-functions-core-tools@4 --unsafe-perm true
```

### Local Testing

```bash
# Start local function runtime
func start

# Test timer function (manual trigger)
curl -X POST http://localhost:7071/admin/functions/invocationAML-TFT

# Test EventGrid function with sample event
curl -X POST http://localhost:7071/runtime/webhooks/eventgrid \
  -H "Content-Type: application/json" \
  -d @sample-eventgrid-event.json
```

### Manual Deployment Commands

```bash
# Login to Azure
az login

# Deploy function app
func azure functionapp publish DeepGreenAlgo --python

# Deploy with remote build (recommended)
func azure functionapp publish DeepGreenAlgo --python --remote-build
```

## Environment-Specific Deployments

### Development Environment

```bash
# Deploy to development function app
func azure functionapp publish DeepGreenAlgo-Dev --python --remote-build

# Set development-specific settings
az functionapp config appsettings set \
  --name DeepGreenAlgo-Dev \
  --resource-group DeepGreenAlgo-RG \
  --settings \
    "LOG_LEVEL=DEBUG" \
    "ENABLE_CLEANUP=false" \
    "ALPACA_BASE_URL=https://paper-api.alpaca.markets"
```

### Staging Environment

```bash
# Deploy to staging function app
func azure functionapp publish DeepGreenAlgo-Staging --python --remote-build

# Set staging-specific settings
az functionapp config appsettings set \
  --name DeepGreenAlgo-Staging \
  --resource-group DeepGreenAlgo-RG \
  --settings \
    "LOG_LEVEL=INFO" \
    "ENABLE_CLEANUP=true" \
    "ALPACA_BASE_URL=https://paper-api.alpaca.markets"
```

### Production Environment

```bash
# Deploy to production function app
func azure functionapp publish DeepGreenAlgo --python --remote-build

# Set production-specific settings
az functionapp config appsettings set \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --settings \
    "LOG_LEVEL=INFO" \
    "ENABLE_CLEANUP=true" \
    "ALPACA_BASE_URL=https://api.alpaca.markets"
```

## Configuration Management

### Application Settings

Required application settings for both functions:

```bash
# Core Azure settings
FUNCTIONS_WORKER_RUNTIME=python
FUNCTIONS_EXTENSION_VERSION=~4
WEBSITE_RUN_FROM_PACKAGE=1

# Storage and database
AZURE_STORAGE_CONNECTION_STRING=<connection-string>
BLOB_CONTAINER=ml-outputs
DEEPGREEN_SQL_ODBC=<sql-connection-string>

# Trading APIs
ALPACA_API_KEY=<api-key>
ALPACA_API_SECRET=<api-secret>
ALPACA_BASE_URL=<api-url>
POLYGON_API_KEY=<api-key>

# Function configuration
FUNCTION_TIMEOUT_MINUTES=10
MAX_CONCURRENT_EXECUTIONS=5
ENABLE_CLEANUP=true
LOG_LEVEL=INFO
```

### Key Vault Integration

For production deployments, use Azure Key Vault references:

```bash
# Set Key Vault references
az functionapp config appsettings set \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --settings \
    "AZURE_STORAGE_CONNECTION_STRING=@Microsoft.KeyVault(SecretUri=https://deepgreen-kv.vault.azure.net/secrets/storage-connection/)" \
    "ALPACA_API_KEY=@Microsoft.KeyVault(SecretUri=https://deepgreen-kv.vault.azure.net/secrets/alpaca-key/)" \
    "ALPACA_API_SECRET=@Microsoft.KeyVault(SecretUri=https://deepgreen-kv.vault.azure.net/secrets/alpaca-secret/)"
```

## EventGrid Configuration

### EventGrid Topic Setup

```bash
# Create EventGrid topic for ML events
az eventgrid topic create \
  --name ml-predictions-topic \
  --resource-group DeepGreenAlgo-RG \
  --location eastus

# Create EventGrid subscription
az eventgrid event-subscription create \
  --name ml_prediction_processor-subscription \
  --source-resource-id /subscriptions/{subscription-id}/resourceGroups/{ml-rg}/providers/Microsoft.MachineLearningServices/workspaces/{workspace} \
  --endpoint-type azurefunction \
  --endpoint /subscriptions/{subscription-id}/resourceGroups/DeepGreenAlgo-RG/providers/Microsoft.Web/sites/DeepGreenAlgo/functions/ml_prediction_processor \
  --event-type Microsoft.MachineLearningServices.RunCompleted
```

### EventGrid Validation

```bash
# Test EventGrid subscription
az eventgrid event-subscription show \
  --name ml_prediction_processor-subscription \
  --source-resource-id /subscriptions/{subscription-id}/resourceGroups/{ml-rg}/providers/Microsoft.MachineLearningServices/workspaces/{workspace}
```

## Deployment Validation

### Pre-Deployment Checklist

- [ ] All required secrets are configured in GitHub
- [ ] Azure resources are provisioned and accessible
- [ ] Function configurations are valid JSON
- [ ] Required Python packages are in requirements.txt
- [ ] Environment variables are documented
- [ ] Tests pass locally

### Post-Deployment Validation

```bash
# Check function app status
az functionapp show \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --query "state"

# List deployed functions
az functionapp function list \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG

# Check function logs
az functionapp log tail \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG

# Test timer function
az functionapp function invoke \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --function-name invocationAML-TFT

# Monitor EventGrid function
az monitor activity-log list \
  --resource-group DeepGreenAlgo-RG \
  --max-events 10
```

### Health Checks

```bash
# Check Application Insights
az monitor app-insights component show \
  --app DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG

# Verify EventGrid subscription
az eventgrid event-subscription list \
  --source-resource-id /subscriptions/{subscription-id}/resourceGroups/{ml-rg}/providers/Microsoft.MachineLearningServices/workspaces/{workspace}

# Test database connectivity
az sql db show-connection-string \
  --server deepgreen-sql-server \
  --name deepgreen-db \
  --client sqlcmd
```

## Monitoring and Alerting

### Application Insights Setup

```bash
# Create Application Insights
az monitor app-insights component create \
  --app DeepGreenAlgo \
  --location eastus \
  --resource-group DeepGreenAlgo-RG \
  --application-type web

# Link to Function App
az functionapp config appsettings set \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --settings "APPINSIGHTS_INSTRUMENTATIONKEY=$(az monitor app-insights component show --app DeepGreenAlgo --resource-group DeepGreenAlgo-RG --query instrumentationKey -o tsv)"
```

### Alert Rules

```bash
# Create alert for function failures
az monitor metrics alert create \
  --name "Function Execution Failures" \
  --resource-group DeepGreenAlgo-RG \
  --scopes /subscriptions/{subscription-id}/resourceGroups/DeepGreenAlgo-RG/providers/Microsoft.Web/sites/DeepGreenAlgo \
  --condition "count FunctionExecutionCount < 1" \
  --window-size 15m \
  --evaluation-frequency 5m \
  --severity 2

# Create alert for long execution times
az monitor metrics alert create \
  --name "Long Function Execution" \
  --resource-group DeepGreenAlgo-RG \
  --scopes /subscriptions/{subscription-id}/resourceGroups/DeepGreenAlgo-RG/providers/Microsoft.Web/sites/DeepGreenAlgo \
  --condition "average FunctionExecutionUnits > 480000" \
  --window-size 5m \
  --evaluation-frequency 1m \
  --severity 3
```

## Troubleshooting

### Common Deployment Issues

1. **Function App Won't Start**
   ```bash
   # Check logs
   az functionapp log tail --name DeepGreenAlgo --resource-group DeepGreenAlgo-RG
   
   # Verify settings
   az functionapp config appsettings list --name DeepGreenAlgo --resource-group DeepGreenAlgo-RG
   ```

2. **EventGrid Events Not Received**
   ```bash
   # Check EventGrid subscription
   az eventgrid event-subscription show --name ml_prediction_processor-subscription
   
   # Verify function binding
   cat ml_prediction_processor/function.json
   ```

3. **Database Connection Issues**
   ```bash
   # Test SQL connection
   sqlcmd -S deepgreen-sql-server.database.windows.net -d deepgreen-db -U username -P password
   
   # Check firewall rules
   az sql server firewall-rule list --server deepgreen-sql-server --resource-group DeepGreenAlgo-RG
   ```

4. **API Authentication Failures**
   ```bash
   # Verify Key Vault access
   az keyvault secret show --vault-name deepgreen-kv --name alpaca-key
   
   # Check managed identity
   az functionapp identity show --name DeepGreenAlgo --resource-group DeepGreenAlgo-RG
   ```

### Debugging Commands

```bash
# Stream function logs
func azure functionapp logstream DeepGreenAlgo

# Download function logs
func azure functionapp fetch-app-settings DeepGreenAlgo

# Check function runtime status
curl https://deepgreenalgo.azurewebsites.net/admin/host/status

# Validate function configuration
func azure functionapp list-functions DeepGreenAlgo
```

## Rollback Procedures

### Automatic Rollback

GitHub Actions includes automatic rollback on deployment failure:

```yaml
- name: 'Rollback on Failure'
  if: failure()
  run: |
    echo "Deployment failed, initiating rollback..."
    # Rollback logic here
```

### Manual Rollback

```bash
# Rollback to previous deployment
az functionapp deployment source sync \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG

# Deploy specific commit
git checkout <previous-commit-hash>
func azure functionapp publish DeepGreenAlgo --python --remote-build
```

## Security Considerations

### Deployment Security

1. **Use managed identity** for Azure resource access
2. **Store secrets in Key Vault** with appropriate access policies
3. **Enable HTTPS only** for all function endpoints
4. **Configure IP restrictions** if required
5. **Use deployment slots** for zero-downtime deployments

### Access Control

```bash
# Configure RBAC for deployment
az role assignment create \
  --assignee <service-principal-id> \
  --role "Website Contributor" \
  --scope /subscriptions/{subscription-id}/resourceGroups/DeepGreenAlgo-RG

# Set up Key Vault access policy
az keyvault set-policy \
  --name deepgreen-kv \
  --object-id <function-app-identity-id> \
  --secret-permissions get list
```

## Performance Optimization

### Deployment Performance

1. **Use remote build** for faster deployments
2. **Enable zip deployment** for large packages
3. **Configure deployment slots** for staging
4. **Use Application Insights** for performance monitoring

### Runtime Performance

```bash
# Configure auto-scaling
az functionapp plan update \
  --name DeepGreenAlgo-Plan \
  --resource-group DeepGreenAlgo-RG \
  --max-burst 10 \
  --min-instances 1

# Set up performance alerts
az monitor metrics alert create \
  --name "High CPU Usage" \
  --resource-group DeepGreenAlgo-RG \
  --condition "average CpuPercentage > 80"
```

## Maintenance and Updates

### Regular Maintenance Tasks

1. **Update Python dependencies** monthly
2. **Review and rotate API keys** quarterly
3. **Update Azure Functions runtime** as needed
4. **Monitor and optimize costs** monthly
5. **Review and update alert rules** quarterly

### Update Procedures

```bash
# Update dependencies
pip list --outdated
pip install --upgrade <package-name>
pip freeze > requirements.txt

# Update function runtime
az functionapp config set \
  --name DeepGreenAlgo \
  --resource-group DeepGreenAlgo-RG \
  --python-version 3.11

# Deploy updates
git add .
git commit -m "Update dependencies"
git push origin main
```

This deployment guide provides comprehensive instructions for deploying and maintaining the DeepGreenAlgo Function App with both the original timer-triggered function and the new ML Prediction Trading Function.