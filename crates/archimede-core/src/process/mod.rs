//! Esecuzione di processi esterni (§8.8): runner con timeout, cancellazione
//! dell'intero albero di processi, cattura riga per riga di stdout/stderr.
//!
//! Regola: mai comandi costruiti come stringhe di shell, sempre programma + argomenti.
//!
//! Fase 3.
