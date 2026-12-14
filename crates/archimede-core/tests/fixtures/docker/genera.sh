#!/usr/bin/env bash
# Genera fixture reali di errori Docker (BuildKit e push) con progetti di prova
# temporanei, un registry locale `registry:2` e un finto registry (`finto-registry.py`, in
# un container Python) che risponde 401/403/429/503/400 ai caricamenti. Non tocca registry
# reali: tutto passa da 127.0.0.1.
# Uso: bash genera.sh <cartella_output>   (di solito questa cartella)
set -u
OUT="$(cd "$1" && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
W="$(mktemp -d)"
W="$(cd "$W" && (pwd -W 2>/dev/null || pwd))"
REG=127.0.0.1:5801
FAKE=127.0.0.1:5802
export MSYS_NO_PATHCONV=1 BUILDKIT_PROGRESS=plain DOCKER_CLI_HINTS=false
DV="$(docker version --format '{{.Client.Version}}/{{.Server.Version}}' 2>/dev/null)"
BX="$(docker buildx version 2>/dev/null | awk '{print $2}')"

save() { # name op cmd...
  local name="$1" op="$2"; shift 2
  local out; out=$("$@" 2>&1); local code=$?
  out="${out//$W/<tmp>}"
  { echo "# op: $op"; echo "# exit: $code"; echo "# docker: $DV buildx $BX"; printf '%s\n' "$out"; } > "$OUT/$name.txt"
  echo "$name -> exit $code"
}
build() { # dir tag [args...]
  local dir="$1" tag="$2"; shift 2
  docker buildx build --progress=plain --load -t "$tag" "$@" "$dir"
}
proj() { # nome contenuto-del-Dockerfile
  mkdir -p "$W/$1" && printf '%s\n' "$2" > "$W/$1/Dockerfile"
}

docker rm -f arch-fx-registry arch-fx-fake >/dev/null 2>&1
docker run -d --name arch-fx-registry -p "$REG:5000" registry:2 >/dev/null
docker run -d --name arch-fx-fake -p "$FAKE:5000" \
  -v "$(cd "$HERE" && pwd -W 2>/dev/null || pwd):/app:ro" python:3.13-alpine \
  python -u /app/finto-registry.py >/dev/null
sleep 3

# --- build ---
proj ok 'FROM alpine:3.20
RUN echo ok > /ok.txt'
save BUILD_OK__semplice build build "$W/ok" archimede-fx/ok:test

proj step 'FROM alpine:3.20
WORKDIR /app
RUN echo preparazione
RUN echo "compilazione" && exit 3
RUN echo mai'
save DOCKER_BUILD_STEP_FAILED__run_exit build build "$W/step" archimede-fx/step:test

mkdir -p "$W/copy" && printf 'FROM alpine:3.20\nCOPY manca.txt /app/\n' > "$W/copy/Dockerfile"
save DOCKER_BUILD_STEP_FAILED__copy_missing build build "$W/copy" archimede-fx/copy:test

proj multi 'FROM alpine:3.20 AS build
RUN echo base
RUN cat /non/esiste

FROM alpine:3.20
COPY --from=build /etc/hostname /x'
save DOCKER_BUILD_STEP_FAILED__multistage build build "$W/multi" archimede-fx/multi:test

proj base 'FROM alpine:0.0.0-inesistente
RUN echo mai'
save DOCKER_BUILD_BASE_IMAGE_PULL__not_found build build "$W/base" archimede-fx/base:test

proj basenet "FROM 127.0.0.1:5999/nessuno/immagine:1
RUN echo mai"
save DOCKER_BUILD_BASE_IMAGE_PULL__network build build "$W/basenet" archimede-fx/basenet:test

# Il kernel termina il processo con SIGKILL (exit 137), come per un OOM nel container.
proj oom 'FROM alpine:3.20
RUN echo "allocazione"; sleep 30 & kill -9 $!; wait $!'
save DOCKER_BUILD_OOM__exit_137 build build "$W/oom" archimede-fx/oom:test

proj syntax 'FROM alpine:3.20
RUNN echo refuso'
save DOCKER_DOCKERFILE_INVALID__unknown_instruction build build "$W/syntax" archimede-fx/syntax:test

save DOCKER_DOCKERFILE_NOT_FOUND__file build build "$W/ok" archimede-fx/ok:test -f "$W/ok/Dockerfile.manca"
save DOCKER_DOCKERFILE_NOT_FOUND__context build build "$W/manca" archimede-fx/manca:test

# Spazio esaurito dentro lo step (tmpfs da 1 MiB).
proj disk '# syntax=docker/dockerfile:1
FROM alpine:3.20
RUN --mount=type=tmpfs,target=/t,size=1m dd if=/dev/zero of=/t/pieno bs=1M count=4'
save ENV_DISK_LOW__no_space build build "$W/disk" archimede-fx/disk:test

save DOCKER_BUILD_UNKNOWN__platform build build "$W/ok" archimede-fx/ok:test --platform foo/bar/baz/qux

save DOCKER_DAEMON_UNAVAILABLE__build build env DOCKER_HOST=npipe:////./pipe/archimede_inesistente \
  docker buildx build --progress=plain -t archimede-fx/ok:test "$W/ok"
mkdir -p "$W/cfg-vuota"
# Config vuota: il plugin buildx di Docker Desktop (in cliPluginsExtraDirs) non viene trovato.
save DOCKER_BUILDX_MISSING__plugin build docker --config "$W/cfg-vuota" buildx build --progress=plain "$W/ok"
save DOCKER_BUILDX_MISSING__unknown_command build docker --config "$W/cfg-vuota" buildx build "$W/ok"

# --- push ---
docker tag archimede-fx/ok:test "$REG/archimede-fx/ok:test"
save PUSH_OK__registry_locale push docker push "$REG/archimede-fx/ok:test"
save DOCKER_IMAGE_NOT_FOUND__push push docker push "$REG/archimede-fx/mai-costruita:test"
docker tag archimede-fx/ok:test 127.0.0.1:5999/archimede-fx/ok:test
save DOCKER_PUSH_NETWORK__connection_refused push docker push 127.0.0.1:5999/archimede-fx/ok:test
for mode in denied ratelimit fivexx noauth odd; do
  docker tag archimede-fx/ok:test "$FAKE/$mode/app:test"
done
save DOCKER_PUSH_DENIED__403 push docker push "$FAKE/denied/app:test"
save DOCKER_REGISTRY_RATE_LIMIT__429 push docker push "$FAKE/ratelimit/app:test"
save DOCKER_REGISTRY_5XX__503 push docker push "$FAKE/fivexx/app:test"
save DOCKER_REGISTRY_NO_AUTH__401 push docker push "$FAKE/noauth/app:test"
save DOCKER_PUSH_UNKNOWN__400 push docker push "$FAKE/odd/app:test"
save DOCKER_DAEMON_UNAVAILABLE__push push env DOCKER_HOST=npipe:////./pipe/archimede_inesistente \
  docker push "$REG/archimede-fx/ok:test"

docker rm -f arch-fx-registry arch-fx-fake >/dev/null 2>&1
docker image ls --format '{{.Repository}}:{{.Tag}}' | grep -E 'archimede-fx|^127\.0\.0\.1:580[12]/' | xargs -r docker rmi -f >/dev/null 2>&1
rm -rf "$W"
