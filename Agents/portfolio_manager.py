import pandas as pd
from alpaca.trading.client import TradingClient
from alpaca.trading.requests import MarketOrderRequest
from alpaca.trading.enums import OrderSide, TimeInForce
import os

class PortfolioManagerAgent:
    def __init__(
        self,
        risk_fraction: float = 0.01,
        sharpe_target: float = 1.0,
        reserve_fraction: float = 0.05,
        min_size: float = None,
        max_size: float = None,
        alpaca_api_key: str = None,
        alpaca_api_secret: str = None,
        paper: bool = True,
        max_position_pct: float = 0.20
    ):
        # Initialize the Alpaca client if API keys are provided
        self.client = None
        if alpaca_api_key and alpaca_api_secret:
            self.client = TradingClient(alpaca_api_key, alpaca_api_secret, paper=paper)
        elif 'ALPACA_API_KEY' in os.environ and 'ALPACA_API_SECRET' in os.environ:
            self.client = TradingClient(
                os.environ['ALPACA_API_KEY'], 
                os.environ['ALPACA_API_SECRET'], 
                paper=paper
            )
        acct = self.client.get_account()
        self.capital = float(acct.buying_power)
        self.risk_fraction = risk_fraction
        self.sharpe_target = sharpe_target
        self.reserve_fraction = reserve_fraction
        self.min_size = min_size
        self.max_size = max_size
        self.max_position_pct = max_position_pct

    def get_current_positions(self) -> dict:
        positions = {}
        for p in self.client.get_all_positions():
            positions[p.symbol] = float(p.qty)
        return positions

    def get_account_info(self) -> dict:
        a = self.client.get_account()
        return {
            'cash': float(a.cash),
            'portfolio_value': float(a.portfolio_value)
        }

    def compute_baseline_size(self, var_daily: float, price: float) -> float:
        return (self.risk_fraction * self.capital) / (var_daily * price)

    def compute_adjusted_size(self, var_daily: float, price: float, sharpe: float) -> float:
        n = self.compute_baseline_size(var_daily, price) * (sharpe / self.sharpe_target if self.sharpe_target else 0)
        if self.min_size: n = max(n, self.min_size)
        if self.max_size: n = min(n, self.max_size)
        return n

    def execute_trades(self, trade_sizes: dict, price_map: dict) -> dict:
        """Sell orders first, then buys, enforcing 20% position cap."""
        acct = self.get_account_info()
        pv = acct['portfolio_value']
        cap_val = self.max_position_pct * pv

        results = {}
        # -- Sells
        for sym, delta in trade_sizes.items():
            if delta >= 0: continue
            qty = abs(delta)
            # cap order value
            val = qty * price_map.get(sym,0)
            if val > cap_val:
                qty = cap_val / price_map.get(sym,1)
            if qty < 1e-4:
                results[sym] = {'status':'skipped'}
                continue
            req = MarketOrderRequest(symbol=sym, qty=qty, side=OrderSide.SELL, time_in_force=TimeInForce.DAY)
            #order = self.client.submit_order(req)
            results[sym] = {'side':'sell','qty':qty}#,'id':order.id}

        # -- Buys
        for sym, delta in trade_sizes.items():
            if delta <= 0: continue
            qty = delta
            val = qty * price_map.get(sym,0)
            if val > cap_val:
                qty = cap_val / price_map.get(sym,1)
            if qty < 1e-4:
                results[sym] = {'status':'skipped'}
                continue
            req = MarketOrderRequest(symbol=sym, qty=qty, side=OrderSide.BUY, time_in_force=TimeInForce.DAY)
            #order = self.client.submit_order(req)
            results[sym] = {'side':'buy','qty':qty}#,'id':order.id}

        return results

    def rebalance(
        self,
        predictions: pd.DataFrame,
        price_map: dict,
        var_map: dict,
        sharpe_map: dict,
        rho_buy: float = 0.0219,
        rho_sell: float = -0.0771,
    ) -> dict:
        # 1) Fetch state
        holdings_map = self.get_current_positions()
        acct         = self.get_account_info()
        intial_cash, pv     = acct['cash'], acct['portfolio_value']
        cash         = intial_cash
        reserve      = self.reserve_fraction * pv
        effective    = max(intial_cash - reserve, 0.0)
        pos_cap_val  = self.max_position_pct * pv

        # 2) Universe & signals + scores
        universe   = set(predictions['Ticker']) | set(holdings_map)
        signals    = {}
        return_map = {}

        for t in universe:
            price = price_map.get(t, 0)
            df_t  = predictions[predictions['Ticker']==t]
            rtn   = (df_t['Predicted'].iloc[-1] - price) / price if (not df_t.empty and price>0) else 0.0
            return_map[t] = rtn

            # buy/hold/sell
            if rtn > rho_buy:     signals[t] = 'BUY'
            elif rtn < rho_sell:  signals[t] = 'SELL'
            else:                 signals[t] = 'HOLD'
            
        # 1) Precompute scores for all holdings
        scores = {
            sym: (return_map.get(sym, 0.0) * sharpe_map.get(sym, 1.0) /
                  max(var_map.get(sym, 0.0001), 1e-6))
            for sym in set(signals) | set(holdings_map)
        }

        # 2) Build a sorted list of held tickers eligible for trimming
        held_sorted = sorted(
            [sym for sym, qty in holdings_map.items() if qty > 0 and signals.get(sym) != 'SELL'],
            key=lambda s: scores[s]
        )

        # 3) Prepare buy candidates sorted by descending score
        buys = []
        for sym, sig in signals.items():
            if sig != 'BUY':
                continue
            price   = price_map.get(sym, 0.0)
            var     = var_map.get(sym, 0.02)
            sharpe  = sharpe_map.get(sym, 1.0)
            ret     = return_map.get(sym, 0.0)
            score   = (ret * sharpe / var) if var > 0 else 0.0
            held    = holdings_map.get(sym, 0.0)
            max_val = max(0.0, pos_cap_val - held * price)
            if max_val <= 0 or price <= 0:
                continue
            desired_shares = self.compute_adjusted_size(var, price, sharpe)
            alloc_shares   = min(desired_shares, max_val / price)
            cost           = alloc_shares * price
            if alloc_shares > 0 and cost > 0:
                buys.append((sym, score, alloc_shares, cost, price))

        buys.sort(key=lambda x: x[1], reverse=True)

        trade_sizes = {}

        # 4) First honor explicit SELL signals fully
        for sym, sig in signals.items():
            if sig == 'SELL':
                qty = holdings_map.get(sym, 0.0)
                if qty > 0:
                    trade_sizes[sym] = -qty
                    cash += qty * price_map.get(sym, 0.0)
                    holdings_map[sym] = 0.0

        # 5) Greedily allocate each BUY, trimming held_sorted as needed
        for sym, score, shares, cost, price in buys:
            # how much we can spend right now
            can_spend = max(cash - reserve, 0.0)
            if cost <= can_spend:
                # full buy
                trade_sizes[sym] = trade_sizes.get(sym, 0.0) + shares
                cash -= cost
            else:
                needed = cost - can_spend
                # trim lowest‐score holdings until we've freed enough
                while needed > 0 and held_sorted:
                    low = held_sorted.pop(0)
                    qty = holdings_map.get(low, 0.0)
                    if qty <= 0:
                        continue
                    sale_cash = qty * price_map.get(low, 0.0)
                    trade_sizes[low] = trade_sizes.get(low, 0.0) - qty
                    cash += sale_cash
                    needed -= sale_cash
                    holdings_map[low] = 0.0

                # recalc spendable
                can_spend = max(cash - reserve, 0.0)
                buy_shares = min(shares, can_spend / price) if price > 0 else 0.0
                if buy_shares > 0:
                    trade_sizes[sym] = trade_sizes.get(sym, 0.0) + buy_shares
                    cash -= buy_shares * price
                # if still no capacity, we simply skip further buys
                if buy_shares < shares:
                    break

        # 7) Execute and return
        results = self.execute_trades(trade_sizes, price_map)

        # debug
        print(f"Initial cash: {intial_cash:.2f}, Reserve: {reserve:.2f}, Trades: {trade_sizes},")

        return results
