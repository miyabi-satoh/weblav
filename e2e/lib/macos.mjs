// macOS の自動の確認 (`just macos-check`) の土台。OS とつながる所 (メニューバー・フォルダー選択の窓・ログイン項目・
// ごみ箱・mDNS の名前) を、確かめ用の WebLAV Check.app で動かして読む (→ e2e/README.md「macOS の確認」)。
//
// メニューバーと窓はアクセシビリティの API (AXUIElement) を `osascript` の JXA から直に呼んで扱う。System Events からは
// WebLAV の窓が見えない (アイコンを押しても届かない)。キーは System Events で送る。回す端末にアクセシビリティの許可が要る。
//
// 別の束・コンテナ・登録・ポートで動かす。常用の WebLAV は止めず、そのデータや登録にも触れない。
import { execFile, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';

import { Api, PASSWORD, sleep, waitFor } from './common.mjs';

export { Api, PASSWORD, assertMissing, cleanUp, entryNames, sleep, waitFor } from './common.mjs';

const execFileAsync = promisify(execFile);

// パス・名前・識別子は scripts/bundle-mac.mjs と揃える。
export const APP_NAME = 'WebLAV Check';
export const APP = fileURLToPath(
	new URL('../../target/release/bundle-check/WebLAV%20Check.app', import.meta.url)
);
const EXECUTABLE = path.join(APP, 'Contents', 'MacOS', 'weblav');
// サンドボックスのコンテナは識別子で分かれるので、常用の WebLAV のデータには触れない
const CONTAINER = path.join(
	os.homedir(),
	'Library',
	'Containers',
	'com.amiiby.weblav.macos-check',
	'Data'
);
export const HOME = path.join(CONTAINER, 'weblav-e2e');
// 常用のもの (既定 8370) とぶつからない番号
export const PORT = 18370;

/** 共有にするフォルダーを、毎回新しく作る。窓で選んだ場所はサンドボックスの外でも読み書きできる */
export async function workDir(name) {
	return fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), `weblav-e2e-${name}-`));
}

/** JXA を流して、返した値 (JSON にできるもの) を受け取る。`args` は台本の中で `args` として読める */
export async function jxa(body, args = {}, { timeout } = {}) {
	const script = `function run(argv) { const args = JSON.parse(argv[0]); const result = (() => { ${body} })(); return JSON.stringify(result === undefined ? null : result); }`;
	const { stdout } = await execFileAsync(
		'osascript',
		['-l', 'JavaScript', '-e', script, JSON.stringify(args)],
		{
			maxBuffer: 16 * 1024 * 1024,
			timeout
		}
	);
	return JSON.parse(stdout.trim() || 'null');
}

// アクセシビリティの API の読み書き。値の型ごとに読み分ける
const AX_READ = `
	ObjC.import('AppKit');
	ObjC.import('ApplicationServices');
	const axGet = (el, name) => { const ref = Ref(); return el && $.AXUIElementCopyAttributeValue(el, $(name), ref) === 0 ? ObjC.castRefToObject(ref[0]) : null; };
	const axStr = (el, name) => { const v = axGet(el, name); return v && v.isKindOfClass($.NSString) ? v.js : null; };
	const axBool = (el, name) => { const v = axGet(el, name); return v && v.isKindOfClass($.NSNumber) ? v.boolValue : null; };
	const axKids = (el) => { const v = axGet(el, 'AXChildren'); const out = []; for (let i = 0; v && i < v.count; i++) out.push(v.objectAtIndex(i)); return out; };
`;

// 確かめ用の WebLAV (args.pid) を読み書きする
const AX = `${AX_READ}
	const app = $.AXUIElementCreateApplication(args.pid);
	const icon = () => axKids(axGet(app, 'AXExtrasMenuBar'))[0] ?? null;
	// メニューの要素は、アイコンを一度押すまでできない。押して出たメニューは、すぐ取り消して閉じる
	const menuItems = () => {
		if (axKids(icon()).length === 0) {
			$.AXUIElementPerformAction(icon(), $('AXPress'));
			for (let i = 0; i < 20 && axKids(icon()).length === 0; i++) delay(0.1);
			const menu = axKids(icon())[0];
			if (menu) $.AXUIElementPerformAction(menu, $('AXCancel'));
		}
		const menu = axKids(icon())[0];
		return menu ? axKids(menu) : [];
	};
	const frontPid = () => $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
	const dialog = () => { const wins = axGet(app, 'AXWindows'); for (let i = 0; wins && i < wins.count; i++) { const w = wins.objectAtIndex(i); if (axStr(w, 'AXSubrole') === 'AXDialog') return w; } return null; };
	// 窓がキーを受ける状態か。WebLAV が前面のアプリになっても、窓が前面の窓になるまで少しかかる
	const dialogReady = () => { const focused = axGet(app, 'AXFocusedWindow'); return frontPid() === args.pid && focused !== null && axStr(focused, 'AXSubrole') === 'AXDialog'; };
	const focusState = () => { const focused = axGet(app, 'AXFocusedWindow'); return 'front=' + frontPid() + ' focused=' + (focused ? axStr(focused, 'AXSubrole') + '/' + axStr(focused, 'AXTitle') : 'none'); };
	const bringDialogFront = () => {
		for (let i = 0; i < 50 && !dialogReady(); i++) {
			if (i % 10 === 0) {
				$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).activateWithOptions($.NSApplicationActivateIgnoringOtherApps);
				const w = dialog();
				if (w) $.AXUIElementPerformAction(w, $('AXRaise'));
			}
			delay(0.1);
		}
		// 前面の窓になった直後のキーは落ちることがある
		delay(0.3);
	};
`;

/**
 * メニューバーのアイコンをアクセシビリティから押す (VoiceOver で開くのと同じ)。出たメニューはすぐ取り消して閉じる。
 * メニューの要素は閉じている間も残るので、出たかは閉じた後の項目で見る
 */
export function pressIcon(pid) {
	return jxa(
		`${AX}
	$.AXUIElementPerformAction(icon(), $('AXPress'));
	delay(1);
	const menu = axKids(icon())[0];
	if (menu) $.AXUIElementPerformAction(menu, $('AXCancel'));`,
		{ pid }
	);
}

/**
 * 画面に出ている WebLAV (args.pid) のウィンドウの数。アクセシビリティでなく WindowServer の一覧で数えるので、
 * アクセシビリティを読めないときに「ウィンドウが無い」と取り違えない
 */
export function onScreenWindowCount(pid) {
	return jxa(
		`ObjC.import('CoreGraphics');
	ObjC.bindFunction('CFBridgingRelease', ['id', ['void *']]);
	const list = ObjC.deepUnwrap($.CFBridgingRelease($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
	if (!Array.isArray(list)) throw new Error('ウィンドウの一覧を読めない');
	return list.filter((w) => w.kCGWindowOwnerPID === args.pid && w.kCGWindowLayer === 0).length;`,
		{ pid }
	);
}

/** メニューバーのアイコンの数 */
export function menuBarIconCount(pid) {
	return jxa(`${AX} return axKids(axGet(app, 'AXExtrasMenuBar')).length;`, { pid });
}

/**
 * メニューバーのアイコンのメニューの項目 (区切りは title が空) を読む。メニューは開いたままにしない。
 * 一度押した後は、閉じている間もメニューの要素がアクセシビリティから読める。開いて読む形にしないのは、メニューバーの
 * アイコンが多くて確かめ用のアイコンが画面に入りきらないと出ず、開いている間は WebLAV のイベントループも止まるため
 */
export function readMenu(pid) {
	return jxa(
		`${AX}
	return menuItems().map((m) => ({ title: axStr(m, 'AXTitle') ?? '', enabled: axBool(m, 'AXEnabled'), checked: (axStr(m, 'AXMenuItemMarkChar') ?? '') !== '' }));
`,
		{ pid }
	);
}

/** メニューの名前の項目を押す。メニューは開いたままにしない (`readMenu`) */
export function pressMenuItem(pid, title) {
	return jxa(
		`${AX}
	const item = menuItems().find((m) => axStr(m, 'AXTitle') === args.title);
	if (!item) throw new Error('メニューに項目が無い: ' + args.title);
	$.AXUIElementPerformAction(item, $('AXPress'));
`,
		{ pid, title }
	);
}

/** メニューの `parent` の下の階層を読む (`readMenu` と同じ形) */
export function readSubmenu(pid, parent) {
	return jxa(
		`${AX}
	const item = menuItems().find((m) => axStr(m, 'AXTitle') === args.parent);
	if (!item) throw new Error('メニューに項目が無い: ' + args.parent);
	const sub = axKids(item)[0];
	return sub ? axKids(sub).map((m) => ({ title: axStr(m, 'AXTitle') ?? '', enabled: axBool(m, 'AXEnabled'), checked: (axStr(m, 'AXMenuItemMarkChar') ?? '') !== '' })) : [];
`,
		{ pid, parent }
	);
}

/** メニューの `parent` の下の階層の `title` の項目を押す。メニューは開いたままにしない (`readMenu`) */
export function pressSubmenuItem(pid, parent, title) {
	return jxa(
		`${AX}
	const item = menuItems().find((m) => axStr(m, 'AXTitle') === args.parent);
	if (!item) throw new Error('メニューに項目が無い: ' + args.parent);
	const sub = axKids(item)[0];
	const target = sub ? axKids(sub).find((m) => axStr(m, 'AXTitle') === args.title) : null;
	if (!target) throw new Error('下の階層に項目が無い: ' + args.title);
	$.AXUIElementPerformAction(target, $('AXPress'));
`,
		{ pid, parent, title }
	);
}

/** 前面のアプリのプロセス番号と、WebLAV のフォルダー選択の窓が前面の窓か */
export function frontState(pid) {
	return jxa(
		`${AX} const focused = axGet(app, 'AXFocusedWindow'); return { frontPid: frontPid(), dialogFocused: focused !== null && axStr(focused, 'AXSubrole') === 'AXDialog', dialog: dialog() !== null };`,
		{ pid }
	);
}

/** ほかのアプリ (Finder) を前面にする。ブラウザーで操作している状態の代わり */
export function activateFinder() {
	return jxa(`Application('Finder').activate(); delay(0.5); return true;`);
}

/**
 * 出ているフォルダー選択の窓で、場所を打って選ぶ (「フォルダへ移動」の Cmd+Shift+G)。
 * 窓の中身は別のプロセス (openAndSavePanelService) が描くのでボタンは読めず、キーで操作する。
 * キーがほかのアプリへ入らないよう、打つたびに WebLAV が前面かを確かめ、外れていたら打たずに落とす
 */
export function chooseInDialog(pid, folder) {
	return jxa(
		`${AX}
	const se = Application('System Events');
	if (!dialog()) throw new Error('フォルダー選択の窓が無い');
	bringDialogFront();
	const mine = () => frontPid() === args.pid;
	const guard = (step) => { if (!mine()) throw new Error(step + ': WebLAV が前面でないので打たない'); };
	if (!dialogReady()) throw new Error('フォルダー選択の窓が前面にならないので打たない (' + focusState() + ')');
	// 日本語の入力ソースのままだと、打った場所が変換に入って移れない。打つ間だけ英字にして、落ちても戻す
	ObjC.import('Carbon');
	const inputSource = $.TISCopyCurrentKeyboardInputSource();
	try {
		$.TISSelectInputSource($.TISCopyCurrentASCIICapableKeyboardInputSource());
		delay(0.3);
		guard('始める前');
		se.keystroke('g', { using: ['command down', 'shift down'] });
		delay(1);
		// 打つ途中で前面が替わっても残りがほかのアプリへ入らないよう、区切って打ち、そのつど確かめる
		for (let i = 0; i < args.folder.length; i += 8) {
			guard('場所を打つ前');
			se.keystroke(args.folder.slice(i, i + 8));
		}
		delay(0.5);
		guard('移動する前');
		se.keyCode(36);
		delay(1);
		guard('選ぶ前');
		se.keyCode(36);
	} finally {
		$.TISSelectInputSource(inputSource);
	}
	for (let i = 0; i < 50 && dialog(); i++) delay(0.1);
	if (dialog()) throw new Error('窓が閉じない');
`,
		{ pid, folder }
	);
}

/** 出ているフォルダー選択の窓を Esc で閉じる (取り消し) */
export function cancelDialog(pid) {
	return jxa(
		`${AX}
	if (!dialog()) return false;
	for (let attempt = 0; attempt < 3 && dialog(); attempt++) {
		bringDialogFront();
		if (!dialogReady()) throw new Error('フォルダー選択の窓が前面にならないので打たない (' + focusState() + ')');
		Application('System Events').keyCode(53);
		for (let i = 0; i < 30 && dialog(); i++) delay(0.1);
	}
	if (dialog()) throw new Error('窓が閉じない');
	return true;
`,
		{ pid }
	);
}

/**
 * システム設定の「ログイン項目」の「ログイン時に開く」の一覧から、アプリを外す (利用者が「−」で外すのと同じ)。
 * 終わったらシステム設定を閉じる
 */
export function removeFromLoginItems(appName) {
	return jxa(
		`${AX_READ}
	// NSWorkspace の動いているアプリの一覧は、この中では新しく開いたものに追いつかないので、pgrep で引く
	const sa = Application.currentApplication();
	sa.includeStandardAdditions = true;
	const settingsPid = () => { try { return Number(sa.doShellScript('pgrep -x "System Settings"').split('\\r')[0]); } catch (e) { return 0; } };
	// 前から開いていたら、利用者のものなので閉じない
	const wasOpen = settingsPid() !== 0;
	$.NSWorkspace.sharedWorkspace.openURL($.NSURL.URLWithString('x-apple.systempreferences:com.apple.LoginItems-Settings.extension'));
	const find = (el, ok, depth = 0) => { if (!el || depth > 25) return null; if (ok(el)) return el; for (const k of axKids(el)) { const f = find(k, ok, depth + 1); if (f) return f; } return null; };
	const names = (el) => ['AXTitle', 'AXDescription', 'AXValue'].map((n) => axStr(el, n));
	const row = (root) => find(root, (e) => axStr(e, 'AXRole') === 'AXRow' && find(e, (c) => names(c).includes(args.appName)));
	try {
		let root = null;
		for (let i = 0; i < 75 && !(root && row(root)); i++) { delay(0.2); const pid = settingsPid(); root = pid ? $.AXUIElementCreateApplication(pid) : null; }
		const target = root && row(root);
		if (!target) throw new Error('ログイン時に開く一覧に ' + args.appName + ' が無い');
		$.AXUIElementSetAttributeValue(target, $('AXSelected'), $.NSNumber.numberWithBool(true));
		delay(0.5);
		const remove = find(root, (e) => axStr(e, 'AXRole') === 'AXButton' && ['削除', 'Remove'].includes(axStr(e, 'AXDescription')));
		if (!remove) throw new Error('一覧の「−」のボタンが無い');
		$.AXUIElementPerformAction(remove, $('AXPress'));
		for (let i = 0; i < 25 && row(root); i++) delay(0.2);
		if (row(root)) throw new Error('一覧から外れない');
	} finally {
		// 閉じられなくても、元の失敗を伝える
		try { if (!wasOpen && settingsPid()) Application('System Settings').quit(); } catch (e) {}
	}`,
		{ appName }
	);
}

/** Finder のごみ箱の中の名前 */
export function trashNames() {
	return jxa(`return Application('Finder').trash.items.name();`);
}

/** OS の優先する言語の一覧の先頭 (トレイの表示言語を決めるもの。→ src/tray/mod.rs の tray_locale) */
export function preferredLanguage() {
	return jxa(
		`ObjC.import('Foundation'); return ObjC.deepUnwrap($.NSLocale.preferredLanguages)[0];`
	);
}

export async function localHostName() {
	const { stdout } = await execFileAsync('scutil', ['--get', 'LocalHostName']);
	return stdout.trim();
}

/** 動いている weblav のプロセス番号 (常用のものも含む) */
export async function weblavPids() {
	try {
		const { stdout } = await execFileAsync('pgrep', ['-x', 'weblav']);
		return stdout.split('\n').filter(Boolean).map(Number);
	} catch {
		return [];
	}
}

async function listeningPid(port) {
	try {
		const { stdout } = await execFileAsync('lsof', ['-nP', `-iTCP:${port}`, '-sTCP:LISTEN', '-t']);
		return Number(stdout.trim().split('\n')[0]) || null;
	} catch {
		return null;
	}
}

export function readLog() {
	return fs
		.readdir(path.join(HOME, 'logs'))
		.then((names) =>
			Promise.all(names.map((name) => fs.readFile(path.join(HOME, 'logs', name), 'utf8')))
		)
		.then((texts) => texts.join(''))
		.catch(() => '');
}

/**
 * 確かめ用の管理者 `admin` を DB に直に入れて、ログインする。macOS にはセットアップが無く
 * (docs/access.md「このコンピューターのユーザー (macOS)」)、このコンピューターのユーザーは
 * アプリのウィンドウからしかログインできないため。ハッシュはサーバーの `Argon2::default()` と同じ形にする。
 */
export async function createAdmin(running) {
	const salt = crypto.randomBytes(16);
	const params = {
		message: PASSWORD,
		nonce: salt,
		parallelism: 1,
		tagLength: 32,
		memory: 19456,
		passes: 2
	};
	const hash = crypto.argon2Sync('argon2id', params);
	const b64 = (bytes) => bytes.toString('base64').replace(/=+$/, '');
	const phc = `$argon2id$v=19$m=19456,t=2,p=1$${b64(salt)}$${b64(hash)}`;
	await execFileAsync('sqlite3', [
		path.join(HOME, 'weblav.db'),
		`INSERT INTO users (username, password_hash, role) VALUES ('admin', '${phc}', 'admin')`
	]);
	await running.api.login();
}

/**
 * 確かめ用の WebLAV に渡す環境変数。`WEBLAV_E2E_PROFILE_FILE` があれば、計測つきでビルドしたアプリが
 * 通った行の記録を書く先 (`LLVM_PROFILE_FILE`) として渡す (→ e2e/README.md「通った行を測る」)。
 * LaunchServices で起動したアプリは、呼び出し元の環境変数を受け継がないため。
 */
function appEnv() {
	const profile = process.env.WEBLAV_E2E_PROFILE_FILE;
	return { WEBLAV_HOME: HOME, ...(profile ? { LLVM_PROFILE_FILE: profile } : {}) };
}

/**
 * `open` で確かめ用の WebLAV を起動する (Finder やログイン項目から開くのと同じ LaunchServices を通る)。
 * `reason` (4文字の列挙値) を渡すと、Dock やログイン項目から開いたときと同じく、起動の Apple event の
 * keyAEPropData (`prdt`) に載せて起動する (`open` は載せない)。ログイン項目からの起動は `lgit`
 */
export async function openApp({ reason, activate = false } = {}) {
	const env = appEnv();
	if (reason === undefined)
		return execFileAsync('open', [
			'-n',
			...(activate ? [] : ['-g']),
			...Object.entries(env).flatMap(([key, value]) => ['--env', `${key}=${value}`]),
			// 落ちたときのパニックや例外の文言は標準エラーにしか出ないので、指定があれば残す
			...(process.env.WEBLAV_E2E_STDERR ? ['--stderr', process.env.WEBLAV_E2E_STDERR] : []),
			APP
		]);
	const error = await jxa(
		`ObjC.import('AppKit');
		const code = (s) => [...s].reduce((n, c) => n * 256 + c.charCodeAt(0), 0);
		const event = $.NSAppleEventDescriptor.appleEventWithEventClassEventIDTargetDescriptorReturnIDTransactionID(
			code('aevt'), code('oapp'), $.NSAppleEventDescriptor.nullDescriptor, -1, 0);
		event.setParamDescriptorForKeyword($.NSAppleEventDescriptor.descriptorWithEnumCode(code(args.reason)), code('prdt'));
		const config = $.NSWorkspaceOpenConfiguration.configuration;
		config.appleEvent = event;
		config.activates = args.activate;
		config.createsNewApplicationInstance = true;
		config.environment = $(args.env);
		let done = false;
		let failure = null;
		$.NSWorkspace.sharedWorkspace.openApplicationAtURLConfigurationCompletionHandler(
			$.NSURL.fileURLWithPath(args.app), config, (app, error) => {
				if (error && !error.isNil()) failure = error.localizedDescription.js;
				done = true;
			});
		for (let i = 0; !done && i < 300; i++) $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1));
		return done ? failure : 'timed out';`,
		{ reason, activate, env, app: APP }
	);
	if (error) throw new Error(`WebLAV を起動できない: ${error}`);
}

/**
 * 確かめ用の WebLAV を起動し、応答できるまで待つ。`fresh` ならデータを消してから始める。
 * `firstRun` なら、利用者が初めて開くときと同じく、設定ファイルを書かずに前面に出して起動する
 * (ポートも表示言語も既定のまま。ほかの起動は、確かめ用のポートとウィンドウを開かない設定を書き、前面に出さない)。
 * 返すのは、動いているもの (プロセス番号・実際のポート・API)
 */
export async function launch({
	fresh = true,
	port = PORT,
	trayLanguage,
	openSetupOnLaunch = false,
	reason,
	firstRun = false,
	preserveConfig = false
} = {}) {
	// 前に落ちた回のものが残っていれば、同じデータの置き場を使うので先に止める
	await stopLeftover();
	if (fresh) await fs.rm(HOME, { recursive: true, force: true });
	await fs.mkdir(HOME, { recursive: true });
	const language = trayLanguage ? `language = "${trayLanguage}"\n` : '';
	const config = path.join(HOME, 'config.toml');
	const configExists = await fs.access(config).then(
		() => true,
		() => false
	);
	// ADR: 起動し直し (fresh: false) は、前の起動とテストが書き換えた設定 (メニューで選んだ言語など) をそのまま使う。
	// 設定を変える引数を一緒に渡したら、黙って捨てずに断る
	if (preserveConfig && configExists && (port !== PORT || trayLanguage || openSetupOnLaunch))
		throw new Error(
			'起動し直し (fresh: false) では、設定を変える引数 (port・trayLanguage・openSetupOnLaunch) を渡さない'
		);
	if (!firstRun && !(preserveConfig && configExists))
		await fs.writeFile(
			config,
			`[server]\nport = ${port}\n\n[tray]\nopen_setup_on_launch = ${openSetupOnLaunch}\n${language}`
		);
	await fs.rm(path.join(HOME, 'weblav.addr'), { force: true });
	await openApp({ reason, activate: firstRun });
	try {
		return await waitReady();
	} catch (error) {
		await stopLeftover();
		throw error;
	}
}

async function waitReady() {
	const addr = await waitFor(
		() => fs.readFile(path.join(HOME, 'weblav.addr'), 'utf8').catch(() => null),
		(text) => text !== null && text.includes(':'),
		{ label: 'WebLAV が起動してアドレスを書く', timeout: 30_000 }
	);
	const actualPort = Number(addr.trim().split(':').pop());
	const pid = await waitFor(() => listeningPid(actualPort), Boolean, {
		label: '待ち受けているプロセス'
	});
	const api = new Api(actualPort);
	await waitFor(
		() => api.status('GET', '/setup/status').catch(() => 0),
		(code) => code > 0,
		{
			label: 'API が応える'
		}
	);
	// メニューバーのアイコンが出るまで (イベントループが回り始めるまで)
	await waitFor(
		() => menuBarIconCount(pid).catch(() => 0),
		(n) => n > 0,
		{ label: 'メニューバーのアイコンが出る' }
	);
	return { pid, port: actualPort, api };
}

/** 確かめ用のデータの置き場を使っている WebLAV (二重起動の鍵を持つもの) を止める */
async function stopLeftover() {
	let pids = [];
	try {
		const { stdout } = await execFileAsync('lsof', ['-t', path.join(HOME, 'weblav.lock')]);
		pids = stdout.split('\n').filter(Boolean).map(Number);
	} catch {
		return;
	}
	const weblav = await weblavPids();
	for (const pid of pids.filter((pid) => weblav.includes(pid))) await quit({ pid });
}

/** 確かめ用の WebLAV を止めて、データを残したまま起動し直し、ログインした状態にする */
export async function relaunch(running) {
	await quit(running);
	const next = await launch({ fresh: false });
	try {
		await next.api.login();
	} catch (error) {
		await quit(next);
		throw error;
	}
	return next;
}

/**
 * 動いている WebLAV を、Finder・Spotlight・Launchpad から開き直すのと同じく開く (動いているアプリに `rapp` が届く)。
 * 同じ束の WebLAV がほかに動いていると、どちらに届くか決まらないので、確かめ用のものだけが動いているときに使う。
 * 返すのは、開いたプロセスの番号
 */
export async function reopenApp() {
	const { error, pid } = await jxa(
		`ObjC.import('AppKit');
		const config = $.NSWorkspaceOpenConfiguration.configuration;
		config.activates = true;
		let done = false;
		let failure = null;
		let pid = null;
		$.NSWorkspace.sharedWorkspace.openApplicationAtURLConfigurationCompletionHandler(
			$.NSURL.fileURLWithPath(args.app), config, (app, error) => {
				if (error && !error.isNil()) failure = error.localizedDescription.js;
				else pid = app.processIdentifier;
				done = true;
			});
		for (let i = 0; !done && i < 300; i++) $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1));
		return { error: done ? failure : 'timed out', pid };`,
		{ app: APP }
	);
	if (error) throw new Error(`WebLAV を開き直せない: ${error}`);
	// 開いたアプリがすぐ落ちると、processIdentifier は -1 を返す
	return pid > 0 ? pid : null;
}

/**
 * Dock の「終了」・ログアウト・再起動・App Store の更新と同じく、終了の Apple event を送る (`terminate:` の道)。
 * osascript の `tell application` と違い、ほかのアプリを操作する許可の窓を出さない
 */
export function requestTerminate(pid) {
	return jxa(
		`ObjC.import('AppKit');
	$.NSRunningApplication.runningApplicationWithProcessIdentifier(args.pid).terminate;`,
		{ pid }
	);
}

/**
 * 確かめ用の WebLAV を止め、終わるまで待つ。`request: false` なら終了の要求を送らずに合図で止める
 * (要求で確かめの窓が出る状態のまま、後片付けで止めるとき)
 */
export async function quit(running, { request = true } = {}) {
	if (!running) return;
	// 0 以下の番号に送ると、プロセスグループや自分のユーザーの全プロセスに届く (kill(2))。起動に失敗した
	// アプリの番号 (NSRunningApplication の -1 など) が紛れても、ほかのアプリを巻き込まないよう断る
	if (!Number.isInteger(running.pid) || running.pid <= 0)
		throw new Error(`止めるプロセスの番号が正しくない: ${running.pid}`);
	// 落ちた後に番号がほかのプロセスへ使い回されていれば、送らない
	if (!(await weblavPids()).includes(running.pid)) return;
	const gone = () => weblavPids().then((pids) => !pids.includes(running.pid));
	// まず利用者が終了するときと同じ終了の要求で止める。ふつうに終わるので、通った行の記録
	// (→ e2e/README.md「通った行を測る」) も書かれる。サーバーを止めるのに最も長くて16秒かかる
	if (request) {
		await requestTerminate(running.pid).catch(() => {});
		try {
			await waitFor(gone, Boolean, { label: 'WebLAV が終わる', timeout: 20_000 });
			return;
		} catch {
			// 確かめの窓が出ているなどで終わらなければ、合図で止める
		}
	}
	// 待つ間に終わって番号が使い回されていれば、送らない (下の SIGKILL の前も同じ)
	if (await gone()) return;
	try {
		process.kill(running.pid, 'SIGTERM');
	} catch {
		return;
	}
	try {
		await waitFor(gone, Boolean, { label: 'WebLAV が終わる' });
		return;
	} catch {
		// 止まらなければ (メニューや窓が開いたままなど)、強制終了する。鍵とポートを持ったままだと、次の起動が通らない
	}
	if (await gone()) return;
	try {
		process.kill(running.pid, 'SIGKILL');
	} catch {
		return; // 待ちの切れた直後に終わった
	}
	await waitFor(gone, Boolean, { label: 'WebLAV が強制終了で終わる' });
}

/** フォルダー選択の窓が出るまで待つ */
export function waitDialog(running) {
	return waitFor(
		() => frontState(running.pid),
		(state) => state.dialog,
		{ label: 'フォルダー選択の窓が出る' }
	);
}

/**
 * フォルダー選択の窓で `folder` を選んで共有に足す。返すのは足した共有。
 * 窓を出させる要求は窓が閉じるまで返らないので、待つ間に窓を操作する
 */
export async function pickAndAddRoot(running, folder) {
	const picked = running.api.pick();
	await waitDialog(running);
	await chooseInDialog(running.pid, folder);
	const chosen = await picked;
	return running.api.addRoot(chosen);
}

/**
 * `ram://` のディスクを作って載せ、載せた場所を返す。別のボリュームへの移動を試すのに使う。
 * 既定の 256MB は、置き先に残す空き (src/api/shares/fsops.rs の SPACE_RESERVE_BYTES、100MB) と APFS の取り分を引いても、置く分が残る大きさ。
 */
export async function attachRamDisk(name, megabytes = 256) {
	const mount = path.join('/Volumes', name);
	// 前に落ちた回のものが残っていると、新しいほうが別の名前 (`<名前> 1`) で載る
	await execFileAsync('hdiutil', ['detach', mount, '-force']).catch(() => {});
	const { stdout } = await execFileAsync('hdiutil', [
		'attach',
		'-nomount',
		// ram:// は 512 バイトのセクターの数で指す (1MB = 2048)
		`ram://${megabytes * 2048}`
	]);
	const device = stdout.trim().split(/\s+/)[0];
	try {
		await execFileAsync('diskutil', ['erasevolume', 'APFS', name, device]);
	} catch (error) {
		await execFileAsync('hdiutil', ['detach', device, '-force']).catch(() => {});
		throw error;
	}
	return { device, mount };
}

export async function detachRamDisk(disk) {
	if (disk) await execFileAsync('hdiutil', ['detach', disk.device, '-force']).catch(() => {});
}

/** SMB の共有 (`smb://<ユーザー>@<ホスト>/<共有>`) を載せている場所。載っていなければ null */
export async function smbMountPoint(url) {
	const { stdout } = await execFileAsync('mount');
	const prefix = `${url.replace(/^smb:/, '')} on `;
	const line = stdout.split('\n').find((l) => l.startsWith(prefix));
	return line ? line.slice(prefix.length).replace(/ \([^)]*\)$/, '') : null;
}

/** SMB の共有を載せ、載せた場所を返す。パスワードはキーチェーンから読ませる (無ければ OS が尋ねる) */
export async function mountSmb(url) {
	const mounted = await smbMountPoint(url);
	if (mounted) return mounted;
	await jxa(
		`const app = Application.currentApplication(); app.includeStandardAdditions = true; app.mountVolume(args.url);`,
		{ url }
	);
	return waitFor(() => smbMountPoint(url), Boolean, { label: 'SMB の共有が載る', timeout: 30_000 });
}

/**
 * 載せた共有を取り出す (Finder の「取り出す」と同じ)。共有を使っていたアプリを終えた直後や載せ直した直後は、
 * OS のほかのプロセスがまだ使っていて `diskutil unmount` が断られることがあるので、1秒おきに15回まで取り出し直す。
 * 断られたら、そのとき共有を開いているプロセス (`lsof`) を出力に残す (誰が使っていたかを後から見るため)
 */
export async function unmount(mount) {
	for (let attempt = 1; ; attempt++) {
		try {
			await execFileAsync('diskutil', ['unmount', mount]);
			return;
		} catch (error) {
			const holders = await execFileAsync('lsof', ['-n', mount], { timeout: 5000 }).then(
				({ stdout }) => stdout.trim() || '(開いているプロセスは見つからない)',
				// 開いているプロセスが無いと、lsof は何も出さずに 1 で終わる
				(e) =>
					e.stdout?.trim() ||
					(e.code === 1
						? '(開いているプロセスは見つからない)'
						: `(lsof で調べられない: ${e.message})`)
			);
			console.log(
				`[unmount] ${mount} の取り出しが断られた (${attempt} 回目): ${error.stderr?.trim()}\n${holders}`
			);
			if (attempt >= 15) throw error;
			await sleep(1000);
		}
	}
}

/** 待ち受けているだけのサーバーで、ポートを先に取る */
export function occupyPort(port) {
	return new Promise((resolve, reject) => {
		const child = spawn(process.execPath, [
			'-e',
			`require('node:net').createServer().listen(${port}, '0.0.0.0', () => console.log('ready'))`
		]);
		child.stdout.once('data', () => resolve(child));
		child.once('error', reject);
		// 取れなければ (前の回のものが残っているなど) 終わるので、待ち続けない
		child.once('exit', (code) => reject(new Error(`ポート ${port} を取れなかった (code=${code})`)));
	});
}

/**
 * ログインした画面のセッション (launchd の Aqua) で動いているかを確かめる。Herdr のサーバーのように launchd から
 * 直に立った処理の下 (Background) では、アクセシビリティの許可が効かず、前面のアプリも読めない
 */
export async function assertGuiSession() {
	const { stdout } = await execFileAsync('launchctl', ['managername']);
	if (stdout.trim() !== 'Aqua')
		throw new Error(
			`ログインした画面のセッションで動いていません (${stdout.trim()})。Terminal.app のウィンドウから回してください。許可は起動元のアプリに付き、hc・Herdr のタブは画面のセッションの外や許可のないアプリの下で動きます`
		);
}

/**
 * 画面がロックされていれば、始める前に落とす。ロックの間は前面が loginwindow になり、窓が前面にならないので、
 * フォルダー選択の窓の確認が打たずに落ちる
 */
export async function assertScreenUnlocked() {
	const { stdout } = await execFileAsync('ioreg', ['-n', 'Root', '-d1', '-a']);
	if (/<key>CGSSessionScreenIsLocked<\/key>\s*<true\/>/.test(stdout))
		throw new Error('画面がロックされています。ロックを解いてから回してください');
}

async function desktopState() {
	return jxa(
		`
		ObjC.import('AppKit');
		ObjC.import('CoreGraphics');
		ObjC.bindFunction('CFBridgingRelease', ['id', ['void *']]);
		const front = $.NSWorkspace.sharedWorkspace.frontmostApplication;
		const screens = $.NSScreen.screens;
		const displays = [];
		for (let i = 0; i < screens.count; i++) {
			const screen = screens.objectAtIndex(i);
			const f = screen.frame;
			displays.push({ frame: { x: f.origin.x, y: f.origin.y, width: f.size.width, height: f.size.height }, scale: screen.backingScaleFactor });
		}
		const list = ObjC.deepUnwrap($.CFBridgingRelease($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
		if (!Array.isArray(list)) throw new Error('ウィンドウの一覧を読めない');
		return {
			frontmost: front.isNil() ? null : { name: ObjC.unwrap(front.localizedName), pid: front.processIdentifier },
			displays,
			windows: list.map((w) => ({ owner: w.kCGWindowOwnerName ?? null, pid: w.kCGWindowOwnerPID, name: w.kCGWindowName ?? null, layer: w.kCGWindowLayer, bounds: w.kCGWindowBounds, onScreen: w.kCGWindowIsOnscreen ?? true }))
		};`,
		{},
		{ timeout: 15_000 }
	);
}

export const platform = {
	async preflight() {
		await stopLeftover();
		await assertScreenUnlocked();
		await activateFinder();
		return desktopState();
	},
	async launch(options = {}) {
		if (options.fresh !== false) {
			await stopLeftover();
			for (const name of [
				'Cookies',
				'WebKit',
				'Caches',
				'HTTPStorages',
				'Saved Application State',
				// ウィンドウの位置などの既定値 (NSUserDefaults)。前のテストのウィンドウの置き方を持ち越さない
				'Preferences',
				'Application Support'
			]) {
				await fs.rm(path.join(CONTAINER, 'Library', name), { recursive: true, force: true });
			}
		}
		return launch({ ...options, preserveConfig: options.fresh === false });
	},
	stop: quit,
	stopLeftover,
	async captureEvidence(dir, ctx) {
		const errors = [];
		const attempt = async (name, action) => {
			try {
				return await action();
			} catch (error) {
				errors.push(`${name}: ${error.stack || error}`);
				return null;
			}
		};
		const json = (name, value) =>
			fs.writeFile(path.join(dir, name), `${JSON.stringify(value, null, 2)}\n`);
		// 起動する前に落ちたときは、ログがまだ無い
		await attempt('app-logs', () =>
			fs
				.cp(path.join(HOME, 'logs'), path.join(dir, 'app-logs'), { recursive: true })
				.catch((error) => {
					if (error.code !== 'ENOENT') throw error;
				})
		);
		const state = await attempt('windows', desktopState);
		await attempt('windows.json', () => json('windows.json', state ?? { error: errors.at(-1) }));
		await attempt('start-state.json', () => json('start-state.json', ctx.startState ?? null));
		await attempt('notes.txt', () =>
			fs.writeFile(path.join(dir, 'notes.txt'), ctx.notes.join('\n'))
		);
		await attempt('error.txt', () =>
			fs.writeFile(path.join(dir, 'error.txt'), String(ctx.error?.stack || ctx.error))
		);
		const screenErrors = [];
		for (let i = 0; i < (state?.displays.length ?? ctx.startState?.displays.length ?? 0); i++) {
			try {
				// 材料を取る間に止まると、後片付けまで止まるので、待つ長さを区切る
				await execFileAsync(
					'screencapture',
					['-x', '-D', String(i + 1), path.join(dir, `screen-${i + 1}.png`)],
					{ timeout: 15_000 }
				);
			} catch (error) {
				screenErrors.push(`画面 ${i + 1}: ${error.stack || error}`);
			}
		}
		if (screenErrors.length)
			await attempt('screen-error.txt', () =>
				fs.writeFile(path.join(dir, 'screen-error.txt'), screenErrors.join('\n'))
			);
		await attempt('ax-windows.json', async () => {
			const { appWindows, describeWindow } = await import('./macos-web.mjs');
			const live = await weblavPids();
			const windows = [];
			for (const app of ctx.apps.filter((app) => live.includes(app.pid))) {
				const result = { pid: app.pid };
				for (const [name, read] of [
					['appWindows', appWindows],
					['describeWindow', describeWindow]
				]) {
					try {
						result[name] = await read(app.pid);
					} catch (error) {
						result[name] = { error: String(error.stack || error) };
					}
				}
				windows.push(result);
			}
			await json('ax-windows.json', windows);
		});
		if (errors.length) console.error('失敗時の記録の一部を残せません:', errors.join('\n'));
	}
};

/** 必要な許可を確かめる。フルディスクアクセスはコンテナとネットワークボリュームの読み書きに要る */
export async function assertPermissions({ ask = true } = {}) {
	const accessibility = await jxa(
		`ObjC.import('ApplicationServices'); return $.AXIsProcessTrusted();`
	);
	let fullDiskAccess = true;
	try {
		const handle = await fs.open(
			path.join(os.homedir(), 'Library/Application Support/com.apple.TCC/TCC.db'),
			'r'
		);
		await handle.close();
	} catch (error) {
		if (error.code !== 'EPERM' && error.code !== 'EACCES') throw error;
		fullDiskAccess = false;
	}
	const missing = [
		...(accessibility ? [] : ['「アクセシビリティ」']),
		...(fullDiskAccess ? [] : ['「フルディスクアクセス」'])
	];
	for (const { name, bundleId } of [
		{ name: 'System Events', bundleId: 'com.apple.systemevents' },
		{ name: 'Finder', bundleId: 'com.apple.finder' }
	]) {
		await execFileAsync('open', ['-g', '-j', '-b', bundleId]).catch(() => {});
		const automationPermission = (ask) =>
			jxa(
				`
	ObjC.import('CoreServices');
	ObjC.bindFunction('AEDeterminePermissionToAutomateTarget', ['int', ['void *', 'unsigned int', 'unsigned int', 'bool']]);
	const desc = $.NSAppleEventDescriptor.descriptorWithBundleIdentifier(args.bundleId).aeDesc;
	return $.AEDeterminePermissionToAutomateTarget(desc, 0x2a2a2a2a, 0x2a2a2a2a, args.ask);
`,
				{ ask, bundleId },
				// 尋ねるときは、利用者が答えるまで返らない
				{ timeout: ask ? 300_000 : undefined }
			);
		let automation = await automationPermission(false);
		if (automation === -600) {
			await new Promise((resolve) => setTimeout(resolve, 500));
			automation = await automationPermission(false);
		}
		// まだ一度も尋ねていないと、システム設定の「オートメーション」に項目が無く、オンにできない。ここで一度だけ尋ねる
		if (automation === -1744 && ask) {
			console.error(
				`[macos-check] ${name} を操作してよいかの確認が出ます。「許可」を押してください (初回だけ)`
			);
			automation = await automationPermission(true).catch((error) => {
				if (error.killed)
					throw new Error(`${name} を操作してよいかの確認に、5分のうちに答えがありませんでした`);
				throw error;
			});
		}
		if (![0, -1744, -1743].includes(automation))
			throw new Error(`${name} のオートメーションの許可を確認できません (コード: ${automation})`);
		if (automation !== 0)
			missing.push(
				`「オートメーション」の「${name}」${automation === -1744 ? '(まだ一度も尋ねていない。Terminal.app で just macos-check を一度流し、出た確認で「許可」を押す)' : ''}`
			);
	}
	if (missing.length > 0)
		throw new Error(
			`許可がありません: ${missing.join('、')}。システム設定 >「プライバシーとセキュリティ」で、Terminal.app の許可をオンにし、Terminal.app から回してください。許可は起動元のアプリに付き、Apple 署名の Terminal.app なら更新で消えません (e2e/README.md「macOS の確認」)`
		);
}

// macOS の許可・同意の確認を出すプロセス。人の返事を待つため、見逃すとテストが時間切れまで止まる。
// この一覧は実際に見たもので Apple は公開していないので、失敗の記録に新しいものが出たら加える。
const SYSTEM_DIALOG_OWNERS = [
	'UserNotificationCenter',
	'SecurityAgent',
	'universalAccessAuthWarn',
	'CoreServicesUIAgent',
	'AutomationModeUI',
	'coreautha'
];

export function watchSystemDialogs(onFound) {
	let seen = new Set();
	let stopped = false;
	let pending = null;
	const poll = async () => {
		if (stopped) return;
		try {
			const windows = await jxa(
				`
	ObjC.import('CoreGraphics');
	ObjC.bindFunction('CFBridgingRelease', ['id', ['void *']]);
	const list = ObjC.deepUnwrap($.CFBridgingRelease($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0)));
	return list.filter((w) => args.owners.includes(w.kCGWindowOwnerName)).map((w) => ({ owner: w.kCGWindowOwnerName, name: w.kCGWindowName || '', layer: w.kCGWindowLayer }));
`,
				{ owners: SYSTEM_DIALOG_OWNERS },
				// 止まった読みを待ち続けると、テストの後で見張りを止められず、確認の全体が終わらない
				{ timeout: 10_000 }
			);
			if (stopped) return;
			const current = new Set();
			const found = windows.filter((window) => {
				const key = JSON.stringify([window.owner, window.name]);
				const isNew = !seen.has(key) && !current.has(key);
				current.add(key);
				return isNew;
			});
			seen = current;
			if (found.length) onFound(found);
		} catch {
			// 一時的に一覧を読めなくても次の回で再び確かめる。
		}
	};
	// 前の回が終わっていなければ、その回は飛ばす (osascript が遅いときに、読みが溜まらないように)
	const timer = setInterval(() => {
		if (pending) return;
		pending = poll().finally(() => {
			pending = null;
		});
	}, 1500);
	return async () => {
		stopped = true;
		clearInterval(timer);
		await pending;
	};
}
