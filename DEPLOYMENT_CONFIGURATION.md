# Deployment Configuration for ML Prediction Trading Function

## Overview

This document outlines the deployment configuration requirements for the ML Prediction Trading Function, including Azure resource requirements, CI/CD pipeline configuration, and deployment best practices.

## Azure Resource Requirements

### Function App Configuration

```json
{
  "name": "DeepGreenAlgo",
  "resourceGroup": "DeepGreenAlgo-RG",
  "location": "East US",
  "runtime": "python",
  "runtimeVersion": "3.11",
  "plan": {
    "name": "DeepGreenAlgo-Plan",
    "tier": "Premium",
    "sku": "P1V2",
    "capacity": 1
  }
}
```

### Required Azure Services

1. **Azure Function App**
   - Runtime: Python 3.11
   - Plan: Premium P1V2 or higher
   - OS: Linux
   - Application Insights: Enabled

2. **Azure Storage Account**
   - Performance: Standard
   - Replication: LRS (Locally Redundant Storage)
   - Purpose: Function app storage and ML prediction files

3. **Azure SQL Database**
   - Tier: Standard S2 or higher
   - Purpose: Trade execution logging and audit trails

4. **Azure EventGrid**
   - Topic: Azure ML Service events
   - Subscription: ML run completion events

5. **Application Insights**
   - Tier: Standard
   - Purpose: Monitoring and logging

### Network Configuration

```json
{
  "httpsOnly": true,
  "minTlsVersion": "1.2",
  "cors": {
    "allowedOrigins": [],
    "supportCredentials": false
  },
  "ipSecurityRestrictions": [],
  "scmIpSecurityRestrictions": []
}
```

## Environment-Specific Configurations

### Development Environment

```json
{
  "environment": "development",
  "functionApp": {
    "name": "DeepGreenAlgo-Dev",
    "plan": "Consumption",
    "timeout": "00:05:00"
  },
  "storage": {
    "tier": "Standard",
    "replication": "LRS"
  },
  "database": {
    "tier": "Basic",
    "size": "S0"
  }
}
```

### Staging Environment

```json
{
  "environment": "staging",
  "functionApp": {
    "name": "DeepGreenAlgo-Staging",
    "plan": "Premium P1V2",
    "timeout": "00:08:00"
  },
  "storage": {
    "tier": "Standard",
    "replication": "GRS"
  },
  "database": {
    "tier": "Standard",
    "size": "S1"
  }
}
```

### Production Environment

```json
{
  "environment": "production",
  "functionApp": {
    "name": "DeepGreenAlgo",
    "plan": "Premium P2V2",
    "timeout": "00:10:00"
  },
  "storage": {
    "tier": "Premium",
    "replication": "GRS"
  },
  "database": {
    "tier": "Standard",
    "size": "S2"
  }
}
```

## Application Settings Configuration

### Required Application Settings

```json
{
  "FUNCTIONS_WORKER_RUNTIME": "python",
  "FUNCTIONS_EXTENSION_VERSION": "~4",
  "WEBSITE_RUN_FROM_PACKAGE": "1",
  "AZURE_STORAGE_CONNECTION_STRING": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/storage-connection/)",
  "BLOB_CONTAINER": "ml-outputs",
  "DEEPGREEN_SQL_ODBC": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/sql-connection/)",
  "ALPACA_API_KEY": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/alpaca-key/)",
  "ALPACA_API_SECRET": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/alpaca-secret/)",
  "ALPACA_BASE_URL": "https://paper-api.alpaca.markets",
  "POLYGON_API_KEY": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/polygon-key/)",
  "FUNCTION_TIMEOUT_MINUTES": "10",
  "MAX_CONCURRENT_EXECUTIONS": "5",
  "ENABLE_CLEANUP": "true",
  "LOG_LEVEL": "INFO",
  "ENABLE_PERFORMANCE_LOGGING": "true",
  "RETRY_MAX_ATTEMPTS": "3",
  "RETRY_BACKOFF_MULTIPLIER": "2",
  "BATCH_SIZE_LIMIT": "1000"
}
```

### Key Vault Integration

```json
{
  "keyVault": {
    "name": "DeepGreenAlgo-KV",
    "resourceGroup": "DeepGreenAlgo-RG",
    "secrets": [
      "storage-connection",
      "sql-connection",
      "alpaca-key",
      "alpaca-secret",
      "polygon-key"
    ]
  },
  "managedIdentity": {
    "type": "SystemAssigned",
    "keyVaultAccessPolicy": {
      "permissions": {
        "secrets": ["get", "list"]
      }
    }
  }
}
```

## Deployment Slots Configuration

### Staging Slot

```json
{
  "name": "staging",
  "autoSwapSlotName": null,
  "configurationSource": "parent",
  "trafficPercentage": 0,
  "applicationSettings": {
    "ALPACA_BASE_URL": "https://paper-api.alpaca.markets",
    "LOG_LEVEL": "DEBUG",
    "ENABLE_CLEANUP": "false"
  }
}
```

### Production Slot

```json
{
  "name": "production",
  "applicationSettings": {
    "ALPACA_BASE_URL": "https://api.alpaca.markets",
    "LOG_LEVEL": "INFO",
    "ENABLE_CLEANUP": "true"
  }
}
```

## Monitoring and Alerting Configuration

### Application Insights

```json
{
  "applicationInsights": {
    "instrumentationKey": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/appinsights-key/)",
    "connectionString": "@Microsoft.KeyVault(SecretUri=https://your-keyvault.vault.azure.net/secrets/appinsights-connection/)",
    "samplingSettings": {
      "isEnabled": true,
      "maxTelemetryItemsPerSecond": 20,
      "excludedTypes": "Request;Exception"
    }
  }
}
```

### Alert Rules

```json
{
  "alertRules": [
    {
      "name": "Function Execution Failures",
      "description": "Alert when function failure rate exceeds 5%",
      "condition": {
        "metric": "FunctionExecutionCount",
        "operator": "GreaterThan",
        "threshold": 0.05,
        "timeWindow": "PT15M"
      },
      "actions": ["email", "webhook"]
    },
    {
      "name": "Long Execution Time",
      "description": "Alert when function execution exceeds 8 minutes",
      "condition": {
        "metric": "FunctionExecutionUnits",
        "operator": "GreaterThan",
        "threshold": 480000,
        "timeWindow": "PT5M"
      },
      "actions": ["email"]
    },
    {
      "name": "High Memory Usage",
      "description": "Alert when memory usage exceeds 80%",
      "condition": {
        "metric": "MemoryWorkingSet",
        "operator": "GreaterThan",
        "threshold": 2800000000,
        "timeWindow": "PT10M"
      },
      "actions": ["email"]
    }
  ]
}
```

## Security Configuration

### Managed Identity

```json
{
  "identity": {
    "type": "SystemAssigned"
  },
  "roleAssignments": [
    {
      "scope": "/subscriptions/{subscription-id}/resourceGroups/{rg}/providers/Microsoft.Storage/storageAccounts/{storage}",
      "roleDefinitionId": "ba92f5b4-2d11-453d-a403-e96b0029c9fe",
      "principalType": "ServicePrincipal"
    },
    {
      "scope": "/subscriptions/{subscription-id}/resourceGroups/{rg}/providers/Microsoft.Sql/servers/{server}",
      "roleDefinitionId": "6d8ee4ec-f05a-4a1d-8b00-a9b17e38b437",
      "principalType": "ServicePrincipal"
    }
  ]
}
```

### Network Security

```json
{
  "networkSecurity": {
    "httpsOnly": true,
    "minTlsVersion": "1.2",
    "ftpsState": "Disabled",
    "ipSecurityRestrictions": [
      {
        "ipAddress": "0.0.0.0/0",
        "action": "Allow",
        "priority": 100,
        "name": "Allow all"
      }
    ]
  }
}
```

## Backup and Disaster Recovery

### Backup Configuration

```json
{
  "backup": {
    "enabled": true,
    "schedule": {
      "frequencyInterval": 1,
      "frequencyUnit": "Day",
      "keepAtLeastOneBackup": true,
      "retentionPeriodInDays": 30
    },
    "databases": [
      {
        "connectionString": "DefaultConnection",
        "databaseType": "SqlAzure"
      }
    ]
  }
}
```

### Disaster Recovery

```json
{
  "disasterRecovery": {
    "secondaryRegion": "West US 2",
    "replicationStrategy": "ActivePassive",
    "failoverPolicy": "Manual",
    "rpo": "1 hour",
    "rto": "4 hours"
  }
}
```

## Performance Configuration

### Scaling Rules

```json
{
  "autoScale": {
    "enabled": true,
    "minimum": 1,
    "maximum": 10,
    "default": 2,
    "rules": [
      {
        "metricTrigger": {
          "metricName": "CpuPercentage",
          "operator": "GreaterThan",
          "threshold": 70,
          "timeWindow": "PT5M"
        },
        "scaleAction": {
          "direction": "Increase",
          "type": "ChangeCount",
          "value": 1,
          "cooldown": "PT10M"
        }
      },
      {
        "metricTrigger": {
          "metricName": "CpuPercentage",
          "operator": "LessThan",
          "threshold": 30,
          "timeWindow": "PT15M"
        },
        "scaleAction": {
          "direction": "Decrease",
          "type": "ChangeCount",
          "value": 1,
          "cooldown": "PT20M"
        }
      }
    ]
  }
}
```

## Cost Optimization

### Resource Sizing Recommendations

1. **Development**: Consumption plan or Basic App Service Plan
2. **Staging**: Premium P1V2 with auto-scaling disabled
3. **Production**: Premium P2V2 with auto-scaling enabled

### Cost Monitoring

```json
{
  "budgets": [
    {
      "name": "DeepGreenAlgo-Monthly-Budget",
      "amount": 500,
      "timeGrain": "Monthly",
      "alerts": [
        {
          "threshold": 80,
          "contactEmails": ["admin@company.com"]
        },
        {
          "threshold": 100,
          "contactEmails": ["admin@company.com", "finance@company.com"]
        }
      ]
    }
  ]
}
```

## Compliance and Governance

### Resource Tags

```json
{
  "tags": {
    "Environment": "Production",
    "Application": "DeepGreenAlgo",
    "Owner": "Trading Team",
    "CostCenter": "IT-Trading",
    "Compliance": "SOX",
    "DataClassification": "Confidential",
    "BackupRequired": "Yes",
    "MonitoringRequired": "Yes"
  }
}
```

### Policy Assignments

```json
{
  "policies": [
    {
      "name": "Require HTTPS for Function Apps",
      "definition": "/providers/Microsoft.Authorization/policyDefinitions/6d555dd1-86f2-4f1c-8ed7-5abae7c6cbab"
    },
    {
      "name": "Require TLS 1.2 minimum",
      "definition": "/providers/Microsoft.Authorization/policyDefinitions/f0e6e85b-9b9f-4a4b-b67b-f730d42f1b0b"
    },
    {
      "name": "Require diagnostic settings",
      "definition": "/providers/Microsoft.Authorization/policyDefinitions/7f89b1eb-583c-429a-8828-af049802c1d9"
    }
  ]
}
```

## Deployment Validation

### Pre-deployment Checks

1. **Resource Availability**: Verify all required Azure services are available
2. **Permissions**: Ensure deployment account has necessary permissions
3. **Dependencies**: Validate all dependent resources exist
4. **Configuration**: Verify all required configuration values are present
5. **Secrets**: Ensure all secrets are available in Key Vault

### Post-deployment Validation

1. **Function Health**: Verify function app is running and healthy
2. **EventGrid Subscription**: Confirm EventGrid events are being received
3. **Database Connectivity**: Test SQL database connection
4. **API Connectivity**: Verify external API connections (Alpaca, Polygon)
5. **Monitoring**: Confirm Application Insights is receiving telemetry
6. **Alerts**: Test alert rules are functioning correctly

## Troubleshooting Deployment Issues

### Common Issues and Solutions

1. **Function App Won't Start**
   - Check application settings configuration
   - Verify Python runtime version
   - Review Application Insights logs

2. **EventGrid Events Not Received**
   - Verify EventGrid subscription configuration
   - Check event type filters
   - Validate function binding configuration

3. **Database Connection Failures**
   - Verify connection string format
   - Check firewall rules
   - Validate managed identity permissions

4. **API Authentication Failures**
   - Verify API keys in Key Vault
   - Check managed identity configuration
   - Validate Key Vault access policies

5. **Performance Issues**
   - Review App Service Plan tier
   - Check memory and CPU usage
   - Optimize function timeout settings