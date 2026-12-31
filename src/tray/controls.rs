//! トレイのメニューと、このコンピューターの設定 (メニューの表示言語・ログイン時に起動)。
//! トレイのメニューとサイト設定のどちらから変えても、ここで1つの状態にする
//! (→ docs/distribution.md「システムトレイ (`weblav`)」)。

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use tao::event_loop::EventLoopProxy;
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use weblav::computer::{ComputerSettings, ComputerSettingsChange, SettingsReply};
use weblav::config::{self, TrayLanguage};
use weblav::server::Running;

#[cfg(target_os = "macos")]
use super::app_window::{AppMenu, BrowserAction};
use super::embedded::UserEvent;
use super::{ENGLISH_LABEL, JAPANESE_LABEL, TrayLocale, login_item, resolve_locale};

/// メニューの項目が押されて、イベントループが続けてすること。
pub enum Pressed {
    Open,
    Manual,
    Restart,
    Quit,
    /// 設定が変わった。開いているウィンドウに知らせる。
    SettingsChanged,
    /// ほかにすることが無い。
    Done,
    #[cfg(target_os = "macos")]
    Action(BrowserAction),
}

pub struct Controls {
    language: TrayLanguage,
    // macOS でアクセシビリティから押されたときの読み直し (`reread_before_press`) からも、今の言語を引く。
    locale: Rc<Cell<TrayLocale>>,
    items: LabeledItems,
    ja_item: CheckMenuItem,
    en_item: CheckMenuItem,
    port_moved: Option<PortMoved>,
    login: Option<LoginItem>,
    saver: Option<LanguageSaver>,
    proxy: EventLoopProxy<UserEvent>,
    /// 出した後に項目を差し替える・外すために持っておく (`replace_submenu`・`port_settled`)。
    menu: Option<Menu>,
    /// ウィンドウが前にあるときのアプリのメニュー。
    #[cfg(target_os = "macos")]
    app_menu: Option<AppMenu>,
}

/// 設定のポートが使えず、ほかの番号で動いているときだけ、メニューの先頭に出したままにする項目。
/// ほかの端末のブックマークが開けない理由に、気づけるように。
struct PortMoved {
    item: MenuItem,
    separator: PredefinedMenuItem,
    configured: u16,
    actual: u16,
}

impl PortMoved {
    fn new(locale: TrayLocale, configured: u16, actual: u16) -> Self {
        Self {
            item: MenuItem::new(locale.port_moved_label(configured, actual), false, None),
            separator: PredefinedMenuItem::separator(),
            configured,
            actual,
        }
    }
}

/// 「ログイン時に起動」。対応していない OS・版では出さない。
/// OS への問い合わせは応答を待つことがあるので、イベントループ (メインスレッド) を止めないよう
/// 別スレッドで行い、結果を `UserEvent::LoginState` で受け取る。古い状態で上書きしないよう、一度に1つだけ行う。
struct LoginItem {
    item: CheckMenuItem,
    state: login_item::State,
    busy: bool,
    /// 今の問い合わせの結果を待っている、サイト設定の画面。
    asking: Option<SettingsReply>,
    /// 今の問い合わせの後に行う、サイト設定の画面からの頼み。
    waiting: VecDeque<(Option<bool>, SettingsReply)>,
}

impl Controls {
    pub fn new(server: &Running, proxy: EventLoopProxy<UserEvent>) -> Self {
        let language = server.tray_language;
        let locale = resolve_locale(language);
        let (configured, actual) = (server.configured.port(), server.addr.port());
        let items = LabeledItems {
            open: MenuItem::new("", true, None),
            manual: MenuItem::new("", true, None),
            restart: MenuItem::new("", true, None),
            quit: MenuItem::new("", true, None),
            language: Submenu::new("", true),
            system_language: CheckMenuItem::new("", true, false, None),
        };
        items.show(locale);
        let ja_item = CheckMenuItem::new(JAPANESE_LABEL, true, false, None);
        let en_item = CheckMenuItem::new(ENGLISH_LABEL, true, false, None);
        items
            .language
            .append_items(&[&items.system_language, &ja_item, &en_item])
            .expect("failed to append tray menu item");
        let port_moved = (configured != actual).then(|| PortMoved::new(locale, configured, actual));
        let login = login_item::supported().then(|| {
            let state = login_item::State::Off;
            LoginItem {
                item: CheckMenuItem::new(locale.login_item_label(state), false, false, None),
                state,
                busy: false,
                asking: None,
                waiting: VecDeque::new(),
            }
        });
        let mut controls = Self {
            language,
            locale: Rc::new(Cell::new(locale)),
            items,
            ja_item,
            en_item,
            port_moved,
            login,
            saver: Some(LanguageSaver::spawn(server.config_path.clone())),
            proxy,
            menu: None,
            #[cfg(target_os = "macos")]
            app_menu: None,
        };
        controls.show_language();
        controls.reread_login_item();
        controls
    }

    /// 今のメニューの表示言語。
    pub fn locale(&self) -> TrayLocale {
        self.locale.get()
    }

    /// トレイのメニューを組み立てる。macOS では、アプリのメニューも出す。イベントループが始まってから呼ぶこと。
    pub fn build_menu(&mut self) -> Menu {
        let root = Menu::new();
        let append = |item: &dyn IsMenuItem| {
            root.append(item).expect("failed to append tray menu item");
        };
        if let Some(moved) = &self.port_moved {
            append(&moved.item);
            append(&moved.separator);
        }
        append(&self.items.open);
        append(&self.items.manual);
        append(&PredefinedMenuItem::separator());
        append(&self.items.language);
        if let Some(login) = &self.login {
            append(&login.item);
        }
        append(&PredefinedMenuItem::separator());
        append(&self.items.restart);
        append(&self.items.quit);
        #[cfg(target_os = "macos")]
        {
            self.app_menu = Some(super::app_window::install_menu(self.locale()));
        }
        self.menu = Some(root.clone());
        root
    }

    /// メニューの項目が押された。
    pub fn press(&mut self, id: &MenuId) -> Pressed {
        if id == self.items.quit.id() {
            return Pressed::Quit;
        }
        if id == self.items.restart.id() {
            return Pressed::Restart;
        }
        if id == self.items.open.id() {
            return Pressed::Open;
        }
        if id == self.items.manual.id() {
            return Pressed::Manual;
        }
        let chosen = self
            .language_choices()
            .into_iter()
            .find_map(|(item, value)| (id == item.id()).then_some(value));
        if let Some(chosen) = chosen {
            let changed = self.choose_language(chosen);
            // muda は押された時点でチェックを反転させているので、選んだものだけに付け直す。
            self.show_language();
            return if changed {
                Pressed::SettingsChanged
            } else {
                Pressed::Done
            };
        }
        let locale = self.locale();
        if let Some(login) = self.login.as_mut().filter(|login| id == login.item.id()) {
            // muda は押された時点でチェックを反転させている。読み直しの途中なら、押す前に戻す。
            if login.busy {
                show_login_state(&login.item, login.state, locale);
            } else {
                let on = login.item.is_checked();
                login.start(Some(on), &self.proxy);
            }
            return Pressed::Done;
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.app_menu {
            if menu.is_quit(id) {
                return Pressed::Quit;
            }
            if menu.is_manual(id) {
                return Pressed::Manual;
            }
            if let Some(action) = menu.action(id) {
                return Pressed::Action(action);
            }
        }
        Pressed::Done
    }

    /// サイト設定の画面からの頼み。変えてから、変えた後の状態を `reply` に返す。
    /// 開いているウィンドウに知らせる変更があれば `true`。
    pub fn change(&mut self, change: ComputerSettingsChange, reply: SettingsReply) -> bool {
        let mut changed = false;
        if let Some(language) = change.menu_language {
            changed |= self.choose_language(language);
            self.show_language();
        }
        match &mut self.login {
            // OS の設定で変えられていることがあるので、読むだけのときも OS に聞いてから返す。
            Some(login) => {
                login.waiting.push_back((change.login_item, reply));
                login.start_next(&self.proxy);
            }
            None => {
                let _ = reply.send(self.settings());
            }
        }
        changed
    }

    /// バックアップから戻したポートが使えず、`actual` で動き続けている。知らせの項目を先頭に出す。
    pub fn port_moved(&mut self, configured: u16, actual: u16) {
        // 前の知らせがあれば、番号を変えて出し直す。
        self.port_settled();
        let moved = PortMoved::new(self.locale(), configured, actual);
        if let Some(menu) = &self.menu
            && let Err(error) = menu.insert_items(&[&moved.item, &moved.separator], 0)
        {
            tracing::warn!(%error, "failed to add the port notice to the tray menu");
        }
        self.port_moved = Some(moved);
    }

    /// 管理画面でポートを切り替えて、ずらして動いている状態が終わった。知らせの項目を外す。
    pub fn port_settled(&mut self) {
        let (Some(moved), Some(menu)) = (self.port_moved.take(), &self.menu) else {
            return;
        };
        for item in [&moved.item as &dyn IsMenuItem, &moved.separator] {
            if let Err(error) = menu.remove(item) {
                tracing::warn!(%error, "failed to remove the port notice from the tray menu");
            }
        }
    }

    /// OS の設定で変えられていることがあるので、メニューを開く前などに読み直す。
    pub fn reread_login_item(&mut self) {
        if let Some(login) = self.login.as_mut().filter(|login| !login.busy) {
            login.start(None, &self.proxy);
        }
    }

    /// 「ログイン時に起動」を読めた (読めなければ `None`)。前と変わっていれば `true`。
    pub fn login_item_read(&mut self, read: Option<login_item::State>) -> bool {
        let locale = self.locale();
        let Some(login) = &mut self.login else {
            return false;
        };
        let changed = read.is_some_and(|read| read != login.state);
        login.state = read.unwrap_or(login.state);
        login.busy = false;
        show_login_state(&login.item, login.state, locale);
        let asking = login.asking.take();
        login.start_next(&self.proxy);
        if let Some(reply) = asking {
            let _ = reply.send(self.settings());
        }
        changed
    }

    /// アクセシビリティから押されたときに、メニューを開く前に「ログイン時に起動」を読む (→ `reread_before_press`)。
    #[cfg(target_os = "macos")]
    pub fn before_press(&self) -> Box<dyn Fn()> {
        let item = self.login.as_ref().map(|login| login.item.clone());
        reread_before_press(item, self.locale.clone(), self.proxy.clone())
    }

    /// `reread_before_press` の読み取りが、メニューを開いた後に届いた。`shown` は、メニューを開いたときに出していたチェック。
    /// 前と変わっていれば `true`。
    /// 問い合わせの途中か、チェックが `shown` から変わっていれば使わない。利用者が押して変えたチェックを、
    /// 押されたことを受ける (`press`) 前に上書きすると、押した向きと逆に切り替えるため。どちらも、この後に読み直した状態で揃う。
    #[cfg(target_os = "macos")]
    pub fn late_login_item_read(&mut self, read: login_item::State, shown: bool) -> bool {
        let usable = self
            .login
            .as_ref()
            .is_some_and(|login| !login.busy && login.item.is_checked() == shown);
        usable && self.login_item_read(Some(read))
    }

    /// 終わる前に、選んだ表示言語を書き終える。選んだ直後に終わっても残すため。
    /// 答えを待っている画面も待たせない。サーバーは、答え終えるまで止まらないため。
    pub fn finish(&mut self) {
        if let Some(login) = &mut self.login {
            login.asking = None;
            login.waiting.clear();
        }
        if let Some(saver) = self.saver.take() {
            saver.finish();
        }
    }

    fn settings(&self) -> ComputerSettings {
        ComputerSettings {
            os: std::env::consts::OS,
            login_item: self.login.as_ref().map(|login| login.state),
            menu_language: self.language,
        }
    }

    /// メニューの表示言語を選ぶ。変わったら `true`。
    fn choose_language(&mut self, chosen: TrayLanguage) -> bool {
        if chosen == self.language {
            return false;
        }
        self.language = chosen;
        let locale = resolve_locale(chosen);
        self.locale.set(locale);
        self.items.show(locale);
        #[cfg(target_os = "macos")]
        {
            self.app_menu = Some(super::app_window::install_menu(locale));
        }
        #[cfg(target_os = "linux")]
        if let Some(menu) = &self.menu
            && let Some(replaced) = replace_submenu(
                menu,
                &self.items.language,
                locale.language_label(),
                &[&self.items.system_language, &self.ja_item, &self.en_item],
            )
        {
            self.items.language = replaced;
        }
        if let Some(moved) = &self.port_moved {
            moved
                .item
                .set_text(locale.port_moved_label(moved.configured, moved.actual));
        }
        if let Some(saver) = &self.saver {
            saver.save(chosen);
        }
        // 「ログイン時に起動」は、持っている状態ですぐ今の言語にし、古いことがあるので読み直して合わせる。
        // 読み直しや切り替えの途中なら、その結果が今の言語で出す。
        if let Some(login) = &self.login {
            login.item.set_text(locale.login_item_label(login.state));
        }
        self.reread_login_item();
        true
    }

    /// 表示言語のメニューの項目と、それぞれで選ぶ言語。
    fn language_choices(&self) -> [(&CheckMenuItem, TrayLanguage); 3] {
        [
            (&self.items.system_language, TrayLanguage::System),
            (&self.ja_item, TrayLanguage::Ja),
            (&self.en_item, TrayLanguage::En),
        ]
    }

    /// 選んでいる表示言語にだけチェックを付ける。
    fn show_language(&self) {
        for (item, value) in self.language_choices() {
            item.set_checked(value == self.language);
        }
    }
}

impl LoginItem {
    /// `change` があれば OS に反映し、状態を読み直す。失敗したときや許可が要るときも、読み直した実際の状態にチェックを合わせる。
    fn start(&mut self, change: Option<bool>, proxy: &EventLoopProxy<UserEvent>) {
        self.busy = true;
        if change.is_some() {
            self.item.set_enabled(false);
        }
        let change = if change.is_some() && self.state == login_item::State::NeedsApproval {
            login_item::open_settings();
            None
        } else {
            change
        };
        spawn_login_task(proxy.clone(), change);
    }

    /// 待っている頼みがあり、問い合わせの途中でなければ、次を始める。
    fn start_next(&mut self, proxy: &EventLoopProxy<UserEvent>) {
        if self.busy {
            return;
        }
        if let Some((change, reply)) = self.waiting.pop_front() {
            self.asking = Some(reply);
            self.start(change, proxy);
        }
    }
}

/// 表示言語で文言が変わる項目。選び直したときに、まとめて書き換える。
struct LabeledItems {
    open: MenuItem,
    manual: MenuItem,
    restart: MenuItem,
    quit: MenuItem,
    language: Submenu,
    system_language: CheckMenuItem,
}

impl LabeledItems {
    fn show(&self, locale: TrayLocale) {
        self.open.set_text(locale.open_label());
        self.manual.set_text(locale.manual_label());
        self.restart.set_text(locale.restart_label());
        self.quit.set_text(locale.quit_label());
        self.language.set_text(locale.language_label());
        self.system_language
            .set_text(locale.system_language_label());
    }
}

/// `old` のサブメニューを、文言を `text` にした同じ中身のものに差し替える。差し替えられなければ None (古いまま残る)。
///
/// FIX: muda の GTK 版は、サブメニューの文言を `set_text` で書き換えない (muda 0.22.2)。サブメニューの項目は、
/// アイコンを並べる箱の中にラベルを持ち、`set_text` は項目自身のラベルしか書き換えないため。
/// 作ってから付けると、その時の文言で出る。
#[cfg(target_os = "linux")]
fn replace_submenu(
    menu: &Menu,
    old: &Submenu,
    text: &str,
    children: &[&dyn IsMenuItem],
) -> Option<Submenu> {
    let position = menu.items().iter().position(|item| item.id() == old.id())?;
    let new = Submenu::with_items(text, true, children).ok()?;
    // 先に新しいものを入れてから古いものを外す。途中で失敗しても、言語の項目がメニューから消えないように。
    menu.insert(&new, position).ok()?;
    if menu.remove(old).is_err() {
        let _ = menu.remove(&new);
        return None;
    }
    Some(new)
}

/// 選んだ表示言語を `config.toml` に書くスレッド。ファイルの読み書きでイベントループ (メインスレッド) を
/// 止めないよう、別スレッドで書く。書けなくても、今動いている間のメニューは選んだ言語のままにする。
/// 1つのスレッドが届いた順に書き、溜まっていれば最後のものだけを書くので、ファイルは最後に選んだものになる。
struct LanguageSaver {
    sender: mpsc::Sender<TrayLanguage>,
    handle: std::thread::JoinHandle<()>,
}

impl LanguageSaver {
    fn spawn(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<TrayLanguage>();
        let handle = std::thread::spawn(move || {
            while let Ok(mut language) = receiver.recv() {
                while let Ok(next) = receiver.try_recv() {
                    language = next;
                }
                if let Err(err) = config::write_tray_language(&path, language) {
                    tracing::warn!(error = %err, "failed to save the tray language");
                }
            }
        });
        Self { sender, handle }
    }

    fn save(&self, language: TrayLanguage) {
        let _ = self.sender.send(language);
    }

    /// 頼んだ分を書き終えるまで待つ。
    fn finish(self) {
        drop(self.sender);
        let _ = self.handle.join();
    }
}

/// 別スレッドで、`change` があれば OS に反映してから状態を読み直し、結果をイベントループへ送る。
fn spawn_login_task(proxy: EventLoopProxy<UserEvent>, change: Option<bool>) {
    std::thread::spawn(move || {
        if let Some(on) = change
            && let Err(err) = login_item::set(on)
        {
            tracing::warn!(error = %err, "failed to change the login item");
        }
        let _ = proxy.send_event(UserEvent::LoginState(read_login_state()));
    });
}

/// アクセシビリティから押されたときに、読み終わるのを待ってメインスレッドを止めておく上限。
/// ふつうは 0.3 秒ほどで読み終わるが、混んだ Mac では 1.4 秒かかることがある。古い状態を見せると、押したときに
/// 思ったのと逆に切り替わるので、遅いときは開くのを待たせる。
#[cfg(target_os = "macos")]
const PRESS_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// アクセシビリティから押されたときに、メニューを開く前に「ログイン時に起動」を OS から読んで見せる。
/// 押す操作はポインタを通らず、載せたときの読み直しが起きないため。
/// メニューを開いている間はイベントループが止まるので、`PRESS_READ_WAIT` まではここで待って項目に入れる。
/// 間に合わなければ前の状態のまま開き、遅れた結果は `UserEvent::LateLoginState` で送って、メニューを閉じた後に
/// 項目へ入れる (→ `late_login_item_read`)。次に開いたときに、古い状態を出さないため。
/// 切り替えの途中 (押せない間) は、途中の状態を見せないよう読まない。
/// 間に合ったときに変えるのは項目の見た目だけで、`LoginItem` の `state` は次の読み直しで揃う。
#[cfg(target_os = "macos")]
fn reread_before_press(
    item: Option<CheckMenuItem>,
    locale: Rc<Cell<TrayLocale>>,
    proxy: EventLoopProxy<UserEvent>,
) -> Box<dyn Fn()> {
    Box::new(move || {
        let Some(item) = item.as_ref().filter(|item| item.is_enabled()) else {
            tracing::info!("opened the menu without reading the login item");
            return;
        };
        let shown = item.is_checked();
        let proxy = proxy.clone();
        let (sender, receiver) = mpsc::channel();
        let started = std::time::Instant::now();
        std::thread::spawn(move || {
            let state = read_login_state();
            // 待つ側がもう諦めていた。かかった時間と読めた状態は、待ちの長さを見直す材料になる。
            if sender.send(state).is_err() {
                tracing::warn!(
                    elapsed_ms = started.elapsed().as_millis(),
                    ?state,
                    "finished reading the login item after the menu opened"
                );
                if let Some(state) = state {
                    let _ = proxy.send_event(UserEvent::LateLoginState { state, shown });
                }
            }
        });
        match receiver.recv_timeout(PRESS_READ_WAIT) {
            Ok(Some(state)) => {
                tracing::info!(
                    ?state,
                    elapsed_ms = started.elapsed().as_millis(),
                    "read the login item before opening the menu"
                );
                show_login_state(item, state, locale.get());
            }
            // 読めなかった理由は `read_login_state` がログに出す。
            Ok(None) => {}
            Err(error) => tracing::warn!(
                %error,
                wait_ms = PRESS_READ_WAIT.as_millis(),
                "opened the menu with the previous login item state"
            ),
        }
    })
}

/// OS から「ログイン時に起動」を読む。読めなければ `None`。
fn read_login_state() -> Option<login_item::State> {
    login_item::state()
        .inspect_err(|err| tracing::warn!(error = %err, "failed to read the login item"))
        .ok()
}

/// 状態を、メニューの項目に反映する。
fn show_login_state(item: &CheckMenuItem, state: login_item::State, locale: TrayLocale) {
    item.set_text(locale.login_item_label(state));
    item.set_enabled(state.changeable());
    item.set_checked(state.checked());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 続けて選んでも最後に選んだものが残り、`finish` は書き終えるまで待つ。
    #[test]
    fn language_saver_writes_the_last_choice_before_finishing() {
        let dir = crate::test_support::TempDir::new("language-saver");
        let path = dir.join("config.toml");

        let saver = LanguageSaver::spawn(path.clone());
        saver.save(TrayLanguage::En);
        saver.save(TrayLanguage::System);
        saver.save(TrayLanguage::Ja);
        saver.finish();

        let text = std::fs::read_to_string(&path).expect("書かれているはず");
        let config: config::Config = toml::from_str(&text).expect("設定を読めるはず");
        assert_eq!(config.tray.language, TrayLanguage::Ja);
    }
}
