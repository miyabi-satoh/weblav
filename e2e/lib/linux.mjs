// Linux の自動の確認 (`just linux-check-vm`) の土台。OS とつながる所 (トレイ・ログイン時に起動・フォルダー選択の窓・
// ごみ箱・NAS の共有) を、配る .deb で入れた /usr/bin/weblav を VM の中で動かして読む (→ e2e/README.md「Linux の確認」)。
//
// トレイは D-Bus (StatusNotifierItem と dbusmenu)、キーは ydotool (uinput の本物の入力)、ごみ箱と SMB の共有は gio で扱う。
// 窓とフォーカスはデスクトップで違うので、Hyprland は hyprctl (linux-hyprland.mjs)、GNOME は AT-SPI (linux-gnome.mjs) で読む。
//
// 確かめ用の WebLAV は、データの置き場 (`WEBLAV_HOME`) とポートを分けて動かす。
import { execFile, spawn } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

import {
	readLogs,
	writeTestConfig,
	readAddrFile,
	waitAddr,
	waitApi,
	weblavPids,
	killAndWait,
	stoppableWeblav,
	fileExists,
	sleep,
	waitFor,
	withTimeout,
	evidenceWriter
} from './common.mjs';
import * as gnome from './linux-gnome.mjs';
import * as hyprland from './linux-hyprland.mjs';

export {
	assertMissing,
	entryNames,
	occupyPort,
	sleep,
	waitExit,
	waitFor,
	weblavPids,
	fileExists
} from './common.mjs';

const execFileAsync = promisify(execFile);

/** 配る .deb が入れる実行ファイル。ほかのものは環境変数 `WEBLAV_APP` で指す */
export const APP = process.env.WEBLAV_APP ?? '/usr/bin/weblav';
export const HOME = path.join(os.homedir(), 'weblav-e2e');
// 常用のもの (既定 8370) とぶつからない番号
export const PORT = 18370;

const CONFIG_HOME = process.env.XDG_CONFIG_HOME ?? path.join(os.homedir(), '.config');
const DATA_HOME = process.env.XDG_DATA_HOME ?? path.join(os.homedir(), '.local', 'share');
/** ログイン時に起動の .desktop (src/tray/login_item.rs)。データの置き場では分かれない */
export const AUTOSTART_FILE = path.join(CONFIG_HOME, 'autostart', 'weblav.desktop');

const YDOTOOL_SOCKET =
	process.env.YDOTOOL_SOCKET ?? `/run/user/${process.getuid()}/.ydotool_socket`;

/** Linux の入力のキーコード (linux/input-event-codes.h) */
export const KEY = {
	esc: 1,
	w: 17,
	r: 19,
	enter: 28,
	ctrl: 29,
	a: 30,
	f: 33,
	l: 38,
	alt: 56,
	home: 102,
	delete: 111
};

// 2つ目の起動が開くブラウザーの代わり。開いた URL をファイルに書くだけにする。本物のブラウザーを開くと、
// VM の中に窓が残り、続くテストの前面を乱すため。xdg-open (と GNOME の gio open) は mimeapps.list の既定を使う
const BROWSER_ID = 'weblav-e2e-browser.desktop';
const BROWSER_LOG = path.join(os.tmpdir(), 'weblav-e2e-browser.log');

// ── 環境 ──

/** 回しているデスクトップの扱い (linux-hyprland.mjs・linux-gnome.mjs)。ensureSessionEnv で決まる */
let desktop;

// ログインした画面のセッションが systemd に渡している環境変数のうち、WebLAV のトレイと窓が要るもの
const SESSION_ENV = [
	'WAYLAND_DISPLAY',
	'DISPLAY',
	'XAUTHORITY',
	'XDG_CURRENT_DESKTOP',
	'XDG_SESSION_TYPE',
	'DBUS_SESSION_BUS_ADDRESS'
];

/**
 * 回しているデスクトップを見分け、その扱いを選ぶ。ssh から回すと Wayland などの環境変数が無いので、
 * ログインした画面のものを足す。どちらでもなければ投げる
 */
async function ensureSessionEnv() {
	if (desktop) return desktop;
	const runtime = process.env.XDG_RUNTIME_DIR ?? `/run/user/${process.getuid()}`;
	process.env.XDG_RUNTIME_DIR = runtime;
	const { stdout } = await execFileAsync('systemctl', ['--user', 'show-environment']).catch(() => ({
		stdout: ''
	}));
	for (const line of stdout.split('\n')) {
		const eq = line.indexOf('=');
		const name = line.slice(0, eq);
		if (eq > 0 && SESSION_ENV.includes(name) && !process.env[name]) {
			process.env[name] = line.slice(eq + 1);
		}
	}
	for (const candidate of [hyprland, gnome]) {
		if (await candidate.detect(runtime)) {
			desktop = candidate;
			break;
		}
	}
	if (!desktop) throw new Error('Hyprland か GNOME の上で回してください (どちらも動いていません)');
	process.env.YDOTOOL_SOCKET = YDOTOOL_SOCKET;
	return desktop;
}

/** 回しているデスクトップの名前 (`hyprland`・`gnome`) */
function desktopName() {
	return desktop?.name;
}

/** 回す前に、要る道具と状態を確かめ、ブラウザーの代わりを既定にする。足りなければ、直し方を書いて投げる */
export async function assertEnvironment() {
	await ensureSessionEnv();
	const missing = [];
	for (const [command, how] of [
		['ydotool', 'ydotool を入れる'],
		['busctl', 'systemd に含まれる'],
		['gio', 'glib に含まれる'],
		['xdg-mime', 'xdg-utils を入れる'],
		...desktop.tools
	]) {
		if (!(await which(command))) missing.push(`${command} (${how})`);
	}
	if (!(await fileExists(APP))) missing.push(`${APP} (配る .deb を入れる)`);
	if (missing.length > 0) throw new Error(`道具が足りません: ${missing.join('、')}`);
	if (!(await fileExists(YDOTOOL_SOCKET))) {
		throw new Error(`ydotoold が動いていません (${YDOTOOL_SOCKET} がありません)`);
	}
	await desktop.preflight();
	await installBrowserStandIn();
}

async function installBrowserStandIn() {
	const dir = path.join(DATA_HOME, 'applications');
	await fs.mkdir(dir, { recursive: true });
	// .desktop の Exec の引用の決まりを避けるため、書く処理は別のスクリプトに置く
	const script = path.join(dir, 'weblav-e2e-browser.sh');
	await fs.writeFile(script, `#!/bin/sh\nprintf '%s\\n' "$1" >> '${BROWSER_LOG}'\n`, {
		mode: 0o755
	});
	await fs.writeFile(
		path.join(dir, BROWSER_ID),
		`[Desktop Entry]\nType=Application\nName=WebLAV e2e browser\nExec=${script} %u\nMimeType=x-scheme-handler/http;x-scheme-handler/https;\nNoDisplay=true\n`
	);
	await execFileAsync('xdg-mime', ['default', BROWSER_ID, 'x-scheme-handler/http']);
	await execFileAsync('xdg-mime', ['default', BROWSER_ID, 'x-scheme-handler/https']);
}

/** ブラウザーの代わりが受けた URL */
export function openedUrls() {
	return fs
		.readFile(BROWSER_LOG, 'utf8')
		.then((text) => text.split('\n').filter(Boolean))
		.catch(() => []);
}

/** PATH から実行ファイルを探す (`which` が入っていない環境があるので自分で探す)。無ければ null */
async function which(command) {
	for (const dir of (process.env.PATH ?? '').split(path.delimiter)) {
		const file = path.join(dir, command);
		if (
			await fs.access(file, fs.constants.X_OK).then(
				() => true,
				() => false
			)
		)
			return file;
	}
	return null;
}

// ── 窓とフォーカス (デスクトップごと) ──

/** フォーカスのある窓 (`{ app, title }`)。無ければ null */
export async function activeWindow() {
	return (await ensureSessionEnv()).activeWindow();
}

/** WebLAV のウィンドウ (`{ app, title }`) */
export async function appWindows() {
	const windows = await (await ensureSessionEnv()).windows();
	return windows.filter((w) => w.app === 'weblav' && w.showing !== false);
}

/**
 * フォルダー選択の窓が手前に出る前に前面にあった窓として、ほかのアプリの窓を1つ開いて前面にする。
 * 返すものの `app` は activeWindow の `app` と比べる名前、`close` で閉じる
 */
export async function launchOtherWindow() {
	return (await ensureSessionEnv()).launchOtherWindow();
}

// ── ydotool ──

function ydotool(args) {
	return execFileAsync('ydotool', args, {
		env: { ...process.env, YDOTOOL_SOCKET }
	});
}

/** キーを押して離す。`codes` は同時に押す組み合わせ (押した逆の順に離す) */
export async function pressKeys(...codes) {
	const down = codes.map((code) => `${code}:1`);
	const up = [...codes].reverse().map((code) => `${code}:0`);
	await ydotool(['key', '--key-delay', '30', ...down, ...up]);
}

/** ASCII の文字を打つ */
export async function typeText(text) {
	await ydotool(['type', '--key-delay', '20', text]);
}

// ── トレイ (StatusNotifierItem と dbusmenu) ──

async function busctl(args) {
	// `--` の後は引数として読ませる (GetLayout の -1 をオプションと読まれないよう)
	return (await execFileAsync('busctl', ['--user', '--json=short', '--', ...args])).stdout;
}

/** プロセス `pid` が出しているトレイのアイコンの、D-Bus の名前とメニューのパス */
async function trayItems(pid) {
	const items = JSON.parse(
		await busctl([
			'get-property',
			'org.kde.StatusNotifierWatcher',
			'/StatusNotifierWatcher',
			'org.kde.StatusNotifierWatcher',
			'RegisteredStatusNotifierItems'
		])
	).data;
	const found = [];
	for (const item of items) {
		// `<バス名>/<パス>` (Hyprland のパネル) と `<バス名>@<パス>` (GNOME の AppIndicator の拡張) がある
		const split = item.search(/[@/]/);
		const [bus, object] =
			split < 0
				? [item, '/StatusNotifierItem']
				: [item.slice(0, split), item.slice(item[split] === '@' ? split + 1 : split)];
		const owner = await busctl([
			'call',
			'org.freedesktop.DBus',
			'/org/freedesktop/DBus',
			'org.freedesktop.DBus',
			'GetConnectionUnixProcessID',
			's',
			bus
		])
			.then((out) => JSON.parse(out).data[0])
			.catch(() => null);
		if (owner !== pid) continue;
		const menu = await busctl(['get-property', bus, object, 'org.kde.StatusNotifierItem', 'Menu'])
			.then((out) => JSON.parse(out).data)
			.catch(() => null);
		if (menu) found.push({ bus, object, menu });
	}
	return found;
}

/** トレイのアイコンを受け付けるデスクトップか (受け手の D-Bus の名前があるか) */
async function trayAvailable() {
	const out = await busctl([
		'call',
		'org.freedesktop.DBus',
		'/org/freedesktop/DBus',
		'org.freedesktop.DBus',
		'NameHasOwner',
		's',
		'org.kde.StatusNotifierWatcher'
	]);
	return JSON.parse(out).data[0];
}

/**
 * GNOME の、トレイを出す拡張を切り、トレイの無い素の GNOME と同じにする。アプリを止めた後に戻す。
 * GNOME でなければ、何もせず false を返す
 */
export async function disableTray(ctx) {
	await ensureSessionEnv();
	if (desktopName() !== 'gnome') return false;
	const { stdout } = await execFileAsync('gnome-extensions', ['list', '--enabled']);
	const extensions = stdout.split('\n').filter((id) => /appindicator/i.test(id));
	if (extensions.length === 0) throw new Error('トレイを出す拡張が入っていません');
	ctx.deferAfterStop(async () => {
		for (const id of extensions) await execFileAsync('gnome-extensions', ['enable', id]);
		await waitFor(trayAvailable, Boolean, { label: 'トレイが戻る' });
	});
	for (const id of extensions) await execFileAsync('gnome-extensions', ['disable', id]);
	await waitFor(trayAvailable, (available) => !available, { label: 'トレイが無くなる' });
	return true;
}

/** ログイン時に起動の .desktop を、アプリを止めた後に今の状態へ戻す */
export async function saveAutostart(ctx) {
	const held = await fs.readFile(AUTOSTART_FILE, 'utf8').catch((error) => {
		if (error.code === 'ENOENT') return null;
		throw error;
	});
	ctx.deferAfterStop(async () => {
		if (held === null) await fs.rm(AUTOSTART_FILE, { force: true });
		else {
			await fs.mkdir(path.dirname(AUTOSTART_FILE), { recursive: true });
			await fs.writeFile(AUTOSTART_FILE, held);
		}
	});
}

/** プロセス `pid` のトレイのアイコンの数 */
export async function trayIconCount(pid) {
	return (await trayItems(pid)).length;
}

async function trayItem(pid) {
	const [item] = await trayItems(pid);
	if (!item) throw new Error('WebLAV のトレイのアイコンが見つかりません');
	return item;
}

/** dbusmenu の文言から、ショートカットの印を除く。`_x` は x に下線を引く印、`__` は `_` そのもの (dbusmenu の決まり) */
const mnemonicless = (label) => label.replace(/_(.)/g, '$1');

/** dbusmenu の (id, { 項目 }, [子]) の入れ子を、項目の並びにする。区切りは `title: ''` (macOS の確認と同じ形) */
function menuItems(children) {
	return children.map(({ data: [id, props, sub] }) => ({
		id,
		title: props.type?.data === 'separator' ? '' : mnemonicless(props.label?.data ?? ''),
		enabled: props.enabled?.data ?? true,
		checked: props['toggle-state']?.data === 1,
		children: menuItems(sub ?? [])
	}));
}

async function layout(pid) {
	const item = await trayItem(pid);
	const data = JSON.parse(
		await busctl([
			'call',
			item.bus,
			item.menu,
			'com.canonical.dbusmenu',
			'GetLayout',
			'iias',
			'0',
			'-1',
			'0'
		])
	).data[1];
	return { item, items: menuItems(data[2]) };
}

/** トレイのメニューの項目 (`{ title, enabled, checked, children }`) */
export async function readMenu(pid) {
	return (await layout(pid)).items;
}

/** トレイのメニューの、`parent` の下の項目 */
export async function readSubmenu(pid, parent) {
	const entry = (await readMenu(pid)).find((e) => e.title === parent);
	if (!entry) throw new Error(`トレイのメニューに「${parent}」がありません`);
	return entry.children;
}

async function clickItem(item, id) {
	await busctl([
		'call',
		item.bus,
		item.menu,
		'com.canonical.dbusmenu',
		'Event',
		'isvu',
		String(id),
		'clicked',
		's',
		'',
		'0'
	]);
}

/** トレイのメニューの項目を、名前で押す */
export async function pressMenuItem(pid, title) {
	const { item, items } = await layout(pid);
	const entry = items.find((e) => e.title === title);
	if (!entry) throw new Error(`トレイのメニューに「${title}」がありません`);
	await clickItem(item, entry.id);
}

/** トレイのメニューの、`parent` の下の項目を押す */
export async function pressSubmenuItem(pid, parent, title) {
	const { item, items } = await layout(pid);
	const entry = items.find((e) => e.title === parent)?.children.find((e) => e.title === title);
	if (!entry) throw new Error(`トレイのメニューの「${parent}」に「${title}」がありません`);
	await clickItem(item, entry.id);
}

// ── WebLAV のプロセス ──

export function readLog() {
	return readLogs(path.join(HOME, 'logs'));
}

/**
 * 確かめ用の WebLAV を、ログインしたときと同じく画面のセッションの子として起動し、プロセス番号を返す。
 * `locale` はトレイの表示言語を決める `LANG` (src/tray/mod.rs の tray_locale)。`background` はログイン時の自動の起動と
 * 同じ引数を付ける
 */
function startApp({ locale = 'ja_JP.UTF-8', background = false } = {}) {
	const env = { ...process.env, WEBLAV_HOME: HOME, LANG: locale };
	delete env.LC_ALL;
	delete env.LC_MESSAGES;
	const child = spawn(APP, background ? ['--background'] : [], {
		stdio: 'ignore',
		detached: true,
		env
	});
	child.once('exit', (code, signal) => {
		// 止めるときの合図は落ちたうちに入れない。101 は Rust の panic
		if (code === 101 || CRASH_SIGNALS.includes(signal))
			appendFileSync(CRASH_LOG, `${new Date().toISOString()} ${child.pid} ${signal ?? code}\n`);
	});
	child.unref();
	return child.pid;
}

const CRASH_SIGNALS = ['SIGABRT', 'SIGBUS', 'SIGFPE', 'SIGILL', 'SIGSEGV', 'SIGSYS', 'SIGTRAP'];
/** WebLAV が落ちるたびに1行足す記録。テストのファイルごとに別のプロセスなので、ファイルで渡す。置き場は linux-run.mjs が作る確かめ用の一時フォルダー */
export const CRASH_LOG = path.join(os.tmpdir(), 'crashes.txt');

/** 記録を消してから後に、起動した WebLAV が落ちた回数 (run-files.mjs の countCrashes) */
export async function countCrashes() {
	const log = await fs.readFile(CRASH_LOG, 'utf8').catch((error) => {
		if (error.code === 'ENOENT') return '';
		throw error;
	});
	return log.split('\n').filter(Boolean).length;
}

/** もう一度起動し、2つ目が終わるまで待つ */
export async function startSecond(ctx, options) {
	const second = startApp(options);
	ctx.defer(async () => {
		if (!(await weblavPids()).includes(second)) return;
		try {
			process.kill(second, 'SIGTERM');
		} catch (error) {
			// 見た直後に自分で終わった
			if (error.code !== 'ESRCH') throw error;
		}
	});
	await waitFor(
		() => weblavPids(),
		(pids) => !pids.includes(second),
		{ label: '2つ目が終わる' }
	);
}

/**
 * 確かめ用の WebLAV を起動し、応答できるまで待つ。`fresh` ならデータを消してから始める。
 * `firstRun` なら、利用者が初めて開くときと同じく、設定ファイルを書かずに起動する (ポートも既定のまま)。
 * `tray` を偽にすると、トレイのアイコンを待たない (トレイを出さないデスクトップ)。
 * 返すのは、動いているもの (プロセス番号・実際のポート・API)
 */
export async function launch({
	fresh = true,
	port = PORT,
	trayLanguage,
	locale,
	openWindowOnLaunch = false,
	firstRun = false,
	background = false,
	tray = true
} = {}) {
	// 前に落ちた回のものが残っていれば、同じデータの置き場を使うので先に止める
	await stopLeftover();
	if (fresh) await fs.rm(HOME, { recursive: true, force: true });
	await fs.mkdir(HOME, { recursive: true });
	if (fresh && !firstRun) await writeTestConfig(HOME, port, openWindowOnLaunch, trayLanguage);
	await fs.rm(path.join(HOME, 'weblav.addr'), { force: true });
	const pid = startApp({ locale, background });
	try {
		return await waitReady(pid, tray);
	} catch (error) {
		await quit({ pid });
		throw error;
	}
}

async function waitReady(pid, tray) {
	const port = await waitAddr(() => readAddrFile(HOME));
	const api = await waitApi(port, { database: path.join(HOME, 'weblav.db') });
	// トレイのアイコンが出るまで (イベントループが回り始めるまで)
	if (tray)
		await waitFor(
			() => trayIconCount(pid).catch(() => 0),
			(n) => n > 0,
			{ label: 'トレイのアイコンが出る', timeout: 15_000 }
		);
	return { pid, port, api };
}

/** `running` が終わり、起動し直した WebLAV が応答するまで待つ */
export async function waitRestarted(running) {
	const [pid] = await waitFor(weblavPids, (pids) => pids.length === 1 && pids[0] !== running.pid, {
		label: '前のプロセスが終わり、新しいプロセスが動く',
		timeout: 30_000
	});
	return waitReady(pid, true);
}

/** 確かめ用のデータの置き場を使っている WebLAV か (常用のものと見分ける) */
async function isTestInstance(pid) {
	const environ = await fs.readFile(`/proc/${pid}/environ`, 'utf8').catch(() => '');
	return environ.split('\0').includes(`WEBLAV_HOME=${HOME}`);
}

/** 確かめ用のデータの置き場を使っている WebLAV を止める */
export async function stopLeftover() {
	for (const pid of await weblavPids()) {
		if (await isTestInstance(pid)) await quit({ pid });
	}
}

/** 確かめ用の WebLAV を止め、終わるまで待つ */
export async function quit(running) {
	if (!running) return;
	const gone = await stoppableWeblav(running.pid);
	if (!gone) return;
	await killAndWait(running.pid, gone);
}

// ── フォルダー選択の窓 ──

/** 共有にするフォルダーを、毎回新しく作る */
export function workDir(name) {
	return fs.mkdtemp(path.join(os.homedir(), `weblav-e2e-${name}-`));
}

/**
 * フォルダー選択の窓が出て前面になるまで待つ。`before` は窓を出させる前に前面にあった窓 (無ければ null)。
 * 窓は WebLAV でなく portal のプロセスが出すので、前面がほかの窓に変わったことで見る。GNOME 46 の portal の窓 (GTK 4) は
 * アクセシビリティで前面と読めず、前面が無い (null) に変わる。前面が読めない状態から始めたときは、読めるようになるのを待つだけにする。
 * どちらでも、前面に出てキーを受けることは、続けて打った場所で選べることで見る
 */
export async function waitDialog(before) {
	if (before === null) {
		// 前面が読めない状態から始めると、GNOME 46 の窓は出ても前面が読めないままで、変わったことを見られない。
		// 読めるようになるのを待ち、読めないまま (GNOME 46) なら先へ進める。前面に出たことは、続けて打った場所で選べることで見る。
		// 待つ長さは、冷えた状態の Nautilus の窓が出るまで (16 秒ほど) に足りるもの
		return waitFor(activeWindow, (w) => w !== null, { timeout: 20_000 }).catch(() => null);
	}
	return waitFor(
		activeWindow,
		(w) => w?.app !== before.app || w?.title !== before.title,
		// GNOME 47 からの Nautilus の窓は、冷えた状態から出ると、アクセシビリティに出るまで 15 秒より長くかかることがある
		{ label: 'フォルダー選択の窓が前面に出る', timeout: 45_000 }
	);
}

/**
 * 前面のフォルダー選択の窓 (portal の GTK の窓) で、場所の欄 (Ctrl+L) にフォルダーのパスを打って選ぶ。
 * 窓は「最近使用したもの」の一覧で開くことがあり、その一覧では打った場所へ移らないので、先にホーム (Alt+Home) へ移る。
 * 打つと、続きが1つに決まる分 (末尾の `/` や、子のフォルダーが1つならその名前) を補完が選んだ状態で足すので、
 * Delete で消してから Enter で決める。Enter で中へ移るだけの窓 (GNOME の Nautilus) は、続けて「Select」を押す。
 * `isOpen` は、窓を出させた要求がまだ終わっていないか
 */
export async function chooseInDialog(folder, isOpen) {
	// 前面に出た直後は、中身ができる前でキーが落ちることがある
	await sleep(1000);
	await pressKeys(KEY.alt, KEY.home);
	await sleep(500);
	await pressKeys(KEY.ctrl, KEY.l);
	await sleep(300);
	await typeText(folder);
	// 打ち終えてすぐは、GTK が補完を作り直している最中で、Delete と Enter が落ちる
	await sleep(800);
	await pressKeys(KEY.delete);
	await sleep(300);
	await pressKeys(KEY.enter);
	await (await ensureSessionEnv()).confirmFolder(isOpen);
}

/** 前面のフォルダー選択の窓を取り消す */
export function cancelDialog() {
	return pressKeys(KEY.esc);
}

/**
 * フォルダー選択の窓を出させる。窓を出させる要求は窓が閉じるまで返らないので、返り (`picked`) と、
 * まだ終わっていないか (`isOpen`) を返し、待つ間に窓を操作する
 */
export function startPick(running) {
	let open = true;
	const picked = running.api.pick().finally(() => {
		open = false;
	});
	// 窓の操作が先に落ちたときも、後で落ちる要求を未処理のまま残さない
	picked.catch(() => {});
	return { picked, isOpen: () => open };
}

/** フォルダー選択の窓で `folder` を選んで共有に足す。返すのは足した共有 */
export async function pickAndAddRoot(running, folder) {
	const before = await activeWindow();
	const { picked, isOpen } = startPick(running);
	await waitDialog(before);
	await chooseInDialog(folder, isOpen);
	return running.api.addRoot(await picked);
}

// ── ごみ箱と SMB の共有 (gio) ──

/** ごみ箱の中のものの、元の場所 */
export async function trashedPaths() {
	const { stdout } = await execFileAsync('gio', ['trash', '--list']);
	// 1行に「ごみ箱の URI<TAB>元のパス」
	return stdout
		.split('\n')
		.filter(Boolean)
		.map((line) => line.split('\t')[1]);
}

/** gvfs が SMB の共有を載せる場所 (`/run/user/<uid>/gvfs/smb-share:server=<ホスト>,share=<共有>`) */
export function gvfsSmbPath(host, share) {
	return path.join(process.env.XDG_RUNTIME_DIR, 'gvfs', `smb-share:server=${host},share=${share}`);
}

/** SMB の共有をつなぐ (ファイルの窓の「他の場所」からつなぐのと同じ gvfs)。guest で入れる共有だけを相手にする */
export async function mountSmb(url) {
	try {
		await execFileAsync('gio', ['mount', '--anonymous', url], { timeout: 30_000 });
	} catch (error) {
		// 前のテストやつなぎ直しで載っていれば、そのまま使う
		if (!String(error.stderr).includes('already mounted')) throw error;
	}
}

/** つないだ共有を外す (ファイルの窓の「取り外す」と同じ) */
export async function unmountSmb(url) {
	await execFileAsync('gio', ['mount', '--unmount', url], {
		timeout: 30_000
	}).catch(() => {});
}

/** テストの開始時と失敗時のデスクトップの状態 */
export async function desktopState() {
	const desktop = await ensureSessionEnv();
	const pids = await weblavPids();
	const tray = await trayAvailable();
	return {
		desktop: desktopName(),
		activeWindow: await desktop.activeWindow(),
		windows: await desktop.windows(),
		tray,
		trayIcons: tray ? (await Promise.all(pids.map(trayIconCount))).reduce((a, b) => a + b, 0) : 0,
		weblavPids: pids,
		autostart: await fileExists(AUTOSTART_FILE),
		smbMounts: await fs.readdir(path.join(process.env.XDG_RUNTIME_DIR, 'gvfs')).catch((error) => {
			if (error.code === 'ENOENT') return [];
			throw error;
		})
	};
}

async function closeStrayWindows() {
	const desktop = await ensureSessionEnv();
	await desktop.closeOtherWindow();
	const active = await desktop.activeWindow();
	// 前のテストが閉じ損ねたフォルダー選択の窓 (portal の GTK の窓か Nautilus) だけを、Esc で閉じる
	if (active && /xdg-desktop-portal-(gtk|gnome)|org\.gnome\.Nautilus/i.test(active.app))
		await pressKeys(KEY.esc);
}

export const platform = {
	async preflight() {
		await ensureSessionEnv();
		await stopLeftover();
		// AT-SPI は応えないアプリがあると返らないので、待つ長さを区切る (区切れたら事前条件の失敗になる)
		await withTimeout(closeStrayWindows(), 30_000, 'ほかのアプリの窓を閉じる');
		if (desktopName() === 'gnome') await desktop.preflight();
		// ブラウザーの代わりが受けた URL は、このテストの分だけを材料に残す
		await fs.rm(BROWSER_LOG, { force: true });
		const state = await withTimeout(desktopState(), 30_000, 'デスクトップの状態');
		for (const pid of state.weblavPids) {
			if (await isTestInstance(pid)) throw new Error(`WebLAV が残っています: ${pid}`);
		}
		return state;
	},
	async launch(options = {}) {
		if (
			options.fresh === false &&
			(options.port !== undefined || options.trayLanguage !== undefined)
		)
			throw new Error('再起動時に設定を変更できません');
		return launch(options);
	},
	stop: quit,
	stopLeftover,
	async captureEvidence(dir, ctx) {
		const { errors, attempt, json, copyIfExists, writeCommon, report } = evidenceWriter(dir);
		await attempt('app-logs', () => copyIfExists(path.join(HOME, 'logs'), 'app-logs'));
		// 材料を取る間に止まると、後片付けまで止まるので、待つ長さを区切る (AT-SPI は応えないアプリがあると返らない)
		const state = await attempt('windows', () =>
			withTimeout(desktopState(), 30_000, 'デスクトップの状態')
		);
		await attempt('windows.json', () => json('windows.json', state ?? { error: errors.at(-1) }));
		await writeCommon(ctx);
		await attempt('tray-menus.json', async () => {
			const pids = await weblavPids();
			const menus = [];
			for (const app of ctx.apps.filter((app) => pids.includes(app.pid))) {
				try {
					menus.push({
						pid: app.pid,
						menu: await withTimeout(readMenu(app.pid), 15_000, 'トレイのメニュー')
					});
				} catch (error) {
					menus.push({ pid: app.pid, error: String(error.stack || error) });
				}
			}
			await json('tray-menus.json', menus);
		});
		await attempt('browser.log', () => copyIfExists(BROWSER_LOG, 'browser.log'));
		await attempt('journal.txt', async () => {
			const result = await execFileAsync('journalctl', ['--user', '-n', '300', '--no-pager'], {
				timeout: 15_000
			}).catch(() => null);
			if (result) await fs.writeFile(path.join(dir, 'journal.txt'), result.stdout);
		});
		// 画面は、Hyprland は中から grim で撮る (その VM は egl-headless で描くので、QEMU の外からは撮れない)。
		// GNOME は中から撮らせないので、VM の外の linux-vm-run.mjs に頼んで QEMU から撮る
		try {
			if (desktopName() === 'hyprland') {
				await execFileAsync('grim', [path.join(dir, 'screen.png')], { timeout: 15_000 });
			} else if (process.env.WEBLAV_E2E_SCREEN_BRIDGE === '1') {
				const rel = path.relative(process.env.E2E_FAILURE_DIR, dir);
				const done = path.join(dir, '.screen-done');
				console.log(`@@weblav-e2e-screenshot ${rel}`);
				// 外で撮れなかったときも印は置かれる。その理由は外の screen-error.txt に残る
				await waitFor(() => fileExists(done), Boolean, {
					timeout: 20_000,
					label: 'VM の外で画面を撮る'
				});
				await fs.rm(done, { force: true });
			} else
				throw new Error('GNOME の画面は VM の外から撮るので、just linux-check-vm で回してください');
		} catch (error) {
			await attempt('screen-error.txt', () =>
				fs.writeFile(path.join(dir, 'screen-error.txt'), String(error.stack || error))
			);
		}
		report();
	}
};
