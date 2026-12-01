#!/bin/sh
# Installe lazyshell depuis la dernière release GitHub.
#
#   curl -fsSL https://raw.githubusercontent.com/thomas-gleizes/lazyshell/main/install.sh | sh
#
# L'archive est vérifiée par sa somme SHA-256 et, si `cosign` est installé, par la signature de
# checksums.txt. Le binaire n'est mis en place que s'il démarre.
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

# fetch <url> <fichier> : sans réponse du serveur, on abandonne au lieu d'attendre sans fin.
fetch() { curl -fsSL --connect-timeout 10 --max-time 300 "$1" -o "$2"; }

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
fetch "${base}/${archive}" "${tmp}/${archive}" \
  || err "$(t "téléchargement impossible : " "download failed: ")${base}/${archive}"

# Signature de checksums.txt par le workflow de release (sans clé, via sigstore).
verify_signature() {
  if ! command -v cosign >/dev/null 2>&1; then
    echo "$(t "cosign absent : signature non vérifiée (somme SHA-256 seulement)" "cosign not found: signature not verified (SHA-256 checksum only)")"
    return
  fi
  fetch "${base}/checksums.txt.sigstore.json" "${tmp}/checksums.txt.sigstore.json" \
    || err "$(t "signature introuvable : " "signature not found: ")${base}/checksums.txt.sigstore.json"
  cosign verify-blob \
    --bundle "${tmp}/checksums.txt.sigstore.json" \
    --certificate-identity-regexp "^https://github\.com/${REPO}/\.github/workflows/release\.yml@refs/(heads/main|tags/v.*)\$" \
    --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
    "${tmp}/checksums.txt" \
    || err "$(t "signature invalide pour checksums.txt" "invalid signature for checksums.txt")"
}

# Vérification de l'intégrité via checksums.txt, publié avec la release.
if fetch "${base}/checksums.txt" "${tmp}/checksums.txt"; then
  verify_signature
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
# Essayé à côté de sa destination (/tmp peut interdire l'exécution), puis renommé : la version
# en place reste intacte tant que la nouvelle n'a pas démarré.
new="${INSTALL_DIR}/.lazyshell.new.$$"
trap 'rm -rf "$tmp"; rm -f "$new"' EXIT INT TERM
install -m 755 "${tmp}/lazyshell" "$new"
version="$("$new" --version)" \
  || err "$(t "le binaire téléchargé ne démarre pas" "the downloaded binary does not start")"
mv -f "$new" "${INSTALL_DIR}/lazyshell"

echo "$(t "Installé : " "Installed: ")${INSTALL_DIR}/lazyshell (${version})"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "$(t "Ajoute ${INSTALL_DIR} à ton PATH :" "Add ${INSTALL_DIR} to your PATH:")  export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
esac
