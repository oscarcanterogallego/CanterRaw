use super::*;
use crate::app::job_state::{AiUpscaleEvent, AiUpscaleFinished, AiUpscaleRun};
use crate::pipeline::{ExportBitDepth, ExportFormat, ExportResizeMode, OutputColorSpace};
use calibraw_ai::models::upscale::{upscale_rgb_image, UpscaleProgress};
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

const UPSCALE_EXT: &str = "jpg";
const UPSCALE_MIME: &str = "image/jpeg";
fn write_upscaled_image(img: &image::RgbImage, mut writer: impl std::io::Write + std::io::Seek) -> Result<(), String> {
    let dyn_img = image::DynamicImage::ImageRgb8(img.clone());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 95)
        .encode_image(&dyn_img)
        .map_err(|e| format!("Error al codificar JPEG: {e}"))?;
    writer.flush().map_err(|e| format!("Error al guardar archivo: {e}"))
}

enum UpscaleOutputTarget {
    AndroidDirect { path: PathBuf, file: std::fs::File },
    AndroidPublish { path: PathBuf, display_name: String },
    File { path: PathBuf },
}

impl CalibRawApp {
    pub(crate) fn start_ai_upscale(&mut self, frame: &eframe::Frame) {
        if self.ai.upscale.run.is_some() {
            return;
        }
        if !self.can_export() {
            self.ai.upscale.last_status = Some("Espera a que termine la carga o exportación actual.".to_owned());
            return;
        }

        let mode = self.ai.upscale.mode;
        let strength = self.ai.upscale.strength;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let temp_src = std::env::temp_dir().join(format!("canterraw-upscale-src-{ts}.png"));
        let mut request = match self.capture_export_task_request(
            ExportItemOutput::Single(ExportDestination::File(temp_src.clone())),
            frame,
            ExportFormat::Png,
            None,
        ) {
            Ok(Some(req)) => req,
            Ok(None) => {
                self.ai.upscale.last_status = Some("No hay ninguna foto lista para restaurar.".to_owned());
                return;
            }
            Err(error) => {
                self.ai.upscale.last_status = Some(format!("Error: {error}"));
                self.report_error(ErrorKind::Export, error);
                return;
            }
        };

        request.settings.resize_mode = ExportResizeMode::Original;
        request.settings.bit_depth = ExportBitDepth::Eight;
        request.settings.color_space = OutputColorSpace::Srgb;
        request.settings.watermark = None;
        request.settings.frame = None;

        let stem = self.templated_export_stem().unwrap_or_else(|| "CanterRaw".to_owned());
        let display_name = format!("{stem}_{}.{UPSCALE_EXT}", mode.filename_suffix());

        let (target, direct_path) = if self.caps().has_media_library() {
            match self.platform.prepare_direct_export(&display_name, UPSCALE_MIME) {
                Ok(Some((path, file))) => (
                    UpscaleOutputTarget::AndroidDirect { path: path.clone(), file },
                    Some(path),
                ),
                _ => (
                    UpscaleOutputTarget::AndroidPublish {
                        path: std::env::temp_dir().join(format!("canterraw-upscale-out-{ts}.{UPSCALE_EXT}")),
                        display_name,
                    },
                    None,
                ),
            }
        } else {
            let dir = self.develop.current_path.as_ref()
                .and_then(|p| p.parent())
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            (UpscaleOutputTarget::File { path: dir.join(display_name) }, None)
        };

        let cancellation = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancellation);
        let (sender, receiver) = mpsc::channel();
        let ctx = self.egui_ctx.clone();

        let spawn = std::thread::Builder::new()
            .name("canterraw-ai-upscale".to_owned())
            .spawn(move || {
                let run_result = (|| -> Result<AiUpscaleFinished, String> {
                    let _ = sender.send(AiUpscaleEvent::Progress {
                        stage: "Revelando foto actual...".to_owned(),
                        fraction: 0.05,
                    });
                    ctx.request_repaint();

                    let rendered_path = run_export_item(request, Arc::clone(&worker_cancel), |_| {})?;
                    if worker_cancel.load(Ordering::Relaxed) {
                        let _ = std::fs::remove_file(&rendered_path);
                        return Err("Cancelado por el usuario".to_owned());
                    }

                    let src_rgb = image::open(&rendered_path)
                        .map_err(|e| format!("No se pudo leer la imagen revelada: {e}"))?
                        .to_rgb8();
                    let _ = std::fs::remove_file(&rendered_path);

                    let result_img = upscale_rgb_image(&src_rgb, mode, strength, &worker_cancel, |progress| {
                        let event = match progress {
                            UpscaleProgress::Downloading { downloaded, total } => {
                                let frac = if total > 0 { (downloaded as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
                                AiUpscaleEvent::Progress {
                                    stage: format!("Descargando RealPLKSR ({:.0}%)...", frac * 100.0),
                                    fraction: 0.08 + frac * 0.12,
                                }
                            }
                            UpscaleProgress::LoadingModel => AiUpscaleEvent::Progress {
                                stage: "Cargando RealPLKSR en CPU...".to_owned(),
                                fraction: 0.22,
                            },
                            UpscaleProgress::Tile { completed, total } => {
                                let frac = if total > 0 { completed as f32 / total as f32 } else { 0.0 };
                                AiUpscaleEvent::Progress {
                                    stage: format!("Mejorando detalle: tesela {completed}/{total}..."),
                                    fraction: 0.25 + frac * 0.65,
                                }
                            }
                            UpscaleProgress::Blending => AiUpscaleEvent::Progress {
                                stage: "Aplicando fidelidad al original...".to_owned(),
                                fraction: 0.92,
                            },
                        };
                        let _ = sender.send(event);
                        ctx.request_repaint();
                    })
                    .map_err(|e| format!("{e:#}"))?;

                    if worker_cancel.load(Ordering::Relaxed) {
                        return Err("Cancelado por el usuario".to_owned());
                    }

                    let dimensions = result_img.dimensions();
                    let _ = sender.send(AiUpscaleEvent::Progress {
                        stage: "Guardando copia mejorada...".to_owned(),
                        fraction: 0.96,
                    });
                    ctx.request_repaint();

                    match target {
                        UpscaleOutputTarget::AndroidDirect { path, file } => {
                            write_upscaled_image(&result_img, BufWriter::new(file))?;
                            Ok(AiUpscaleFinished::AndroidDirect { path, dimensions })
                        }
                        UpscaleOutputTarget::AndroidPublish { path, display_name } => {
                            let file = std::fs::File::create(&path)
                                .map_err(|e| format!("No se pudo crear archivo temporal: {e}"))?;
                            write_upscaled_image(&result_img, BufWriter::new(file))?;
                            Ok(AiUpscaleFinished::AndroidPublish { path, display_name, mime_type: UPSCALE_MIME, dimensions })
                        }
                        UpscaleOutputTarget::File { path } => {
                            let file = std::fs::File::create(&path)
                                .map_err(|e| format!("No se pudo crear archivo de salida: {e}"))?;
                            write_upscaled_image(&result_img, BufWriter::new(file))?;
                            Ok(AiUpscaleFinished::File { path, dimensions })
                        }
                    }
                })();

                let _ = std::fs::remove_file(&temp_src);
                let _ = sender.send(AiUpscaleEvent::Finished(run_result));
                ctx.request_repaint();
            });

        match spawn {
            Ok(_) => {
                self.ai.upscale.last_status = None;
                self.ai.upscale.run = Some(AiUpscaleRun {
                    receiver,
                    cancellation,
                    direct_path,
                    stage: "Iniciando restauración fiel...".to_owned(),
                    progress: 0.02,
                });
                self.egui_ctx.request_repaint();
            }
            Err(error) => {
                if let Some(path) = direct_path {
                    self.platform.cancel_direct_export(&path);
                }
                let msg = format!("No se pudo iniciar la restauración: {error}");
                self.ai.upscale.last_status = Some(msg.clone());
                self.report_error(ErrorKind::Export, msg);
            }
        }
    }

    pub(crate) fn cancel_ai_upscale(&mut self) {
        if let Some(run) = self.ai.upscale.run.as_mut() {
            run.cancellation.store(true, Ordering::Relaxed);
            run.stage = "Cancelando al acabar la tesela actual...".to_owned();
            self.egui_ctx.request_repaint();
        }
    }

    pub(crate) fn poll_ai_upscale_worker(&mut self) {
        let Some(mut run) = self.ai.upscale.run.take() else { return; };
        let mut finished: Option<Result<AiUpscaleFinished, String>> = None;
        loop {
            match run.receiver.try_recv() {
                Ok(AiUpscaleEvent::Progress { stage, fraction }) => {
                    run.stage = stage;
                    run.progress = fraction;
                }
                Ok(AiUpscaleEvent::Finished(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.ai.upscale.run = Some(run);
                    self.egui_ctx.request_repaint();
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    finished = Some(Err("La restauración se detuvo inesperadamente.".to_owned()));
                    break;
                }
            }
        }

        match finished {
            Some(Ok(AiUpscaleFinished::AndroidDirect { path, dimensions })) => {
                match self.platform.finalize_direct_export(&path) {
                    Ok(published) => {
                        let msg = format!("Guardada ({}x{} px) en {}", dimensions.0, dimensions.1, published.location);
                        self.ai.upscale.last_status = Some(msg.clone());
                        self.announce(msg);
                    }
                    Err(error) => {
                        self.ai.upscale.last_status = Some(format!("Error al publicar: {error}"));
                        self.report_error(ErrorKind::Export, error);
                    }
                }
            }
            Some(Ok(AiUpscaleFinished::AndroidPublish { path, display_name, mime_type, dimensions })) => {
                match self.platform.publish_image(&path, &display_name, mime_type) {
                    Ok(()) => {
                        let msg = format!("Guardada ({}x{} px): {display_name}", dimensions.0, dimensions.1);
                        self.ai.upscale.last_status = Some(msg.clone());
                        self.announce(msg);
                    }
                    Err(error) => {
                        self.ai.upscale.last_status = Some(format!("Error al guardar: {error}"));
                        self.report_error(ErrorKind::Export, error);
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
            Some(Ok(AiUpscaleFinished::File { path, dimensions })) => {
                let msg = format!("Guardada ({}x{} px) en {}", dimensions.0, dimensions.1, path.display());
                self.ai.upscale.last_status = Some(msg.clone());
                self.announce(msg);
            }
            Some(Err(error)) => {
                if let Some(path) = run.direct_path {
                    self.platform.cancel_direct_export(&path);
                }
                if run.cancellation.load(Ordering::Relaxed) {
                    self.ai.upscale.last_status = Some("Restauración cancelada.".to_owned());
                } else {
                    self.ai.upscale.last_status = Some(error.clone());
                    self.report_error(ErrorKind::Export, error);
                }
            }
            None => {}
        }
        self.egui_ctx.request_repaint();
    }
}