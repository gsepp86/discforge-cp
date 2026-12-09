//! Lettura e scrittura di immagini ISO 9660 con estensione Joliet.
//!
//! Il modulo non usa API di Windows: serve sia per aprire e modificare una ISO
//! esistente sia per salvare una nuova immagine.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Dimensione di un settore logico ISO 9660.
pub const SETTORE: u64 = 2048;
/// Dimensione massima di un file in un'immagine ISO 9660 classica.
pub const LIMITE_FILE: u64 = u32::MAX as u64;

#[derive(Clone)]
/// Un file o una cartella contenuta nell'immagine.
pub struct Voce {
    pub percorso: String,
    pub cartella: bool,
    pub byte: u64,
}

/// Il contenuto di un'immagine ISO.
pub struct Contenuto {
    pub etichetta: String,
    pub joliet: bool,
    pub voci: Vec<Voce>,
}

struct Descrittore {
    etichetta: String,
    joliet: bool,
    radice_lba: u32,
    radice_len: u32,
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn settori(byte: u64) -> u32 {
    ((byte + SETTORE - 1) / SETTORE) as u32
}

// ---------------------------------------------------------------------------
// Lettura
// ---------------------------------------------------------------------------

fn apri(percorso: &Path) -> Result<File, String> {
    File::open(percorso).map_err(|e| format!("Impossibile aprire l'immagine: {e}"))
}

/// Legge i descrittori di volume e trova la radice del file system.
fn descrittore(f: &mut File) -> Result<Descrittore, String> {
    let lunghezza = f.metadata().map_err(|e| e.to_string())?.len();
    if lunghezza < 18 * SETTORE {
        return Err("Il file non è un'immagine ISO valida".into());
    }

    // I descrittori occupano i settori 16..32, ma un'immagine piccola può
    // essere più corta: si legge solo la parte presente nel file.
    let disponibili = ((lunghezza / SETTORE).saturating_sub(16)).min(16) as usize;
    let mut buf = vec![0u8; disponibili * SETTORE as usize];
    f.seek(SeekFrom::Start(16 * SETTORE))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;

    let mut primario: Option<Vec<u8>> = None;
    let mut suppl: Option<Vec<u8>> = None;
    for i in 0..disponibili {
        let d = &buf[i * SETTORE as usize..(i + 1) * SETTORE as usize];
        if &d[1..6] != b"CD001" {
            break;
        }
        match d[0] {
            1 => primario = Some(d.to_vec()),
            2 => {
                // Sequenza di escape Joliet: %/@, %/C, %/E.
                let esc = &d[88..91];
                if esc[0] == 0x25 && matches!(esc[1], 0x2F | 0x40 | 0x43 | 0x45) {
                    suppl = Some(d.to_vec());
                }
            }
            255 => break,
            _ => {}
        }
    }

    let (vol, joliet) = match (primario, suppl) {
        (_, Some(s)) => (s, true),
        (Some(p), None) => (p, false),
        (None, None) => {
            return Err("Nessun descrittore di volume trovato: il file non è una ISO".into())
        }
    };

    let etichetta = if joliet {
        let unita: Vec<u16> = vol[40..72]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect();
        String::from_utf16_lossy(&unita).trim_end().to_string()
    } else {
        String::from_utf8_lossy(&vol[40..72]).trim_end().to_string()
    };

    let radice = &vol[156..190];
    Ok(Descrittore {
        etichetta,
        joliet,
        radice_lba: le_u32(&radice[2..6]),
        radice_len: le_u32(&radice[10..14]),
    })
}

fn nome_da_record(nome: &[u8], joliet: bool) -> String {
    if joliet {
        let unita: Vec<u16> = nome
            .chunks(2)
            .map(|c| {
                if c.len() == 2 {
                    u16::from_be_bytes([c[0], c[1]])
                } else {
                    0
                }
            })
            .collect();
        String::from_utf16_lossy(&unita)
    } else {
        let testo: String = nome
            .iter()
            .map(|b| {
                if *b >= 0x20 && *b < 0x7F {
                    *b as char
                } else {
                    '_'
                }
            })
            .collect();
        let testo = testo.split(';').next().unwrap_or("").to_string();
        testo.trim_end_matches('.').to_string()
    }
}

/// Visita l'albero delle cartelle. Per ogni voce chiama `azione`.
fn cammina<F>(
    f: &mut File,
    lba: u32,
    len: u32,
    joliet: bool,
    base: &str,
    azione: &mut F,
) -> Result<(), String>
where
    F: FnMut(&str, bool, u32, u64) -> Result<(), String>,
{
    if len == 0 {
        return Ok(());
    }
    let mut buf = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(lba as u64 * SETTORE))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut buf)
        .map_err(|e| format!("Impossibile leggere la cartella: {e}"))?;

    let mut pos = 0usize;
    while pos < buf.len() {
        let rec_len = buf[pos] as usize;
        if rec_len == 0 {
            // Salta al settore successivo.
            pos = (pos / SETTORE as usize + 1) * SETTORE as usize;
            continue;
        }
        if pos + rec_len > buf.len() || rec_len < 33 {
            break;
        }
        let rec = &buf[pos..pos + rec_len];
        pos += rec_len;

        let nome_len = rec[32] as usize;
        if 33 + nome_len > rec.len() {
            continue;
        }
        let flags = rec[25];
        let (lba_figlio, len_figlio) = (le_u32(&rec[2..6]), le_u32(&rec[10..14]));

        // 0 = ".", 1 = ".."
        if nome_len == 1 && (rec[33] == 0 || rec[33] == 1) {
            continue;
        }
        let nome = nome_da_record(&rec[33..33 + nome_len], joliet);
        if nome.is_empty() {
            continue;
        }
        let percorso = if base.is_empty() {
            nome.clone()
        } else {
            format!("{base}/{nome}")
        };
        let cartella = flags & 0x02 != 0;
        azione(&percorso, cartella, lba_figlio, len_figlio as u64)?;
        if cartella {
            cammina(f, lba_figlio, len_figlio, joliet, &percorso, azione)?;
        }
    }
    Ok(())
}

/// Elenca i file e le cartelle dell'immagine.
#[allow(dead_code)]
pub fn elenca(percorso: &Path) -> Result<Contenuto, String> {
    let mut f = apri(percorso)?;
    let d = descrittore(&mut f)?;
    let mut voci = Vec::new();
    {
        let mut raccogli = |p: &str, cartella: bool, _lba: u32, len: u64| {
            voci.push(Voce {
                percorso: p.to_string(),
                cartella,
                byte: if cartella { 0 } else { len },
            });
            Ok(())
        };
        cammina(
            &mut f,
            d.radice_lba,
            d.radice_len,
            d.joliet,
            "",
            &mut raccogli,
        )?;
    }
    voci.sort_by(|a, b| a.percorso.cmp(&b.percorso));
    Ok(Contenuto {
        etichetta: d.etichetta,
        joliet: d.joliet,
        voci,
    })
}

/// Estrae l'intero contenuto dell'immagine nella cartella indicata.
pub fn estrai(percorso: &Path, destinazione: &Path) -> Result<Contenuto, String> {
    let mut f = apri(percorso)?;
    let d = descrittore(&mut f)?;
    fs::create_dir_all(destinazione).map_err(|e| format!("Impossibile creare la cartella: {e}"))?;

    let mut elenco: Vec<(String, bool, u32, u64)> = Vec::new();
    {
        let mut raccogli = |p: &str, cartella: bool, lba: u32, len: u64| {
            elenco.push((p.to_string(), cartella, lba, len));
            Ok(())
        };
        cammina(
            &mut f,
            d.radice_lba,
            d.radice_len,
            d.joliet,
            "",
            &mut raccogli,
        )?;
    }

    let mut voci = Vec::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    for (p, cartella, lba, len) in elenco {
        let target = destinazione.join(p.replace('/', std::path::MAIN_SEPARATOR_STR));
        if cartella {
            fs::create_dir_all(&target)
                .map_err(|e| format!("Impossibile creare la cartella: {e}"))?;
        } else {
            if let Some(genitore) = target.parent() {
                fs::create_dir_all(genitore)
                    .map_err(|e| format!("Impossibile creare la cartella: {e}"))?;
            }
            let mut fuori =
                File::create(&target).map_err(|e| format!("Impossibile creare il file: {e}"))?;
            f.seek(SeekFrom::Start(lba as u64 * SETTORE))
                .map_err(|e| e.to_string())?;
            let mut resto = len;
            while resto > 0 {
                let quanti = resto.min(buffer.len() as u64) as usize;
                f.read_exact(&mut buffer[..quanti])
                    .map_err(|e| format!("Errore di lettura: {e}"))?;
                fuori
                    .write_all(&buffer[..quanti])
                    .map_err(|e| format!("Errore di scrittura: {e}"))?;
                resto -= quanti as u64;
            }
        }
        voci.push(Voce {
            percorso: p,
            cartella,
            byte: if cartella { 0 } else { len },
        });
    }
    voci.sort_by(|a, b| a.percorso.cmp(&b.percorso));
    Ok(Contenuto {
        etichetta: d.etichetta,
        joliet: d.joliet,
        voci,
    })
}

// ---------------------------------------------------------------------------
// Scrittura
// ---------------------------------------------------------------------------

struct Nodo {
    nome_iso: String,
    nome_joliet: String,
    nome_orig: String,
    cartella: bool,
    origine: Option<PathBuf>,
    byte: u64,
    padre: usize,
    figli: Vec<usize>,
    lba_iso: u32,
    lba_joliet: u32,
    lba_dati: u32,
    dim_iso: u32,
    dim_joliet: u32,
    numero: u16,
}

struct Albero {
    nodi: Vec<Nodo>,
    ordine: Vec<usize>,
}

fn nome_iso(nome: &str, cartella: bool, usati: &mut HashSet<String>) -> String {
    let pulisci = |testo: &str| -> String {
        testo
            .chars()
            .map(|c| {
                let c = c.to_ascii_uppercase();
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    // Il punto separa nome ed estensione: si toglie prima di ripulire i caratteri.
    let (base, ext) = if cartella {
        (pulisci(nome), String::new())
    } else {
        match nome.rsplit_once('.') {
            Some((b, e)) if !b.is_empty() && !e.is_empty() => (pulisci(b), pulisci(e)),
            _ => (pulisci(nome), String::new()),
        }
    };
    let base = if base.is_empty() { "NONAME".to_string() } else { base };

    for n in 0..10_000u32 {
        let suffisso = if n == 0 { String::new() } else { format!("~{n}") };
        let limite = 8usize.saturating_sub(suffisso.len()).max(1);
        let base_corta: String = base.chars().take(limite).collect();
        let base_corta = if base_corta.is_empty() {
            "N".to_string()
        } else {
            base_corta
        };
        let ext_corta: String = ext.chars().take(3).collect();
        let candidato = if cartella || ext_corta.is_empty() {
            format!("{base_corta}{suffisso}")
        } else {
            format!("{base_corta}{suffisso}.{ext_corta}")
        };
        if usati.insert(candidato.clone()) {
            return candidato;
        }
    }
    "FILE".to_string()
}

fn nome_joliet(nome: &str, usati: &mut HashSet<String>) -> String {
    let pulito: String = nome
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | ';' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let base = if pulito.trim().is_empty() {
        "NONAME".to_string()
    } else {
        pulito.trim().to_string()
    };
    for n in 0..10_000u32 {
        let suffisso = if n == 0 { String::new() } else { format!("~{n}") };
        let limite = 64usize.saturating_sub(suffisso.len()).max(1);
        let corto: String = base.chars().take(limite).collect();
        let candidato = format!("{corto}{suffisso}");
        if usati.insert(candidato.to_lowercase()) {
            return candidato;
        }
    }
    "FILE".to_string()
}

fn aggiungi_nodo(albero: &mut Albero, percorso: &Path, padre: usize) -> Result<(), String> {
    let meta =
        fs::metadata(percorso).map_err(|e| format!("Impossibile leggere {percorso:?}: {e}"))?;
    let mut figli = Vec::new();
    if meta.is_dir() {
        let mut voci: Vec<PathBuf> = fs::read_dir(percorso)
            .map_err(|e| format!("Impossibile leggere la cartella: {e}"))?
            .flatten()
            .map(|e| e.path())
            .collect();
        voci.sort();
        for v in voci {
            match fs::metadata(&v) {
                Ok(m) if m.is_file() || m.is_dir() => figli.push(v),
                _ => continue,
            }
        }
    }

    let nome_orig = percorso
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "NONAME".into());
    let indice = albero.nodi.len();
    albero.nodi.push(Nodo {
        nome_iso: String::new(),
        nome_joliet: String::new(),
        nome_orig,
        cartella: meta.is_dir(),
        origine: if meta.is_dir() {
            None
        } else {
            Some(percorso.to_path_buf())
        },
        byte: if meta.is_dir() { 0 } else { meta.len() },
        padre,
        figli: Vec::new(),
        lba_iso: 0,
        lba_joliet: 0,
        lba_dati: 0,
        dim_iso: 0,
        dim_joliet: 0,
        numero: 0,
    });
    albero.nodi[padre].figli.push(indice);

    for v in figli {
        aggiungi_nodo(albero, &v, indice)?;
    }
    Ok(())
}

/// Costruisce l'albero dei nodi.
fn albero(cartella: &Path) -> Result<Albero, String> {
    let mut albero = Albero {
        nodi: vec![Nodo {
            nome_iso: String::new(),
            nome_joliet: String::new(),
            nome_orig: String::new(),
            cartella: true,
            origine: None,
            byte: 0,
            padre: 0,
            figli: Vec::new(),
            lba_iso: 0,
            lba_joliet: 0,
            lba_dati: 0,
            dim_iso: 0,
            dim_joliet: 0,
            numero: 1,
        }],
        ordine: Vec::new(),
    };

    let mut radici: Vec<PathBuf> = fs::read_dir(cartella)
        .map_err(|e| format!("Impossibile leggere la cartella: {e}"))?
        .flatten()
        .map(|e| e.path())
        .collect();
    radici.sort();
    for r in radici {
        match fs::metadata(&r) {
            Ok(m) if m.is_file() || m.is_dir() => {}
            _ => continue,
        }
        aggiungi_nodo(&mut albero, &r, 0)?;
    }

    // Ordine dei numeri di percorso: prima il padre, poi i figli.
    let mut ordine = vec![0usize];
    let mut i = 0;
    while i < ordine.len() {
        let figli = albero.nodi[ordine[i]].figli.clone();
        ordine.extend(figli);
        i += 1;
    }
    for (pos, indice) in ordine.iter().enumerate() {
        albero.nodi[*indice].numero = (pos + 1) as u16;
    }
    albero.ordine = ordine;

    Ok(albero)
}

/// Assegna i nomi nei due formati, con nomi unici in ogni cartella.
fn assegna_nomi(albero: &mut Albero) {
    let elenco: Vec<(usize, String, bool, usize)> = albero
        .nodi
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, n)| (i, n.nome_orig.clone(), n.cartella, n.padre))
        .collect();
    let mut per_padre: Vec<(usize, HashSet<String>, HashSet<String>)> = Vec::new();
    for (indice, nome, cartella, padre) in elenco {
        let slot = match per_padre.iter().position(|(p, _, _)| *p == padre) {
            Some(p) => &mut per_padre[p],
            None => {
                per_padre.push((padre, HashSet::new(), HashSet::new()));
                let ultimo = per_padre.len() - 1;
                &mut per_padre[ultimo]
            }
        };
        let iso = nome_iso(&nome, cartella, &mut slot.1);
        let joliet = nome_joliet(&nome, &mut slot.2);
        albero.nodi[indice].nome_iso = iso;
        albero.nodi[indice].nome_joliet = joliet;
    }
}

fn identificatore(n: &Nodo, joliet: bool) -> Vec<u8> {
    if joliet {
        n.nome_joliet
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect()
    } else if n.cartella {
        n.nome_iso.as_bytes().to_vec()
    } else {
        format!("{};1", n.nome_iso).into_bytes()
    }
}

/// Un record di directory ISO 9660.
fn record(lba: u32, len: u32, flags: u8, nome: &[u8]) -> Vec<u8> {
    let mut rec = Vec::with_capacity(33 + nome.len() + 1);
    rec.push(0);
    rec.push(0);
    rec.extend_from_slice(&lba.to_le_bytes());
    rec.extend_from_slice(&lba.to_be_bytes());
    rec.extend_from_slice(&len.to_le_bytes());
    rec.extend_from_slice(&len.to_be_bytes());
    // Data di registrazione: 7 byte (anno-1900, mese, giorno, ora, min, sec, fuso).
    rec.extend_from_slice(&[124, 1, 1, 0, 0, 0, 0]);
    rec.push(flags);
    rec.push(0);
    rec.push(0);
    rec.extend_from_slice(&[1, 0, 0, 1]);
    rec.push(nome.len() as u8);
    rec.extend_from_slice(nome);
    if rec.len() % 2 == 1 {
        rec.push(0);
    }
    rec[0] = rec.len() as u8;
    rec
}

fn accoda(out: &mut Vec<u8>, rec: Vec<u8>) {
    let spazio = SETTORE as usize - (out.len() % SETTORE as usize);
    if rec.len() > spazio {
        out.extend(std::iter::repeat(0).take(spazio));
    }
    out.extend_from_slice(&rec);
}

/// Contenuto di una cartella in un formato.
fn layout_cartella(nodi: &[Nodo], i: usize, joliet: bool) -> Vec<u8> {
    let n = &nodi[i];
    let (lba, dim) = if joliet {
        (n.lba_joliet, n.dim_joliet)
    } else {
        (n.lba_iso, n.dim_iso)
    };
    let padre = &nodi[n.padre];
    let (lba_padre, dim_padre) = if joliet {
        (padre.lba_joliet, padre.dim_joliet)
    } else {
        (padre.lba_iso, padre.dim_iso)
    };

    let mut out = Vec::new();
    accoda(&mut out, record(lba, dim, 2, &[0]));
    accoda(&mut out, record(lba_padre, dim_padre, 2, &[1]));

    for &c in &n.figli {
        let figlio = &nodi[c];
        let (lba_f, len_f) = if figlio.cartella {
            if joliet {
                (figlio.lba_joliet, figlio.dim_joliet)
            } else {
                (figlio.lba_iso, figlio.dim_iso)
            }
        } else {
            (figlio.lba_dati, figlio.byte as u32)
        };
        let flags = if figlio.cartella { 2 } else { 0 };
        let id = identificatore(figlio, joliet);
        accoda(&mut out, record(lba_f, len_f, flags, &id));
    }
    out
}

fn tabella_percorsi(nodi: &[Nodo], ordine: &[usize], joliet: bool, big_endian: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for &i in ordine {
        let n = &nodi[i];
        let id = if i == 0 {
            vec![0u8]
        } else {
            identificatore(n, joliet)
        };
        let lba = if joliet { n.lba_joliet } else { n.lba_iso };
        let padre = if i == 0 { 1u16 } else { nodi[n.padre].numero };
        out.push(id.len() as u8);
        out.push(0);
        if big_endian {
            out.extend_from_slice(&lba.to_be_bytes());
            out.extend_from_slice(&padre.to_be_bytes());
        } else {
            out.extend_from_slice(&lba.to_le_bytes());
            out.extend_from_slice(&padre.to_le_bytes());
        }
        out.extend_from_slice(&id);
        if id.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

/// Data corrente in formato ISO 9660 (17 byte).
fn data_corrente() -> [u8; 17] {
    let secondi = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let giorni = (secondi / 86_400) as i64;
    let resto = secondi % 86_400;
    // Conversione giorni -> anno/mese/giorno (algoritmo civile).
    let z = giorni + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut anno = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let giorno = doy - (153 * mp + 2) / 5 + 1;
    let mese = if mp < 10 { mp + 3 } else { mp - 9 };
    if mese <= 2 {
        anno += 1;
    }

    let testo = format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}00",
        anno,
        mese,
        giorno,
        resto / 3600,
        (resto % 3600) / 60,
        resto % 60
    );
    let mut out = [0u8; 17];
    out[..16].copy_from_slice(testo.as_bytes());
    out[16] = 0;
    out
}

fn scrivi_testo(dest: &mut [u8], testo: &str, riempi: u8) {
    for b in dest.iter_mut() {
        *b = riempi;
    }
    for (i, b) in testo.bytes().take(dest.len()).enumerate() {
        dest[i] = b;
    }
}

fn scrivi_ucs2(dest: &mut [u8], testo: &str, riempi: char) {
    let mut pos = 0;
    for unita in testo.encode_utf16() {
        if pos + 2 > dest.len() {
            break;
        }
        dest[pos..pos + 2].copy_from_slice(&unita.to_be_bytes());
        pos += 2;
    }
    let r = riempi as u32;
    while pos + 2 <= dest.len() {
        dest[pos..pos + 2].copy_from_slice(&((r as u16).to_be_bytes()));
        pos += 2;
    }
}

/// Etichetta del disco valida per ISO 9660 e Joliet.
pub fn etichetta_valida(etichetta: &str) -> String {
    let pulita: String = etichetta
        .chars()
        .map(|c| {
            let c = c.to_ascii_uppercase();
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let pulita = pulita.trim().to_string();
    if pulita.is_empty() {
        "DISCFORGE".to_string()
    } else {
        pulita.chars().take(16).collect()
    }
}

fn descrittore_volume(
    tipo: u8,
    joliet: bool,
    etichetta: &str,
    settori_totali: u32,
    pt_len: u32,
    pt_l: u32,
    pt_m: u32,
    radice: &[u8],
    data: &[u8; 17],
) -> Vec<u8> {
    let mut d = vec![0u8; SETTORE as usize];
    d[0] = tipo;
    d[1..6].copy_from_slice(b"CD001");
    d[6] = 1;

    scrivi_testo(&mut d[8..40], "", b' ');
    if joliet {
        scrivi_ucs2(&mut d[40..72], etichetta, ' ');
    } else {
        scrivi_testo(&mut d[40..72], etichetta, b' ');
    }
    d[80..84].copy_from_slice(&settori_totali.to_le_bytes());
    d[84..88].copy_from_slice(&settori_totali.to_be_bytes());
    if joliet {
        d[88..91].copy_from_slice(b"%/E");
    }
    d[120..122].copy_from_slice(&1u16.to_le_bytes());
    d[122..124].copy_from_slice(&1u16.to_be_bytes());
    d[124..126].copy_from_slice(&1u16.to_le_bytes());
    d[126..128].copy_from_slice(&1u16.to_be_bytes());
    d[128..130].copy_from_slice(&2048u16.to_le_bytes());
    d[130..132].copy_from_slice(&2048u16.to_be_bytes());
    d[132..136].copy_from_slice(&pt_len.to_le_bytes());
    d[136..140].copy_from_slice(&pt_len.to_be_bytes());
    d[140..144].copy_from_slice(&pt_l.to_le_bytes());
    d[148..152].copy_from_slice(&pt_m.to_be_bytes());
    d[156..190].copy_from_slice(radice);

    for campo in [190..318, 318..446, 446..574] {
        scrivi_testo(&mut d[campo], "", b' ');
    }
    scrivi_testo(&mut d[574..702], "DISCFORGE CP", b' ');
    for campo in [702..739, 739..776, 776..813] {
        scrivi_testo(&mut d[campo], "", b' ');
    }
    d[813..830].copy_from_slice(data);
    d[830..847].copy_from_slice(data);
    d[847..864].copy_from_slice(b"0000000000000000\0");
    d[864..881].copy_from_slice(data);
    d[881] = 1;
    d[882] = 0;
    d
}

/// Crea un'immagine ISO 9660 + Joliet con il contenuto della cartella indicata.
/// Restituisce la dimensione dell'immagine in byte.
pub fn crea(cartella: &Path, etichetta: &str, destinazione: &Path) -> Result<u64, String> {
    let mut albero = albero(cartella)?;
    assegna_nomi(&mut albero);

    for nodo in &albero.nodi {
        if !nodo.cartella && nodo.byte > LIMITE_FILE {
            return Err(format!(
                "Il file supera il limite di 4 GB di una ISO: {} byte",
                nodo.byte
            ));
        }
    }

    let etichetta = etichetta_valida(etichetta);
    let data = data_corrente();

    // Dimensioni delle tabelle dei percorsi (non dipendono dagli LBA).
    let pt_iso = tabella_percorsi(&albero.nodi, &albero.ordine, false, false);
    let pt_joliet = tabella_percorsi(&albero.nodi, &albero.ordine, true, false);
    let pt_iso_settori = settori(pt_iso.len() as u64);
    let pt_joliet_settori = settori(pt_joliet.len() as u64);

    // Prova di calcolo: la lunghezza non dipende dalle dimensioni.
    for &i in &albero.ordine {
        if !albero.nodi[i].cartella {
            continue;
        }
        let len_iso = layout_cartella(&albero.nodi, i, false).len() as u64;
        let len_joliet = layout_cartella(&albero.nodi, i, true).len() as u64;
        albero.nodi[i].dim_iso = settori(len_iso) * SETTORE as u32;
        albero.nodi[i].dim_joliet = settori(len_joliet) * SETTORE as u32;
    }

    let mut cur: u32 = 19 + 2 * pt_iso_settori + 2 * pt_joliet_settori;
    for &i in &albero.ordine {
        if albero.nodi[i].cartella {
            albero.nodi[i].lba_iso = cur;
            cur += settori(albero.nodi[i].dim_iso as u64);
        }
    }
    for &i in &albero.ordine {
        if albero.nodi[i].cartella {
            albero.nodi[i].lba_joliet = cur;
            cur += settori(albero.nodi[i].dim_joliet as u64);
        }
    }
    for &i in &albero.ordine {
        if !albero.nodi[i].cartella {
            albero.nodi[i].lba_dati = cur;
            cur += settori(albero.nodi[i].byte);
        }
    }
    let settori_totali = cur;

    let radice = record(
        albero.nodi[0].lba_iso,
        albero.nodi[0].dim_iso,
        2,
        &[0],
    );
    let radice_joliet = record(
        albero.nodi[0].lba_joliet,
        albero.nodi[0].dim_joliet,
        2,
        &[0],
    );

    let pt_iso_l = 19;
    let pt_iso_m = 19 + pt_iso_settori;
    let pt_joliet_l = 19 + 2 * pt_iso_settori;
    let pt_joliet_m = 19 + 2 * pt_iso_settori + pt_joliet_settori;

    let pvd = descrittore_volume(
        1,
        false,
        &etichetta,
        settori_totali,
        pt_iso.len() as u32,
        pt_iso_l,
        pt_iso_m,
        &radice,
        &data,
    );
    let svd = descrittore_volume(
        2,
        true,
        &etichetta,
        settori_totali,
        pt_joliet.len() as u32,
        pt_joliet_l,
        pt_joliet_m,
        &radice_joliet,
        &data,
    );
    let mut terminatore = vec![0u8; SETTORE as usize];
    terminatore[0] = 255;
    terminatore[1..6].copy_from_slice(b"CD001");
    terminatore[6] = 1;

    let pt_iso = tabella_percorsi(&albero.nodi, &albero.ordine, false, false);
    let pt_joliet = tabella_percorsi(&albero.nodi, &albero.ordine, true, false);

    let file = File::create(destinazione)
        .map_err(|e| format!("Impossibile creare l'immagine: {e}"))?;
    let mut out = BufWriter::with_capacity(4 * 1024 * 1024, file);

    let scrivi_settori = |out: &mut BufWriter<File>, blocco: &[u8], quanti: u32| -> Result<(), String> {
        out.write_all(blocco)
            .map_err(|e| format!("Errore di scrittura: {e}"))?;
        let resto = quanti as u64 * SETTORE - blocco.len() as u64;
        if resto > 0 {
            out.write_all(&vec![0u8; resto as usize])
                .map_err(|e| format!("Errore di scrittura: {e}"))?;
        }
        Ok(())
    };

    out.write_all(&vec![0u8; 16 * SETTORE as usize])
        .map_err(|e| format!("Errore di scrittura: {e}"))?;
    scrivi_settori(&mut out, &pvd, 1)?;
    scrivi_settori(&mut out, &svd, 1)?;
    scrivi_settori(&mut out, &terminatore, 1)?;
    scrivi_settori(&mut out, &pt_iso, pt_iso_settori)?;
    scrivi_settori(
        &mut out,
        &tabella_percorsi(&albero.nodi, &albero.ordine, false, true),
        pt_iso_settori,
    )?;
    scrivi_settori(&mut out, &pt_joliet, pt_joliet_settori)?;
    scrivi_settori(
        &mut out,
        &tabella_percorsi(&albero.nodi, &albero.ordine, true, true),
        pt_joliet_settori,
    )?;

    for &i in &albero.ordine {
        if !albero.nodi[i].cartella {
            continue;
        }
        let blocco = layout_cartella(&albero.nodi, i, false);
        scrivi_settori(&mut out, &blocco, settori(albero.nodi[i].dim_iso as u64))?;
    }
    for &i in &albero.ordine {
        if !albero.nodi[i].cartella {
            continue;
        }
        let blocco = layout_cartella(&albero.nodi, i, true);
        scrivi_settori(&mut out, &blocco, settori(albero.nodi[i].dim_joliet as u64))?;
    }

    let mut buffer = vec![0u8; 1024 * 1024];
    for &i in &albero.ordine {
        if albero.nodi[i].cartella {
            continue;
        }
        let percorso = albero.nodi[i]
            .origine
            .clone()
            .ok_or_else(|| "File senza percorso".to_string())?;
        let mut dentro = File::open(&percorso)
            .map_err(|e| format!("Impossibile aprire {:?}: {e}", percorso))?;
        let mut resto = albero.nodi[i].byte;
        while resto > 0 {
            let quanti = resto.min(buffer.len() as u64) as usize;
            dentro
                .read_exact(&mut buffer[..quanti])
                .map_err(|e| format!("Errore di lettura: {e}"))?;
            out.write_all(&buffer[..quanti])
                .map_err(|e| format!("Errore di scrittura: {e}"))?;
            resto -= quanti as u64;
        }
        let resto_settore = albero.nodi[i].byte % SETTORE;
        if resto_settore != 0 {
            let riempimento = SETTORE - resto_settore;
            out.write_all(&vec![0u8; riempimento as usize])
                .map_err(|e| format!("Errore di scrittura: {e}"))?;
        }
    }

    out.flush().map_err(|e| format!("Errore di scrittura: {e}"))?;
    Ok(settori_totali as u64 * SETTORE)
}

/// Elenco ricorsivo di una cartella di lavoro, nello stesso formato di `elenca`.
pub fn elenca_cartella(cartella: &Path) -> Vec<Voce> {
    let mut voci = Vec::new();
    let mut pila = vec![(cartella.to_path_buf(), String::new())];
    while let Some((dir, base)) = pila.pop() {
        let mut figli: Vec<PathBuf> = match fs::read_dir(&dir) {
            Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
            Err(_) => continue,
        };
        figli.sort();
        for f in figli {
            let nome = match f.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => continue,
            };
            let percorso = if base.is_empty() {
                nome
            } else {
                format!("{base}/{nome}")
            };
            let meta = match fs::metadata(&f) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_dir() {
                voci.push(Voce {
                    percorso: percorso.clone(),
                    cartella: true,
                    byte: 0,
                });
                pila.push((f, percorso));
            } else if meta.is_file() {
                voci.push(Voce {
                    percorso,
                    cartella: false,
                    byte: meta.len(),
                });
            }
        }
    }
    voci.sort_by(|a, b| a.percorso.cmp(&b.percorso));
    voci
}

#[cfg(test)]
mod test {
    use super::*;

    fn cartella_prova(nome: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("discforge-test-{}-{nome}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn ciclo_completo() {
        let base = cartella_prova("giro");
        let sorgente = base.join("sorgente");
        fs::create_dir_all(sorgente.join("documenti")).unwrap();
        fs::create_dir_all(sorgente.join("Vuota")).unwrap();
        fs::write(sorgente.join("documenti/relazione finale.txt"), b"ciao mondo").unwrap();
        fs::write(sorgente.join("LEGGIMI.txt"), vec![7u8; 5000]).unwrap();

        let immagine = base.join("prova.iso");
        let dimensione = crea(&sorgente, "Prova Disco", &immagine).unwrap();
        assert_eq!(dimensione, fs::metadata(&immagine).unwrap().len());
        assert_eq!(dimensione % SETTORE, 0);

        let contenuto = elenca(&immagine).unwrap();
        assert_eq!(contenuto.etichetta, "PROVA DISCO");
        assert!(contenuto.joliet);
        let nomi: Vec<&str> = contenuto.voci.iter().map(|v| v.percorso.as_str()).collect();
        assert!(nomi.contains(&"LEGGIMI.txt"), "nomi: {nomi:?}");
        assert!(
            nomi.contains(&"documenti/relazione finale.txt"),
            "nomi: {nomi:?}"
        );
        assert!(nomi.contains(&"Vuota"), "nomi: {nomi:?}");
        let leggimi = contenuto
            .voci
            .iter()
            .find(|v| v.percorso == "LEGGIMI.txt")
            .unwrap();
        assert_eq!(leggimi.byte, 5000);

        let estratto = base.join("estratto");
        estrai(&immagine, &estratto).unwrap();
        assert_eq!(
            fs::read(estratto.join("documenti/relazione finale.txt")).unwrap(),
            b"ciao mondo"
        );
        let dati = fs::read(estratto.join("LEGGIMI.txt")).unwrap();
        assert_eq!(dati.len(), 5000);
        assert!(dati.iter().all(|b| *b == 7));
        assert!(estratto.join("Vuota").is_dir());
    }

    #[test]
    fn immagine_vuota() {
        let base = cartella_prova("vuota");
        let sorgente = base.join("sorgente");
        fs::create_dir_all(&sorgente).unwrap();
        let immagine = base.join("vuota.iso");
        crea(&sorgente, "VUOTO", &immagine).unwrap();
        let contenuto = elenca(&immagine).unwrap();
        assert!(contenuto.voci.is_empty());
        assert_eq!(contenuto.etichetta, "VUOTO");
    }

    #[test]
    fn modifica_e_risalvataggio() {
        let base = cartella_prova("modifica");
        let sorgente = base.join("sorgente");
        fs::create_dir_all(&sorgente).unwrap();
        fs::write(sorgente.join("uno.txt"), b"uno").unwrap();
        fs::write(sorgente.join("due.txt"), b"due").unwrap();
        let prima = base.join("prima.iso");
        crea(&sorgente, "PRIMA", &prima).unwrap();

        let lavoro = base.join("lavoro");
        estrai(&prima, &lavoro).unwrap();
        fs::remove_file(lavoro.join("due.txt")).unwrap();
        fs::write(lavoro.join("tre.txt"), b"tre").unwrap();

        let seconda = base.join("seconda.iso");
        crea(&lavoro, "SECONDA", &seconda).unwrap();
        let contenuto = elenca(&seconda).unwrap();
        let nomi: Vec<&str> = contenuto.voci.iter().map(|v| v.percorso.as_str()).collect();
        assert_eq!(nomi, vec!["tre.txt", "uno.txt"]);
        assert_eq!(contenuto.etichetta, "SECONDA");
    }

    #[test]
    fn nomi_lunghi_e_duplicati() {
        let base = cartella_prova("nomi");
        let sorgente = base.join("sorgente");
        fs::create_dir_all(sorgente.join("una cartella molto lunga")).unwrap();
        fs::write(sorgente.join("documento con nome lungo.txt"), b"x").unwrap();
        fs::write(sorgente.join("documento con nome lungo.markdown"), b"y").unwrap();
        fs::write(sorgente.join("una cartella molto lunga/interno.bin"), b"z").unwrap();
        let immagine = base.join("nomi.iso");
        crea(&sorgente, "NOMI", &immagine).unwrap();
        let contenuto = elenca(&immagine).unwrap();
        assert_eq!(contenuto.voci.iter().filter(|v| !v.cartella).count(), 3);
        assert!(contenuto
            .voci
            .iter()
            .any(|v| v.percorso == "una cartella molto lunga/interno.bin"));
    }
}
