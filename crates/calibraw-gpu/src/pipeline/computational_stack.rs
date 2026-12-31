//! Computational stacking of RAW frames or rendered photos:
//! Live ND (average), Live Composite (lighten by luminance) and Noise Stack (trimmed mean).

use super::raw_merge::{
    ensure_distinct_sources, merge_sources, MergeOptions, MergeSource, MergedImage, RasterSources,
    SourceDenoiser,
};
use super::*;
use anyhow::{ensure, Context, Result};
use calibraw_core::pipeline::computational_stack::{ComputationalMode, ComputationalStack};
use std::path::PathBuf;
use std::sync::Arc;

pub fn stack_computational(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    paths: &[PathBuf],
    options: MergeOptions,
    mode: ComputationalMode,
    denoise: Option<&mut SourceDenoiser>,
    program_prewarm: Option<Arc<GpuProgramPrewarm>>,
    mut progress: impl FnMut(String) -> bool,
) -> Result<MergedImage> {
    ensure_distinct_sources(paths, "frame")?;
    let mut frames: Vec<_> = paths
        .iter()
        .map(|path| MergeSource {
            path,
            exposure: 1.0,
            light: 1.0,
        })
        .collect();
    frames.sort_by(|a, b| a.path.cmp(b.path));
    if mode != ComputationalMode::LiveComposite {
        let reference_index = frames.len() / 2;
        frames.swap(0, reference_index);
    }
    let mut stack = None;
    let camera = merge_sources(
        device,
        queue,
        &frames,
        options,
        denoise,
        program_prewarm,
        RasterSources::Accept,
        "frame",
        &mut progress,
        |camera, frame| {
            let stack = match &mut stack {
                Some(stack) => stack,
                None => stack.insert(ComputationalStack::new(camera.width, camera.height, mode)?),
            };
            stack.add(frame.rgb, frame.registration)
        },
    )?;
    ensure!(
        progress("Preparing floating-point master".to_owned()),
        "Merge cancelled"
    );
    let rgb = stack.context("Computational stack is empty")?.finish()?;
    Ok(camera.finish(rgb))
}