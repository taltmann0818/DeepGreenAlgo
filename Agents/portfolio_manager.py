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
        max_position_pct: float = 0.20,
        max_positions: int = 20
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
        self.max_positions    = max_positions

    def get_current_positions(self) -> dict:
        positions = {}
        for p in self.client.get_all_positions():
            positions[p.symbol] = float(p.qty)
        return positions

    def get_account_info(self) -> dict:
        a = self.client.get_account()
        return {
            'cash': float(a.cash),
            'equity': float(a.equity)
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
        equity = acct['equity']
        cap_val = self.max_position_pct * equity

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
        holdings_map = self.get_current_positions()
        acct         = self.get_account_info()
        intial_cash, equity     = acct['cash'], acct['equity']
        cash         = intial_cash
        reserve      = self.reserve_fraction * equity
        effective    = max(intial_cash - reserve, 0.0)
        pos_cap_val  = self.max_position_pct * equity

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
            
        # Precompute scores
        scores = {
            sym: (return_map.get(sym, 0.0) * sharpe_map.get(sym, 1.0) /
                  max(var_map.get(sym, 0.0001), 1e-6))
            for sym in set(signals) | set(holdings_map)
        }

        trade_sizes = {}

        # 1) Explicit SELL signals
        for sym, sig in signals.items():
            if sig == 'SELL':
                qty = holdings_map.get(sym, 0.0)
                if qty > 0:
                    trade_sizes[sym] = -qty
                    cash += qty * price_map.get(sym, 0.0)
                    holdings_map[sym] = 0.0

        # 2) Enforce max_positions (count)
        if self.max_positions is not None:
            held = [s for s, q in holdings_map.items() if q > 0]
            # Already removed explicit sells above
            if len(held) > self.max_positions:
                # Close the lowest-score holdings first
                held_sorted = sorted(held, key=lambda s: scores[s])
                to_close = held_sorted[: len(held) - self.max_positions ]
                for sym in to_close:
                    qty = holdings_map.get(sym, 0.0)
                    if qty > 0:
                        trade_sizes[sym] = trade_sizes.get(sym, 0.0) - qty
                        cash += qty * price_map.get(sym, 0.0)
                        holdings_map[sym] = 0.0

        # 3) Build BUY candidates
        buys = []
        for sym, sig in signals.items():
            if sig != 'BUY':
                continue
            price = price_map.get(sym, 0.0)
            if price <= 0:
                continue
            var    = var_map.get(sym, 0.02)
            sharpe = sharpe_map.get(sym, 1.0)
            rtn    = return_map.get(sym, 0.0)
            score  = (rtn * sharpe / var) if var > 0 else 0.0
    
            held   = holdings_map.get(sym, 0.0)
            # don’t exceed 20% value cap
            avail_val = max(0.0, pos_cap_val - held * price)
            if avail_val <= 0:
                continue
    
            # risk‐adjusted target shares
            targ_shares = self.compute_adjusted_size(var, price, sharpe)
            alloc_shares= min(targ_shares, avail_val / price)
            cost        = alloc_shares * price
            if cost > 0:
                buys.append((sym, score, alloc_shares, cost, price))
    
        # sort descending by score
        buys.sort(key=lambda x: x[1], reverse=True)

        # 4) Allocate each BUY, freeing cash via partial sells if needed
        for sym, score, shares, cost, price in buys:
            can_spend = max(cash - reserve, 0.0)
            if cost <= can_spend:
                # full allocation
                trade_sizes[sym] = trade_sizes.get(sym, 0.0) + shares
                cash -= cost
                continue
    
            # need to free `needed` dollars
            needed = cost - can_spend
    
            # build a fresh low-score list of remaining holdings
            held_for_trim = sorted(
                [s for s,q in holdings_map.items() if q>0],
                key=lambda s: scores[s]
            )
    
            # sell just enough shares
            while needed > 0 and held_for_trim:
                low = held_for_trim.pop(0)
                qty = holdings_map.get(low, 0.0)
                p   = price_map.get(low, 0.0)
                if qty <= 0 or p <= 0:
                    continue
                sale_val = qty * p
                if sale_val > needed:
                    # partial trim
                    sell_shares = needed / p
                    trade_sizes[low] = trade_sizes.get(low, 0.0) - sell_shares
                    holdings_map[low] -= sell_shares
                    cash += needed
                    needed = 0
                else:
                    # full trim
                    trade_sizes[low] = trade_sizes.get(low, 0.0) - qty
                    holdings_map[low] = 0.0
                    cash += sale_val
                    needed -= sale_val
    
            # attempt buy with whatever freed
            can_spend = max(cash - reserve, 0.0)
            buy_shares = min(shares, can_spend / price) if price>0 else 0.0
            if buy_shares > 0:
                trade_sizes[sym] = trade_sizes.get(sym, 0.0) + buy_shares
                cash -= buy_shares * price
            else:
                # no cash left, stop further buys
                break

        # 7) Execute and return
        results = self.execute_trades(trade_sizes, price_map)

        # debug
        #print(f"Initial cash: {intial_cash:.2f}, Reserve: {reserve:.2f}, Trades: {trade_sizes},")

        return results