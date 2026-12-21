#!/usr/bin/env bash
# Genera fixture reali di errori git (LC_ALL=C, repo temporanei).
# Uso: bash genera.sh <cartella_output>   (di solito questa cartella)
set -u
OUT="$1"
W="$(mktemp -d)"
export LC_ALL=C LANG=C GIT_TERMINAL_PROMPT=0 GCM_INTERACTIVE=never
unset LANGUAGE
G="git -c color.ui=never -c core.quotepath=false -c credential.helper= -c init.defaultBranch=main -c user.name=t -c user.email=t@example.com"
save() { # name op cmd...
  local name="$1" op="$2"; shift 2
  local err; err=$("$@" 2>&1 >/dev/null); local code=$?
  { echo "# op: $op"; echo "# exit: $code"; echo "# git: $(git --version)"; printf '%s\n' "$err"; } > "$OUT/$name.txt"
  echo "$name -> exit $code"
}
cd "$W"
# repo di base con due branch divergenti su a.txt
$G init -q base && cd base
echo uno > a.txt && $G add a.txt && $G commit -qm uno
$G switch -qc feature && echo due > a.txt && echo nuovo > b.txt && $G add . && $G commit -qm due
$G switch -q main
save GIT_BRANCH_NOT_FOUND__switch switch $G switch nope
echo locale > a.txt
save GIT_CHECKOUT_CONFLICT__tracked switch $G switch feature
$G checkout -q -- a.txt
echo intruso > b.txt
save GIT_CHECKOUT_CONFLICT__untracked switch $G switch feature
rm b.txt
touch .git/index.lock
save GIT_INDEX_LOCKED__switch switch $G switch feature
rm .git/index.lock
save GIT_BRANCH_INVALID__create switch $G switch -c "bad..name"
$G worktree add -q ../wt-feature feature
save GIT_BRANCH_IN_WORKTREE__switch switch $G switch feature
$G worktree remove --force ../wt-feature
# merge in conflitto → operazione in corso
echo tre > a.txt && $G commit -qam tre
$G merge feature >/dev/null 2>&1
save GIT_OPERATION_IN_PROGRESS__switch switch $G switch feature
save GIT_OPERATION_IN_PROGRESS__pull pull $G pull --no-rebase --ff-only
$G merge --abort
# stash pop in conflitto
echo stash > a.txt && $G stash push -qm "archimede:auto:test" && echo altro > a.txt && $G commit -qam altro
echo sporco > a.txt
save GIT_STASH_CONFLICT__pop_dirty stash_pop $G stash pop
$G checkout -q -- a.txt

$G reset -q --hard && $G stash drop -q 2>/dev/null
cd "$W"
# remote e clone per pull
$G clone -q base clone && cd clone
$G switch -q main
cd ../base && echo remoto > r.txt && $G add r.txt && $G commit -qm remoto && cd ../clone
echo locale > l.txt && $G add l.txt && $G commit -qm locale
save GIT_NOT_FAST_FORWARD__pull pull $G pull --no-rebase --ff-only
$G reset -q --hard origin/main
cd ../base && echo remoto2 > r.txt && $G commit -qam remoto2 && cd ../clone
$G fetch -q && echo sporco > r.txt
save GIT_DIRTY_WORKTREE__pull pull $G pull --no-rebase --ff-only
$G checkout -q -- r.txt
$G switch -qc solo-locale
save GIT_NO_UPSTREAM__pull pull $G pull --no-rebase --ff-only
$G switch -q --detach HEAD
save GIT_DETACHED_HEAD__pull pull $G pull --no-rebase --ff-only
$G switch -q main
$G remote set-url origin "$W/non-esiste"
save GIT_REMOTE_NOT_FOUND__fetch fetch $G fetch
$G remote set-url origin http://127.0.0.1:9/repo.git
save GIT_NETWORK__connection_refused fetch $G fetch
$G remote set-url origin http://host-inesistente.invalid/repo.git
save GIT_NETWORK__dns fetch $G fetch
# server HTTP locale che risponde 401
PORT=48731
python -c "
import http.server, threading
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(401); self.send_header('WWW-Authenticate','Basic realm=\"x\"'); self.send_header('Content-Length','0'); self.end_headers()
    def log_message(self,*a): pass
s=http.server.HTTPServer(('127.0.0.1',$PORT),H)
threading.Timer(8,s.shutdown).start(); s.serve_forever()" &
sleep 1.5
$G remote set-url origin http://127.0.0.1:$PORT/repo.git
save GIT_AUTH_FAILED__http_401 fetch $G fetch
wait
cd "$W" && mkdir non-repo && cd non-repo
save GIT_REPO_INVALID__status other $G status
cd "$W/clone"
save GIT_UNKNOWN__bad_option switch $G switch --opzione-inesistente
# stash pop in conflitto: il messaggio arriva su stdout, si salvano entrambi i flussi
$G init -q stashrepo && cd stashrepo
echo uno > a.txt && $G add . && $G commit -qm uno
echo stash > a.txt && $G stash push -qm "archimede:auto:test" && echo altro > a.txt && $G commit -qam altro
out=$($G stash pop 2>&1); code=$?
{ echo "# op: stash_pop"; echo "# exit: $code"; echo "# git: $(git --version)"; echo "# stream: stdout+stderr"; printf '%s\n' "$out"; } > "$OUT/GIT_STASH_CONFLICT__pop_conflict.txt"
# push: il remote ha un commit che il clone non ha; poi un hook del server che rifiuta
cd "$W" && $G init -q --bare remoto.git
$G clone -q remoto.git pusher 2>/dev/null && cd pusher
echo uno > a.txt && $G add . && $G commit -qm uno && $G push -q origin HEAD:refs/heads/main
cd "$W" && $G clone -q -b main remoto.git altro && cd altro
echo due > b.txt && $G add . && $G commit -qm due && $G push -q origin HEAD:refs/heads/main
cd "$W/pusher" && echo tre > c.txt && $G add . && $G commit -qm tre
save GIT_PUSH_REJECTED__fetch_first push $G push -- origin HEAD:refs/heads/main
$G fetch -q origin && $G rebase -q origin/main
printf '#!/bin/sh\necho "branch protetto: serve una pull request" >&2\nexit 1\n' > "$W/remoto.git/hooks/pre-receive"
chmod +x "$W/remoto.git/hooks/pre-receive"
save GIT_PUSH_DECLINED__pre_receive push $G push -- origin HEAD:refs/heads/main
cd / && rm -rf "$W"
# percorsi temporanei anonimizzati
sed -i -E "s#$(printf '%s' "$W" | sed 's#[.]#\\.#g')#/tmp/fixture#g; s#C:/Users/[^/]+/AppData/Local/Temp/tmp\.[A-Za-z0-9]+#/tmp/fixture#g" "$OUT"/*.txt
# commit (git push con commit): identità mancante, hook pre-commit che rifiuta.
# Si salvano stdout e stderr: «nothing to commit» e l'output degli hook arrivano su stdout.
W2="$(mktemp -d)"
save_all() { # name op cmd...
  local name="$1" op="$2"; shift 2
  local out; out=$("$@" 2>&1); local code=$?
  { echo "# op: $op"; echo "# exit: $code"; echo "# git: $(git --version)"; echo "# stream: stdout+stderr"; printf '%s\n' "$out"; } > "$OUT/$name.txt"
  echo "$name -> exit $code"
}
cd "$W2" && git -c init.defaultBranch=main init -q anonimo && cd anonimo
echo uno > a.txt && git add a.txt
unset GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_COMMITTER_NAME GIT_COMMITTER_EMAIL EMAIL
HOME="$W2" XDG_CONFIG_HOME="$W2" GIT_CONFIG_NOSYSTEM=1 \
  save_all GIT_IDENTITY_MISSING__commit commit git -c color.ui=never -c user.useConfigOnly=true commit -m "primo commit"
cd "$W2" && $G init -q hook && cd hook
echo uno > a.txt && $G add a.txt && $G commit -qm uno
printf '#!/bin/sh\necho "lint: 2 errori in a.txt" >&2\nexit 1\n' > .git/hooks/pre-commit && chmod +x .git/hooks/pre-commit
echo due > a.txt && $G add -A
save_all GIT_COMMIT_FAILED__pre_commit_hook commit $G commit -m "secondo commit"
rm .git/hooks/pre-commit
save_all GIT_COMMIT_MESSAGE_MISSING__empty commit $G commit -m ""
cd / && rm -rf "$W2"
sed -i -E "s#$(printf '%s' "$W2" | sed 's#[.]#\\.#g')#/tmp/fixture#g; s#C:/Users/[^/]+/AppData/Local/Temp/tmp\.[A-Za-z0-9]+#/tmp/fixture#g" "$OUT"/GIT_IDENTITY_MISSING__commit.txt "$OUT"/GIT_COMMIT_FAILED__pre_commit_hook.txt "$OUT"/GIT_COMMIT_MESSAGE_MISSING__empty.txt
