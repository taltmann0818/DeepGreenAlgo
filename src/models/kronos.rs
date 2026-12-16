//! Native Rust inference for NeoQuasar/Kronos-small and NeoQuasar/Kronos-Tokenizer-base (.safetensors).
//! Implements BSQuantizer, RoPE causal Transformer blocks with KV caching, TemporalEmbedding,
//! DependencyAwareLayer cross-attention, DualHead, and top-p seeded sampling.
use crate::{
    calendar::{et_offset_secs, SessionCalendar},
    engine::R,
    safetensors::{dot_f32, linear, rms_norm, silu, softmax_inplace, SafeTensorsFile},
    store::err,
};
use chrono::{DateTime, Datelike, Timelike};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OhlcvBar {
    pub at: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    #[serde(default)]
    pub amount: Option<f64>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct TokenizerConfig {
    pub d_in: usize,
    pub d_model: usize,
    pub ff_dim: usize,
    pub n_heads: usize,
    pub n_enc_layers: usize,
    pub n_dec_layers: usize,
    pub s1_bits: usize,
    pub s2_bits: usize,
}

#[derive(Deserialize, Debug, Clone)]
#[allow(dead_code)]
pub struct KronosConfig {
    pub d_model: usize,
    pub ff_dim: usize,
    pub n_heads: usize,
    pub n_layers: usize,
    pub s1_bits: usize,
    pub s2_bits: usize,
    pub learn_te: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct KronosForecast {
    pub close_now: f64,
    pub pred_close: f64,
    pub q_low_close: f64,
    pub q_high_close: f64,
    pub pred_return: f64,
    pub r_hat_h: f64,
    pub sigma_h: f64,
    pub sample_std: f64,
}

struct LinearWeights {
    w: Vec<f32>,
    b: Option<Vec<f32>>,
    in_dim: usize,
    out_dim: usize,
}

impl LinearWeights {
    fn load(st: &mut SafeTensorsFile, prefix: &str, in_dim: usize, out_dim: usize, has_bias: bool) -> R<Self> {
        let w = st.load_vec(&format!("{prefix}.weight"), &[out_dim, in_dim])?;
        let b = if has_bias {
            Some(st.load_vec(&format!("{prefix}.bias"), &[out_dim])?)
        } else {
            None
        };
        Ok(Self { w, b, in_dim, out_dim })
    }

    fn forward(&self, x: &[f32], rows: usize) -> Vec<f32> {
        linear(x, rows, self.in_dim, &self.w, self.out_dim, self.b.as_deref())
    }
}

struct RopeAttention {
    q_proj: LinearWeights,
    k_proj: LinearWeights,
    v_proj: LinearWeights,
    out_proj: LinearWeights,
    inv_freq: Vec<f32>,
    n_heads: usize,
    head_dim: usize,
}

impl RopeAttention {
    fn load(st: &mut SafeTensorsFile, prefix: &str, d_model: usize, n_heads: usize) -> R<Self> {
        let head_dim = d_model / n_heads;
        Ok(Self {
            q_proj: LinearWeights::load(st, &format!("{prefix}.q_proj"), d_model, d_model, true)?,
            k_proj: LinearWeights::load(st, &format!("{prefix}.k_proj"), d_model, d_model, true)?,
            v_proj: LinearWeights::load(st, &format!("{prefix}.v_proj"), d_model, d_model, true)?,
            out_proj: LinearWeights::load(st, &format!("{prefix}.out_proj"), d_model, d_model, true)?,
            inv_freq: st.load_vec(&format!("{prefix}.rotary.inv_freq"), &[head_dim / 2])?,
            n_heads,
            head_dim,
        })
    }

    fn apply_rope_at(&self, vec: &mut [f32], pos: usize) {
        let half = self.head_dim / 2;
        for h in 0..self.n_heads {
            let base = h * self.head_dim;
            for i in 0..half {
                let angle = (pos as f32) * self.inv_freq[i];
                let (sin_a, cos_a) = angle.sin_cos();
                let x1 = vec[base + i];
                let x2 = vec[base + half + i];
                vec[base + i] = x1 * cos_a - x2 * sin_a;
                vec[base + half + i] = x2 * cos_a + x1 * sin_a;
            }
        }
    }

    fn forward_causal(&self, x: &[f32], seq_len: usize) -> Vec<f32> {
        let d_model = self.n_heads * self.head_dim;
        let mut q = self.q_proj.forward(x, seq_len);
        let mut k = self.k_proj.forward(x, seq_len);
        let v = self.v_proj.forward(x, seq_len);
        for t in 0..seq_len {
            self.apply_rope_at(&mut q[t * d_model..(t + 1) * d_model], t);
            self.apply_rope_at(&mut k[t * d_model..(t + 1) * d_model], t);
        }
        let scale = 1.0f32 / (self.head_dim as f32).sqrt();
        let mut ctx = vec![0.0f32; seq_len * d_model];
        let mut scores = Vec::with_capacity(seq_len);
        for h in 0..self.n_heads {
            let h_off = h * self.head_dim;
            for qi in 0..seq_len {
                scores.clear();
                let q_row = &q[qi * d_model + h_off..qi * d_model + h_off + self.head_dim];
                for ki in 0..=qi {
                    let k_row = &k[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                    scores.push(dot_f32(q_row, k_row) * scale);
                }
                softmax_inplace(&mut scores);
                let out_row = &mut ctx[qi * d_model + h_off..qi * d_model + h_off + self.head_dim];
                for ki in 0..=qi {
                    let w = scores[ki];
                    let v_row = &v[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                    for d in 0..self.head_dim {
                        out_row[d] += w * v_row[d];
                    }
                }
            }
        }
        self.out_proj.forward(&ctx, seq_len)
    }

    fn forward_causal_cached(
        &self,
        x_new: &[f32],
        start_pos: usize,
        new_len: usize,
        k_cache: &mut Vec<f32>,
        v_cache: &mut Vec<f32>,
    ) -> Vec<f32> {
        let d_model = self.n_heads * self.head_dim;
        let mut q = self.q_proj.forward(x_new, new_len);
        let mut k_new = self.k_proj.forward(x_new, new_len);
        let v_new = self.v_proj.forward(x_new, new_len);
        for idx in 0..new_len {
            let pos = start_pos + idx;
            self.apply_rope_at(&mut q[idx * d_model..(idx + 1) * d_model], pos);
            self.apply_rope_at(&mut k_new[idx * d_model..(idx + 1) * d_model], pos);
        }
        k_cache.extend_from_slice(&k_new);
        v_cache.extend_from_slice(&v_new);
        let total_k = start_pos + new_len;
        let scale = 1.0f32 / (self.head_dim as f32).sqrt();
        let mut ctx = vec![0.0f32; new_len * d_model];
        let mut scores = Vec::with_capacity(total_k);
        for h in 0..self.n_heads {
            let h_off = h * self.head_dim;
            for qi in 0..new_len {
                let q_pos = start_pos + qi;
                scores.clear();
                let q_row = &q[qi * d_model + h_off..qi * d_model + h_off + self.head_dim];
                for ki in 0..=q_pos {
                    let k_row = &k_cache[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                    scores.push(dot_f32(q_row, k_row) * scale);
                }
                softmax_inplace(&mut scores);
                let out_row = &mut ctx[qi * d_model + h_off..qi * d_model + h_off + self.head_dim];
                for ki in 0..=q_pos {
                    let w = scores[ki];
                    let v_row = &v_cache[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                    for d in 0..self.head_dim {
                        out_row[d] += w * v_row[d];
                    }
                }
            }
        }
        self.out_proj.forward(&ctx, new_len)
    }

    /// Cross-attention (`is_causal = false`) for DependencyAwareLayer with q_len = 1.
    fn forward_cross_single(&self, query: &[f32], kv: &[f32], kv_len: usize) -> Vec<f32> {
        let d_model = self.n_heads * self.head_dim;
        let mut q = self.q_proj.forward(query, 1);
        let mut k = self.k_proj.forward(kv, kv_len);
        let v = self.v_proj.forward(kv, kv_len);
        self.apply_rope_at(&mut q, 0);
        for t in 0..kv_len {
            self.apply_rope_at(&mut k[t * d_model..(t + 1) * d_model], t);
        }
        let scale = 1.0f32 / (self.head_dim as f32).sqrt();
        let mut ctx = vec![0.0f32; d_model];
        let mut scores = vec![0.0f32; kv_len];
        for h in 0..self.n_heads {
            let h_off = h * self.head_dim;
            let q_row = &q[h_off..h_off + self.head_dim];
            for ki in 0..kv_len {
                let k_row = &k[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                scores[ki] = dot_f32(q_row, k_row) * scale;
            }
            softmax_inplace(&mut scores);
            let out_row = &mut ctx[h_off..h_off + self.head_dim];
            for ki in 0..kv_len {
                let w = scores[ki];
                let v_row = &v[ki * d_model + h_off..ki * d_model + h_off + self.head_dim];
                for d in 0..self.head_dim {
                    out_row[d] += w * v_row[d];
                }
            }
        }
        self.out_proj.forward(&ctx, 1)
    }
}

struct SwiGluFfn {
    w1: LinearWeights,
    w2: LinearWeights,
    w3: LinearWeights,
}

impl SwiGluFfn {
    fn load(st: &mut SafeTensorsFile, prefix: &str, d_model: usize, ff_dim: usize) -> R<Self> {
        Ok(Self {
            w1: LinearWeights::load(st, &format!("{prefix}.w1"), d_model, ff_dim, false)?,
            w2: LinearWeights::load(st, &format!("{prefix}.w2"), ff_dim, d_model, false)?,
            w3: LinearWeights::load(st, &format!("{prefix}.w3"), d_model, ff_dim, false)?,
        })
    }

    fn forward(&self, x: &[f32], seq: usize) -> Vec<f32> {
        let mut g = self.w1.forward(x, seq);
        let u = self.w3.forward(x, seq);
        for (gv, uv) in g.iter_mut().zip(u.iter()) {
            *gv = silu(*gv) * (*uv);
        }
        self.w2.forward(&g, seq)
    }
}

struct KronosBlock {
    norm1_w: Vec<f32>,
    self_attn: RopeAttention,
    norm2_w: Vec<f32>,
    ffn: SwiGluFfn,
    d_model: usize,
}

impl KronosBlock {
    fn load(st: &mut SafeTensorsFile, prefix: &str, d_model: usize, n_heads: usize, ff_dim: usize) -> R<Self> {
        Ok(Self {
            norm1_w: st.load_vec(&format!("{prefix}.norm1.weight"), &[d_model])?,
            self_attn: RopeAttention::load(st, &format!("{prefix}.self_attn"), d_model, n_heads)?,
            norm2_w: st.load_vec(&format!("{prefix}.norm2.weight"), &[d_model])?,
            ffn: SwiGluFfn::load(st, &format!("{prefix}.ffn"), d_model, ff_dim)?,
            d_model,
        })
    }

    fn forward(&self, x: &mut [f32], seq: usize) {
        let n1 = rms_norm(x, seq, self.d_model, &self.norm1_w, 1e-5);
        let a = self.self_attn.forward_causal(&n1, seq);
        for (xv, av) in x.iter_mut().zip(a.iter()) {
            *xv += *av;
        }
        let n2 = rms_norm(x, seq, self.d_model, &self.norm2_w, 1e-5);
        let f = self.ffn.forward(&n2, seq);
        for (xv, fv) in x.iter_mut().zip(f.iter()) {
            *xv += *fv;
        }
    }

    fn forward_cached(
        &self,
        x_new: &mut [f32],
        start_pos: usize,
        new_len: usize,
        k_cache: &mut Vec<f32>,
        v_cache: &mut Vec<f32>,
    ) {
        let n1 = rms_norm(x_new, new_len, self.d_model, &self.norm1_w, 1e-5);
        let a = self
            .self_attn
            .forward_causal_cached(&n1, start_pos, new_len, k_cache, v_cache);
        for (xv, av) in x_new.iter_mut().zip(a.iter()) {
            *xv += *av;
        }
        let n2 = rms_norm(x_new, new_len, self.d_model, &self.norm2_w, 1e-5);
        let f = self.ffn.forward(&n2, new_len);
        for (xv, fv) in x_new.iter_mut().zip(f.iter()) {
            *xv += *fv;
        }
    }
}

pub struct KronosTokenizer {
    cfg: TokenizerConfig,
    embed: LinearWeights,
    encoder: Vec<KronosBlock>,
    quant_embed: LinearWeights,
    post_quant_embed: LinearWeights,
    decoder: Vec<KronosBlock>,
    head: LinearWeights,
}

impl KronosTokenizer {
    pub fn load(config_path: &Path, weights_path: &Path) -> R<Self> {
        let cfg_text = fs::read_to_string(config_path)
            .map_err(|e| format!("Cannot read {}: {e}", config_path.display()))?;
        let cfg: TokenizerConfig = serde_json::from_str(&cfg_text).map_err(err)?;
        let codebook_dim = cfg.s1_bits + cfg.s2_bits;
        let mut st = SafeTensorsFile::open(weights_path)?;
        let embed = LinearWeights::load(&mut st, "embed", cfg.d_in, cfg.d_model, true)?;
        let mut encoder = Vec::with_capacity(cfg.n_enc_layers - 1);
        for i in 0..(cfg.n_enc_layers - 1) {
            encoder.push(KronosBlock::load(
                &mut st,
                &format!("encoder.{i}"),
                cfg.d_model,
                cfg.n_heads,
                cfg.ff_dim,
            )?);
        }
        let quant_embed = LinearWeights::load(&mut st, "quant_embed", cfg.d_model, codebook_dim, true)?;
        let post_quant_embed = LinearWeights::load(&mut st, "post_quant_embed", codebook_dim, cfg.d_model, true)?;
        let mut decoder = Vec::with_capacity(cfg.n_dec_layers - 1);
        for i in 0..(cfg.n_dec_layers - 1) {
            decoder.push(KronosBlock::load(
                &mut st,
                &format!("decoder.{i}"),
                cfg.d_model,
                cfg.n_heads,
                cfg.ff_dim,
            )?);
        }
        let head = LinearWeights::load(&mut st, "head", cfg.d_model, cfg.d_in, true)?;
        Ok(Self {
            cfg,
            embed,
            encoder,
            quant_embed,
            post_quant_embed,
            decoder,
            head,
        })
    }

    pub fn encode(&self, x_norm: &[f32], seq_len: usize) -> (Vec<usize>, Vec<usize>) {
        let mut z = self.embed.forward(x_norm, seq_len);
        for blk in &self.encoder {
            blk.forward(&mut z, seq_len);
        }
        let q_proj = self.quant_embed.forward(&z, seq_len);
        let codebook_dim = self.cfg.s1_bits + self.cfg.s2_bits;
        let mut s1 = Vec::with_capacity(seq_len);
        let mut s2 = Vec::with_capacity(seq_len);
        for t in 0..seq_len {
            let row = &q_proj[t * codebook_dim..(t + 1) * codebook_dim];
            // F.normalize(row) preserves sign of every entry
            let mut id1 = 0usize;
            for b in 0..self.cfg.s1_bits {
                if row[b] > 0.0 {
                    id1 |= 1 << b;
                }
            }
            let mut id2 = 0usize;
            for b in 0..self.cfg.s2_bits {
                if row[self.cfg.s1_bits + b] > 0.0 {
                    id2 |= 1 << b;
                }
            }
            s1.push(id1);
            s2.push(id2);
        }
        (s1, s2)
    }

    pub fn decode(&self, s1: &[usize], s2: &[usize]) -> Vec<f32> {
        let seq_len = s1.len();
        let codebook_dim = self.cfg.s1_bits + self.cfg.s2_bits;
        let q_scale = 1.0f32 / (codebook_dim as f32).sqrt();
        let mut bits = vec![0.0f32; seq_len * codebook_dim];
        for t in 0..seq_len {
            let row = &mut bits[t * codebook_dim..(t + 1) * codebook_dim];
            for b in 0..self.cfg.s1_bits {
                row[b] = if (s1[t] >> b) & 1 == 1 { q_scale } else { -q_scale };
            }
            for b in 0..self.cfg.s2_bits {
                row[self.cfg.s1_bits + b] = if (s2[t] >> b) & 1 == 1 { q_scale } else { -q_scale };
            }
        }
        let mut z = self.post_quant_embed.forward(&bits, seq_len);
        for blk in &self.decoder {
            blk.forward(&mut z, seq_len);
        }
        self.head.forward(&z, seq_len)
    }
}

pub struct KronosModel {
    cfg: KronosConfig,
    tokenizer: KronosTokenizer,
    emb_s1: Vec<f32>,
    emb_s2: Vec<f32>,
    fusion_proj: LinearWeights,
    minute_embed: Vec<f32>,
    hour_embed: Vec<f32>,
    weekday_embed: Vec<f32>,
    day_embed: Vec<f32>,
    month_embed: Vec<f32>,
    blocks: Vec<KronosBlock>,
    norm_w: Vec<f32>,
    dep_cross_attn: RopeAttention,
    dep_norm_w: Vec<f32>,
    proj_s1: LinearWeights,
    proj_s2: LinearWeights,
}

#[derive(Clone, Copy)]
struct TimeStamp {
    minute: usize,
    hour: usize,
    weekday: usize,
    day: usize,
    month: usize,
}

fn bar_timestamp_et(utc: i64) -> TimeStamp {
    let off = et_offset_secs(utc);
    let dt = DateTime::from_timestamp(utc + off, 0).unwrap_or_default();
    TimeStamp {
        minute: (dt.minute() as usize).min(59),
        hour: (dt.hour() as usize).min(23),
        weekday: (dt.weekday().num_days_from_monday() as usize).min(6),
        day: (dt.day() as usize).clamp(1, 31),
        month: (dt.month() as usize).clamp(1, 12),
    }
}

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e3779b97f4a7c15 } else { seed })
    }
    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^= z >> 31;
        ((z >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

fn sample_top_p(logits: &[f32], temp: f32, top_p: f32, rng: &mut Rng) -> usize {
    let mut scaled: Vec<(usize, f32)> = logits
        .iter()
        .enumerate()
        .map(|(i, &v)| (i, v / temp.max(1e-4)))
        .collect();
    scaled.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max_l = scaled[0].1;
    let mut probs: Vec<(usize, f32)> = scaled
        .into_iter()
        .map(|(i, l)| (i, (l - max_l).exp()))
        .collect();
    let sum: f32 = probs.iter().map(|p| p.1).sum();
    if sum <= 0.0 || !sum.is_finite() {
        return probs[0].0;
    }
    for p in &mut probs {
        p.1 /= sum;
    }
    // Keep smallest prefix with cumulative probability >= top_p (always at least 1 token)
    let mut cum = 0.0f32;
    let mut keep = probs.len();
    for (idx, &(_, pr)) in probs.iter().enumerate() {
        cum += pr;
        if cum > top_p && idx >= 1 {
            keep = idx + 1;
            break;
        }
    }
    probs.truncate(keep);
    let kept_sum: f32 = probs.iter().map(|p| p.1).sum();
    let u = rng.next_f64() as f32 * kept_sum;
    let mut acc = 0.0f32;
    for &(id, pr) in &probs {
        acc += pr;
        if acc >= u {
            return id;
        }
    }
    probs[0].0
}

impl KronosModel {
    pub fn load(
        tok_cfg: &Path,
        tok_weights: &Path,
        model_cfg: &Path,
        model_weights: &Path,
    ) -> R<Self> {
        let tokenizer = KronosTokenizer::load(tok_cfg, tok_weights)?;
        let cfg_text = fs::read_to_string(model_cfg)
            .map_err(|e| format!("Cannot read {}: {e}", model_cfg.display()))?;
        let cfg: KronosConfig = serde_json::from_str(&cfg_text).map_err(err)?;
        let v1 = 1usize << cfg.s1_bits;
        let v2 = 1usize << cfg.s2_bits;
        let d = cfg.d_model;
        let mut st = SafeTensorsFile::open(model_weights)?;
        let emb_s1 = st.load_vec("embedding.emb_s1.weight", &[v1, d])?;
        let emb_s2 = st.load_vec("embedding.emb_s2.weight", &[v2, d])?;
        let fusion_proj = LinearWeights::load(&mut st, "embedding.fusion_proj", d * 2, d, true)?;
        let minute_embed = st.load_vec("time_emb.minute_embed.weight", &[60, d])?;
        let hour_embed = st.load_vec("time_emb.hour_embed.weight", &[24, d])?;
        let weekday_embed = st.load_vec("time_emb.weekday_embed.weight", &[7, d])?;
        let day_embed = st.load_vec("time_emb.day_embed.weight", &[32, d])?;
        let month_embed = st.load_vec("time_emb.month_embed.weight", &[13, d])?;
        let mut blocks = Vec::with_capacity(cfg.n_layers);
        for i in 0..cfg.n_layers {
            blocks.push(KronosBlock::load(
                &mut st,
                &format!("transformer.{i}"),
                d,
                cfg.n_heads,
                cfg.ff_dim,
            )?);
        }
        let norm_w = st.load_vec("norm.weight", &[d])?;
        // DependencyAwareLayer defaults to n_heads=4 in Kronos
        let dep_cross_attn = RopeAttention::load(&mut st, "dep_layer.cross_attn", d, 4)?;
        let dep_norm_w = st.load_vec("dep_layer.norm.weight", &[d])?;
        let proj_s1 = LinearWeights::load(&mut st, "head.proj_s1", d, v1, true)?;
        let proj_s2 = LinearWeights::load(&mut st, "head.proj_s2", d, v2, true)?;
        Ok(Self {
            cfg,
            tokenizer,
            emb_s1,
            emb_s2,
            fusion_proj,
            minute_embed,
            hour_embed,
            weekday_embed,
            day_embed,
            month_embed,
            blocks,
            norm_w,
            dep_cross_attn,
            dep_norm_w,
            proj_s1,
            proj_s2,
        })
    }

    fn embed_tokens(&self, s1: &[usize], s2: &[usize], stamps: &[TimeStamp]) -> Vec<f32> {
        let seq = s1.len();
        let d = self.cfg.d_model;
        let sqrt_d = (d as f32).sqrt();
        let mut cat = Vec::with_capacity(seq * d * 2);
        for i in 0..seq {
            let e1 = &self.emb_s1[s1[i] * d..(s1[i] + 1) * d];
            let e2 = &self.emb_s2[s2[i] * d..(s2[i] + 1) * d];
            for &v in e1 {
                cat.push(v * sqrt_d);
            }
            for &v in e2 {
                cat.push(v * sqrt_d);
            }
        }
        let mut x = self.fusion_proj.forward(&cat, seq);
        for (i, ts) in stamps.iter().enumerate() {
            let row = &mut x[i * d..(i + 1) * d];
            let m_row = &self.minute_embed[ts.minute * d..(ts.minute + 1) * d];
            let h_row = &self.hour_embed[ts.hour * d..(ts.hour + 1) * d];
            let w_row = &self.weekday_embed[ts.weekday * d..(ts.weekday + 1) * d];
            let d_row = &self.day_embed[ts.day * d..(ts.day + 1) * d];
            let mo_row = &self.month_embed[ts.month * d..(ts.month + 1) * d];
            for j in 0..d {
                row[j] += m_row[j] + h_row[j] + w_row[j] + d_row[j] + mo_row[j];
            }
        }
        x
    }

    /// Runs Kronos-small autoregressively on OHLCV bars for `pred_len` sessions
    /// across `sample_count` seeded trajectories to obtain mean forecast and sample dispersion.
    pub fn predict_bars(
        &self,
        bars: &[OhlcvBar],
        pred_len: usize,
        sample_count: usize,
        seed: u64,
    ) -> R<KronosForecast> {
        if bars.len() < 16 || pred_len == 0 || pred_len > 32 || sample_count == 0 {
            return Err("Kronos requires at least 16 OHLCV bars and valid pred_len/sample_count".into());
        }
        let max_ctx = 512usize.saturating_sub(pred_len);
        let ctx = if bars.len() > max_ctx {
            &bars[bars.len() - max_ctx..]
        } else {
            bars
        };
        let n_ctx = ctx.len();
        let close_now = ctx.last().unwrap().close;
        if !close_now.is_finite() || close_now <= 0.0 {
            return Err("Invalid latest close price for Kronos".into());
        }

        let mut raw = vec![0.0f32; n_ctx * 6];
        let mut x_stamps = Vec::with_capacity(n_ctx);
        for (i, b) in ctx.iter().enumerate() {
            if ![b.open, b.high, b.low, b.close, b.volume]
                .iter()
                .all(|v| v.is_finite())
                || b.close <= 0.0
            {
                return Err("Nonfinite or nonpositive bar in Kronos context".into());
            }
            let typ = 0.25 * (b.open + b.high + b.low + b.close);
            let amt = b.amount.unwrap_or_else(|| b.volume.max(0.0) * typ);
            raw[i * 6] = b.open as f32;
            raw[i * 6 + 1] = b.high as f32;
            raw[i * 6 + 2] = b.low as f32;
            raw[i * 6 + 3] = b.close as f32;
            raw[i * 6 + 4] = b.volume.max(0.0) as f32;
            raw[i * 6 + 5] = amt.max(0.0) as f32;
            x_stamps.push(bar_timestamp_et(b.at));
        }

        let cal = SessionCalendar::default();
        let last_at = ctx.last().unwrap().at;
        let mut y_stamps = Vec::with_capacity(pred_len);
        for h in 1..=pred_len {
            let fut_at = cal
                .target_exit(last_at, h)
                .map_or(last_at + (h as i64) * 86400, |te| te.target_utc);
            y_stamps.push(bar_timestamp_et(fut_at));
        }

        // Per-feature population mean/std over context window, clipped to [-5, 5]
        let mut x_mean = [0.0f64; 6];
        let mut x_std = [0.0f64; 6];
        for c in 0..6 {
            let mut s = 0.0f64;
            for i in 0..n_ctx {
                s += f64::from(raw[i * 6 + c]);
            }
            x_mean[c] = s / n_ctx as f64;
            let mut sq = 0.0f64;
            for i in 0..n_ctx {
                let d = f64::from(raw[i * 6 + c]) - x_mean[c];
                sq += d * d;
            }
            x_std[c] = (sq / n_ctx as f64).sqrt();
        }
        let mut x_norm = vec![0.0f32; n_ctx * 6];
        for i in 0..n_ctx {
            for c in 0..6 {
                let v = (f64::from(raw[i * 6 + c]) - x_mean[c]) / (x_std[c] + 1e-5);
                x_norm[i * 6 + c] = (v.clamp(-5.0, 5.0)) as f32;
            }
        }

        let (ctx_s1, ctx_s2) = self.tokenizer.encode(&x_norm, n_ctx);

        // Prefill transformer KV caches on ctx_s1/ctx_s2 once (identical across samples)
        let d = self.cfg.d_model;
        let mut prefill_hidden = self.embed_tokens(&ctx_s1, &ctx_s2, &x_stamps);
        let mut base_k: Vec<Vec<f32>> = vec![Vec::new(); self.cfg.n_layers];
        let mut base_v: Vec<Vec<f32>> = vec![Vec::new(); self.cfg.n_layers];
        for (l, blk) in self.blocks.iter().enumerate() {
            blk.forward_cached(&mut prefill_hidden, 0, n_ctx, &mut base_k[l], &mut base_v[l]);
        }
        let base_normed = rms_norm(&prefill_hidden, n_ctx, d, &self.norm_w, 1e-5);

        let mut traj_closes = Vec::with_capacity(sample_count);
        for s_idx in 0..sample_count {
            let mut rng = Rng::new(seed.wrapping_add(s_idx as u64 * 1_000_003));
            let mut k_cache = base_k.clone();
            let mut v_cache = base_v.clone();
            let mut ctx_hist = base_normed.clone();
            let mut full_s1 = ctx_s1.clone();
            let mut full_s2 = ctx_s2.clone();

            for step in 0..pred_len {
                let cur_len = n_ctx + step;
                let last_hidden = &ctx_hist[(cur_len - 1) * d..cur_len * d];
                let s1_logits = self.proj_s1.forward(last_hidden, 1);
                let next_s1 = sample_top_p(&s1_logits, 1.0, 0.99, &mut rng);

                let sib = &self.emb_s1[next_s1 * d..(next_s1 + 1) * d];
                let attn_out = self.dep_cross_attn.forward_cross_single(sib, &ctx_hist, cur_len);
                let mut added = vec![0.0f32; d];
                for j in 0..d {
                    added[j] = last_hidden[j] + attn_out[j];
                }
                let dep_hidden = rms_norm(&added, 1, d, &self.dep_norm_w, 1e-5);
                let s2_logits = self.proj_s2.forward(&dep_hidden, 1);
                let next_s2 = sample_top_p(&s2_logits, 1.0, 0.99, &mut rng);

                full_s1.push(next_s1);
                full_s2.push(next_s2);

                if step + 1 < pred_len {
                    let mut step_h = self.embed_tokens(&[next_s1], &[next_s2], &[y_stamps[step]]);
                    for (l, blk) in self.blocks.iter().enumerate() {
                        blk.forward_cached(&mut step_h, cur_len, 1, &mut k_cache[l], &mut v_cache[l]);
                    }
                    let step_norm = rms_norm(&step_h, 1, d, &self.norm_w, 1e-5);
                    ctx_hist.extend_from_slice(&step_norm);
                }
            }

            let decoded = self.tokenizer.decode(&full_s1, &full_s2);
            let last_step = n_ctx + pred_len - 1;
            let norm_close = f64::from(decoded[last_step * 6 + 3]);
            let pred_c = (norm_close * (x_std[3] + 1e-5) + x_mean[3]).max(1e-4);
            traj_closes.push(pred_c);
        }

        traj_closes.sort_by(f64::total_cmp);
        let pred_close = traj_closes.iter().sum::<f64>() / traj_closes.len() as f64;
        let q_low_close = traj_closes[0];
        let q_high_close = *traj_closes.last().unwrap();
        let var = traj_closes
            .iter()
            .map(|c| (c - pred_close).powi(2))
            .sum::<f64>()
            / traj_closes.len().max(1) as f64;
        let sample_std = var.sqrt();
        let pred_return = pred_close / close_now - 1.0;
        let r_hat_h = (pred_close / close_now).ln();
        let sigma_ret = (sample_std / close_now).max((q_high_close / q_low_close).ln() / 4.0);
        let sigma_h = (sigma_ret / (pred_len as f64).sqrt()).max(1e-4);

        Ok(KronosForecast {
            close_now,
            pred_close,
            q_low_close,
            q_high_close,
            pred_return,
            r_hat_h,
            sigma_h,
            sample_std,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kronos_loads_and_predicts_real_weights() {
        let tok_cfg = Path::new("Models/Kronos-Tokenizer-base/config.json");
        let tok_w = Path::new("Models/Kronos-Tokenizer-base/model.safetensors");
        let m_cfg = Path::new("Models/Kronos-small.config.json");
        let m_w = Path::new("Models/Kronos-small.safetensors");
        if !tok_cfg.is_file() || !tok_w.is_file() || !m_cfg.is_file() || !m_w.is_file() {
            return;
        }
        let model = KronosModel::load(tok_cfg, tok_w, m_cfg, m_w).unwrap();
        let base_t = 1_760_000_000i64;
        let bars: Vec<OhlcvBar> = (0..40)
            .map(|i| {
                let c = 50.0 + (i as f64) * 0.15 + (i as f64 * 0.4).sin() * 0.3;
                OhlcvBar {
                    at: base_t + (i as i64) * 86400,
                    open: c - 0.1,
                    high: c + 0.3,
                    low: c - 0.3,
                    close: c,
                    volume: 1_000_000.0 + (i as f64) * 5_000.0,
                    amount: None,
                }
            })
            .collect();
        let fc = model.predict_bars(&bars, 3, 3, 2027).unwrap();
        assert!(fc.pred_close.is_finite() && fc.pred_close > 10.0 && fc.pred_close < 200.0);
        assert!(fc.q_low_close <= fc.pred_close && fc.pred_close <= fc.q_high_close);
        assert!(fc.sigma_h > 0.0 && fc.r_hat_h.is_finite());
    }
}
