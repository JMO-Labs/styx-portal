# secure_dir <dir>: create the harness work dir (mode 700) or refuse. The ctl channel runs
# shell commands as the user, so a dir anyone else can write to would be code execution.
secure_dir() {
  local d=$1
  if [ -L "$d" ]; then echo "refusing: $d is a symlink" >&2; return 1; fi
  mkdir -p "$(dirname "$d")" && mkdir -p -m 700 "$d" || return 1
  if [ "$(stat -c '%u %a' "$d")" != "$(id -u) 700" ]; then
    echo "refusing: $d must be owned by $(id -un) with mode 700" >&2; return 1
  fi
}
default_workdir() { echo "${XDG_RUNTIME_DIR:-$HOME/.cache}/styx-parity"; }
