#!/bin/sh
# Check that a built lorefile links nothing from the build machine (#54): only the system's own
# libraries, so the binary starts on a computer that has nothing installed. On macOS every library
# must be under /usr/lib or /System/Library (not Homebrew's /opt/homebrew or /usr/local); on Linux
# no OpenSSL or libgit2 may be linked (both are compiled in) and every library must come from the
# system's own folders. Windows is not checked here. Usage: sh scripts/check-links.sh <binary or library>...
set -eu

if [ "$#" -eq 0 ]; then
  echo "usage: sh scripts/check-links.sh <binary>..." >&2
  exit 2
fi

bad=0
for bin in "$@"; do
  if [ ! -f "$bin" ]; then
    echo "check-links: $bin is not there" >&2
    exit 2
  fi
  case "$(uname -s)" in
    Darwin)
      # the first line names the file itself; each other line is one library and its versions. A
      # library (the Python package's native file) also lists its own name, its install id: not a link
      own=$(otool -D "$bin" | tail -n +2)
      libs=$(otool -L "$bin" | tail -n +2 | sed -e 's/^[[:space:]]*//' -e 's/ (.*$//')
      for lib in $libs; do
        if [ -n "$own" ] && [ "$lib" = "$own" ]; then
          continue
        fi
        case "$lib" in
          /usr/lib/* | /System/Library/*) ;;
          *)
            echo "::error::$bin links $lib, which a Mac without it can't load: compile it in" >&2
            bad=1
            ;;
        esac
      done
      ;;
    Linux)
      needed=$(readelf -d "$bin" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
      for lib in $needed; do
        case "$lib" in
          libssl* | libcrypto* | libgit2*)
            echo "::error::$bin links $lib, which is meant to be compiled in" >&2
            bad=1
            ;;
        esac
      done
      # where the loader finds each one here: never a folder the build machine added
      ldd "$bin" | while read -r line; do
        case "$line" in
          *"not found"*)
            echo "::error::$bin: $line" >&2
            echo bad
            ;;
          *"=> /usr/local/"* | *"=> /opt/"* | *"=> /home/"*)
            echo "::error::$bin loads a library from outside the system's folders: $line" >&2
            echo bad
            ;;
        esac
      done | grep -q bad && bad=1
      ;;
    *)
      echo "check-links: $(uname -s) is not checked" >&2
      ;;
  esac
  if [ "$bad" -eq 0 ]; then
    echo "check-links: $bin links only the system's libraries"
  fi
done
exit "$bad"
