# Linux の確認 (just linux-check-vm) の Arch の VM (weblav-arch-hyprland) に、vm-checks の共通のイメージに無いものを足す。
# vm-checks の vm.sh create が、VM を作る途中に VM の中で root で流す (e2e/README.md「Linux の確認」)。
# base-devel は、配る .deb から AUR と同じ PKGBUILD でパッケージを作る makepkg に要る
pacman -S --needed --noconfirm base-devel samba gvfs-smb
# NAS の確認 (linux/nas.test.mjs) が gio でつなぐ、この VM の中の SMB の共有。パスワードを聞かせないよう guest で入れる
# (Arch の gvfs は、保存したパスワードが無くても guest でつなぐ)
cat > /etc/samba/smb.conf <<'CONF'
[global]
map to guest = Bad User
server min protocol = SMB2
[e2e]
path = /srv/e2e-smb
read only = no
guest ok = yes
force user = e2e
CONF
install -d -o e2e -g e2e /srv/e2e-smb
systemctl enable smb.service
