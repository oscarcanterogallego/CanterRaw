//! Computational RAW/raster stacking (Live ND, Live Composite, Noise Stack)
//! and Olympus-inspired local tone compression styles (HDR1 / HDR2).

use super::alignment::{warp, Registration};
use super::pyramid::Plane;
use super::raw_loader::validate_raw_dimensions;
use anyhow::{ensure, Result};
use rayon::prelude::*;

/// Tone-mapping preset applied to a merged HDR master while keeping it
/// editable in linear working Rec.2020.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HdrStyle {
    /// Pure linear scene radiance (standard HDR merge).
    #[default]
    Linear,
    /// Olympus-inspired HDR1: natural shadow recovery and gentle local contrast.
    Natural,
    /// Olympus-inspired HDR2: strong dynamic-range compression and punchy contrast.
    Intense,
}

/// Multi-frame computational stacking modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputationalMode {
    /// Linear average simulating an optical ND filter (silky water / clouds).
    LiveNd,
    /// Lighten-by-luminance composite (star trails, lightning, light painting).
    LiveComposite,
    /// Min/max-trimmed mean removing high-ISO noise, hot pixels and passing trails.
    NoiseStack,
}

/// Applies an Olympus-inspired HDR1 (Natural) or HDR2 (Intense) multi-scale
/// tone compression in place on linear working Rec.2020 `rgb`.
pub fn apply_hdr_style(width: u32, height: u32, rgb: &mut [f32], style: HdrStyle) {
    let (base_compress, detail_boost, sat_boost, shadow_lift) = match style {
        HdrStyle::Linear => return,
        HdrStyle::Natural => (0.72f32, 1.12f32, 1.07f32, 0.14f32),
        HdrStyle::Intense => (0.50f32, 1.32f32, 1.18f32, 0.28f32),
    };
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgb.len() != w * h * 3 {
        return;
    }

    const EPS: f32 = 1e-4;
    const PIVOT: f32 = -2.473_931_2; // log2(0.18) middle grey

    let log_luma: Vec<f32> = rgb
        .par_chunks_exact(3)
        .map(|p| {
            let y = (0.2627 * p[0].max(0.0) + 0.6780 * p[1].max(0.0) + 0.0593 * p[2].max(0.0))
                .max(0.0);
            (y + EPS).log2()
        })
        .collect();

    let mut base = Plane {
        width: w,
        height: h,
        data: log_luma.clone(),
    };
    let mut sizes = Vec::new();
    while base.width.min(base.height) >= 32 && sizes.len() < 4 {
        sizes.push((base.width, base.height));
        base = base.reduce();
    }
    base = base.blur5();
    for (target_w, target_h) in sizes.into_iter().rev() {
        base = base.expand(target_w, target_h);
    }

    rgb.par_chunks_exact_mut(3)
        .zip(log_luma.par_iter().zip(base.data.par_iter()))
        .for_each(|(p, (&orig_log, &base_log))| {
            let detail = orig_log - base_log;
            let compressed_base = PIVOT + (base_log - PIVOT) * base_compress + shadow_lift;
            let new_log = compressed_base + detail * detail_boost;
            let gain = (new_log - orig_log).clamp(-4.0, 4.0).exp2();

            let r = (p[0] * gain).max(0.0);
            let g = (p[1] * gain).max(0.0);
            let b = (p[2] * gain).max(0.0);
            let y = (0.2627 * r + 0.6780 * g + 0.0593 * b).max(0.0);
            p[0] = (y + (r - y) * sat_boost).max(0.0);
            p[1] = (y + (g - y) * sat_boost).max(0.0);
            p[2] = (y + (b - y) * sat_boost).max(0.0);
        });
}

enum StackBuffer {
    LiveNd {
        sum: Vec<[f32; 3]>,
        count: Vec<u32>,
    },
    LiveComposite {
        rgb: Vec<[f32; 3]>,
        max_luma: Vec<f32>,
    },
    NoiseStack {
        sum: Vec<[f32; 3]>,
        min: Vec<[f32; 3]>,
        max: Vec<[f32; 3]>,
        count: Vec<u32>,
    },
}

/// Streaming computational stack accumulator on the reference frame's pixel grid.
pub struct ComputationalStack {
    width: usize,
    height: usize,
    buffer: StackBuffer,
    frames: usize,
}

impl ComputationalStack {
    pub fn new(width: u32, height: u32, mode: ComputationalMode) -> Result<Self> {
        let count = validate_raw_dimensions(width, height)?;
        let buffer = match mode {
            ComputationalMode::LiveNd => StackBuffer::LiveNd {
                sum: vec![[0.0; 3]; count],
                count: vec![0; count],
            },
            ComputationalMode::LiveComposite => StackBuffer::LiveComposite {
                rgb: vec![[0.0; 3]; count],
                max_luma: vec![f32::NEG_INFINITY; count],
            },
            ComputationalMode::NoiseStack => StackBuffer::NoiseStack {
                sum: vec![[0.0; 3]; count],
                min: vec![[0.0; 3]; count],
                max: vec![[0.0; 3]; count],
                count: vec![0; count],
            },
        };
        Ok(Self {
            width: width as usize,
            height: height as usize,
            buffer,
            frames: 0,
        })
    }

    pub fn add(&mut self, rgb: &[f32], registration: Registration) -> Result<()> {
        let pixels = self.width * self.height;
        ensure!(
            rgb.len() == pixels * 3,
            "Stack frame dimensions do not match"
        );
        ensure!(
            registration.alignment.is_finite()
                && registration.gain.is_finite()
                && registration.gain > 0.0,
            "Invalid stack alignment"
        );
        ensure!(
            rgb.par_iter().all(|v| v.is_finite()),
            "Stack frame contains NaN or infinity"
        );

        let warped = warp(self.width, self.height, rgb, registration.alignment, None);
        let inv_gain = 1.0 / registration.gain;

        match &mut self.buffer {
            StackBuffer::LiveNd { sum, count } => {
                sum.par_iter_mut()
                    .zip(count.par_iter_mut())
                    .zip(warped.rgb.par_iter().zip(warped.covered.par_iter()))
                    .for_each(|((s, cnt), (px, &covered))| {
                        if covered {
                            for c in 0..3 {
                                s[c] += px[c] * inv_gain;
                            }
                            *cnt += 1;
                        }
                    });
            }
            StackBuffer::LiveComposite {
                rgb: best_rgb,
                max_luma,
            } => {
                best_rgb
                    .par_iter_mut()
                    .zip(max_luma.par_iter_mut())
                    .zip(warped.rgb.par_iter().zip(warped.covered.par_iter()))
                    .for_each(|((dst, best), (px, &covered))| {
                        if covered {
                            let val = px.map(|v| v * inv_gain);
                            let luma = (val[0] + 2.0 * val[1] + val[2]) * 0.25;
                            if luma > *best {
                                *best = luma;
                                *dst = val;
                            }
                        }
                    });
            }
            StackBuffer::NoiseStack {
                sum,
                min,
                max,
                count,
            } => {
                sum.par_iter_mut()
                    .zip(min.par_iter_mut())
                    .zip(max.par_iter_mut().zip(count.par_iter_mut()))
                    .zip(warped.rgb.par_iter().zip(warped.covered.par_iter()))
                    .for_each(|(((s, mn), (mx, cnt)), (px, &covered))| {
                        if covered {
                            let val = px.map(|v| v * inv_gain);
                            if *cnt == 0 {
                                *s = val;
                                *mn = val;
                                *mx = val;
                                *cnt = 1;
                            } else {
                                for c in 0..3 {
                                    s[c] += val[c];
                                    mn[c] = mn[c].min(val[c]);
                                    mx[c] = mx[c].max(val[c]);
                                }
                                *cnt += 1;
                            }
                        }
                    });
            }
        }
        self.frames += 1;
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<f32>> {
        ensure!(self.frames > 0, "Computational stack is empty");
        let rgb: Vec<f32> = match self.buffer {
            StackBuffer::LiveNd { sum, count } => sum
                .into_par_iter()
                .zip(count.into_par_iter())
                .flat_map_iter(|(s, cnt)| {
                    let inv = if cnt > 0 { 1.0 / cnt as f32 } else { 0.0 };
                    s.map(|v| v * inv)
                })
                .collect(),
            StackBuffer::LiveComposite { rgb, max_luma } => rgb
                .into_par_iter()
                .zip(max_luma.into_par_iter())
                .flat_map_iter(|(px, luma)| if luma.is_finite() { px } else { [0.0; 3] })
                .collect(),
            StackBuffer::NoiseStack {
                sum,
                min,
                max,
                count,
            } => sum
                .into_par_iter()
                .zip(min.into_par_iter())
                .zip(max.into_par_iter().zip(count.into_par_iter()))
                .flat_map_iter(|((s, mn), (mx, cnt))| {
                    if cnt >= 4 {
                        let inv = 1.0 / (cnt - 2) as f32;
                        std::array::from_fn::<f32, 3, _>(|c| (s[c] - mn[c] - mx[c]) * inv)
                    } else if cnt > 0 {
                        let inv = 1.0 / cnt as f32;
                        s.map(|v| v * inv)
                    } else {
                        [0.0; 3]
                    }
                })
                .collect(),
        };
        ensure!(
            rgb.par_iter().all(|v| v.is_finite()),
            "Computational stack exceeded floating-point range"
        );
        Ok(rgb)
    }
}