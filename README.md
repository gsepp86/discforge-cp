# Discforge CP 1.1

Discforge CP è un masterizzatore per Windows scritto in Rust.

## Funzioni
- **Rilevamento dei masterizzatori** con IMAPI2: l'elenco delle unità arriva da Windows,
  insieme allo stato del disco inserito (spazio libero e spazio totale). Il pulsante
  *Aggiorna* ripete la ricerca.
- Modalità **Dati**: aggiunta di file e cartelle, calcolo della dimensione, etichetta del disco,
  scelta del file system (ISO 9660 + Joliet oppure UDF), opzione multisessione e verifica.
- Modalità **Immagine ISO**: masterizzazione di file .iso esistenti, scritti così come sono.
- Modalità **Modifica ISO**: apertura di una ISO, elenco del contenuto, rimozione di file e
  cartelle, aggiunta di nuovi elementi, modifica dell'etichetta; il risultato si può salvare
  come nuova ISO oppure masterizzare.
- Modalità **Copia disco**: copia dei file di un disco sorgente su un disco vuoto.
- Controllo della capacità in base al supporto (CD, DVD, DVD DL, Blu-ray).
- Masterizzazione in thread separato, con fasi, progresso e annullamento.
- Impostazioni (ingranaggio in alto a destra): tema chiaro/scuro e sezione Info.

## Stato
La scrittura dei dischi è reale: usa IMAPI2 (`IFileSystemImage`, `IDiscFormat2Data`,
`IDiscFormat2RawCD`) tramite le API di Windows. Servono Windows e un masterizzatore collegato.

La lettura e la scrittura delle immagini ISO sono invece in Rust puro (`src/iso.rs`):
ISO 9660 livello 1 con estensione Joliet, fino a 4096 settori di tabelle e file fino a 4 GB.
La lettura preferisce Joliet, quindi i nomi lunghi e gli spazi sono conservati se l'immagine
ha Joliet; una ISO solo ISO 9660 mostra i nomi 8.3.

Limiti noti:
- I dischi audio non sono supportati.
- La copia disco copia i file leggibili dal disco montato, non i settori grezzi.
- Per una ISO più grande di 4 GB per singolo file servirebbe UDF.

## Compilazione
    cargo run --release

L'eseguibile è in `target/release/discforge-cp.exe`. La pipeline GitHub compila e pubblica
l'eseguibile come artefatto `discforge-cp-windows`.
