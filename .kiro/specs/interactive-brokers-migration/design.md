# Design Document: Interactive Brokers Migration

## Overview

This document outlines the comprehensive design for migrating DeepGreenAlgo from Alpaca/Polygon.io to Interactive Brokers (IB) as the unified trading and data platform. The migration involves a complete architectural rebuild addressing technical debt, implementing enterprise-grade data caching, hierarchical storage, and creating a modular microservices architecture optimized for rapid ML model deployment.

The design addresses the critical challenge of integrating Interactive Brokers Python API (ibapi) within Azure Functions' serverless environment, while maintaining all existing functionality and improving system performance, reliability, and maintainability.

## Architecture

### High-Level Architecture

```mermaid
graph TB
    subgraph "Azure Functions Runtime"
        AF[Azure Function App]
        AF --> CM[Connection Manager]
        AF --> DM[Data Manager]
        AF --> TM[Trading Manager]
        AF --> MM[Model Manager]
    end
    
    subgraph "Interactive Brokers"
        TWS[TWS/IB Gateway]
        IBAPI[IB Python API]
        TWS --> IBAPI
    end
    
    subgraph "Data Layer"
        DC[Data Cache]
        HS[Hierarchical Storage]
        ABS[Azure Blob Storage]
        DC --> HS
        HS --> ABS
    end
    
    subgraph "Microservices"
        DS[Data Service]
        TS[Trading Service]
        MS[Model Service]
        NS[Notification Service]
    end
    
    CM --> IBAPI
    DM --> DS
    TM --> TS
    MM --> MS
    
    DS --> DC
    TS --> CM
    MS --> DC
```

### Deployment Architecture Options

Given the complexity of IB API integration with Azure Functions, the design provides three deployment strategies:

1. **Hybrid Approach (Recommended)**: Azure Functions for orchestration + Azure Container Instances for IB connectivity
2. **Container-Based**: Full migration to Azure Container Apps
3. **VM-Based**: Dedicated Azure VMs with auto-scaling

## Components and Interfaces

### 1. Interactive Brokers Connection Manager

**Purpose**: Manages persistent connections to IB TWS/Gateway with connection pooling and failover.

**Key Features**:
- Connection lifecycle management
- Automatic reconnection with exponential backoff
- Thread-safe connection pooling
- Health monitoring and alerting
- Graceful shutdown handling

**Interface**:
```python
class IBConnectionManager:
    def __init__(self, host: str, port: int, client_id: int)
    async def connect() -> bool
    async def disconnect() -> None
    def get_connection() -> IBConnection
    def is_connected() -> bool
    async def health_check() -> HealthStatus
```

### 2. Data Abstraction Layer

**Purpose**: Provides unified interface for market data regardless of source (IB vs fallback providers).

**Key Components**:
- **Market Data Service**: Real-time and historical OHLCV data
- **Fundamental Data Service**: Company financials and ratios
- **News Data Service**: News feeds and sentiment analysis
- **Scanner Service**: Market screening and filtering

**Interface**:
```python
class IDataProvider(Protocol):
    async def get_historical_data(symbol: str, timeframe: str, start: datetime, end: datetime) -> pd.DataFrame
    async def get_real_time_data(symbols: List[str]) -> Dict[str, MarketData]
    async def get_fundamental_data(symbol: str) -> FundamentalData
    async def get_news_data(symbol: str, start: datetime, end: datetime) -> List[NewsItem]
```

### 3. Intelligent Data Caching System

**Purpose**: Multi-tier caching system to minimize API calls and improve performance.

**Cache Hierarchy**:
- **L1 Cache**: In-memory Redis cache for hot data (< 1 hour old)
- **L2 Cache**: Azure Blob Storage for warm data (< 3 days old)

**Features**:
- Intelligent cache warming based on usage patterns
- Automatic cache invalidation and refresh
- Compression and deduplication
- Cache hit ratio monitoring

### 4. Hierarchical Data Storage

**Purpose**: Optimized data organization for efficient retrieval and cost management.

**Storage Structure**:
```
/market-data/
  /{year}/
    /{month}/
      /{day}/
        /ohlcv/
          /{symbol}.parquet
        /fundamentals/
          /{symbol}.json
        /news/
          /{symbol}_news.json
```

**Features**:
- Partitioned by time for efficient querying
- Compressed Parquet format for OHLCV data
- JSON for semi-structured data (news, fundamentals)
- Automated lifecycle management (hot → warm → delete)

### 5. Trading Execution Engine

**Purpose**: Handles order management, execution, and portfolio synchronization.

**Key Components**:
- **Order Manager**: Order lifecycle management
- **Risk Manager**: Pre-trade risk checks
- **Execution Engine**: Smart order routing and execution
- **Portfolio Synchronizer**: Real-time position tracking

**Interface**:
```python
class TradingEngine:
    async def place_order(order: OrderRequest) -> OrderResponse
    async def cancel_order(order_id: str) -> bool
    async def get_positions() -> Dict[str, Position]
    async def get_account_info() -> AccountInfo
```

### 6. Model Deployment Pipeline

**Purpose**: Streamlined ML model deployment with A/B testing and monitoring.

**Features**:
- Containerized model serving
- Blue-green deployments
- Model performance and drift monitoring
- Feature store integration

## Data Models

### Market Data Models

```python
@dataclass
class MarketData:
    symbol: str
    timestamp: datetime
    open: float
    high: float
    low: float
    close: float
    volume: int
    vwap: Optional[float] = None
    
@dataclass
class FundamentalData:
    symbol: str
    market_cap: float
    pe_ratio: Optional[float]
    pb_ratio: Optional[float]
    dividend_yield: Optional[float]
    sector: str
    industry: str
```

### Trading Models

```python
@dataclass
class OrderRequest:
    symbol: str
    quantity: int
    order_type: OrderType
    side: OrderSide
    price: Optional[float] = None
    time_in_force: TimeInForce = TimeInForce.DAY
    
@dataclass
class Position:
    symbol: str
    quantity: int
    avg_cost: float
    market_value: float
    unrealized_pnl: float
```

### Configuration Models

```python
@dataclass
class IBConfig:
    host: str = "127.0.0.1"
    port: int = 7497
    client_id: int = 1
    timeout: int = 30
    max_retries: int = 3
    
@dataclass
class CacheConfig:
    redis_connection_string: str
    default_ttl: int = 3600
    max_memory_mb: int = 512
```

## Error Handling

### Connection Management

- **Connection Failures**: Automatic retry with exponential backoff (1s, 2s, 4s, 8s, 16s)
- **Timeout Handling**: Configurable timeouts for different operation types
- **Rate Limiting**: Built-in rate limiting to respect IB API limits
- **Circuit Breaker**: Fail-fast pattern for cascading failures

### Data Quality

- **Missing Data**: Fallback to cached data or alternative sources
- **Stale Data**: Automatic refresh triggers based on data age
- **Corrupt Data**: Data validation and sanitization pipelines
- **Schema Changes**: Backward-compatible data transformations

### Trading Errors

- **Order Rejections**: Detailed error logging and retry logic
- **Insufficient Funds**: Pre-trade validation and position sizing
- **Market Closures**: Schedule-aware trading with market hours validation
- **Connectivity Issues**: Graceful degradation and manual intervention alerts

## Testing Strategy

### Unit Testing

- **Component Isolation**: Mock external dependencies (IB API, Azure services)
- **Data Validation**: Comprehensive data model validation tests
- **Error Scenarios**: Extensive error condition testing
- **Performance**: Load testing for high-frequency operations

### Integration Testing

- **IB API Integration**: End-to-end testing with IB paper trading
- **Azure Services**: Integration tests with actual Azure resources
- **Data Pipeline**: Full data flow validation from source to storage
- **Trading Workflow**: Complete trading cycle testing

### Performance Testing

- **Latency**: Sub-second response time requirements
- **Throughput**: Handle 1000+ concurrent data requests
- **Memory Usage**: Optimize for Azure Functions memory limits
- **Cache Performance**: 95%+ cache hit ratio for frequently accessed data

### Deployment Testing

- **Blue-Green Deployments**: Zero-downtime deployment validation
- **Configuration Management**: Environment-specific configuration testing
- **Monitoring**: Alert and functionality validation

## Migration Strategy

### Phase 1: Infrastructure Setup (Weeks 1-2)
- Set up Azure Container Instances for IB connectivity
- Implement basic IB connection management
- Create data abstraction layer interfaces
- Set up monitoring and logging infrastructure

### Phase 2: Data Migration (Weeks 3-4)
- Implement IB market data integration
- Build caching and storage systems
- Migrate historical data to new storage format
- Implement data quality validation

### Phase 3: Trading Migration (Weeks 5-6)
- Implement IB trading integration
- Build order management system
- Implement risk management controls
- Conduct extensive paper trading tests

### Phase 4: Model Integration (Weeks 7-8)
- Integrate existing ML models with new data pipeline
- Implement model deployment pipeline
- Conduct A/B testing framework
- Performance optimization and tuning

### Phase 5: Production Deployment (Weeks 9-10)
- Gradual rollout with feature flags
- Monitor system performance and stability
- Complete documentation and runbooks
- Team training and knowledge transfer

## Risk Mitigation

### Technical Risks

- **IB API Complexity**: Extensive testing and fallback mechanisms
- **Azure Functions Limitations**: Hybrid deployment architecture
- **Data Migration**: Parallel running of old and new systems
- **Performance Degradation**: Comprehensive monitoring and alerting

### Operational Risks

- **Trading Disruption**: Phased migration with rollback capabilities
- **Data Loss**: Multiple backup strategies and validation
- **Team Knowledge**: Comprehensive documentation and training
- **Vendor Lock-in**: Abstraction layers for future flexibility

### Financial Risks

- **Cost Overruns**: Detailed cost monitoring and optimization
- **Trading Losses**: Enhanced risk management and position limits
- **Regulatory Compliance**: Audit trails and compliance monitoring
- **Market Impact**: Gradual migration during low-volatility periods