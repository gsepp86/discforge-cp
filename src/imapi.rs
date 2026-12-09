//! Masterizzazione reale su Windows tramite IMAPI2.
//!
//! Il modulo elenca i masterizzatori collegati (IMAPI2 Disc Master) e scrive i
//! dischi dati con il file system creato da Windows, oppure scrive un'immagine
//! ISO esistente in modalità raw.

#![cfg(windows)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows::core::{BSTR, GUID, HSTRING, Interface, IUnknown, Result as WinResult};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW, FILE_ATTRIBUTE_NORMAL,
};
use windows::Win32::Storage::Imapi::{
    FsiFileSystems, IBurnVerification, IDiscFormat2Data, IDiscFormat2RawCD, IDiscMaster2,
    IDiscRecorder2, IFileSystemImage, IMAPI_BURN_VERIFICATION_LEVEL,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IStream, CLSCTX_ALL, COINIT_MULTITHREADED,
    STGM_READ,
};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;

use crate::burn::{self, BurnMsg, Masterizzatore, Sorgente, UnitaOttica};

/// Valore restituito da `GetDriveTypeW` per un'unità a disco ottico.
const DRIVE_CDROM: u32 = 5;

// Identificativi delle classi COM di IMAPI2 (imapi2.idl e imapi2fs.idl).
const CLSID_MASTER: GUID = GUID::from_u128(0x2735412E_7F64_5B0F_8F00_5D77AFBE261E);
const CLSID_RECORDER: GUID = GUID::from_u128(0x2735412D_7F64_5B0F_8F00_5D77AFBE261E);
const CLSID_DATA: GUID = GUID::from_u128(0x2735412A_7F64_5B0F_8F00_5D77AFBE261E);
const CLSID_RAWCD: GUID = GUID::from_u128(0x27354128_7F64_5B0F_8F00_5D77AFBE261E);
const CLSID_FSI: GUID = GUID::from_u128(0x2C941FC5_975B_59BE_A960_9A2A262853A5);

/// Inizializza COM per il thread corrente e lo chiude all'uscita.
struct Com {
    attivo: bool,
}

impl Com {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self { attivo: hr.is_ok() }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.attivo {
            unsafe { CoUninitialize() };
        }
    }
}

fn crea<T: Interface>(clsid: &GUID) -> WinResult<T> {
    unsafe { CoCreateInstance(clsid, None::<&IUnknown>, CLSCTX_ALL) }
}

fn apri_recorder(id: &str) -> WinResult<IDiscRecorder2> {
    let recorder: IDiscRecorder2 = crea(&CLSID_RECORDER)?;
    unsafe { recorder.InitializeDiscRecorder(&BSTR::from(id))? };
    Ok(recorder)
}

/// Elenco dei masterizzatori installati.
pub fn masterizzatori() -> WinResult<Vec<Masterizzatore>> {
    let _com = Com::new();
    let master: IDiscMaster2 = crea(&CLSID_MASTER)?;
    let quanti = unsafe { master.Count()? };
    let mut elenco = Vec::new();
    for i in 0..quanti {
        let Ok(id) = (unsafe { master.get_Item(i) }) else {
            continue;
        };
        let id = id.to_string();
        let nome = match apri_recorder(&id) {
            Ok(r) => {
                let vendor = unsafe { r.VendorId() }
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                let modello = unsafe { r.ProductId() }
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                let testo = format!("{} {}", vendor.trim(), modello.trim())
                    .trim()
                    .to_string();
                if testo.is_empty() {
                    format!("Masterizzatore {}", elenco.len() + 1)
                } else {
                    testo
                }
            }
            Err(_) => format!("Masterizzatore {}", elenco.len() + 1),
        };
        elenco.push(Masterizzatore { id, nome });
    }
    Ok(elenco)
}

/// Unità ottiche collegate, da usare come dischi sorgente per la copia.
pub fn unita_ottiche() -> Vec<UnitaOttica> {
    let mut elenco = Vec::new();
    let mut buffer = [0u16; 512];
    let quanti = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
    if quanti == 0 || quanti > buffer.len() {
        return elenco;
    }
    let mut inizio = 0;
    for i in 0..quanti {
        if buffer[i] != 0 {
            continue;
        }
        if inizio == i {
            break;
        }
        let radice = String::from_utf16_lossy(&buffer[inizio..i]);
        inizio = i + 1;
        let nome = HSTRING::from(radice.as_str());
        if unsafe { GetDriveTypeW(&nome) } != DRIVE_CDROM {
            continue;
        }
        let mut etichetta = [0u16; 261];
        let volume = unsafe {
            GetVolumeInformationW(
                &nome,
                Some(&mut etichetta),
                None,
                None,
                None,
                None,
            )
            .ok()
            .map(|_| {
                let fine = etichetta.iter().position(|c| *c == 0).unwrap_or(0);
                String::from_utf16_lossy(&etichetta[..fine])
            })
            .unwrap_or_default()
        };
        elenco.push(UnitaOttica {
            percorso: PathBuf::from(&radice),
            nome: volume,
        });
    }
    elenco
}

fn giga(settori: i32) -> String {
    format!("{:.2} GB", settori.max(0) as f64 * 2048.0 / 1e9)
}

/// Stato del disco inserito nel masterizzatore.
pub fn stato_supporto(id: &str) -> Option<String> {
    let _com = Com::new();
    let recorder = apri_recorder(id).ok()?;
    let writer: IDiscFormat2Data = crea(&CLSID_DATA).ok()?;
    unsafe { writer.SetRecorder(&recorder).ok()? };
    let totale = unsafe { writer.TotalSectorsOnMedia() }.unwrap_or(0);
    let liberi = unsafe { writer.FreeSectorsOnMedia() }.unwrap_or(0);
    if totale <= 0 {
        return Some("Nessun disco scrivibile inserito".into());
    }
    if liberi <= 0 {
        return Some(format!("Disco pieno ({})", giga(totale)));
    }
    Some(format!("Disco: {} liberi su {}", giga(liberi), giga(totale)))
}

/// Cosa aggiungere alla radice del disco.
enum Voci {
    /// Elenco di file e cartelle: ognuno conserva il proprio nome.
    Elenco(Vec<PathBuf>),
    /// Contenuto di una cartella di lavoro, senza la cartella stessa.
    Contenuto(PathBuf),
}

pub fn esegui(
    sorgente: &Sorgente,
    masterizzatore: &str,
    settori: Option<i32>,
    annulla: &AtomicBool,
    tx: &Sender<BurnMsg>,
) -> Result<(), String> {
    let _com = Com::new();
    let recorder =
        apri_recorder(masterizzatore).map_err(|e| format!("Masterizzatore non disponibile: {e}"))?;

    match sorgente {
        Sorgente::Immagine(percorso) => scrivi_immagine(&recorder, percorso, settori, tx),
        Sorgente::Dati {
            voci,
            etichetta,
            multisessione,
            udf,
            verifica,
        } => scrivi_dati(
            &recorder,
            &Voci::Elenco(voci.clone()),
            etichetta,
            *udf,
            *multisessione,
            *verifica,
            settori,
            "Creazione del file system...",
            annulla,
            tx,
        ),
        Sorgente::Cartella {
            cartella,
            etichetta,
            udf,
            multisessione,
            verifica,
        } => scrivi_dati(
            &recorder,
            &Voci::Contenuto(cartella.clone()),
            etichetta,
            *udf,
            *multisessione,
            *verifica,
            settori,
            "Creazione del file system...",
            annulla,
            tx,
        ),
        Sorgente::Copia {
            sorgente,
            etichetta,
            verifica,
        } => {
            let voci = burn::voci_radice(sorgente);
            if voci.is_empty() {
                return Err("Il disco sorgente non contiene file leggibili".into());
            }
            scrivi_dati(
                &recorder,
                &Voci::Elenco(voci),
                etichetta,
                false,
                false,
                *verifica,
                settori,
                "Copia disco in corso...",
                annulla,
                tx,
            )
        }
        Sorgente::SalvaIso { .. } => Err("Operazione non valida".into()),
    }
}

fn scrivi_dati(
    recorder: &IDiscRecorder2,
    voci: &Voci,
    etichetta: &str,
    udf: bool,
    multisessione: bool,
    verifica: bool,
    settori: Option<i32>,
    fase_iniziale: &str,
    annulla: &AtomicBool,
    tx: &Sender<BurnMsg>,
) -> Result<(), String> {
    let _ = tx.send(BurnMsg::Fase(fase_iniziale.into()));
    let _ = tx.send(BurnMsg::Progresso(0.05));

    let fsi: IFileSystemImage =
        crea(&CLSID_FSI).map_err(|e| format!("IMAPI2 non disponibile: {e}"))?;
    unsafe {
        let _ = fsi.ChooseImageDefaults(recorder);
        fsi.SetVolumeName(&BSTR::from(crate::iso::etichetta_valida(etichetta)))
            .map_err(|e| format!("Etichetta non valida: {e}"))?;
        // 3 = ISO 9660 + Joliet, 4 = UDF.
        let sistemi = if udf { 4 } else { 3 };
        fsi.SetFileSystemsToCreate(FsiFileSystems(sistemi))
            .map_err(|e| format!("File system non supportato: {e}"))?;
        if udf {
            let _ = fsi.SetUDFRevision(0x102);
        }
        let radice = fsi
            .Root()
            .map_err(|e| format!("Radice del disco non disponibile: {e}"))?;
        match voci {
            Voci::Elenco(elenco) => {
                for v in elenco {
                    let percorso = BSTR::from(v.to_string_lossy().as_ref());
                    radice
                        .AddTree(&percorso, VARIANT_BOOL::from(true))
                        .map_err(|e| format!("Impossibile aggiungere {v:?}: {e}"))?;
                }
            }
            Voci::Contenuto(cartella) => {
                let percorso = BSTR::from(cartella.to_string_lossy().as_ref());
                radice
                    .AddTree(&percorso, VARIANT_BOOL::from(false))
                    .map_err(|e| format!("Impossibile aggiungere il contenuto: {e}"))?;
            }
        }
    }

    if annulla.load(Ordering::Relaxed) {
        return Err("Operazione annullata".into());
    }

    let writer: IDiscFormat2Data =
        crea(&CLSID_DATA).map_err(|e| format!("Scrittore dati non disponibile: {e}"))?;
    unsafe {
        let _ = writer.SetClientName(&BSTR::from("Discforge CP"));
        writer
            .SetRecorder(recorder)
            .map_err(|e| format!("Il masterizzatore non accetta la scrittura: {e}"))?;
    }

    if let Some(velocita) = settori {
        unsafe {
            let _ = writer.SetWriteSpeed(velocita, VARIANT_BOOL::from(false));
        }
    }

    if multisessione {
        let _ = tx.send(BurnMsg::Fase(
            "Lettura delle sessioni già presenti sul disco...".into(),
        ));
        unsafe {
            if let Ok(interfacce) = writer.MultisessionInterfaces() {
                let _ = fsi.SetMultisessionInterfaces(interfacce as *const _);
            }
        }
    }

    let _ = tx.send(BurnMsg::Fase("Preparazione dell'immagine...".into()));
    let _ = tx.send(BurnMsg::Progresso(0.15));
    let risultato = unsafe { fsi.CreateResultImage() }
        .map_err(|e| format!("Impossibile preparare l'immagine: {e}"))?;
    let flusso = unsafe { risultato.ImageStream() }
        .map_err(|e| format!("Impossibile leggere l'immagine preparata: {e}"))?;
    let settori = unsafe { risultato.TotalBlocks() }.unwrap_or(0);

    if annulla.load(Ordering::Relaxed) {
        return Err("Operazione annullata".into());
    }

    if verifica {
        unsafe {
            if let Ok(controllo) = writer.cast::<IBurnVerification>() {
                let _ = controllo.SetBurnVerificationLevel(IMAPI_BURN_VERIFICATION_LEVEL(2));
            }
        }
    }

    let _ = tx.send(BurnMsg::Fase(format!(
        "Scrittura sul disco ({} settori)...",
        settori
    )));
    let _ = tx.send(BurnMsg::Progresso(0.3));

    let guardia = GuardiaAnnulla::nuova(&writer, annulla);
    let esito = unsafe { writer.Write(&flusso) };
    guardia.ferma();

    esito.map_err(|e| {
        if annulla.load(Ordering::Relaxed) {
            "Operazione annullata".to_string()
        } else {
            format!("Errore di scrittura sul disco: {e}")
        }
    })?;

    let _ = tx.send(BurnMsg::Progresso(1.0));
    Ok(())
}

fn scrivi_immagine(
    recorder: &IDiscRecorder2,
    percorso: &Path,
    settori: Option<i32>,
    tx: &Sender<BurnMsg>,
) -> Result<(), String> {
    let _ = tx.send(BurnMsg::Fase("Apertura dell'immagine ISO...".into()));
    let _ = tx.send(BurnMsg::Progresso(0.02));

    let nome = HSTRING::from(percorso.as_os_str().to_string_lossy().as_ref());
    let flusso: IStream = unsafe {
        SHCreateStreamOnFileEx(
            &nome,
            STGM_READ.0 as u32,
            FILE_ATTRIBUTE_NORMAL.0,
            false,
            None,
        )
    }
    .map_err(|e| format!("Impossibile aprire l'immagine: {e}"))?;

    let writer: IDiscFormat2RawCD =
        crea(&CLSID_RAWCD).map_err(|e| format!("Scrittore raw non disponibile: {e}"))?;
    unsafe {
        let _ = writer.SetClientName(&BSTR::from("Discforge CP"));
        writer
            .SetRecorder(recorder)
            .map_err(|e| format!("Il masterizzatore non accetta la scrittura: {e}"))?;
    }

    if let Some(velocita) = settori {
        unsafe {
            let _ = writer.SetWriteSpeed(velocita, VARIANT_BOOL::from(false));
        }
    }

    let _ = tx.send(BurnMsg::Fase("Preparazione del disco...".into()));
    let _ = tx.send(BurnMsg::Progresso(0.1));
    unsafe { writer.PrepareMedia() }.map_err(|e| format!("Preparazione del disco fallita: {e}"))?;

    let _ = tx.send(BurnMsg::Fase(
        "Scrittura dell'immagine sul disco... attendere.".into(),
    ));
    let _ = tx.send(BurnMsg::Progresso(0.3));
    unsafe { writer.WriteMedia(&flusso) }.map_err(|e| format!("Errore di scrittura: {e}"))?;

    let _ = tx.send(BurnMsg::Progresso(1.0));
    Ok(())
}

/// Controlla il pulsante Annulla durante la scrittura.
struct GuardiaAnnulla {
    esci: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl GuardiaAnnulla {
    fn nuova(writer: &IDiscFormat2Data, annulla: &AtomicBool) -> Self {
        // Il riferimento COM e il flag vengono passati al thread di controllo come indirizzi.
        // `ferma` attende la fine del thread, quindi entrambi restano validi.
        let grezzo = writer.clone().into_raw() as usize;
        let flag = annulla as *const AtomicBool as usize;
        let esci = Arc::new(AtomicBool::new(false));
        let uscita = esci.clone();
        let handle = thread::spawn(move || {
            let _com = Com::new();
            let writer =
                unsafe { IDiscFormat2Data::from_raw(grezzo as *mut c_void) };
            let flag = unsafe { &*(flag as *const AtomicBool) };
            while !uscita.load(Ordering::Relaxed) {
                if flag.load(Ordering::Relaxed) {
                    unsafe {
                        let _ = writer.CancelWrite();
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
        });
        Self {
            esci,
            handle: Some(handle),
        }
    }

    fn ferma(mut self) {
        self.esci.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
