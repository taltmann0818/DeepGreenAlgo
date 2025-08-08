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
        alpaca_api_secret: str = None,
        paper: bool = True,
        risk_aversion: float = 2.0,  # Increased to prevent hitting bounds
        turnover_penalty: float = 0.05,  # Increased to reduce excessive turnover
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

        # Risk model parameters
        self.volatility_lookback = 252  # 1 year
        self.correlation_lookback = 126  # 6 months
        self.half_life = 63  # 3 months for exponential weighting

        # Azure logger
        if logger is not None:
            self.logger = logger

    def get_current_positions(self) -> dict:
        positions = {}
        if not self.client:
            return positions
        try:
            for p in self.client.get_all_positions():
                positions[p.symbol] = float(p.qty)
        except Exception as e:
            self.logger.error(f"Error fetching positions: {e}")
        return positions

    def get_account_info(self) -> dict:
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
                order = self.client.submit_order(req)
                results[sym] = {'side':'sell','qty':qty,'price':price,'value':val,'order_id':order.id,'order_type':order.type}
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
                order = self.client.submit_order(req)
                results[sym] = {'side':'buy','qty':qty,'price':price,'value':val,'order_id':order.id,'order_type':order.type}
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

    def _estimate_risk_model(
            self,
            price_history: pd.DataFrame,
            *,
            mode: str = "diagonal",  # "diagonal" (robust) or "shrunk"
            ewma_halflife: int | None = None,
            winsor_pct: float = 0.005,  # clip extreme daily returns per asset
            ridge: float = 1e-6  # tiny ridge for PSD and solver stability
    ) -> pd.DataFrame:
        """
        Build a positive (semi-)definite covariance that is stable in small-sample regimes.
        Returns DAILY covariance (units match pct_change()).
        """
        # 1) Daily simple returns, clean
        prices = price_history.sort_index()
        rets = prices.pct_change().replace([np.inf, -np.inf], np.nan).dropna(how="all")

        # 2) Winsorize per asset (robust to outliers)
        if winsor_pct and 0 < winsor_pct < 0.5:
            lo = rets.quantile(winsor_pct)
            hi = rets.quantile(1 - winsor_pct)
            rets = rets.clip(lower=lo, upper=hi, axis=1)

        # 3) EWMA variances / covariances
        hl = ewma_halflife or self.half_life  # e.g., 63 trading days ~ 3 months
        if mode == "diagonal":
            # EWMA VAR per asset → diagonal Σ
            var = rets.ewm(halflife=hl, adjust=False).var().iloc[-1]
            # robust floor with median var
            med = np.nanmedian(var[var > 0].values) if np.any(var > 0) else 4e-4
            var = var.fillna(med)
            var = np.where(var <= 0, med, var)
            Sigma = np.diag(var + ridge)
            return pd.DataFrame(Sigma, index=rets.columns, columns=rets.columns)

        elif mode == "shrunk":
            # Sample cov (EWMA) then shrink to diagonal (identity-style shrink)
            # Note: pandas ewm().cov() returns a stacked index; simpler: sample cov with shrink
            cov = rets.cov().fillna(0.0)
            diag = np.diag(np.diag(cov.values))
            alpha = 0.5  # shrinkage intensity; tune 0.3–0.8
            cov_shrunk = alpha * diag + (1 - alpha) * cov.values
            cov_shrunk += ridge * np.eye(cov.shape[0])
            return pd.DataFrame(cov_shrunk, index=cov.index, columns=cov.columns)

        else:
            raise ValueError(f"Unknown risk model mode: {mode}")

    def solve_qp(
            self,
            alpha: pd.Series,
            cov: pd.DataFrame,
            w_prev: pd.Series,
            upper_cap: float = 0.20,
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
        Σ = cov.loc[tickers, tickers].values
        A = alpha.values
        w0 = w_prev.reindex(tickers).fillna(0.0).values
        n = len(tickers)
        w = cp.Variable(n)

        target_invest = 1.0 - self.reserve_fraction
        tc_coeff = self.transaction_cost_bps or 0.0005
        gamma = 0.01

        risk_term = 0.5 * self.risk_aversion * cp.quad_form(w, Σ)
        tc_term = tc_coeff * cp.norm1(w - w0)
        objective = cp.Maximize(A @ w - risk_term - tc_term - gamma * cp.sum_squares(w))

        constraints = [
            cp.sum(w) <= target_invest,
            w >= 0.0,
            w <= upper_cap,
        ]

        prob = cp.Problem(objective, constraints)
        prob.solve(solver=solver,max_iter=20_000)
        if prob.status not in {cp.OPTIMAL, cp.OPTIMAL_INACCURATE}:
            raise ValueError(f"QP solver failed with status {prob.status}")
        return pd.Series(np.asarray(w.value).ravel(), index=tickers)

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

        cov = self._estimate_risk_model(
            hist,
            mode="diagonal",  # or "shrunk" if you want light correlation
            ewma_halflife=self.half_life,
            winsor_pct=0.005,
            ridge=1e-6
        )

        # 4) Previous weights --------------------------------------------------
        pv     = self.get_account_info()["portfolio_value"]
        w_prev = (current_pos.reindex(universe).fillna(0.0) * prices_ser.reindex(universe)) / pv

        # 5) Quadratic programme ----------------------------------------------
        # Normalize alpha signals to prevent extreme values
        alpha_normalized = alpha_vec.copy()
        if alpha_vec.std() > 0:
            alpha_normalized = (alpha_vec - alpha_vec.mean()) / alpha_vec.std()

        self.logger.info(f"Alpha stats - mean: {alpha_normalized.mean():.4f}, std: {alpha_normalized.std():.4f}, min: {alpha_normalized.min():.4f}, max: {alpha_normalized.max():.4f}")
        
        opt_w  = self.solve_qp(alpha_normalized, cov, w_prev)
        if opt_w is None:
            self.logger.error("QP failed - rebalance skipped.")
            return {}
            
        self.logger.info(f"Optimal weights - mean: {opt_w.mean():.4f}, std: {opt_w.std():.4f}, min: {opt_w.min():.4f}, max: {opt_w.max():.4f}")

        # 6) Target share counts ----------------------------------------------
        investable  = pv  # Use total portfolio value for weight calculations
        tgt_value   = opt_w * investable
        tgt_shares  = (tgt_value / prices_ser.reindex(universe)).round(0)  # whole shares

        # 7) Trade list --------------------------------------------------------
        current_shares = current_pos.reindex(universe).fillna(0.0) # Get current positions in shares (not dollar values)
        trade_shrs  = (tgt_shares - current_shares).astype(int)
        filtered_trades = {}
        for sym, qty_change in trade_shrs.items():
            if abs(qty_change) < 1:
                continue
            current_qty = current_shares.get(sym, 0.0)
            if qty_change < 0:
                max_sellable = int(current_qty)
                if abs(qty_change) > max_sellable:
                    if max_sellable > 0:
                        filtered_trades[sym] = -max_sellable  # Sell what we can
                        self.logger.warning(f"Reducing sell order for {sym}: requested {qty_change}, available {max_sellable}")
                    else:
                        self.logger.warning(f"Skipping sell order for {sym}: no shares to sell")
                        continue
                else:
                    filtered_trades[sym] = qty_change
            else:
                filtered_trades[sym] = qty_change
        
        trade_shrs = pd.Series(filtered_trades)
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
