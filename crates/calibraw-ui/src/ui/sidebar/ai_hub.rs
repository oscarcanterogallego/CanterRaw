//! Panel frontal unificado y simplificado para todas las herramientas de IA local.

use super::develop::AiDenoiseOffer;
use super::*;
use calibraw_ai::models::denoise::AiDenoiseQuality;
use calibraw_ai::models::remove::RemoveQuality;

impl Sidebar {
    pub(super) fn show_ai_hub(
        ui: &mut Ui,
        app: &mut CalibRawApp,
        frame: &eframe::Frame,
    ) {
        let has_photo = app.develop.loaded_raw.is_some();

        // 1. Potencia del motor (GPU + 8 nucleos / 16 GB)
        ui.add_space(4.0);
        ui.label(egui::RichText::new("Motor de IA local").strong().size(15.0));
        ui.add_space(4.0);

        if app.ai.gpu_offered {
            let mut gpu_on = app.ai.gpu_acceleration;
            if moduwu_design::toggle_row(ui, &mut gpu_on, "IA por GPU (WebGPU / Vulkan)").changed() {
                app.set_ai_gpu_acceleration(gpu_on);
            }
            let estado = if app.ai.gpu_acceleration {
                "Activo: GPU WebGPU + 8 núcleos CPU (fallback automático)"
            } else {
                "Activo: CPU completa (8 núcleos, sesiones en RAM)"
            };
            ui.weak(estado);
        } else {
            ui.weak("Motor en CPU completa (sesiones en RAM activas)");
        }

        ui.add_space(8.0);
        moduwu_design::section_separator(ui);
        ui.add_space(8.0);

        // 2. Reduccion de ruido RAW IA (Greycard)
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
                && raw
                    .ai_denoised_image()
                    .is_some_and(|image| image.bayer_cfa().is_some())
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

        // 3. Mascaras IA en 1 toque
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
                        if cols[col_idx]
                            .add_sized(egui::vec2(width, 38.0), egui::Button::new(label))
                            .clicked()
                        {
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

        // 4. Borrador Magico local (Big-LaMa / FLUX)
        ui.label(egui::RichText::new("Borrador Mágico local").strong().size(15.0));
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            let mut quality = app.ai.ai_remove_quality;
            for &option in RemoveQuality::available() {
                if ui.selectable_value(&mut quality, option, option.label()).clicked() {
                    app.set_ai_remove_quality(option);
                }
            }
        });
        ui.add_space(6.0);

        ui.add_enabled_ui(has_photo, |ui| {
            let width = ui.available_width().max(120.0);
            if ui
                .add_sized(
                    egui::vec2(width, 40.0),
                    egui::Button::new("Abrir pincel Borrador Mágico"),
                )
                .clicked()
            {
                app.inpaint.tool = InpaintTool::Remove;
                app.dispatch_action(AppAction::SelectSidebarTab(SidebarTab::Inpainting));
            }
        });

        ui.add_space(8.0);
    }
}