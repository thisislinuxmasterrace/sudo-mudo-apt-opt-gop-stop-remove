#!/usr/bin/env bash
# the files of the demo, sourced by demo.tape before it records: /home/ann/proj with a .env that
# git tracks and a fetched remote has, and an editor backup next to it. made-up data only.
# `sudo mudo` runs the binary built in this checkout.

demo_root=/home/ann
demo_binary=$PWD/target/release/mudo

sudo() {
    if [ "$1" = mudo ]; then
        shift
        command sudo -n "$demo_binary" "$@"
    else
        command sudo "$@"
    fi
}

command sudo -n mkdir -p "$demo_root"
command sudo -n chown "$(id -u):$(id -g)" "$demo_root"
cd "$demo_root" || return
rm -rf proj remote.git
git init -q --bare remote.git
git init -q proj
cd proj || return
printf 'API_KEY=not-a-real-key\n' >.env
git add .env
git -c user.name=ann -c user.email=ann@example.com commit -q -m 'add settings'
git remote add origin ../remote.git
git push -q origin HEAD
git fetch -q origin
printf 'API_KEY=an-older-fake-key\n' >.env~
cd "$demo_root" || return
PS1='$ '
