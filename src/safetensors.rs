//! Minimal, bounds-checked safetensors loader and f32 tensor primitives.
//! Supports F32, F16, BF16, and I64 tensors without external dependencies.
use crate::{engine::R, store::err};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Deserialize)]
struct TensorMeta {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [u64; 2],
}

#[allow(dead_code)]
pub struct TensorF32 {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

pub struct SafeTensorsFile {
    file: File,
    data_base: u64,
    file_len: u64,
    tensors: BTreeMap<String, TensorMeta>,
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x3ff);
    let out_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut m = frac;
            let mut e = 127 - 14;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 0x1f {
        sign | (0xff << 23) | (frac << 13)
    } else {
        sign | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(out_bits)
}

impl SafeTensorsFile {
    pub fn open(path: &Path) -> R<Self> {
        let mut file = File::open(path)
            .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
        let file_len = file.metadata().map_err(err)?.len();
        if file_len < 8 {
            return Err(format!("Truncated safetensors file: {}", path.display()));
        }
        let mut len_buf = [0u8; 8];
        file.read_exact(&mut len_buf).map_err(err)?;
        let header_len = u64::from_le_bytes(len_buf);
        if header_len == 0 || header_len > 32 * 1024 * 1024 || 8 + header_len > file_len {
            return Err(format!("Invalid safetensors header length in {}", path.display()));
        }
        let mut hdr_bytes = vec![0u8; header_len as usize];
        file.read_exact(&mut hdr_bytes).map_err(err)?;
        let raw_map: BTreeMap<String, serde_json::Value> =
            serde_json::from_slice(&hdr_bytes).map_err(err)?;
        let mut tensors = BTreeMap::new();
        for (k, v) in raw_map {
            if k == "__metadata__" {
                continue;
            }
            let meta: TensorMeta = serde_json::from_value(v).map_err(err)?;
            tensors.insert(k, meta);
        }
        Ok(Self {
            file,
            data_base: 8 + header_len,
            file_len,
            tensors,
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }

    fn read_raw(&mut self, name: &str) -> R<(String, Vec<usize>, Vec<u8>)> {
        let meta = self
            .tensors
            .get(name)
            .ok_or_else(|| format!("Missing tensor {name}"))?;
        let [start, end] = meta.data_offsets;
        if end < start || self.data_base + end > self.file_len {
            return Err(format!("Out-of-bounds tensor offsets for {name}"));
        }
        let byte_len = (end - start) as usize;
        let numel: usize = meta.shape.iter().copied().try_fold(1usize, |a, b| a.checked_mul(b))
            .ok_or_else(|| format!("Shape overflow for {name}"))?;
        let elem_bytes = match meta.dtype.as_str() {
            "F32" | "I32" => 4usize,
            "F16" | "BF16" => 2usize,
            "I64" => 8usize,
            other => return Err(format!("Unsupported dtype {other} for {name}")),
        };
        if byte_len != numel * elem_bytes {
            return Err(format!("Byte length mismatch for tensor {name}"));
        }
        self.file
            .seek(SeekFrom::Start(self.data_base + start))
            .map_err(err)?;
        let mut buf = vec![0u8; byte_len];
        self.file.read_exact(&mut buf).map_err(err)?;
        Ok((meta.dtype.clone(), meta.shape.clone(), buf))
    }

    pub fn load_f32(&mut self, name: &str, expected_shape: &[usize]) -> R<TensorF32> {
        let (dtype, shape, buf) = self.read_raw(name)?;
        if !expected_shape.is_empty() && shape != expected_shape {
            return Err(format!(
                "Unexpected shape for {name}: got {shape:?}, expected {expected_shape:?}"
            ));
        }
        let data = match dtype.as_str() {
            "F32" => buf
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
            "BF16" => buf
                .chunks_exact(2)
                .map(|c| f32::from_bits(u32::from(u16::from_le_bytes([c[0], c[1]])) << 16))
                .collect(),
            "F16" => buf
                .chunks_exact(2)
                .map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]])))
                .collect(),
            other => return Err(format!("Expected float tensor for {name}, found {other}")),
        };
        Ok(TensorF32 { shape, data })
    }

    pub fn load_vec(&mut self, name: &str, expected_shape: &[usize]) -> R<Vec<f32>> {
        Ok(self.load_f32(name, expected_shape)?.data)
    }
}

/// Fast dot product with 8-way unrolling so LLVM emits vector FMAs cleanly.
#[inline]
pub fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let n = a.len();
    let chunks = n / 8;
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut s4 = 0.0f32;
    let mut s5 = 0.0f32;
    let mut s6 = 0.0f32;
    let mut s7 = 0.0f32;
    for i in 0..chunks {
        let idx = i * 8;
        s0 += a[idx] * b[idx];
        s1 += a[idx + 1] * b[idx + 1];
        s2 += a[idx + 2] * b[idx + 2];
        s3 += a[idx + 3] * b[idx + 3];
        s4 += a[idx + 4] * b[idx + 4];
        s5 += a[idx + 5] * b[idx + 5];
        s6 += a[idx + 6] * b[idx + 6];
        s7 += a[idx + 7] * b[idx + 7];
    }
    let mut tail = (s0 + s1) + (s2 + s3) + (s4 + s5) + (s6 + s7);
    for i in (chunks * 8)..n {
        tail += a[i] * b[i];
    }
    tail
}

/// Computes `Y[m, n] = X[m, k] @ W[n, k]^T + bias[n]`.
pub fn linear(
    x: &[f32],
    m: usize,
    k: usize,
    w: &[f32],
    n: usize,
    bias: Option<&[f32]>,
) -> Vec<f32> {
    debug_assert_eq!(x.len(), m * k);
    debug_assert_eq!(w.len(), n * k);
    let mut out = vec![0.0f32; m * n];
    for row in 0..m {
        let xr = &x[row * k..(row + 1) * k];
        let orow = &mut out[row * n..(row + 1) * n];
        let mut col = 0;
        while col + 4 <= n {
            let w0 = &w[col * k..(col + 1) * k];
            let w1 = &w[(col + 1) * k..(col + 2) * k];
            let w2 = &w[(col + 2) * k..(col + 3) * k];
            let w3 = &w[(col + 3) * k..(col + 4) * k];
            let (mut a0, mut a1, mut a2, mut a3) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let mut j = 0;
            while j + 4 <= k {
                let x0 = xr[j];
                let x1 = xr[j + 1];
                let x2 = xr[j + 2];
                let x3 = xr[j + 3];
                a0 += x0 * w0[j] + x1 * w0[j + 1] + x2 * w0[j + 2] + x3 * w0[j + 3];
                a1 += x0 * w1[j] + x1 * w1[j + 1] + x2 * w1[j + 2] + x3 * w1[j + 3];
                a2 += x0 * w2[j] + x1 * w2[j + 1] + x2 * w2[j + 2] + x3 * w2[j + 3];
                a3 += x0 * w3[j] + x1 * w3[j + 1] + x2 * w3[j + 2] + x3 * w3[j + 3];
                j += 4;
            }
            while j < k {
                let xj = xr[j];
                a0 += xj * w0[j];
                a1 += xj * w1[j];
                a2 += xj * w2[j];
                a3 += xj * w3[j];
                j += 1;
            }
            if let Some(b) = bias {
                a0 += b[col];
                a1 += b[col + 1];
                a2 += b[col + 2];
                a3 += b[col + 3];
            }
            orow[col] = a0;
            orow[col + 1] = a1;
            orow[col + 2] = a2;
            orow[col + 3] = a3;
            col += 4;
        }
        while col < n {
            let mut sum = dot_f32(xr, &w[col * k..(col + 1) * k]);
            if let Some(b) = bias {
                sum += b[col];
            }
            orow[col] = sum;
            col += 1;
        }
    }
    out
}

/// RMS normalization along the last dimension: `x * rsqrt(mean(x^2) + eps) * weight`.
pub fn rms_norm(x: &[f32], seq: usize, dim: usize, weight: &[f32], eps: f32) -> Vec<f32> {
    debug_assert_eq!(x.len(), seq * dim);
    debug_assert_eq!(weight.len(), dim);
    let mut out = vec![0.0f32; seq * dim];
    for t in 0..seq {
        let xr = &x[t * dim..(t + 1) * dim];
        let orow = &mut out[t * dim..(t + 1) * dim];
        let mean_sq = xr.iter().map(|v| v * v).sum::<f32>() / dim as f32;
        let inv = 1.0f32 / (mean_sq + eps).sqrt();
        for i in 0..dim {
            orow[i] = xr[i] * inv * weight[i];
        }
    }
    out
}

pub fn softmax_inplace(v: &mut [f32]) {
    if v.is_empty() {
        return;
    }
    let max_val = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0f32;
    for x in v.iter_mut() {
        let e = (*x - max_val).exp();
        *x = e;
        sum += e;
    }
    let inv = if sum > 0.0 { 1.0 / sum } else { 0.0 };
    for x in v.iter_mut() {
        *x *= inv;
    }
}

#[inline]
pub fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_and_rmsnorm_match_reference() {
        let x = vec![1.0, 2.0, 3.0, 4.0, -1.0, 0.5];
        let w = vec![
            1.0, 0.0, -1.0,
            0.5, 2.0, 0.0,
            0.0, 1.0, 1.0,
            -1.0, 1.0, 0.0,
            2.0, 2.0, 2.0,
        ];
        let b = vec![0.1, -0.2, 0.3, 0.4, -0.5];
        let y = linear(&x, 2, 3, &w, 5, Some(&b));
        assert!((y[0] - (1.0 - 3.0 + 0.1)).abs() < 1e-5);
        assert!((y[1] - (0.5 + 4.0 - 0.2)).abs() < 1e-5);
        assert!((y[4] - (12.0 - 0.5)).abs() < 1e-5);
        assert!((y[9] - (7.0 - 0.5)).abs() < 1e-5);

        let rn = rms_norm(&[3.0, 4.0], 1, 2, &[2.0, 0.5], 1e-6);
        let rms = ((9.0f32 + 16.0) / 2.0 + 1e-6).sqrt();
        assert!((rn[0] - (3.0 / rms) * 2.0).abs() < 1e-5);
        assert!((rn[1] - (4.0 / rms) * 0.5).abs() < 1e-5);
    }
}
