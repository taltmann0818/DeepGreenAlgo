//! Beta neutralization, idiosyncratic risk scaling, Black-Litterman posterior,
//! and constrained Mean-Variance Portfolio Optimization matching `Components/alpha_pipeline.py`
//! and `Components/porfolio_manager.py`.

use crate::engine::R;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VOL_EPS: f64 = 1e-4;
pub const OUTLIER_CLIP: f64 = 10.0;
pub const TRADING_DAYS: f64 = 252.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetAlphaInput {
    pub ticker: String,
    pub close: f64,
    pub pred_log_return_h: f64,
    pub sigma_pred_h: f64,
    /// Historical daily simple/log returns aligned with `AlphaPortfolioInput::market_returns`, oldest first.
    pub daily_returns: Vec<f64>,
    pub sector: String,
    pub market_cap: Option<f64>,
    pub shares_outstanding: Option<f64>,
    pub adv20_dollars: Option<f64>,
    pub held_shares: f64,
    pub model_scores: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlphaPortfolioInput {
    pub as_of: i64,
    pub market_returns: Vec<f64>,
    pub assets: Vec<AssetAlphaInput>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlphaConfig {
    pub horizon: usize,
    pub ewma_halflife: f64,
    pub ewma_min_periods: usize,
    pub noise_floor_var: f64,
    pub ridge: f64,
    pub risk_aversion: f64,
    pub view_confidence: f64,
    pub tau: f64,
    pub l2_gamma: f64,
    pub gross_leverage: f64,
    pub reserve_fraction: f64,
    pub max_positions: usize,
    pub weight_bounds: (f64, f64),
    pub beta_neutral: bool,
    pub use_black_litterman: bool,
    pub portfolio_value: f64,
    pub clean_cutoff: f64,
}

impl Default for AlphaConfig {
    fn default() -> Self {
        Self {
            horizon: 3,
            ewma_halflife: 10.0,
            ewma_min_periods: 5,
            noise_floor_var: 1e-4,
            ridge: 1e-3,
            risk_aversion: 3.0,
            view_confidence: 0.7,
            tau: 0.05,
            l2_gamma: 0.1,
            gross_leverage: 1.0,
            reserve_fraction: 0.02,
            max_positions: 30,
            weight_bounds: (-0.20, 0.20),
            beta_neutral: true,
            use_black_litterman: true,
            portfolio_value: 100_000.0,
            clean_cutoff: 0.001,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetAlphaResult {
    pub ticker: String,
    pub sector: String,
    pub close: f64,
    pub r_hat_h: f64,
    pub sigma_pred_h: f64,
    pub ir: f64,
    pub ir_norm: f64,
    pub mkt_beta: f64,
    pub smb_exposure: f64,
    pub alpha_pure: f64,
    pub sigma_idio_daily: f64,
    pub alpha_daily: f64,
    pub bl_posterior_mu: f64,
    pub opt_weight: f64,
    pub target_dollars: f64,
    pub target_shares: f64,
    pub option_signal: f64,
    pub model_scores: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortfolioMetrics {
    pub net_exposure: f64,
    pub gross_exposure: f64,
    pub net_beta: f64,
    pub net_smb: f64,
    pub alpha_beta_corr: f64,
    pub expected_annual_return: f64,
    pub annual_volatility: f64,
    pub expected_sharpe: f64,
    pub factor_columns: Vec<String>,
    pub covariance_method: String,
    pub active_positions: usize,
    pub leftover_cash: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlphaRunOutput {
    pub as_of: i64,
    pub config: AlphaConfig,
    pub assets: Vec<AssetAlphaResult>,
    pub portfolio: PortfolioMetrics,
}

fn mean_slice(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    xs.iter().sum::<f64>() / xs.len() as f64
}

fn std_ddof0(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let m = mean_slice(xs);
    let var = xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / xs.len() as f64;
    var.sqrt()
}

pub fn zscore_ddof0(xs: &[f64]) -> Vec<f64> {
    if xs.len() <= 1 {
        return vec![0.0; xs.len()];
    }
    let m = mean_slice(xs);
    let s = std_ddof0(xs);
    if s <= 1e-12 || !s.is_finite() {
        return vec![0.0; xs.len()];
    }
    xs.iter().map(|&x| (x - m) / s).collect()
}

/// Rank-normalize finite scores into `[-1.0, 1.0]` with tie averaging.
pub fn rank_map_signed(vals: &[f64]) -> Vec<f64> {
    let n = vals.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        let v = vals[0];
        return vec![if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 }];
    }
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| vals[a].total_cmp(&vals[b]));
    let mut out = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i + 1;
        while j < n && (vals[idx[j]] - vals[idx[i]]).abs() <= 1e-12 {
            j += 1;
        }
        let avg_rank = 0.5 * ((i + j - 1) as f64);
        let mapped = 2.0 * (avg_rank / (n - 1) as f64) - 1.0;
        for &pos in &idx[i..j] {
            out[pos] = mapped;
        }
        i = j;
    }
    out
}

/// Robust market beta = cov(r_i, r_mkt, ddof=1) / var(r_mkt, ddof=1) using aligned tail returns.
pub fn compute_market_beta(asset_rets: &[f64], market_rets: &[f64]) -> f64 {
    let len = asset_rets.len().min(market_rets.len());
    if len < 5 {
        return 1.0;
    }
    let a = &asset_rets[asset_rets.len() - len..];
    let m = &market_rets[market_rets.len() - len..];
    let mut pairs = Vec::with_capacity(len);
    for (&ai, &mi) in a.iter().zip(m.iter()) {
        if ai.is_finite() && mi.is_finite() {
            pairs.push((ai, mi));
        }
    }
    if pairs.len() < 5 {
        return 1.0;
    }
    let n = pairs.len() as f64;
    let ma = pairs.iter().map(|x| x.0).sum::<f64>() / n;
    let mm = pairs.iter().map(|x| x.1).sum::<f64>() / n;
    let mut cov = 0.0;
    let mut var_m = 0.0;
    for (ai, mi) in pairs {
        cov += (ai - ma) * (mi - mm);
        var_m += (mi - mm) * (mi - mm);
    }
    if var_m <= 1e-14 {
        return 1.0;
    }
    let beta = cov / var_m;
    if beta.is_finite() {
        beta.clamp(-5.0, 5.0)
    } else {
        1.0
    }
}

/// Symmetric Jacobi eigendecomposition of an n x n real symmetric matrix A -> (eigenvalues, V columns).
fn jacobi_sym_eigen(a_in: &[f64], n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut a = a_in.to_vec();
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    if n <= 1 {
        return (if n == 1 { vec![a[0]] } else { vec![] }, v);
    }
    for _sweep in 0..64 {
        let mut max_off = 0.0_f64;
        let mut p = 0;
        let mut q = 1;
        for i in 0..n {
            for j in (i + 1)..n {
                let val = a[i * n + j].abs();
                if val > max_off {
                    max_off = val;
                    p = i;
                    q = j;
                }
            }
        }
        if max_off <= 1e-13 {
            break;
        }
        let app = a[p * n + p];
        let aqq = a[q * n + q];
        let apq = a[p * n + q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;

        a[p * n + p] = app - t * apq;
        a[q * n + q] = aqq + t * apq;
        a[p * n + q] = 0.0;
        a[q * n + p] = 0.0;

        for k in 0..n {
            if k != p && k != q {
                let akp = a[k * n + p];
                let akq = a[k * n + q];
                let new_kp = c * akp - s * akq;
                let new_kq = s * akp + c * akq;
                a[k * n + p] = new_kp;
                a[p * n + k] = new_kp;
                a[k * n + q] = new_kq;
                a[q * n + k] = new_kq;
            }
        }
        for k in 0..n {
            let vkp = v[k * n + p];
            let vkq = v[k * n + q];
            v[k * n + p] = c * vkp - s * vkq;
            v[k * n + q] = s * vkp + c * vkq;
        }
    }
    let eig = (0..n).map(|i| a[i * n + i]).collect();
    (eig, v)
}

/// Invert symmetric positive semidefinite matrix using eigendecomposition with Moore-Penrose threshold / ridge.
fn sym_pinv_ridge(a: &[f64], n: usize, ridge: f64, rcond: f64) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let mut shifted = a.to_vec();
    if ridge > 0.0 {
        for i in 0..n {
            shifted[i * n + i] += ridge;
        }
    }
    let (eig, v) = jacobi_sym_eigen(&shifted, n);
    let max_eig = eig.iter().copied().fold(0.0_f64, f64::max);
    let cutoff = (max_eig * rcond).max(1e-12);
    let mut inv = vec![0.0; n * n];
    for r in 0..n {
        if eig[r] <= cutoff {
            continue;
        }
        let inv_l = 1.0 / eig[r];
        for i in 0..n {
            let vir = v[i * n + r] * inv_l;
            for j in 0..n {
                inv[i * n + j] += vir * v[j * n + r];
            }
        }
    }
    inv
}

/// Residualize y ~ X via (X'X + ridge*I)^+ X'y (matching `AlphaVectorPipeline._wls_residuals` with exact pseudoinverse).
fn ols_pinv_residuals(x_rows: &[Vec<f64>], y: &[f64], ridge: f64) -> R<Vec<f64>> {
    let n = y.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    if x_rows.len() != n {
        return Err("Mismatched rows in factor regression".into());
    }
    let k = x_rows[0].len();
    if k == 0 {
        return Ok(y.to_vec());
    }
    let mut xtx = vec![0.0; k * k];
    let mut xty = vec![0.0; k];
    for i in 0..n {
        let row = &x_rows[i];
        let yi = y[i];
        for a in 0..k {
            xty[a] += row[a] * yi;
            for b in 0..k {
                xtx[a * k + b] += row[a] * row[b];
            }
        }
    }
    let pinv = sym_pinv_ridge(&xtx, k, ridge, 1e-10);
    let mut beta = vec![0.0; k];
    for a in 0..k {
        for b in 0..k {
            beta[a] += pinv[a * k + b] * xty[b];
        }
    }
    let mut res = Vec::with_capacity(n);
    for i in 0..n {
        let y_hat: f64 = x_rows[i].iter().zip(beta.iter()).map(|(x, b)| x * b).sum();
        res.push(y[i] - y_hat);
    }
    Ok(res)
}

fn corr(x: &[f64], y: &[f64]) -> f64 {
    if x.len() != y.len() || x.len() < 2 {
        return 0.0;
    }
    let mx = mean_slice(x);
    let my = mean_slice(y);
    let mut num = 0.0;
    let mut vx = 0.0;
    let mut vy = 0.0;
    for (&xi, &yi) in x.iter().zip(y.iter()) {
        let dx = xi - mx;
        let dy = yi - my;
        num += dx * dy;
        vx += dx * dx;
        vy += dy * dy;
    }
    let denom = (vx * vy).sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        num / denom
    }
}

/// Build the causal factor exposure matrix (intercept + MktBeta + SMB + non-degenerate sectors)
/// preserving at least 2 residual degrees of freedom even for small watchlists.
fn build_factor_matrix(
    betas: &[f64],
    smbs: &[f64],
    sectors: &[String],
) -> (Vec<Vec<f64>>, Vec<String>, Vec<Vec<f64>>, Vec<String>) {
    let n = betas.len();
    let mut factor_names = Vec::new();
    // Always construct columns for alpha_pure regression (with intercept) AND no-intercept exposures for idio vol.
    let has_beta_var = n >= 3 && std_ddof0(betas) > 1e-8;
    let has_smb_var = n >= 4 && std_ddof0(smbs) > 1e-8;

    // Count sector frequency; leave out largest sector as reference category so intercept isn't collinear.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for s in sectors {
        if !s.is_empty() && s != "Unknown" {
            *counts.entry(s.clone()).or_insert(0) += 1;
        }
    }
    let mut sector_candidates: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(_, c)| *c >= 2)
        .collect();
    sector_candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let base_cols = 1 + usize::from(has_beta_var) + usize::from(has_smb_var);
    let max_sectors = n.saturating_sub(base_cols + 2).min(sector_candidates.len().saturating_sub(1));
    let active_sectors: Vec<String> = sector_candidates
        .into_iter()
        .skip(1) // Drop largest sector (reference category covered by intercept)
        .take(max_sectors)
        .map(|(s, _)| s)
        .collect();

    factor_names.push("Intercept".to_string());
    if has_beta_var {
        factor_names.push("MktBeta".to_string());
    }
    if has_smb_var {
        factor_names.push("SMB".to_string());
    }
    for s in &active_sectors {
        factor_names.push(format!("sector_{s}"));
    }

    let no_int_names: Vec<String> = factor_names.iter().skip(1).cloned().collect();
    let mut with_int = Vec::with_capacity(n);
    let mut no_int = Vec::with_capacity(n);

    for i in 0..n {
        let mut row = Vec::with_capacity(factor_names.len());
        row.push(1.0);
        if has_beta_var {
            row.push(betas[i]);
        }
        if has_smb_var {
            row.push(smbs[i]);
        }
        for s in &active_sectors {
            row.push(if &sectors[i] == s { 1.0 } else { 0.0 });
        }
        no_int.push(row[1..].to_vec());
        with_int.push(row);
    }
    (with_int, factor_names, no_int, no_int_names)
}

/// Compute EWMA idiosyncratic daily volatility matching `AlphaVectorPipeline.sigma_idio_daily_from_factors`.
fn compute_sigma_idio_daily(
    input: &AlphaPortfolioInput,
    no_int_exposures: &[Vec<f64>],
    cfg: &AlphaConfig,
) -> Vec<f64> {
    let n = input.assets.len();
    let fallback: Vec<f64> = input
        .assets
        .iter()
        .map(|a| {
            let daily_from_pred = (a.sigma_pred_h / (cfg.horizon.max(1) as f64).sqrt()).max(VOL_EPS);
            daily_from_pred.max(cfg.noise_floor_var.sqrt())
        })
        .collect();

    let min_hist = input
        .assets
        .iter()
        .map(|a| a.daily_returns.len())
        .min()
        .unwrap_or(0);
    if min_hist < cfg.ewma_min_periods || n < 3 {
        return fallback;
    }

    let k = no_int_exposures.first().map_or(0, |r| r.len());
    // Pandas ewm(halflife=h) -> alpha = 1 - exp(-ln(2)/halflife)
    let alpha_ewm = 1.0 - (-std::f64::consts::LN_2 / cfg.ewma_halflife.max(1.0)).exp();
    let mut ewm_num = vec![0.0; n];
    let mut ewm_den = vec![0.0; n];
    let mut obs_count = vec![0usize; n];

    let steps = min_hist.min(252);
    for step in 0..steps {
        let mut y_t = Vec::with_capacity(n);
        let mut x_t = Vec::with_capacity(n);
        let mut valid_idx = Vec::with_capacity(n);
        for (i, a) in input.assets.iter().enumerate() {
            let offset = a.daily_returns.len() - steps + step;
            let r = a.daily_returns[offset];
            if r.is_finite() {
                y_t.push(r);
                x_t.push(no_int_exposures[i].clone());
                valid_idx.push(i);
            }
        }
        let residuals = if k > 0 && valid_idx.len() >= k + 1 {
            ols_pinv_residuals(&x_t, &y_t, cfg.ridge).unwrap_or(y_t)
        } else {
            // Subtract cross-sectional market mean if too few factor degrees of freedom
            let m = mean_slice(&y_t);
            y_t.iter().map(|v| v - m).collect()
        };
        for (&i, &e) in valid_idx.iter().zip(residuals.iter()) {
            let e2 = e * e;
            ewm_num[i] = alpha_ewm * e2 + (1.0 - alpha_ewm) * ewm_num[i];
            ewm_den[i] = alpha_ewm * 1.0 + (1.0 - alpha_ewm) * ewm_den[i];
            obs_count[i] += 1;
        }
    }

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        if obs_count[i] >= cfg.ewma_min_periods && ewm_den[i] > 0.0 {
            let var_idio = (ewm_num[i] / ewm_den[i]).max(cfg.noise_floor_var);
            out.push(var_idio.sqrt());
        } else {
            out.push(fallback[i]);
        }
    }
    out
}

/// Build sample daily covariance (with gentle shrinkage toward diagonal for conditioning) or diagonal fallback.
fn build_daily_covariance(
    assets: &[AssetAlphaInput],
    sigma_daily: &[f64],
) -> (Vec<f64>, &'static str) {
    let n = assets.len();
    let min_hist = assets.iter().map(|a| a.daily_returns.len()).min().unwrap_or(0);
    if min_hist < 15 || n == 0 {
        let mut s = vec![0.0; n * n];
        for i in 0..n {
            s[i * n + i] = sigma_daily[i] * sigma_daily[i];
        }
        return (s, "diagonal");
    }

    let t = min_hist.min(252);
    let mut means = vec![0.0; n];
    for i in 0..n {
        let slice = &assets[i].daily_returns[assets[i].daily_returns.len() - t..];
        means[i] = mean_slice(slice);
    }

    let mut s = vec![0.0; n * n];
    let denom = (t - 1) as f64;
    for i in 0..n {
        let si = &assets[i].daily_returns[assets[i].daily_returns.len() - t..];
        for j in i..n {
            let sj = &assets[j].daily_returns[assets[j].daily_returns.len() - t..];
            let mut cov = 0.0;
            for k in 0..t {
                cov += (si[k] - means[i]) * (sj[k] - means[j]);
            }
            cov /= denom;
            s[i * n + j] = cov;
            s[j * n + i] = cov;
        }
    }

    // Regularize slightly toward diagonal (shrink=0.15) to guarantee PD even when N ~ T
    let shrink = if t < n * 2 { 0.30 } else { 0.10 };
    for i in 0..n {
        let diag_floor = (sigma_daily[i] * sigma_daily[i]).max(1e-8);
        let d_i = s[i * n + i].max(diag_floor);
        for j in 0..n {
            if i == j {
                s[i * n + j] = (1.0 - shrink) * d_i + shrink * d_i;
            } else {
                s[i * n + j] *= 1.0 - shrink;
            }
        }
    }
    (s, "sample_shrunk")
}

/// Compute Black-Litterman posterior mean & covariance (matching `black_litterman_posterior` with Idzorek confidence).
fn black_litterman(
    mu_views_daily: &[f64],
    s_daily: &[f64],
    assets: &[AssetAlphaInput],
    cfg: &AlphaConfig,
) -> (Vec<f64>, Vec<f64>) {
    let n = assets.len();
    if n == 0 || !cfg.use_black_litterman {
        return (mu_views_daily.to_vec(), s_daily.to_vec());
    }

    // Market cap prior weights (uniform if mkt cap missing)
    let mut caps = Vec::with_capacity(n);
    for a in assets {
        let cap = a
            .market_cap
            .filter(|c| c.is_finite() && *c > 0.0)
            .or_else(|| a.shares_outstanding.map(|sh| sh * a.close).filter(|c| c.is_finite() && *c > 0.0))
            .unwrap_or(1.0);
        caps.push(cap);
    }
    let cap_sum: f64 = caps.iter().sum();
    let w_mkt: Vec<f64> = if cap_sum > 0.0 {
        caps.iter().map(|c| c / cap_sum).collect()
    } else {
        vec![1.0 / n as f64; n]
    };

    // Implied prior daily return pi = risk_aversion * S * w_mkt
    let mut pi = vec![0.0; n];
    for i in 0..n {
        let mut row_dot = 0.0;
        for j in 0..n {
            row_dot += s_daily[i * n + j] * w_mkt[j];
        }
        pi[i] = cfg.risk_aversion * row_dot;
    }

    // Idzorek view precision Omega^{-1}: confidence c in (0, 1) -> tau * S_ii * (1 - c) / c
    let c = cfg.view_confidence.clamp(0.05, 0.99);
    let scale_omega = (1.0 - c) / c;
    let tau = cfg.tau.max(1e-4);

    // Build (tau * S)^{-1}
    let tau_s: Vec<f64> = s_daily.iter().map(|v| v * tau).collect();
    let inv_tau_s = sym_pinv_ridge(&tau_s, n, 1e-10, 1e-10);

    // P = I, so M^{-1} = (tau * S)^{-1} + Omega^{-1}
    let mut prec = inv_tau_s.clone();
    let mut rhs = vec![0.0; n];
    for i in 0..n {
        let omega_ii = (tau_s[i * n + i] * scale_omega).max(1e-10);
        let inv_omega_ii = 1.0 / omega_ii;
        prec[i * n + i] += inv_omega_ii;
        for j in 0..n {
            rhs[i] += inv_tau_s[i * n + j] * pi[j];
        }
        rhs[i] += inv_omega_ii * mu_views_daily[i];
    }

    let post_cov_delta = sym_pinv_ridge(&prec, n, 1e-10, 1e-10);
    let mut mu_bl = vec![0.0; n];
    for i in 0..n {
        for j in 0..n {
            mu_bl[i] += post_cov_delta[i * n + j] * rhs[j];
        }
    }
    let mut s_bl = s_daily.to_vec();
    for i in 0..(n * n) {
        s_bl[i] += post_cov_delta[i];
    }
    (mu_bl, s_bl)
}

/// Project weights onto box bounds [lo, hi], gross leverage <= gross_max, and optional beta^T w = 0.
fn project_weights(
    w_in: &[f64],
    betas: &[f64],
    lo: f64,
    hi: f64,
    gross_max: f64,
    beta_neutral: bool,
) -> Vec<f64> {
    let n = w_in.len();
    let mut w = w_in.to_vec();
    if n == 0 {
        return w;
    }

    let b_norm2: f64 = betas.iter().map(|b| b * b).sum();
    let can_beta_proj = beta_neutral && lo < 0.0 && b_norm2 > 1e-8 && n >= 2;

    for _iter in 0..16 {
        // 1. Box clamp
        for x in &mut w {
            *x = x.clamp(lo, hi);
        }
        // 2. Beta neutrality hyperplane projection
        if can_beta_proj {
            let bw: f64 = w.iter().zip(betas.iter()).map(|(wi, bi)| wi * bi).sum();
            let shift = bw / b_norm2;
            for (wi, &bi) in w.iter_mut().zip(betas.iter()) {
                *wi -= shift * bi;
                *wi = wi.clamp(lo, hi);
            }
        }
        // 3. Gross leverage L1 bound (uniform scaling preserves sign, zero, and beta^T w = 0!)
        let gross: f64 = w.iter().map(|x| x.abs()).sum();
        if gross > gross_max && gross > 1e-12 {
            let scale = gross_max / gross;
            for x in &mut w {
                *x *= scale;
            }
        }
    }
    // Clean final hyperplane projection if residual drift remains
    if can_beta_proj {
        let bw: f64 = w.iter().zip(betas.iter()).map(|(wi, bi)| wi * bi).sum();
        if bw.abs() > 1e-5 {
            let shift = bw / b_norm2;
            for (wi, &bi) in w.iter_mut().zip(betas.iter()) {
                *wi = (*wi - shift * bi).clamp(lo, hi);
            }
            let gross: f64 = w.iter().map(|x| x.abs()).sum();
            if gross > gross_max && gross > 1e-12 {
                let s = gross_max / gross;
                for x in &mut w {
                    *x *= s;
                }
            }
        }
    }
    w
}

/// Optimize weights minimizing 0.5 * lambda * w^T S_ann w + l2_gamma * ||w||^2 - mu_ann^T w
/// subject to bounds, gross leverage, and optional beta neutrality.
fn optimize_weights(
    mu_daily: &[f64],
    s_daily: &[f64],
    betas: &[f64],
    cfg: &AlphaConfig,
) -> Vec<f64> {
    let n = mu_daily.len();
    if n == 0 {
        return Vec::new();
    }
    let lo = cfg.weight_bounds.0;
    let hi = cfg.weight_bounds.1;
    let gross_max = cfg.gross_leverage.min(1.0 - cfg.reserve_fraction.clamp(0.0, 0.5));

    // Scale to annualized units matching PyPortfolioOpt defaults (risk_aversion=3.0, l2_gamma=0.1)
    let mut mu_ann: Vec<f64> = mu_daily.iter().map(|m| m * TRADING_DAYS).collect();
    let s_ann: Vec<f64> = s_daily.iter().map(|v| v * TRADING_DAYS).collect();

    // If all mu <= 0 in long-only mode, nothing to hold
    if lo >= 0.0 && mu_ann.iter().all(|&m| m <= 0.0) {
        return vec![0.0; n];
    }

    // Center mu lightly if all values share the same sign in beta-neutral mode?
    // No: mu comes from alpha_daily where alpha_pure already has mean=0 and zero beta!
    // Still keep clean finite check.
    for m in &mut mu_ann {
        if !m.is_finite() {
            *m = 0.0;
        }
    }

    // Lipschitz constant L >= lambda * ||S_ann||_inf + 2 * l2_gamma
    let max_row_sum = (0..n)
        .map(|i| (0..n).map(|j| s_ann[i * n + j].abs()).sum::<f64>())
        .fold(0.0_f64, f64::max);
    let lipschitz = (cfg.risk_aversion * max_row_sum + 2.0 * cfg.l2_gamma + 1e-6).max(1e-3);
    let step = 1.0 / lipschitz;

    let mut w = vec![0.0; n];
    let mut y = vec![0.0; n];
    let mut t = 1.0_f64;

    for _iter in 0..400 {
        // Gradient of f(y) = 0.5 * lambda * y^T S y + l2 * ||y||^2 - mu^T y
        let mut grad = vec![0.0; n];
        for i in 0..n {
            let mut sy = 0.0;
            for j in 0..n {
                sy += s_ann[i * n + j] * y[j];
            }
            grad[i] = cfg.risk_aversion * sy + 2.0 * cfg.l2_gamma * y[i] - mu_ann[i];
        }
        let next_cand: Vec<f64> = y
            .iter()
            .zip(grad.iter())
            .map(|(&yi, &gi)| yi - step * gi)
            .collect();
        let w_next = project_weights(&next_cand, betas, lo, hi, gross_max, cfg.beta_neutral);
        let diff: f64 = w_next
            .iter()
            .zip(w.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        let t_next = 0.5 * (1.0 + (1.0 + 4.0 * t * t).sqrt());
        let momentum = (t - 1.0) / t_next;
        for i in 0..n {
            y[i] = w_next[i] + momentum * (w_next[i] - w[i]);
        }
        w = w_next;
        t = t_next;
        if diff < 1e-9 {
            break;
        }
    }

    // Clean tiny weights (cutoff = 0.001 matching PyPortfolioOpt clean_weights)
    for wi in &mut w {
        if wi.abs() < cfg.clean_cutoff {
            *wi = 0.0;
        }
    }
    if cfg.max_positions > 0 {
        let mut by_abs: Vec<usize> = (0..n).collect();
        by_abs.sort_by(|&a, &b| w[b].abs().total_cmp(&w[a].abs()));
        for &idx in by_abs.iter().skip(cfg.max_positions) {
            w[idx] = 0.0;
        }
    }
    // Final projection after cleaning/capping so beta neutrality holds cleanly
    if cfg.beta_neutral && lo < 0.0 {
        // Restrict neutralization only to active weights so zeroed names stay zero
        let active: Vec<usize> = (0..n).filter(|&i| w[i].abs() > 0.0).collect();
        if active.len() >= 2 {
            let sub_w: Vec<f64> = active.iter().map(|&i| w[i]).collect();
            let sub_b: Vec<f64> = active.iter().map(|&i| betas[i]).collect();
            let proj = project_weights(&sub_w, &sub_b, lo, hi, gross_max, true);
            for (&idx, &pw) in active.iter().zip(proj.iter()) {
                w[idx] = pw;
            }
        }
    }
    w
}

/// Run the full AlphaVectorPipeline + Beta-Neutralized MVO Optimization over a cross-section.
pub fn run_alpha_and_optimize(
    input: &AlphaPortfolioInput,
    cfg: &AlphaConfig,
) -> R<AlphaRunOutput> {
    let n = input.assets.len();
    if n == 0 {
        return Err("Empty asset list for alpha optimization".into());
    }
    for a in &input.assets {
        if !a.close.is_finite() || a.close <= 0.0 {
            return Err(format!("Invalid close price for {}", a.ticker));
        }
    }

    // 1. Risk-scaled information ratio: ir = r_hat / max(sigma_pred_h, VOL_EPS)
    let ir: Vec<f64> = input
        .assets
        .iter()
        .map(|a| {
            let sig = if a.sigma_pred_h.is_finite() && a.sigma_pred_h > VOL_EPS {
                a.sigma_pred_h
            } else {
                VOL_EPS
            };
            let val = if a.pred_log_return_h.is_finite() {
                a.pred_log_return_h / sig
            } else {
                0.0
            };
            val
        })
        .collect();

    // 2. Cross-sectional standardization + clip +/- 10
    let ir_norm: Vec<f64> = zscore_ddof0(&ir)
        .into_iter()
        .map(|z| z.clamp(-OUTLIER_CLIP, OUTLIER_CLIP))
        .collect();

    // 3. Factor exposures: Market Beta, SMB, and Sector Dummies
    let betas: Vec<f64> = input
        .assets
        .iter()
        .map(|a| compute_market_beta(&a.daily_returns, &input.market_returns))
        .collect();

    let mut log_caps = vec![f64::NAN; n];
    let mut valid_cap_vals = Vec::new();
    for (i, a) in input.assets.iter().enumerate() {
        let cap = a
            .market_cap
            .filter(|c| c.is_finite() && *c > 0.0)
            .or_else(|| a.shares_outstanding.map(|s| s * a.close).filter(|c| c.is_finite() && *c > 0.0));
        if let Some(c) = cap {
            let lc = c.ln();
            log_caps[i] = lc;
            valid_cap_vals.push(lc);
        }
    }
    let smbs: Vec<f64> = if valid_cap_vals.len() >= 2 && std_ddof0(&valid_cap_vals) > 1e-8 {
        let mean_lc = mean_slice(&valid_cap_vals);
        let std_lc = std_ddof0(&valid_cap_vals);
        log_caps
            .iter()
            .map(|&lc| if lc.is_finite() { -((lc - mean_lc) / std_lc) } else { 0.0 })
            .collect()
    } else {
        vec![0.0; n]
    };

    let sectors: Vec<String> = input.assets.iter().map(|a| a.sector.clone()).collect();
    let (x_with_int, factor_columns, x_no_int, _) = build_factor_matrix(&betas, &smbs, &sectors);

    // 4. Residualize ir_norm against factor matrix -> alpha_pure
    let alpha_pure = if n >= 3 {
        ols_pinv_residuals(&x_with_int, &ir_norm, 0.0)?
    } else {
        // Two-asset edge case: subtract cross-sectional mean
        let m = mean_slice(&ir_norm);
        ir_norm.iter().map(|v| v - m).collect()
    };

    // 5. Idiosyncratic daily vol & alpha_daily = (alpha_pure / sqrt(h)) * sigma_idio_daily
    let sigma_idio_daily = compute_sigma_idio_daily(input, &x_no_int, cfg);
    let h_sqrt = (cfg.horizon.max(1) as f64).sqrt();
    let alpha_daily: Vec<f64> = alpha_pure
        .iter()
        .zip(sigma_idio_daily.iter())
        .map(|(&ap, &sig)| (ap / h_sqrt) * sig)
        .collect();

    // 6. Select active MVO sub-universe (all assets when <= 80; top/bottom candidates + held names otherwise)
    let mvo_idx = select_mvo_universe(input, &alpha_daily, cfg);
    let m = mvo_idx.len();
    let sub_assets: Vec<AssetAlphaInput> = mvo_idx.iter().map(|&i| input.assets[i].clone()).collect();
    let sub_sigma: Vec<f64> = mvo_idx.iter().map(|&i| sigma_idio_daily[i]).collect();
    let sub_alpha: Vec<f64> = mvo_idx.iter().map(|&i| alpha_daily[i]).collect();
    let sub_betas: Vec<f64> = mvo_idx.iter().map(|&i| betas[i]).collect();

    // 7. Covariance & Black-Litterman Posterior on the MVO subset
    let (s_daily, cov_method) = build_daily_covariance(&sub_assets, &sub_sigma);
    let (sub_mu_bl, s_bl) = black_litterman(&sub_alpha, &s_daily, &sub_assets, cfg);

    // 8. Constrained Mean-Variance Optimization (with beta neutrality & L2 regularization)
    let sub_weights = optimize_weights(&sub_mu_bl, &s_bl, &sub_betas, cfg);
    let mut weights = vec![0.0; n];
    let mut mu_bl = alpha_daily.clone();
    for (loc, &orig) in mvo_idx.iter().enumerate() {
        weights[orig] = sub_weights[loc];
        mu_bl[orig] = sub_mu_bl[loc];
    }

    // 8. Cross-sectional signed option signals in [-1, 1] from alpha_daily
    let option_signals = rank_map_signed(&alpha_daily);

    let avail_cash = cfg.portfolio_value.max(0.0) * (1.0 - cfg.reserve_fraction.clamp(0.0, 0.5));
    let mut results = Vec::with_capacity(n);
    let mut allocated_abs_dollars = 0.0;
    let mut net_exposure = 0.0;
    let mut gross_exposure = 0.0;
    let mut net_beta = 0.0;
    let mut net_smb = 0.0;
    let mut expected_daily_ret = 0.0;
    let mut active_positions = 0;

    for i in 0..n {
        let a = &input.assets[i];
        let w = weights[i];
        let target_dollars = w * avail_cash;
        let target_shares = if a.close > 0.0 {
            target_dollars / a.close
        } else {
            0.0
        };
        if w.abs() > 0.0 {
            active_positions += 1;
        }
        allocated_abs_dollars += target_dollars.abs();
        net_exposure += w;
        gross_exposure += w.abs();
        net_beta += w * betas[i];
        net_smb += w * smbs[i];
        expected_daily_ret += w * mu_bl[i];

        results.push(AssetAlphaResult {
            ticker: a.ticker.clone(),
            sector: a.sector.clone(),
            close: a.close,
            r_hat_h: a.pred_log_return_h,
            sigma_pred_h: a.sigma_pred_h,
            ir: ir[i],
            ir_norm: ir_norm[i],
            mkt_beta: betas[i],
            smb_exposure: smbs[i],
            alpha_pure: alpha_pure[i],
            sigma_idio_daily: sigma_idio_daily[i],
            alpha_daily: alpha_daily[i],
            bl_posterior_mu: mu_bl[i],
            opt_weight: w,
            target_dollars,
            target_shares,
            option_signal: option_signals[i],
            model_scores: a.model_scores.clone(),
        });
    }

    // Portfolio variance w^T S_bl w over the selected MVO subset
    let mut port_var_daily = 0.0;
    for i in 0..m {
        for j in 0..m {
            port_var_daily += sub_weights[i] * s_bl[i * m + j] * sub_weights[j];
        }
    }
    let annual_vol = (port_var_daily.max(0.0) * TRADING_DAYS).sqrt();
    let expected_annual_return = expected_daily_ret * TRADING_DAYS;
    let expected_sharpe = if annual_vol > 1e-8 {
        expected_annual_return / annual_vol
    } else {
        0.0
    };

    let portfolio = PortfolioMetrics {
        net_exposure,
        gross_exposure,
        net_beta,
        net_smb,
        alpha_beta_corr: corr(&alpha_pure, &betas),
        expected_annual_return,
        annual_volatility: annual_vol,
        expected_sharpe,
        factor_columns,
        covariance_method: cov_method.to_string(),
        active_positions,
        leftover_cash: (cfg.portfolio_value - allocated_abs_dollars).max(0.0),
    };

    Ok(AlphaRunOutput {
        as_of: input.as_of,
        config: cfg.clone(),
        assets: results,
        portfolio,
    })
}

const MVO_SUBSET_CAP: usize = 80;

/// Select the asset indices passed into O(M^3) covariance / Black-Litterman / MVO.
fn select_mvo_universe(
    input: &AlphaPortfolioInput,
    alpha_daily: &[f64],
    cfg: &AlphaConfig,
) -> Vec<usize> {
    let n = input.assets.len();
    if n <= MVO_SUBSET_CAP {
        return (0..n).collect();
    }
    let mut chosen = vec![false; n];
    let mut selected = Vec::with_capacity(MVO_SUBSET_CAP);
    for (i, a) in input.assets.iter().enumerate() {
        if a.held_shares.abs() > 1e-6 && selected.len() < MVO_SUBSET_CAP {
            chosen[i] = true;
            selected.push(i);
        }
    }
    let mut ranked: Vec<usize> = (0..n).collect();
    ranked.sort_by(|&a, &b| alpha_daily[b].total_cmp(&alpha_daily[a]));

    let allow_short = cfg.weight_bounds.0 < -1e-9;
    let side_quota = if allow_short {
        cfg.max_positions.max(15).min(MVO_SUBSET_CAP / 2)
    } else {
        cfg.max_positions.max(25).min(MVO_SUBSET_CAP)
    };
    let mut longs = 0usize;
    for &idx in &ranked {
        if selected.len() >= MVO_SUBSET_CAP || longs >= side_quota {
            break;
        }
        if !chosen[idx] {
            chosen[idx] = true;
            selected.push(idx);
            longs += 1;
        }
    }
    if allow_short {
        let mut shorts = 0usize;
        for &idx in ranked.iter().rev() {
            if selected.len() >= MVO_SUBSET_CAP || shorts >= side_quota {
                break;
            }
            if !chosen[idx] {
                chosen[idx] = true;
                selected.push(idx);
                shorts += 1;
            }
        }
    }
    selected.sort_unstable();
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_market(seed: u64) -> Vec<f64> {
        let mut s = seed ^ 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s as f64) / (u64::MAX as f64)) - 0.5
        };
        (0..60).map(|_| 0.02 * next()).collect()
    }

    fn synthetic_asset(mkt: &[f64], beta_true: f64, idio_scale: f64, seed: u64) -> Vec<f64> {
        let mut s = seed ^ 0x517c_c1b7_2722_0a95;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s as f64) / (u64::MAX as f64)) - 0.5
        };
        mkt.iter().map(|&m| beta_true * m + idio_scale * next()).collect()
    }

    #[test]
    fn beta_neutralization_and_mvo_produce_beta_neutral_portfolio() {
        let mkt = synthetic_market(101);
        let a0 = synthetic_asset(&mkt, 1.6, 0.015, 11);
        let a1 = synthetic_asset(&mkt, 1.3, 0.014, 22);
        let a2 = synthetic_asset(&mkt, 1.0, 0.016, 33);
        let a3 = synthetic_asset(&mkt, 0.8, 0.013, 44);
        let a4 = synthetic_asset(&mkt, 0.5, 0.015, 55);
        let a5 = synthetic_asset(&mkt, 1.1, 0.012, 66);

        let rets = [a0, a1, a2, a3, a4, a5];
        let sectors = ["Technology", "Technology", "Financial", "Financial", "Healthcare", "Energy"];
        let caps = [2e12, 5e11, 3e11, 8e10, 4e10, 2e10];
        // Intentionally make raw forecast scale strongly with beta so raw IR has beta bias!
        let preds = [0.032, 0.024, 0.010, -0.005, -0.022, 0.014];

        let mut assets = Vec::new();
        for i in 0..6 {
            let mut ms = BTreeMap::new();
            ms.insert("tft".into(), preds[i]);
            assets.push(AssetAlphaInput {
                ticker: format!("SYM{i}"),
                close: 100.0 + i as f64 * 10.0,
                pred_log_return_h: preds[i],
                sigma_pred_h: 0.018,
                daily_returns: rets[i].clone(),
                sector: sectors[i].into(),
                market_cap: Some(caps[i]),
                shares_outstanding: Some(caps[i] / (100.0 + i as f64 * 10.0)),
                adv20_dollars: Some(50_000_000.0),
                held_shares: 0.0,
                model_scores: ms,
            });
        }

        let input = AlphaPortfolioInput {
            as_of: 1_797_000_000,
            market_returns: mkt,
            assets,
        };
        let cfg = AlphaConfig::default();
        let out = run_alpha_and_optimize(&input, &cfg).unwrap();

        // Residualized alpha_pure must have near-zero mean and zero correlation with MktBeta!
        let sum_pure: f64 = out.assets.iter().map(|a| a.alpha_pure).sum();
        assert!(sum_pure.abs() < 1e-8, "alpha_pure sum = {sum_pure}");
        assert!(
            out.portfolio.alpha_beta_corr.abs() < 1e-8,
            "alpha_beta_corr = {}",
            out.portfolio.alpha_beta_corr
        );

        // Portfolio MVO weights must satisfy bounds, gross leverage, and near-zero net beta!
        assert!(out.portfolio.net_beta.abs() < 1e-3, "net_beta = {}", out.portfolio.net_beta);
        assert!(out.portfolio.gross_exposure <= 1.0 - cfg.reserve_fraction + 1e-6);
        assert!(out.portfolio.gross_exposure > 0.1, "portfolio should allocate");
        for a in &out.assets {
            assert!(a.opt_weight >= cfg.weight_bounds.0 - 1e-6);
            assert!(a.opt_weight <= cfg.weight_bounds.1 + 1e-6);
            assert!(a.sigma_idio_daily > 0.0);
        }
    }

    #[test]
    fn long_only_mode_respects_nonnegative_weights_and_reserve() {
        let mkt = synthetic_market(202);
        let a0 = synthetic_asset(&mkt, 1.0, 0.015, 1);
        let a1 = synthetic_asset(&mkt, 1.0, 0.015, 2);
        let a2 = synthetic_asset(&mkt, 1.0, 0.015, 3);
        let a3 = synthetic_asset(&mkt, 1.0, 0.015, 4);
        let preds = [0.025, 0.005, -0.010, -0.020];
        let rets = [a0, a1, a2, a3];
        let mut assets = Vec::new();
        for i in 0..4 {
            assets.push(AssetAlphaInput {
                ticker: format!("LON{i}"),
                close: 50.0,
                pred_log_return_h: preds[i],
                sigma_pred_h: 0.02,
                daily_returns: rets[i].clone(),
                sector: "Technology".into(),
                market_cap: Some(1e10),
                shares_outstanding: Some(2e8),
                adv20_dollars: None,
                held_shares: 0.0,
                model_scores: BTreeMap::new(),
            });
        }
        let mut cfg = AlphaConfig::default();
        cfg.weight_bounds = (0.0, 0.20);
        cfg.beta_neutral = false;
        let out = run_alpha_and_optimize(
            &AlphaPortfolioInput {
                as_of: 1_797_000_000,
                market_returns: mkt,
                assets,
            },
            &cfg,
        )
        .unwrap();
        for a in &out.assets {
            assert!(a.opt_weight >= 0.0 && a.opt_weight <= 0.20 + 1e-6);
        }
        assert!(out.portfolio.gross_exposure <= 0.98 + 1e-6);
        // Assets with positive pure alpha should get at least as much weight as negative pure alpha assets
        let min_pure = out
            .assets
            .iter()
            .min_by(|a, b| a.alpha_pure.total_cmp(&b.alpha_pure))
            .unwrap();
        let max_pure = out
            .assets
            .iter()
            .max_by(|a, b| a.alpha_pure.total_cmp(&b.alpha_pure))
            .unwrap();
        assert!(max_pure.opt_weight > min_pure.opt_weight);
    }

    #[test]
    fn large_universe_scales_with_mvo_subset_cap() {
        let mkt = synthetic_market(777);
        let sectors = ["Technology", "Financial", "Healthcare", "Energy", "Industrials"];
        let mut assets = Vec::new();
        for i in 0..120 {
            let rets = synthetic_asset(&mkt, 0.8 + (i % 5) as f64 * 0.15, 0.015, (i + 10) as u64);
            let score = ((i as f64) - 60.0) * 0.0005;
            assets.push(AssetAlphaInput {
                ticker: format!("U{i:03}"),
                close: 25.0 + (i % 40) as f64,
                pred_log_return_h: score,
                sigma_pred_h: 0.02,
                daily_returns: rets,
                sector: sectors[i % sectors.len()].into(),
                market_cap: Some(1e9 * (1.0 + (i % 10) as f64)),
                shares_outstanding: None,
                adv20_dollars: None,
                held_shares: if i == 60 { 10.0 } else { 0.0 },
                model_scores: BTreeMap::new(),
            });
        }
        let cfg = AlphaConfig::default();
        let out = run_alpha_and_optimize(
            &AlphaPortfolioInput {
                as_of: 1_797_000_000,
                market_returns: mkt,
                assets,
            },
            &cfg,
        )
        .unwrap();
        assert_eq!(out.assets.len(), 120);
        assert!(out.portfolio.active_positions <= MVO_SUBSET_CAP);
        assert!(out.portfolio.net_beta.abs() <= 0.15);
        assert!(out.portfolio.gross_exposure <= cfg.gross_leverage + 1e-6);
    }
}
