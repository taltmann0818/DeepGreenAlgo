import logging
import os
import numpy as np
import pandas as pd
import cvxpy as cp
import math
from typing import Dict, List, Optional, Tuple
from alpaca.trading.client import TradingClient
from alpaca.trading.requests import MarketOrderRequest
from alpaca.trading.enums import OrderSide, TimeInForce

class PortfolioManagerAgent:
    """
    Enterprise-grade portfolio optimizer using Quadratic Programming.

    Optimizes the objective: max w^T α - (1/2) λ w^T Σ w - TC(w)
    where:
    - w: portfolio weights
    - α: pure alpha vector (neutralized and scaled)
    - λ: risk aversion parameter
    - Σ: covariance matrix
    - TC(w): transaction costs

    Features:
    - Accepts pre-processed alpha vectors from alpha pipeline
    - Sector and position size constraints
    - Transaction cost modeling with market impact
    - Turnover penalties
    - Risk budgeting and factor exposure limits
    - Enterprise-grade optimization techniques
    """
    def __init__(
        self,
        alpaca_api_key: str = None,
        alpaca_api_secret: str = NotImplemented,
        paper: bool = True,
        risk_aversion: float = 0.5,
        turnover_penalty: float = 0.01,
        max_position_pct: float = 0.20,
        max_sector_pct: float = 0.25,
        max_turnover: float = 0.50,
        transaction_cost_bps: float = 5.0,
        market_impact_coeff: float = 0.0,
        reserve_fraction: float = 0.02,
        min_position_size: float = 0.01,
        logger = None,
    ):
        # Alpaca client
        if alpaca_api_key and alpaca_api_secret:
            self.client = TradingClient(alpaca_api_key, alpaca_api_secret, paper=paper)
        elif 'ALPACA_API_KEY' in os.environ and 'ALPACA_API_SECRET' in os.environ:
            self.client = TradingClient(
                os.environ['ALPACA_API_KEY'],
                os.environ['ALPACA_API_SECRET'],
                paper=paper
            )
        else:
            self.client = None

        # Account capital
        self.capital = 0.0
        if self.client:
            acct = self.client.get_account()
            self.capital = float(acct.buying_power)

        # QP Optimization parameters
        self.risk_aversion = risk_aversion  # λ in objective function
        self.turnover_penalty = turnover_penalty
        self.max_position_pct = max_position_pct
        self.max_sector_pct = max_sector_pct
        self.max_turnover = max_turnover
        self.transaction_cost_bps = transaction_cost_bps / 10000.0  # Convert bps to decimal
        self.market_impact_coeff = market_impact_coeff
        self.reserve_fraction = reserve_fraction
        self.min_position_size = min_position_size

        # Sector mappings (can be extended)
        self.sector_map = self._get_default_sector_map()

        # Risk model parameters
        self.volatility_lookback = 252  # 1 year
        self.correlation_lookback = 126  # 6 months
        self.half_life = 63  # 3 months for exponential weighting

        # Azure logger
        if logger is not None:
            self.logger = logger

    def _get_default_sector_map(self) -> Dict[str, str]:
        """
        Default sector mapping for common tickers.
        In production, this would be loaded from a database or external service.
        """
        return {
            # Technology
            'AAPL': 'Technology', 'MSFT': 'Technology', 'GOOGL': 'Technology', 'GOOG': 'Technology',
            'AMZN': 'Technology', 'TSLA': 'Technology', 'META': 'Technology', 'NVDA': 'Technology',
            'NFLX': 'Technology', 'ADBE': 'Technology', 'CRM': 'Technology', 'ORCL': 'Technology',

            # Financial Services
            'JPM': 'Financials', 'BAC': 'Financials', 'WFC': 'Financials', 'GS': 'Financials',
            'MS': 'Financials', 'C': 'Financials', 'BRK.B': 'Financials', 'V': 'Financials',
            'MA': 'Financials', 'AXP': 'Financials',

            # Healthcare
            'JNJ': 'Healthcare', 'PFE': 'Healthcare', 'UNH': 'Healthcare', 'ABBV': 'Healthcare',
            'MRK': 'Healthcare', 'TMO': 'Healthcare', 'ABT': 'Healthcare', 'LLY': 'Healthcare',

            # Consumer
            'PG': 'Consumer', 'KO': 'Consumer', 'PEP': 'Consumer', 'WMT': 'Consumer',
            'HD': 'Consumer', 'MCD': 'Consumer', 'NKE': 'Consumer', 'SBUX': 'Consumer',

            # Energy
            'XOM': 'Energy', 'CVX': 'Energy', 'COP': 'Energy', 'SLB': 'Energy',

            # Industrials
            'BA': 'Industrials', 'CAT': 'Industrials', 'GE': 'Industrials', 'MMM': 'Industrials',

            # Default sector for unknown tickers
        }

    def get_current_positions(self) -> dict:
        positions = {}
        if not self.client:
            return positions
        for p in self.client.get_all_positions():
            positions[p.symbol] = float(p.qty)
        return positions

    def get_account_info(self) -> dict:
        if not self.client:
            self._initialize_capital()
            return {'cash': self.capital, 'portfolio_value': self.capital}
        a = self.client.get_account()
        return {'cash': float(a.buying_power), 'portfolio_value': float(a.portfolio_value)}

    def execute_trades(self, trade_sizes: dict, price_map: dict) -> dict:
        results = {}
        if not self.client:
            return {sym: {'status': 'no-client'} for sym in trade_sizes}
        pv = self.get_account_info()['portfolio_value']
        cap_val = self.max_position_pct * pv
        # Sell first
        for sym, delta in trade_sizes.items():
            if delta >= 0: continue
            qty = abs(delta)
            price = price_map.get(sym, 0)
            val = qty * price
            if val > cap_val:
                qty = cap_val / max(price_map.get(sym,1),1)
                val = qty * price
            if val < 1.0:
                results[sym] = {'status': 'skipped-minimum', 'message': f'${val:.2f} < $1 min'}
                continue
            try:
                req = MarketOrderRequest(symbol=sym, qty=qty, side=OrderSide.SELL, time_in_force=TimeInForce.DAY)
                #order = self.client.submit_order(req)
                results[sym] = {'side':'sell','qty':qty,'price':price,'value':val}#,'order_id':order.id,'order_type':order.type,'status':order.status}
            except Exception as e:
                results[sym] = {'status':'order failed', 'message':e}
        # Then buys
        for sym, delta in trade_sizes.items():
            if delta <= 0: continue
            qty = delta
            price = price_map.get(sym, 0)
            val = qty * price
            if val > cap_val:
                qty = cap_val / max(price_map.get(sym,1),1)
                val = qty * price
            if val < 1.0:
                results[sym] = {'status': 'skipped-minimum', 'message': f'${val:.2f} < $1 min'}
                continue
            try:
                req = MarketOrderRequest(symbol=sym, qty=qty, side=OrderSide.BUY, time_in_force=TimeInForce.DAY)
                #order = self.client.submit_order(req)
                results[sym] = {'side':'buy','qty':qty,'price':price,'value':val}#,'order_id':order.id,'order_type':order.type,'status':order.status}
            except Exception as e:
                results[sym] = {'status':'order failed', 'message':e}
                
        return results

    def _estimate_transaction_costs(
        self, 
        current_weights: pd.Series, 
        target_weights: pd.Series,
        volumes: Optional[pd.Series] = None
    ) -> float:
        """
        Estimate transaction costs including market impact.
        TC(w) = c₁ * |Δw| + c₂ * |Δw|^1.5 (market impact)
        """
        delta_w = target_weights - current_weights.reindex(target_weights.index).fillna(0.0)

        # Linear transaction costs (bid-ask spread, commissions)
        linear_costs = self.transaction_cost_bps * np.abs(delta_w).sum()

        # Market impact costs (proportional to trade size^1.5)
        if volumes is not None:
            # Scale market impact by inverse of volume (less liquid = higher impact)
            volume_adj = 1.0 / (volumes.reindex(target_weights.index).fillna(1e6) / 1e6)
            impact_costs = self.market_impact_coeff * (volume_adj * np.abs(delta_w) ** 1.5).sum()
        else:
            impact_costs = self.market_impact_coeff * (np.abs(delta_w) ** 1.5).sum()

        return linear_costs + impact_costs

    def _estimate_risk_model(self, price_history: pd.DataFrame) -> pd.DataFrame:
        """
        Estimate covariance matrix using robust methods.
        Uses simple historical covariance with regularization for numerical stability.
        """
        returns = price_history.pct_change().dropna()

        if len(returns) < 10:
            # Very short history - use identity matrix scaled by average variance
            n = len(price_history.columns)
            avg_var = 0.0004  # Default daily variance (2% annual vol)
            return pd.DataFrame(
                np.eye(n) * avg_var,
                index=price_history.columns,
                columns=price_history.columns
            )

        # Simple historical covariance
        cov_matrix = returns.cov()

        # Handle NaN values
        cov_matrix = cov_matrix.fillna(0.0)

        # Use a simple diagonal covariance matrix for robustness
        # This eliminates correlation effects but ensures numerical stability
        n = cov_matrix.shape[0]
        variances = np.diag(cov_matrix.values)

        # Use median variance if any are zero or negative
        median_var = np.median(variances[variances > 0]) if np.any(variances > 0) else 0.0004
        variances = np.where(variances <= 0, median_var, variances)

        # Create diagonal covariance matrix
        cov_diagonal = np.diag(variances)

        return pd.DataFrame(cov_diagonal, index=cov_matrix.index, columns=cov_matrix.columns)

    def solve_qp(
        self,
        alpha: pd.Series,
        cov:   pd.DataFrame,
        w_prev: pd.Series,
        #beta:  pd.Series,
        w_bounds: tuple = (-0.05, 0.05),
        sector_matrix: pd.DataFrame | None = None,
        sector_max:    np.ndarray | None = None,
        solver: str = "OSQP",
    ) -> pd.Series:
        """
        Quadratic Programming optimization: max_w   Aᵀw - ½ λ wᵀΣw - τ‖w-w₀‖₁
        s.t.    0 ≤ w ≤ max_position_pct ,  Σ w ≤ 1

        Args:
            alpha_vector: Pure alpha signals (neutralized and scaled)
            cov_matrix: Asset return covariance matrix
            current_weights: Current portfolio weights
            sector_constraints: Whether to apply sector exposure limits

        Returns:
            Optimal portfolio weights
        """
        # ---- Align indexes ----------------------------------------------------
        tickers = alpha.index
        Σ  = cov.loc[tickers, tickers].values
        A  = alpha.values
        w0 = w_prev.reindex(tickers).fillna(0.0).values
       #β  = beta.reindex(tickers).values
            
        n      = len(tickers)
        w      = cp.Variable(n)

        # Objective -------------------------------------------------------------
        risk_term = 0.5 * self.risk_aversion * cp.quad_form(w, Σ)
        tc_term   = self.transaction_cost_bps * cp.norm1(w - w0)
        objective = cp.Maximize(A @ w - risk_term - tc_term)

        constraints = [
            cp.sum(w) == 1,            # fully invested
            w >= w_bounds[0],
            w <= w_bounds[1],
            #cp.norm(w, 1) <= max_leverage
        ]

        prob = cp.Problem(objective, constraints)
        try:
            prob.solve(solver=solver, max_iter=20_000, eps_abs=1e-6)
            if prob.status not in {cp.OPTIMAL, cp.OPTIMAL_INACCURATE}:
                raise ValueError(f"QP infeasible or solver failed: {prob.status}")

            return pd.Series(w.value, index=tickers)

        except Exception as e:
            self.logger.error(f'QP Failed: {e}')
            return None


    def rebalance(
        self,
        alpha_signals: pd.Series,
        price_map: Dict[str, float],
        price_history: pd.DataFrame,
        max_long_positions: int = 50,
        lookback_window: int = 60,
    ) -> Dict[str, dict]:
        """
        Rebalance portfolio using beta-neutralised alpha and QP optimisation.

        Parameters
        ----------
        alpha_signals : pd.Series
            Index = ticker, values = alpha scores (already beta-neutralised).
        price_map : dict
            Latest trade price per ticker
        price_history : pd.DataFrame
            Wide price frame (columns = tickers) for covariance estimation.
        """
        # --- 0) Quick sanity – prune missing prices ----------------------
        prices_ser = pd.Series(price_map, dtype=float)
        tradeable  = prices_ser[prices_ser > 0].index
        alpha_vec  = alpha_signals.reindex(tradeable).fillna(0.0)

        if alpha_vec.empty:
            self.logger.info("No tradable tickers with prices - aborting rebalance.")
            return {}
                
        # 1) Universe = top‑K positive alpha ∪ current holdings ---------------
        current_pos = pd.Series(self.get_current_positions(), dtype=float)
        held        = current_pos[current_pos > 0].index

        top_alpha   = alpha_vec[alpha_vec > 0].nlargest(max_long_positions).index
        universe    = pd.Index(top_alpha).union(held)

        # 2) Final alpha vector ------------------------------------------------
        alpha_vec   = alpha_vec.reindex(universe).fillna(0.0)
    
        # 3) Covariance matrix -------------------------------------------------
        hist = price_history[price_history.columns.intersection(universe)].tail(lookback_window)
        if len(hist) < 30:
            self.logger.info("Insufficient price history for risk estimation.")
            return {}

        cov = hist.pct_change().dropna(how="any").cov()

        # 4) Previous weights --------------------------------------------------
        pv     = self.get_account_info()["portfolio_value"]
        w_prev = (current_pos.reindex(universe).fillna(0.0) * prices_ser.reindex(universe)) / pv

        # 5) Quadratic programme ----------------------------------------------
        opt_w  = self.solve_qp(alpha_vec, cov, w_prev, w_bounds = (-0.10, 0.10))
        if opt_w is None:
            self.logger.error("QP failed - rebalance skipped.")
            return {}

        # 6) Target share counts ----------------------------------------------
        reserve     = self.reserve_fraction * pv
        investable  = max(self.get_account_info()['cash'] - reserve, 0.0) + pv * (1.0 - self.reserve_fraction)
        tgt_value   = opt_w * investable
        tgt_shares  = (tgt_value / prices_ser.reindex(universe)).round(0)  # whole shares

        # 7) Trade list --------------------------------------------------------
        trade_shrs  = (tgt_shares - current_pos.reindex(universe).fillna(0.0)).astype(int)
        trade_shrs  = trade_shrs[trade_shrs.abs() >= 1]                     # ≥1 share change

        if not trade_shrs.empty:
            trades  = self.execute_trades(trade_shrs.to_dict(), price_map)
            weight_change = opt_w.sub(w_prev, fill_value=0.0)  # safe aligned diff
            for sym, d in trades.items():
                d.update({
                    "current_weight":   w_prev.get(sym, 0.0),
                    "target_weight":    opt_w.get(sym, 0.0),
                    "weight_change":    weight_change.get(sym, 0.0),
                })
            return trades
        else:
            self.logger.info("No meaningful trades to execute.")
            return {}
