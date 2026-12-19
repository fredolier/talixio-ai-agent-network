#!/usr/bin/env bash
# The same rehearsal (rehearse.sh), on a disposable Debian virtual machine instead of the CI runner itself: a fresh
# Debian cloud image (nothing preinstalled: no Docker, no compiler), booted with KVM, the repository copied in, then
# rehearse.sh run inside as root. What Fred will have on a new VM of his NAS or LeaseWeb. Run on the CI runner (Ubuntu,
# with /dev/kvm). Arguments: the Debian release (13 by default). Test code: never part of an installation.
set -euo pipefail
RELEASE="${1:-13}"
case "$RELEASE" in 12) NAME=bookworm ;; 13) NAME=trixie ;; *) echo "Debian 12 or 13" >&2; exit 2 ;; esac
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
VM=/tmp/debian-vm
OUT=/tmp/rehearsal
rm -rf "$VM"; mkdir -p "$VM" "$OUT"
die() { printf '\nREHEARSAL FAILED: %s\n' "$*" >&2; exit 1; }

sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq qemu-system-x86 qemu-utils cloud-image-utils >/dev/null
[ -e /dev/kvm ] || die "no /dev/kvm on this runner"
sudo chmod 666 /dev/kvm

img="debian-$RELEASE-genericcloud-amd64.qcow2"
curl -fsSL --retry 3 -o "$VM/base.qcow2" "https://cloud.debian.org/images/cloud/$NAME/latest/$img"
qemu-img create -q -f qcow2 -F qcow2 -b "$VM/base.qcow2" "$VM/disk.qcow2" 40G

ssh-keygen -q -t ed25519 -N '' -f "$VM/key"
cat > "$VM/user-data" <<EOF
#cloud-config
users:
  - name: ci
    sudo: ALL=(ALL) NOPASSWD:ALL
    shell: /bin/bash
    ssh_authorized_keys: ["$(cat "$VM/key.pub")"]
EOF
printf 'instance-id: rehearsal\nlocal-hostname: fleet\n' > "$VM/meta-data"
cloud-localds "$VM/seed.img" "$VM/user-data" "$VM/meta-data"

cpus=$(nproc); mem_mb=$(( $(awk '/MemTotal/ { print int($2 / 1024) }' /proc/meminfo) - 3072 ))
[ "$mem_mb" -gt 8192 ] && mem_mb=8192
qemu-system-x86_64 -enable-kvm -cpu host -smp "$cpus" -m "$mem_mb" -display none -daemonize -pidfile "$VM/pid" \
    -drive file="$VM/disk.qcow2",if=virtio -drive file="$VM/seed.img",if=virtio,format=raw \
    -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2222-:22 -serial file:"$VM/console.log"
ssh_vm() { ssh -q -i "$VM/key" -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 ci@127.0.0.1 "$@"; }
for _ in $(seq 1 90); do ssh_vm true 2>/dev/null && break; sleep 4; done
ssh_vm true || { tail -n 60 "$VM/console.log"; die "the Debian VM did not answer over ssh"; }
ssh_vm 'cloud-init status --wait >/dev/null 2>&1 || true; . /etc/os-release; echo "VM: $PRETTY_NAME, $(nproc) CPU, $(free -m | awk "/Mem:/ {print \$2}") MB"'

# the repository as checked out, as Fred would clone it (rehearse.sh's own tools: git, openssl, iproute2, python3)
tar -C "$ROOT" --exclude=./target --exclude=./web/node_modules -czf "$VM/repo.tgz" .
ssh_vm 'mkdir -p repo' && ssh_vm 'tar -C repo -xzf -' < "$VM/repo.tgz"
ssh_vm 'sudo DEBIAN_FRONTEND=noninteractive apt-get update -qq && sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq git openssl iproute2 python3 >/dev/null'

status=0
ssh_vm "sudo FLEET_BRANCH='${FLEET_BRANCH:-}' bash repo/scripts/ci/rehearsal/rehearse.sh" || status=$?
ssh_vm 'sudo sh -c "cat /tmp/rehearsal/events.jsonl"' > "$OUT/events.jsonl" 2>/dev/null || true
kill "$(cat "$VM/pid")" 2>/dev/null || true
exit "$status"
