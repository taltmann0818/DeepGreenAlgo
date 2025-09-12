import logging
import os
import numpy as np
import pandas as pd
import cvxpy as cp
import robin_stocks.robinhood as client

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
    Black–Litterman + constrained MVO with costs

    Rebalances portfolio using pure alpha signals and QP optimization.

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
        rh_username: str = None,
        rh_password: str = None,

        risk_aversion: float = 3.0,
        view_confidence: float = 0.7,
        tau = 0.05,
        wmin: float = -0.20,
        wmax: float = 0.20,
        gamma_risk: float = 5.0,
        eta_l1: float = 1e-3,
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

        # QP Optimization parameters
        self.risk_aversion = risk_aversion  # λ in objective function
        self.view_confidence = view_confidence
        self.tau = tau
        self.wmin = wmin
        self.wmax = wmax
        self.gamma_risk = gamma_risk
        self.eta_l1 = eta_l1
        self.reserve_fraction = reserve_fraction
        self.gross_leverage = gross_leverage
        self.max_long_positions = max_long_positions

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
                results[sym] = {'status':'order failed', 'message':e}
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
            Sigma: pd.DataFrame,      # diagonal covariance Σ = diag(σ^2)
            mcap_weights: pd.Series,  # market-cap weights (sum to 1)
            views_Q: pd.Series,       # your alpha views for a subset or all tickers (beta-neutralized)
    ) -> pd.Series:
        """
        Returns BL posterior mean μ_BL indexed by tickers in Sigma/market.
        """
        # Align indices
        tickers = Sigma.index
        w_mkt = mcap_weights.reindex(tickers).fillna(0.0).values
        Sigma_v = Sigma.values

        # Reverse-optimise equilibrium π = δ Σ w_mkt
        pi = self.risk_aversion * (Sigma_v @ w_mkt)  # shape (n,)

        # Build views: if views cover subset, use P selecting those rows
        q = views_Q.reindex(tickers).dropna()
        P = np.zeros((len(q), len(tickers)))
        row_map = {t: i for i, t in enumerate(tickers)}
        for r, t in enumerate(q.index):
            P[r, row_map[t]] = 1.0
        Q = q.values.reshape(-1, 1)

        # Omega from confidence: diag( (P Σ Pᵀ) * (1 - c)/c )
        PSigmaPT = P @ Sigma_v @ P.T
        if np.isscalar(self.view_confidence):
            c = float(self.view_confidence)
            conf_vec = np.full((len(q),), c)
        else:
            conf_vec = self.view_confidence.reindex(q.index).astype(float).values
        # avoid div-by-zero and negative/zero conf
        conf_vec = np.clip(conf_vec, 1e-6, 0.999999)
        scale = (1.0 - conf_vec) / conf_vec
        Omega = np.diag(np.maximum(np.diag(PSigmaPT) * scale, 1e-12))

        # Posterior: μ = [(τΣ)^{-1} + PᵀΩ^{-1}P]^{-1} [ (τΣ)^{-1}π + PᵀΩ^{-1}Q ]
        A = np.linalg.inv(self.tau * Sigma_v)
        mid = A + P.T @ np.linalg.inv(Omega) @ P
        rhs = A @ pi.reshape(-1, 1) + P.T @ np.linalg.inv(Omega) @ Q
        mu_bl = np.linalg.solve(mid, rhs).flatten()

        return pd.Series(mu_bl, index=tickers, name="mu_bl")

    def solve_qp(
            self,
            mu: pd.Series,                      # posterior mean returns (μ_BL)
            Sigma: pd.DataFrame,                # diagonal covariance Σ = diag(σ^2)
            w_prev: pd.Series,                  # current weights
            beta: pd.Series = None,             # market beta exposures per asset (optional)
            beta_tol: float = 0.0,              # 0.0 => strict neutrality; or small tolerance like 1e-4
            psi_diag: pd.Series = None,         # per-asset trade cost curvature (diag)
            kappa_trade: float = 0.0,           # optional quadratic trade penalty coeff
            turnover_cap: float | None = None,  # optional hard cap on ∑|Δw|
            net_exp_tgt: float | None = None,   # enforce sum(w) to a target (e.g., 1 - reserve parameter)
    ):
        """
        Solves: max_w  μᵀw - ½ λ wᵀΣw - η‖w - w_prev‖₁ - κ (w - w_prev)ᵀΨ(w - w_prev)
        s.t.    ∑|w| ≤ L,  w_min ≤ w_i ≤ w_max,  (βᵀw = 0 or |βᵀw| ≤ beta_tol), ∑w = 1 - reserve
        """
        # Align
        idx = Sigma.index
        mu = mu.reindex(idx).fillna(0.0)
        w0 = w_prev.reindex(idx).fillna(0.0)
        S = Sigma.loc[idx, idx].values
        S = S + 1e-8 * np.eye(S.shape[0]) # jitter for PSD safety

        n = len(idx)
        w = cp.Variable(n)
        dw = w - w0.values

        obj = mu.values @ w - 0.5 * self.gamma_risk * cp.quad_form(w, S)
        if self.eta_l1 and self.eta_l1 > 0:
            obj -= self.eta_l1 * cp.norm1(dw)
        if kappa_trade and kappa_trade > 0:
            if psi_diag is None:
                Psi = np.eye(n)
            else:
                Psi = np.diag(psi_diag.reindex(idx).fillna(0.0).values)
            obj -= kappa_trade * cp.quad_form(dw, Psi)

        cons = []
        # Box
        cons += [w >= self.wmin, w <= self.wmax]
        # Gross leverage
        cons += [cp.norm1(w) <= self.gross_leverage]
        # (Optional) beta neutrality hard/soft
        if beta is not None:
            b = beta.reindex(idx).fillna(0.0).values
            if beta_tol == 0.0:
                cons += [b @ w == 0]
            else:
                cons += [cp.abs(b @ w) <= beta_tol]
        # Optional turnover cap
        if turnover_cap is not None:
            cons += [cp.norm1(dw) <= turnover_cap]
        # Optional enforce net exposure/budget to avoid double-reserving cash
        if net_exp_tgt is not None:
            cons += [cp.sum(w) == float(net_exp_tgt)]

        prob = cp.Problem(cp.Maximize(obj), cons)
        try:
            prob.solve(solver=cp.OSQP, eps_abs=1e-8, eps_rel=1e-8, max_iter=100000, warm_start=True)
        except cp.SolverError:
            prob.solve(solver=cp.SCS, verbose=False, max_iters=25000)
            if hasattr(self, 'logger'):
                self.logger.warning("Warning: falling back to SCS solver")

        # Check if optimization was successful
        if prob.status not in ['optimal', 'optimal_inaccurate']:
            if hasattr(self, 'logger'):
                self.logger.error(f"Optimization failed with status: {prob.status}")
            return None

        # Validate the solution
        if w.value is None:
            if hasattr(self, 'logger'):
                self.logger.error("Optimization returned None value")
            return None

        # Get the solution and ensure it's the right shape
        solution = np.asarray(w.value).flatten()

        # Verify the solution has the correct length
        if len(solution) != len(idx):
            if hasattr(self, 'logger'):
                self.logger.error(f"Solution length mismatch: got {len(solution)}, expected {len(idx)}")
            return None

        return pd.Series(solution, index=idx, name="w_opt")

    def rebalance(
        self,
        alpha: pd.Series,
        sigma: dict[str, float],
        shares: dict[str, float],
        beta: dict[str, float],
        price_map: dict[str, float],
        max_long_positions: int = 50,
    ) -> dict[str, dict]:
        """
        Rebalance portfolio using beta-neutralised alpha and QP optimisation.

        Parameters
        ----------
        :param alpha: dict[str, float] mapping ticker -> α = (I - 𝐴*𝐴^+)*diag(σ)*μ where 𝐴+ is the Moore-Penrose (pseudo-inverse) neutralizing parameter given the 𝐴_β factors matrix
        :param beta: dict[str, float] mapping ticker -> β = cov(r_i, r_S&P) / var(r_S&P) (from alpha pipeline)
        :param sigma: dict[str, float] mapping ticker -> σ = (q^max - q^min) / ((2 * ||0.98||) / √t), where t = pred horizon and q = TFT quantiles
        :param price_map: dict[str, float] mapping ticker -> current price
        :param shares: dict[str, float] mapping ticker -> free floating common class shares
        :param max_long_positions: int capping the number of alpha values in the top-k alpha signal vector.

        :return: Dict mapping ticker -> trade order details (e.g. qty, price, value, order_id, order_type)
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

        # 5) Black litterman posterior -----------------------------------------
        mcap_w      = market_cap_weights(pd.Series(price_map), pd.Series(shares), index=alpha_vec.index)
        mu_bl       = self.black_litterman_posterior(Sigma, mcap_w, alpha_vec)

        # 6) Quadratic programme ----------------------------------------------
        net_target = 1.0 - self.reserve_fraction
        universe_idx = pd.Series(mu_bl).index
        if w_prev is None or (isinstance(w_prev, pd.Series) and w_prev.empty):
            w_prev = pd.Series(0.0, index=universe_idx, name="w_prev")
        else:
            w_prev = pd.Series(w_prev).reindex(universe_idx).fillna(0.0)

        opt_w       = self.solve_qp(mu_bl, Sigma, w_prev, pd.Series(beta), net_exp_tgt=net_target)
        if opt_w is None:
            self.logger.error("QP failed - rebalance skipped.")
            return {}
        self.logger.info(f"Optimal weights - mean: {opt_w.mean():.4f}, std: {opt_w.std():.4f}, min: {opt_w.min():.4f}, max: {opt_w.max():.4f}")

        # 7) Target share counts ----------------------------------------------
        tgt_value   = opt_w * pv
        px_series = prices_ser.reindex(universe).replace([np.inf, -np.inf], np.nan).dropna()
        tgt_shares  = (tgt_value / px_series).round(0)  # whole shares

        # 8) Trade list --------------------------------------------------------
        curr_shrs   = current_pos.reindex(universe).fillna(0.0) # Get current positions in shares (not dollar values)
        trade_shrs  = (tgt_shares - curr_shrs).replace([np.inf, -np.inf], np.nan).fillna(0.0)
        filtered    = {}
        for sym, qty_change in trade_shrs.items():
            if abs(qty_change) < 1:
                continue
            current_qty = curr_shrs.get(sym, 0.0)
            if qty_change < 0:
                max_sellable = int(current_qty)
                if abs(qty_change) > max_sellable:
                    if max_sellable > 0:
                        filtered[sym] = -max_sellable  # Sell what we can
                        self.logger.warning(f"Reducing sell order for {sym}: requested {qty_change}, available {max_sellable}")
                    else:
                        self.logger.warning(f"Skipping sell order for {sym}: no shares to sell")
                        continue
                else:
                    filtered[sym] = qty_change
            else:
                filtered[sym] = qty_change
        
        trade_shrs  = pd.Series(filtered)
        if not trade_shrs.empty:
            trades = self.execute_trades(trade_shrs.to_dict(), price_map)
            weight_change = opt_w.sub(w_prev, fill_value=0.0)  # safe aligned diff
            for sym, d in trades.items():
                d.update({
                    "current_weight":   w_prev.get(sym, 0.0),
                    "target_weight":    opt_w.get(sym, 0.0),
                    "weight_change":    weight_change.get(sym, 0.0),
                })
            return trades
        else:
            self.logger.warning("No meaningful trades to execute.")
            return {}
