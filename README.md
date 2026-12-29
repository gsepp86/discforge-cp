# Discforge CP 1.3

#### Se vuoi sostenere il mio lavoro, premi il pulsante qui sotto per donare una somma a tua scelta. 
#### Ti ringrazio se lo farai! 😉

<a href="https://paypal.me/PeppeCP"><img src="https://img.shields.io/badge/Donate-PayPal-blue.svg?logo=paypal&style=for-the-badge" alt="Donate via PayPal" width="220"></a>


## Anteprima

![Interfaccia di Discforge CP](docs/screenshots/interfaccia.png)

Discforge CP è un masterizzatore di dischi scritto in Rust. Masterizza su Windows con
IMAPI2; su Linux legge e scrive le immagini ISO.

## Funzioni
- **Rilevamento dei masterizzatori** con IMAPI2: l'elenco delle unità arriva da Windows,
  insieme allo stato del disco inserito (spazio libero e spazio totale). Il pulsante
  *Aggiorna* ripete la ricerca.
- Interfaccia compatta, pensata per l'uso in orizzontale.
- Modalità **Nuovo disco** in due colonne: le opzioni a sinistra, i file da masterizzare
  a destra con l'elenco completo.
- Modalità **Dati**: aggiunta di file e cartelle, calcolo della dimensione, etichetta del disco,
  scelta del file system (ISO 9660 + Joliet oppure UDF), opzione multisessione e verifica.
- Modalità **Immagine ISO**: masterizzazione di file .iso esistenti, scritti così come sono.
- Modalità **Modifica ISO**: apertura di una ISO, elenco del contenuto, rimozione di file e
  cartelle, aggiunta di nuovi elementi, modifica dell'etichetta; il risultato si può salvare
  come nuova ISO oppure masterizzare.
- Modalità **Copia disco**: elenco delle unità ottiche trovate, con il masterizzatore
  di destinazione; ogni unità si può scegliere se ce n'è più di una.
- Scelta della **velocità di scrittura** (da 1x a 48x, oppure automatica).
- Controllo della capacità in base al supporto (CD, DVD, DVD DL, Blu-ray).
- Masterizzazione in thread separato, con fasi, progresso e annullamento.
- Impostazioni (ingranaggio in alto a destra): **tema predefinito** (chiaro o scuro,
  ricordato all'avvio) e sezione Info.
- Carattere e controlli un poco più grandi, per leggere meglio anche in orizzontale.

## Stato
La scrittura dei dischi è reale solo su Windows: usa IMAPI2 (`IFileSystemImage`,
`IDiscFormat2Data`, `IDiscFormat2RawCD`) tramite le API di Windows. Serve un masterizzatore
collegato. Su Linux il programma si avvia, apre e modifica le ISO e salva nuove ISO; la
scrittura su disco mostra un messaggio di errore.

La lettura e la scrittura delle immagini ISO sono in Rust puro (`src/iso.rs`):
ISO 9660 livello 1 con estensione Joliet, fino a 4096 settori di tabelle e file fino a 4 GB.
La lettura preferisce Joliet, quindi i nomi lunghi e gli spazi sono conservati se l'immagine
ha Joliet; una ISO solo ISO 9660 mostra i nomi 8.3.

Limiti noti:
- I dischi audio non sono supportati.
- La copia disco copia i file leggibili dal disco montato, non i settori grezzi.
- Per una ISO più grande di 4 GB per singolo file servirebbe UDF.

## Installazione
- **Windows**: `DiscforgeCP-1.3.0-setup.exe` installa il programma, l'icona nel menu Start
  e il collegamento sul desktop (facoltativo). In alternativa si può usare `discforge-cp.exe`.
- **Linux (Debian e Ubuntu)**: `sudo apt install ./discforge-cp_1.3.0_amd64.deb`.

## Compilazione
    cargo run --release

L'eseguibile è in `target/release/discforge-cp.exe` su Windows e in
`target/release/discforge-cp` su Linux.

Gli installer si creano con:
- Windows: `ISCC.exe installer\discforge-cp.iss` dopo `cargo build --release`;
- Linux: `cargo deb` dopo `cargo build --release`.

La pipeline GitHub `rust.yml` compila e prova il programma su Windows. La pipeline
`release.yml` crea l'installer per Windows e il pacchetto `.deb` per Linux e li pubblica
in una release GitHub quando arriva un tag `v*`.

Se vuoi sostenere il mio lavoro, premi il pulsante qui sotto per donare una somma a tua scelta. Ti ringrazio se lo farai! 😉

<a href="https://paypal.me/PeppeCP"><img src="https://img.shields.io/badge/Donate-PayPal-blue.svg?logo=paypal&style=for-the-badge" alt="Donate via PayPal" width="220"></a>
