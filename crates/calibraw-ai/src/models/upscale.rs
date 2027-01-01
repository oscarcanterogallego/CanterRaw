//! Restauracion fiel y superresolucion local con RealPLKSR (MSSIM-pretrain, sin GAN).

use crate::config::model_root;
use crate::placement::create_standalone_cpu_session;
use crate::registry::artifact::{ensure_artifact, DownloadOptions, ModelArtifact};
use anyhow::{bail, Context, Result};
use image::{imageops::FilterType, Rgb, RgbImage};
use ort::value::Tensor;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const REALPLKSR_X2: ModelArtifact = ModelArtifact {
    name: "RealPLKSR x2 (fiel)",
    url: Some("https://huggingface.co/darktable-org/upscale-realplksr-onnx/resolve/0bb636eeeed5fffd256571c3cc440d9fdf62467e/onnx/model_x2.onnx"),
    sha256: "d7abb65092f3808d3aa255ffdab42b1d672883915d90adbdd321204168b9f293",
    bytes: 29_627_920,
    cache_filename: "model_x2.onnx",
};

const REALPLKSR_X4: ModelArtifact = ModelArtifact {
    name: "RealPLKSR x4 (fiel)",
    url: Some("https://huggingface.co/darktable-org/upscale-realplksr-onnx/resolve/0bb636eeeed5fffd256571c3cc440d9fdf62467e/onnx/model_x4.onnx"),
    sha256: "8ce692652494e2e5c31e1f7c7ab61eb084e9a450cde727a374f5d6746cfe054b",
    bytes: 29_711_010,
    cache_filename: "model_x4.onnx",
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpscaleMode {
    Restore1x,
    #[default]
    Upscale2x,
    Upscale4x,
}

impl UpscaleMode {
    pub const ALL: [Self; 3] = [Self::Restore1x, Self::Upscale2x, Self::Upscale4x];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Restore1x => "Restaurar 1x",
            Self::Upscale2x => "Gigapixel x2",
            Self::Upscale4x => "Gigapixel x4",
        }
    }

    pub const fn filename_suffix(self) -> &'static str {
        match self {
            Self::Restore1x => "restaurada1x",
            Self::Upscale2x => "gigapixel2x",
            Self::Upscale4x => "gigapixel4x",
        }
    }

    pub const fn max_input_edge(self) -> u32 {
        match self {
            Self::Restore1x => 4200,
            Self::Upscale2x => 2800,
            Self::Upscale4x => 1600,
        }
    }

    const fn model_scale(self) -> u32 {
        match self {
            Self::Restore1x | Self::Upscale2x => 2,
            Self::Upscale4x => 4,
        }
    }

    const fn tile_input_size(self) -> u32 {
        match self {
            Self::Restore1x | Self::Upscale2x => 512,
            Self::Upscale4x => 256,
        }
    }

    const fn tile_pad(self) -> u32 {
        match self {
            Self::Restore1x | Self::Upscale2x => 24,
            Self::Upscale4x => 16,
        }
    }

    const fn artifact(self) -> ModelArtifact {
        match self {
            Self::Restore1x | Self::Upscale2x => REALPLKSR_X2,
            Self::Upscale4x => REALPLKSR_X4,
        }
    }

    pub fn model_path(self) -> PathBuf {
        model_root().join("realplksr").join(self.artifact().cache_filename)
    }

    pub fn is_model_downloaded(self) -> bool {
        std::fs::metadata(self.model_path())
            .map(|m| m.len() == self.artifact().bytes)
            .unwrap_or(false)
    }
}

#[derive(Clone, Debug)]
pub enum UpscaleProgress {
    Downloading { downloaded: u64, total: u64 },
    LoadingModel,
    Tile { completed: usize, total: usize },
    Blending,
}

fn check_cancelled(cancellation: &AtomicBool) -> Result<()> {
    if cancellation.load(Ordering::Relaxed) {
        bail!("Cancelado por el usuario");
    }
    Ok(())
}

fn reflect_index(mut coord: isize, len: usize) -> usize {
    if len <= 1 { return 0; }
    let max = (len - 1) as isize;
    while coord < 0 || coord > max {
        if coord < 0 { coord = -coord; }
        if coord > max { coord = 2 * max - coord; }
    }
    coord as usize
}

pub fn upscale_rgb_image(
    src: &RgbImage,
    mode: UpscaleMode,
    strength: f32,
    cancellation: &AtomicBool,
    mut on_progress: impl FnMut(UpscaleProgress),
) -> Result<RgbImage> {
    let (src_w, src_h) = src.dimensions();
    anyhow::ensure!(src_w > 0 && src_h > 0, "Imagen vacía");

    let max_edge = mode.max_input_edge();
    if src_w.max(src_h) > max_edge {
        bail!(
            "La imagen mide {}x{} px y supera el límite seguro de {} px para {}. Recorta primero o usa Restaurar 1x / Ruido RAW IA.",
            src_w, src_h, max_edge, mode.label()
        );
    }

    check_cancelled(cancellation)?;
    let artifact = mode.artifact();
    let model_path = mode.model_path();
    let dl_options = DownloadOptions {
        connect_timeout: Duration::from_secs(20),
        response_timeout: Duration::from_secs(60),
        body_timeout: Duration::from_secs(120),
        attempts: 3,
        resume: true,
    };

    ensure_artifact(
        &model_path,
        artifact,
        dl_options,
        |downloaded, total| on_progress(UpscaleProgress::Downloading { downloaded, total }),
        || check_cancelled(cancellation),
    )
    .context("descargar modelo RealPLKSR")?;

    check_cancelled(cancellation)?;
    on_progress(UpscaleProgress::LoadingModel);
    let mut session = create_standalone_cpu_session(&model_path, artifact.name)?;

    let scale = mode.model_scale();
    let tile_in = mode.tile_input_size();
    let tile_out = tile_in * scale;
    let pad = mode.tile_pad();
    let core_in = tile_in - 2 * pad;

    let tiles_x = src_w.div_ceil(core_in);
    let tiles_y = src_h.div_ceil(core_in);
    let total_tiles = (tiles_x as usize) * (tiles_y as usize);

    let upscaled_w = src_w.checked_mul(scale).context("ancho de salida demasiado grande")?;
    let upscaled_h = src_h.checked_mul(scale).context("alto de salida demasiado grande")?;
    let mut upscaled = RgbImage::new(upscaled_w, upscaled_h);

    let in_plane = (tile_in as usize) * (tile_in as usize);
    let out_plane = (tile_out as usize) * (tile_out as usize);
    let mut completed = 0usize;

    on_progress(UpscaleProgress::Tile { completed: 0, total: total_tiles });

    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            check_cancelled(cancellation)?;

            let core_x0 = tx * core_in;
            let core_y0 = ty * core_in;
            let core_w = (src_w - core_x0).min(core_in);
            let core_h = (src_h - core_y0).min(core_in);
            let in_x0 = core_x0 as isize - pad as isize;
            let in_y0 = core_y0 as isize - pad as isize;

            let mut input_buf = vec![0.0f32; in_plane * 3];
            for py in 0..tile_in {
                let sy = reflect_index(in_y0 + py as isize, src_h as usize) as u32;
                let row_off = (py as usize) * (tile_in as usize);
                for px in 0..tile_in {
                    let sx = reflect_index(in_x0 + px as isize, src_w as usize) as u32;
                    let Rgb([r, g, b]) = *src.get_pixel(sx, sy);
                    let idx = row_off + px as usize;
                    input_buf[idx] = (r as f32) * (1.0 / 255.0);
                    input_buf[in_plane + idx] = (g as f32) * (1.0 / 255.0);
                    input_buf[2 * in_plane + idx] = (b as f32) * (1.0 / 255.0);
                }
            }

            let input_tensor = Tensor::from_array((
                [1usize, 3, tile_in as usize, tile_in as usize],
                input_buf,
            ))
            .context("crear tensor de entrada RealPLKSR")?;

            let outputs = session
                .run(ort::inputs![&input_tensor])
                .context("ejecutar inferencia RealPLKSR")?;
            anyhow::ensure!(outputs.len() > 0, "RealPLKSR no devolvió ninguna salida");
            let (shape, values) = outputs[0]
                .try_extract_tensor::<f32>()
                .context("leer tensor de salida RealPLKSR")?;
            anyhow::ensure!(
                shape.len() == 4
                    && shape[0] == 1
                    && shape[1] == 3
                    && shape[2] == tile_out as i64
                    && shape[3] == tile_out as i64
                    && values.len() == out_plane * 3,
                "forma de salida inesperada de RealPLKSR: {shape:?}"
            );

            let out_core_w = core_w * scale;
            let out_core_h = core_h * scale;
            let dst_x0 = core_x0 * scale;
            let dst_y0 = core_y0 * scale;
            let src_off = pad * scale;

            for oy in 0..out_core_h {
                let row_out = ((oy + src_off) as usize) * (tile_out as usize);
                for ox in 0..out_core_w {
                    let idx = row_out + (ox + src_off) as usize;
                    let r = (values[idx].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    let g = (values[out_plane + idx].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    let b = (values[2 * out_plane + idx].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    upscaled.put_pixel(dst_x0 + ox, dst_y0 + oy, Rgb([r, g, b]));
                }
            }

            completed += 1;
            on_progress(UpscaleProgress::Tile { completed, total: total_tiles });
        }
    }

    check_cancelled(cancellation)?;
    on_progress(UpscaleProgress::Blending);

    let s = strength.clamp(0.0, 1.0);
    let mut final_img = if mode == UpscaleMode::Restore1x {
        image::imageops::resize(&upscaled, src_w, src_h, FilterType::Lanczos3)
    } else {
        upscaled
    };

    if s < 0.999 {
        let inv = 1.0 - s;
        if mode == UpscaleMode::Restore1x {
            for (dst, &orig) in final_img.as_mut().iter_mut().zip(src.as_raw().iter()) {
                *dst = ((*dst as f32) * s + (orig as f32) * inv + 0.5).clamp(0.0, 255.0) as u8;
            }
        } else {
            let base = image::imageops::resize(src, final_img.width(), final_img.height(), FilterType::Lanczos3);
            for (dst, &orig) in final_img.as_mut().iter_mut().zip(base.as_raw().iter()) {
                *dst = ((*dst as f32) * s + (orig as f32) * inv + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }

    Ok(final_img)
}