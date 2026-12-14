//! Ordine delle build (§7.3): un target si costruisce dopo quelli da cui dipende.
//!
//! Le dipendenze vengono da:
//! - `depends_on` dei servizi compose con `build:` nello stesso file;
//! - immagini base costruite in locale: una riga `FROM` del Dockerfile che usa il
//!   repository prodotto da un altro target del job (`FROM shop-base:latest`).
//!
//! Senza dipendenze tutto parte in parallelo (entro il limite delle build contemporanee).
//! Un ciclo non blocca il job: gli archi che lo chiudono vengono ignorati e segnalati.

use super::reference::parse_image;

/// Un target nel grafo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagNode {
    /// File compose e nome del servizio, se il target viene da un compose.
    pub compose: Option<(String, String)>,
    /// `depends_on` del servizio compose.
    pub depends_on: Vec<String>,
    /// Repository prodotto (`localhost:5000/shop-base` o `shop-base`).
    pub repository: String,
    /// Immagini delle righe `FROM` del Dockerfile.
    pub from: Vec<String>,
    /// Nome leggibile (per gli avvisi).
    pub label: String,
}

/// Immagini usate nelle righe `FROM`, esclusi `scratch` e gli stage interni
/// (`FROM build AS final` dopo `FROM … AS build`). Le righe con variabili (`${BASE}`)
/// sono ignorate: il valore si conosce solo durante la build.
pub fn from_images(dockerfile: &str) -> Vec<String> {
    let mut stages: Vec<String> = Vec::new();
    let mut images = Vec::new();
    let mut logical = String::new();
    for raw in dockerfile.lines() {
        let line = raw.trim();
        if logical.is_empty() && (line.starts_with('#') || line.is_empty()) {
            continue;
        }
        if let Some(stripped) = line.strip_suffix('\\') {
            logical.push_str(stripped);
            logical.push(' ');
            continue;
        }
        logical.push_str(line);
        let statement = std::mem::take(&mut logical);
        let mut words = statement.split_whitespace();
        if !words.next().is_some_and(|w| w.eq_ignore_ascii_case("FROM")) {
            continue;
        }
        let rest: Vec<&str> = words.filter(|w| !w.starts_with("--")).collect();
        let Some(image) = rest.first() else { continue };
        let alias = match (rest.get(1), rest.get(2)) {
            (Some(kw), Some(alias)) if kw.eq_ignore_ascii_case("AS") => {
                Some(alias.to_ascii_lowercase())
            }
            _ => None,
        };
        let lower = image.to_ascii_lowercase();
        if lower != "scratch" && !image.contains('$') && !stages.contains(&lower) {
            images.push((*image).to_owned());
        }
        stages.extend(alias);
    }
    images
}

fn same_repository(from: &str, repository: &str) -> bool {
    let (Ok(a), Ok(b)) = (parse_image(from), parse_image(repository)) else {
        return false;
    };
    a.path == b.path && (a.domain.is_none() || a.domain == b.domain)
}

/// Dipendenze di ogni nodo (indici), senza cicli, e gli avvisi per gli archi ignorati.
pub fn dependencies(nodes: &[DagNode]) -> (Vec<Vec<usize>>, Vec<String>) {
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        if let Some((file, _)) = &node.compose {
            for name in &node.depends_on {
                if let Some(j) = nodes.iter().position(|n| {
                    n.compose
                        .as_ref()
                        .is_some_and(|(f, s)| f == file && s == name)
                }) && j != i
                    && !deps[i].contains(&j)
                {
                    deps[i].push(j);
                }
            }
        }
        for image in &node.from {
            for (j, other) in nodes.iter().enumerate() {
                if j != i && same_repository(image, &other.repository) && !deps[i].contains(&j) {
                    deps[i].push(j);
                }
            }
        }
    }
    // Cicli: visita in profondità, un arco verso un nodo "in visita" chiude un ciclo.
    let mut warnings = Vec::new();
    let mut state = vec![0u8; nodes.len()]; // 0 nuovo, 1 in visita, 2 chiuso
    fn visit(
        i: usize,
        nodes: &[DagNode],
        deps: &mut [Vec<usize>],
        state: &mut [u8],
        warnings: &mut Vec<String>,
    ) {
        state[i] = 1;
        let mut k = 0;
        while k < deps[i].len() {
            let j = deps[i][k];
            match state[j] {
                0 => {
                    visit(j, nodes, deps, state, warnings);
                    k += 1;
                }
                1 => {
                    warnings.push(format!(
                        "dipendenza circolare tra {} e {}: ordine ignorato",
                        nodes[i].label, nodes[j].label
                    ));
                    deps[i].remove(k);
                }
                _ => k += 1,
            }
        }
        state[i] = 2;
    }
    for i in 0..nodes.len() {
        if state[i] == 0 {
            visit(i, nodes, &mut deps, &mut state, &mut warnings);
        }
    }
    (deps, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        label: &str,
        compose: Option<(&str, &str)>,
        deps: &[&str],
        repo: &str,
        from: &[&str],
    ) -> DagNode {
        DagNode {
            compose: compose.map(|(f, s)| (f.to_owned(), s.to_owned())),
            depends_on: deps.iter().map(|s| (*s).to_owned()).collect(),
            repository: repo.to_owned(),
            from: from.iter().map(|s| (*s).to_owned()).collect(),
            label: label.to_owned(),
        }
    }

    #[test]
    fn from_lines() {
        let text = "# syntax=docker/dockerfile:1\nARG BASE=alpine\nFROM --platform=$BUILDPLATFORM golang:1.24 AS build\n\
                    RUN go build\nfrom ${BASE}\nFROM build AS test\nFROM scratch\nFROM \\\n  shop-base:latest\nFROM BUILD\n";
        assert_eq!(from_images(text), ["golang:1.24", "shop-base:latest"]);
        assert!(from_images("").is_empty());
    }

    #[test]
    fn compose_and_base_image_edges() {
        let nodes = vec![
            node(
                "base",
                Some(("c.yml", "base")),
                &[],
                "localhost:5000/shop-base",
                &["alpine:3"],
            ),
            node(
                "api",
                Some(("c.yml", "api")),
                &["db", "base"],
                "localhost:5000/shop-api",
                &["shop-base:latest"],
            ),
            node(
                "web",
                Some(("c.yml", "web")),
                &["api"],
                "localhost:5000/shop-web",
                &["node:22"],
            ),
            node(
                "worker",
                None,
                &[],
                "shop-worker",
                &["localhost:5000/shop-base:main-1a2b3c4"],
            ),
            node("altro", Some(("altro.yml", "api")), &[], "x", &[]),
        ];
        let (deps, warnings) = dependencies(&nodes);
        assert!(warnings.is_empty());
        assert_eq!(deps, vec![vec![], vec![0], vec![1], vec![0], vec![]]);
    }

    #[test]
    fn cycles_are_broken_and_reported() {
        let nodes = vec![
            node("a", Some(("c.yml", "a")), &["b"], "a", &[]),
            node("b", Some(("c.yml", "b")), &["a"], "b", &[]),
            node("c", Some(("c.yml", "c")), &["c"], "c", &[]),
        ];
        let (deps, warnings) = dependencies(&nodes);
        assert_eq!(deps, vec![vec![1], vec![], vec![]]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("circolare"));
    }
}
