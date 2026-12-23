#!/usr/bin/env sh
# Download starter open-source SIL OFL Cyrillic+Latin fonts into app/assets/fonts/
# and verify each file has a valid TrueType (00010000) or OpenType (OTTO) header.

set -eu

OUT_DIR="${1:-app/assets/fonts}"
mkdir -p "$OUT_DIR"

has_valid_font_magic() {
  file="$1"
  [ -s "$file" ] || return 1
  size="$(wc -c < "$file" | tr -d '[:space:]')"
  [ "$size" -ge 1024 ] || return 1
  magic="$(od -An -tx1 -N4 "$file" | tr -d '[:space:]')"
  case "$magic" in
    00010000|4f54544f) return 0 ;;
    *) return 1 ;;
  esac
}

fetch_font() {
  filename="$1"
  url="$2"
  dest="${OUT_DIR}/${filename}"
  tmp="${dest}.tmp"

  if [ -f "$dest" ]; then
    if has_valid_font_magic "$dest"; then
      echo "SKIP  ${filename} (already present and valid)"
      return 0
    fi
    echo "WARN  ${filename} failed header check; re-downloading"
    rm -f "$dest"
  fi

  echo "FETCH ${filename}"
  rm -f "$tmp"
  curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 15 --max-time 60 -o "$tmp" "$url"

  if ! has_valid_font_magic "$tmp"; then
    echo "ERROR ${filename} is not a valid TrueType/OpenType font file" >&2
    rm -f "$tmp"
    exit 1
  fi

  mv "$tmp" "$dest"
  echo "OK    ${filename}"
}

# Official Google Fonts GitHub raw URLs (SIL OFL 1.1, Cyrillic + Latin).
fetch_font "Inter.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/inter/Inter%5Bopsz%2Cwght%5D.ttf"
fetch_font "Montserrat.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/montserrat/Montserrat%5Bwght%5D.ttf"
fetch_font "Oswald.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/oswald/Oswald%5Bwght%5D.ttf"
fetch_font "BebasNeue-Regular.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/bebasneue/BebasNeue-Regular.ttf"
fetch_font "PlayfairDisplay.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/playfairdisplay/PlayfairDisplay%5Bwght%5D.ttf"
fetch_font "Caveat.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/caveat/Caveat%5Bwght%5D.ttf"
fetch_font "JetBrainsMono.ttf" "https://raw.githubusercontent.com/google/fonts/main/ofl/jetbrainsmono/JetBrainsMono%5Bwght%5D.ttf"

echo "Done: 7 starter fonts ready in ${OUT_DIR}"
