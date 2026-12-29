#!/bin/sh
# Installs the weavon program from a GitHub Release of Weavon.
#
#   curl -fsSL https://weavon.org/install.sh | sh
#   curl -fsSL https://weavon.org/install.sh | sh -s -- --as-pandoc
#   curl -fsSL https://weavon.org/install.sh | sh -s -- --version v0.3.3 --dir ~/.local/bin
#
# Run with --help for all options. The script needs only a POSIX shell,
# curl or wget, tar, and sha256sum, shasum or openssl.
if [ -n "${ZSH_VERSION:-}" ]; then
  emulate sh
fi
set -eu

# The shell reads the braces to the end before it runs a command, so a
# download that stops early runs nothing.
{
REPO_URL="https://github.com/weavon/weavon"
API_URL="https://api.github.com/repos/weavon/weavon/releases/latest"

version="${WEAVON_VERSION:-}"
install_dir="${WEAVON_INSTALL_DIR:-~/.local/bin}"
base_url="${WEAVON_RELEASE_BASE_URL:-$REPO_URL/releases/download}"
target="${WEAVON_TARGET:-}"
as_pandoc=0
case "${WEAVON_AS_PANDOC:-0}" in 1 | true | yes) as_pandoc=1 ;; esac
force=0
uninstall=0
no_modify_path=0
case "${WEAVON_NO_MODIFY_PATH:-0}" in 1 | true | yes) no_modify_path=1 ;; esac
work=""
staged=""
rollback=0
profile_tmp=""

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-}" != "dumb" ]; then
  bold=$(printf '\033[1m')
  green=$(printf '\033[32m')
  yellow=$(printf '\033[33m')
  red=$(printf '\033[31m')
  reset=$(printf '\033[0m')
else
  bold=""
  green=""
  yellow=""
  red=""
  reset=""
fi

say() {
  printf '%s\n' "${green}weavon:${reset} $*"
}

note() {
  printf '%s\n' "${yellow}weavon:${reset} $*"
}

fail() {
  printf '%s\n' "${red}weavon: error:${reset} $*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Install weavon from a GitHub Release.

Usage: install.sh [OPTIONS]
       curl -fsSL https://weavon.org/install.sh | sh -s -- [OPTIONS]

Options:
  --version TAG   Install the release TAG, for example v0.3.3 (default: the latest).
  --dir DIR       Install into DIR (default: ~/.local/bin).
  --as-pandoc        Also make DIR/pandoc a link to weavon (drop-in mode).
  --force            Rename a DIR/pandoc that is not a link to weavon to
                     DIR/pandoc.weavon-saved, then make the link.
  --no-modify-path   Do not add DIR to your shell profile PATH.
  --uninstall        Remove DIR/weavon, the DIR/pandoc link and the PATH line,
                     and rename DIR/pandoc.weavon-saved back to DIR/pandoc.
  -h, --help         Show this text.

Environment:
  WEAVON_VERSION, WEAVON_INSTALL_DIR, WEAVON_AS_PANDOC=1 and
  WEAVON_NO_MODIFY_PATH=1 set the same values as the options.
  WEAVON_RELEASE_BASE_URL replaces
  https://github.com/weavon/weavon/releases/download. WEAVON_TARGET
  replaces the detected target, for example x86_64-apple-darwin,
  x86_64-unknown-linux-musl or aarch64-unknown-linux-musl. NO_COLOR
  turns off the colours.
EOF
}

need_value() {
  if [ "$#" -lt 2 ] || [ -z "$2" ]; then
    fail "option $1 needs a value. Run with --help for the options."
  fi
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      need_value "$@"
      version="$2"
      shift
      ;;
    --version=*)
      need_value --version "${1#*=}"
      version="${1#*=}"
      ;;
    --dir)
      need_value "$@"
      install_dir="$2"
      shift
      ;;
    --dir=*)
      need_value --dir "${1#*=}"
      install_dir="${1#*=}"
      ;;
    --as-pandoc) as_pandoc=1 ;;
    --force) force=1 ;;
    --no-modify-path) no_modify_path=1 ;;
    --uninstall) uninstall=1 ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) fail "unknown option '$1'. Run with --help for the options." ;;
  esac
  shift
done

nl=$(printf '\n_')
nl=${nl%_}
cr=$(printf '\r')
given_dir="$install_dir"
# shellcheck disable=SC2088
case "$install_dir" in
  /*) ;;
  "~" | "~/"*)
    [ -n "${HOME:-}" ] || fail "no install folder. Set HOME or use --dir DIR."
    install_dir="$HOME${install_dir#"~"}"
    given_dir="$install_dir"
    ;;
  *)
    # In a removed folder, zsh sets PWD to a dot.
    case "${PWD:-}" in
      /*) install_dir="$PWD/$install_dir" ;;
      *) fail "the current folder does not exist. Use an absolute folder with --dir DIR." ;;
    esac
    ;;
esac
case "$install_dir" in
  *"$nl"* | *"$cr"*) fail "the install folder must not hold a line break." ;;
esac

rest="$install_dir/"
install_dir=""
while [ -n "$rest" ]; do
  part="${rest%%/*}"
  rest="${rest#*/}"
  case "$part" in
    "" | .) ;;
    ..) install_dir="${install_dir%/*}" ;;
    *) install_dir="$install_dir/$part" ;;
  esac
done
install_dir="${install_dir:-/}"

has() {
  command -v "$1" >/dev/null 2>&1
}

cleanup() {
  if [ -n "$staged" ]; then
    if [ "$rollback" = 1 ] && [ ! -e "$staged/weavon" ]; then
      if [ -e "$staged/previous" ] || [ -L "$staged/previous" ]; then
        mv -f "$staged/previous" "$dest" || fail "restore $dest from $staged/previous."
      else
        rm -f "$dest"
      fi
    fi
    rm -rf "$staged"
  fi
  if [ -n "$profile_tmp" ]; then
    rm -f "$profile_tmp"
  fi
  if [ -n "$work" ]; then
    rm -rf "$work"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# A location without a scheme is relative and stays on HTTPS (RFC 3986, section 4.2).
leaves_https() {
  grep -Ei '^[[:space:]]*location:[[:space:]]*[a-z][a-z0-9+.-]*:' "$1" |
    grep -Eiqv '^[[:space:]]*location:[[:space:]]*https:'
}

# GNU wget obeys `--https-only` only in a recursive download, but it prints the
# headers of each redirect, as BusyBox does. wget2 prints no headers with -q, but
# it obeys `--https-only` and leaves an empty file. An old BusyBox has neither
# option, so there a redirect to HTTP passes without a check.
wget_download() {
  case "$1" in
    https://*) ;;
    *)
      wget -q -O "$2" "$1"
      return
      ;;
  esac
  show=$(wget --help 2>&1 | sed -n 's/^[[:space:]]*-S[, ].*/-S/p')
  secure=$(wget --help 2>&1 | sed -n 's/^[[:space:]]*--https-only .*/--https-only/p')
  if ! wget -q ${show:+"$show"} ${secure:+"$secure"} -O "$2" "$1" >"$2.headers" 2>&1; then
    grep '^wget:' "$2.headers" >&2
    return 1
  fi
  if [ ! -s "$2" ] || leaves_https "$2.headers"; then
    rm -f "$2"
    printf '%s\n' "$1 is empty or redirects to a URL that is not HTTPS." >&2
    return 1
  fi
}

# With `--retry`, curl 8.14.1 of macOS exits 0 after a failure that it does not
# retry, such as HTTP 404, so this loop does the retries.
curl_download() {
  for delay in 1 2 4 ""; do
    rc=0
    http_code=$(curl -fsSL -w '%{http_code}' "$@") || rc=$?
    case "$rc:$http_code" in
      28:* | 22:408 | 22:429 | 22:50[0234]) ;;
      *) return "$rc" ;;
    esac
    [ -z "$delay" ] || sleep "$delay"
  done
  return "$rc"
}

# Writes the body of URL $1 to the file $2.
download() {
  if has curl; then
    case "$1" in
      https://*) curl_download --proto '=https' --tlsv1.2 -o "$2" "$1" ;;
      *) curl_download -o "$2" "$1" ;;
    esac || return
    if [ ! -s "$2" ]; then
      printf '%s\n' "$1 is empty." >&2
      return 1
    fi
  elif has wget; then
    wget_download "$1" "$2"
  else
    fail "curl or wget is necessary. Install one of them and run the installer again."
  fi
}

# Prints the tag of the latest release.
latest_tag() {
  tag=""
  if has curl; then
    tag=$(curl -fsSLI --proto '=https' --tlsv1.2 -o /dev/null -w '%{url_effective}' "$REPO_URL/releases/latest" 2>/dev/null || true)
  elif has wget; then
    headers="$work/latest.headers"
    wget -q -S --spider "$REPO_URL/releases/latest" >"$headers" 2>&1 || true
    leaves_https "$headers" || tag=$(sed -n 's/^ *[Ll]ocation: *//p' "$headers" | tail -n 1)
  fi
  tag=$(printf '%s' "${tag##*/}" | tr -d '\r')
  case "$tag" in
    v[0-9]*) ;;
    *)
      json="$work/latest.json"
      download "$API_URL" "$json" 2>/dev/null || true
      tag=$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$json" 2>/dev/null | head -n 1)
      ;;
  esac
  case "$tag" in
    v[0-9]*) printf '%s\n' "$tag" ;;
    *) fail "could not find the latest release. Use --version TAG, for example --version v0.3.3." ;;
  esac
}

validate_version() {
  case "$1" in
    *"$nl"*) fail "invalid version '$1'. Use a release tag such as v0.3.3." ;;
  esac
  printf '%s\n' "$1" | grep -Eq '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' ||
    fail "invalid version '$1'. Use a release tag such as v0.3.3."
}

is_android_linux() {
  [ "$(uname -o 2>/dev/null || true)" = "Android" ] ||
    [ -n "${ANDROID_ROOT:-}" ] ||
    [ -e /system/bin/linker64 ]
}

is_musl_linux() {
  ldd_out=$(ldd --version 2>&1 || true)
  if printf '%s\n' "$ldd_out" | grep -qi musl; then
    return 0
  fi
  if printf '%s\n' "$ldd_out" | grep -qiE 'glibc|gnu libc'; then
    return 1
  fi
  for loader in /lib/ld-musl-*.so.1; do
    [ -e "$loader" ] && return 0
  done
  return 1
}

# Returns success when glibc is older than 2.35 (the Ubuntu 22.04 baseline of
# the GNU Linux archives), so older distributions use the static musl build.
glibc_below_235() {
  ver=$( (ldd --version 2>&1 || true) | head -n 1 | sed -n 's/.* \([0-9][0-9]*\.[0-9][0-9]*\)$/\1/p')
  [ -n "$ver" ] || return 1
  major=${ver%%.*}
  minor=${ver#*.}
  [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 35 ]; }
}

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case "$os" in
    Darwin)
      os_part="apple-darwin"
      # A shell under Rosetta 2 reports x86_64 on Apple silicon.
      if [ "$arch" = "x86_64" ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = "1" ]; then
        arch="arm64"
      fi
      ;;
    Linux)
      if is_android_linux || is_musl_linux || glibc_below_235; then
        os_part="unknown-linux-musl"
      else
        os_part="unknown-linux-gnu"
      fi
      ;;
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
      fail "use install.ps1 on Windows: irm https://weavon.org/install.ps1 | iex"
      ;;
    *) fail "no release build for the operating system '$os'. Run 'cargo install weavon-cli' instead." ;;
  esac
  case "$arch" in
    arm64 | aarch64) arch_part="aarch64" ;;
    x86_64 | amd64) arch_part="x86_64" ;;
    *) fail "no release build for the processor '$arch'. Run 'cargo install weavon-cli' instead." ;;
  esac
  printf '%s\n' "$arch_part-$os_part"
}

# Prints the SHA-256 checksum of the file $1 in lower case.
sha256_of() {
  if has sha256sum; then
    sha256sum < "$1" | awk '{ print $1 }'
  elif has shasum; then
    shasum -a 256 < "$1" | awk '{ print $1 }'
  elif has openssl; then
    openssl dgst -sha256 -r < "$1" | awk '{ print $1 }'
  else
    fail "sha256sum, shasum or openssl is necessary to check the download."
  fi
}

# Returns success when the file $1 is a link to weavon in the same folder.
is_weavon_link() {
  [ -L "$1" ] || return 1
  case "$(readlink "$1")" in
    weavon | ./weavon | "$install_dir/weavon") return 0 ;;
    *) return 1 ;;
  esac
}

posix_path_line() {
  printf "export PATH=\"%s:\$PATH\"\\n" "$(printf '%s\n' "$1" | LC_ALL=C sed 's/[\\"$`]/\\&/g')"
}

fish_path_line() {
  printf "fish_add_path '%s'\\n" "$(printf '%s\n' "$1" | LC_ALL=C sed "s/[\\\\']/\\\\&/g")"
}

remove_path_from_profile() {
  candidate="$1"
  [ -f "$candidate" ] || return 1
  grep -Fq '# Added by weavon installer' "$candidate" 2>/dev/null || return 1
  export_line=$(posix_path_line "$install_dir")
  fish_line=$(fish_path_line "$install_dir")
  export_line_0_3_1=$(posix_path_line "$given_dir")
  fish_line_0_3_1=$(fish_path_line "$given_dir")
  if [ ! -w "$candidate" ]; then
    note "$candidate is read-only, so the installer did not remove the PATH entry."
    return 1
  fi
  profile_tmp="$candidate.weavon.tmp.$$"
  cp -p "$candidate" "$profile_tmp" || {
    profile_tmp=""
    return 1
  }
  if WEAVON_MARKER='# Added by weavon installer' \
    WEAVON_LINE1="$export_line" \
    WEAVON_LINE2="$fish_line" \
    WEAVON_LINE3="$export_line_0_3_1" \
    WEAVON_LINE4="$fish_line_0_3_1" \
    awk '
      BEGIN {
        marker = ENVIRON["WEAVON_MARKER"]
        for (i = 1; i <= 4; i++) {
          path_lines[ENVIRON["WEAVON_LINE" i]] = 1
        }
        pending = 0
        removed = 0
      }
      {
        if (pending) {
          if ($0 in path_lines) {
            pending = 0
            removed = 1
            next
          }
          print pending_line
          pending = 0
        }
        if ($0 == marker) {
          pending = 1
          pending_line = $0
          next
        }
        print $0
      }
      END {
        if (pending) {
          print pending_line
        }
        if (!removed) {
          exit 3
        }
      }
    ' "$candidate" > "$profile_tmp"; then
    if [ -L "$candidate" ]; then
      cat "$profile_tmp" > "$candidate"
      rm -f "$profile_tmp"
    else
      mv -f "$profile_tmp" "$candidate"
    fi
    profile_tmp=""
    say "removed $install_dir from PATH in $candidate"
    return 0
  fi
  rm -f "$profile_tmp"
  profile_tmp=""
  return 1
}

remove_path_entries() {
  [ -n "${HOME:-}" ] || return 1
  any_removed=1
  seen=""
  zdotdir="${ZDOTDIR:-$HOME}"
  fish_config="${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish"
  for candidate in \
    "$zdotdir/.zshrc" \
    "$HOME/.zshrc" \
    "$HOME/.bash_profile" \
    "$HOME/.bash_login" \
    "$HOME/.bashrc" \
    "$HOME/.profile" \
    "$fish_config"
  do
    case "$seen" in
      *"|$candidate|"*) continue ;;
    esac
    seen="$seen|$candidate|"
    if remove_path_from_profile "$candidate"; then
      any_removed=0
    fi
  done
  return "$any_removed"
}

run_uninstall() {
  removed=0
  if [ -e "$install_dir/weavon" ] || [ -L "$install_dir/weavon" ]; then
    rm -f "$install_dir/weavon"
    say "removed $install_dir/weavon"
    removed=1
  fi
  link="$install_dir/pandoc"
  saved="$install_dir/pandoc.weavon-saved"
  if is_weavon_link "$link"; then
    rm -f "$link"
    say "removed the link $link"
    removed=1
  elif [ -e "$link" ]; then
    note "kept $link, because it is not a link to weavon"
  fi
  if { [ -e "$saved" ] || [ -L "$saved" ]; } && [ ! -e "$link" ] && [ ! -L "$link" ]; then
    mv "$saved" "$link"
    say "restored $link from $saved"
    removed=1
  fi
  if remove_path_entries; then
    removed=1
  fi
  if [ "$removed" -eq 0 ]; then
    say "nothing to remove in $install_dir"
  fi
}

check_pandoc_link() {
  link="$install_dir/pandoc"
  saved="$install_dir/pandoc.weavon-saved"
  if [ -d "$link" ] && [ ! -L "$link" ]; then
    fail "$link is a folder. Remove it, or install without --as-pandoc."
  fi
  if { [ -e "$link" ] || [ -L "$link" ]; } && ! is_weavon_link "$link"; then
    if [ "$force" -ne 1 ]; then
      fail "$link exists and is not a link to weavon. Weavon changed nothing.
  Run the installer again with --force to rename it to $saved,
  or install into a different folder with --dir DIR."
    fi
    if [ -e "$saved" ] || [ -L "$saved" ]; then
      fail "$link is not a link to weavon, and $saved already exists.
  Weavon changed nothing. Move $saved to a different folder, then run the
  installer again."
    fi
  fi
}

link_pandoc() {
  link="$install_dir/pandoc"
  saved="$install_dir/pandoc.weavon-saved"
  if ! is_weavon_link "$link"; then
    moved=0
    if [ -e "$link" ] || [ -L "$link" ]; then
      mv "$link" "$saved"
      moved=1
      say "saved the old $link as $saved (--force)"
    fi
    if ! ln -s weavon "$link"; then
      if [ "$moved" = 1 ]; then
        mv "$saved" "$link"
        note "put the old $link back"
      fi
      fail "could not link $link to weavon."
    fi
    say "linked $link -> weavon (drop-in mode)"
  fi
  found=$(command -v pandoc 2>/dev/null || true)
  if [ -n "$found" ] && [ "$found" != "$link" ]; then
    note "$found comes first on your PATH, so the pandoc command still runs it."
  fi
}

detect_shell_profile() {
  shell_name=$(basename "${SHELL:-sh}")
  home_dir="${HOME:-~}"
  case "$shell_name" in
    zsh)
      zdotdir="${ZDOTDIR:-$home_dir}"
      profile="$zdotdir/.zshrc"
      path_line=$(posix_path_line "$install_dir")
      reload_cmd=". \"$profile\""
      ;;
    bash)
      if [ "$(uname -s)" = "Darwin" ]; then
        if [ -f "$home_dir/.bash_profile" ]; then
          profile="$home_dir/.bash_profile"
        elif [ -f "$home_dir/.bash_login" ]; then
          profile="$home_dir/.bash_login"
        elif [ -f "$home_dir/.profile" ]; then
          profile="$home_dir/.profile"
        else
          profile="$home_dir/.bash_profile"
        fi
      else
        if [ -f "$home_dir/.bashrc" ]; then
          profile="$home_dir/.bashrc"
        elif [ -f "$home_dir/.bash_profile" ]; then
          profile="$home_dir/.bash_profile"
        elif [ -f "$home_dir/.bash_login" ]; then
          profile="$home_dir/.bash_login"
        elif [ -f "$home_dir/.profile" ]; then
          profile="$home_dir/.profile"
        else
          profile="$home_dir/.bashrc"
        fi
      fi
      path_line=$(posix_path_line "$install_dir")
      reload_cmd=". \"$profile\""
      ;;
    fish)
      profile="${XDG_CONFIG_HOME:-$home_dir/.config}/fish/config.fish"
      path_line=$(fish_path_line "$install_dir")
      reload_cmd="source \"$profile\""
      ;;
    *)
      profile="$home_dir/.profile"
      path_line=$(posix_path_line "$install_dir")
      reload_cmd=". \"$profile\""
      ;;
  esac
  if [ -n "${HOME:-}" ]; then
    # Display a literal tilde in user-facing shell instructions.
    # shellcheck disable=SC2088
    case "$profile" in
      "$HOME"/*) profile_display="~/${profile#"$HOME/"}" ;;
      *) profile_display="$profile" ;;
    esac
  else
    profile_display="$profile"
  fi
}

print_manual_path_help() {
  detect_shell_profile
  note "$install_dir is not on your PATH. Add it with this command, then open a new shell."
  case "$shell_name" in
    fish) printf '\n  %s\n\n' "$path_line" ;;
    *)
      quoted=$(printf '%s\n' "$path_line" | LC_ALL=C sed "s/'/'\\\\''/g")
      printf '\n  %s\n\n' "printf '%s\\n' '$quoted' >> $profile_display"
      ;;
  esac
}

configure_path() {
  case ":${PATH:-}:" in
    *":$install_dir:"*)
      found=$(command -v weavon 2>/dev/null || true)
      if [ -n "$found" ] && [ "$found" != "$install_dir/weavon" ]; then
        note "$found comes first on your PATH. Remove it or move $install_dir earlier on the PATH."
      fi
      return 0
      ;;
  esac
  if [ "$no_modify_path" -eq 1 ] || [ -z "${HOME:-}" ]; then
    print_manual_path_help
    return 0
  fi
  detect_shell_profile
  if [ -f "$profile" ] && grep -Fxq -e "$path_line" "$profile" 2>/dev/null; then
    say "$profile already adds $install_dir to PATH. Run '$reload_cmd' or open a new shell."
    return 0
  fi
  if [ -e "$profile" ] && [ ! -w "$profile" ]; then
    note "$profile is read-only, so the installer did not edit it."
    note "Run this command to use weavon in this shell:"
    printf '\n  %s\n\n' "$path_line"
    note "To add it permanently, make $profile writable (for example: chmod u+w \"$profile\") and add that line."
    return 0
  fi
  profile_dir=$(dirname "$profile")
  if ! mkdir -p "$profile_dir" 2>/dev/null || [ ! -w "$profile_dir" ]; then
    note "$profile_dir is not writable, so the installer did not edit $profile."
    note "Run this command to use weavon in this shell:"
    printf '\n  %s\n\n' "$path_line"
    return 0
  fi
  if [ -s "$profile" ] && [ "$(tail -c 1 "$profile" | wc -l | tr -d ' ')" -eq 0 ]; then
    printf '\n' >> "$profile"
  fi
  printf '# Added by weavon installer\n%s\n' "$path_line" >> "$profile"
  say "added $install_dir to PATH in $profile"
  say "to use weavon in this shell, run: ${bold}$reload_cmd${reset} (or open a new shell)"
}

if [ "$uninstall" -eq 1 ]; then
  run_uninstall
  exit 0
fi

if [ "$as_pandoc" -eq 1 ]; then
  check_pandoc_link
fi

if [ -n "$version" ]; then
  validate_version "$version"
fi

if [ -n "${TMPDIR:-}" ] && [ -d "$TMPDIR" ]; then
  tmp_base="${TMPDIR%/}"
else
  tmp_base="/tmp"
fi
work=$(mktemp -d "${tmp_base:-/}/weavon-install.XXXXXXXX" 2>/dev/null || mktemp -d 2>/dev/null || mktemp -d -t weavon) ||
  fail "could not make a temporary folder."
[ -d "$work" ] || fail "could not make a temporary folder."

[ -n "$target" ] || target=$(detect_target)
[ -n "$version" ] || version=$(latest_tag)
validate_version "$version"
case "$version" in
  v*) tag="$version" ;;
  *) tag="v$version" ;;
esac

archive="weavon-$tag-$target.tar.gz"
url="$base_url/$tag/$archive"
say "installing ${bold}weavon $tag${reset} for $target"
if ! download "$url" "$work/$archive"; then
  case "$target" in
    *-unknown-linux-musl)
      fail "could not download $url. Static Linux musl archives are published for releases after v0.2.0; install a newer release with --version TAG, or run 'cargo install weavon-cli'."
      ;;
    *)
      fail "could not download $url. Check the version with --version, or see $REPO_URL/releases."
      ;;
  esac
fi
download "$url.sha256" "$work/$archive.sha256" ||
  fail "could not download $url.sha256."

expected=$(awk 'NR == 1 { print $1 }' "$work/$archive.sha256" | tr 'A-F' 'a-f' | tr -d '\r')
actual=$(sha256_of "$work/$archive" | tr 'A-F' 'a-f')
if [ "${#expected}" -ne 64 ] || [ "$expected" != "$actual" ]; then
  rm -f "$work/$archive"
  fail "the SHA-256 checksum of $archive does not match.
  expected: $expected
  actual:   $actual
  Weavon installed nothing. Try again later, or report the problem at $REPO_URL/issues."
fi
say "checked the SHA-256 checksum"

mkdir "$work/unpacked"
tar -xzf "$work/$archive" -C "$work/unpacked" || fail "could not unpack $archive."
binary="$work/unpacked/weavon-$tag-$target/weavon"
if [ ! -f "$binary" ]; then
  binary=$(find "$work/unpacked" -type f -name weavon | head -n 1)
fi
if [ -z "$binary" ] || [ ! -f "$binary" ]; then
  fail "$archive has no weavon program."
fi
chmod 0755 "$binary"
"$binary" --version >/dev/null 2>&1 ||
  fail "the downloaded program does not run on this computer ($target). Weavon installed nothing."

mkdir -p "$install_dir" || fail "could not make $install_dir. Use --dir DIR."
dest="$install_dir/weavon"
if [ -d "$dest" ]; then
  fail "$dest is a folder. Remove it, or install into a different folder with --dir DIR."
fi
staged=$(mktemp -d "$install_dir/.weavon.install.XXXXXXXX") || fail "could not write to $install_dir. Use --dir DIR."
cp "$binary" "$staged/weavon"
chmod 0755 "$staged/weavon"
if [ -e "$dest" ] || [ -L "$dest" ]; then
  ln -P "$dest" "$staged/previous" 2>/dev/null || cp -pP "$dest" "$staged/previous"
fi
rollback=1
mv -f "$staged/weavon" "$dest"
version_out=$("$dest" --version) ||
  fail "$dest failed to run. Check your permissions and try again."
installed=$(printf '%s\n' "$version_out" | head -n 1)

if [ "$as_pandoc" -eq 1 ]; then
  link_pandoc
fi
rollback=0
say "installed ${bold}$installed${reset} to $dest"

case "$install_dir" in
  *:*) note "A colon separates folders on PATH. Run $dest directly or choose another folder with --dir DIR."; exit 0 ;;
esac
configure_path
say "try it:    ${bold}echo '# Hello' | weavon -t html${reset}"
say "next step: ${bold}weavon doctor${reset}"
}
