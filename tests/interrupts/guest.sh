#!/usr/bin/env bash
# interrupt only the process launched against each disposable filesystem.
set -euo pipefail
export LC_ALL=C

[[ $# == 2 ]]
binary=$(realpath -e -- "$1")
payload=$(realpath -e -- "$2")
unit=$payload/interrupt-unit

[[ $EUID == 0 && $(systemd-detect-virt) =~ ^(kvm|qemu)$ ]]
[[ $(findmnt -rn -o LABEL,FSTYPE --mountpoint "$payload") == 'MUDO_FS_MATRIX iso9660' ]]
payload_options=$(findmnt -n -o OPTIONS --mountpoint "$payload")
[[ ,$payload_options, == *,ro,* ]]
[[ $binary == "$payload/mudo" && -x $binary && -x $unit ]]
read -r iterations seed <"$payload/interrupt-campaign"
[[ $iterations =~ ^[1-9][0-9]{0,3}$ && $seed =~ ^[0-9]{1,10}$ ]]

# shellcheck source=tests/fs-matrix/formats.sh
source "$payload/formats.sh"
scratch=$(mktemp -d /mnt/interrupt-scratch.XXXXXXXXXX)
# shellcheck disable=SC2329 # invoked by the exit trap.
cleanup() {
    local status=$?
    matrix_cleanup || exit 1
    rm -r -- "${scratch:?}" || exit 1
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

printf 'interrupts: kernel %s seed %s\n' "$(uname -r)" "$seed"

failed=0
for row in ext4-ordered vfat; do
    matrix_open "$row" "$scratch/$row" 96M
    [[ $(findmnt -rn -o SOURCE,FSTYPE --mountpoint "$matrix_mount") == "$matrix_loop $matrix_fstype" ]]
    printf 'interrupts: filesystem %s %s\n' "$row" "$matrix_version"
    for stage in hide hidden-name open before-verify written put-back; do
        for signal in int term hup; do
            if result=$(TMPDIR=$matrix_mount MUDO_INTERRUPT_STAGE=$stage MUDO_INTERRUPT_SIGNAL=$signal \
                "$unit" --ignored --exact erase::interrupt_seam_tests::interrupt_at_stage --nocapture 2>&1) &&
                [[ $result == *'test result: ok. 1 passed; 0 failed;'* ]]; then
                printf 'interrupts: seam %s %s %s passed\n' "$row" "$stage" "$signal"
            else
                printf 'interrupts: seam %s %s %s failed\n%s\n' "$row" "$stage" "$signal" "$result" >&2
                failed=1
            fi
        done
    done
    for test in interrupt_during_tree_inventory interrupt_after_tree_inventory \
        interrupt_during_a_later_tree_inventory; do
        if result=$(TMPDIR=$matrix_mount "$unit" --ignored --exact \
            "erase::interrupt_seam_tests::$test" --nocapture 2>&1) &&
            [[ $result == *'test result: ok. 1 passed; 0 failed;'* ]]; then
            printf 'interrupts: inventory %s %s passed\n' "$row" "$test"
        else
            printf 'interrupts: inventory %s %s failed\n%s\n' "$row" "$test" "$result" >&2
            failed=1
        fi
    done
    if ! python3 "$payload/linux.py" "$binary" "$matrix_mount" "$matrix_fstype" "$iterations" "$seed"; then
        failed=1
    fi
    matrix_cleanup
    rm -r -- "${scratch:?}/$row"
done
exit "$failed"
