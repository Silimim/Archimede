//! Path normalizzati: la chiave stabile di servizi, progetti automatici e override (§5.3).
//!
//! Una chiave è un percorso assoluto, senza `.`/`..`, con separatore `/`, senza `/`
//! finale e, sui filesystem che non distinguono maiuscole e minuscole (Windows, macOS),
//! in minuscolo. Due percorsi che indicano la stessa cartella producono la stessa chiave
//! anche se scritti in modo diverso (`C:\Projects\Shop\` e `c:/projects/shop`).

use std::path::{Component, Path, PathBuf};

/// Il filesystem di riferimento non distingue maiuscole e minuscole.
pub const CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

/// Percorso assoluto con `.` e `..` risolti in modo lessicale (senza seguire i link).
pub fn absolute(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Chiave normalizzata di un percorso.
pub fn path_key(path: &Path) -> String {
    let abs = absolute(path);
    let mut key = abs.to_string_lossy().replace('\\', "/");
    if let Some(rest) = key.strip_prefix("//?/UNC/") {
        key = format!("//{rest}");
    } else if let Some(rest) = key.strip_prefix("//?/") {
        key = rest.to_owned();
    }
    while key.len() > 1 && key.ends_with('/') && !is_drive_root(&key) {
        key.pop();
    }
    if CASE_INSENSITIVE {
        key = key.to_lowercase();
    }
    key
}

fn is_drive_root(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

/// `key` è uguale ad `ancestor` o si trova al suo interno.
pub fn is_within(key: &str, ancestor: &str) -> bool {
    match key.strip_prefix(ancestor) {
        Some("") => true,
        Some(rest) => rest.starts_with('/') || ancestor.ends_with('/'),
        None => false,
    }
}

/// Chiave della cartella che contiene `key` (`None` per una radice del filesystem).
pub fn parent_key(key: &str) -> Option<&str> {
    let trimmed = key.strip_suffix('/').unwrap_or(key);
    let idx = trimmed.rfind('/')?;
    let parent = &key[..idx];
    if parent.is_empty() {
        Some("/")
    } else if parent.len() == 2 && parent.ends_with(':') {
        // `c:` → `c:/`: la radice di un'unità Windows mantiene la barra.
        Some(&key[..=idx])
    } else {
        Some(parent)
    }
}

/// Percorso relativo di `path` rispetto a `base`, con separatore `/` (`.` se coincidono).
pub fn relative(base: &Path, path: &Path) -> Option<String> {
    let base_key = path_key(base);
    let key = path_key(path);
    if !is_within(&key, &base_key) {
        return None;
    }
    // Si lavora sul percorso originale per conservare maiuscole/minuscole.
    let abs = absolute(path);
    let abs_base = absolute(base);
    let rel = abs
        .strip_prefix(&abs_base)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            let skip = base_key.trim_end_matches('/').len();
            key[skip..].trim_start_matches('/').to_owned()
        });
    Some(if rel.is_empty() { ".".to_owned() } else { rel })
}

/// Nome dell'ultimo componente di un percorso (o il percorso stesso se non ne ha).
pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Confronto tra nomi di file secondo il filesystem di riferimento.
pub fn names_equal(a: &str, b: &str) -> bool {
    if CASE_INSENSITIVE {
        a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_normalized() {
        assert_eq!(
            path_key(Path::new(r"C:\Projects\Shop\")),
            path_key(Path::new("c:/projects/shop"))
        );
        assert_eq!(path_key(Path::new(r"C:\Projects\Shop")), "c:/projects/shop");
        assert_eq!(
            path_key(Path::new(r"C:\Projects\.\Shop\..\Blog")),
            "c:/projects/blog"
        );
        assert_eq!(path_key(Path::new(r"\\?\C:\Projects")), "c:/projects");
        assert_eq!(path_key(Path::new(r"C:\")), "c:/");
        assert_eq!(parent_key("c:/projects"), Some("c:/"));
        assert_eq!(parent_key("c:/"), None);
        assert!(is_within("c:/projects/shop", "c:/"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_paths_are_normalized() {
        assert_eq!(path_key(Path::new("/home/dev/Shop/")), "/home/dev/Shop");
        assert_eq!(path_key(Path::new("/home/dev/./a/../b")), "/home/dev/b");
        assert_eq!(parent_key("/home"), Some("/"));
        assert!(is_within("/home/dev", "/"));
    }

    #[test]
    fn within_requires_a_component_boundary() {
        assert!(is_within("c:/p/shop", "c:/p/shop"));
        assert!(is_within("c:/p/shop/api", "c:/p/shop"));
        assert!(!is_within("c:/p/shopping", "c:/p/shop"));
        assert!(!is_within("c:/p", "c:/p/shop"));
    }

    #[test]
    fn parent_of_nested_key() {
        assert_eq!(parent_key("c:/p/shop/api"), Some("c:/p/shop"));
        assert_eq!(parent_key("/srv/shop/api"), Some("/srv/shop"));
    }

    #[test]
    fn relative_paths_use_forward_slashes() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let nested = base.join("services").join("Api").join("Dockerfile");
        assert_eq!(
            relative(base, &nested).as_deref(),
            Some("services/Api/Dockerfile")
        );
        assert_eq!(relative(base, base).as_deref(), Some("."));
        assert_eq!(relative(&base.join("a"), &base.join("b")), None);
    }
}
