//! Panel frontal unificado para herramientas de IA local estables en movil.

use super::develop::AiDenoiseOffer;
use super::*;
use calibraw_ai::models::denoise::AiDenoiseQuality;
use calibraw_ai::models::remove::RemoveQuality;
use calibraw_ai::models::upscale::UpscaleMode;

impl Sidebar {
    pub(super) fn show_ai_hub(
        ui: &mut Ui,
        app: &mut CalibRawApp,
        frame: &eframe::Frame,
    ) {
        let has_photo = app.develop.loaded_raw.is_some();

        if !RemoveQuality::available().contains(&app.ai.ai_remove_quality) {
            app.set_ai_remove_quality(RemoveQuality::BigLama);
        }

        ui.add_space(4.0);
        ui.label(egui::RichText::new("IA local optimizada").strong().size(15.0));
        ui.add_space(2.0);
        ui.weak("CPU 7 núcleos KleidiAI + RAM caliente · GPU Vulkan libre para el editor");

        ui.add_space(8.0);
        moduwu_design::section_separator(ui);
        ui.add_space(8.0);

        ui.label(egui::RichText::new("Restaurar / Gigapixel fiel").strong().size(15.0));
        ui.add_space(2.0);
        ui.weak("Enfoca y limpia fotos viejas sin cambiar caras ni inventar rasgos.");
        ui.add_space(6.0);

        let upscale_running = app.ai.upscale.run.is_some();
        ui.add_enabled_ui(!upscale_running, |ui| {
            ui.horizontal_wrapped(|ui| {
                for mode in UpscaleMode::ALL {
                    ui.selectable_value(&mut app.ai.upscale.mode, mode, mode.label());
                }
            });
            ui.add_space(4.0);

            let mut strength_pct = (app.ai.upscale.strength * 100.0).clamp(0.0, 100.0);
            if AdjustmentSlider::new("Intensidad IA", &mut strength_pct, 0.0..=100.0)
                .decimals(0)
                .step(1.0)
                .reset_to(75.0)
                .show(ui)
            {
                app.ai.upscale.strength = strength_pct / 100.0;
            }
        });

        let selected_mode = app.ai.upscale.mode;
        if !selected_mode.is_model_downloaded() && !upscale_running {
            ui.weak("Primera vez: descargará el modelo RealPLKSR (~29 MB).");
        }

        ui.add_space(6.0);
        if let Some(run) = app.ai.upscale.run.as_ref() {
            ui.add(egui::ProgressBar::new(run.progress).text(run.stage.clone()).animate(true));
            ui.add_space(6.0);
            let width = ui.available_width().max(120.0);
            if ui.add_sized(egui::vec2(width, 36.0), egui::Button::new("Cancelar")).clicked() {
                app.cancel_ai_upscale();
            }
        } else {
            let can_run = has_photo && app.can_export();
            ui.add_enabled_ui(can_run, |ui| {
                let width = ui.available_width().max(120.0);
                let btn_label = match selected_mode {
                    UpscaleMode::Restore1x => "Restaurar 1x y guardar copia",
                    UpscaleMode::Upscale2x => "Mejorar x2 y guardar copia",
                    UpscaleMode::Upscale4x => "Mejorar x4 y guardar copia",
                };
                if ui.add_sized(egui::vec2(width, 40.0), egui::Button::new(btn_label)).clicked() {
                    app.start_ai_upscale(frame);
                }
            });
        }

        if let Some(status) = app.ai.upscale.last_status.as_deref() {
            ui.add_space(4.0);
            ui.weak(status);
        }

        ui.add_space(8.0);
        moduwu_design::section_separator(ui);
        ui.add_space(8.0);

        ui.label(egui::RichText::new("Ruido RAW IA (Greycard)").strong().size(15.0));
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            let mut quality = app.ai.ai_denoise_quality;
            for option in AiDenoiseQuality::ALL {
                if ui.selectable_value(&mut quality, option, option.label()).clicked() {
                    app.set_ai_denoise_quality(option);
                }
            }
        });
        ui.add_space(4.0);

        let ai_denoise = AiDenoiseOffer::for_photo(app.develop.loaded_raw.as_deref());
        let denoise_available = ai_denoise == AiDenoiseOffer::Available;
        let mut denoise_enabled = app.develop.exposure.ai_denoise_enabled && denoise_available;

        let toggle_resp = ui
            .add_enabled_ui(denoise_available, |ui| {
                moduwu_design::toggle_row(ui, &mut denoise_enabled, "Activar reducción de ruido RAW IA")
            })
            .inner;

        if denoise_available && toggle_resp.changed() {
            app.set_ai_denoise_enabled(denoise_enabled);
        }

        if !denoise_available && has_photo {
            ui.weak("Solo disponible para archivos RAW Bayer o X-Trans.");
        }

        let ai_strength_available = app.develop.loaded_raw.as_deref().is_some_and(|raw| {
            raw.cfa_kind == crate::pipeline::CfaKind::Bayer
                && !raw.is_pre_demosaiced_raster()
                && raw.ai_denoised_image().is_some_and(|image| image.bayer_cfa().is_some())
        });

        if ai_strength_available && app.develop.exposure.ai_denoise_enabled {
            let mut strength_percent = app.develop.exposure.ai_denoise_amount.clamp(0.0, 1.0) * 100.0;
            if AdjustmentSlider::new("Intensidad", &mut strength_percent, 0.0..=100.0)
                .decimals(0)
                .step(1.0)
                .reset_to(ExposureParams::default().ai_denoise_amount * 100.0)
                .show(ui)
            {
                app.develop.exposure.ai_denoise_amount = strength_percent / 100.0;
                app.mark_pipeline_dirty();
            }
        }

        ui.add_space(8.0);
        moduwu_design::section_separator(ui);
        ui.add_space(8.0);

        ui.label(egui::RichText::new("Máscaras IA en 1 toque").strong().size(15.0));
        ui.add_space(4.0);

        let can_add_mask = has_photo && app.masks.stack.masks.len() < MAX_LOCAL_MASKS;
        let mut chosen_mask: Option<MaskKind> = None;

        ui.add_enabled_ui(can_add_mask, |ui| {
            let quick_masks: [(&str, MaskKind); 6] = [
                ("Sujeto", MaskKind::Subject),
                ("Fondo", MaskKind::Background),
                ("Cielo", MaskKind::Sky),
                ("Personas", MaskKind::Person),
                ("Objeto (SAM)", MaskKind::Object),
                ("Profundidad", MaskKind::DepthRange),
            ];
            for pair in quick_masks.chunks(2) {
                ui.columns(2, |cols| {
                    for (col_idx, &(label, kind)) in pair.iter().enumerate() {
                        let width = cols[col_idx].available_width().max(80.0);
                        if cols[col_idx].add_sized(egui::vec2(width, 38.0), egui::Button::new(label)).clicked() {
                            chosen_mask = Some(kind);
                        }
                    }
                });
                ui.add_space(6.0);
            }
        });

        if let Some(kind) = chosen_mask {
            Self::create_listed_mask(ui, app, frame, Some(kind));
            app.dispatch_action(AppAction::SelectSidebarTab(SidebarTab::Masks));
        }

        ui.add_space(6.0);
        moduwu_design::section_separator(ui);
        ui.add_space(8.0);

        ui.label(egui::RichText::new("Borrador Mágico (Big-LaMa)").strong().size(15.0));
        ui.add_space(2.0);
        ui.weak("Rápido y estable en móvil. Pinta sobre cables, ramas o personas.");
        ui.add_space(6.0);

        ui.add_enabled_ui(has_photo, |ui| {
            let width = ui.available_width().max(120.0);
            if ui.add_sized(egui::vec2(width, 40.0), egui::Button::new("Abrir pincel Borrador Mágico")).clicked() {
                app.set_ai_remove_quality(RemoveQuality::BigLama);
                app.inpaint.tool = InpaintTool::Remove;
                app.dispatch_action(AppAction::SelectSidebarTab(SidebarTab::Inpainting));
            }
        });

        ui.add_space(8.0);
    }
}