use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use crate::iso;

#[cfg(windows)]
use crate::imapi;

/// Un masterizzatore collegato al computer.
#[derive(Clone)]
pub struct Masterizzatore {
    /// Identificativo univoco usato da IMAPI2.
    pub id: String,
    /// Nome mostrato nell'interfaccia.
    pub nome: String,
}

/// Un'unità ottica collegata al computer, usata come disco sorgente.
#[derive(Clone)]
pub struct UnitaOttica {
    /// Percorso dell'unità, per esempio `D:\\`.
    pub percorso: PathBuf,
    /// Nome del volume, se leggibile.
    pub nome: String,
}

impl UnitaOttica {
    /// Testo mostrato nella lista delle unità.
    pub fn etichetta(&self) -> String {
        let percorso = self.percorso.display().to_string();
        if self.nome.trim().is_empty() {
            percorso
        } else {
            format!("{} ({})", self.nome.trim(), percorso)
        }
    }
}

pub enum BurnMsg {
    Progresso(f32),
    Fase(String),
    Fine(Result<(), String>),
}

/// Cosa fare: masterizzare un'immagine, masterizzare dati, copiare un disco
/// oppure salvare una nuova immagine ISO su file.
#[derive(Clone)]
pub enum Sorgente {
    Immagine(PathBuf),
    Dati {
        voci: Vec<PathBuf>,
        etichetta: String,
        multisessione: bool,
        udf: bool,
        verifica: bool,
    },
    /// Masterizza il contenuto di una cartella di lavoro.
    Cartella {
        cartella: PathBuf,
        etichetta: String,
        udf: bool,
        multisessione: bool,
        verifica: bool,
    },
    /// Copia i file di un disco sorgente su un disco vuoto.
    Copia {
        sorgente: PathBuf,
        etichetta: String,
        verifica: bool,
    },
    /// Crea un file .iso dal contenuto di una cartella.
    SalvaIso {
        cartella: PathBuf,
        etichetta: String,
        destinazione: PathBuf,
    },
}

pub struct BurnJob {
    pub rx: mpsc::Receiver<BurnMsg>,
    annulla: Arc<AtomicBool>,
}

impl BurnJob {
    /// `settori` è la velocità richiesta in settori al secondo; `None` usa la
    /// velocità più alta che il supporto permette.
    pub fn start(sorgente: Sorgente, masterizzatore: String, settori: Option<i32>) -> Self {
        let (tx, rx) = mpsc::channel();
        let annulla = Arc::new(AtomicBool::new(false));
        let flag = annulla.clone();

        thread::spawn(move || {
            let esito = esegui(&sorgente, &masterizzatore, settori, &flag, &tx);
            let _ = tx.send(BurnMsg::Fine(esito));
        });

        Self { rx, annulla }
    }

    pub fn annulla(&self) {
        self.annulla.store(true, Ordering::Relaxed);
    }
}

/// Elenco delle unità ottiche collegate (i dischi sorgente possibili).
pub fn unita_ottiche() -> Vec<UnitaOttica> {
    #[cfg(windows)]
    {
        imapi::unita_ottiche()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Elenco dei masterizzatori presenti.
pub fn masterizzatori() -> Vec<Masterizzatore> {
    #[cfg(windows)]
    {
        imapi::masterizzatori().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Stato del disco inserito nel masterizzatore, se leggibile.
pub fn stato_supporto(id: &str) -> Option<String> {
    #[cfg(windows)]
    {
        imapi::stato_supporto(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        None
    }
}

/// Dimensione totale di un file o di una cartella (ricorsiva).
pub fn dimensione(percorso: &Path) -> u64 {
    match fs::metadata(percorso) {
        Ok(m) if m.is_dir() => fs::read_dir(percorso)
            .map(|rd| rd.flatten().map(|e| dimensione(&e.path())).sum())
            .unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Voci di primo livello di una cartella (o di un disco montato).
pub fn voci_radice(percorso: &Path) -> Vec<PathBuf> {
    let mut voci: Vec<PathBuf> = match fs::read_dir(percorso) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    };
    voci.sort();
    voci
}

/// Copia un file o una cartella in una destinazione.
pub fn copia_in(origine: &Path, destinazione: &Path) -> Result<(), String> {
    let meta = fs::metadata(origine).map_err(|e| format!("Impossibile leggere {origine:?}: {e}"))?;
    if meta.is_dir() {
        fs::create_dir_all(destinazione)
            .map_err(|e| format!("Impossibile creare la cartella: {e}"))?;
        for voce in voci_radice(origine) {
            let nome = match voce.file_name() {
                Some(n) => n.to_os_string(),
                None => continue,
            };
            copia_in(&voce, &destinazione.join(nome))?;
        }
    } else {
        fs::copy(origine, destinazione)
            .map_err(|e| format!("Impossibile copiare {origine:?}: {e}"))?;
    }
    Ok(())
}

fn esegui(
    sorgente: &Sorgente,
    masterizzatore: &str,
    settori: Option<i32>,
    annulla: &AtomicBool,
    tx: &mpsc::Sender<BurnMsg>,
) -> Result<(), String> {
    match sorgente {
        Sorgente::SalvaIso {
            cartella,
            etichetta,
            destinazione,
        } => {
            let _ = tx.send(BurnMsg::Fase("Creazione dell'immagine ISO...".into()));
            let _ = tx.send(BurnMsg::Progresso(0.2));
            let dimensione = iso::crea(cartella, etichetta, destinazione)?;
            if annulla.load(Ordering::Relaxed) {
                return Err("Operazione annullata".into());
            }
            let _ = tx.send(BurnMsg::Progresso(1.0));
            let _ = tx.send(BurnMsg::Fase(format!(
                "Immagine salvata ({} MB)",
                dimensione / 1_000_000
            )));
            Ok(())
        }
        _ => {
            if masterizzatore.is_empty() {
                return Err("Nessun masterizzatore selezionato".into());
            }
            #[cfg(windows)]
            {
                imapi::esegui(sorgente, masterizzatore, settori, annulla, tx)
            }
            #[cfg(not(windows))]
            {
                let _ = (sorgente, masterizzatore, settori, annulla, tx);
                Err("La masterizzazione è disponibile solo su Windows".into())
            }
        }
    }
}
