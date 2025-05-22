import pandas as pd
from alpaca.trading.client import TradingClient
from alpaca.trading.requests import GetAssetsRequest, MarketOrderRequest
from alpaca.trading.enums import AssetClass, OrderSide, TimeInForce
import os

class PortfolioManagerAgent:
    """
    PortfolioManagerAgent computes position sizes based on daily VaR and
    adjusts them by backtested Sharpe ratios, while ensuring sufficient
    capital for executions, handling buy/sell/hold signals, supporting
    fractional share sizes, and normalizing allocations to a target capital usage.

    Attributes:
        capital (float): Total capital available for risk calculations.
        Risk_fraction (float): Fraction of capital to risk per trade (e.g., 0.01 for 1%).
        Sharpe_target (float): Reference a Sharpe ratio for sizing (e.g., 1.0).
        Reserve_fraction (float): Fraction of available cash to hold in reserve (e.g., 0.1 for 10%).
        Min_size (float or None): Minimum number of shares per trade.
        Max_size (float or None): Maximum number of shares per trade.
        Alpaca_client (TradingClient or None): Alpaca trading client for account data and trading.
    """

    def __init__(
        self,
        capital: float = None,
        risk_fraction: float = 0.01,
        sharpe_target: float = 1.0,
        reserve_fraction: float = 0.0,
        min_size: float = None,
        max_size: float = None,
        alpaca_api_key: str = None,
        alpaca_api_secret: str = None,
        paper: bool = True
    ):
        # Initialize the Alpaca client if API keys are provided
        self.alpaca_client = None
        if alpaca_api_key and alpaca_api_secret:
            self.alpaca_client = TradingClient(alpaca_api_key, alpaca_api_secret, paper=paper)
        elif 'ALPACA_API_KEY' in os.environ and 'ALPACA_API_SECRET' in os.environ:
            self.alpaca_client = TradingClient(
                os.environ['ALPACA_API_KEY'], 
                os.environ['ALPACA_API_SECRET'], 
                paper=paper
            )

        # Get account information if a client is available
        if self.alpaca_client and capital is None:
            account = self.alpaca_client.get_account()
            self.capital = float(account.buying_power)
        else:
            self.capital = capital

        self.risk_fraction = risk_fraction
        self.sharpe_target = sharpe_target
        self.reserve_fraction = reserve_fraction
        self.min_size = min_size
        self.max_size = max_size

    def compute_baseline_size(self, var_daily: float, price: float) -> float:
        """
        Compute the baseline share count based on daily VaR and price.

        N_baseline = (risk_fraction * capital) / (VaR_daily * price)
        """
        return (self.risk_fraction * self.capital) / (var_daily * price)

    def compute_adjusted_size(self, var_daily: float, price: float, sharpe: float) -> float:
        """
        Compute unnormalized position size (can be fractional), adjusting baseline by Sharpe ratio
        and applying optional caps/floors.

        N_raw = N_baseline * (sharpe / sharpe_target)
        """
        baseline = self.compute_baseline_size(var_daily, price)
        factor = sharpe / self.sharpe_target if self.sharpe_target != 0 else 0
        size = baseline * factor

        if self.min_size is not None:
            size = max(size, self.min_size)
        if self.max_size is not None:
            size = min(size, self.max_size)

        return size

    def compute_buy_sizes(
        self,
        var_map: dict,
        price_map: dict,
        sharpe_map: dict,
        available_cash: float,
    ) -> dict:
        """
        Compute buy share counts (fractional) for multiple tickers.
        Normalize across tickers so total spend = available_cash * (1 - reserve_fraction).

        Returns: {ticker: shares_to_buy (float)}
        """
        # Calculate raw sizes and dollar demands
        raw_sizes = {}
        raw_dollars = {}
        for ticker, var in var_map.items():
            price = price_map[ticker]
            sharpe = sharpe_map[ticker]
            n_raw = self.compute_adjusted_size(var, price, sharpe)
            raw_sizes[ticker] = n_raw
            raw_dollars[ticker] = n_raw * price

        total_raw_dollar = sum(raw_dollars.values())
        target_capital = available_cash * (1 - self.reserve_fraction)

        # Determine a scaling factor (<=1 to not exceed target_capital)
        scale = min(1.0, target_capital / total_raw_dollar) if total_raw_dollar > 0 else 0

        # Apply scaling and ensure affordability
        sizes = {}
        cash_used = 0.0
        for ticker, n_raw in raw_sizes.items():
            price = price_map[ticker]
            n_scaled = n_raw * scale
            # Ensure not exceeding cash by construction
            sizes[ticker] = n_scaled
            cash_used += n_scaled * price

        return sizes

    def compute_trade_sizes(
        self,
        signals: dict,
        var_map: dict,
        price_map: dict,
        sharpe_map: dict,
        holdings_map: dict,
        available_cash: float,
    ) -> dict:
        """
        Compute trade sizes for buy/sell/hold signals with fractional shares.
        Prioritize sell signals to free up cash before sizing buys.

        Returns: {ticker: delta_shares (float)}, positive = buy, negative = sell.
        """
        # === 1. Process sells first to free up cash ===
        sell_sizes = {}
        for ticker, signal in signals.items():
            if signal.lower() == 'sell':
                held = holdings_map.get(ticker, 0)
                # Only queue sell orders for currently held positions
                if held > 0:
                    var = var_map.get(ticker, 0)
                    price = price_map.get(ticker, 0)
                    sharpe = sharpe_map.get(ticker, 0)
                    desired = self.compute_adjusted_size(var, price, sharpe)
                    size = min(desired, held)
                    sell_sizes[ticker] = size

        # === 2. Process buys with updated cash ===
        buy_signals = {t: sig for t, sig in signals.items() if sig.lower() == 'buy'}
        buy_sizes = self.compute_buy_sizes(
            var_map={t: var_map[t] for t in buy_signals},
            price_map={t: price_map[t] for t in buy_signals},
            sharpe_map={t: sharpe_map[t] for t in buy_signals},
            available_cash=available_cash
        )

        # === 3. Combine buy and sell deltas ===
        trade_sizes = {}
        for ticker in signals:
            sig = signals[ticker].lower()
            if sig == 'sell':
                trade_sizes[ticker] = -sell_sizes.get(ticker, 0.0)
            elif sig == 'buy':
                trade_sizes[ticker] = buy_sizes.get(ticker, 0.0)
            else:
                trade_sizes[ticker] = 0.0

        return trade_sizes

    def compute_sizes_from_series(
            self,
            signals: pd.Series,
            close_prices: pd.Series,
            var_series: pd.Series,
            sharpe_series: pd.Series,
            holdings: pd.Series,
    ) -> pd.Series:
        """
        Convenience wrapper that accepts Pandas Series inputs (indexed by ticker) for
        signals ('buy','sell','hold'), close prices, daily VaR, Sharpe, and holdings,
        and returns a Pandas Series of trade size deltas without cash constraints.
        """
        # Convert Series to dictionaries
        signals_dict = signals.to_dict()
        price_map = close_prices.to_dict()
        var_map = var_series.to_dict()
        sharpe_map = sharpe_series.to_dict()
        holdings_map = holdings.to_dict()

        trade_sizes = {}
        for ticker, signal in signals_dict.items():
            var = var_map.get(ticker, 0.0)
            price = price_map.get(ticker, 0.0)
            sharpe = sharpe_map.get(ticker, 0.0)
            held = holdings_map.get(ticker, 0.0)
            desired = self.compute_adjusted_size(var, price, sharpe)

            if signal.lower() == 'buy':
                trade_sizes[ticker] = desired
            elif signal.lower() == 'sell':
                # Only queue sell orders for currently held positions
                if held > 0:
                    trade_sizes[ticker] = -min(desired, held)  # Negative for sale
                else:
                    trade_sizes[ticker] = 0.0
            else:
                trade_sizes[ticker] = 0.0

        # Return results aligned to the original signals index
        return pd.Series(trade_sizes).reindex(signals.index).fillna(0.0)

    def get_current_positions(self):
        """
        Get current positions from the Alpaca account.

        Returns:
            dict: Dictionary mapping ticker symbols to current position quantities
        """
        if not self.alpaca_client:
            raise ValueError("Alpaca client not initialized. Provide API keys to use this method.")

        positions = {}
        for position in self.alpaca_client.get_all_positions():
            positions[position.symbol] = float(position.qty)

        return positions

    def get_account_info(self):
        """
        Get account information from Alpaca.

        Returns:
            dict: Dictionary with account information including buying_power, equity, etc.
        """
        if not self.alpaca_client:
            raise ValueError("Alpaca client not initialized. Provide API keys to use this method.")

        account = self.alpaca_client.get_account()
        return {
            'buying_power': float(account.buying_power),
            'equity': float(account.equity),
            'cash': float(account.cash),
            'portfolio_value': float(account.portfolio_value),
            'initial_margin': float(account.initial_margin),
            'maintenance_margin': float(account.maintenance_margin),
            'daytrade_count': int(account.daytrade_count),
            'last_equity': float(account.last_equity),
            'status': account.status
        }

    def execute_trades(self, trade_sizes, price_map):
        """
        Execute trades via Alpaca API based on calculated trade sizes.
        Prioritizes the sell orders over buy orders.
        Ensures no single order exceeds 20% of the account's portfolio value.

        Args:
            trade_sizes (dict): Dictionary mapping ticker symbols to trade sizes (positive for buy, negative for sale)
            price_map (dict): Dictionary mapping ticker symbols to current prices

        Returns:
            dict: Dictionary with execution results for each ticker
        """
        if not self.alpaca_client:
            raise ValueError("Alpaca client not initialized. Provide API keys to use this method.")

        results = {}

        # Get account information to check portfolio value
        account_info = self.get_account_info()
        portfolio_value = account_info['portfolio_value']
        max_order_value = portfolio_value * 0.20  # 20% of portfolio value

        # Sort trade_sizes to prioritize sells (negative values) over buys (positive values)
        # First process all sells, then all buys
        sell_orders = {ticker: size for ticker, size in trade_sizes.items() if size < 0}
        buy_orders = {ticker: size for ticker, size in trade_sizes.items() if size > 0}

        # Check and adjust order sizes to ensure no order exceeds 20% of portfolio value
        adjusted_sell_orders = {}
        for ticker, size in sell_orders.items():
            order_value = abs(size) * price_map.get(ticker, 0)
            if order_value > max_order_value:
                # Adjust size to not exceed 20% of portfolio value
                adjusted_size = -(max_order_value / price_map.get(ticker, 1))
                adjusted_sell_orders[ticker] = adjusted_size
                print(f"Adjusted sell order for {ticker} from {size} to {adjusted_size} to stay within 20% portfolio value limit")
            else:
                adjusted_sell_orders[ticker] = size

        adjusted_buy_orders = {}
        for ticker, size in buy_orders.items():
            order_value = size * price_map.get(ticker, 0)
            if order_value > max_order_value:
                # Adjust size to not exceed 20% of portfolio value
                adjusted_size = max_order_value / price_map.get(ticker, 1)
                adjusted_buy_orders[ticker] = adjusted_size
                print(f"Adjusted buy order for {ticker} from {size} to {adjusted_size} to stay within 20% portfolio value limit")
            else:
                adjusted_buy_orders[ticker] = size

        # Update the orders with adjusted sizes
        sell_orders = adjusted_sell_orders
        buy_orders = adjusted_buy_orders

        # Process all sell orders first
        for ticker, size in sell_orders.items():
            if abs(size) < 0.0001:  # Skip very small trades
                results[ticker] = {'status': 'skipped', 'reason': 'size too small'}
                continue

            try:
                # Create the market order request for sale
                order_request = MarketOrderRequest(
                    symbol=ticker,
                    qty=abs(size),
                    side=OrderSide.SELL,
                    time_in_force=TimeInForce.DAY,
                    #extended_hours=True,
                )

                # Submit order
                order = self.alpaca_client.submit_order(order_request)

                # Store result
                results[ticker] = {
                    'status': 'submitted',
                    'order_id': order.id,
                    'client_order_id': order.client_order_id,
                    'created_at': order.created_at,
                    'side': OrderSide.SELL.value,
                    'qty': abs(size)
                }

            except Exception as e:
                results[ticker] = {
                    'status': 'error',
                    'error': str(e)
                }

        # Then process all buy orders
        for ticker, size in buy_orders.items():
            if abs(size) < 0.0001:  # Skip very small trades
                results[ticker] = {'status': 'skipped', 'reason': 'size too small'}
                continue

            try:
                # Create the market order request for buy
                order_request = MarketOrderRequest(
                    symbol=ticker,
                    qty=abs(size),
                    side=OrderSide.BUY,
                    time_in_force=TimeInForce.DAY,
                    #extended_hours=True,
                )

                # Submit order
                order = self.alpaca_client.submit_order(order_request)

                # Store result
                results[ticker] = {
                    'status': 'submitted',
                    'order_id': order.id,
                    'client_order_id': order.client_order_id,
                    'created_at': order.created_at,
                    'side': OrderSide.BUY.value,
                    'qty': abs(size)
                }

            except Exception as e:
                results[ticker] = {
                    'status': 'error',
                    'error': str(e)
                }

        return results
