#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: win11-vm.sh <command> [args]   (runs on an Apple Silicon Mac with qemu, swtpm and hdiutil)
  create ISO         prepare, then boot an unattended Windows 11 ARM64 install from the official ISO you downloaded
  prepare [ISO]      make the disk, UEFI vars, TPM state, and the unattend disc (autounattend.xml, lab-firstlogon.ps1, the
                     ssh public key ARDIA_LAB_WIN_KEY, an optional ARDIA_SETUP=<Ardia arm64 setup.exe>); fetches virtio-win.iso
  render             print the autounattend.xml prepare would write (for review and tests)
  selftest           boot the VM's UEFI firmware with TPM, virtio-net and the discs but no Windows ISO for a few seconds,
                     take a screendump and quit: proves qemu, HVF, swtpm, edk2 and the discs before any ISO exists
  run                boot (or resume installing) headless; VNC on 127.0.0.1:5901, ssh forwarded to 127.0.0.1:2222
  ssh [cmd...]       ssh into the guest as the lab user with the lab key
  shot NAME          QMP screendump to <vm dir>/shots/NAME.png
  status             print one JSON line
  stop               quit qemu and swtpm
  Files live in ARDIA_LAB_WIN_DIR (default ~/test-lab/windows/<vm>, vm = ARDIA_LAB_WIN_VM or ardia-win11).
  Windows Setup accepts the license terms on your behalf as the licensee running this unattended install. The ISO
  comes from https://www.microsoft.com/software-download/windows11arm64, downloaded by hand: never script around it."

vm="${ARDIA_LAB_WIN_VM:-ardia-win11}"
win_root="${ARDIA_LAB_WIN_ROOT:-$lab_root/windows}"
dir="${ARDIA_LAB_WIN_DIR:-$win_root/$vm}"
key="${ARDIA_LAB_WIN_KEY:-$HOME/.ssh/vm_ed25519}"
user="${ARDIA_LAB_WIN_USER:-ardia}"
ssh_port="${ARDIA_LAB_WIN_SSH_PORT:-2222}"
vnc_display="${ARDIA_LAB_WIN_VNC:-1}"
disk_gb="${ARDIA_LAB_WIN_DISK_GB:-80}"
memory_mb="${ARDIA_LAB_WIN_MEMORY_MB:-8192}"
cpus="${ARDIA_LAB_WIN_CPUS:-4}"
edition="${ARDIA_LAB_WIN_EDITION:-Windows 11 Pro}"
product_key="${ARDIA_LAB_WIN_PRODUCT_KEY:-VK7JG-NPHTM-C97JM-9MPGT-3V66T}"
virtio_url="https://fedorapeople.org/groups/virt/virtio-win/direct-downloads/stable-virtio/virtio-win.iso"
virtio_iso="$win_root/virtio-win.iso"
qmp_sock="$dir/qmp.sock"
tpm_sock="$dir/tpm/swtpm.sock"

qemu_share() {
  local prefix
  prefix="$(brew --prefix qemu 2>/dev/null || true)"
  for candidate in "$prefix/share/qemu" /opt/homebrew/share/qemu /usr/local/share/qemu; do
    [ -f "$candidate/edk2-aarch64-code.fd" ] && { echo "$candidate"; return 0; }
  done
  return 1
}

driver_paths() {
  local n=0 letter
  for letter in D E F G H I J K; do
    n=$((n + 1))
    printf '        <PathAndCredentials wcm:action="add" wcm:keyValue="%s"><Path>%s:\\NetKVM\\w11\\ARM64</Path></PathAndCredentials>\n' "$n" "$letter"
  done
}

xml_escape() { python3 -I -c 'import sys, xml.sax.saxutils as s; print(s.escape(sys.argv[1], {"\"": "&quot;"}))' "$1"; }

render() {
  local password="$1" tpm_bypass="$2"
  python3 -I - "$test_lab_dir/win11/autounattend.xml.in" \
    "$(driver_paths)" "$tpm_bypass" "$(xml_escape "$edition")" "$(xml_escape "$product_key")" "$(xml_escape "$user")" "$(xml_escape "$password")" "ARDIA-LAB" <<'PY'
import sys
template, drivers, tpm, edition, key, user, password, name = sys.argv[1:9]
text = open(template).read()
for token, value in {"@DRIVER_PATHS@": drivers.rstrip("\n"), "@BYPASS_TPM@": tpm, "@EDITION@": edition, "@PRODUCT_KEY@": key, "@USER@": user, "@PASSWORD@": password, "@COMPUTER_NAME@": name}.items():
    text = text.replace(token, value)
leftover = [t for t in ["@DRIVER_PATHS@", "@BYPASS_TPM@", "@EDITION@", "@PRODUCT_KEY@", "@USER@", "@PASSWORD@", "@COMPUTER_NAME@"] if t in text]
if leftover:
    sys.exit(f"unfilled placeholders: {leftover}")
sys.stdout.write(text)
PY
}

qmp() {
  python3 -I - "$qmp_sock" "$@" <<'PY'
import json, socket, sys
path, commands = sys.argv[1], sys.argv[2:]
s = socket.socket(socket.AF_UNIX)
s.settimeout(20)
s.connect(path)
f = s.makefile("rw")
f.readline()
f.write(json.dumps({"execute": "qmp_capabilities"}) + "\n"); f.flush(); f.readline()
for command in commands:
    f.write(command + "\n"); f.flush()
    while True:
        line = json.loads(f.readline())
        if "return" in line or "error" in line:
            print(json.dumps(line)); break
PY
}

running() { [ -f "$dir/qemu.pid" ] && kill -0 "$(cat "$dir/qemu.pid")" 2>/dev/null; }

start_tpm() {
  command -v swtpm >/dev/null || die "swtpm isn't installed (brew install swtpm)"
  mkdir -p "$dir/tpm"
  if [ ! -S "$tpm_sock" ] || ! { [ -f "$dir/tpm/swtpm.pid" ] && kill -0 "$(cat "$dir/tpm/swtpm.pid")" 2>/dev/null; }; then
    rm -f "$tpm_sock"
    swtpm socket --tpm2 --tpmstate dir="$dir/tpm" --ctrl "type=unixio,path=$tpm_sock" --pid "file=$dir/tpm/swtpm.pid" --daemon --log "file=$dir/tpm/swtpm.log"
  fi
}

stop_tpm() {
  [ -f "$dir/tpm/swtpm.pid" ] || return 0
  kill "$(cat "$dir/tpm/swtpm.pid")" 2>/dev/null || true
  rm -f "$dir/tpm/swtpm.pid" "$tpm_sock"
}

boot() {
  local windows_iso="$1" with_tpm="$2" share
  share="$(qemu_share)" || die "no edk2-aarch64-code.fd (brew install qemu)"
  local args=(-name "$vm" -machine "virt,highmem=on" -accel hvf -cpu host -smp "$cpus" -m "$memory_mb")
  args+=(-drive "if=pflash,format=raw,readonly=on,file=$share/edk2-aarch64-code.fd")
  args+=(-drive "if=pflash,format=raw,file=$dir/vars.fd")
  args+=(-device ramfb -device "qemu-xhci,id=xhci" -device usb-kbd -device usb-tablet)
  args+=(-drive "if=none,id=nvm,file=$dir/disk.qcow2,format=qcow2,discard=unmap" -device "nvme,serial=ardialab0,drive=nvm,bootindex=0")
  [ -z "$windows_iso" ] || args+=(-drive "if=none,id=wincd,media=cdrom,readonly=on,file=$windows_iso" -device "usb-storage,drive=wincd,bootindex=1")
  args+=(-drive "if=none,id=virtiocd,media=cdrom,readonly=on,file=$virtio_iso" -device "usb-storage,drive=virtiocd")
  args+=(-drive "if=none,id=unattendcd,media=cdrom,readonly=on,file=$dir/unattend.iso" -device "usb-storage,drive=unattendcd")
  args+=(-nic "user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$ssh_port-:22")
  args+=(-display none -vnc "127.0.0.1:$vnc_display" -qmp "unix:$qmp_sock,server,nowait")
  args+=(-daemonize -pidfile "$dir/qemu.pid" -D "$dir/qemu.log")
  if [ "$with_tpm" = 1 ]; then
    start_tpm
    args+=(-chardev "socket,id=chrtpm,path=$tpm_sock" -tpmdev "emulator,id=tpm0,chardev=chrtpm" -device "tpm-tis-device,tpmdev=tpm0")
  fi
  rm -f "$qmp_sock"
  qemu-system-aarch64 "${args[@]}" 2>"$dir/qemu.stderr"
}

boot_with_fallback() {
  local windows_iso="$1"
  if [ "$(cat "$dir/tpm-mode" 2>/dev/null || echo tpm)" = tpm ]; then
    if boot "$windows_iso" 1; then
      echo tpm >"$dir/tpm-mode"
      return 0
    fi
    cp "$dir/qemu.stderr" "$dir/qemu-tpm.stderr"
    note "qemu refused the TPM 2.0 device ($(tail -1 "$dir/qemu-tpm.stderr")); booting without it, and Setup skips its TPM check"
  fi
  echo none >"$dir/tpm-mode"
  render "$(cat "$dir/password.txt")" 1 >"$dir/unattend/autounattend.xml"
  make_unattend_iso
  boot "$windows_iso" 0
}

make_unattend_iso() {
  rm -f "$dir/unattend.iso"
  hdiutil makehybrid -quiet -iso -joliet -default-volume-name UNATTEND -o "$dir/unattend.iso" "$dir/unattend"
}

check_iso() {
  local iso="$1"
  [ -f "$iso" ] || die "no Windows ISO at $iso: download Windows 11 ARM64 from https://www.microsoft.com/software-download/windows11arm64 by hand"
  case "$(basename "$iso" | tr '[:upper:]' '[:lower:]')" in
    *arm64* | *aarch64* | *a64*) ;;
    *) die "$iso doesn't look like an ARM64 ISO (its name has no arm64/aarch64)" ;;
  esac
}

prepare() {
  local share
  command -v qemu-system-aarch64 >/dev/null || die "qemu isn't installed (brew install qemu)"
  command -v qemu-img >/dev/null || die "qemu-img isn't installed (brew install qemu)"
  share="$(qemu_share)" || die "no edk2-aarch64-code.fd (brew install qemu)"
  mkdir -p "$dir/unattend" "$dir/shots"
  chmod 700 "$dir"
  [ -f "$virtio_iso" ] || { note "downloading virtio-win.iso"; curl -fsSL --retry 3 -o "$virtio_iso.part" "$virtio_url"; mv "$virtio_iso.part" "$virtio_iso"; }
  [ -f "$dir/disk.qcow2" ] || qemu-img create -q -f qcow2 "$dir/disk.qcow2" "${disk_gb}G"
  [ -f "$dir/vars.fd" ] || { cp "$share/edk2-arm-vars.fd" "$dir/vars.fd"; truncate -s 64m "$dir/vars.fd"; }
  [ -f "$key" ] || ssh-keygen -q -t ed25519 -N "" -C ardia-test-lab-vm -f "$key"
  [ -s "$dir/password.txt" ] || { (umask 077; python3 -I -c 'import secrets; print("Lab" + secrets.token_hex(10))' >"$dir/password.txt"); }
  cp "$test_lab_dir/win11/lab-firstlogon.ps1" "$dir/unattend/lab-firstlogon.ps1"
  cp "$key.pub" "$dir/unattend/authorized_keys"
  rm -f "$dir/unattend/"Ardia*Setup*arm64*.exe
  [ -z "${ARDIA_SETUP:-}" ] || cp "$ARDIA_SETUP" "$dir/unattend/Ardia-Setup-arm64.exe"
  render "$(cat "$dir/password.txt")" "$([ "$(cat "$dir/tpm-mode" 2>/dev/null || echo tpm)" = tpm ] && echo 0 || echo 1)" >"$dir/unattend/autounattend.xml"
  make_unattend_iso
  [ -z "${1:-}" ] || { check_iso "$1"; ln -sf "$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")" "$dir/windows.iso"; }
  note "prepared $dir"
}

cmd="${1:-}"
[ -n "$cmd" ] || { echo "$usage" >&2; exit 2; }
shift
case "$cmd" in
  -h | --help) echo "$usage" ;;
  render) render "${1:-example-password}" "${2:-0}" ;;
  prepare) prepare "${1:-}" ;;
  create)
    iso="${1:?$usage}"
    check_iso "$iso"
    running && die "$vm is already running (win11-vm.sh status)"
    prepare "$iso"
    boot_with_fallback "$dir/windows.iso"
    qmp '{"execute":"send-key","arguments":{"keys":[{"type":"qcode","data":"spc"}]}}' >/dev/null 2>&1 || true
    echo "installing Windows 11 ARM64 unattended in $vm (TPM: $(cat "$dir/tpm-mode")); watch: ssh -L 5901:127.0.0.1:590$vnc_display <host>, then vnc://127.0.0.1:5901"
    echo "when C:\\ardia-lab-ready exists (about 20-40 min): $0 ssh"
    ;;
  selftest)
    running && die "$vm is running; selftest boots its own short-lived qemu"
    prepare
    boot_with_fallback ""
    shot="$dir/shots/selftest-firmware.png"
    for _ in $(seq 1 40); do [ -S "$qmp_sock" ] && break; sleep 0.25; done
    for _ in $(seq 1 60); do
      qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$shot\",\"format\":\"png\"}}" >/dev/null 2>&1 || true
      [ "$(wc -c <"$shot" 2>/dev/null || echo 0)" -gt 20000 ] && break
      sleep 0.5
    done
    tpm_mode="$(cat "$dir/tpm-mode")"
    qmp '{"execute":"quit"}' >/dev/null 2>&1 || true
    for _ in $(seq 1 40); do running || break; sleep 0.25; done
    stop_tpm
    rm -f "$dir/qemu.pid"
    [ -s "$shot" ] || die "qemu booted but took no screendump"
    printf '{"ok":true,"tpm":"%s","firmware_shot":"%s","unattend_iso":"%s","virtio_iso":"%s"}\n' "$tpm_mode" "$shot" "$dir/unattend.iso" "$virtio_iso"
    ;;
  run)
    running && { echo "$vm already running"; exit 0; }
    [ -f "$dir/disk.qcow2" ] || die "no VM yet: $0 create /path/to/Win11_ARM64.iso"
    iso=""
    [ ! -e "$dir/windows.iso" ] || iso="$dir/windows.iso"
    boot_with_fallback "$iso"
    echo "running; VNC 127.0.0.1:590$vnc_display, ssh 127.0.0.1:$ssh_port"
    ;;
  ssh) ssh -i "$key" -p "$ssh_port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes -o ConnectTimeout=10 "$user@127.0.0.1" "$@" ;;
  shot) mkdir -p "$dir/shots"; qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$dir/shots/${1:?shot NAME}.png\",\"format\":\"png\"}}" >/dev/null && echo "$dir/shots/$1.png" ;;
  status)
    iso="null"
    [ ! -e "$dir/windows.iso" ] || iso="\"$(readlink "$dir/windows.iso" || echo "$dir/windows.iso")\""
    reach=false
    if running && ssh -i "$key" -p "$ssh_port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes -o ConnectTimeout=5 "$user@127.0.0.1" 'exit 0' >/dev/null 2>&1; then reach=true; fi
    printf '{"vm":"%s","prepared":%s,"running":%s,"ssh":%s,"windows_iso":%s,"virtio_iso":%s,"swtpm":%s,"qemu":%s,"edk2":%s}\n' "$vm" \
      "$([ -f "$dir/unattend.iso" ] && echo true || echo false)" "$(running && echo true || echo false)" "$reach" "$iso" \
      "$([ -f "$virtio_iso" ] && echo true || echo false)" "$(command -v swtpm >/dev/null && echo true || echo false)" \
      "$(command -v qemu-system-aarch64 >/dev/null && echo true || echo false)" "$(qemu_share >/dev/null && echo true || echo false)"
    ;;
  stop)
    [ ! -S "$qmp_sock" ] || qmp '{"execute":"quit"}' >/dev/null 2>&1 || true
    stop_tpm
    ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
