//! Classificazione degli errori della CLI `git` (§8.3, §8.6).
//!
//! Il parser lavora sull'output del processo (stdout e stderr, perché alcuni messaggi,
//! come i conflitti di `git stash pop`, arrivano su stdout) e sull'exit code. I comandi
//! git sono sempre lanciati con `LC_ALL=C`, quindi i messaggi sono in inglese e stabili.
//!
//! Ogni codice ha almeno una fixture di log reale in `tests/fixtures/git/`: un errore
//! nuovo visto in uso diventa una nuova fixture e, se serve, una nuova regola.

use super::{OpError, codes};

/// Comando git che ha prodotto l'output (alcune regole dipendono dal contesto).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitOp {
    /// `git fetch`.
    Fetch,
    /// `git pull --ff-only`.
    Pull,
    /// `git switch` / creazione di branch.
    Switch,
    /// `git stash push`.
    Stash,
    /// `git stash pop`.
    StashPop,
    /// `git push`.
    Push,
    /// `git add` / `git commit` (push con commit).
    Commit,
    /// Altri comandi.
    Other,
}

/// Regola: codice, operazioni a cui si applica (vuoto = tutte) e frammenti da cercare
/// (in minuscolo, basta che uno compaia).
struct Rule {
    code: &'static str,
    ops: &'static [GitOp],
    needles: &'static [&'static str],
}

/// Regole in ordine di priorità: la prima che corrisponde vince.
const RULES: &[Rule] = &[
    Rule {
        code: codes::GIT_INDEX_LOCKED,
        ops: &[],
        needles: &[
            ".lock': file exists",
            "another git process seems to be running",
        ],
    },
    Rule {
        code: codes::GIT_STASH_CONFLICT,
        ops: &[GitOp::StashPop],
        needles: &[
            "conflict",
            "would be overwritten by merge",
            "could not restore untracked files",
            "the stash entry is kept",
        ],
    },
    // Push: il server rifiuta (branch protetto, hook) o il remote ha commit che non abbiamo.
    // Prima delle regole generiche, perché «rejected (non-fast-forward)» nel push significa
    // «fai prima il pull», non una divergenza da integrare nel pull.
    Rule {
        code: codes::GIT_PUSH_DECLINED,
        ops: &[GitOp::Push],
        needles: &["[remote rejected]", "hook declined", "protected branch"],
    },
    Rule {
        code: codes::GIT_PUSH_REJECTED,
        ops: &[GitOp::Push],
        needles: &[
            "[rejected]",
            "updates were rejected",
            "(fetch first)",
            "(non-fast-forward)",
        ],
    },
    Rule {
        code: codes::GIT_COMMIT_MESSAGE_MISSING,
        ops: &[GitOp::Commit],
        needles: &["aborting commit due to empty commit message"],
    },
    // Commit senza identità: git si ferma prima di creare il commit.
    Rule {
        code: codes::GIT_IDENTITY_MISSING,
        ops: &[],
        needles: &[
            "please tell me who you are",
            "author identity unknown",
            "committer identity unknown",
            "empty ident name",
            "unable to auto-detect email address",
            "no email was given and auto-detection is disabled",
        ],
    },
    Rule {
        code: codes::GIT_OPERATION_IN_PROGRESS,
        ops: &[],
        needles: &[
            "while merging",
            "you need to resolve your current index first",
            "you have unmerged files",
            "unresolved conflict",
            "you have not concluded your merge",
            "you are in the middle of",
            "it looks like you're in the middle of",
            "rebase in progress",
            "cherry-pick is already in progress",
            "revert is already in progress",
        ],
    },
    Rule {
        code: codes::GIT_REPO_INVALID,
        ops: &[],
        needles: &[
            "not a git repository (or any",
            "fatal: not a git repository",
        ],
    },
    Rule {
        code: codes::GIT_AUTH_FAILED,
        ops: &[],
        needles: &[
            "authentication failed",
            "could not read username",
            "could not read password",
            "terminal prompts disabled",
            "permission denied (publickey",
            "host key verification failed",
            "invalid username or password",
            "http basic: access denied",
            "the requested url returned error: 401",
            "the requested url returned error: 403",
        ],
    },
    Rule {
        code: codes::GIT_REMOTE_NOT_FOUND,
        ops: &[],
        needles: &[
            "does not appear to be a git repository",
            "repository not found",
            "the requested url returned error: 404",
            "no such remote",
        ],
    },
    Rule {
        code: codes::GIT_NETWORK,
        ops: &[],
        needles: &[
            "could not resolve host",
            "could not resolve hostname",
            "failed to connect to",
            "could not connect to server",
            "couldn't connect to server",
            "connection timed out",
            "connection refused",
            "connection reset",
            "operation timed out",
            "network is unreachable",
            "no route to host",
            "temporary failure in name resolution",
            "early eof",
            "the remote end hung up unexpectedly",
            "rpc failed",
            "ssl_connect",
            "gnutls_handshake",
            "schannel",
            "unable to access",
            "could not read from remote repository",
            "the requested url returned error: 5",
        ],
    },
    Rule {
        code: codes::GIT_NOT_FAST_FORWARD,
        ops: &[],
        needles: &[
            "not possible to fast-forward",
            "diverging branches can't be fast-forwarded",
            "rejected (non-fast-forward)",
        ],
    },
    Rule {
        code: codes::GIT_DIRTY_WORKTREE,
        ops: &[GitOp::Pull],
        needles: &[
            "would be overwritten by merge",
            "please commit your changes or stash them before you merge",
            "cannot pull with rebase: you have unstaged changes",
        ],
    },
    Rule {
        code: codes::GIT_CHECKOUT_CONFLICT,
        ops: &[],
        needles: &[
            "would be overwritten by checkout",
            "before you switch branches",
            "would be removed by checkout",
        ],
    },
    Rule {
        code: codes::GIT_BRANCH_IN_WORKTREE,
        ops: &[],
        // git ≥ 2.42 / versioni precedenti.
        needles: &[
            "is already used by worktree at",
            "is already checked out at",
        ],
    },
    Rule {
        code: codes::GIT_BRANCH_INVALID,
        ops: &[],
        needles: &["is not a valid branch name"],
    },
    Rule {
        code: codes::GIT_BRANCH_NOT_FOUND,
        ops: &[],
        needles: &[
            "invalid reference",
            "did not match any file(s) known to git",
            "couldn't find remote ref",
            "not a valid object name",
            "no such branch",
        ],
    },
    Rule {
        code: codes::GIT_NO_UPSTREAM,
        ops: &[],
        needles: &[
            "there is no tracking information for the current branch",
            "has no upstream branch",
        ],
    },
    Rule {
        code: codes::GIT_DETACHED_HEAD,
        ops: &[],
        needles: &["you are not currently on a branch"],
    },
];

/// Classifica l'output di un comando git fallito.
///
/// `lines` è l'output del comando (stdout e stderr, nell'ordine di arrivo, già redatto).
pub fn classify(op: GitOp, exit_code: Option<i32>, lines: &[String]) -> OpError {
    let lower: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    let code = RULES
        .iter()
        .filter(|r| r.ops.is_empty() || r.ops.contains(&op))
        .find(|r| {
            lower
                .iter()
                .any(|line| r.needles.iter().any(|n| line.contains(n)))
        })
        .map_or(
            // Un commit fallito senza una causa riconosciuta è quasi sempre un hook
            // (pre-commit, commit-msg) che ha rifiutato: il suo output è nel log.
            if op == GitOp::Commit {
                codes::GIT_COMMIT_FAILED
            } else {
                codes::GIT_UNKNOWN
            },
            |r| r.code,
        );

    let mut err = OpError::new(code);
    err.exit_code = exit_code;
    // Nel push la riga utile è quella del ref rifiutato (`! [rejected] … (fetch first)`),
    // non il generico «failed to push some refs».
    let rejected_ref = (op == GitOp::Push)
        .then(|| {
            lines
                .iter()
                .map(|l| l.trim())
                .find(|l| l.starts_with("! ["))
        })
        .flatten()
        .map(|l| l.trim_start_matches("! ").to_owned());
    if let Some(detail) = rejected_ref.or_else(|| main_message(lines)) {
        err.detail = Some(detail);
    }
    err.files = involved_files(lines);
    err
}

/// Il messaggio principale di git: la prima riga `fatal:` (la causa), altrimenti la
/// prima `error:`, altrimenti la prima riga significativa.
pub fn main_message(lines: &[String]) -> Option<String> {
    let trimmed = || lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let strip = |l: &str, p: &str| l[p.len()..].trim().to_owned();
    trimmed()
        .find(|l| l.starts_with("fatal:"))
        .map(|l| strip(l, "fatal:"))
        .or_else(|| {
            trimmed()
                .find(|l| l.starts_with("error:"))
                .map(|l| strip(l, "error:"))
        })
        .or_else(|| {
            trimmed()
                .find(|l| !l.starts_with("hint:") && !l.starts_with("From "))
                .map(ToOwned::to_owned)
        })
}

/// File elencati da git: righe indentate con tab dopo un'intestazione «…following files…»,
/// file in conflitto (`CONFLICT (…): Merge conflict in <file>`, `both modified: <file>`).
pub fn involved_files(lines: &[String]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    let mut push = |f: &str| {
        let f = f.trim();
        if !f.is_empty() && !files.iter().any(|x| x == f) {
            files.push(f.to_owned());
        }
    };
    let mut in_list = false;
    for line in lines {
        let lower = line.to_lowercase();
        if lower.contains("following") && (lower.contains("files") || lower.contains("file")) {
            in_list = true;
            continue;
        }
        if in_list {
            if let Some(rest) = line.strip_prefix('\t') {
                push(rest);
                continue;
            }
            in_list = false;
        }
        if let Some(idx) = line.find("Merge conflict in ") {
            push(&line[idx + "Merge conflict in ".len()..]);
        } else if let Some(rest) = line.trim_start().strip_prefix("both modified:") {
            push(rest);
        }
    }
    files
}

/// Validazione di un nome di branch prima di passarlo a git (§13): niente argomenti che
/// sembrano opzioni e le regole principali di `git check-ref-format --branch`.
///
/// # Errors
///
/// [`codes::GIT_BRANCH_INVALID`] con il motivo nel dettaglio.
pub fn validate_branch_name(name: &str) -> Result<(), OpError> {
    let invalid = |why: &str| {
        Err(OpError::new(codes::GIT_BRANCH_INVALID).with_detail(format!("«{name}»: {why}")))
    };
    if name.is_empty() {
        return invalid("nome vuoto");
    }
    if name.len() > 250 {
        return invalid("nome troppo lungo");
    }
    if name.starts_with('-') {
        return invalid("non può iniziare con «-»");
    }
    if name == "HEAD" || name == "@" {
        return invalid("nome riservato");
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains("//") {
        return invalid("«/» all'inizio, alla fine o doppio");
    }
    if name.ends_with('.') || name.contains("..") || name.contains("@{") {
        return invalid("contiene «..», «@{» o termina con «.»");
    }
    if name
        .split('/')
        .any(|part| part.starts_with('.') || part.ends_with(".lock"))
    {
        return invalid("un componente inizia con «.» o termina con «.lock»");
    }
    if name
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
    {
        return invalid("contiene spazi o caratteri non ammessi (~ ^ : ? * [ \\)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(ToOwned::to_owned).collect()
    }

    #[test]
    fn main_message_prefers_fatal_then_error() {
        let out = lines("hint: x\nerror: primo\nfatal: causa\n");
        assert_eq!(main_message(&out).as_deref(), Some("causa"));
        let out = lines("hint: x\nerror: primo\n");
        assert_eq!(main_message(&out).as_deref(), Some("primo"));
        let out = lines("\nThere is no tracking information.\n");
        assert_eq!(
            main_message(&out).as_deref(),
            Some("There is no tracking information.")
        );
        assert_eq!(main_message(&[]), None);
    }

    #[test]
    fn files_are_extracted_from_lists_and_conflicts() {
        let out = lines(
            "error: Your local changes to the following files would be overwritten by checkout:\n\ta.txt\n\tdir/b.txt\nPlease commit\nCONFLICT (content): Merge conflict in c.txt\n\tboth modified:   c.txt\n",
        );
        assert_eq!(involved_files(&out), vec!["a.txt", "dir/b.txt", "c.txt"]);
    }

    #[test]
    fn op_specific_rules() {
        let out = lines(
            "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt\n",
        );
        assert_eq!(
            classify(GitOp::Pull, Some(1), &out).code,
            codes::GIT_DIRTY_WORKTREE
        );
        assert_eq!(
            classify(GitOp::StashPop, Some(1), &out).code,
            codes::GIT_STASH_CONFLICT
        );
        assert_eq!(
            classify(GitOp::Switch, Some(1), &out).code,
            codes::GIT_UNKNOWN
        );
    }

    #[test]
    fn push_rules_take_precedence_and_keep_the_rejected_ref() {
        let out = lines(
            "To /tmp/r.git\n ! [rejected]        HEAD -> main (non-fast-forward)\nerror: failed to push some refs to '/tmp/r.git'\n",
        );
        let err = classify(GitOp::Push, Some(1), &out);
        assert_eq!(err.code, codes::GIT_PUSH_REJECTED);
        assert_eq!(
            err.detail.as_deref(),
            Some("[rejected]        HEAD -> main (non-fast-forward)")
        );
        // Le regole del push valgono solo per il push.
        assert_ne!(
            classify(GitOp::Fetch, Some(1), &out).code,
            codes::GIT_PUSH_REJECTED
        );
        let out = lines(
            "remote: error: GH006: Protected branch update failed for refs/heads/main.\n ! [remote rejected] main -> main (protected branch hook declined)\n",
        );
        assert_eq!(
            classify(GitOp::Push, Some(1), &out).code,
            codes::GIT_PUSH_DECLINED
        );
    }

    #[test]
    fn unknown_output_keeps_the_message() {
        let err = classify(GitOp::Fetch, Some(1), &lines("fatal: qualcosa di nuovo"));
        assert_eq!(err.code, codes::GIT_UNKNOWN);
        assert_eq!(err.detail.as_deref(), Some("qualcosa di nuovo"));
        assert_eq!(err.exit_code, Some(1));
    }

    #[test]
    fn branch_names_are_validated() {
        for ok in ["main", "feature/cart", "release-1.2", "fix_x", "utente/ü"] {
            assert!(validate_branch_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "", "-x", "--force", "a..b", "a b", "a~1", "a^", "a:b", "a?", "a*", "a[", "a\\b", "/a",
            "a/", "a//b", ".a", "a/.b", "a.lock", "a.", "HEAD", "a@{1}", "a\tb",
        ] {
            let err = validate_branch_name(bad).unwrap_err();
            assert_eq!(err.code, codes::GIT_BRANCH_INVALID, "{bad}");
        }
    }
}
