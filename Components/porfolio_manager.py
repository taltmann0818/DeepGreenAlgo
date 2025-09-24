import logging
import os
import numpy as np
import pandas as pd
import robin_stocks.robinhood as client
from pypfopt import EfficientFrontier, BlackLittermanModel, risk_models, expected_returns
from pypfopt.objective_functions import L2_reg
from pypfopt.discrete_allocation import DiscreteAllocation

def market_cap_weights(
        prices: pd.Series,  # close price per ticker (same date)
        shares_freefloat: pd.Series,  # free-float shares outstanding per ticker
        index: pd.Index  # target ticker index (e.g., Sigma.index)
) -> pd.Series:
    caps = (prices.reindex(index) * shares_freefloat.reindex(index)).astype(float)
    caps = caps.clip(lower=0).dropna()
    w = caps / caps.sum()
    return w.reindex(index).fillna(0.0).rename("w_mkt")

class PortfolioManagerAgent:
    """
    Black–Litterman + constrained MVO using PyPortfolioOpt

    Rebalances portfolio using pure alpha signals and efficient frontier optimization.

    Features:
    - Accepts pre-processed alpha vectors from alpha pipeline
    - Black-Litterman model for incorporating views
    - Position size constraints and L2 regularization
    - Discrete allocation for whole share trading
    - Enterprise-grade optimization via PyPortfolioOpt
    """
    def __init__(
        self,
        rh_username: str = None,
        rh_password: str = None,
        risk_aversion: float = 3.0,
        view_confidence: float = 0.7,
        tau: float = 0.05,
        weight_bounds: tuple = (-0.20, 0.20),
        l2_gamma: float = 0.1,
        gross_leverage: float = 1.0,
        reserve_fraction: float = 0.02,
        max_long_positions: int = 30,
        logger = None,
    ):
        # Robinhood client
        if rh_username and rh_password:
            login = client.login(username=rh_username, password=rh_password, store_session=True)
            self.client = client
        elif 'RH_USERNAME' in os.environ and 'RH_PASSWORD' in os.environ:
            login = client.login(username=os.environ['RH_USERNAME'], password=os.environ['RH_PASSWORD'], mfa_code=os.environ['RH_REFRESH_TOKEN'], store_session=True)
            self.client = client
        else:
            self.client = None

        # RH Account cash on hand
        self.capital = 0.0
        if self.client:
            acct = self.client.load_account_profile()
            self.capital = float(acct['cash'])

        # PyPortfolioOpt parameters
        self.risk_aversion = risk_aversion
        self.view_confidence = view_confidence
        self.tau = tau
        self.weight_bounds = weight_bounds
        self.l2_gamma = l2_gamma
        self.reserve_fraction = reserve_fraction
        self.gross_leverage = gross_leverage
        self.max_long_positions = max_long_positions
        self.wmax = 0.02

        # Azure logger
        if logger is not None:
            self.logger = logger

    def get_current_positions(self) -> dict:
        positions = {}
        if not self.client:
            return positions
        try:
            for p in self.client.get_open_stock_positions():
                positions[p['symbol']] = float(p['quantity'])
        except Exception as e:
            self.logger.error(f"Error fetching positions: {e}")
        return positions

    def get_account_info(self) -> dict:
        a = self.client.load_account_profile()
        p = self.client.load_portfolio_profile()
        return {'cash': float(a['cash']), 'portfolio_value': float(p['equity'])}

    def execute_trades(self, trade_sizes: dict, price_map: dict) -> dict:
        results = {}
        if not self.client:
            return {sym: {'status': 'no-client'} for sym in trade_sizes}
        pv = self.get_account_info()['portfolio_value']
        cap_val = self.wmax * pv
        self.logger.info(f"Trades: {trade_sizes}")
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
                order = self.client.order_sell_market(symbol=sym, quantity=qty, timeInForce='gfd')
                results[sym] = {'side':'sell','qty':qty,'price':price,'value':val,'order_id':order['id'],'order_type':order['type']}
            except Exception as e:
                results[sym] = {'status':'order failed', 'message':e, 'robinhood':order}
        # Then buys
        for sym, delta in trade_sizes.items():
            if delta <= 0: continue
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
                order = self.client.order_buy_market(symbol=sym, quantity=qty, timeInForce='gfd')
                results[sym] = {'side':'buy','qty':qty,'price':price,'value':val}
            except Exception as e:
                results[sym] = {'status':'order failed', 'message':e}

        return results

    def black_litterman_posterior(
            self,
            price_data: pd.DataFrame,     # historical price data for covariance estimation
            mcap_weights: pd.Series,      # market-cap weights (sum to 1)
            views_dict: dict,             # your alpha views {ticker: expected_return}
    ) -> tuple:
        """
        Returns BL posterior mean and covariance using PyPortfolioOpt.
        """
        try:
            # Create Black-Litterman model
            bl = BlackLittermanModel(
                cov_matrix=risk_models.sample_cov(price_data),
                pi=mcap_weights.reindex(price_data.columns).fillna(0.0),
                Q=views_dict,
                tau=self.tau,
                view_confidences=self.view_confidence
            )
            
            # Get posterior estimates
            mu_bl = bl.bl_returns()
            S_bl = bl.bl_cov()
            
            return mu_bl, S_bl
            
        except Exception as e:
            if hasattr(self, 'logger'):
                self.logger.error(f"Black-Litterman model failed: {e}")
            # Fallback to simple expected returns
            mu_simple = pd.Series(views_dict).reindex(price_data.columns).fillna(0.0)
            S_simple = risk_models.sample_cov(price_data)
            return mu_simple, S_simple

    def optimize_portfolio(
            self,
            mu: pd.Series,                      # expected returns
            S: pd.DataFrame,                    # covariance matrix
            target_return: float = None,        # target return for efficient frontier
    ) -> pd.Series:
        """
        Optimize portfolio using PyPortfolioOpt EfficientFrontier.
        """
        try:
            # Create efficient frontier
            ef = EfficientFrontier(mu, S, weight_bounds=self.weight_bounds)
            
            # Add L2 regularization to reduce turnover
            ef.add_objective(L2_reg, gamma=self.l2_gamma)
            
            # Optimize based on risk aversion or target return
            if target_return is not None:
                weights = ef.efficient_return(target_return)
            else:
                # Use risk aversion parameter - higher values = more conservative
                weights = ef.max_sharpe()
            
            # Clean weights (remove tiny positions)
            weights = ef.clean_weights(cutoff=0.001)
            
            return pd.Series(weights)
            
        except Exception as e:
            if hasattr(self, 'logger'):
                self.logger.error(f"Portfolio optimization failed: {e}")
            return None

    def rebalance(
        self,
        alpha: pd.Series,
        sigma: dict[str, float],
        shares: dict[str, float],
        beta: dict[str, float],
        price_map: dict[str, float],
        price_history: pd.DataFrame = None,  # historical price data for covariance
        max_long_positions: int = 50,
    ) -> dict[str, dict]:
        """
        Rebalance portfolio using PyPortfolioOpt with efficient frontier optimization.

        Parameters
        ----------
        :param alpha: pd.Series mapping ticker -> alpha signal from pipeline
        :param sigma: dict[str, float] mapping ticker -> volatility estimate
        :param shares: dict[str, float] mapping ticker -> shares outstanding
        :param beta: dict[str, float] mapping ticker -> market beta (unused in current implementation)
        :param price_map: dict[str, float] mapping ticker -> current price
        :param price_history: pd.DataFrame with historical prices for covariance (optional)
        :param max_long_positions: int max number of long positions

        :return: Dict mapping ticker -> trade order details
        """
        # --- 0) Quick sanity – prune missing prices ----------------------
        prices_ser = pd.Series(price_map, dtype=float)
        tradeable  = prices_ser[prices_ser > 0].index
        alpha_vec  = alpha.reindex(tradeable).fillna(0.0)

        if alpha_vec.empty:
            self.logger.info("No tradable tickers with prices - aborting rebalance.")
            return {}
                
        # 1) Universe = top‑K positive alpha ∪ current holdings ---------------
        current_pos = pd.Series(self.get_current_positions(), dtype=float)
        held        = current_pos[current_pos > 0].index
        self.logger.info(f"Number of Current positions: {len(current_pos)}")

        top_alpha   = alpha_vec[alpha_vec > 0].nlargest(max_long_positions).index
        if len(held) == 0:
            universe = pd.Index(top_alpha)
        else:
            universe = pd.Index(top_alpha).union(held)

        # 2) Final alpha vector ------------------------------------------------
        alpha_vec   = alpha_vec.reindex(universe).fillna(0.0)
        self.logger.info(f"Alpha stats - mean: {alpha_vec.mean():.4f}, std: {alpha_vec.std():.4f}, min: {alpha_vec.min():.4f}, max: {alpha_vec.max():.4f}")
    
        # 3) Sigma diagonal matrix -------------------------------------------------
        sigma_ser   = pd.Series(sigma, dtype=float).reindex(universe).dropna()
        Sigma       = pd.DataFrame(np.diag(np.square(sigma_ser.to_numpy())), index=sigma_ser.index, columns=sigma_ser.index)
        alpha_vec   = alpha_vec.reindex(Sigma.index).fillna(0.0) # Keep alpha aligned to Sigma’s index

        # 4) Previous weights --------------------------------------------------
        pv          = self.get_account_info()["portfolio_value"]
        w_prev      = (current_pos.reindex(universe).fillna(0.0) * prices_ser.reindex(universe)) / pv

        # 5) Create market cap weights for Black-Litterman prior
        mcap_weights = market_cap_weights(pd.Series(price_map), pd.Series(shares), alpha_vec.index)
        
        # 6) Use simple covariance from volatility estimates (fallback approach)
        # For full Black-Litterman, historical price data would be needed
        views_dict = alpha_vec.to_dict()
        mu = alpha_vec  # Use alpha directly as expected returns
        S = pd.DataFrame(np.diag(sigma_ser.values ** 2), 
                        index=sigma_ser.index, columns=sigma_ser.index)

        # 7) Portfolio optimization using PyPortfolioOpt
        opt_weights = self.optimize_portfolio(mu, S)
        if opt_weights is None:
            self.logger.error("Portfolio optimization failed - aborting rebalance.")
            return {}
        
        self.logger.info(f"Optimal weights - mean: {opt_weights.mean():.4f}, std: {opt_weights.std():.4f}")

        # 8) Convert to discrete allocation
        available_cash = pv * (1.0 - self.reserve_fraction)
        
        # Use PyPortfolioOpt's discrete allocation
        da = DiscreteAllocation(opt_weights.to_dict(), prices_ser.reindex(universe), total_portfolio_value=available_cash)
        allocation, leftover = da.greedy_portfolio()
        
        # 9) Calculate trades needed
        current_shares = current_pos.reindex(universe).fillna(0.0)
        target_shares = pd.Series(allocation).reindex(universe).fillna(0.0)
        trade_shares = target_shares - current_shares
        
        # Filter meaningful trades
        meaningful_trades = trade_shares[abs(trade_shares) >= 0.01].to_dict()
        meaningful_trades = {k: round(v, 8) for k, v in meaningful_trades.items()}

        if not meaningful_trades:
            self.logger.info("No meaningful trades to execute.")
            return {}

        # 10) Execute trades
        trades = self.execute_trades(meaningful_trades, price_map)
        
        # Add weight information to trade results
        current_weights = (current_shares * prices_ser.reindex(universe)) / pv
        target_weights = (target_shares * prices_ser.reindex(universe)) / pv
        
        for sym, trade_info in trades.items():
            trade_info.update({
                "current_weight": current_weights.get(sym, 0.0),
                "target_weight": target_weights.get(sym, 0.0),
                "weight_change": target_weights.get(sym, 0.0) - current_weights.get(sym, 0.0),
                "leftover_cash": leftover
            })
        
        return trades
