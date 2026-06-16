#!/bin/sh
# open-clipboard installer.
#
#   curl -fsSL https://raw.githubusercontent.com/mdmmn378/open-clipboard/main/install.sh | sh
#
# Environment overrides:
#   OC_REPO      GitHub "owner/repo"        (default: mdmmn378/open-clipboard)
#   OC_VERSION   tag to install, e.g. v0.1.0 (default: latest release)
#   OC_BINDIR    install directory          (default: ~/.local/bin, or /usr/local/bin as root)
set -eu

REPO="${OC_REPO:-mdmmn378/open-clipboard}"
BIN="open-clipboard"

err() {
	echo "error: $*" >&2
	exit 1
}

# --- platform detection -----------------------------------------------------
os="$(uname -s)"
[ "$os" = "Linux" ] || err "open-clipboard only supports Linux (detected: $os)."

arch="$(uname -m)"
case "$arch" in
x86_64 | amd64) arch="x86_64" ;;
aarch64 | arm64) arch="aarch64" ;;
*) err "unsupported architecture: $arch (supported: x86_64, aarch64)." ;;
esac

# musl builds are statically linked, so they run on any Linux distro.
target="${arch}-unknown-linux-musl"

# --- pick a downloader ------------------------------------------------------
if command -v curl >/dev/null 2>&1; then
	dl() { curl -fsSL "$1" -o "$2"; }
	fetch() { curl -fsSL "$1"; }
elif command -v wget >/dev/null 2>&1; then
	dl() { wget -qO "$2" "$1"; }
	fetch() { wget -qO- "$1"; }
else
	err "need curl or wget installed."
fi

# --- resolve version --------------------------------------------------------
version="${OC_VERSION:-}"
if [ -z "$version" ]; then
	echo "Resolving latest release of $REPO ..."
	version="$(fetch "https://api.github.com/repos/${REPO}/releases/latest" |
		grep '"tag_name"' | head -n1 | cut -d'"' -f4)"
	[ -n "$version" ] || err "could not determine the latest version (set OC_VERSION)."
fi

# --- choose install dir -----------------------------------------------------
if [ -n "${OC_BINDIR:-}" ]; then
	bindir="$OC_BINDIR"
elif [ "$(id -u)" = "0" ]; then
	bindir="/usr/local/bin"
else
	bindir="$HOME/.local/bin"
fi
mkdir -p "$bindir"

# --- download, verify, install ---------------------------------------------
archive="${BIN}-${version}-${target}.tar.gz"
base_url="https://github.com/${REPO}/releases/download/${version}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo "Downloading ${archive} ..."
dl "${base_url}/${archive}" "${tmp}/${archive}" || err "download failed: ${base_url}/${archive}"

# Verify the checksum when available and a verifier is present.
if command -v sha256sum >/dev/null 2>&1 &&
	dl "${base_url}/${archive}.sha256" "${tmp}/${archive}.sha256" 2>/dev/null; then
	echo "Verifying checksum ..."
	expected="$(cut -d' ' -f1 <"${tmp}/${archive}.sha256")"
	actual="$(sha256sum "${tmp}/${archive}" | cut -d' ' -f1)"
	[ "$expected" = "$actual" ] || err "checksum mismatch (expected $expected, got $actual)."
fi

tar -xzf "${tmp}/${archive}" -C "$tmp"
install -m 0755 "${tmp}/${BIN}" "${bindir}/${BIN}"

echo "Installed ${BIN} ${version} -> ${bindir}/${BIN}"

# --- post-install hints -----------------------------------------------------
case ":${PATH}:" in
*":${bindir}:"*) : ;;
*) echo "note: ${bindir} is not on your PATH. Add it, e.g.:
      echo 'export PATH=\"${bindir}:\$PATH\"' >> ~/.profile" ;;
esac

if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] &&
	! command -v xclip >/dev/null 2>&1 &&
	! command -v wl-copy >/dev/null 2>&1; then
	echo "note: install 'xclip' (X11) or 'wl-clipboard' (Wayland) for system-clipboard support."
fi

echo "Run '${BIN} help' to get started."
