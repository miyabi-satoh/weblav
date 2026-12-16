# Linux の確認 (just linux-check-vm) の Ubuntu の VM (weblav-ubuntu-2404・weblav-ubuntu-2604) に、vm-checks の共通のイメージに無い
# ものを足す。vm-checks の vm.sh create が、VM を作る途中に VM の中で root で流す (e2e/README.md「Linux の確認」)
export DEBIAN_FRONTEND=noninteractive
apt-get -o Acquire::Retries=5 -y install samba gvfs-backends
# NAS の確認 (linux/nas.test.mjs) が gio でつなぐ、この VM の中の SMB の共有。パスワードを聞かせないよう guest で入れる。
# パッケージの既定の設定を置き換えるので、入れた後に書く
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
# NAS の確認で、取り外した共有を WebLAV がパスワードを聞かずにつなぎ直すのは、利用者が保存したパスワードがあるとき。
# 合言葉の無い (平文の) 鍵束に、共有のパスワードを保存しておく。合言葉があると、自動ログインでは鍵束が開かない。
# Ubuntu の gvfs は、保存したものが無いと guest の共有でもパスワードを聞いて止まる
keyrings=/home/e2e/.local/share/keyrings
install -d -m 700 -o e2e -g e2e /home/e2e/.local /home/e2e/.local/share "$keyrings"
echo Default_keyring > "$keyrings/default"
cat > "$keyrings/Default_keyring.keyring" <<'KEYRING'
[keyring]
display-name=Default keyring
ctime=0
mtime=0
lock-on-idle=false
lock-after=false

[1]
item-type=1
display-name=WebLAV e2e SMB
secret=e2e
mtime=0
ctime=0

[1:attribute0]
name=domain
type=string
value=WORKGROUP

[1:attribute1]
name=protocol
type=string
value=smb

[1:attribute2]
name=server
type=string
value=localhost

[1:attribute3]
name=user
type=string
value=e2e

[1:attribute4]
name=xdg:schema
type=string
value=org.gnome.keyring.NetworkPassword
KEYRING
chmod 600 "$keyrings/Default_keyring.keyring"
chown -R e2e:e2e /home/e2e/.local
