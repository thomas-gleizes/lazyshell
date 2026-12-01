#!/bin/sh
# Installe lazyshell depuis la dernière release GitHub.
#
#   curl -fsSL https://raw.githubusercontent.com/thomas-gleizes/lazyshell/main/install.sh | sh
#
# Variables d'environnement :
#   LAZYSHELL_VERSION      tag à installer (ex. v0.2.0) ; par défaut, la dernière release
#   LAZYSHELL_INSTALL_DIR  dossier d'installation ; par défaut ~/.local/bin
set -eu

REPO="thomas-gleizes/lazyshell"
INSTALL_DIR="${LAZYSHELL_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${LAZYSHELL_VERSION:-latest}"

# Même langue que lazyshell : `language: fr` dans sa config utilisateur, anglais sinon.
config="${XDG_CONFIG_HOME:-$HOME/.config}/lazyshell/config.yaml"
if grep -Eqs "^language:[[:space:]]*[\"']?fr[\"']?[[:space:]]*(#.*)?$" "$config"; then
  lang=fr
else
  lang=en
fi

# t <français> <anglais> : le texte dans la langue choisie.
t() { if [ "$lang" = fr ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }
err() { printf '%s%s\n' "$(t 'erreur : ' 'error: ')" "$*" >&2; exit 1; }
need() {
  command -v "$1" >/dev/null 2>&1 \
    || err "$(t "« $1 » est requis mais introuvable" "\"$1\" is required but was not found")"
}

need curl
need tar
need uname

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=darwin ;;
  *) err "$(t "système non supporté : $(uname -s) (Linux et macOS uniquement)" "unsupported system: $(uname -s) (Linux and macOS only)")" ;;
esac

case "$(uname -m)" in
  x86_64 | amd64) arch=amd64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) err "$(t "architecture non supportée : $(uname -m)" "unsupported architecture: $(uname -m)")" ;;
esac

archive="lazyshell_${os}_${arch}.tar.gz"
if [ "$VERSION" = "latest" ]; then
  base="https://github.com/${REPO}/releases/latest/download"
else
  base="https://github.com/${REPO}/releases/download/${VERSION}"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "$(t "Téléchargement de" "Downloading") ${archive} (${VERSION})…"
curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}" \
  || err "$(t "téléchargement impossible : " "download failed: ")${base}/${archive}"

# Vérification de l'intégrité via checksums.txt, publié avec la release.
if curl -fsSL "${base}/checksums.txt" -o "${tmp}/checksums.txt"; then
  expected="$(grep " ${archive}\$" "${tmp}/checksums.txt" | cut -d' ' -f1)"
  [ -n "$expected" ] || err "$(t "${archive} absent de checksums.txt" "${archive} is missing from checksums.txt")"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "${tmp}/${archive}" | cut -d' ' -f1)"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "${tmp}/${archive}" | cut -d' ' -f1)"
  else
    err "$(t "ni sha256sum ni shasum disponible pour vérifier l'archive" "neither sha256sum nor shasum is available to verify the archive")"
  fi
  [ "$expected" = "$actual" ] || err "$(t "somme de contrôle invalide pour" "invalid checksum for") ${archive}"
else
  err "$(t "checksums.txt introuvable : impossible de vérifier l'archive" "checksums.txt not found: cannot verify the archive")"
fi

tar -xzf "${tmp}/${archive}" -C "$tmp" lazyshell
mkdir -p "$INSTALL_DIR"
install -m 755 "${tmp}/lazyshell" "${INSTALL_DIR}/lazyshell"

echo "$(t "Installé : " "Installed: ")${INSTALL_DIR}/lazyshell ($("${INSTALL_DIR}/lazyshell" --version))"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "$(t "Ajoute ${INSTALL_DIR} à ton PATH :" "Add ${INSTALL_DIR} to your PATH:")  export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
esac
