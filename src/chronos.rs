//! Native Rust inference for amazon/chronos-bolt-small (.safetensors).
//! Implements InstanceNorm, Patching, ResidualBlock, T5 encoder/decoder with
//! relative position biases, and multi-horizon quantile prediction.
use crate::{
    engine::R,
    safetensors::{dot_f32, linear, rms_norm, softmax_inplace, SafeTensorsFile},
    store::err,
};
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize, Debug, Clone)]
pub struct ChronosInnerConfig {
    pub context_length: usize,
    pub input_patch_size: usize,
    pub input_patch_stride: usize,
    pub prediction_length: usize,
    pub quantiles: Vec<f64>,
    #[serde(default)]
    pub use_reg_token: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ChronosModelConfig {
    pub chronos_config: ChronosInnerConfig,
    pub d_ff: usize,
    pub d_kv: usize,
    pub d_model: usize,
    pub decoder_start_token_id: usize,
    pub layer_norm_epsilon: f32,
    pub num_decoder_layers: usize,
    pub num_heads: usize,
    pub num_layers: usize,
    #[serde(default)]
    pub reg_token_id: usize,
    pub relative_attention_max_distance: usize,
    pub relative_attention_num_buckets: usize,
}

struct ResidualBlock {
    in_dim: usize,
    h_dim: usize,
    out_dim: usize,
    hidden_w: Vec<f32>,
    hidden_b: Vec<f32>,
    output_w: Vec<f32>,
    output_b: Vec<f32>,
    residual_w: Vec<f32>,
    residual_b: Vec<f32>,
}

impl ResidualBlock {
    fn load(st: &mut SafeTensorsFile, prefix: &str, in_dim: usize, h_dim: usize, out_dim: usize) -> R<Self> {
        Ok(Self {
            in_dim,
            h_dim,
            out_dim,
            hidden_w: st.load_vec(&format!("{prefix}.hidden_layer.weight"), &[h_dim, in_dim])?,
            hidden_b: st.load_vec(&format!("{prefix}.hidden_layer.bias"), &[h_dim])?,
            output_w: st.load_vec(&format!("{prefix}.output_layer.weight"), &[out_dim, h_dim])?,
            output_b: st.load_vec(&format!("{prefix}.output_layer.bias"), &[out_dim])?,
            residual_w: st.load_vec(&format!("{prefix}.residual_layer.weight"), &[out_dim, in_dim])?,
            residual_b: st.load_vec(&format!("{prefix}.residual_layer.bias"), &[out_dim])?,
        })
    }

    fn forward(&self, x: &[f32], rows: usize) -> Vec<f32> {
        let mut hid = linear(x, rows, self.in_dim, &self.hidden_w, self.h_dim, Some(&self.hidden_b));
        for v in &mut hid {
            if *v < 0.0 {
                *v = 0.0;
            }
        }
        let mut out = linear(&hid, rows, self.h_dim, &self.output_w, self.out_dim, Some(&self.output_b));
        let res = linear(x, rows, self.in_dim, &self.residual_w, self.out_dim, Some(&self.residual_b));
        for (o, r) in out.iter_mut().zip(res.iter()) {
            *o += *r;
        }
        out
    }
}

struct T5AttentionWeights {
    q_w: Vec<f32>,
    k_w: Vec<f32>,
    v_w: Vec<f32>,
    o_w: Vec<f32>,
    rel_bias_w: Option<Vec<f32>>, // [num_buckets, num_heads]
}

impl T5AttentionWeights {
    fn load(st: &mut SafeTensorsFile, prefix: &str, d_model: usize, inner_dim: usize, num_buckets: usize, num_heads: usize) -> R<Self> {
        let bias_name = format!("{prefix}.relative_attention_bias.weight");
        let rel_bias_w = if st.has(&bias_name) {
            Some(st.load_vec(&bias_name, &[num_buckets, num_heads])?)
        } else {
            None
        };
        Ok(Self {
            q_w: st.load_vec(&format!("{prefix}.q.weight"), &[inner_dim, d_model])?,
            k_w: st.load_vec(&format!("{prefix}.k.weight"), &[inner_dim, d_model])?,
            v_w: st.load_vec(&format!("{prefix}.v.weight"), &[inner_dim, d_model])?,
            o_w: st.load_vec(&format!("{prefix}.o.weight"), &[d_model, inner_dim])?,
            rel_bias_w,
        })
    }
}

struct T5EncoderBlock {
    ln0_w: Vec<f32>,
    attn: T5AttentionWeights,
    ln1_w: Vec<f32>,
    wi_w: Vec<f32>,
    wo_w: Vec<f32>,
}

struct T5DecoderBlock {
    ln0_w: Vec<f32>,
    self_attn: T5AttentionWeights,
    ln1_w: Vec<f32>,
    cross_attn: T5AttentionWeights,
    ln2_w: Vec<f32>,
    wi_w: Vec<f32>,
    wo_w: Vec<f32>,
}

pub struct ChronosBoltModel {
    pub cfg: ChronosModelConfig,
    shared_w: Vec<f32>,
    input_patch_embedding: ResidualBlock,
    output_patch_embedding: ResidualBlock,
    encoder_blocks: Vec<T5EncoderBlock>,
    encoder_final_ln_w: Vec<f32>,
    decoder_blocks: Vec<T5DecoderBlock>,
    decoder_final_ln_w: Vec<f32>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ChronosForecast {
    pub close_now: f64,
    pub pred_close: f64,
    pub q10_close: f64,
    pub q90_close: f64,
    pub pred_return: f64,
    pub r_hat_h: f64,
    pub sigma_h: f64,
}

fn t5_relative_position_bucket(
    relative_position: isize,
    bidirectional: bool,
    num_buckets: usize,
    max_distance: usize,
) -> usize {
    let mut buckets = num_buckets;
    let mut rel_bucket = 0usize;
    let rel_pos = if bidirectional {
        buckets /= 2;
        if relative_position > 0 {
            rel_bucket += buckets;
        }
        relative_position.unsigned_abs()
    } else {
        (-relative_position).max(0) as usize
    };
    let max_exact = buckets / 2;
    if rel_pos < max_exact {
        rel_bucket + rel_pos
    } else {
        let ratio = (rel_pos as f64) / (max_exact as f64);
        let denom = ((max_distance as f64) / (max_exact as f64)).ln();
        let large = max_exact
            + ((ratio.ln() / denom) * ((buckets - max_exact) as f64)) as usize;
        rel_bucket + large.min(buckets - 1)
    }
}

fn compute_t5_position_bias(
    rel_bias_w: &[f32], // [num_buckets, num_heads]
    q_len: usize,
    k_len: usize,
    bidirectional: bool,
    num_buckets: usize,
    max_distance: usize,
    num_heads: usize,
) -> Vec<f32> {
    let mut out = vec![0.0f32; num_heads * q_len * k_len];
    for qi in 0..q_len {
        for ki in 0..k_len {
            let bucket = t5_relative_position_bucket(
                ki as isize - qi as isize,
                bidirectional,
                num_buckets,
                max_distance,
            );
            let row = &rel_bias_w[bucket * num_heads..(bucket + 1) * num_heads];
            for (h, &b) in row.iter().enumerate() {
                out[(h * q_len + qi) * k_len + ki] = b;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn t5_attention(
    attn: &T5AttentionWeights,
    q_in: &[f32],
    q_len: usize,
    kv_in: &[f32],
    k_len: usize,
    d_model: usize,
    num_heads: usize,
    d_kv: usize,
    key_mask: Option<&[bool]>,
    position_bias: Option<&[f32]>, // [num_heads, q_len, k_len]
) -> Vec<f32> {
    let inner_dim = num_heads * d_kv;
    let q = linear(q_in, q_len, d_model, &attn.q_w, inner_dim, None);
    let k = linear(kv_in, k_len, d_model, &attn.k_w, inner_dim, None);
    let v = linear(kv_in, k_len, d_model, &attn.v_w, inner_dim, None);

    let mut ctx = vec![0.0f32; q_len * inner_dim];
    let mut scores = vec![0.0f32; k_len];
    let mut k_head = vec![0.0f32; d_kv];
    let mut q_head = vec![0.0f32; d_kv];

    for h in 0..num_heads {
        let h_off = h * d_kv;
        for qi in 0..q_len {
            for d in 0..d_kv {
                q_head[d] = q[qi * inner_dim + h_off + d];
            }
            for ki in 0..k_len {
                if key_mask.is_some_and(|m| !m[ki]) {
                    scores[ki] = -1e9f32;
                    continue;
                }
                for d in 0..d_kv {
                    k_head[d] = k[ki * inner_dim + h_off + d];
                }
                // T5Attention omits 1/sqrt(d_kv) scaling.
                let mut s = dot_f32(&q_head, &k_head);
                if let Some(pb) = position_bias {
                    s += pb[(h * q_len + qi) * k_len + ki];
                }
                scores[ki] = s;
            }
            softmax_inplace(&mut scores);
            let out_row = &mut ctx[qi * inner_dim + h_off..qi * inner_dim + h_off + d_kv];
            for ki in 0..k_len {
                let w = scores[ki];
                if w == 0.0 {
                    continue;
                }
                let v_row = &v[ki * inner_dim + h_off..ki * inner_dim + h_off + d_kv];
                for d in 0..d_kv {
                    out_row[d] += w * v_row[d];
                }
            }
        }
    }
    linear(&ctx, q_len, inner_dim, &attn.o_w, d_model, None)
}

fn t5_ffn(x: &[f32], seq: usize, d_model: usize, d_ff: usize, wi_w: &[f32], wo_w: &[f32]) -> Vec<f32> {
    let mut hid = linear(x, seq, d_model, wi_w, d_ff, None);
    for v in &mut hid {
        if *v < 0.0 {
            *v = 0.0;
        }
    }
    linear(&hid, seq, d_ff, wo_w, d_model, None)
}

impl ChronosBoltModel {
    pub fn load(config_path: &Path, weights_path: &Path) -> R<Self> {
        let cfg_text = fs::read_to_string(config_path)
            .map_err(|e| format!("Cannot read {}: {e}", config_path.display()))?;
        let cfg: ChronosModelConfig = serde_json::from_str(&cfg_text).map_err(err)?;
        let inner_dim = cfg.num_heads * cfg.d_kv;
        if inner_dim != cfg.d_model {
            return Err("Unexpected Chronos-Bolt head dimensions".into());
        }
        let n_q = cfg.chronos_config.quantiles.len();
        let pred_len = cfg.chronos_config.prediction_length;
        let vocab_size = if cfg.chronos_config.use_reg_token { 2 } else { 1 };
        let mut st = SafeTensorsFile::open(weights_path)?;

        let shared_w = st.load_vec("shared.weight", &[vocab_size, cfg.d_model])?;
        let input_patch_embedding = ResidualBlock::load(
            &mut st,
            "input_patch_embedding",
            cfg.chronos_config.input_patch_size * 2,
            cfg.d_ff,
            cfg.d_model,
        )?;
        let output_patch_embedding = ResidualBlock::load(
            &mut st,
            "output_patch_embedding",
            cfg.d_model,
            cfg.d_ff,
            n_q * pred_len,
        )?;

        let mut encoder_blocks = Vec::with_capacity(cfg.num_layers);
        for i in 0..cfg.num_layers {
            let p = format!("encoder.block.{i}");
            encoder_blocks.push(T5EncoderBlock {
                ln0_w: st.load_vec(&format!("{p}.layer.0.layer_norm.weight"), &[cfg.d_model])?,
                attn: T5AttentionWeights::load(
                    &mut st,
                    &format!("{p}.layer.0.SelfAttention"),
                    cfg.d_model,
                    inner_dim,
                    cfg.relative_attention_num_buckets,
                    cfg.num_heads,
                )?,
                ln1_w: st.load_vec(&format!("{p}.layer.1.layer_norm.weight"), &[cfg.d_model])?,
                wi_w: st.load_vec(&format!("{p}.layer.1.DenseReluDense.wi.weight"), &[cfg.d_ff, cfg.d_model])?,
                wo_w: st.load_vec(&format!("{p}.layer.1.DenseReluDense.wo.weight"), &[cfg.d_model, cfg.d_ff])?,
            });
        }
        let encoder_final_ln_w = st.load_vec("encoder.final_layer_norm.weight", &[cfg.d_model])?;

        let mut decoder_blocks = Vec::with_capacity(cfg.num_decoder_layers);
        for i in 0..cfg.num_decoder_layers {
            let p = format!("decoder.block.{i}");
            decoder_blocks.push(T5DecoderBlock {
                ln0_w: st.load_vec(&format!("{p}.layer.0.layer_norm.weight"), &[cfg.d_model])?,
                self_attn: T5AttentionWeights::load(
                    &mut st,
                    &format!("{p}.layer.0.SelfAttention"),
                    cfg.d_model,
                    inner_dim,
                    cfg.relative_attention_num_buckets,
                    cfg.num_heads,
                )?,
                ln1_w: st.load_vec(&format!("{p}.layer.1.layer_norm.weight"), &[cfg.d_model])?,
                cross_attn: T5AttentionWeights::load(
                    &mut st,
                    &format!("{p}.layer.1.EncDecAttention"),
                    cfg.d_model,
                    inner_dim,
                    cfg.relative_attention_num_buckets,
                    cfg.num_heads,
                )?,
                ln2_w: st.load_vec(&format!("{p}.layer.2.layer_norm.weight"), &[cfg.d_model])?,
                wi_w: st.load_vec(&format!("{p}.layer.2.DenseReluDense.wi.weight"), &[cfg.d_ff, cfg.d_model])?,
                wo_w: st.load_vec(&format!("{p}.layer.2.DenseReluDense.wo.weight"), &[cfg.d_model, cfg.d_ff])?,
            });
        }
        let decoder_final_ln_w = st.load_vec("decoder.final_layer_norm.weight", &[cfg.d_model])?;

        Ok(Self {
            cfg,
            shared_w,
            input_patch_embedding,
            output_patch_embedding,
            encoder_blocks,
            encoder_final_ln_w,
            decoder_blocks,
            decoder_final_ln_w,
        })
    }

    /// Runs Chronos-Bolt on a univariate context series (may contain `NaN`s).
    /// Returns `[num_quantiles][prediction_length]` unscaled quantile values sorted across quantiles.
    pub fn predict_quantiles(&self, raw_context: &[f32]) -> R<Vec<Vec<f32>>> {
        if raw_context.is_empty() || raw_context.iter().all(|v| !v.is_finite()) {
            return Err("Chronos context requires at least one finite observation".into());
        }
        let cc = &self.cfg.chronos_config;
        let ctx = if raw_context.len() > cc.context_length {
            &raw_context[raw_context.len() - cc.context_length..]
        } else {
            raw_context
        };

        // InstanceNorm (eps = 1e-5, population std)
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for &v in ctx {
            if v.is_finite() {
                sum += f64::from(v);
                count += 1;
            }
        }
        let loc = if count > 0 { (sum / count as f64) as f32 } else { 0.0 };
        let mut sq = 0.0f64;
        for &v in ctx {
            if v.is_finite() {
                let d = f64::from(v - loc);
                sq += d * d;
            }
        }
        let raw_scale = if count > 0 { (sq / count as f64).sqrt() as f32 } else { 1.0 };
        let scale = if raw_scale == 0.0 { 1e-5f32 } else { raw_scale };

        // Left-pad with NaN to multiple of patch_size
        let ps = cc.input_patch_size;
        let stride = cc.input_patch_stride;
        if ps != stride {
            return Err("Chronos-Bolt expects patch_stride == patch_size".into());
        }
        let pad = (ps - (ctx.len() % ps)) % ps;
        let padded_len = pad + ctx.len();
        let num_patches = padded_len / ps;
        let mut patched = vec![0.0f32; num_patches * ps * 2];
        let mut attn_mask = vec![false; num_patches + usize::from(cc.use_reg_token)];

        for p in 0..num_patches {
            let mut any_valid = false;
            for j in 0..ps {
                let idx = p * ps + j;
                if idx >= pad {
                    let v = ctx[idx - pad];
                    if v.is_finite() {
                        patched[p * ps * 2 + j] = (v - loc) / scale;
                        patched[p * ps * 2 + ps + j] = 1.0;
                        any_valid = true;
                    }
                }
            }
            attn_mask[p] = any_valid;
        }

        let mut hidden = self.input_patch_embedding.forward(&patched, num_patches);
        let mut seq_len = num_patches;
        if cc.use_reg_token {
            let d = self.cfg.d_model;
            let reg_off = self.cfg.reg_token_id * d;
            hidden.extend_from_slice(&self.shared_w[reg_off..reg_off + d]);
            attn_mask[num_patches] = true;
            seq_len += 1;
        }

        let d_model = self.cfg.d_model;
        let eps = self.cfg.layer_norm_epsilon;
        let mut enc_pos_bias: Option<Vec<f32>> = None;

        for blk in &self.encoder_blocks {
            if enc_pos_bias.is_none() {
                if let Some(ref rw) = blk.attn.rel_bias_w {
                    enc_pos_bias = Some(compute_t5_position_bias(
                        rw,
                        seq_len,
                        seq_len,
                        true,
                        self.cfg.relative_attention_num_buckets,
                        self.cfg.relative_attention_max_distance,
                        self.cfg.num_heads,
                    ));
                }
            }
            let normed = rms_norm(&hidden, seq_len, d_model, &blk.ln0_w, eps);
            let attn_out = t5_attention(
                &blk.attn,
                &normed,
                seq_len,
                &normed,
                seq_len,
                d_model,
                self.cfg.num_heads,
                self.cfg.d_kv,
                Some(&attn_mask),
                enc_pos_bias.as_deref(),
            );
            for (h, a) in hidden.iter_mut().zip(attn_out.iter()) {
                *h += *a;
            }
            let normed2 = rms_norm(&hidden, seq_len, d_model, &blk.ln1_w, eps);
            let ffn_out = t5_ffn(&normed2, seq_len, d_model, self.cfg.d_ff, &blk.wi_w, &blk.wo_w);
            for (h, f) in hidden.iter_mut().zip(ffn_out.iter()) {
                *h += *f;
            }
        }
        let enc_hidden = rms_norm(&hidden, seq_len, d_model, &self.encoder_final_ln_w, eps);

        let dec_start = self.cfg.decoder_start_token_id * d_model;
        let mut dec = self.shared_w[dec_start..dec_start + d_model].to_vec();
        let mut dec_pos_bias: Option<Vec<f32>> = None;

        for blk in &self.decoder_blocks {
            if dec_pos_bias.is_none() {
                if let Some(ref rw) = blk.self_attn.rel_bias_w {
                    dec_pos_bias = Some(compute_t5_position_bias(
                        rw,
                        1,
                        1,
                        false,
                        self.cfg.relative_attention_num_buckets,
                        self.cfg.relative_attention_max_distance,
                        self.cfg.num_heads,
                    ));
                }
            }
            let n0 = rms_norm(&dec, 1, d_model, &blk.ln0_w, eps);
            let sa = t5_attention(
                &blk.self_attn,
                &n0,
                1,
                &n0,
                1,
                d_model,
                self.cfg.num_heads,
                self.cfg.d_kv,
                None,
                dec_pos_bias.as_deref(),
            );
            for (d, a) in dec.iter_mut().zip(sa.iter()) {
                *d += *a;
            }
            let n1 = rms_norm(&dec, 1, d_model, &blk.ln1_w, eps);
            let ca = t5_attention(
                &blk.cross_attn,
                &n1,
                1,
                &enc_hidden,
                seq_len,
                d_model,
                self.cfg.num_heads,
                self.cfg.d_kv,
                Some(&attn_mask),
                None,
            );
            for (d, a) in dec.iter_mut().zip(ca.iter()) {
                *d += *a;
            }
            let n2 = rms_norm(&dec, 1, d_model, &blk.ln2_w, eps);
            let ff = t5_ffn(&n2, 1, d_model, self.cfg.d_ff, &blk.wi_w, &blk.wo_w);
            for (d, f) in dec.iter_mut().zip(ff.iter()) {
                *d += *f;
            }
        }
        let dec_final = rms_norm(&dec, 1, d_model, &self.decoder_final_ln_w, eps);
        let raw_q = self.output_patch_embedding.forward(&dec_final, 1);

        let n_q = cc.quantiles.len();
        let pred_len = cc.prediction_length;
        let mut out = vec![vec![0.0f32; pred_len]; n_q];
        for step in 0..pred_len {
            let mut vals: Vec<f32> = (0..n_q)
                .map(|qi| raw_q[qi * pred_len + step] * scale + loc)
                .collect();
            vals.sort_by(f32::total_cmp);
            for qi in 0..n_q {
                out[qi][step] = vals[qi];
            }
        }
        Ok(out)
    }

    /// Runs Chronos-Bolt on log-close series (Section 5 specification) and extracts
    /// the h-session median forecast and 10th-90th percentile spread.
    pub fn predict_log_close(&self, closes: &[f64], horizon: usize) -> R<ChronosForecast> {
        if closes.is_empty()
            || horizon == 0
            || horizon > self.cfg.chronos_config.prediction_length
            || closes.iter().any(|c| !c.is_finite() || *c <= 0.0)
        {
            return Err("Invalid close history or horizon for Chronos-Bolt".into());
        }
        let close_now = *closes.last().unwrap();
        let log_series: Vec<f32> = closes.iter().map(|c| c.ln() as f32).collect();
        let q = self.predict_quantiles(&log_series)?;
        let step = horizon - 1;
        let q10_log = f64::from(q[0][step]);
        let q50_log = f64::from(q[4][step]);
        let q90_log = f64::from(q[8][step]);
        let pred_close = q50_log.exp();
        let q10_close = q10_log.exp();
        let q90_close = q90_log.exp();
        let r_hat_h = q50_log - close_now.ln();
        let pred_return = pred_close / close_now - 1.0;
        // 10%-90% normal spread is 2 * 1.28155 sigma_total -> divide by sqrt(h) for daily sigma
        let spread = ((q90_log - q10_log).max(1e-6)) / (2.0 * 1.2815515655446004);
        let sigma_h = (spread / (horizon as f64).sqrt()).max(1e-4);
        Ok(ChronosForecast {
            close_now,
            pred_close,
            q10_close,
            q90_close,
            pred_return,
            r_hat_h,
            sigma_h,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t5_relative_position_buckets_match_reference() {
        assert_eq!(t5_relative_position_bucket(0, true, 32, 128), 0);
        assert_eq!(t5_relative_position_bucket(1, true, 32, 128), 17);
        assert_eq!(t5_relative_position_bucket(-1, true, 32, 128), 1);
        assert_eq!(t5_relative_position_bucket(0, false, 32, 128), 0);
        assert_eq!(t5_relative_position_bucket(-2, false, 32, 128), 2);
        assert_eq!(t5_relative_position_bucket(2, false, 32, 128), 0);
    }

    #[test]
    fn chronos_bolt_loads_and_predicts_real_weights() {
        let cfg = Path::new("Models/chronos-bolt-small.config.json");
        let w = Path::new("Models/chronos-bolt-small.safetensors");
        if !cfg.is_file() || !w.is_file() {
            return;
        }
        let model = ChronosBoltModel::load(cfg, w).unwrap();
        let closes: Vec<f64> = (0..64).map(|i| 100.0 + (i as f64) * 0.2).collect();
        let fc = model.predict_log_close(&closes, 3).unwrap();
        assert!(fc.pred_close.is_finite() && fc.pred_close > 50.0 && fc.pred_close < 200.0);
        assert!(fc.q10_close <= fc.pred_close && fc.pred_close <= fc.q90_close);
        assert!(fc.sigma_h > 0.0 && fc.r_hat_h.is_finite());
    }
}
