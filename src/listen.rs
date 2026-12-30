//! 待ち受けのポート。プロセスを終えずに、別のポートへ切り替えられる (→ docs/architecture.md「ポートの切り替え」)。

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// 今の待ち受けのポート。管理画面から切り替え、ほかの端末への案内などが要求ごとに読む。
#[derive(Clone)]
pub struct ListenPort(Arc<Mutex<State>>);

struct State {
    ip: IpAddr,
    port: u16,
    /// 設定のポートを使えず、ほかの番号にずらして起動したときの、設定のポート。
    moved_from: Option<u16>,
    /// 切り替える前のポート。続いている再生やアップロード、開いているページを止めないよう、終了まで待ち受けを続ける。
    previous: Vec<u16>,
    /// 新しい待ち受けを、サーバーに渡す。`None` なら、実際には待ち受けない (→ `detached`)。
    added: Option<UnboundedSender<TcpListener>>,
}

/// 開けたが、まだ切り替えていないポート。切り替えずに捨てれば閉じる。
#[must_use]
pub struct Opened {
    port: u16,
    /// 前に使っていて、もう待ち受けているポートなら `None`。
    listener: Option<TcpListener>,
}

impl ListenPort {
    /// `addr` は実際の待ち受けのアドレス。返した受け口に届いた待ち受けも、サーバーが受け付けること。
    pub fn new(
        addr: SocketAddr,
        moved_from: Option<u16>,
    ) -> (Self, UnboundedReceiver<TcpListener>) {
        let (sender, receiver) = unbounded_channel();
        let port = Self::with(addr, moved_from, Some(sender));
        (port, receiver)
    }

    /// 実際には待ち受けないもの。`Router` だけを使うテスト用で、切り替えはいつも成功する。
    pub fn detached(addr: SocketAddr, moved_from: Option<u16>) -> Self {
        Self::with(addr, moved_from, None)
    }

    fn with(
        addr: SocketAddr,
        moved_from: Option<u16>,
        added: Option<UnboundedSender<TcpListener>>,
    ) -> Self {
        Self(Arc::new(Mutex::new(State {
            ip: addr.ip(),
            port: addr.port(),
            moved_from,
            previous: Vec::new(),
            added,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        crate::sync::locked(&self.0)
    }

    pub fn port(&self) -> u16 {
        self.state().port
    }

    pub fn moved_from(&self) -> Option<u16> {
        self.state().moved_from
    }

    /// 切り替える前のポート。次に起動すると開けなくなる。
    pub fn previous(&self) -> Vec<u16> {
        self.state().previous.clone()
    }

    /// 全インターフェースで待ち受けているか。ほかの端末に、mDNS の名前 (→ `crate::mdns`) や LAN のアドレスを
    /// 案内してよいかを決める (→ docs/architecture.md「LAN からの到達性」)。
    ///
    /// OS の mDNS はホストの全インターフェースのアドレスで応えるので、全インターフェースで待ち受けている
    /// (`bind = "0.0.0.0"`) ときだけ案内する。それ以外の bind では、名前が指すアドレスの一部でしか
    /// 待ち受けておらず、開けない URL を案内しうる。`is_unspecified()` は IPv6 の `::` でも true になるが、
    /// IPv6 の bind は対応していない (config.example.toml) ので、`0.0.0.0` と厳密に比べる。
    pub fn on_all_interfaces(&self) -> bool {
        self.state().ip == IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    }

    /// `port` を開く。`switch_to` に渡すまでは、案内するポートも応答するポートも変わらない。
    pub fn open(&self, port: u16) -> std::io::Result<Opened> {
        let state = self.state();
        let listening = port == state.port || state.previous.contains(&port);
        let listener = if listening || state.added.is_none() {
            None
        } else {
            let listener = TcpListener::bind((state.ip, port))?;
            // tokio に渡すには非ブロッキングにする。
            listener.set_nonblocking(true)?;
            Some(listener)
        };
        Ok(Opened { port, listener })
    }

    /// 開いたポートに切り替える。前のポートの待ち受けも、終了まで続ける。
    /// ずらして起動していた状態が終わったら `true`。
    pub fn switch_to(&self, opened: Opened) -> bool {
        let mut state = self.state();
        if let (Some(listener), Some(added)) = (opened.listener, &state.added) {
            // 受け取り手がいないのは、サーバーが止まる途中だけ。次の起動が、保存したポートで待ち受ける。
            let _ = added.send(listener);
        }
        if opened.port != state.port {
            let before = state.port;
            state.previous.retain(|port| *port != opened.port);
            state.previous.push(before);
            state.port = opened.port;
        }
        state.moved_from.take().is_some()
    }
}

/// フォルダーを Web サイトとして開くポート (→ `api::sites`)。使うコンテンツができてから待ち受ける。
#[derive(Clone)]
pub struct SitePort(Arc<Mutex<SiteState>>);

struct SiteState {
    listen: ListenPort,
    /// 設定のポート。
    wanted: u16,
    /// 待ち受けているポート。
    port: Option<u16>,
    public_url: Option<String>,
    secure_cookie: bool,
    added: UnboundedSender<TcpListener>,
}

/// サイト用に待ち受けているポート。0 なら待ち受けていない。アプリのウィンドウが、サイトのページを既定のブラウザーに
/// 渡さず中で開くかを決めるのに、別のスレッドから読む (→ `tray::app_window`)。
static OPEN_SITE_PORT: AtomicU16 = AtomicU16::new(0);

pub fn open_site_port() -> Option<u16> {
    Some(OPEN_SITE_PORT.load(Ordering::Relaxed)).filter(|port| *port != 0)
}

/// 設定のポートが使えないときに試す、上の番号の数。
const SITE_PORT_ATTEMPTS: u16 = 10;

impl SitePort {
    pub fn new(
        listen: ListenPort,
        config: &crate::config::Config,
    ) -> (Self, UnboundedReceiver<TcpListener>) {
        let (added, receiver) = unbounded_channel();
        let public_url = Some(config.sites.public_url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_string);
        let port = Self(Arc::new(Mutex::new(SiteState {
            listen,
            wanted: config.sites.port,
            port: None,
            public_url,
            secure_cookie: config.session.secure_cookie,
            added,
        })));
        (port, receiver)
    }

    pub fn public_url(&self) -> Option<String> {
        crate::sync::locked(&self.0).public_url.clone()
    }

    /// `public_url` が無いと開けない構成か。`Secure` の Cookie は HTTP のポートに送られず、ログインが分からないため。
    pub fn requires_public_url(&self) -> bool {
        crate::sync::locked(&self.0).secure_cookie
    }

    /// 待ち受けていなければ始め、待ち受けているポートを返す。どの番号も使えなければ `None`。
    pub fn ensure_open(&self) -> Option<u16> {
        let mut state = crate::sync::locked(&self.0);
        if state.port.is_some() {
            return state.port;
        }
        let ip = {
            let listen = state.listen.state();
            // `Router` だけを使うテストでは待ち受けない (→ `ListenPort::detached`)。
            if listen.added.is_none() {
                return Some(state.wanted);
            }
            listen.ip
        };
        let wanted = state.wanted;
        let candidates = (0..=SITE_PORT_ATTEMPTS).filter_map(|offset| wanted.checked_add(offset));
        for port in candidates {
            if crate::api::server_settings::BROWSER_BLOCKED_PORTS.contains(&port) {
                continue;
            }
            let opened = TcpListener::bind((ip, port)).and_then(|listener| {
                listener.set_nonblocking(true)?;
                Ok((listener.local_addr()?.port(), listener))
            });
            match opened {
                Ok((port, listener)) => {
                    let _ = state.added.send(listener);
                    state.port = Some(port);
                    OPEN_SITE_PORT.store(port, Ordering::Relaxed);
                    tracing::info!(port, "serving web sites");
                    return state.port;
                }
                Err(err) => tracing::warn!(port, %err, "the port for web sites is unavailable"),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::unused_loopback_addr;

    #[test]
    fn a_port_in_use_is_refused_and_leaves_the_current_port() {
        // 空いた番号を先に押さえておくと、今のポートと同じ番号にならない。
        let taken = TcpListener::bind("127.0.0.1:0").expect("ふさぐためのポートを取れるはず");
        let port = taken.local_addr().expect("アドレスを読めるはず").port();
        let current = unused_loopback_addr();
        let (listen, _added) = ListenPort::new(current, None);

        assert!(listen.open(port).is_err(), "使用中のポートは開けないはず");
        assert_eq!(listen.port(), current.port());
        assert!(listen.previous().is_empty());
    }

    #[test]
    fn switching_hands_over_the_listener_and_keeps_the_previous_port() {
        let first = unused_loopback_addr().port();
        let addr = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), first);
        let (listen, mut added) = ListenPort::new(addr, Some(8370));
        // 0 番は空いている番号を OS が選ぶ。ほかのテストとポートを取り合わない。
        let opened = listen.open(0).expect("空いているポートを開けるはず");

        assert!(listen.switch_to(opened), "ずらした状態が終わるはず");
        added.try_recv().expect("新しい待ち受けが渡るはず");
        assert_eq!(listen.moved_from(), None);
        assert_eq!(listen.previous(), [first]);

        // 前のポートは待ち受けたままなので、開き直さずに戻せる。
        let back = listen.open(first).expect("前のポートに戻せるはず");
        assert!(!listen.switch_to(back));
        assert!(added.try_recv().is_err(), "新しい待ち受けは要らないはず");
        assert_eq!(listen.port(), first);
        assert_eq!(listen.previous(), [0]);
    }

    #[test]
    fn only_a_server_on_every_interface_is_offered_to_other_devices() {
        for (addr, expected) in [
            ("0.0.0.0:8370", true),
            ("127.0.0.1:8370", false),
            ("192.168.1.2:8370", false),
        ] {
            let addr = addr.parse().expect("アドレスの書き方が正しいはず");
            let listen = ListenPort::detached(addr, None);
            assert_eq!(listen.on_all_interfaces(), expected, "{addr}");
        }
    }
}
