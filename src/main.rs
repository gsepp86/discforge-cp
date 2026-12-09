#![windows_subsystem = "windows"]

mod burn;
mod disc;
mod imapi;
mod iso;

use burn::{BurnJob, BurnMsg, Sorgente};
use eframe::egui;
use std::path::PathBuf;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Margine stimato per le strutture del file system (tabelle, metadati).
const OVERHEAD: f64 = 1.03;
const ROSSO: egui::Color32 = egui::Color32::from_rgb(230, 90, 90);
const BLU: egui::Color32 = egui::Color32::from_rgb(90, 170, 230);
const ACCENTO: egui::Color32 = egui::Color32::from_rgb(70, 145, 215);
/// Spazio riservato ai pulsanti in fondo alla colonna delle opzioni.
const ALTEZZA_PULSANTI: f32 = 38.0;
/// Velocità di scrittura proposte, come multipli della velocità base del supporto.
const VELOCITA: [u32; 8] = [1, 2, 4, 8, 16, 24, 32, 48];

#[derive(Clone, Copy, PartialEq)]
enum Supporto {
    Cd,
    Dvd,
    DvdDl,
    Bd,
}

impl Supporto {
    fn nome(self) -> &'static str {
        match self {
            Supporto::Cd => "CD (700 MB)",
            Supporto::Dvd => "DVD (4,7 GB)",
            Supporto::DvdDl => "DVD DL (8,5 GB)",
            Supporto::Bd => "Blu-ray (25 GB)",
        }
    }

    fn capacita(self) -> u64 {
        match self {
            Supporto::Cd => 700_000_000,
            Supporto::Dvd => 4_700_000_000,
            Supporto::DvdDl => 8_500_000_000,
            Supporto::Bd => 25_000_000_000,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Modalita {
    Dati,
    Immagine,
    Modifica,
    Copia,
}

#[derive(Clone, Copy, PartialEq)]
enum FileSystem {
    Iso9660Joliet,
    Udf,
}

impl FileSystem {
    fn nome(self) -> &'static str {
        match self {
            FileSystem::Iso9660Joliet => "ISO 9660 + Joliet",
            FileSystem::Udf => "UDF",
        }
    }
}

#[derive(PartialEq)]
enum Stato {
    Pronto,
    Lavorando,
    Completato,
    Errore(String),
}

/// Un file o una cartella aggiunta alla lista di masterizzazione.
struct Voce {
    percorso: PathBuf,
    cartella: bool,
    byte: u64,
    selezionata: bool,
}

impl Voce {
    fn nome(&self) -> String {
        self.percorso
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.percorso.display().to_string())
    }
}

struct App {
    tema_scuro: bool,
    mostra_impostazioni: bool,
    modalita: Modalita,
    supporto: Supporto,
        // Masterizzatori
    masterizzatori: Vec<burn::Masterizzatore>,
    master_idx: usize,
    stato_supporto: String,
    // Velocità di scrittura: None usa quella massima del supporto
    velocita: Option<u32>,
    // Unità ottiche usate come disco sorgente
    unita_ottiche: Vec<burn::UnitaOttica>,
    // Modalità immagine
    iso: Option<PathBuf>,
    dimensione_iso: u64,
    // Modalità dati
    voci: Vec<Voce>,
    etichetta: String,
    filesystem: FileSystem,
    multisessione: bool,
    verifica: bool,
    // Modalità modifica ISO
    iso_sorgente: Option<PathBuf>,
    cartella_lavoro: Option<PathBuf>,
    voci_iso: Vec<(iso::Voce, bool)>,
    iso_joliet: bool,
    // Modalità copia disco
    sorgente_copia: Option<PathBuf>,
    // Stato della masterizzazione
    job: Option<BurnJob>,
    progresso: f32,
    fase: String,
    stato: Stato,
    // Animazione
    disco_angolo: f32,
    disco_velocita: f32,
}

impl Default for App {
    fn default() -> Self {
        let mut app = Self {
            tema_scuro: leggi_tema_predefinito().unwrap_or(true),
            mostra_impostazioni: false,
            modalita: Modalita::Dati,
            supporto: Supporto::Dvd,
            masterizzatori: Vec::new(),
            master_idx: 0,
            stato_supporto: String::new(),
            velocita: None,
            unita_ottiche: Vec::new(),
            iso: None,
            dimensione_iso: 0,
            voci: Vec::new(),
            etichetta: "DISCFORGE".into(),
            filesystem: FileSystem::Iso9660Joliet,
            multisessione: false,
            verifica: true,
            iso_sorgente: None,
            cartella_lavoro: None,
            voci_iso: Vec::new(),
            iso_joliet: false,
            sorgente_copia: None,
            job: None,
            progresso: 0.0,
            fase: String::new(),
            stato: Stato::Pronto,
            disco_angolo: 0.0,
            disco_velocita: 0.0,
        };
        app.aggiorna_masterizzatori();
        app.aggiorna_unita();
        app
    }
}

impl App {
    fn aggiorna_masterizzatori(&mut self) {
        self.masterizzatori = burn::masterizzatori();
        if self.master_idx >= self.masterizzatori.len() {
            self.master_idx = 0;
        }
        self.aggiorna_stato_supporto();
    }

    fn aggiorna_unita(&mut self) {
        self.unita_ottiche = burn::unita_ottiche();
        let valida = self
            .sorgente_copia
            .as_ref()
            .map(|p| self.unita_ottiche.iter().any(|u| &u.percorso == p))
            .unwrap_or(false);
        if !valida {
            self.sorgente_copia = self.unita_ottiche.first().map(|u| u.percorso.clone());
        }
    }

    /// Velocità richiesta in settori al secondo, secondo il supporto scelto.
    fn settori_al_secondo(&self) -> Option<i32> {
        let base: i32 = match self.supporto {
            Supporto::Cd => 75,
            Supporto::Dvd | Supporto::DvdDl => 680,
            Supporto::Bd => 2195,
        };
        self.velocita.map(|v| base * v as i32)
    }

    fn aggiorna_stato_supporto(&mut self) {
        self.stato_supporto = match self.masterizzatori.get(self.master_idx) {
            Some(m) => burn::stato_supporto(&m.id).unwrap_or_default(),
            None => String::new(),
        };
    }

    fn masterizzatore(&self) -> Option<String> {
        self.masterizzatori
            .get(self.master_idx)
            .map(|m| m.id.clone())
    }

    fn nome_masterizzatore(&self) -> String {
        self.masterizzatori
            .get(self.master_idx)
            .map(|m| m.nome.clone())
            .unwrap_or_else(|| "nessuno".into())
    }

    fn seleziona_iso(&mut self) {
        if let Some(percorso) = rfd::FileDialog::new()
            .add_filter("Immagini ISO", &["iso"])
            .pick_file()
        {
            self.dimensione_iso = std::fs::metadata(&percorso).map(|m| m.len()).unwrap_or(0);
            self.iso = Some(percorso);
            self.stato = Stato::Pronto;
        }
    }

    fn aggiungi_file(&mut self) {
        if let Some(percorsi) = rfd::FileDialog::new().pick_files() {
            for p in percorsi {
                self.aggiungi_voce(p);
            }
        }
    }

    fn aggiungi_cartella(&mut self) {
        if let Some(p) = rfd::FileDialog::new().pick_folder() {
            self.aggiungi_voce(p);
        }
    }

    fn aggiungi_voce(&mut self, percorso: PathBuf) {
        if self.voci.iter().any(|v| v.percorso == percorso) {
            return;
        }
        let byte = burn::dimensione(&percorso);
        let cartella = percorso.is_dir();
        self.voci.push(Voce {
            percorso,
            cartella,
            byte,
            selezionata: false,
        });
        self.stato = Stato::Pronto;
    }

    fn rimuovi_selezionate(&mut self) {
        self.voci.retain(|v| !v.selezionata);
    }

    fn totale_dati(&self) -> u64 {
        self.voci.iter().map(|v| v.byte).sum()
    }

    fn totale_iso(&self) -> u64 {
        self.voci_iso
            .iter()
            .filter(|(v, _)| !v.cartella)
            .map(|(v, _)| v.byte)
            .sum()
    }

    /// Cartella di lavoro per la modifica di un'immagine.
    fn cartella_lavoro_nuova(&self) -> PathBuf {
        std::env::temp_dir().join(format!("discforge-{}", std::process::id()))
    }

    fn apri_iso_modifica(&mut self) {
        let Some(percorso) = rfd::FileDialog::new()
            .add_filter("Immagini ISO", &["iso"])
            .pick_file()
        else {
            return;
        };
        let lavoro = self.cartella_lavoro_nuova();
        let _ = std::fs::remove_dir_all(&lavoro);
        match iso::estrai(&percorso, &lavoro) {
            Ok(contenuto) => {
                self.etichetta = iso::etichetta_valida(&contenuto.etichetta);
                self.iso_sorgente = Some(percorso);
                self.cartella_lavoro = Some(lavoro);
                self.iso_joliet = contenuto.joliet;
                self.voci_iso = contenuto
                    .voci
                    .into_iter()
                    .map(|v| (v, false))
                    .collect();
                self.dimensione_iso = 0;
                self.stato = Stato::Pronto;
            }
            Err(e) => self.stato = Stato::Errore(e),
        }
    }

    fn rimuovi_da_iso(&mut self) {
        let Some(cartella) = self.cartella_lavoro.clone() else {
            return;
        };
        let da_togliere: Vec<String> = self
            .voci_iso
            .iter()
            .filter(|(_, sel)| *sel)
            .map(|(v, _)| v.percorso.clone())
            .collect();
        if da_togliere.is_empty() {
            return;
        }
        for voce in &da_togliere {
            let target = cartella.join(voce.replace('/', std::path::MAIN_SEPARATOR_STR));
            let esito = if target.is_dir() {
                std::fs::remove_dir_all(&target)
            } else {
                std::fs::remove_file(&target)
            };
            if let Err(e) = esito {
                self.stato = Stato::Errore(format!("Impossibile rimuovere {voce}: {e}"));
                return;
            }
        }
        self.voci_iso = iso::elenca_cartella(&cartella)
            .into_iter()
            .map(|v| (v, false))
            .collect();
        self.stato = Stato::Pronto;
    }

    fn aggiungi_a_iso(&mut self, percorsi: Vec<PathBuf>) {
        let Some(cartella) = self.cartella_lavoro.clone() else {
            return;
        };
        for percorso in percorsi {
            let nome = match percorso.file_name() {
                Some(n) => n.to_os_string(),
                None => continue,
            };
            if let Err(e) = burn::copia_in(&percorso, &cartella.join(nome)) {
                self.stato = Stato::Errore(e);
                return;
            }
        }
        self.voci_iso = iso::elenca_cartella(&cartella)
            .into_iter()
            .map(|v| (v, false))
            .collect();
        self.stato = Stato::Pronto;
    }

    fn salva_iso(&mut self) {
        let Some(cartella) = self.cartella_lavoro.clone() else {
            return;
        };
        let nome_suggerito = self
            .iso_sorgente
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| format!("{} modificata.iso", n.to_string_lossy()))
            .unwrap_or_else(|| "discforge.iso".into());
        let Some(destinazione) = rfd::FileDialog::new()
            .add_filter("Immagini ISO", &["iso"])
            .set_file_name(nome_suggerito)
            .save_file()
        else {
            return;
        };
        self.job = Some(BurnJob::start(
            Sorgente::SalvaIso {
                cartella,
                etichetta: self.etichetta.trim().to_string(),
                destinazione,
            },
            String::new(),
            None,
        ));
        self.progresso = 0.0;
        self.fase = String::new();
        self.stato = Stato::Lavorando;
    }

    /// Spazio che la masterizzazione occuperà sul disco.
    fn occupato(&self) -> u64 {
        match self.modalita {
            Modalita::Immagine => self.dimensione_iso,
            Modalita::Dati => (self.totale_dati() as f64 * OVERHEAD) as u64,
            Modalita::Modifica => (self.totale_iso() as f64 * OVERHEAD) as u64,
            Modalita::Copia => 0,
        }
    }

    fn pronto(&self) -> bool {
        match self.modalita {
            Modalita::Immagine => self.iso.is_some(),
            Modalita::Dati => !self.voci.is_empty() && !self.etichetta.trim().is_empty(),
            Modalita::Modifica => {
                self.cartella_lavoro.is_some()
                    && !self.voci_iso.is_empty()
                    && !self.etichetta.trim().is_empty()
            }
            Modalita::Copia => self.sorgente_copia.is_some(),
        }
    }

    fn avvia(&mut self) {
        let etichetta = self.etichetta.trim().to_string();
        let sorgente = match self.modalita {
            Modalita::Immagine => match &self.iso {
                Some(p) => Sorgente::Immagine(p.clone()),
                None => return,
            },
            Modalita::Dati => Sorgente::Dati {
                voci: self.voci.iter().map(|v| v.percorso.clone()).collect(),
                etichetta,
                multisessione: self.multisessione,
                udf: self.filesystem == FileSystem::Udf,
                verifica: self.verifica,
            },
            Modalita::Modifica => match &self.cartella_lavoro {
                Some(c) => Sorgente::Cartella {
                    cartella: c.clone(),
                    etichetta,
                    udf: false,
                    multisessione: false,
                    verifica: self.verifica,
                },
                None => return,
            },
            Modalita::Copia => match &self.sorgente_copia {
                Some(s) => Sorgente::Copia {
                    sorgente: s.clone(),
                    etichetta: if etichetta.is_empty() {
                        "COPIA".into()
                    } else {
                        etichetta
                    },
                    verifica: self.verifica,
                },
                None => return,
            },
        };
        let Some(master) = self.masterizzatore() else {
            self.stato = Stato::Errore("Nessun masterizzatore selezionato".into());
            return;
        };
        let settori = self.settori_al_secondo();
        self.job = Some(BurnJob::start(sorgente, master, settori));
        self.progresso = 0.0;
        self.fase = String::new();
        self.stato = Stato::Lavorando;
    }

    fn annulla(&mut self) {
        if let Some(job) = &self.job {
            job.annulla();
        }
    }

    fn aggiorna_job(&mut self) {
        let mut termina = false;
        if let Some(job) = &self.job {
            while let Ok(msg) = job.rx.try_recv() {
                match msg {
                    BurnMsg::Progresso(p) => self.progresso = p,
                    BurnMsg::Fase(f) => self.fase = f,
                    BurnMsg::Fine(Ok(())) => {
                        self.progresso = 1.0;
                        self.stato = Stato::Completato;
                        termina = true;
                    }
                    BurnMsg::Fine(Err(e)) => {
                        self.stato = Stato::Errore(e);
                        termina = true;
                    }
                }
            }
        }
        if termina {
            self.job = None;
            self.aggiorna_stato_supporto();
        }
    }

    fn testo_stato(&self) -> (String, egui::Color32) {
        match &self.stato {
            Stato::Pronto => ("Pronto".to_string(), egui::Color32::GRAY),
            Stato::Lavorando => {
                if self.fase.is_empty() {
                    ("Avvio...".to_string(), BLU)
                } else {
                    (self.fase.clone(), BLU)
                }
            }
            Stato::Completato => (
                "Operazione completata".to_string(),
                egui::Color32::from_rgb(110, 200, 120),
            ),
            Stato::Errore(e) => (format!("Errore: {e}"), ROSSO),
        }
    }

    /// Pulsanti di avvio, salvataggio e annullamento, in una riga.
    fn pulsanti_azione(&mut self, ui: &mut egui::Ui, in_corso: bool, troppo_grande: bool) {
        let serve_masterizzatore =
            self.modalita != Modalita::Modifica || self.cartella_lavoro.is_some();

        let puo_avviare = self.pronto()
            && !in_corso
            && !troppo_grande
            && (!serve_masterizzatore || !self.masterizzatori.is_empty());
        let etichetta_avvio = match self.modalita {
            Modalita::Copia => "Copia",
            _ => "Masterizza",
        };
        if ui
            .add_enabled(puo_avviare, egui::Button::new(etichetta_avvio))
            .clicked()
        {
            self.avvia();
        }
        if self.modalita == Modalita::Modifica
            && ui
                .add_enabled(
                    !in_corso && self.cartella_lavoro.is_some(),
                    egui::Button::new("Salva ISO..."),
                )
                .clicked()
        {
            self.salva_iso();
        }
        if ui
            .add_enabled(in_corso, egui::Button::new("Annulla"))
            .clicked()
        {
            self.annulla();
        }
        if self.modalita == Modalita::Modifica && self.cartella_lavoro.is_some() {
            ui.weak(format!("Disco: {}", self.nome_masterizzatore()));
        }
    }

    /// Barra dello spazio occupato sul supporto scelto.
    fn barra_spazio(&self, ui: &mut egui::Ui, occupato: u64, capacita: u64, troppo_grande: bool) {
        let frazione = (occupato as f32 / capacita as f32).min(1.0);
        let colore = if troppo_grande { ROSSO } else { BLU };
        ui.add(
            egui::ProgressBar::new(frazione)
                .fill(colore)
                .text(format!(
                    "{} / {}",
                    formato_byte(occupato),
                    formato_byte(capacita)
                )),
        );
        if troppo_grande {
            ui.colored_label(ROSSO, "I dati non entrano nel supporto scelto");
        }
    }

    /// Riga per scegliere la velocità di scrittura.
    fn scelta_velocita(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Velocità:");
            let testo = match self.velocita {
                None => "Automatica".to_string(),
                Some(v) => format!("{v}x"),
            };
            egui::ComboBox::from_id_salt("velocita")
                .selected_text(testo)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.velocita, None, "Automatica");
                    for v in VELOCITA {
                        ui.selectable_value(&mut self.velocita, Some(v), format!("{v}x"));
                    }
                });
        })
        .response
        .on_hover_text("Automatica usa la velocità più alta che il supporto permette");
    }

    /// Combo del masterizzatore: si può scegliere se ce n'è più di uno.
    fn combo_masterizzatore(&mut self, ui: &mut egui::Ui) {
        if self.masterizzatori.is_empty() {
            ui.colored_label(ROSSO, "nessuno");
            return;
        }
        if self.masterizzatori.len() == 1 {
            ui.label(self.masterizzatori[0].nome.clone());
            return;
        }
        let attuale = self.masterizzatori[self.master_idx].nome.clone();
        let mut scelta = self.master_idx;
        egui::ComboBox::from_id_salt("masterizzatore")
            .selected_text(attuale)
            .width(230.0)
            .show_ui(ui, |ui| {
                for (i, m) in self.masterizzatori.iter().enumerate() {
                    ui.selectable_value(&mut scelta, i, m.nome.as_str());
                }
            });
        if scelta != self.master_idx {
            self.master_idx = scelta;
            self.aggiorna_stato_supporto();
        }
    }

    /// Opzioni comuni: etichetta, supporto, spazio, velocità, verifica.
    fn opzioni_condivise(
        &mut self,
        ui: &mut egui::Ui,
        occupato: u64,
        capacita: u64,
        troppo_grande: bool,
    ) {
        self.scelta_velocita(ui);
        if self.modalita != Modalita::Copia {
            ui.horizontal(|ui| {
                ui.label("Etichetta:");
                ui.add_enabled(
                    self.modalita != Modalita::Immagine,
                    egui::TextEdit::singleline(&mut self.etichetta)
                        .char_limit(32)
                        .desired_width(140.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Supporto:");
                egui::ComboBox::from_id_salt("supporto")
                    .selected_text(self.supporto.nome())
                    .show_ui(ui, |ui| {
                        for s in [Supporto::Cd, Supporto::Dvd, Supporto::DvdDl, Supporto::Bd] {
                            ui.selectable_value(&mut self.supporto, s, s.nome());
                        }
                    });
            });
            self.barra_spazio(ui, occupato, capacita, troppo_grande);
        }
        if self.modalita == Modalita::Dati {
            ui.horizontal(|ui| {
                ui.label("File system:");
                egui::ComboBox::from_id_salt("filesystem")
                    .selected_text(self.filesystem.nome())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.filesystem,
                            FileSystem::Iso9660Joliet,
                            FileSystem::Iso9660Joliet.nome(),
                        );
                        ui.selectable_value(
                            &mut self.filesystem,
                            FileSystem::Udf,
                            FileSystem::Udf.nome(),
                        );
                    });
            });
            ui.checkbox(&mut self.multisessione, "Multisessione").on_hover_text(
                "Aggiunge una nuova sessione a un disco già scritto, \
                 senza cancellare le sessioni precedenti.",
            );
        }
        if self.modalita != Modalita::Immagine {
            ui.checkbox(&mut self.verifica, "Verifica dopo la scrittura");
        }
    }

    /// Riga in alto: disco animato, masterizzatore, modalità.
    fn intestazione(&mut self, ui: &mut egui::Ui, in_corso: bool) {
        ui.horizontal(|ui| {
            disc::mostra(ui, self.disco_angolo, 88.0);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label("Masterizzatore:");
                    self.combo_masterizzatore(ui);
                    if ui
                        .add_enabled(!in_corso, egui::Button::new("Aggiorna"))
                        .on_hover_text("Cerca di nuovo i masterizzatori collegati")
                        .clicked()
                    {
                        self.aggiorna_masterizzatori();
                    }
                });

                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.modalita, Modalita::Dati, "Nuovo disco");
                    ui.selectable_value(&mut self.modalita, Modalita::Immagine, "Immagine ISO");
                    ui.selectable_value(&mut self.modalita, Modalita::Modifica, "Modifica ISO");
                    ui.selectable_value(&mut self.modalita, Modalita::Copia, "Copia disco");
                });

                ui.add_space(2.0);
                if self.masterizzatori.is_empty() {
                    #[cfg(windows)]
                    ui.colored_label(
                        ROSSO,
                        "Nessuna unità trovata. Controlla il collegamento e premi Aggiorna.",
                    );
                    #[cfg(not(windows))]
                    ui.colored_label(
                        ROSSO,
                        "La masterizzazione è disponibile solo su Windows.",
                    );
                } else if !self.stato_supporto.is_empty() {
                    ui.weak(&self.stato_supporto);
                }
            });
        });
    }
}

/// Stile comune: carattere un poco più grande e più spazio tra i controlli.
fn stile_interfaccia() -> egui::Style {
    let mut stile = egui::Style::default();
    stile.text_styles = [
        (egui::TextStyle::Small, egui::FontId::proportional(13.0)),
        (egui::TextStyle::Body, egui::FontId::proportional(15.5)),
        (egui::TextStyle::Button, egui::FontId::proportional(15.5)),
        (egui::TextStyle::Heading, egui::FontId::proportional(22.0)),
        (egui::TextStyle::Monospace, egui::FontId::monospace(14.5)),
    ]
    .into();
    stile.spacing.item_spacing = egui::vec2(8.0, 7.0);
    stile.spacing.button_padding = egui::vec2(9.0, 4.0);
    stile.spacing.interact_size.y = 27.0;
    stile
}

/// Colori del tema, con bordi e selezioni più marcati.
fn stile_visuale(tema_scuro: bool) -> egui::Visuals {
    let mut v = if tema_scuro {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let bordo = if tema_scuro {
        egui::Color32::from_gray(110)
    } else {
        egui::Color32::from_gray(140)
    };
    v.selection.bg_fill = ACCENTO;
    v.selection.stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, bordo);
    let colore_testo = v.widgets.inactive.fg_stroke.color;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, bordo);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, colore_testo);
    v.widgets.inactive.rounding = egui::Rounding::same(4.0);
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0, bordo);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0, colore_testo);
    v.widgets.open.rounding = egui::Rounding::same(4.0);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.5, ACCENTO);
    v.widgets.active.bg_stroke = egui::Stroke::new(2.0, ACCENTO);
    v
}

/// File che ricorda il tema predefinito.
fn percorso_impostazioni() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("discforge-cp").join("impostazioni.txt"))
}

fn leggi_tema_predefinito() -> Option<bool> {
    let testo = std::fs::read_to_string(percorso_impostazioni()?).ok()?;
    for riga in testo.lines() {
        match riga.trim() {
            "tema=scuro" => return Some(true),
            "tema=chiaro" => return Some(false),
            _ => {}
        }
    }
    None
}

fn salva_tema_predefinito(tema_scuro: bool) {
    let Some(percorso) = percorso_impostazioni() else {
        return;
    };
    if let Some(cartella) = percorso.parent() {
        let _ = std::fs::create_dir_all(cartella);
    }
    let testo = if tema_scuro {
        "tema=scuro\n"
    } else {
        "tema=chiaro\n"
    };
    let _ = std::fs::write(percorso, testo);
}

fn formato_byte(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.2} GB", b as f64 / 1e9)
    } else if b >= 1_000_000 {
        format!("{:.1} MB", b as f64 / 1e6)
    } else {
        format!("{} KB", b / 1000)
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.mostra(ctx);
    }
}

impl App {
    /// Disegna tutta l'interfaccia. Separata da `update` per poterla provare senza finestra.
    fn mostra(&mut self, ctx: &egui::Context) {
        ctx.set_style(stile_interfaccia());
        ctx.set_visuals(stile_visuale(self.tema_scuro));

        self.aggiorna_job();

        // Animazione: il disco accelera durante la masterizzazione e frena a fine lavoro
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let in_corso = self.job.is_some();
        let velocita_target = if in_corso { 10.0 } else { 0.0 };
        self.disco_velocita += (velocita_target - self.disco_velocita) * (dt * 3.0).min(1.0);
        self.disco_angolo = (self.disco_angolo + self.disco_velocita * dt) % std::f32::consts::TAU;
        if in_corso || self.disco_velocita > 0.01 {
            ctx.request_repaint();
        }

        let occupato = self.occupato();
        let capacita = self.supporto.capacita();
        let troppo_grande = occupato > capacita;

        egui::TopBottomPanel::top("barra").show(ctx, |ui| {
            ui.add_space(1.0);
            ui.horizontal(|ui| {
                ui.heading("Discforge CP");
                ui.weak(format!("v{VERSION}"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button("\u{2699}")
                        .on_hover_text("Impostazioni")
                        .clicked()
                    {
                        self.mostra_impostazioni = true;
                    }
                    if ui
                        .button("Tema")
                        .on_hover_text("Passa al tema chiaro o scuro")
                        .clicked()
                    {
                        self.tema_scuro = !self.tema_scuro;
                        salva_tema_predefinito(self.tema_scuro);
                    }
                });
            });
            ui.add_space(1.0);
        });

        egui::TopBottomPanel::bottom("stato").show(ctx, |ui| {
            ui.add_space(1.0);
            ui.horizontal(|ui| {
                let (testo, colore) = self.testo_stato();
                ui.colored_label(colore, testo);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if in_corso || self.progresso > 0.0 {
                        ui.add(
                            egui::ProgressBar::new(self.progresso)
                                .desired_width(240.0)
                                .show_percentage(),
                        );
                    }
                });
            });
            ui.add_space(1.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.intestazione(ui, in_corso);
            ui.add_space(2.0);
            ui.separator();

            let larghezza = ui.available_width();
            let altezza = ui.available_height();

            match self.modalita {
                Modalita::Dati => {
                    // Due colonne: opzioni a sinistra, file da masterizzare a destra.
                    let sx = (larghezza * 0.36).clamp(290.0, 380.0);
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(sx, altezza),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                self.opzioni_condivise(ui, occupato, capacita, troppo_grande);
                                let spazio =
                                    (ui.available_height() - ALTEZZA_PULSANTI).max(0.0);
                                ui.add_space(spazio);
                                ui.horizontal_wrapped(|ui| {
                                    self.pulsanti_azione(ui, in_corso, troppo_grande);
                                });
                            },
                        );
                        ui.separator();
                        ui.allocate_ui_with_layout(
                            egui::vec2((larghezza - sx - 18.0).max(220.0), altezza),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
                                    if ui.button("Aggiungi file...").clicked() {
                                        self.aggiungi_file();
                                    }
                                    if ui.button("Aggiungi cartella...").clicked() {
                                        self.aggiungi_cartella();
                                    }
                                    let c_selezionate =
                                        self.voci.iter().any(|v| v.selezionata);
                                    if ui
                                        .add_enabled(
                                            c_selezionate,
                                            egui::Button::new("Rimuovi"),
                                        )
                                        .clicked()
                                    {
                                        self.rimuovi_selezionate();
                                    }
                                    if ui
                                        .add_enabled(
                                            !self.voci.is_empty(),
                                            egui::Button::new("Svuota"),
                                        )
                                        .clicked()
                                    {
                                        self.voci.clear();
                                    }
                                });

                                let altezza_lista =
                                    (ui.available_height() - 20.0).max(80.0);
                                egui::ScrollArea::vertical()
                                    .max_height(altezza_lista)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if self.voci.is_empty() {
                                            ui.weak(
                                                "Nessun elemento. Aggiungi file o cartelle.",
                                            );
                                        }
                                        for v in self.voci.iter_mut() {
                                            let icona = if v.cartella {
                                                "[DIR]"
                                            } else {
                                                "[FILE]"
                                            };
                                            let testo = format!(
                                                "{icona} {}  ({})",
                                                v.nome(),
                                                formato_byte(v.byte)
                                            );
                                            ui.checkbox(&mut v.selezionata, testo);
                                        }
                                    });
                                ui.weak(format!(
                                    "Totale: {} in {} elementi",
                                    formato_byte(self.totale_dati()),
                                    self.voci.len()
                                ));
                            },
                        );
                    });
                }
                Modalita::Immagine => {
                    self.opzioni_condivise(ui, occupato, capacita, troppo_grande);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Sfoglia...").clicked() {
                            self.seleziona_iso();
                        }
                        match &self.iso {
                            Some(p) => {
                                ui.add(
                                    egui::Label::new(egui::RichText::new(
                                        p.display().to_string(),
                                    )
                                    .monospace())
                                    .truncate(),
                                )
                                .on_hover_text(p.display().to_string());
                                ui.weak(formato_byte(self.dimensione_iso));
                            }
                            None => {
                                ui.weak("Nessun file ISO scelto.");
                            }
                        }
                    });
                    ui.weak("L'immagine viene scritta sul disco così com'è.");
                    let spazio = (ui.available_height() - ALTEZZA_PULSANTI).max(0.0);
                    ui.add_space(spazio);
                    ui.horizontal_wrapped(|ui| {
                        self.pulsanti_azione(ui, in_corso, troppo_grande);
                    });
                }
                Modalita::Modifica => {
                    self.opzioni_condivise(ui, occupato, capacita, troppo_grande);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!in_corso, egui::Button::new("Apri ISO..."))
                            .clicked()
                        {
                            self.apri_iso_modifica();
                        }
                        let aperta = self.cartella_lavoro.is_some();
                        if ui
                            .add_enabled(
                                aperta && !in_corso,
                                egui::Button::new("Aggiungi file..."),
                            )
                            .clicked()
                        {
                            if let Some(percorsi) = rfd::FileDialog::new().pick_files() {
                                self.aggiungi_a_iso(percorsi);
                            }
                        }
                        if ui
                            .add_enabled(
                                aperta && !in_corso,
                                egui::Button::new("Aggiungi cartella..."),
                            )
                            .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                self.aggiungi_a_iso(vec![p]);
                            }
                        }
                        let selezionate = self.voci_iso.iter().any(|(_, s)| *s);
                        if ui
                            .add_enabled(
                                aperta && !in_corso && selezionate,
                                egui::Button::new("Rimuovi"),
                            )
                            .clicked()
                        {
                            self.rimuovi_da_iso();
                        }
                    });

                    if let (Some(origine), Some(_)) = (&self.iso_sorgente, &self.cartella_lavoro) {
                        ui.weak(format!(
                            "Immagine aperta: {} - nomi {}",
                            origine.display(),
                            if self.iso_joliet {
                                "Joliet"
                            } else {
                                "ISO 9660, senza Joliet"
                            },
                        ));
                        let files = self.voci_iso.iter().filter(|(v, _)| !v.cartella).count();
                        let cartelle = self.voci_iso.len() - files;
                        let altezza_lista = (ui.available_height() - 26.0).max(80.0);
                        egui::ScrollArea::vertical()
                            .max_height(altezza_lista)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if self.voci_iso.is_empty() {
                                    ui.weak("L'immagine non contiene elementi.");
                                }
                                for (voce, selezionata) in self.voci_iso.iter_mut() {
                                    let testo = if voce.cartella {
                                        format!("[DIR] {}", voce.percorso)
                                    } else {
                                        format!(
                                            "[FILE] {}  ({})",
                                            voce.percorso,
                                            formato_byte(voce.byte)
                                        )
                                    };
                                    ui.checkbox(selezionata, testo);
                                }
                            });
                        ui.weak(format!(
                            "Contenuto: {} file, {} cartelle, {}",
                            files,
                            cartelle,
                            formato_byte(self.totale_iso())
                        ));
                    } else {
                        ui.weak(
                            "Apri un'immagine ISO per vederne il contenuto. Puoi togliere \
                             o aggiungere file e poi salvarla o masterizzarla.",
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        self.pulsanti_azione(ui, in_corso, troppo_grande);
                    });
                }
                Modalita::Copia => {
                    ui.horizontal(|ui| {
                        ui.label("Disco sorgente:");
                        if self.unita_ottiche.is_empty() {
                            match &self.sorgente_copia {
                                Some(p) => {
                                    ui.monospace(p.display().to_string());
                                }
                                None => {
                                    ui.colored_label(ROSSO, "nessuna unità ottica trovata");
                                }
                            }
                        } else {
                            let scelto = self
                                .sorgente_copia
                                .as_ref()
                                .and_then(|p| self.unita_ottiche.iter().find(|u| &u.percorso == p))
                                .map(|u| u.etichetta())
                                .unwrap_or_else(|| "Scegli un'unità".into());
                            let mut scelta = self.sorgente_copia.clone();
                            egui::ComboBox::from_id_salt("sorgente_copia")
                                .selected_text(scelto)
                                .width(250.0)
                                .show_ui(ui, |ui| {
                                    for u in &self.unita_ottiche {
                                        ui.selectable_value(
                                            &mut scelta,
                                            Some(u.percorso.clone()),
                                            u.etichetta(),
                                        );
                                    }
                                });
                            if scelta != self.sorgente_copia {
                                self.sorgente_copia = scelta;
                                self.stato = Stato::Pronto;
                            }
                        }
                        if ui
                            .add_enabled(!in_corso, egui::Button::new("Sfoglia..."))
                            .on_hover_text("Scegli una cartella con i file del disco sorgente")
                            .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                self.sorgente_copia = Some(p);
                                self.stato = Stato::Pronto;
                            }
                        }
                        if ui
                            .add_enabled(!in_corso, egui::Button::new("Aggiorna"))
                            .on_hover_text("Cerca di nuovo i masterizzatori e le unità ottiche")
                            .clicked()
                        {
                            self.aggiorna_masterizzatori();
                            self.aggiorna_unita();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Masterizzatore:");
                        self.combo_masterizzatore(ui);
                    });
                    ui.weak(
                        "I file del disco sorgente vengono scritti sul disco vuoto \
                         del masterizzatore scelto. I dischi audio non sono supportati.",
                    );
                    ui.horizontal_wrapped(|ui| {
                        self.pulsanti_azione(ui, in_corso, troppo_grande);
                    });
                }
            }
        });

        egui::Window::new("Impostazioni")
            .open(&mut self.mostra_impostazioni)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading("Tema predefinito");
                let mut scelta = self.tema_scuro;
                ui.horizontal(|ui| {
                    ui.radio_value(&mut scelta, true, "Scuro");
                    ui.radio_value(&mut scelta, false, "Chiaro");
                });
                ui.weak("Il tema predefinito si applica all'avvio del programma.");
                if scelta != self.tema_scuro {
                    self.tema_scuro = scelta;
                    salva_tema_predefinito(scelta);
                }

                ui.separator();

                ui.heading("Info");
                ui.label("Discforge CP");
                ui.label(format!("Versione {VERSION}"));
                ui.add_space(6.0);
                ui.label("Con Discforge CP puoi:");
                ui.label("- scegliere il masterizzatore rilevato dal sistema;");
                ui.label("- masterizzare immagini ISO esistenti su CD, DVD o Blu-ray;");
                ui.label("- creare nuovi dischi da singoli file o da intere cartelle;");
                ui.label("- aprire una ISO, modificarla e salvarla o masterizzarla;");
                ui.label("- scegliere il file system (ISO 9660 con Joliet oppure UDF);");
                ui.label("- aggiungere una sessione a un disco già scritto (multisessione);");
                ui.label("- copiare i file di un disco ottico su un disco vuoto;");
                ui.label("- controllare lo spazio disponibile prima di avviare la scrittura;");
                ui.label("- seguire il progresso e annullare l'operazione in qualsiasi momento.");
                ui.add_space(6.0);
                ui.weak("Scritto in Rust con interfaccia egui. Scrittura su disco con IMAPI2.");
            });
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    /// Disegna ogni modalità a due dimensioni di finestra, senza aprire una finestra.
    #[test]
    fn l_interfaccia_si_disegna() {
        let dimensioni = [egui::vec2(1020.0, 620.0), egui::vec2(860.0, 540.0)];
        for dimensione in dimensioni {
            for modalita in [
                Modalita::Dati,
                Modalita::Immagine,
                Modalita::Modifica,
                Modalita::Copia,
            ] {
                let ctx = egui::Context::default();
                let mut app = App::default();
                app.modalita = modalita;
                let ingresso = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        dimensione,
                    )),
                    ..Default::default()
                };
                for _ in 0..2 {
                    let _ = ctx.run(ingresso.clone(), |ctx| app.mostra(ctx));
                }
            }
        }
    }
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1020.0, 620.0])
        .with_min_inner_size([860.0, 540.0])
        .with_title(format!("Discforge CP {VERSION}"));
    if let Ok(icona) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/discforge-256.png"))
    {
        viewport = viewport.with_icon(icona);
    }

    let opzioni = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Discforge CP",
        opzioni,
        Box::new(|_cc| Ok(Box::new(App::default()))),
    )
}
