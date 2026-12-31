//! Integrated Sony a7R IV shooting guide for CanterRaw computational modes.

use eframe::egui::{self, RichText, ScrollArea, Ui};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static GUIDE_OPEN: AtomicBool = AtomicBool::new(false);
static ACTIVE_TAB: AtomicUsize = AtomicUsize::new(0);

struct GuideEntry {
    tab: &'static str,
    title: &'static str,
    summary: &'static str,
    camera_steps: &'static [&'static str],
    canterraw_steps: &'static [&'static str],
    pro_tip: &'static str,
}

const ENTRIES: &[GuideEntry] = &[
    GuideEntry {
        tab: "HDR",
        title: "HDR automatico (HDR1 Natural / HDR2 Intenso)",
        summary: "Replica y supera el HDR de 4 tomas de Olympus aprovechando los 61 MP en RAW real.",
        camera_steps: &[
            "Pon el dial en Modo A (Prioridad Apertura) y formato RAW Comprimido (~60 MB).",
            "Entra en Modo de manejo (Drive) -> Horquillado continuo (Cont. Bracket).",
            "Escenas extremas: 2.0 EV - 5 imagenes. Rapido a pulso: 3.0 EV - 3 imagenes.",
            "Truco: guarda este ajuste en la memoria 1 del dial (Reg. memor. camara) para disparar HDR con un giro.",
        ],
        canterraw_steps: &[
            "Selecciona las 3 o 5 fotos de la rafaga en la Biblioteca -> HDR merge.",
            "Elige estilo RAW (lineal neutro), HDR1 (natural) o HDR2 (intenso estilo Olympus).",
            "Activa Auto-align si disparaste a pulso y Deghost si habia viento o movimiento.",
        ],
        pro_tip: "Si hay mucho contraste, activa 'Quitar pixeles calientes' y deja la correccion de objetivo encendida.",
    },
    GuideEntry {
        tab: "Live ND",
        title: "Live ND por software (efecto seda sin filtros)",
        summary: "Promedia matematicamente una rafaga RAW para conseguir efecto seda en agua y nubes sin perder nitidez ni dominantes de color.",
        camera_steps: &[
            "Usa tripode y activa Obturador silencioso (cero trepidacion mecanica).",
            "Fija ISO 100 (o ISO 50 extendido si sobra luz) y cierra apertura (f/8 - f/11).",
            "Busca una velocidad base entre 1/15 s y 1/4 s con Balance de Blancos fijo (no Auto).",
            "Pon Drive en Continuo Hi y dispara una rafaga de 16 a 32 RAW seguidos (16 = ND16, 32 = ND32).",
        ],
        canterraw_steps: &[
            "Selecciona toda la rafaga en la Biblioteca -> Live ND.",
            "Con tripode solido puedes desactivar Auto-align para ahorrar tiempo; a pulso o con viento dejalo activo.",
            "Abre el TIFF 32-bit resultante y revela como un RAW normal de 61 MP.",
        ],
        pro_tip: "En el vivo X200 Pro mini (puerto USB 2.0), dispara en RAW Comprimido para copiar rafagas de 32 fotos el doble de rapido.",
    },
    GuideEntry {
        tab: "Composite",
        title: "Live Composite (trazas de estrellas, luces o rayos)",
        summary: "Conserva la exposicion base y suma unicamente los pixeles mas luminosos de cada foto siguiente, sin quemar el fondo.",
        camera_steps: &[
            "Tripode obligatorio, Modo M y Enfoque Manual (MF) bloqueado.",
            "MUY IMPORTANTE: desactiva 'Reduccion ruido Exp. Larga' en el menu de la a7R IV para no cortar las estelas entre tomas.",
            "Ajusta la primera toma para exponer correctamente el fondo nocturno (p. ej. 4-10 s).",
            "Activa el Disparo a intervalos interno de la camara (Intervalo: 1 s, numero de fotos segun duracion).",
        ],
        canterraw_steps: &[
            "Selecciona toda la serie en la Biblioteca -> Live Composite.",
            "Desactiva Auto-align si la camara estuvo fija en tripode.",
            "CanterRaw toma la primera foto como base y construye las trazas limpias en 32-bit.",
        ],
        pro_tip: "Activa 'Quitar pixeles calientes' en exposiciones largas para evitar puntos rojos/azules en el cielo.",
    },
    GuideEntry {
        tab: "Nocturno",
        title: "Apilado nocturno (reduccion de ruido a 61 MP)",
        summary: "Combina 8-16 fotos a ISO alto usando media recortada: limpia el ruido como si fuera ISO 100 y borra aviones o pixeles calientes.",
        camera_steps: &[
            "Ajusta apertura maxima y velocidad suficiente para congelar la escena o estrellas.",
            "Sube ISO (3200 - 6400) sin miedo al ruido, en RAW Comprimido.",
            "Dispara de 8 a 16 fotos seguidas en rafaga continua (con 4 o mas se activa el rechazo de outliers).",
        ],
        canterraw_steps: &[
            "Selecciona las fotos -> Apilado nocturno.",
            "Deja Auto-align activado (incluso en tripode si fotografias cielo o hay brisa).",
            "Con 4 o mas tomas descarta automaticamente el valor minimo y maximo de cada pixel.",
        ],
        pro_tip: "Si ademas activas 'AI denoise' solo cuando sea imprescindible, tendras archivos limpios incluso a ISO 12800.",
    },
    GuideEntry {
        tab: "Focus",
        title: "Focus Stacking (nitidez de primer plano a infinito)",
        summary: "Fusiona varios planos de enfoque en una sola imagen de 61 MP perfectamente nitida de esquina a esquina.",
        camera_steps: &[
            "Tripode + Modo M + Balance de Blancos fijo para que no cambie la luz entre planos.",
            "Abre el diafragma en el punto dulce del objetivo (f/5.6 - f/8).",
            "Pon Enfoque Manual (MF) con Nivel de Peaking en Alto.",
            "Haz de 5 a 10 fotos girando el anillo de enfoque progresivamente desde el objeto mas cercano hasta el infinito.",
        ],
        canterraw_steps: &[
            "Selecciona los planos ordenados -> Focus stack.",
            "Manten Auto-align activado para corregir el 'focus breathing' del objetivo.",
        ],
        pro_tip: "Solapa ligeramente cada zona enfocada para evitar bandas borrosas entre planos.",
    },
    GuideEntry {
        tab: "Pano / 61MP",
        title: "Panoramicas y flujo optimo Sony a7R IV + vivo X200 Pro mini",
        summary: "Consejos practicos para mover archivos de 61 MP al maximo rendimiento en tu movil.",
        camera_steps: &[
            "Panoramica: dispara en vertical, Modo M, MF, WB fijo y deja un 30-40 % de solapamiento entre tomas.",
            "Calidad RAW: usa RAW Comprimido (~60 MB) para rafagas largas y Sin Comprimir (~120 MB) solo para fotos individuales criticas.",
            "Copia las fotos a la memoria interna UFS 4.0 del movil antes de apilar para exprimir el Dimensity 9400.",
        ],
        canterraw_steps: &[
            "En Biblioteca -> selecciona las tomas -> Panorama (Proyeccion Auto suele acertar en paisajes).",
            "CanterRaw usa Vulkan nativo en la GPU Immortalis-G925 con teselas ampliadas de 1536 px.",
        ],
        pro_tip: "Puedes importar tus presets .xmp de Lightroom directamente desde la pestana de Presets.",
    },
];

pub(crate) fn is_open() -> bool {
    GUIDE_OPEN.load(Ordering::Relaxed)
}

pub(crate) fn open(tab_index: usize) {
    ACTIVE_TAB.store(tab_index.min(ENTRIES.len() - 1), Ordering::Relaxed);
    GUIDE_OPEN.store(true, Ordering::Relaxed);
}

pub(crate) fn toggle() {
    let was_open = GUIDE_OPEN.load(Ordering::Relaxed);
    GUIDE_OPEN.store(!was_open, Ordering::Relaxed);
}

pub(crate) fn show_inline_merge_tip(ui: &mut Ui, tab_index: usize) {
    let idx = tab_index.min(ENTRIES.len() - 1);
    let entry = &ENTRIES[idx];
    ui.collapsing("GuÃ­a Sony a7R IV: cÃ³mo disparar este modo", |ui| {
        ui.label(RichText::new(entry.summary).small().color(ui.visuals().weak_text_color()));
        ui.add_space(4.0);
        for (i, step) in entry.camera_steps.iter().enumerate() {
            ui.label(format!("{}. {step}", i + 1));
        }
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Consejo: {}", entry.pro_tip)).small().strong());
        ui.add_space(4.0);
        if moduwu_design::secondary_button(ui, "Abrir guÃ­a completa Sony a7R IV").clicked() {
            open(idx);
        }
    });
}

pub(crate) fn show_window(ctx: &egui::Context) {
    if !GUIDE_OPEN.load(Ordering::Relaxed) {
        return;
    }
    let mut close = false;
    let mut active = ACTIVE_TAB.load(Ordering::Relaxed).min(ENTRIES.len() - 1);
    moduwu_design::Dialog::new("canterraw-sony-guide", "GuÃ­a Sony a7R IV â€” CanterRaw")
        .show_with_footer(
            ctx,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (idx, entry) in ENTRIES.iter().enumerate() {
                        if ui.selectable_label(active == idx, entry.tab).clicked() {
                            active = idx;
                            ACTIVE_TAB.store(idx, Ordering::Relaxed);
                        }
                    }
                });
                ui.separator();
                let entry = &ENTRIES[active];
                ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    ui.label(RichText::new(entry.title).strong());
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(entry.summary)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new("En tu Sony a7R IV:").strong());
                    for (i, step) in entry.camera_steps.iter().enumerate() {
                        ui.label(format!("  {}. {step}", i + 1));
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new("En CanterRaw:").strong());
                    for step in entry.canterraw_steps {
                        ui.label(format!("  â€¢ {step}"));
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("Truco: {}", entry.pro_tip)).small().strong());
                });
            },
            |ui| {
                if moduwu_design::secondary_button(ui, "Cerrar").clicked() {
                    close = true;
                }
                if !close
                    && moduwu_design::dialog_keyboard_action(
                        ui,
                        moduwu_design::DialogKeyboard::CLOSE_ONLY,
                        false,
                    ) == moduwu_design::DialogAction::Cancel
                {
                    close = true;
                }
            },
        );
    if close {
        GUIDE_OPEN.store(false, Ordering::Relaxed);
    }
}