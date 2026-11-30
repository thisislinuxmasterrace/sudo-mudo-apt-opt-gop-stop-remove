#!/usr/bin/env bash
set -euo pipefail
cd /fixtures

cloud-localds seed.img user-data meta-data
genisoimage -quiet -R -V MUDO_FS_MATRIX -o payload.iso payload
chmod a-w payload.iso
qemu-img create -f qcow2 -F qcow2 -b /fixtures/noble-server-cloudimg-amd64.img boot.qcow2 8G
scratch=()
if [[ ! -f payload/interrupt-campaign ]]; then
    qemu-img create -f qcow2 scratch.qcow2 12G
    scratch=(
        -drive 'if=none,id=scratch,format=qcow2,file=scratch.qcow2'
        -device 'virtio-blk-pci,drive=scratch,serial=mudo-fs-matrix'
    )
fi
cp /usr/share/OVMF/OVMF_VARS_4M.fd vars.fd
chmod u+w vars.fd

timeout --kill-after=10s 20m qemu-system-x86_64 \
    -nodefaults -machine q35,accel=kvm -cpu host -smp 3 -m 3072 \
    -display none -serial stdio -no-reboot \
    -drive if=pflash,unit=0,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,unit=1,format=raw,file=vars.fd \
    -drive if=none,id=boot,format=qcow2,file=boot.qcow2 \
    -device virtio-blk-pci,drive=boot,bootindex=1 \
    "${scratch[@]}" \
    -drive if=virtio,format=raw,readonly=on,file=seed.img \
    -drive media=cdrom,format=raw,readonly=on,file=payload.iso \
    -netdev user,id=network -device virtio-net-pci,netdev=network,romfile= \
    2>&1 | tee serial.log

if ! grep -Eq 'cloud-init[^:]*: fs-matrix: pass[[:space:]]*$' serial.log; then
    echo 'fs-matrix: guest pass marker missing' >&2
    exit 1
fi
