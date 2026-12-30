# SPDX-License-Identifier: MIT
# For fcitx.yaml: a terminal, and Fcitx 5 with Anthy for Japanese, which Ctrl+Space turns on. The terminal's title says
# what was typed.
set -e
rm -rf target/fcitx
mkdir -p target/fcitx/fcitx5/conf
cat > target/fcitx/fcitx5/profile <<'P'
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=anthy

[Groups/0/Items/0]
Name=keyboard-us
Layout=

[Groups/0/Items/1]
Name=anthy
Layout=

[GroupOrder]
0=Default
P
export XDG_CONFIG_HOME=$PWD/target/fcitx XDG_DATA_HOME=$PWD/target/fcitx HOME=$PWD/target/fcitx
foot -T Terminal sh -c \
    'while read -r a; do printf "\033]2;typed %s\007" "$a"; done' > target/fcitx/foot.log 2>&1 &
exec fcitx5 --disable=all --enable=wayland,waylandim,anthy,unicode,classicui,xkb,imselector,keyboard > target/fcitx/log 2>&1
